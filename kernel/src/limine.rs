//! Minimal hand-rolled Limine boot protocol bindings.
//!
//! We only need the framebuffer request for the splash, so rather than pull in
//! a crate we declare the structures directly. Layout must match the protocol
//! exactly; see limine's PROTOCOL.md.

use core::cell::UnsafeCell;

/// First two words of every request id.
const COMMON_MAGIC: [u64; 2] = [0xc7b1_dd30_df4c_8b88, 0x0a82_e883_a194_f07b];

/// Marker telling the bootloader which revision of the protocol we speak.
#[used]
#[link_section = ".requests"]
static BASE_REVISION: [u64; 3] = [0xf956_2b2d_5c95_a6c8, 0x6a7b_3849_4453_6bdc, 2];

#[repr(C)]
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
    pub unused: [u8; 7],
    pub edid_size: u64,
    pub edid: *mut u8,
    // revision 1+
    pub mode_count: u64,
    pub modes: *mut *mut u8,
}

#[repr(C)]
pub struct FramebufferResponse {
    pub revision: u64,
    pub framebuffer_count: u64,
    pub framebuffers: *mut *mut Framebuffer,
}

#[repr(C)]
pub struct FramebufferRequest {
    id: [u64; 4],
    revision: u64,
    response: UnsafeCell<*mut FramebufferResponse>,
}

// The bootloader writes `response` before our code runs; single-threaded after.
unsafe impl Sync for FramebufferRequest {}

impl FramebufferRequest {
    const fn new() -> Self {
        Self {
            id: [
                COMMON_MAGIC[0],
                COMMON_MAGIC[1],
                0x9d58_27dc_d881_dd75,
                0xa314_8604_f6fa_b11b,
            ],
            revision: 0,
            response: UnsafeCell::new(core::ptr::null_mut()),
        }
    }

    /// The first framebuffer the bootloader handed us, if any.
    pub fn first(&self) -> Option<&'static Framebuffer> {
        unsafe {
            let resp = *self.response.get();
            if resp.is_null() || (*resp).framebuffer_count == 0 {
                return None;
            }
            let fb = *(*resp).framebuffers;
            if fb.is_null() {
                None
            } else {
                Some(&*fb)
            }
        }
    }
}

#[used]
#[link_section = ".requests"]
pub static FRAMEBUFFER: FramebufferRequest = FramebufferRequest::new();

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
