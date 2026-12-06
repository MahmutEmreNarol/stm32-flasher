use anyhow::{anyhow, bail, Context, Result};
use std::time::{Duration, Instant};

pub const STM32_DFU_VID: u16 = 0x0483;
pub const STM32_DFU_PID: u16 = 0xdf11;

const USB_CLASS_APPLICATION_SPECIFIC: u8 = 0xfe;
const USB_SUBCLASS_DFU: u8 = 0x01;
const USB_PROTOCOL_DFU_MODE: u8 = 0x02;
const INTERNAL_FLASH_ALT_SETTING: u8 = 0x00;

const DFU_FUNC_DESC_TYPE: u8 = 0x21;
const DFU_FUNC_DESC_MIN_LEN: usize = 9;
const DFU_ATTR_CAN_DNLOAD: u8 = 0x01;
const DFU_ATTR_CAN_UPLOAD: u8 = 0x02;
const DFUSE_BCD_VERSION: u16 = 0x011a;

const DFU_REQ_OUT: u8 = 0x21;
const DFU_REQ_IN: u8 = 0xa1;

const DFU_DNLOAD: u8 = 0x01;
const DFU_UPLOAD: u8 = 0x02;
const DFU_GETSTATUS: u8 = 0x03;
const DFU_CLRSTATUS: u8 = 0x04;
const DFU_GETSTATE: u8 = 0x05;
const DFU_ABORT: u8 = 0x06;

const DFUSE_CMD_SET_ADDRESS_POINTER: u8 = 0x21;
const DFUSE_CMD_ERASE: u8 = 0x41;

const USB_TRANSFER_TIMEOUT: Duration = Duration::from_secs(5);
const OPERATION_TOTAL_TIMEOUT: Duration = Duration::from_secs(60);
const MAX_TRANSFER_BYTES_PER_CALL: usize = 128 * 1024;
const MIN_TRANSFER_SIZE: usize = 8;
const MAX_TRANSFER_SIZE: usize = 4096;

