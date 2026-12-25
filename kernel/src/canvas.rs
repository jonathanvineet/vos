//! The picture in memory, and getting it onto the display.
//!
//! Everything is drawn as light and accent, see `theme`. Colour comes in only in
//! `put`, together with the display's own format, so no drawing code has to care.
//!
//! The kernel may be emulated and has no vector registers, so whatever runs over
//! many pixels is integer and does two of them at a time in one register.

use crate::limine::Framebuffer;
use crate::theme::{self, shown, Pixel, PARTS};
use core::cell::UnsafeCell;

/// Largest composition we will render. Bigger displays get a centred viewport;
/// smaller ones are used whole.
pub const MAX_W: usize = 1280;
pub const MAX_H: usize = 800;
pub const MAX_PIX: usize = MAX_W * MAX_H;

pub struct Shared<T>(pub UnsafeCell<T>);
unsafe impl<T> Sync for Shared<T> {}

type Picture = Shared<[Pixel; MAX_PIX]>;

/// What the screen shows, without the pointer.
static BACK: Picture = Shared(UnsafeCell::new([0; MAX_PIX]));
/// The desktop's ground.
static BG: Picture = Shared(UnsafeCell::new([0; MAX_PIX]));
/// One thing that is moving, drawn once at the top left and then only copied.
static LAYER: Picture = Shared(UnsafeCell::new([0; MAX_PIX]));

fn all(p: &'static Picture) -> &'static mut [Pixel] {
    unsafe { core::slice::from_raw_parts_mut(p.0.get() as *mut Pixel, MAX_PIX) }
}

pub fn back() -> &'static mut [Pixel] {
    all(&BACK)
}
pub fn bg() -> &'static mut [Pixel] {
    all(&BG)
}
pub fn layer() -> &'static mut [Pixel] {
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

/// Move a pixel `a` of the way towards another.
#[inline(always)]
pub fn blend(p: &mut Pixel, to: Pixel, a: u32) {
    *p = (((*p & PARTS) * (256 - a) + (to & PARTS) * a) >> 8) & PARTS;
}

/// Both parts of two pixels at once.
const TWO: u64 = 0x00ff_00ff_00ff_00ff;

#[inline(always)]
fn load(p: &[Pixel]) -> u64 {
    p[0] as u64 | (p[1] as u64) << 32
}

#[inline(always)]
fn store(p: &mut [Pixel], v: u64) {
    p[0] = v as u32;
    p[1] = (v >> 32) as u32;
}

/// Move a row `a` of the way towards another.
pub fn mix_row(to: &mut [Pixel], from: &[Pixel], a: u32) {
    let (k, b) = (a as u64, 256 - a as u64);
    let mut d = to.chunks_exact_mut(2);
    let mut s = from.chunks_exact(2);
    for (d, s) in (&mut d).zip(&mut s) {
        store(d, (((load(d) & TWO) * b + (load(s) & TWO) * k) >> 8) & TWO);
    }
    for (d, s) in d.into_remainder().iter_mut().zip(s.remainder()) {
        blend(d, *s, a);
    }
}

/// Copy a row, `a` of 256 as light.
pub fn dim_row(to: &mut [Pixel], from: &[Pixel], a: u32) {
    let mut d = to.chunks_exact_mut(2);
    let mut s = from.chunks_exact(2);
    for (d, s) in (&mut d).zip(&mut s) {
        store(d, ((load(s) & TWO) * a as u64 >> 8) & TWO);
    }
    for (d, s) in d.into_remainder().iter_mut().zip(s.remainder()) {
        *d = ((s & PARTS) * a >> 8) & PARTS;
    }
}

/// Move a row `a` of the way towards one pixel.
pub fn tint_row(row: &mut [Pixel], to: Pixel, a: u32) {
    let (add, b) = (((to & PARTS) as u64 * a as u64) * 0x1_0000_0001, 256 - a as u64);
    let mut d = row.chunks_exact_mut(2);
    for d in &mut d {
        store(d, (((load(d) & TWO) * b + add) >> 8) & TWO);
    }
    for d in d.into_remainder() {
        blend(d, to, a);
    }
}

// ---------------------------------------------------------------------------
// The display
// ---------------------------------------------------------------------------

/// Copy one row of pixels to the display, in the colours of the theme.
pub fn put(fb: &Framebuffer, x: usize, y: usize, row: &[Pixel]) {
    let to = unsafe { fb.address.add(y * fb.pitch as usize + x * 4) } as *mut u32;
    let table = theme::table();
    if (fb.red_mask_shift, fb.green_mask_shift, fb.blue_mask_shift) == (16, 8, 0) {
        let mut pairs = row.chunks_exact(2);
        let mut at = to as *mut u64;
        for p in &mut pairs {
            let v = load(p);
            let two = if v & theme::OTHERS == 0 {
                // Where both are in the table, worked out at once.
                let i = v >> 11 & 0x1f00_0000_1f00 | v & 0xff_0000_00ff;
                table[(i & 0x1fff) as usize] as u64 | (table[(i >> 32 & 0x1fff) as usize] as u64) << 32
            } else {
                shown(table, p[0]) as u64 | (shown(table, p[1]) as u64) << 32
            };
            unsafe {
                at.write_unaligned(two);
                at = at.add(1);
            }
        }
        if let [p] = pairs.remainder() {
            unsafe { (at as *mut u32).write_unaligned(shown(table, *p)) };
        }
        return;
    }
    for (i, &p) in row.iter().enumerate() {
        let c = shown(table, p);
        let px = ((c >> 16 & 0xff) << fb.red_mask_shift)
            | ((c >> 8 & 0xff) << fb.green_mask_shift)
            | ((c & 0xff) << fb.blue_mask_shift);
        unsafe { to.add(i).write_unaligned(px) };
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
