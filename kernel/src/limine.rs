//! Minimal hand-rolled Limine boot protocol bindings.
//!
//! We need only a handful of requests, so rather than pull in a crate we declare
//! the structures directly. Layout must match the protocol
//! exactly; see limine's PROTOCOL.md.

use alloc::string::String;
use alloc::vec::Vec;
use core::cell::UnsafeCell;
use core::ffi::{c_char, CStr};

/// First two words of every request id.
const COMMON_MAGIC: [u64; 2] = [0xc7b1_dd30_df4c_8b88, 0x0a82_e883_a194_f07b];

/// Marker telling the bootloader which revision of the protocol we speak.
#[used]
#[link_section = ".requests"]
static BASE_REVISION: [u64; 3] = [0xf956_2b2d_5c95_a6c8, 0x6a7b_3849_4453_6bdc, 2];

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Framebuffer {
    pub address: *mut u8,
    pub width: u64,
    pub height: u64,
    pub pitch: u64,
    pub bpp: u16,
    pub memory_model: u8,
    pub red_mask_size: u8,
    pub red_mask_shift: u8,
    pub green_mask_size: u8,
    pub green_mask_shift: u8,
    pub blue_mask_size: u8,
    pub blue_mask_shift: u8,
    // EDID and the mode list follow; we use neither.
}

#[repr(C)]
pub struct FramebufferResponse {
    pub revision: u64,
    pub framebuffer_count: u64,
    pub framebuffers: *mut *mut Framebuffer,
}

/// A request the bootloader answers by filling in `response` before we run.
#[repr(C)]
pub struct Request<T> {
    id: [u64; 4],
    revision: u64,
    response: UnsafeCell<*const T>,
}

// Written once, by the bootloader, before our code runs.
unsafe impl<T> Sync for Request<T> {}

impl<T> Request<T> {
    const fn new(a: u64, b: u64) -> Self {
        Self {
            id: [COMMON_MAGIC[0], COMMON_MAGIC[1], a, b],
            revision: 0,
            response: UnsafeCell::new(core::ptr::null()),
        }
    }

    /// The answer, if there was one. Invalid once bootloader memory has been
    /// reclaimed.
    pub fn get(&self) -> Option<&'static T> {
        // Volatile: as far as the compiler knows, nobody ever wrote this.
        unsafe { self.response.get().read_volatile().as_ref() }
    }
}

#[repr(C)]
pub struct Hhdm {
    revision: u64,
    pub offset: u64,
}

#[repr(C)]
pub struct KernelAddress {
    revision: u64,
    pub physical_base: u64,
    pub virtual_base: u64,
}

pub const MEM_USABLE: u64 = 0;
pub const MEM_RESERVED: u64 = 1;
pub const MEM_BAD: u64 = 4;
pub const MEM_BOOTLOADER: u64 = 5;
pub const MEM_FRAMEBUFFER: u64 = 7;

#[repr(C)]
pub struct MemEntry {
    pub base: u64,
    pub length: u64,
    pub kind: u64,
}

#[repr(C)]
pub struct MemoryMap {
    revision: u64,
    count: u64,
    entries: *const &'static MemEntry,
}

#[used]
#[link_section = ".requests"]
static FRAMEBUFFER: Request<FramebufferResponse> =
    Request::new(0x9d58_27dc_d881_dd75, 0xa314_8604_f6fa_b11b);

#[used]
#[link_section = ".requests"]
pub static HHDM: Request<Hhdm> = Request::new(0x48dc_f1cb_8ad2_b852, 0x6398_4e95_9a98_244b);

#[used]
#[link_section = ".requests"]
pub static KERNEL_ADDRESS: Request<KernelAddress> =
    Request::new(0x71ba_7686_3cc5_5f63, 0xb264_4a48_c516_a487);

#[used]
#[link_section = ".requests"]
static MEMORY_MAP: Request<MemoryMap> =
    Request::new(0x67cf_3d9d_378a_806f, 0xe304_acdf_c50c_3c62);

#[repr(C)]
pub struct Rsdp {
    revision: u64,
    pub address: *const u8,
}

#[used]
#[link_section = ".requests"]
pub static RSDP: Request<Rsdp> = Request::new(0xc5e7_7b6b_397e_7b43, 0x2763_7845_accd_cf3c);

#[used]
#[link_section = ".requests"]
static MODULES: Request<Modules> = Request::new(0x3e7e_2797_02be_32af, 0xca1c_4f3b_d128_0cee);

#[repr(C)]
struct File {
    revision: u64,
    address: *const u8,
    size: u64,
    path: *const c_char,
}

#[repr(C)]
struct Modules {
    revision: u64,
    count: u64,
    files: *const &'static File,
}

/// The files loaded alongside the kernel, by file name. Their contents are not
/// in bootloader memory, so they stay valid for good.
pub fn modules() -> Vec<(String, &'static [u8])> {
    let Some(m) = MODULES.get() else { return Vec::new() };
    let files = unsafe { core::slice::from_raw_parts(m.files, m.count as usize) };
    files
        .iter()
        .map(|f| unsafe {
            let path = CStr::from_ptr(f.path).to_str().unwrap_or("");
            let name = path.rsplit('/').next().unwrap_or(path);
            (String::from(name), core::slice::from_raw_parts(f.address, f.size as usize))
        })
        .collect()
}

/// A copy of the first framebuffer's description, if there is one.
pub fn framebuffer() -> Option<Framebuffer> {
    let r = FRAMEBUFFER.get()?;
    if r.framebuffer_count == 0 {
        return None;
    }
    unsafe { (*r.framebuffers).as_ref().copied() }
}

pub fn memory_map() -> &'static [&'static MemEntry] {
    let m = MEMORY_MAP.get().expect("no memory map");
    unsafe { core::slice::from_raw_parts(m.entries, m.count as usize) }
}

/// Start/end markers so the bootloader can find our requests quickly.
#[used]
#[link_section = ".requests_start"]
static REQUESTS_START: [u64; 4] = [
    0xf6b8_f4b3_9de7_d1ae,
    0xfab9_1a69_40fc_b9cf,
    0x785c_6ed0_15d3_e316,
    0x181e_920a_7852_b9d9,
];

#[used]
#[link_section = ".requests_end"]
static REQUESTS_END: [u64; 2] = [0xadc0_e053_1bb1_0d03, 0x9572_709f_3176_4c62];
