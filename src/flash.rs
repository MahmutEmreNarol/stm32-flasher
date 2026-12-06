use crate::{
    dfu::UsbDfu,
    image::{compare, Image},
};
use anyhow::{ensure, Context, Result};

pub trait Target {
    /// Complete the transfer and return exactly the requested bytes or fail.
    fn read(&mut self, address: u32, length: usize) -> Result<Vec<u8>>;
    /// Return only after GETSTATUS confirms the erase completed successfully.
    fn erase_sector(&mut self, address: u32) -> Result<()>;
    /// Return only after GETSTATUS confirms every data chunk completed.
    fn write(&mut self, address: u32, data: &[u8]) -> Result<()>;
}

impl Target for UsbDfu {
    fn read(&mut self, address: u32, length: usize) -> Result<Vec<u8>> {
        self.read(address, length)
    }
    fn erase_sector(&mut self, address: u32) -> Result<()> {
        self.erase_sector(address)
    }
    fn write(&mut self, address: u32, data: &[u8]) -> Result<()> {
        self.write(address, data)
    }
}

/// Snapshot all affected sectors and persist their original bytes before any
/// destructive operation. Verify the full merged sector, including its tails.
pub fn program<T: Target>(
    target: &mut T,
    image: &Image,
    save_backup: impl FnOnce(u32, &[u8]) -> Result<()>,
    mut progress: impl FnMut(usize, usize),
) -> Result<()> {
    program_with_events(target, image, save_backup, |event| {
        if let FlashEvent::Verified { done, total } = event {
            progress(done, total);
        }
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlashEvent {
    ReadingBackup { done: usize, total: usize },
    BackupSaved,
    Erasing { sector: usize },
    Writing { sector: usize },
    Verifying { sector: usize },
    Verified { done: usize, total: usize },
}

pub fn program_with_events<T: Target>(
    target: &mut T,
    image: &Image,
    save_backup: impl FnOnce(u32, &[u8]) -> Result<()>,
    mut event: impl FnMut(FlashEvent),
) -> Result<()> {
    let mut originals = Vec::new();
    for (index, sector) in image.sectors.iter().enumerate() {
        event(FlashEvent::ReadingBackup {
            done: index,
            total: image.sectors.len(),
        });
        let bytes = target.read(sector.start, sector.len).with_context(|| {
            format!("Sektör {} yedeklenemedi; silme başlatılmadı.", sector.index)
        })?;
        ensure!(
            bytes.len() == sector.len,
            "Sektör {} yedeği eksik; silme başlatılmadı.",
            sector.index
        );
        originals.push(bytes);
    }
    let backup: Vec<u8> = originals.iter().flatten().copied().collect();
    save_backup(image.sectors[0].start, &backup)
        .context("Yedek kaydedilemedi; silme başlatılmadı.")?;
    event(FlashEvent::BackupSaved);
    for (index, (sector, original)) in image.sectors.iter().zip(originals).enumerate() {
        let merged = image.overlay(*sector, &original)?;
        if merged != original {
            event(FlashEvent::Erasing {
                sector: sector.index,
            });
            target.erase_sector(sector.start).with_context(|| {
                format!(
                    "Sektör {} silinemedi. Kayıtlı yedeği saklayın.",
                    sector.index
                )
            })?;
            event(FlashEvent::Writing {
                sector: sector.index,
            });
            target.write(sector.start, &merged).with_context(|| {
                format!(
                    "Sektör {} yazılamadı. Kayıtlı yedeği saklayın.",
                    sector.index
                )
            })?;
        }
        event(FlashEvent::Verifying {
            sector: sector.index,
        });
        let actual = target.read(sector.start, sector.len)?;
        compare(sector.start, &merged, &actual)?;
        event(FlashEvent::Verified {
            done: index + 1,
            total: image.sectors.len(),
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image::{sectors, FLASH_SIZE, FLASH_START};
    use anyhow::bail;

    struct Fake {
        memory: Vec<u8>,
        events: Vec<&'static str>,
        fail_read: Option<usize>,
        reads: usize,
        corrupt: bool,
        fail_write: bool,
    }

    impl Fake {
        fn new() -> Self {
            Self {
                memory: vec![0xA5; FLASH_SIZE],
                events: vec![],
                fail_read: None,
                reads: 0,
                corrupt: false,
                fail_write: false,
            }
        }
    }

    impl Target for Fake {
        fn read(&mut self, address: u32, length: usize) -> Result<Vec<u8>> {
            self.events.push("read");
            self.reads += 1;
            if self.fail_read == Some(self.reads) {
                bail!("simulated read failure");
            }
            let offset = (address - FLASH_START) as usize;
            Ok(self.memory[offset..offset + length].to_vec())
        }
        fn erase_sector(&mut self, address: u32) -> Result<()> {
            self.events.push("erase");
            let sector = sectors().into_iter().find(|s| s.start == address).unwrap();
            let offset = (address - FLASH_START) as usize;
            self.memory[offset..offset + sector.len].fill(0xff);
            Ok(())
        }
        fn write(&mut self, address: u32, data: &[u8]) -> Result<()> {
            self.events.push("write");
            if self.fail_write {
                bail!("simulated write failure");
            }
            let offset = (address - FLASH_START) as usize;
            self.memory[offset..offset + data.len()].copy_from_slice(data);
            if self.corrupt {
                self.memory[offset + data.len() - 1] ^= 1;
            }
            Ok(())
        }
    }

    #[test]
    fn snapshots_all_sectors_before_erase_and_preserves_tails() {
        let image = Image::new(FLASH_START + 16380, vec![0x42; 8]).unwrap();
        let mut fake = Fake::new();
        let mut backup = vec![];
        program(
            &mut fake,
            &image,
            |start, bytes| {
                assert_eq!(start, FLASH_START);
                backup = bytes.to_vec();
                Ok(())
            },
            |_, _| {},
        )
        .unwrap();
        assert_eq!(backup, vec![0xA5; 32768]);
        assert_eq!(&fake.events[..3], &["read", "read", "erase"]);
        assert!(fake.memory[..16380].iter().all(|b| *b == 0xA5));
        assert_eq!(&fake.memory[16380..16388], &[0x42; 8]);
        assert!(fake.memory[16388..].iter().all(|b| *b == 0xA5));
    }

    #[test]
    fn failed_second_snapshot_or_backup_never_erases() {
        let image = Image::new(FLASH_START + 16380, vec![0; 8]).unwrap();
        let mut fake = Fake::new();
        fake.fail_read = Some(2);
        assert!(program(
            &mut fake,
            &image,
            |_, _| panic!("must not save incomplete backup"),
            |_, _| {}
        )
        .is_err());
        assert!(!fake.events.contains(&"erase"));
        let mut fake = Fake::new();
        assert!(program(&mut fake, &image, |_, _| bail!("disk full"), |_, _| {}).is_err());
        assert!(!fake.events.contains(&"erase"));
    }

    #[test]
    fn corruption_outside_firmware_is_detected() {
        let image = Image::new(FLASH_START, vec![0x42; 4]).unwrap();
        let mut fake = Fake::new();
        fake.corrupt = true;
        assert!(program(&mut fake, &image, |_, _| Ok(()), |_, _| {}).is_err());
    }

    #[test]
    fn write_failure_stops_without_next_sector() {
        let image = Image::new(FLASH_START + 16380, vec![0; 8]).unwrap();
        let mut fake = Fake::new();
        fake.fail_write = true;
        assert!(program(&mut fake, &image, |_, _| Ok(()), |_, _| {}).is_err());
        assert_eq!(
            fake.events
                .iter()
                .filter(|event| **event == "erase")
                .count(),
            1
        );
    }

    #[test]
    fn identical_sector_is_verified_without_erasing() {
        let image = Image::new(FLASH_START, vec![0xA5; 4]).unwrap();
        let mut fake = Fake::new();
        program(&mut fake, &image, |_, _| Ok(()), |_, _| {}).unwrap();
        assert_eq!(fake.events, vec!["read", "read"]);
    }
}