const INTERNAL_FLASH_START: u32 = 0x0800_0000;
const INTERNAL_FLASH_END_EXCLUSIVE: u32 = 0x0810_0000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceInfo {
    pub bus: u8,
    pub address: u8,
    pub serial: Option<String>,
    pub layout: String,
    pub transfer_size: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum DfuStatus {
    Ok = 0x00,
    ErrTarget = 0x01,
    ErrFile = 0x02,
    ErrWrite = 0x03,
    ErrErase = 0x04,
    ErrCheckErased = 0x05,
    ErrProg = 0x06,
    ErrVerify = 0x07,
    ErrAddress = 0x08,
    ErrNotDone = 0x09,
    ErrFirmware = 0x0a,
    ErrVendor = 0x0b,
    ErrUsbr = 0x0c,
    ErrPor = 0x0d,
    ErrUnknown = 0x0e,
    ErrStalledPkt = 0x0f,
}

impl DfuStatus {
    fn from_u8(val: u8) -> Result<Self> {
        match val {
            0x00 => Ok(Self::Ok),
            0x01 => Ok(Self::ErrTarget),
            0x02 => Ok(Self::ErrFile),
            0x03 => Ok(Self::ErrWrite),
            0x04 => Ok(Self::ErrErase),
            0x05 => Ok(Self::ErrCheckErased),
            0x06 => Ok(Self::ErrProg),
            0x07 => Ok(Self::ErrVerify),
            0x08 => Ok(Self::ErrAddress),
            0x09 => Ok(Self::ErrNotDone),
            0x0a => Ok(Self::ErrFirmware),
            0x0b => Ok(Self::ErrVendor),
            0x0c => Ok(Self::ErrUsbr),
            0x0d => Ok(Self::ErrPor),
            0x0e => Ok(Self::ErrUnknown),
            0x0f => Ok(Self::ErrStalledPkt),
            other => bail!("Invalid or corrupt DFU bStatus byte: 0x{other:02x}"),
        }
    }

    fn description(self) -> &'static str {
        match self {
            Self::Ok => "No error condition is present",
            Self::ErrTarget => "File is not targeted for use by this device",
            Self::ErrFile => "File is for this device but fails a vendor-specific verification test",
            Self::ErrWrite => "Device is unable to write memory",
            Self::ErrErase => "Memory erase function failed",
            Self::ErrCheckErased => "Memory erase check failed",
            Self::ErrProg => "Program memory function failed",
            Self::ErrVerify => "Programmed memory failed verification",
            Self::ErrAddress => "Cannot program memory due to received address that is out of range",
            Self::ErrNotDone => "Received DFU_DNLOAD with wLength = 0, but device does not think it has all data yet",
            Self::ErrFirmware => "Device firmware is corrupt; cannot return to non-DFU operations",
            Self::ErrVendor => "iString indicates a vendor-specific error (possibly read/write protection active)",
            Self::ErrUsbr => "Device detected unexpected USB reset signaling",
            Self::ErrPor => "Device detected unexpected power on reset",
            Self::ErrUnknown => "Something went wrong, but the device does not know what it was",
            Self::ErrStalledPkt => "Device stalled an unexpected request",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum DfuState {
    AppIdle = 0,
    AppDetach = 1,
    DfuIdle = 2,
    DfuDnloadSync = 3,
    DfuDnbusy = 4,
    DfuDnloadIdle = 5,
    DfuManifestSync = 6,
    DfuManifest = 7,
    DfuManifestWaitReset = 8,
    DfuUploadIdle = 9,
    DfuError = 10,
}

impl DfuState {
    fn from_u8(val: u8) -> Result<Self> {
        match val {
            0 => Ok(Self::AppIdle),
            1 => Ok(Self::AppDetach),
            2 => Ok(Self::DfuIdle),
            3 => Ok(Self::DfuDnloadSync),
            4 => Ok(Self::DfuDnbusy),
            5 => Ok(Self::DfuDnloadIdle),
            6 => Ok(Self::DfuManifestSync),
            7 => Ok(Self::DfuManifest),
            8 => Ok(Self::DfuManifestWaitReset),
            9 => Ok(Self::DfuUploadIdle),
            10 => Ok(Self::DfuError),
            other => bail!("Invalid or corrupt DFU bState byte: {other} (0x{other:02x})"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct StatusResponse {
    status: DfuStatus,
    poll_timeout_ms: u32,
    state: DfuState,
    i_string: u8,
}

impl StatusResponse {
    fn parse(bytes: &[u8]) -> Result<Self> {
        if bytes.len() != 6 {
            bail!(
                "Corrupt DFU_GETSTATUS response length: expected 6 bytes, got {}",
                bytes.len()
            );
        }
        let status = DfuStatus::from_u8(bytes[0])?;
        let poll_timeout_ms =
            (bytes[1] as u32) | ((bytes[2] as u32) << 8) | ((bytes[3] as u32) << 16);
        let state = DfuState::from_u8(bytes[4])?;
        let i_string = bytes[5];
        Ok(Self {
            status,
            poll_timeout_ms,
            state,
            i_string,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FunctionalDescriptor {
    bm_attributes: u8,
    detach_timeout: u16,
    transfer_size: u16,
    bcd_dfu: u16,
}

impl FunctionalDescriptor {
    fn find_and_parse(extra_blobs: &[&[u8]]) -> Result<Self> {
        for extra in extra_blobs {
            let mut offset = 0usize;
            while offset + 2 <= extra.len() {
                let len = extra[offset] as usize;
                let desc_type = extra[offset + 1];
                if len < 2 || offset + len > extra.len() {
                    break;
                }
                if desc_type == DFU_FUNC_DESC_TYPE {
                    if len < DFU_FUNC_DESC_MIN_LEN {
                        bail!(
                            "Corrupt DFU functional descriptor: length {} is shorter than minimum {}",
                            len,
                            DFU_FUNC_DESC_MIN_LEN
                        );
                    }
                    let slice = &extra[offset..offset + len];
                    let bm_attributes = slice[2];
                    let detach_timeout = u16::from_le_bytes([slice[3], slice[4]]);
                    let transfer_size = u16::from_le_bytes([slice[5], slice[6]]);
                    let bcd_dfu = u16::from_le_bytes([slice[7], slice[8]]);
                    return Ok(Self {
                        bm_attributes,
                        detach_timeout,
                        transfer_size,
                        bcd_dfu,
                    });
                }
                offset += len;
            }
        }
        bail!("Missing DFU functional descriptor (0x21) in USB configuration/interface descriptors")
    }

    fn validate(&self) -> Result<usize> {
        if self.bcd_dfu != DFUSE_BCD_VERSION {
            bail!(
                "Unsupported DFU version bcdDFU=0x{:04x} (expected DfuSe 0x{:04x})",
                self.bcd_dfu,
                DFUSE_BCD_VERSION
            );
        }
        if (self.bm_attributes & DFU_ATTR_CAN_DNLOAD) == 0 {
            bail!(
                "DFU functional descriptor bmAttributes=0x{:02x} does not support download (bitCanDnload=0)",
                self.bm_attributes
            );
        }
        if (self.bm_attributes & DFU_ATTR_CAN_UPLOAD) == 0 {
            bail!(
                "DFU functional descriptor bmAttributes=0x{:02x} does not support upload (bitCanUpload=0)",
                self.bm_attributes
            );
        }
        let transfer_size = self.transfer_size as usize;
        if !(MIN_TRANSFER_SIZE..=MAX_TRANSFER_SIZE).contains(&transfer_size)
            || !transfer_size.is_multiple_of(4)
        {
            bail!(
                "Invalid DFU wTransferSize={} (must be between {} and {} bytes and divisible by four)",
                transfer_size,
                MIN_TRANSFER_SIZE,
                MAX_TRANSFER_SIZE
            );
        }
        Ok(transfer_size)
    }
}

pub(crate) trait Transport {
    fn control_in(
        &mut self,
        request: u8,
        value: u16,
        index: u16,
        buf: &mut [u8],
        timeout: Duration,
    ) -> Result<usize>;

    fn control_out(
        &mut self,
        request: u8,
        value: u16,
        index: u16,
        buf: &[u8],
        timeout: Duration,
    ) -> Result<usize>;

    fn sleep(&mut self, duration: Duration);
}

struct RusbTransport {
    handle: rusb::DeviceHandle<rusb::GlobalContext>,
    interface_number: u8,
}

impl Drop for RusbTransport {
    fn drop(&mut self) {
        let _ = self.handle.release_interface(self.interface_number);
    }
}

impl Transport for RusbTransport {
    fn control_in(
        &mut self,
        request: u8,
        value: u16,
        index: u16,
        buf: &mut [u8],
        timeout: Duration,
    ) -> Result<usize> {
        self.handle
            .read_control(DFU_REQ_IN, request, value, index, buf, timeout)
            .with_context(|| {
                format!(
                    "USB DFU control IN transfer failed (bRequest=0x{request:02x}, wValue=0x{value:04x}, wIndex={index})"
                )
            })
    }

    fn control_out(
        &mut self,
        request: u8,
        value: u16,
        index: u16,
        buf: &[u8],
        timeout: Duration,
    ) -> Result<usize> {
        self.handle
            .write_control(DFU_REQ_OUT, request, value, index, buf, timeout)
            .with_context(|| {
                format!(
                    "USB DFU control OUT transfer failed (bRequest=0x{request:02x}, wValue=0x{value:04x}, wIndex={index}, len={})",
                    buf.len()
                )
            })
    }

    fn sleep(&mut self, duration: Duration) {
        if !duration.is_zero() {
            std::thread::sleep(duration);
        }
    }
}

pub(crate) struct Dfu<T: Transport> {
    transport: T,
    interface_number: u16,
    info: DeviceInfo,
}

impl<T: Transport> Dfu<T> {
    pub(crate) fn new(transport: T, interface_number: u16, info: DeviceInfo) -> Result<Self> {
        if !(MIN_TRANSFER_SIZE..=MAX_TRANSFER_SIZE).contains(&info.transfer_size) {
            bail!(
                "Invalid transfer_size {} in DeviceInfo (expected {}..={})",
                info.transfer_size,
                MIN_TRANSFER_SIZE,
                MAX_TRANSFER_SIZE
            );
        }
        let mut dfu = Self {
            transport,
            interface_number,
            info,
        };
        dfu.normalize_initial_state(Instant::now() + OPERATION_TOTAL_TIMEOUT)?;
        Ok(dfu)
    }

    pub(crate) fn info(&self) -> &DeviceInfo {
        &self.info
    }

    #[cfg(test)]
    pub(crate) fn into_transport(self) -> T {
        self.transport
    }

    fn remaining_usb_timeout(deadline: Instant) -> Result<Duration> {
        let now = Instant::now();
        if now >= deadline {
            bail!("DFU operation timed out (exceeded 60s total operation deadline)");
        }
        Ok((deadline - now).min(USB_TRANSFER_TIMEOUT))
    }

    fn sleep_bounded(&mut self, poll_timeout_ms: u32, deadline: Instant) -> Result<()> {
        if poll_timeout_ms == 0 {
            return Ok(());
        }
        let wait_dur = Duration::from_millis(u64::from(poll_timeout_ms));
        let now = Instant::now();
        if now >= deadline {
            bail!("DFU operation timed out before poll wait of {poll_timeout_ms}ms");
        }
        let remaining = deadline - now;
        if wait_dur > remaining {
            bail!(
                "DFU bwPollTimeout ({poll_timeout_ms}ms) exceeds remaining operation deadline ({}ms)",
                remaining.as_millis()
            );
        }
        self.transport.sleep(wait_dur);
        Ok(())
    }

    fn get_status_raw(&mut self, deadline: Instant) -> Result<StatusResponse> {
        let timeout = Self::remaining_usb_timeout(deadline)?;
        let mut buf = [0u8; 6];
        let read_len = self.transport.control_in(
            DFU_GETSTATUS,
            0,
            self.interface_number,
            &mut buf,
            timeout,
        )?;
        if read_len != 6 {
            bail!(
                "Short or corrupt DFU_GETSTATUS transfer: expected 6 bytes, received {read_len} bytes"
            );
        }
        StatusResponse::parse(&buf)
    }

    #[allow(dead_code)]
    fn get_state_raw(&mut self, deadline: Instant) -> Result<DfuState> {
        let timeout = Self::remaining_usb_timeout(deadline)?;
        let mut buf = [0u8; 1];
        let read_len =
            self.transport
                .control_in(DFU_GETSTATE, 0, self.interface_number, &mut buf, timeout)?;
        if read_len != 1 {
            bail!(
                "Short or corrupt DFU_GETSTATE transfer: expected 1 byte, received {read_len} bytes"
            );
        }
        DfuState::from_u8(buf[0])
    }

    fn clear_status(&mut self, deadline: Instant) -> Result<()> {
        let timeout = Self::remaining_usb_timeout(deadline)?;
        let written =
            self.transport
                .control_out(DFU_CLRSTATUS, 0, self.interface_number, &[], timeout)?;
        if written != 0 {
            bail!("Unexpected non-zero return length ({written}) from DFU_CLRSTATUS");
        }
        Ok(())
    }

    fn abort(&mut self, deadline: Instant) -> Result<()> {
        let timeout = Self::remaining_usb_timeout(deadline)?;
        let written =
            self.transport
                .control_out(DFU_ABORT, 0, self.interface_number, &[], timeout)?;
        if written != 0 {
            bail!("Unexpected non-zero return length ({written}) from DFU_ABORT");
        }
        Ok(())
    }

    fn abort_to_idle(&mut self, deadline: Instant) -> Result<()> {
        self.abort(deadline)?;
        let status = self.get_status_raw(deadline)?;
        Self::ensure_status_ok(status, "after DFU_ABORT")?;
        if status.state != DfuState::DfuIdle {
            bail!(
                "Device failed to enter dfuIDLE after DFU_ABORT: state is {:?}",
                status.state
            );
        }
        Ok(())
    }

    fn ensure_status_ok(resp: StatusResponse, context_msg: &str) -> Result<()> {
        if resp.status != DfuStatus::Ok || resp.state == DfuState::DfuError {
            bail!(
                "DFU error {}: status={:?} ({}), state={:?}, iString={}",
                context_msg,
                resp.status,
                resp.status.description(),
                resp.state,
                resp.i_string
            );
        }
        Ok(())
    }

    fn normalize_initial_state(&mut self, deadline: Instant) -> Result<()> {
        let mut status = self.get_status_raw(deadline)?;

        // CLRSTATUS is permitted ONLY for clearing an initial error upon open.
        if status.state == DfuState::DfuError || status.status != DfuStatus::Ok {
            self.clear_status(deadline)?;
            status = self.get_status_raw(deadline)?;
            Self::ensure_status_ok(status, "after initial DFU_CLRSTATUS")?;
        }

        match status.state {
            DfuState::DfuIdle => Ok(()),
            DfuState::DfuDnloadIdle | DfuState::DfuUploadIdle | DfuState::DfuDnloadSync => {
                self.abort_to_idle(deadline)
            }
            other => bail!(
                "Cannot initialize DFU session from unexpected device state {:?}",
                other
            ),
        }
    }

    fn ensure_idle(&mut self, deadline: Instant) -> Result<()> {
        let status = self.get_status_raw(deadline)?;
        Self::ensure_status_ok(status, "checking idle state")?;
        match status.state {
            DfuState::DfuIdle => Ok(()),
            DfuState::DfuDnloadIdle | DfuState::DfuUploadIdle => self.abort_to_idle(deadline),
            other => bail!(
                "Expected DFU device in dfuIDLE (or abortable idle), found {:?}",
                other
            ),
        }
    }

    fn dnload_and_wait_idle(
        &mut self,
        block_num: u16,
        payload: &[u8],
        context_msg: &str,
        deadline: Instant,
    ) -> Result<()> {
        let timeout = Self::remaining_usb_timeout(deadline)?;
        let written = self.transport.control_out(
            DFU_DNLOAD,
            block_num,
            self.interface_number,
            payload,
            timeout,
        )?;
        if written != payload.len() {
            bail!(
                "Short DFU_DNLOAD transfer ({}): expected {} bytes, wrote {} bytes",
                context_msg,
                payload.len(),
                written
            );
        }

        // Per AN3156, GETSTATUS triggers the download operation and returns bwPollTimeout.
        loop {
            let status = self.get_status_raw(deadline)?;
            Self::ensure_status_ok(status, context_msg)?;

            // Respect 24-bit bwPollTimeout bounded by overall deadline.
            self.sleep_bounded(status.poll_timeout_ms, deadline)?;

            match status.state {
                DfuState::DfuDnloadIdle => return Ok(()),
                DfuState::DfuDnbusy | DfuState::DfuDnloadSync => {
                    // Continue polling GETSTATUS until the device reaches dfuDNLOAD-IDLE.
                    continue;
                }
                other => {
                    bail!(
                        "Unexpected DFU state {:?} during {} (expected dfuDNBUSY or dfuDNLOAD-IDLE)",
                        other,
                        context_msg
                    );
                }
            }
        }
    }

    fn set_address_pointer(&mut self, address: u32, deadline: Instant) -> Result<()> {
        let addr_bytes = address.to_le_bytes();
        let cmd = [
            DFUSE_CMD_SET_ADDRESS_POINTER,
            addr_bytes[0],
            addr_bytes[1],
            addr_bytes[2],
            addr_bytes[3],
        ];
        self.dnload_and_wait_idle(0, &cmd, "SetAddressPointer (0x21)", deadline)
    }

    fn validate_internal_flash_range(address: u32, length: usize) -> Result<()> {
        let end = address
            .checked_add(length as u32)
            .ok_or_else(|| anyhow!("Address overflow for address 0x{address:08x} + {length}"))?;
        if address < INTERNAL_FLASH_START || end > INTERNAL_FLASH_END_EXCLUSIVE {
            bail!(
                "Address range 0x{address:08x}..0x{end:08x} is outside STM32F407VG internal flash (0x{INTERNAL_FLASH_START:08x}..0x{INTERNAL_FLASH_END_EXCLUSIVE:08x}); option bytes and non-flash regions are forbidden"
            );
        }
        Ok(())
    }

    pub(crate) fn erase_sector(&mut self, address: u32) -> Result<()> {
        Self::validate_internal_flash_range(address, 1)?;
        if !crate::image::sectors()
            .iter()
            .any(|sector| sector.start == address)
        {
            bail!("Erase address must be the start of an STM32F407VG flash sector");
        }
        let deadline = Instant::now() + OPERATION_TOTAL_TIMEOUT;

        self.ensure_idle(deadline)?;

        let addr_bytes = address.to_le_bytes();
        // Strictly 5-byte sector erase command (0x41 + 4-byte LE address).
        // Mass erase (1-byte 0x41) and Read Unprotect (0x92) are NEVER constructed.
        let cmd = [
            DFUSE_CMD_ERASE,
            addr_bytes[0],
            addr_bytes[1],
            addr_bytes[2],
            addr_bytes[3],
        ];
        debug_assert_eq!(cmd.len(), 5);

        self.dnload_and_wait_idle(0, &cmd, "EraseSector (0x41)", deadline)?;
        self.abort_to_idle(deadline)?;
        Ok(())
    }

    pub(crate) fn read(&mut self, address: u32, length: usize) -> Result<Vec<u8>> {
        if length == 0 {
            bail!("Read length must be greater than 0");
        }
        if length > MAX_TRANSFER_BYTES_PER_CALL {
            bail!(
                "Read length {} exceeds maximum allowed per call ({} bytes)",
                length,
                MAX_TRANSFER_BYTES_PER_CALL
            );
        }
        Self::validate_internal_flash_range(address, length)?;

        let deadline = Instant::now() + OPERATION_TOTAL_TIMEOUT;
        self.ensure_idle(deadline)?;

        // Set address pointer in download mode, then ABORT to dfuIDLE before switching to upload.
        self.set_address_pointer(address, deadline)?;
        self.abort_to_idle(deadline)?;

        let transfer_size = self.info.transfer_size;
        let mut output = Vec::with_capacity(length);
        let mut chunk_index: usize = 0;

        while output.len() < length {
            let block_num_usize = 2usize
                .checked_add(chunk_index)
                .ok_or_else(|| anyhow!("Block number overflow during read"))?;
            let block_num = u16::try_from(block_num_usize)
                .context("DFU wValue block number exceeded u16::MAX during read")?;

            let expected_offset = (block_num as usize - 2) * transfer_size;
            debug_assert_eq!(expected_offset, output.len());

            let remaining = length - output.len();
            let req_len = remaining.min(transfer_size);
            let mut chunk_buf = vec![0u8; req_len];

            let timeout = Self::remaining_usb_timeout(deadline)?;
            let got = self.transport.control_in(
                DFU_UPLOAD,
                block_num,
                self.interface_number,
                &mut chunk_buf,
                timeout,
            )?;

            if got != req_len {
                bail!(
                    "Short or corrupt DFU_UPLOAD transfer at block {} (address 0x{:08x}): expected {} bytes, got {} bytes",
                    block_num,
                    address + expected_offset as u32,
                    req_len,
                    got
                );
            }

            output.extend_from_slice(&chunk_buf);
            chunk_index += 1;
        }

        // Return from dfuUPLOAD-IDLE to dfuIDLE via DFU_ABORT.
        self.abort_to_idle(deadline)?;
        Ok(output)
    }

    pub(crate) fn write(&mut self, address: u32, data: &[u8]) -> Result<()> {
        if !address.is_multiple_of(4) || !data.len().is_multiple_of(4) {
            bail!("Flash writes require a four-byte aligned address and length");
        }
        if data.is_empty() {
            bail!("Write data must not be empty");
        }
        if data.len() > MAX_TRANSFER_BYTES_PER_CALL {
            bail!(
                "Write length {} exceeds maximum allowed per call ({} bytes)",
                data.len(),
                MAX_TRANSFER_BYTES_PER_CALL
            );
        }
        Self::validate_internal_flash_range(address, data.len())?;

        let deadline = Instant::now() + OPERATION_TOTAL_TIMEOUT;
        self.ensure_idle(deadline)?;

        // Set initial base address via block 0 command 0x21.
        self.set_address_pointer(address, deadline)?;

        let transfer_size = self.info.transfer_size;
        for (chunk_index, chunk) in data.chunks(transfer_size).enumerate() {
            let block_num_usize = 2usize
                .checked_add(chunk_index)
                .ok_or_else(|| anyhow!("Block number overflow during write"))?;
            let block_num = u16::try_from(block_num_usize)
                .context("DFU wValue block number exceeded u16::MAX during write")?;

            let expected_offset = (block_num as usize - 2) * transfer_size;
            debug_assert_eq!(expected_offset, chunk_index * transfer_size);

            self.dnload_and_wait_idle(block_num, chunk, "WriteChunk", deadline)?;
        }

        self.abort_to_idle(deadline)?;
        Ok(())
    }
}

struct DiscoveredDfuCandidate {
    device: rusb::Device<rusb::GlobalContext>,
    interface_number: u8,
    i_interface: Option<u8>,
    i_serial: Option<u8>,
    transfer_size: usize,
    bus: u8,
    address: u8,
}

fn format_usb_open_error(err: rusb::Error, bus: u8, address: u8) -> anyhow::Error {
    match err {
        rusb::Error::Access => anyhow!(
            "Permission denied opening STM32 DFU device on USB bus {:03} address {:03} (VID 0483:PID df11). \
             Configure a udev rule granting access to 0483:df11 or run with appropriate USB permissions.",
            bus,
            address
        ),
        other => anyhow!(
            "Failed to open STM32 DFU device on USB bus {:03} address {:03}: {}",
            bus,
            address,
            other
        ),
    }
}

fn read_usb_string_ascii(
    handle: &rusb::DeviceHandle<rusb::GlobalContext>,
    index: u8,
    label: &str,
) -> Result<String> {
    if index == 0 {
        bail!("Missing USB string descriptor index (0) for {label}");
    }
    match handle.read_string_descriptor_ascii(index) {
        Ok(s) => {
            let trimmed = s.trim().to_string();
            if trimmed.is_empty() {
                bail!("Empty USB string descriptor (index {index}) for {label}");
            }
            Ok(trimmed)
        }
        Err(rusb::Error::Access) => bail!(
            "Permission denied reading USB {label} string descriptor (index {index}). \
             Check udev rules / USB permissions for VID 0483:PID df11."
        ),
        Err(e) => bail!("Failed to read USB {label} string descriptor (index {index}): {e}"),
    }
}

fn is_internal_flash_layout(layout: &str) -> bool {
    let lower = layout.to_ascii_lowercase();
    lower.starts_with("@internal flash") && layout.contains('/')
}

fn discover_dfu_candidates() -> Result<Vec<DiscoveredDfuCandidate>> {
    let devices = rusb::devices().context(
        "Failed to enumerate USB devices via libusb/rusb. Ensure USB subsystem is accessible.",
    )?;

    let mut candidates = Vec::new();

    for device in devices.iter() {
        let dev_desc = match device.device_descriptor() {
            Ok(d) => d,
            Err(_) => continue,
        };

        if dev_desc.vendor_id() != STM32_DFU_VID || dev_desc.product_id() != STM32_DFU_PID {
            continue;
        }

        let config_desc = match device.active_config_descriptor() {
            Ok(c) => c,
            Err(_) => match device.config_descriptor(0) {
                Ok(c) => c,
                Err(_) => continue,
            },
        };

        for interface in config_desc.interfaces() {
            let alternates: Vec<_> = interface.descriptors().collect();
            // The functional descriptor can follow the LAST alternate setting
            // (OTP/option bytes), even though Internal Flash is alternate zero.
            // libusb associates that descriptor with that last alternate.
            let mut extra_blobs: Vec<&[u8]> = alternates.iter().map(|alt| alt.extra()).collect();
            extra_blobs.push(config_desc.extra());
            for intf_desc in &alternates {
                if intf_desc.class_code() == USB_CLASS_APPLICATION_SPECIFIC
                    && intf_desc.sub_class_code() == USB_SUBCLASS_DFU
                    && intf_desc.protocol_code() == USB_PROTOCOL_DFU_MODE
                    && intf_desc.setting_number() == INTERNAL_FLASH_ALT_SETTING
                {
                    let func_desc = FunctionalDescriptor::find_and_parse(&extra_blobs)
                        .with_context(|| {
                            format!(
                                "Device on bus {:03} address {:03} (0483:df11) has invalid DFU functional descriptor",
                                device.bus_number(),
                                device.address()
                            )
                        })?;
                    let transfer_size = func_desc.validate().with_context(|| {
                        format!(
                            "Device on bus {:03} address {:03} (0483:df11) failed DFU capability check",
                            device.bus_number(),
                            device.address()
                        )
                    })?;

                    candidates.push(DiscoveredDfuCandidate {
                        bus: device.bus_number(),
                        address: device.address(),
                        interface_number: intf_desc.interface_number(),
                        i_interface: intf_desc.description_string_index(),
                        i_serial: dev_desc.serial_number_string_index(),
                        transfer_size,
                        device: device.clone(),
                    });
                }
            }
        }
    }

    Ok(candidates)
}

pub fn list_devices() -> Result<Vec<DeviceInfo>> {
    let candidates = discover_dfu_candidates()?;
    let mut infos = Vec::with_capacity(candidates.len());

    for cand in candidates {
        // Informational only: open handle to read standard USB string descriptors,
        // without claiming any interface or issuing any DFU class control requests.
        let handle = cand
            .device
            .open()
            .map_err(|e| format_usb_open_error(e, cand.bus, cand.address))?;

        let layout_idx = cand.i_interface.ok_or_else(|| {
            anyhow!(
                "DFU interface alt 0 on bus {:03} address {:03} is missing iInterface memory-layout string index",
                cand.bus,
                cand.address
            )
        })?;
        let layout = read_usb_string_ascii(&handle, layout_idx, "memory-layout (iInterface)")?;
        if !is_internal_flash_layout(&layout) {
            bail!(
                "DFU alternate setting 0 on bus {:03} address {:03} is not Internal Flash (got layout {:?})",
                cand.bus,
                cand.address,
                layout
            );
        }

        let serial = match cand.i_serial {
            Some(idx) if idx != 0 => handle
                .read_string_descriptor_ascii(idx)
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
            _ => None,
        };

        infos.push(DeviceInfo {
            bus: cand.bus,
            address: cand.address,
            serial,
            layout,
            transfer_size: cand.transfer_size,
        });
    }

    Ok(infos)
}

pub struct UsbDfu {
    inner: Dfu<RusbTransport>,
}

impl UsbDfu {
    pub fn open(serial: Option<&str>) -> Result<Self> {
        let candidates = discover_dfu_candidates()?;
        if candidates.is_empty() {
            bail!(
                "No STM32 DFU device (VID 0483:PID df11, DFU mode alt 0) found. \
                 Ensure the board is connected, BOOT0=1 (and BOOT1=0), and reset into the system bootloader."
            );
        }

        let requested_serial = serial.map(str::trim).filter(|s| !s.is_empty());
        if serial.is_some() && requested_serial.is_none() {
            bail!("Provided serial selector must not be empty");
        }

        let mut matched: Vec<(
            DiscoveredDfuCandidate,
            rusb::DeviceHandle<rusb::GlobalContext>,
            DeviceInfo,
        )> = Vec::new();

        for cand in candidates {
            let handle = cand
                .device
                .open()
                .map_err(|e| format_usb_open_error(e, cand.bus, cand.address))?;

            let layout_idx = cand.i_interface.ok_or_else(|| {
                anyhow!(
                    "DFU interface alt 0 on bus {:03} address {:03} is missing iInterface memory-layout string index",
                    cand.bus,
                    cand.address
                )
            })?;
            let layout = read_usb_string_ascii(&handle, layout_idx, "memory-layout (iInterface)")?;
            if !is_internal_flash_layout(&layout) {
                bail!(
                    "DFU alternate setting 0 on bus {:03} address {:03} does not describe Internal Flash: {:?}",
                    cand.bus,
                    cand.address,
                    layout
                );
            }

            let dev_serial = match (requested_serial, cand.i_serial) {
                (Some(_), Some(idx)) if idx != 0 => Some(read_usb_string_ascii(
                    &handle,
                    idx,
                    "serial number (iSerialNumber)",
                )?),
                (Some(_), _) => {
                    bail!(
                        "DFU device on bus {:03} address {:03} has no serial number descriptor while serial selector was requested",
                        cand.bus,
                        cand.address
                    );
                }
                (None, Some(idx)) if idx != 0 => handle
                    .read_string_descriptor_ascii(idx)
                    .ok()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty()),
                (None, _) => None,
            };

            if let Some(target_serial) = requested_serial {
                if dev_serial.as_deref() != Some(target_serial) {
                    continue;
                }
            }

            let info = DeviceInfo {
                bus: cand.bus,
                address: cand.address,
                serial: dev_serial,
                layout,
                transfer_size: cand.transfer_size,
            };
            matched.push((cand, handle, info));
        }

        if matched.is_empty() {
            if let Some(target_serial) = requested_serial {
                bail!(
                    "No STM32 DFU device (0483:df11) matched requested serial {:?}. Run list_devices to inspect connected boards.",
                    target_serial
                );
            } else {
                bail!("No matching STM32 DFU device (0483:df11) found.");
            }
        }

        if matched.len() > 1 {
            let summary: Vec<String> = matched
                .iter()
                .map(|(_, _, info)| {
                    format!(
                        "bus {:03} addr {:03} (serial={})",
                        info.bus,
                        info.address,
                        info.serial.as_deref().unwrap_or("<none>")
                    )
                })
                .collect();
            bail!(
                "Ambiguous: multiple ({}) STM32 DFU devices matched [{}]. Specify a unique --serial selector.",
                matched.len(),
                summary.join(", ")
            );
        }

        let (cand, handle, info) = matched.pop().expect("matched length checked == 1");

        // Reject incompatible geometry before claiming/changing DFU state.
        crate::image::validate_layout(&info.layout)?;

        // Do NOT detach kernel drivers automatically per safety contract.
        handle
            .claim_interface(cand.interface_number)
            .map_err(|e| match e {
                rusb::Error::Access => anyhow!(
                    "Permission denied claiming DFU interface {} on bus {:03} address {:03}. Check udev rules / permissions.",
                    cand.interface_number,
                    info.bus,
                    info.address
                ),
                rusb::Error::Busy => anyhow!(
                    "DFU interface {} on bus {:03} address {:03} is busy (claimed by another process or kernel driver).",
                    cand.interface_number,
                    info.bus,
                    info.address
                ),
                other => anyhow!(
                    "Failed to claim DFU interface {} on bus {:03} address {:03}: {}",
                    cand.interface_number,
                    info.bus,
                    info.address,
                    other
                ),
            })?;

        let transport = RusbTransport {
            handle,
            interface_number: cand.interface_number,
        };

        transport
            .handle
            .set_alternate_setting(cand.interface_number, INTERNAL_FLASH_ALT_SETTING)
            .with_context(|| {
                format!(
                    "Failed to select DFU alternate setting 0 (Internal Flash) on interface {} (bus {:03} address {:03})",
                    cand.interface_number, info.bus, info.address
                )
            })?;

        let inner = Dfu::new(transport, u16::from(cand.interface_number), info)?;
        Ok(Self { inner })
    }

    pub fn info(&self) -> &DeviceInfo {
        self.inner.info()
    }

    pub fn read(&mut self, address: u32, length: usize) -> Result<Vec<u8>> {
        self.inner.read(address, length)
    }

    pub fn erase_sector(&mut self, address: u32) -> Result<()> {
        self.inner.erase_sector(address)
    }

    pub fn write(&mut self, address: u32, data: &[u8]) -> Result<()> {
        self.inner.write(address, data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    #[derive(Debug, Clone, PartialEq, Eq)]
    enum ExpectedStep {
        ControlIn {
            request: u8,
            value: u16,
            index: u16,
            expected_len: usize,
            response: Vec<u8>,
            return_len: Option<usize>,
        },
        ControlOut {
            request: u8,
            value: u16,
            index: u16,
            expected_payload: Vec<u8>,
            return_len: Option<usize>,
        },
    }

    struct ScriptedTransport {
        steps: VecDeque<ExpectedStep>,
        sleeps: Vec<Duration>,
        observed_outs: Vec<(u8, u16, Vec<u8>)>,
    }

    impl ScriptedTransport {
        fn new(steps: Vec<ExpectedStep>) -> Self {
            Self {
                steps: VecDeque::from(steps),
                sleeps: Vec::new(),
                observed_outs: Vec::new(),
            }
        }

        fn assert_finished(&self) {
            assert!(
                self.steps.is_empty(),
                "Unconsumed scripted transport steps remaining: {:?}",
                self.steps
            );
        }
    }

    impl Transport for ScriptedTransport {
        fn control_in(
            &mut self,
            request: u8,
            value: u16,
            index: u16,
            buf: &mut [u8],
            _timeout: Duration,
        ) -> Result<usize> {
            let step = self.steps.pop_front().ok_or_else(|| {
                anyhow!("Unexpected control_in: req=0x{request:02x}, val=0x{value:04x}")
            })?;
            match step {
                ExpectedStep::ControlIn {
                    request: exp_req,
                    value: exp_val,
                    index: exp_idx,
                    expected_len,
                    response,
                    return_len,
                } => {
                    assert_eq!(request, exp_req, "control_in request mismatch");
                    assert_eq!(value, exp_val, "control_in wValue mismatch");
                    assert_eq!(index, exp_idx, "control_in wIndex mismatch");
                    assert_eq!(buf.len(), expected_len, "control_in buffer length mismatch");
                    let copy_len = response.len().min(buf.len());
                    buf[..copy_len].copy_from_slice(&response[..copy_len]);
                    Ok(return_len.unwrap_or(response.len()))
                }
                other => panic!(
                    "Expected {:?}, but got control_in(req=0x{:02x}, val=0x{:04x})",
                    other, request, value
                ),
            }
        }

        fn control_out(
            &mut self,
            request: u8,
            value: u16,
            index: u16,
            buf: &[u8],
            _timeout: Duration,
        ) -> Result<usize> {
            self.observed_outs.push((request, value, buf.to_vec()));
            let step = self.steps.pop_front().ok_or_else(|| {
                anyhow!("Unexpected control_out: req=0x{request:02x}, val=0x{value:04x}")
            })?;
            match step {
                ExpectedStep::ControlOut {
                    request: exp_req,
                    value: exp_val,
                    index: exp_idx,
                    expected_payload,
                    return_len,
                } => {
                    assert_eq!(request, exp_req, "control_out request mismatch");
                    assert_eq!(value, exp_val, "control_out wValue mismatch");
                    assert_eq!(index, exp_idx, "control_out wIndex mismatch");
                    assert_eq!(
                        buf,
                        expected_payload.as_slice(),
                        "control_out payload mismatch"
                    );
                    Ok(return_len.unwrap_or(buf.len()))
                }
                other => panic!(
                    "Expected {:?}, but got control_out(req=0x{:02x}, val=0x{:04x}, len={})",
                    other,
                    request,
                    value,
                    buf.len()
                ),
            }
        }

        fn sleep(&mut self, duration: Duration) {
            self.sleeps.push(duration);
        }
    }

    fn status_step(status: u8, poll_ms: u32, state: u8) -> ExpectedStep {
        let b0 = (poll_ms & 0xff) as u8;
        let b1 = ((poll_ms >> 8) & 0xff) as u8;
        let b2 = ((poll_ms >> 16) & 0xff) as u8;
        ExpectedStep::ControlIn {
            request: DFU_GETSTATUS,
            value: 0,
            index: 0,
            expected_len: 6,
            response: vec![status, b0, b1, b2, state, 0],
            return_len: None,
        }
    }

    fn abort_step() -> ExpectedStep {
        ExpectedStep::ControlOut {
            request: DFU_ABORT,
            value: 0,
            index: 0,
            expected_payload: vec![],
            return_len: None,
        }
    }

    fn clrstatus_step() -> ExpectedStep {
        ExpectedStep::ControlOut {
            request: DFU_CLRSTATUS,
            value: 0,
            index: 0,
            expected_payload: vec![],
            return_len: None,
        }
    }

    fn dnload_step(value: u16, payload: Vec<u8>) -> ExpectedStep {
        ExpectedStep::ControlOut {
            request: DFU_DNLOAD,
            value,
            index: 0,
            expected_payload: payload,
            return_len: None,
        }
    }

    fn upload_step(value: u16, expected_len: usize, response: Vec<u8>) -> ExpectedStep {
        ExpectedStep::ControlIn {
            request: DFU_UPLOAD,
            value,
            index: 0,
            expected_len,
            response,
            return_len: None,
        }
    }

    fn sample_device_info(transfer_size: usize) -> DeviceInfo {
        DeviceInfo {
            bus: 1,
            address: 5,
            serial: Some("3574365C3135".to_string()),
            layout: "@Internal Flash  /0x08000000/04*016Kg,01*064Kg,07*128Kg".to_string(),
            transfer_size,
        }
    }

    #[test]
    fn test_functional_descriptor_parsing_and_validation() {
        // Valid DfuSe descriptor: length 9, type 0x21, attrs 0x0b (Dnload+Upload+Detach),
        // detach timeout 255, transfer size 2048 (0x0800), bcdDFU 0x011a
        let raw = [0x09u8, 0x21, 0x0b, 0xff, 0x00, 0x00, 0x08, 0x1a, 0x01];
        let desc = FunctionalDescriptor::find_and_parse(&[&raw]).unwrap();
        assert_eq!(desc.validate().unwrap(), 2048);

        // Wrong bcdDFU (0x0100 instead of 0x011a)
        let bad_bcd = [0x09u8, 0x21, 0x0b, 0xff, 0x00, 0x00, 0x08, 0x00, 0x01];
        let desc_bad_bcd = FunctionalDescriptor::find_and_parse(&[&bad_bcd]).unwrap();
        assert!(desc_bad_bcd.validate().is_err());

        // Missing upload bit
        let no_upload = [0x09u8, 0x21, 0x01, 0xff, 0x00, 0x00, 0x08, 0x1a, 0x01];
        let desc_no_up = FunctionalDescriptor::find_and_parse(&[&no_upload]).unwrap();
        assert!(desc_no_up.validate().is_err());
    }

    #[test]
    fn test_initial_error_cleared_and_aborted_to_idle() {
        let steps = vec![
            // Initial check sees dfuERROR (10) with status ErrVendor (0x0b)
            status_step(0x0b, 0, DfuState::DfuError as u8),
            // CLRSTATUS sent once on initial open
            clrstatus_step(),
            // Now in dfuDNLOAD-IDLE (5), so it must ABORT to dfuIDLE (2)
            status_step(0x00, 0, DfuState::DfuDnloadIdle as u8),
            abort_step(),
            status_step(0x00, 0, DfuState::DfuIdle as u8),
        ];

        let transport = ScriptedTransport::new(steps);
        let dfu = Dfu::new(transport, 0, sample_device_info(16)).unwrap();
        dfu.into_transport().assert_finished();
    }

    #[test]
    fn test_erase_sector_command_bytes_and_24bit_poll_timeout() {
        let sector_addr: u32 = 0x0800_4000;
        // 24-bit poll timeout: 0x000190 = 400ms (bytes: 0x90, 0x01, 0x00)
        let steps = vec![
            // Dfu::new initial state check -> dfuIDLE
            status_step(0x00, 0, DfuState::DfuIdle as u8),
            // erase_sector: ensure_idle
            status_step(0x00, 0, DfuState::DfuIdle as u8),
            // Erase command: block 0, [0x41, 0x00, 0x40, 0x00, 0x08]
            dnload_step(0, vec![0x41, 0x00, 0x40, 0x00, 0x08]),
            // First GETSTATUS returns dfuDNBUSY with 24-bit poll timeout = 400ms
            status_step(0x00, 400, DfuState::DfuDnbusy as u8),
            // Second GETSTATUS returns dfuDNLOAD-IDLE with 15ms timeout
            status_step(0x00, 15, DfuState::DfuDnloadIdle as u8),
            // ABORT back to dfuIDLE
            abort_step(),
            status_step(0x00, 0, DfuState::DfuIdle as u8),
        ];

        let transport = ScriptedTransport::new(steps);
        let mut dfu = Dfu::new(transport, 0, sample_device_info(16)).unwrap();
        dfu.erase_sector(sector_addr).unwrap();

        let transport = dfu.into_transport();
        transport.assert_finished();
        assert_eq!(
            transport.sleeps,
            vec![Duration::from_millis(400), Duration::from_millis(15)]
        );
        // Ensure no 1-byte 0x41 mass erase or 0x92 read-unprotect was ever sent
        for (req, _val, payload) in &transport.observed_outs {
            if *req == DFU_DNLOAD && !payload.is_empty() {
                assert_ne!(
                    payload.as_slice(),
                    &[0x41],
                    "Mass erase is strictly forbidden"
                );
                assert_ne!(payload[0], 0x92, "Read unprotect is strictly forbidden");
            }
        }
    }

    #[test]
    fn test_multi_chunk_read_addressing_and_abort_transitions() {
        let base_addr: u32 = 0x0800_8000;
        let transfer_size = 8usize;
        // Read 20 bytes -> 3 chunks: block 2 (8B), block 3 (8B), block 4 (4B)
        let data_b2 = vec![1, 2, 3, 4, 5, 6, 7, 8];
        let data_b3 = vec![9, 10, 11, 12, 13, 14, 15, 16];
        let data_b4 = vec![17, 18, 19, 20];

        let steps = vec![
            // Dfu::new initial check
            status_step(0x00, 0, DfuState::DfuIdle as u8),
            // read: ensure_idle
            status_step(0x00, 0, DfuState::DfuIdle as u8),
            // SetAddressPointer (block 0, 0x21 + LE 0x08008000)
            dnload_step(0, vec![0x21, 0x00, 0x80, 0x00, 0x08]),
            status_step(0x00, 1, DfuState::DfuDnloadIdle as u8),
            // ABORT before switching from download to upload
            abort_step(),
            status_step(0x00, 0, DfuState::DfuIdle as u8),
            // Upload chunks starting at wValue = 2
            upload_step(2, 8, data_b2.clone()),
            upload_step(3, 8, data_b3.clone()),
            upload_step(4, 4, data_b4.clone()),
            // Final ABORT to return to dfuIDLE
            abort_step(),
            status_step(0x00, 0, DfuState::DfuIdle as u8),
        ];

        let transport = ScriptedTransport::new(steps);
        let mut dfu = Dfu::new(transport, 0, sample_device_info(transfer_size)).unwrap();
        let read_back = dfu.read(base_addr, 20).unwrap();

        assert_eq!(read_back.len(), 20);
        assert_eq!(&read_back[0..8], data_b2.as_slice());
        assert_eq!(&read_back[8..16], data_b3.as_slice());
        assert_eq!(&read_back[16..20], data_b4.as_slice());
        dfu.into_transport().assert_finished();
    }

    #[test]
    fn test_multi_chunk_write_sequence() {
        let base_addr: u32 = 0x0801_0000;
        let transfer_size = 8usize;
        let payload: Vec<u8> = (0u8..20u8).collect(); // 8 + 8 + 4 bytes -> blocks 2, 3, 4

        let steps = vec![
            // Dfu::new initial check
            status_step(0x00, 0, DfuState::DfuIdle as u8),
            // write: ensure_idle
            status_step(0x00, 0, DfuState::DfuIdle as u8),
            // SetAddressPointer (block 0, 0x21 + LE 0x08010000)
            dnload_step(0, vec![0x21, 0x00, 0x00, 0x01, 0x08]),
            status_step(0x00, 2, DfuState::DfuDnloadIdle as u8),
            // Chunk 0 -> block 2 (offset 0)
            dnload_step(2, payload[0..8].to_vec()),
            status_step(0x00, 5, DfuState::DfuDnbusy as u8),
            status_step(0x00, 0, DfuState::DfuDnloadIdle as u8),
            // Chunk 1 -> block 3 (offset 8)
            dnload_step(3, payload[8..16].to_vec()),
            status_step(0x00, 4, DfuState::DfuDnloadIdle as u8),
            // Chunk 2 -> block 4 (offset 16, 4 bytes)
            dnload_step(4, payload[16..20].to_vec()),
            status_step(0x00, 3, DfuState::DfuDnloadIdle as u8),
            // ABORT to dfuIDLE at end of write
            abort_step(),
            status_step(0x00, 0, DfuState::DfuIdle as u8),
        ];

        let transport = ScriptedTransport::new(steps);
        let mut dfu = Dfu::new(transport, 0, sample_device_info(transfer_size)).unwrap();
        dfu.write(base_addr, &payload).unwrap();

        let transport = dfu.into_transport();
        transport.assert_finished();
        assert_eq!(
            transport.sleeps,
            vec![
                Duration::from_millis(2),
                Duration::from_millis(5),
                Duration::from_millis(4),
                Duration::from_millis(3),
            ]
        );
    }

    #[test]
    fn test_device_error_during_write_rejected_without_blind_retry_or_clrstatus() {
        let base_addr: u32 = 0x0800_0000;
        let steps = vec![
            status_step(0x00, 0, DfuState::DfuIdle as u8),
            status_step(0x00, 0, DfuState::DfuIdle as u8),
            dnload_step(0, vec![0x21, 0x00, 0x00, 0x00, 0x08]),
            status_step(0x00, 0, DfuState::DfuDnloadIdle as u8),
            dnload_step(2, vec![0xaa, 0xbb, 0xcc, 0xdd]),
            // Device reports errWRITE (0x03) and state dfuERROR (10)
            status_step(DfuStatus::ErrWrite as u8, 0, DfuState::DfuError as u8),
        ];

        let transport = ScriptedTransport::new(steps);
        let mut dfu = Dfu::new(transport, 0, sample_device_info(8)).unwrap();
        let err = dfu.write(base_addr, &[0xaa, 0xbb, 0xcc, 0xdd]).unwrap_err();
        let msg = format!("{err:#}");
        assert!(msg.contains("ErrWrite"), "Unexpected error message: {msg}");
        // Verify no further commands (no retry, no CLRSTATUS) were issued
        dfu.into_transport().assert_finished();
    }

    #[test]
    fn test_short_transfers_and_corrupt_status_rejected() {
        // 1. Short upload transfer
        let steps_upload_short = vec![
            status_step(0x00, 0, DfuState::DfuIdle as u8),
            status_step(0x00, 0, DfuState::DfuIdle as u8),
            dnload_step(0, vec![0x21, 0x00, 0x00, 0x00, 0x08]),
            status_step(0x00, 0, DfuState::DfuDnloadIdle as u8),
            abort_step(),
            status_step(0x00, 0, DfuState::DfuIdle as u8),
            ExpectedStep::ControlIn {
                request: DFU_UPLOAD,
                value: 2,
                index: 0,
                expected_len: 8,
                response: vec![1, 2, 3, 4],
                return_len: Some(4), // Short read: 4 instead of 8
            },
        ];
        let mut dfu = Dfu::new(
            ScriptedTransport::new(steps_upload_short),
            0,
            sample_device_info(8),
        )
        .unwrap();
        let err = dfu.read(0x0800_0000, 8).unwrap_err();
        assert!(format!("{err:#}").contains("Short or corrupt DFU_UPLOAD"));
        dfu.into_transport().assert_finished();

        // 2. Short download transfer
        let steps_dnload_short = vec![
            status_step(0x00, 0, DfuState::DfuIdle as u8),
            status_step(0x00, 0, DfuState::DfuIdle as u8),
            dnload_step(0, vec![0x21, 0x00, 0x00, 0x00, 0x08]),
            status_step(0x00, 0, DfuState::DfuDnloadIdle as u8),
            ExpectedStep::ControlOut {
                request: DFU_DNLOAD,
                value: 2,
                index: 0,
                expected_payload: vec![1, 2, 3, 4, 5, 6, 7, 8],
                return_len: Some(5), // Short write: 5 instead of 8
            },
        ];
        let mut dfu_write = Dfu::new(
            ScriptedTransport::new(steps_dnload_short),
            0,
            sample_device_info(8),
        )
        .unwrap();
        let err_w = dfu_write
            .write(0x0800_0000, &[1, 2, 3, 4, 5, 6, 7, 8])
            .unwrap_err();
        assert!(format!("{err_w:#}").contains("Short DFU_DNLOAD"));
        dfu_write.into_transport().assert_finished();

        // 3. Corrupt GETSTATUS length (5 bytes instead of 6)
        let steps_bad_status = vec![ExpectedStep::ControlIn {
            request: DFU_GETSTATUS,
            value: 0,
            index: 0,
            expected_len: 6,
            response: vec![0, 0, 0, 0, 2],
            return_len: Some(5),
        }];
        let res = Dfu::new(
            ScriptedTransport::new(steps_bad_status),
            0,
            sample_device_info(8),
        );
        assert!(res.is_err());
    }

    #[test]
    fn test_excessive_poll_timeout_exceeding_deadline_rejected() {
        // 24-bit max poll timeout is 0xFFFFFF = 16,777,215 ms (> 60,000 ms operation deadline)
        let steps = vec![
            status_step(0x00, 0, DfuState::DfuIdle as u8),
            status_step(0x00, 0, DfuState::DfuIdle as u8),
            dnload_step(0, vec![0x41, 0x00, 0x00, 0x00, 0x08]),
            status_step(0x00, 0x00ff_ffff, DfuState::DfuDnbusy as u8),
        ];

        let mut dfu = Dfu::new(ScriptedTransport::new(steps), 0, sample_device_info(8)).unwrap();
        let err = dfu.erase_sector(0x0800_0000).unwrap_err();
        assert!(format!("{err:#}").contains("exceeds remaining operation deadline"));
        dfu.into_transport().assert_finished();
    }

    #[test]
    fn test_option_bytes_and_out_of_range_addresses_rejected() {
        let steps = vec![status_step(0x00, 0, DfuState::DfuIdle as u8)];
        let mut dfu = Dfu::new(ScriptedTransport::new(steps), 0, sample_device_info(8)).unwrap();

        // Option bytes on STM32F407VG are at 0x1FFF_C000 -> must be rejected
        assert!(dfu.erase_sector(0x1fff_c000).is_err());
        assert!(dfu.read(0x1fff_c000, 16).is_err());
        assert!(dfu.write(0x1fff_c000, &[1, 2, 3, 4]).is_err());
        dfu.into_transport().assert_finished();
    }

    #[test]
    fn descriptor_can_follow_another_alternate_and_alignment_is_enforced() {
        let raw = [9, 0x21, 3, 0, 0, 0, 8, 0x1a, 1];
        let descriptor = FunctionalDescriptor::find_and_parse(&[&[], &raw, &[]]).unwrap();
        assert_eq!(descriptor.validate().unwrap(), 2048);
        let mut bad = raw;
        bad[5] = 1; // 2049 bytes is not word aligned.
        assert!(FunctionalDescriptor::find_and_parse(&[&bad])
            .unwrap()
            .validate()
            .is_err());
        let mut dfu = Dfu::new(
            ScriptedTransport::new(vec![status_step(0, 0, 2)]),
            0,
            sample_device_info(8),
        )
        .unwrap();
        assert!(dfu.write(INTERNAL_FLASH_START + 1, &[0; 4]).is_err());
        assert!(dfu.write(INTERNAL_FLASH_START, &[0; 3]).is_err());
        assert!(dfu.erase_sector(INTERNAL_FLASH_START + 4).is_err());
        dfu.into_transport().assert_finished();
    }
}

#[cfg(test)]
mod device_model_tests {
    use super::*;
    use crate::{
        flash::{program, Target},
        image::{sectors, Image, FLASH_SIZE, FLASH_START},
    };
    use anyhow::ensure;

    // A memory-backed protocol model, rather than a script of calls matching
    // the implementation. Requests obey DFU state transitions; flash writes
    // can only clear bits and only an erase restores them.
    struct VirtualDevice {
        memory: Vec<u8>,
        state: u8,
        pointer: u32,
        pending: Option<(u16, Vec<u8>)>,
        erased: Vec<u32>,
    }

    impl VirtualDevice {
        fn new() -> Self {
            Self {
                memory: (0..FLASH_SIZE).map(|n| (n % 251) as u8).collect(),
                state: 2,
                pointer: FLASH_START,
                pending: None,
                erased: vec![],
            }
        }
        fn execute(&mut self) -> Result<()> {
            let (block, payload) = self.pending.take().context("No pending command")?;
            if block == 0 {
                ensure!(
                    payload.len() == 5,
                    "No mass erase or malformed command allowed"
                );
                let address = u32::from_le_bytes(payload[1..].try_into().unwrap());
                match payload[0] {
                    0x21 => self.pointer = address,
                    0x41 => {
                        let sector = sectors()
                            .into_iter()
                            .find(|s| s.start == address)
                            .context("Invalid erase sector")?;
                        let offset = (address - FLASH_START) as usize;
                        self.memory[offset..offset + sector.len].fill(0xff);
                        self.erased.push(address);
                    }
                    _ => bail!("Unsupported command, including unprotect"),
                }
            } else {
                ensure!(block >= 2, "Reserved block one");
                let offset = (self.pointer - FLASH_START) as usize + (block as usize - 2) * 2048;
                let destination = self
                    .memory
                    .get_mut(offset..offset + payload.len())
                    .context("Write outside flash")?;
                for (old, new) in destination.iter_mut().zip(payload) {
                    ensure!(
                        (*old & new) == new,
                        "Programming zero to one without erasing"
                    );
                    *old &= new;
                }
            }
            Ok(())
        }
    }

    impl Transport for VirtualDevice {
        fn control_in(
            &mut self,
            request: u8,
            value: u16,
            index: u16,
            buf: &mut [u8],
            _timeout: Duration,
        ) -> Result<usize> {
            ensure!(index == 0, "Only internal flash interface");
            match request {
                DFU_GETSTATUS => {
                    ensure!(value == 0 && buf.len() == 6, "Invalid GETSTATUS");
                    match self.state {
                        3 => self.state = 4, // First status starts the operation.
                        4 => {
                            self.execute()?;
                            self.state = 5;
                        }
                        _ => {}
                    }
                    buf.copy_from_slice(&[0, u8::from(self.state == 4), 0, 0, self.state, 0]);
                }
                DFU_UPLOAD => {
                    ensure!(
                        matches!(self.state, 2 | 9) && value >= 2,
                        "Upload in wrong state"
                    );
                    let offset =
                        (self.pointer - FLASH_START) as usize + (value as usize - 2) * 2048;
                    buf.copy_from_slice(
                        self.memory
                            .get(offset..offset + buf.len())
                            .context("Read outside flash")?,
                    );
                    self.state = 9;
                }
                _ => bail!("Unexpected IN request"),
            }
            Ok(buf.len())
        }
        fn control_out(
            &mut self,
            request: u8,
            value: u16,
            index: u16,
            buf: &[u8],
            _timeout: Duration,
        ) -> Result<usize> {
            ensure!(index == 0, "Only internal flash interface");
            match request {
                DFU_DNLOAD => {
                    ensure!(matches!(self.state, 2 | 5), "Download in wrong state");
                    ensure!(
                        !buf.is_empty() && buf.len() <= 2048,
                        "Unexpected manifestation or oversized block"
                    );
                    self.pending = Some((value, buf.to_vec()));
                    self.state = 3;
                }
                DFU_ABORT => {
                    ensure!(
                        matches!(self.state, 2 | 5 | 9) && buf.is_empty(),
                        "Invalid ABORT"
                    );
                    self.state = 2;
                }
                _ => bail!("Unexpected OUT request"),
            }
            Ok(buf.len())
        }
        fn sleep(&mut self, _duration: Duration) {}
    }

    impl Target for Dfu<VirtualDevice> {
        fn read(&mut self, address: u32, length: usize) -> Result<Vec<u8>> {
            Dfu::read(self, address, length)
        }
        fn erase_sector(&mut self, address: u32) -> Result<()> {
            Dfu::erase_sector(self, address)
        }
        fn write(&mut self, address: u32, data: &[u8]) -> Result<()> {
            Dfu::write(self, address, data)
        }
    }

    fn session() -> Dfu<VirtualDevice> {
        Dfu::new(
            VirtualDevice::new(),
            0,
            DeviceInfo {
                bus: 1,
                address: 1,
                serial: None,
                layout: "@Internal Flash /0x08000000/04*016Kg,01*064Kg,07*128Kg".into(),
                transfer_size: 2048,
            },
        )
        .unwrap()
    }

    #[test]
    fn firmware_across_mixed_sector_sizes_and_short_upload_preserves_all_other_bytes() {
        let mut device = session();
        let original = device.transport.memory.clone();
        let address = FLASH_START + 16380;
        let payload = vec![0x5a; 140005];
        let image = Image::new(address, payload.clone()).unwrap();
        let mut backup = vec![];
        program(
            &mut device,
            &image,
            |_, data| {
                backup = data.to_vec();
                Ok(())
            },
            |_, _| {},
        )
        .unwrap();
        let mut expected = original.clone();
        expected[16380..16380 + payload.len()].copy_from_slice(&payload);
        assert_eq!(device.transport.memory, expected);
        assert_eq!(
            backup,
            original[..image.sectors.last().unwrap().end() as usize - FLASH_START as usize]
        );
        assert_eq!(device.read(address, 2051).unwrap(), payload[..2051]);
        assert_eq!(
            device.read(0x08100000 - 3, 3).unwrap(),
            original[FLASH_SIZE - 3..]
        );
    }

    #[test]
    fn full_one_mib_image_programs_all_twelve_sectors_and_verifies_in_chunks() {
        let mut device = session();
        let image = Image::new(FLASH_START, vec![0x5a; FLASH_SIZE]).unwrap();
        program(
            &mut device,
            &image,
            |address, backup| {
                assert_eq!(address, FLASH_START);
                assert_eq!(backup.len(), FLASH_SIZE);
                Ok(())
            },
            |_, _| {},
        )
        .unwrap();
        assert_eq!(device.transport.erased.len(), 12);
        for (index, chunk) in image.data.chunks(128 * 1024).enumerate() {
            assert_eq!(
                device
                    .read(FLASH_START + (index * 128 * 1024) as u32, chunk.len())
                    .unwrap(),
                chunk
            );
        }
        assert_eq!(device.transport.memory, image.data);
    }
}
