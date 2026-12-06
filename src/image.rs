use anyhow::{bail, ensure, Context, Result};
use std::{fs::File, io::Read, path::Path};

pub const FLASH_START: u32 = 0x0800_0000;
pub const FLASH_END: u32 = 0x0810_0000;
pub const FLASH_SIZE: usize = (FLASH_END - FLASH_START) as usize;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sector {
    pub index: usize,
    pub start: u32,
    pub len: usize,
}

impl Sector {
    pub fn end(self) -> u32 {
        self.start + self.len as u32
    }
}

pub fn sectors() -> Vec<Sector> {
    let mut address = FLASH_START;
    (0..12)
        .map(|index| {
            let len = match index {
                0..=3 => 16 * 1024,
                4 => 64 * 1024,
                _ => 128 * 1024,
            };
            let sector = Sector {
                index,
                start: address,
                len,
            };
            address += len as u32;
            sector
        })
        .collect()
}

#[derive(Debug)]
pub struct Image {
    pub address: u32,
    pub data: Vec<u8>,
    pub sectors: Vec<Sector>,
}

impl Image {
    pub fn new(address: u32, data: Vec<u8>) -> Result<Self> {
        ensure!(!data.is_empty(), "Firmware dosyası boş.");
        ensure!(data.len() <= FLASH_SIZE, "Firmware 1 MiB sınırını aşıyor.");
        ensure!(
            address.is_multiple_of(4),
            "Başlangıç adresi 4 bayt hizalı olmalı."
        );
        let end = u64::from(address) + data.len() as u64;
        ensure!(
            address >= FLASH_START && end <= u64::from(FLASH_END),
            "Firmware yalnızca 0x08000000..0x08100000 dahili flash aralığında olabilir."
        );
        let sectors = sectors()
            .into_iter()
            .filter(|sector| sector.start < end as u32 && sector.end() > address)
            .collect();
        Ok(Self {
            address,
            data,
            sectors,
        })
    }

    pub fn from_file(path: &Path, address: u32) -> Result<Self> {
        ensure!(path.extension().and_then(|ext| ext.to_str()).is_some_and(|ext| ext.eq_ignore_ascii_case("bin")),
            "Yalnızca ham .bin firmware desteklenir. ELF/HEX/DFU dosyalarını önce BIN biçimine dönüştürün.");
        let file =
            File::open(path).with_context(|| format!("Dosya açılamadı: {}", path.display()))?;
        ensure!(
            file.metadata()?.is_file(),
            "Firmware normal bir dosya olmalı."
        );
        let mut data = Vec::new();
        file.take((FLASH_SIZE + 1) as u64).read_to_end(&mut data)?;
        Self::new(address, data)
    }

    pub fn end(&self) -> u32 {
        self.address + self.data.len() as u32
    }

    pub fn overlay(&self, sector: Sector, original: &[u8]) -> Result<Vec<u8>> {
        ensure!(original.len() == sector.len, "Sektör yedeği eksik.");
        let start = self.address.max(sector.start);
        let end = self.end().min(sector.end());
        ensure!(start < end, "Sektör firmware aralığıyla kesişmiyor.");
        let mut merged = original.to_vec();
        merged[(start - sector.start) as usize..(end - sector.start) as usize].copy_from_slice(
            &self.data[(start - self.address) as usize..(end - self.address) as usize],
        );
        Ok(merged)
    }
}

// VID/PID identifies a bootloader, not a particular MCU. The geometry check is
// an additional guard; the user must still confirm the physical chip marking.
pub fn validate_layout(layout: &str) -> Result<()> {
    let compact: String = layout.chars().filter(|ch| !ch.is_whitespace()).collect();
    let parts: Vec<_> = compact.split('/').collect();
    ensure!(
        parts.len() == 3 && parts[0].eq_ignore_ascii_case("@InternalFlash"),
        "Cihaz dahili flash tanımı beklenen biçimde değil: {layout}"
    );
    ensure!(
        parse_address(parts[1])? == FLASH_START,
        "Cihaz flash başlangıcı uyumsuz."
    );
    let mut sizes = Vec::new();
    for group in parts[2].split(',') {
        let (count, spec) = group
            .split_once('*')
            .context("Geçersiz DFU sektör tanımı.")?;
        let count: usize = count.parse().context("Geçersiz sektör sayısı.")?;
        ensure!(
            count > 0 && count <= 12 && sizes.len() + count <= 12,
            "Uyumsuz sektör sayısı."
        );
        let spec = spec.to_ascii_lowercase();
        ensure!(
            spec.ends_with("kg"),
            "Okunabilir/silinebilir/yazılabilir KiB sektörler gerekli."
        );
        let kib: usize = spec[..spec.len() - 2]
            .parse()
            .context("Geçersiz sektör boyutu.")?;
        let bytes = kib.checked_mul(1024).context("Sektör boyutu taşması.")?;
        sizes.extend(std::iter::repeat_n(bytes, count));
    }
    ensure!(
        sizes
            == sectors()
                .iter()
                .map(|sector| sector.len)
                .collect::<Vec<_>>(),
        "Cihaz flash haritası STM32F407VG 1 MiB / 12 sektör düzeniyle uyuşmuyor."
    );
    Ok(())
}

