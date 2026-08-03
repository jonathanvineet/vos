//! Software canvas: an RGB backbuffer we composite into, then blit to the
//! hardware framebuffer once per frame.
//!
//! Everything is drawn in plain 0x00RRGGBB. Conversion to the framebuffer's
//! actual channel layout happens only in `present`, so no drawing code has to
//! care about pixel format.
//!
//! Blending is 8-bit integer throughout — the per-pixel loops run over a
//! million pixels a frame and may be emulated, so no floats down there.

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

static BACK: Shared<[Rgb; MAX_PIX]> = Shared(UnsafeCell::new([0; MAX_PIX]));
static BG: Shared<[Rgb; MAX_PIX]> = Shared(UnsafeCell::new([0; MAX_PIX]));

pub fn back() -> &'static mut [Rgb] {
    unsafe { core::slice::from_raw_parts_mut(BACK.0.get() as *mut Rgb, MAX_PIX) }
}

pub fn bg() -> &'static mut [Rgb] {
    unsafe { core::slice::from_raw_parts_mut(BG.0.get() as *mut Rgb, MAX_PIX) }
}

/// Convert a 0.0..=1.0 alpha to the 0..=256 fixed-point form used internally.
#[inline(always)]
pub fn a8(a: f32) -> u32 {
    let v = (a * 256.0) as i32;
    v.clamp(0, 256) as u32
}

/// A drawable surface: `w * h` pixels, row-major, no padding.
pub struct Canvas {
    pub w: usize,
    pub h: usize,
}

impl Canvas {
    #[inline(always)]
    pub fn idx(&self, x: usize, y: usize) -> usize {
        y * self.w + x
    }

    /// Restore the frame to the precomputed static background.
    pub fn reset(&self) {
        let n = self.w * self.h;
        back()[..n].copy_from_slice(&bg()[..n]);
    }

    pub fn fill(&self, c: Rgb) {
        for p in back()[..self.w * self.h].iter_mut() {
            *p = c;
        }
    }

    #[inline(always)]
    pub fn blend(&self, x: i32, y: i32, c: Rgb, a: f32) {
        self.blend8(x, y, c, a8(a));
    }

    /// Alpha-blend one pixel with fixed-point alpha (0..=256).
    #[inline(always)]
    pub fn blend8(&self, x: i32, y: i32, c: Rgb, a: u32) {
        if a == 0 || x < 0 || y < 0 || x >= self.w as i32 || y >= self.h as i32 {
            return;
        }
        let i = self.idx(x as usize, y as usize);
        let buf = back();
        buf[i] = blend_rgb(buf[i], c, a);
    }

    /// Additive blend — used for light, which must never darken.
    #[inline(always)]
    pub fn add8(&self, x: i32, y: i32, c: Rgb, a: u32) {
        if a == 0 || x < 0 || y < 0 || x >= self.w as i32 || y >= self.h as i32 {
            return;
        }
        let i = self.idx(x as usize, y as usize);
        let buf = back();
        buf[i] = add_rgb(buf[i], c, a);
    }

    pub fn rect(&self, x: i32, y: i32, w: i32, h: i32, c: Rgb, a: f32) {
        let a = a8(a);
        for yy in y..y + h {
            for xx in x..x + w {
                self.blend8(xx, yy, c, a);
            }
        }
    }

    /// Brighten the whole frame additively — the lightning flash.
    pub fn flash(&self, c: Rgb, a: f32) {
        let a = a8(a);
        if a == 0 {
            return;
        }
        let buf = back();
        for p in buf[..self.w * self.h].iter_mut() {
            *p = add_rgb(*p, c, a);
        }
    }

    /// Composite an 8-bit coverage mask at (ox, oy) in colour `c`.
    pub fn mask(&self, m: &crate::raster::Mask, ox: i32, oy: i32, c: Rgb, a: f32) {
        let ga = a8(a);
        if ga == 0 {
            return;
        }
        let data = m.data();
        for my in 0..m.h {
            let y = oy + my as i32;
            if y < 0 || y >= self.h as i32 {
                continue;
            }
            let row = &data[my * m.w..my * m.w + m.w];
            for (mx, &cov) in row.iter().enumerate() {
                if cov == 0 {
                    continue;
                }
                self.blend8(ox + mx as i32, y, c, (cov as u32 * ga) >> 8);
            }
        }
    }

