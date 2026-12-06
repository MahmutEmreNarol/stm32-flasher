use anyhow::{anyhow, bail, Context, Result};
use probe_rs::flashing::{self, DownloadOptions, FlashProgress};
use probe_rs::probe::list::{Accessibility, Lister};
use probe_rs::probe::stlink::StLinkFactory;
use probe_rs::probe::{DebugProbeInfo, WireProtocol};
use probe_rs::{MemoryInterface, Permissions, Session};

use crate::image::{sectors, Sector};

const FLASH_BASE: u32 = 0x0800_0000;
const FLASH_END: u32 = 0x0810_0000;
const MAX_READ_LEN: usize = 128 * 1024;
const SWD_SPEED_KHZ: u32 = 1_000;
const TARGET_CHIP: &str = "STM32F407VG";

const DBGMCU_IDCODE_ADDR: u64 = 0xE004_2000;
const EXPECTED_DEV_ID: u16 = 0x0413;
const FLASH_SIZE_REG_ADDR: u64 = 0x1FFF_7A22;
const EXPECTED_FLASH_KB: u16 = 1024;

#[derive(Clone, Debug)]
pub struct StLinkInfo {
    pub probe: DebugProbeInfo,
    pub accessible: bool,
}

pub fn list_devices() -> Vec<StLinkInfo> {
    Lister::new()
        .list_all_with_access()
        .into_iter()
        .filter(|item| item.info.is_probe_type::<StLinkFactory>())
        .map(|item| StLinkInfo {
            probe: item.info,
            accessible: matches!(item.accessibility, Accessibility::Accessible),
        })
        .collect()
}

pub struct StLink {
    session: Session,
    probe_desc: String,
    dev_id: u16,
    rev_id: u16,
    flash_kb: u16,
    pending_erased: Option<u32>,
    poisoned: bool,
}

impl StLink {
    pub fn open(info: &StLinkInfo) -> Result<Self> {
        if !info.accessible {
            bail!(
                "ST-Link probe {:04x}:{:04x} ({}) is not accessible (check udev/permissions or busy state)",
                info.probe.vendor_id,
                info.probe.product_id,
                info.probe.identifier
            );
        }

        let serial = info.probe.serial_number.as_deref().unwrap_or("no-serial");
        let probe_desc = format!(
            "{} ({:04x}:{:04x}, serial={})",
            info.probe.identifier, info.probe.vendor_id, info.probe.product_id, serial
        );

        let mut probe = info
            .probe
            .open()
            .with_context(|| format!("failed to open ST-Link {probe_desc}"))?;

        probe
            .select_protocol(WireProtocol::Swd)
            .context("failed to select SWD protocol")?;
        probe
            .set_speed(SWD_SPEED_KHZ)
            .context("failed to set SWD speed to 1000 kHz")?;

        // Attach without asserting hardware reset or granting mass-erase permissions.
        // Note: attaching via SWD halts/accesses the debug port and may disturb active debug state.
        let mut session = probe
            .attach(TARGET_CHIP, Permissions::default())
            .with_context(|| format!("failed to attach to {TARGET_CHIP} over SWD"))?;

        let (dev_id, rev_id, flash_kb) = verify_live_signature(&mut session)?;

        Ok(Self {
            session,
            probe_desc,
            dev_id,
            rev_id,
            flash_kb,
            pending_erased: None,
            poisoned: false,
        })
    }

    pub fn description(&self) -> String {
        format!(
            "ST-Link [{}] -> STM32F405/407xx DEV_ID=0x{:03x} REV_ID=0x{:04x} FLASH={}KiB (package VG not electrically verifiable)",
            self.probe_desc, self.dev_id, self.rev_id, self.flash_kb
        )
    }

    pub fn read(&mut self, address: u32, length: usize) -> Result<Vec<u8>> {
        self.ensure_healthy()?;
        validate_read_range(address, length)?;
        if let Err(err) = verify_live_signature(&mut self.session) {
            self.poisoned = true;
            return Err(err);
        }

        // ST-Link V2 reads bytes in 64-byte USB transactions, but reads
        // aligned words in transfers up to 6144 bytes. Preserve arbitrary
        // byte-address API semantics by cropping a bounded aligned read.
        let (base, word_count, byte_offset) = aligned_read(address, length)?;
        let mut words = vec![0u32; word_count];
        if let Err(err) = self
            .session
            .core(0)
            .and_then(|mut core| core.read_32(base, &mut words))
            .with_context(|| format!("flash read failed at 0x{address:08x} ({length} bytes)"))
        {
            self.poisoned = true;
            return Err(err);
        }
        Ok(words
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .skip(byte_offset)
            .take(length)
            .collect())
    }

