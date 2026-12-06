use anyhow::{Context, Result};
use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::mpsc::Sender,
    time::{SystemTime, UNIX_EPOCH},
};
use stm32_flasher::{
    connection::{list_devices, Connection},
    flash::{program_with_events, FlashEvent, Target},
    image::{compare, Image},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Inspect,
    Flash,
    Verify,
}

pub struct Request {
    pub kind: Kind,
    pub file: Option<PathBuf>,
    pub image: Option<Image>,
    pub connection: Connection,
    pub backup_directory: PathBuf,
}

pub enum Event {
    Devices(std::result::Result<Vec<Connection>, String>),
    UsbSetup(std::result::Result<(), String>),
    Status(String, f64),
    Backup(PathBuf),
    Finished {
        kind: Kind,
        result: std::result::Result<(), String>,
        backup: Option<PathBuf>,
    },
}

pub fn scan(sender: Sender<Event>) {
    std::thread::spawn(move || {
        let result = std::panic::catch_unwind(list_devices)
            .map_err(|_| "USB taraması tamamlanamadı.".to_string())
            .and_then(|result| result.map_err(|e| format!("{e:#}")));
        let _ = sender.send(Event::Devices(result));
    });
}

pub fn start(request: Request, sender: Sender<Event>) {
    std::thread::spawn(move || {
        let mut backup = None;
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            execute(&request, &sender, &mut backup)
        }))
        .map_err(|_| "İşlem beklenmedik şekilde durdu. Kayıtlı yedeği saklayın.".to_string())
        .and_then(|result| result.map_err(|e| format!("{e:#}")));
        let _ = sender.send(Event::Finished {
            kind: request.kind,
            result,
            backup,
        });
    });
}

fn execute(request: &Request, sender: &Sender<Event>, backup: &mut Option<PathBuf>) -> Result<()> {
    let status = |message: String, fraction: f64| {
        let _ = sender.send(Event::Status(message, fraction));
    };
    status("Bağlantı hazırlanıyor…".into(), 0.01);
    status("Karta bağlanılıyor…".into(), 0.03);
    let mut target = request.connection.open()?;
    if request.kind == Kind::Inspect {
        target.read(stm32_flasher::image::FLASH_START, 8)?;
        status(target.description(), 1.0);
        return Ok(());
    }
    let image = request.image.as_ref().context("Firmware seçilmedi.")?;
    match request.kind {
        Kind::Inspect => return Ok(()),
        Kind::Verify => {
            let count = image.data.len().div_ceil(128 * 1024);
            for (index, expected) in image.data.chunks(128 * 1024).enumerate() {
                status(
                    format!("Karttan okunuyor · {}/{}", index + 1, count),
                    (index as f64) / count as f64,
                );
                let address = image.address + (index * 128 * 1024) as u32;
                compare(address, expected, &target.read(address, expected.len())?)?;
            }
        }
        Kind::Flash => {
            let timestamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
            let mut name = request
                .file
                .as_ref()
                .context("Dosya seçilmedi.")?
                .file_name()
                .context("Dosya adı bulunamadı.")?
                .to_os_string();
            name.push(format!(
                ".backup-0x{:08X}-{timestamp}.bin",
                image.sectors[0].start
            ));
            let backup_path = request.backup_directory.join(name);
            let mut completed = 0;
            let total = image.sectors.len();
            program_with_events(
                &mut target,
                image,
                |_, original| {
                    fs::create_dir_all(&request.backup_directory)
                        .context("Yedek klasörü oluşturulamadı; karta yazılmadı.")?;
                    persist_backup(&backup_path, original)?;
                    *backup = Some(backup_path.clone());
                    let _ = sender.send(Event::Backup(backup_path.clone()));
                    Ok(())
                },
                |event| {
                    let fraction = 0.25 + 0.73 * completed as f64 / total as f64;
                    match event {
                        FlashEvent::ReadingBackup { done, total } => status(
                            format!("Orijinal sektörler okunuyor · {}/{}", done + 1, total),
                            0.04 + 0.18 * done as f64 / total as f64,
                        ),
                        FlashEvent::BackupSaved => {
                            status("Yedek kaydedildi. Yazma başlıyor…".into(), 0.25)
                        }
                        FlashEvent::Erasing { sector } => {
                            status(format!("Sektör {sector} hazırlanıyor…"), fraction)
                        }
                        FlashEvent::Writing { sector } => status(
                            format!("Sektör {sector} yazılıyor…"),
                            fraction + 0.2 / total as f64,
                        ),
                        FlashEvent::Verifying { sector } => status(
                            format!("Sektör {sector} geri okunarak doğrulanıyor…"),
                            fraction + 0.45 / total as f64,
                        ),
                        FlashEvent::Verified { done, total } => {
                            completed = done;
                            status(
                                format!("Sektörler doğrulandı · {done}/{total}"),
                                0.25 + 0.73 * done as f64 / total as f64,
                            );
                        }
                    }
                },
            )?;
        }
    }
    status("Tamamlandı".into(), 1.0);
    Ok(())
}