    /// Like `mask`, but the colour is chosen per row/column by `f(u, v)` —
    /// used for the highlight sweep across the emblem.
    pub fn mask_shaded<F>(&self, m: &crate::raster::Mask, ox: i32, oy: i32, a: f32, f: F)
    where
        F: Fn(f32, f32) -> Rgb,
    {
        let ga = a8(a);
        if ga == 0 {
            return;
        }
        let data = m.data();
        for my in 0..m.h {
            let y = oy + my as i32;
            if y < 0 || y >= self.h as i32 {
                continue;
            }
            let v = my as f32 / m.h as f32;
            let row = &data[my * m.w..my * m.w + m.w];
            for (mx, &cov) in row.iter().enumerate() {
                if cov == 0 {
                    continue;
                }
                let u = mx as f32 / m.w as f32;
                self.blend8(ox + mx as i32, y, f(u, v), (cov as u32 * ga) >> 8);
            }
        }
    }

    /// Push the backbuffer to the hardware framebuffer.
    pub fn present(&self, fb: &Framebuffer, view: &View) {
        let bpp = fb.bpp as usize / 8;
        let src = back();
        let standard =
            fb.red_mask_shift == 16 && fb.green_mask_shift == 8 && fb.blue_mask_shift == 0;

        for y in 0..self.h {
            let row = unsafe {
                fb.address
                    .add((y + view.oy) * fb.pitch as usize + view.ox * bpp)
            };
            let sline = &src[y * self.w..y * self.w + self.w];

            if standard && bpp == 4 {
                unsafe {
                    core::ptr::copy_nonoverlapping(sline.as_ptr() as *const u8, row, self.w * 4);
                }
            } else {
                for (x, &c) in sline.iter().enumerate() {
                    let (r, g, b) = theme::parts(c);
                    let px = (r << fb.red_mask_shift)
                        | (g << fb.green_mask_shift)
                        | (b << fb.blue_mask_shift);
                    unsafe { core::ptr::write_volatile(row.add(x * bpp) as *mut u32, px) };
                }
            }
        }
    }
}

/// Where the composition sits inside a possibly larger display.
pub struct View {
    pub ox: usize,
    pub oy: usize,
}

/// Paint the whole physical display black once, so the letterbox around a
/// centred viewport isn't leftover firmware output.
pub fn clear_display(fb: &Framebuffer) {
    let bpp = fb.bpp as usize / 8;
    for y in 0..fb.height as usize {
        let row = unsafe { fb.address.add(y * fb.pitch as usize) };
        for x in 0..fb.width as usize {
            unsafe { core::ptr::write_volatile(row.add(x * bpp) as *mut u32, 0) };
        }
    }
}

#[inline(always)]
fn blend_rgb(dst: Rgb, src: Rgb, a: u32) -> Rgb {
    let dr = (dst >> 16) & 0xff;
    let dg = (dst >> 8) & 0xff;
    let db = dst & 0xff;
    let sr = (src >> 16) & 0xff;
    let sg = (src >> 8) & 0xff;
    let sb = src & 0xff;
    let r = dr as i32 + (((sr as i32 - dr as i32) * a as i32) >> 8);
    let g = dg as i32 + (((sg as i32 - dg as i32) * a as i32) >> 8);
    let b = db as i32 + (((sb as i32 - db as i32) * a as i32) >> 8);
    ((r as u32) << 16) | ((g as u32) << 8) | b as u32
}

#[inline(always)]
fn add_rgb(dst: Rgb, src: Rgb, a: u32) -> Rgb {
    let f = |d: u32, s: u32| -> u32 {
        let v = d + ((s * a) >> 8);
        if v > 255 {
            255
        } else {
            v
        }
    };
    let r = f((dst >> 16) & 0xff, (src >> 16) & 0xff);
    let g = f((dst >> 8) & 0xff, (src >> 8) & 0xff);
    let b = f(dst & 0xff, src & 0xff);
    (r << 16) | (g << 8) | b
}