    pub fn erase_sector(&mut self, address: u32) -> Result<()> {
        self.ensure_healthy()?;
        self.pending_erased = None;

        let sector = find_exact_sector(address)?;
        if let Err(err) = verify_live_signature(&mut self.session) {
            self.poisoned = true;
            return Err(err);
        }

        let start = u64::from(sector.start);
        let end = start + sector.len as u64;
        if let Err(err) = flashing::erase(
            &mut self.session,
            &mut FlashProgress::empty(),
            start,
            end,
            false,
        )
        .with_context(|| {
            format!(
                "failed to erase flash sector {} at 0x{:08x}..0x{:08x}",
                sector.index,
                sector.start,
                sector.end()
            )
        }) {
            self.poisoned = true;
            return Err(err);
        }

        self.pending_erased = Some(sector.start);
        Ok(())
    }

    pub fn write(&mut self, address: u32, data: &[u8]) -> Result<()> {
        self.ensure_healthy()?;
        // Consume pending_erased upfront so any failure forbids blind write retries without re-erasing.
        let pending = self.pending_erased.take();
        let sector = match validate_sector_write(address, data.len(), pending) {
            Ok(sector) => sector,
            Err(err) => {
                self.poisoned = true;
                return Err(err);
            }
        };

        if let Err(err) = verify_live_signature(&mut self.session) {
            self.poisoned = true;
            return Err(err);
        }

        let mut loader = self.session.target().flash_loader();
        if let Err(err) = loader
            .add_data(u64::from(sector.start), data)
            .with_context(|| {
                format!(
                    "failed to stage sector {} write at 0x{:08x}",
                    sector.index, sector.start
                )
            })
        {
            self.poisoned = true;
            return Err(err);
        }

        let mut options = DownloadOptions::default();
        options.skip_erase = true;
        options.verify = true;
        options.do_chip_erase = false;
        options.keep_unwritten_bytes = false;

        if let Err(err) = loader.commit(&mut self.session, options).with_context(|| {
            format!(
                "failed to commit flash write for sector {} at 0x{:08x}",
                sector.index, sector.start
            )
        }) {
            self.poisoned = true;
            return Err(err);
        }

        Ok(())
    }

    fn ensure_healthy(&self) -> Result<()> {
        if self.poisoned {
            bail!("ST-Link session is poisoned after a previous hardware error; reopen required");
        }
        Ok(())
    }
}

fn verify_live_signature(session: &mut Session) -> Result<(u16, u16, u16)> {
    let mut core = session
        .core(0)
        .context("failed to attach to Cortex-M4 core 0")?;
    let idcode = core
        .read_word_32(DBGMCU_IDCODE_ADDR)
        .context("failed to read DBGMCU_IDCODE at 0xE0042000")?;
    let flash_kb = core
        .read_word_16(FLASH_SIZE_REG_ADDR)
        .context("failed to read flash size register at 0x1FFF7A22")?;
    validate_target_signature(idcode, flash_kb)
}

fn validate_target_signature(idcode: u32, flash_kb: u16) -> Result<(u16, u16, u16)> {
    let dev_id = (idcode & 0x0FFF) as u16;
    let rev_id = (idcode >> 16) as u16;
    if dev_id != EXPECTED_DEV_ID {
        bail!(
            "unexpected STM32 DEV_ID 0x{dev_id:03x} (IDCODE=0x{idcode:08x}); expected 0x{EXPECTED_DEV_ID:03x} (STM32F405/407)"
        );
    }
    if flash_kb != EXPECTED_FLASH_KB {
        bail!(
            "unexpected STM32 flash size {flash_kb} KiB at 0x1FFF7A22; expected {EXPECTED_FLASH_KB} KiB for STM32F407xG"
        );
    }
    Ok((dev_id, rev_id, flash_kb))
}

fn validate_read_range(address: u32, length: usize) -> Result<()> {
    if length == 0 {
        bail!("read length must be greater than zero");
    }
    if length > MAX_READ_LEN {
        bail!("read length {length} exceeds maximum single read of {MAX_READ_LEN} bytes (128 KiB)");
    }
    let end = u64::from(address) + (length as u64);
    if address < FLASH_BASE || end > u64::from(FLASH_END) {
        bail!(
            "read range 0x{address:08x}..0x{end:08x} outside internal flash 0x{FLASH_BASE:08x}..0x{FLASH_END:08x}"
        );
    }
    Ok(())
}

