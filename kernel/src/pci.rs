//! Finding devices on the PCI bus, through the original configuration ports.

use crate::io::{inl, outl};
use crate::sync::Masked;

const ADDRESS: u16 = 0xcf8;
const DATA: u16 = 0xcfc;

#[derive(Clone, Copy)]
pub struct Device(u32);

impl Device {
    /// Read the 32-bit register at `offset`.
    pub fn read(self, offset: u8) -> u32 {
        // Two port accesses that must not be split.
        let _masked = Masked::new();
        unsafe {
            outl(ADDRESS, self.0 | (offset & 0xfc) as u32);
            inl(DATA)
        }
    }

    pub fn write(self, offset: u8, v: u32) {
        let _masked = Masked::new();
        unsafe {
            outl(ADDRESS, self.0 | (offset & 0xfc) as u32);
            outl(DATA, v);
        }
    }
}

/// The first device with this vendor and device number.
pub fn find(vendor: u16, device: u16) -> Option<Device> {
    let id = (device as u32) << 16 | vendor as u32;
    (0..0x1_0000u32).map(|bdf| Device(1 << 31 | bdf << 8)).find(|d| d.read(0) == id)
}
