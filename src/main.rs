use anyhow::{ensure, Context, Result};
use clap::{Args, Parser, Subcommand};
use std::{
    fs::OpenOptions,
    io::Write,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
use stm32_flasher::{
    connection::{list_devices, OpenTarget},
    flash::{program, Target},
    image::{compare, parse_address, Image},
};

#[derive(Parser)]
#[command(
    version,
    about = "STM32F407VG için ST-Link ve USB DFU flasher",
    long_about = "STM32F407VG için doğrudan USB DFU flasher. Ham .bin dosyalarını yazar; etkilenen sektörlerin eski içeriğini diske yedekler, dosya dışındaki baytları korur ve tamamını geri okuyarak doğrular. ST-Link için BOOT0=0; USB DFU için BOOT0=1, BOOT1=0 kullanın."
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// USB DFU cihazlarını listeler; flash belleğe erişmez.
    List,
    /// Programlayıcı ve hedefi bağlayıp denetler; flash belleğe yazmaz.
    Inspect {
        #[arg(long)]
        serial: Option<String>,
    },
    /// Dosya/adres/sektör planını gösterir; USB bağlantısı gerekmez.
    Plan(Firmware),
    /// Firmware yazar, sektörlerin kalanını korur ve geri okuyarak doğrular.
    Flash {
        #[command(flatten)]
        firmware: Firmware,
        /// Birden çok DFU cihazı varsa USB seri numarası.
        #[arg(long)]
        serial: Option<String>,
        /// Kart üzerindeki STM32F407VG işaretini ve yazma işlemini onaylar.
        #[arg(long)]
        yes: bool,
        /// Yalnızca planı gösterir; USB cihazını açmaz.
        #[arg(long)]
        dry_run: bool,
        /// Orijinal sektörlerin yedeği; mevcut dosyanın üzerine yazılmaz.
        #[arg(long)]
        backup: Option<PathBuf>,
    },
    /// Yalnızca firmware aralığını okur ve karşılaştırır; silmez/yazmaz.
    Verify {
        #[command(flatten)]
        firmware: Firmware,
        #[arg(long)]
        serial: Option<String>,
    },
}

#[derive(Args)]
struct Firmware {
    /// STM32F407VG için hazırlanmış ham BIN dosyası.
    file: PathBuf,
    /// Firmware'in bağlandığı başlangıç adresi.
    #[arg(long, default_value = "0x08000000", value_parser = address_arg)]
    address: u32,
}

fn address_arg(value: &str) -> std::result::Result<u32, String> {
    parse_address(value).map_err(|error| error.to_string())
}

fn print_plan(image: &Image) {
    println!("Hedef: STM32F407VG — 1 MiB dahili flash");
    println!(
        "Firmware: {} bayt, 0x{:08X}..0x{:08X} (son adres hariç)",
        image.data.len(),
        image.address,
        image.end()
    );
    for sector in &image.sectors {
        println!(
            "  Sektör {:2}: 0x{:08X}..0x{:08X}, {} KiB",
            sector.index,
            sector.start,
            sector.end(),
            sector.len / 1024
        );
    }
    println!("Etkilenen sektörler önce yedeklenir; firmware dışındaki baytlar korunur.");
}

fn default_backup(firmware: &Path, address: u32) -> Result<PathBuf> {
    let timestamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let filename = firmware.file_name().context("Firmware dosya adı yok.")?;
    let mut name = filename.to_os_string();
    name.push(format!(".backup-0x{address:08X}-{timestamp}.bin"));
    Ok(firmware.with_file_name(name))
}

fn open_target(serial: Option<&str>) -> Result<OpenTarget> {
    let devices: Vec<_> = list_devices()?
        .into_iter()
        .filter(|device| serial.is_none() || device.serial() == serial)
        .collect();
    ensure!(
        !devices.is_empty(),
        "ST-Link veya USB DFU kartı bulunamadı."
    );
    ensure!(
        devices.len() == 1,
        "Birden çok bağlantı bulundu; --serial ile tek cihaz seçin."
    );
    println!("{}", devices[0].label());
    devices[0].open()
}

fn run() -> Result<()> {
    match Cli::parse().command {
        Command::List => {
            let devices = list_devices()?;
            if devices.is_empty() {
                println!("ST-Link veya USB DFU kartı bulunamadı.");
            }
            for device in devices {
                println!(
                    "{} · {}",
                    device.label(),
                    if device.accessible() {
                        "erişim açık"
                    } else {
                        "USB izni gerekli"
                    }
                );
            }
        }
        Command::Inspect { serial } => {
            let mut target = open_target(serial.as_deref())?;
            target.read(stm32_flasher::image::FLASH_START, 8)?;
            println!("{}", target.description());
            println!("Flash okuma kontrolü başarılı; flash'a yazılmadı.");
        }
        Command::Plan(firmware) => print_plan(&Image::from_file(&firmware.file, firmware.address)?),
        Command::Flash {
            firmware,
            serial,
            yes,
            dry_run,
            backup,
        } => {
            let image = Image::from_file(&firmware.file, firmware.address)?;
            print_plan(&image);
            if dry_run {
                return Ok(());
            }
            ensure!(yes, "Yazmak için kartın STM32F407VG olduğunu kontrol edip --yes ekleyin. Plan için --dry-run kullanın.");
            let path = match backup {
                Some(path) => path,
                None => default_backup(&firmware.file, image.sectors[0].start)?,
            };
            ensure!(
                !path.exists(),
                "Yedek dosyası zaten var: {}. Başka bir --backup yolu seçin.",
                path.display()
            );
            let mut target = open_target(serial.as_deref())?;
            program(
                &mut target,
                &image,
                |address, original| {
                    let mut file = OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .open(&path)
                        .with_context(|| format!("Yedek oluşturulamadı: {}", path.display()))?;
                    file.write_all(original)?;
                    file.sync_all()?;
                    #[cfg(unix)]
                    {
                        let directory = path
                            .parent()
                            .filter(|p| !p.as_os_str().is_empty())
                            .unwrap_or(Path::new("."));
                        std::fs::File::open(directory)?.sync_all()?;
                    }
                    println!(
                        "Yedek: {} ({} bayt, başlangıç 0x{:08X})",
                        path.display(),
                        original.len(),
                        address
                    );
                    Ok(())
                },
                |done, total| println!("Sektör doğrulandı: {done}/{total}"),
            )
            .with_context(|| {
                format!(
                    "İşlem tamamlanamadı. Oluşturulduysa yedeği saklayın: {}",
                    path.display()
                )
            })?;
            println!("Yazma ve tam sektör doğrulaması başarılı. BOOT0=0 yapıp RESET'e basın.");
        }
        Command::Verify { firmware, serial } => {
            let image = Image::from_file(&firmware.file, firmware.address)?;
            let mut target = open_target(serial.as_deref())?;
            for (index, expected) in image.data.chunks(128 * 1024).enumerate() {
                let address = image.address + (index * 128 * 1024) as u32;
                let actual = target.read(address, expected.len())?;
                compare(address, expected, &actual)?;
            }
            println!("Doğrulama başarılı: {} bayt eşleşiyor.", image.data.len());
        }
    }
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("Hata: {error:#}");
        std::process::exit(1);
    }
}
