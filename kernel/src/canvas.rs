//! The picture in memory, and getting it onto the display.
//!
//! Everything is drawn in plain 0x00RRGGBB, always a grey. Conversion to the
//! display's own format happens only in `put`, so no drawing code has to care.
//!
//! The kernel may be emulated and has no vector registers, so whatever runs over
//! many pixels is integer and does two of them at a time in one register.

use crate::limine::Framebuffer;
use crate::theme::{self, Rgb};
use core::cell::UnsafeCell;

/// Largest composition we will render. Bigger displays get a centred viewport;
/// smaller ones are used whole.
pub const MAX_W: usize = 1280;
pub const MAX_H: usize = 800;
pub const MAX_PIX: usize = MAX_W * MAX_H;

pub struct Shared<T>(pub UnsafeCell<T>);
unsafe impl<T> Sync for Shared<T> {}

type Picture = Shared<[Rgb; MAX_PIX]>;

/// What the screen shows, without the pointer.
static BACK: Picture = Shared(UnsafeCell::new([0; MAX_PIX]));
/// The desktop's ground.
static BG: Picture = Shared(UnsafeCell::new([0; MAX_PIX]));
/// One thing that is moving, drawn once at the top left and then only copied.
static LAYER: Picture = Shared(UnsafeCell::new([0; MAX_PIX]));

fn all(p: &'static Picture) -> &'static mut [Rgb] {
    unsafe { core::slice::from_raw_parts_mut(p.0.get() as *mut Rgb, MAX_PIX) }
}

pub fn back() -> &'static mut [Rgb] {
    all(&BACK)
}
pub fn bg() -> &'static mut [Rgb] {
    all(&BG)
}
pub fn layer() -> &'static mut [Rgb] {
    all(&LAYER)
}

/// The size of the composition.
#[derive(Clone, Copy)]
pub struct Canvas {
    pub w: usize,
    pub h: usize,
}

/// Where the composition sits inside a possibly larger display.
#[derive(Clone, Copy)]
pub struct View {
    pub ox: usize,
    pub oy: usize,
}

// ---------------------------------------------------------------------------
// Blending. Amounts are 0..=256.
// ---------------------------------------------------------------------------

#[inline(always)]
pub fn blend(p: &mut Rgb, grey: u32, a: u32) {
    let old = *p & 0xff;
    *p = theme::grey((old * (256 - a) + grey * a) >> 8);
}

/// The low channel of two pixels at once.
const TWO: u64 = 0x0000_00ff_0000_00ff;

#[inline(always)]
fn load(p: &[Rgb]) -> u64 {
    p[0] as u64 | (p[1] as u64) << 32
}

#[inline(always)]
fn store(p: &mut [Rgb], greys: u64) {
    let v = greys * 0x01_0101;
    p[0] = v as u32;
    p[1] = (v >> 32) as u32;
}

/// Move a row `a` of the way towards another.
pub fn mix_row(to: &mut [Rgb], from: &[Rgb], a: u32) {
    let (a, b) = (a as u64, 256 - a as u64);
    let mut d = to.chunks_exact_mut(2);
    let mut s = from.chunks_exact(2);
    for (d, s) in (&mut d).zip(&mut s) {
        store(d, (((load(d) & TWO) * b + (load(s) & TWO) * a) >> 8) & TWO);
    }
    for (d, s) in d.into_remainder().iter_mut().zip(s.remainder()) {
        blend(d, s & 0xff, a as u32);
    }
}

/// Move a row `a` of the way towards one grey.
pub fn tint_row(to: &mut [Rgb], grey: u32, a: u32) {
    let (add, b) = ((grey as u64 * a as u64) * 0x1_0000_0001, 256 - a as u64);
    let mut d = to.chunks_exact_mut(2);
    for d in &mut d {
        store(d, (((load(d) & TWO) * b + add) >> 8) & TWO);
    }
    for d in d.into_remainder() {
        blend(d, grey, a);
    }
}

// ---------------------------------------------------------------------------
// The display
// ---------------------------------------------------------------------------

/// Copy one row of pixels to the display.
pub fn put(fb: &Framebuffer, x: usize, y: usize, row: &[Rgb]) {
    let to = unsafe { fb.address.add(y * fb.pitch as usize + x * 4) };
    if fb.red_mask_shift == 16 && fb.green_mask_shift == 8 && fb.blue_mask_shift == 0 {
        unsafe { core::ptr::copy_nonoverlapping(row.as_ptr() as *const u8, to, row.len() * 4) };
        return;
    }
    for (i, &c) in row.iter().enumerate() {
        let (r, g, b) = theme::parts(c);
        let px = (r << fb.red_mask_shift) | (g << fb.green_mask_shift) | (b << fb.blue_mask_shift);
        unsafe { core::ptr::write_volatile(to.add(i * 4) as *mut u32, px) };
    }
}

/// Paint the whole physical display black once, so the letterbox around a
/// centred viewport isn't leftover firmware output.
pub fn clear_display(fb: &Framebuffer) {
    for y in 0..fb.height as usize {
        let row = unsafe { fb.address.add(y * fb.pitch as usize) };
        unsafe { core::ptr::write_bytes(row, 0, fb.width as usize * 4) };
    }
}