fn persist_backup(path: &Path, original: &[u8]) -> Result<()> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .with_context(|| {
            format!(
                "Yedek kaydedilemedi: {}. Silme başlatılmadı.",
                path.display()
            )
        })?;
    file.write_all(original)?;
    file.sync_all()?;
    #[cfg(unix)]
    fs::File::open(path.parent().context("Yedek klasörü bulunamadı.")?)?.sync_all()?;
    Ok(())
}

pub fn friendly_error(detail: &str, kind: Kind, has_backup: bool) -> (&'static str, &'static str) {
    let lower = detail.to_lowercase();
    if lower.contains("permission denied") || lower.contains("access denied") {
        (
            "USB erişimi engellendi",
            "USB erişimini aç düğmesiyle izin kuralını kurun; ardından yeniden tarayın.",
        )
    } else if lower.contains("no stm32")
        || lower.contains("no matching")
        || lower.contains("no device")
    {
        ("Kartla bağlantı kurulamadı", "USB bağlantısını ve kartın gücünü kontrol edin. Seçili bağlantı türü için Bağlantı yardımı'nı açın.")
    } else if lower.contains("ambiguous") || lower.contains("multiple") {
        (
            "Kart seçimi net değil",
            "Diğer DFU kartlarını çıkarın veya listeden benzersiz seri numaralı bir kart seçin.",
        )
    } else if kind == Kind::Inspect {
        ("Hedefe erişilemedi", "Programlayıcı bulundu ancak hedef işlemciyle iletişim kurulamadı. Kartın gücünü ve debug bağlantısını kontrol edin; ayrıntılar işlem kaydında.")
    } else if kind == Kind::Verify {
        ("Doğrulama tamamlanamadı", "Karttaki içerik dosyayla eşleşmiyor veya okuma kesildi. Bu işlem kartı silmez ve firmware yazmaz. Ayrıntılar işlem kaydında.")
    } else if has_backup {
        ("Yükleme tamamlanamadı", "USB bağlantısını ve güç kaynağını kontrol edin. Yedeğiniz kaydedildi; uygulama tam yazılmamış olabilir. Kurtarma adımlarını açın.")
    } else {
        ("Yükleme başlamadı", "Firmware ve yedekleme kontrolleri tamamlanamadı. Karta yazmaya başlanmadı. Ayrıntılar işlem kaydında.")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn failed_read_only_verify_does_not_claim_damaged_firmware() {
        let (title, body) = friendly_error("read mismatch", Kind::Verify, false);
        assert!(title.contains("Doğrulama"));
        assert!(body.contains("silmez"));
        assert!(!body.contains("tam yazılmamış"));
    }
    #[test]
    fn failures_distinguish_saved_backup_from_preflight_failure() {
        assert_eq!(
            friendly_error("write failed", Kind::Flash, true).0,
            "Yükleme tamamlanamadı"
        );
        assert_eq!(
            friendly_error("disk full", Kind::Flash, false).0,
            "Yükleme başlamadı"
        );
    }
}