fn aligned_read(address: u32, length: usize) -> Result<(u64, usize, usize)> {
    validate_read_range(address, length)?;
    let base = u64::from(address & !3);
    let offset = (address & 3) as usize;
    let words = (offset + length).div_ceil(4);
    ensure_aligned_end(base, words)?;
    Ok((base, words, offset))
}

fn ensure_aligned_end(base: u64, words: usize) -> Result<()> {
    if base < u64::from(FLASH_BASE) || base + words as u64 * 4 > u64::from(FLASH_END) {
        bail!("Aligned read would extend beyond internal flash");
    }
    Ok(())
}

fn find_exact_sector(address: u32) -> Result<Sector> {
    if !(FLASH_BASE..FLASH_END).contains(&address) {
        bail!(
            "address 0x{address:08x} is outside internal flash 0x{FLASH_BASE:08x}..0x{FLASH_END:08x}"
        );
    }
    sectors()
        .iter()
        .copied()
        .find(|s| s.start == address)
        .ok_or_else(|| {
            anyhow!("address 0x{address:08x} is not an exact STM32F407VG flash sector boundary")
        })
}

fn validate_sector_write(
    address: u32,
    data_len: usize,
    pending_erased: Option<u32>,
) -> Result<Sector> {
    if !address.is_multiple_of(4) || !data_len.is_multiple_of(4) {
        bail!("write address 0x{address:08x} and length {data_len} must be 4-byte aligned");
    }
    let sector = find_exact_sector(address)?;
    if pending_erased != Some(sector.start) {
        bail!(
            "refusing write to sector {} at 0x{:08x}: sector was not immediately erased beforehand (pending={:?})",
            sector.index,
            sector.start,
            pending_erased
        );
    }
    if data_len != sector.len as usize {
        bail!(
            "write to sector {} at 0x{:08x} requires full sector length {} bytes, got {} bytes",
            sector.index,
            sector.start,
            sector.len,
            data_len
        );
    }
    Ok(sector)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_f407vg_physical_signature() {
        let (dev, rev, flash) = validate_target_signature(0x1001_6413, 1024).unwrap();
        assert_eq!(dev, 0x0413);
        assert_eq!(rev, 0x1001);
        assert_eq!(flash, 1024);

        assert!(validate_target_signature(0x1001_6411, 1024).is_err());
        assert!(validate_target_signature(0x1001_6413, 512).is_err());
    }

    #[test]
    fn enforces_read_bounds_and_flash_window() {
        assert!(validate_read_range(0x0800_0000, 16 * 1024).is_ok());
        assert!(validate_read_range(0x080E_0000, 128 * 1024).is_ok());
        assert!(validate_read_range(0x0800_0000, 0).is_err());
        assert!(validate_read_range(0x0800_0000, 128 * 1024 + 1).is_err());
        assert!(validate_read_range(0x07FF_FFFC, 16).is_err());
        assert!(validate_read_range(0x080E_0004, 128 * 1024).is_err());
    }

    #[test]
    fn aligned_reads_cover_odd_byte_ranges_without_crossing_flash_end() {
        assert_eq!(
            aligned_read(FLASH_BASE + 1, 1).unwrap(),
            (u64::from(FLASH_BASE), 1, 1)
        );
        assert_eq!(
            aligned_read(FLASH_END - 3, 3).unwrap(),
            (u64::from(FLASH_END - 4), 1, 1)
        );
        assert_eq!(
            aligned_read(FLASH_BASE + 3, MAX_READ_LEN).unwrap(),
            (u64::from(FLASH_BASE), MAX_READ_LEN / 4 + 1, 3)
        );
        assert!(aligned_read(FLASH_END - 1, 2).is_err());
        assert!(aligned_read(FLASH_BASE - 1, 1).is_err());
    }

    #[test]
    fn enforces_exact_sector_and_prior_erase_for_write() {
        assert!(find_exact_sector(0x0800_0000).is_ok());
        assert!(find_exact_sector(0x0800_0100).is_err());
        assert!(find_exact_sector(0x0810_0000).is_err());

        assert!(validate_sector_write(0x0800_0000, 16 * 1024, Some(0x0800_0000)).is_ok());
        assert!(validate_sector_write(0x0800_0000, 16 * 1024, None).is_err());
        assert!(validate_sector_write(0x0800_0000, 16 * 1024, Some(0x0800_4000)).is_err());
        assert!(validate_sector_write(0x0800_0000, 4096, Some(0x0800_0000)).is_err());
    }
}
