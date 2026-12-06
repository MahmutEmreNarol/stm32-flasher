use crate::{
    dfu::{self, DeviceInfo, UsbDfu},
    flash::Target,
    image::validate_layout,
    stlink::{self, StLink, StLinkInfo},
};
use anyhow::{bail, Result};

#[derive(Debug, Clone)]
pub enum Connection {
    Dfu(DeviceInfo),
    StLink(StLinkInfo),
}

impl From<DeviceInfo> for Connection {
    fn from(info: DeviceInfo) -> Self {
        Self::Dfu(info)
    }
}

impl Connection {
    pub fn serial(&self) -> Option<&str> {
        match self {
            Self::Dfu(info) => info.serial.as_deref(),
            Self::StLink(info) => info.probe.serial_number.as_deref(),
        }
    }
    pub fn is_stlink(&self) -> bool {
        matches!(self, Self::StLink(_))
    }
    pub fn accessible(&self) -> bool {
        match self {
            Self::Dfu(_) => true,
            Self::StLink(info) => info.accessible,
        }
    }
    pub fn compatible(&self) -> bool {
        match self {
            Self::Dfu(info) => validate_layout(&info.layout).is_ok(),
            Self::StLink(_) => true,
        }
    }
    pub fn label(&self) -> String {
        match self {
            Self::Dfu(info) => format!(
                "USB DFU · {} · {:03}:{:03}",
                self.serial().unwrap_or("seri yok"),
                info.bus,
                info.address
            ),
            Self::StLink(info) => format!(
                "ST-Link · {}{}",
                self.serial().unwrap_or(&info.probe.identifier),
                if info.accessible {
                    ""
                } else {
                    " · İzin gerekli"
                }
            ),
        }
    }
    pub fn open(&self) -> Result<OpenTarget> {
        if !self.compatible() {
            bail!("Cihaz bellek yerleşimi STM32F407VG ile uyumlu değil.");
        }
        match self {
            Self::Dfu(info) => Ok(OpenTarget::Dfu(UsbDfu::open(info.serial.as_deref())?)),
            Self::StLink(info) => Ok(OpenTarget::StLink(StLink::open(info)?)),
        }
    }
}

pub fn list_devices() -> Result<Vec<Connection>> {
    let mut devices: Vec<Connection> = stlink::list_devices()
        .into_iter()
        .map(Connection::StLink)
        .collect();
    match dfu::list_devices() {
        Ok(dfu_devices) => devices.extend(dfu_devices.into_iter().map(Connection::Dfu)),
        Err(error) if devices.is_empty() => return Err(error),
        Err(_) => {} // Preserve detected ST-Links if a different DFU device cannot be opened.
    }
    Ok(devices)
}

pub enum OpenTarget {
    Dfu(UsbDfu),
    StLink(StLink),
}
impl OpenTarget {
    pub fn description(&self) -> String {
        match self {
            Self::Dfu(_) => "USB DFU · 1 MiB dahili flash yerleşimi doğrulandı.".into(),
            Self::StLink(link) => link.description(),
        }
    }
}
impl Target for OpenTarget {
    fn read(&mut self, address: u32, length: usize) -> Result<Vec<u8>> {
        match self {
            Self::Dfu(link) => link.read(address, length),
            Self::StLink(link) => link.read(address, length),
        }
    }
    fn erase_sector(&mut self, address: u32) -> Result<()> {
        match self {
            Self::Dfu(link) => link.erase_sector(address),
            Self::StLink(link) => link.erase_sector(address),
        }
    }
    fn write(&mut self, address: u32, data: &[u8]) -> Result<()> {
        match self {
            Self::Dfu(link) => link.write(address, data),
            Self::StLink(link) => link.write(address, data),
        }
    }
}