pub fn parse_address(value: &str) -> Result<u32> {
    let value = value.trim();
    if let Some(hex) = value
        .strip_prefix("0x")
        .or_else(|| value.strip_prefix("0X"))
    {
        u32::from_str_radix(hex, 16).context("Geçersiz onaltılık adres.")
    } else {
        value
            .parse()
            .context("Adres 0x08000000 gibi hex veya ondalık sayı olmalı.")
    }
}

pub fn compare(address: u32, expected: &[u8], actual: &[u8]) -> Result<()> {
    ensure!(
        actual.len() == expected.len(),
        "Doğrulama okuması eksik: {} / {} bayt.",
        actual.len(),
        expected.len()
    );
    if let Some(index) = expected
        .iter()
        .zip(actual)
        .position(|(left, right)| left != right)
    {
        bail!(
            "Doğrulama başarısız: 0x{:08X}, beklenen {:02X}, okunan {:02X}.",
            u64::from(address) + index as u64,
            expected[index],
            actual[index]
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn geometry_and_cross_sector_boundaries() {
        let map = sectors();
        assert_eq!(map.len(), 12);
        assert_eq!(map[4].start, 0x08010000);
        assert_eq!(map[5].start, 0x08020000);
        assert_eq!(map[11].end(), FLASH_END);
        assert_eq!(
            Image::new(FLASH_START, vec![1; 16 * 1024])
                .unwrap()
                .sectors
                .len(),
            1
        );
        let image = Image::new(0x08003FFC, vec![1; 5]).unwrap();
        assert_eq!(
            image.sectors.iter().map(|s| s.index).collect::<Vec<_>>(),
            vec![0, 1]
        );
        assert_eq!(
            Image::new(FLASH_END - 4, vec![1; 4]).unwrap().end(),
            FLASH_END
        );
    }

    #[test]
    fn rejects_invalid_ranges_and_empty_images() {
        for (address, data) in [
            (FLASH_START, vec![]),
            (FLASH_START - 4, vec![1]),
            (FLASH_END, vec![1]),
            (FLASH_END - 4, vec![1; 5]),
            (u32::MAX - 3, vec![1; 8]),
            (FLASH_START + 1, vec![1]),
        ] {
            assert!(Image::new(address, data).is_err());
        }
        assert!(Image::new(FLASH_START, vec![1; FLASH_SIZE + 1]).is_err());
    }

    #[test]
    fn overlay_preserves_both_sides_of_a_partial_sector() {
        let image = Image::new(FLASH_START + 4, vec![0x42; 3]).unwrap();
        let sector = image.sectors[0];
        let result = image.overlay(sector, &vec![0xA5; sector.len]).unwrap();
        assert_eq!(&result[..4], &[0xA5; 4]);
        assert_eq!(&result[4..7], &[0x42; 3]);
        assert!(result[7..].iter().all(|b| *b == 0xA5));
    }

    #[test]
    fn layout_requires_correct_geometry_and_permissions() {
        validate_layout("@Internal Flash /0x08000000/04*016Kg,01*064Kg,07*128Kg").unwrap();
        validate_layout("@Internal Flash /0x08000000/4*16Kg,1*64Kg,7*128Kg").unwrap();
        for layout in [
            "@Option Bytes /0x08000000/04*016Kg,01*064Kg,07*128Kg",
            "@Internal Flash /0x08000000/04*016Kg,01*064Kg,03*128Kg",
            "@Internal Flash /0x08000000/04*016Ka,01*064Kg,07*128Kg",
            "@Internal Flash /0x08000000/999999*128Kg",
        ] {
            assert!(validate_layout(layout).is_err());
        }
    }

    #[test]
    fn verification_reports_address_and_rejects_short_read() {
        assert!(compare(FLASH_START, &[1, 2], &[1]).is_err());
        let error = compare(FLASH_START, &[1, 2], &[1, 3]).unwrap_err();
        assert!(error.to_string().contains("08000001"));
        compare(FLASH_START, &[1, 2], &[1, 2]).unwrap();
    }
}
