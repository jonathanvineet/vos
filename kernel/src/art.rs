//! The scene behind the type: the emblem mask, the ground, and the light.
//!
//! Everything here is baked once at startup and only composited afterwards.

use crate::canvas::{a8, bg, Canvas, Shared, MAX_PIX};
use crate::emblem;
use crate::mathx::exp_neg;
use crate::raster::{self, Mask};
use crate::sprite;
use crate::theme::{self, Rgb};
use core::cell::UnsafeCell;

/// The ground with the light at full strength already composited in. Every
/// frame is a lerp between `bg` and this, which keeps the per-pixel work down
/// to a single pass.
static BGLIT: Shared<[Rgb; MAX_PIX]> = Shared(UnsafeCell::new([0; MAX_PIX]));

pub fn bglit() -> &'static mut [Rgb] {
    unsafe { core::slice::from_raw_parts_mut(BGLIT.0.get() as *mut Rgb, MAX_PIX) }
}

/// Bake the emblem `w` pixels wide, at the proportions of the reference.
pub fn bake_emblem(w: usize) -> Mask {
    let h = (w as f32 / emblem::ASPECT) as usize;
    raster::bake(&[&emblem::OUTLINE[..]], w, h)
}

// ---------------------------------------------------------------------------
// Ground
// ---------------------------------------------------------------------------

struct Lcg(u32);

impl Lcg {
    #[inline]
    fn next(&mut self) -> u32 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        self.0
    }
    #[inline]
    fn below(&mut self, n: u32) -> u32 {
        (self.next() >> 8) % n.max(1)
    }
}

/// A plain vignetted ground. No skyline, no horizon — the emblem is the only
/// object in the frame, and anything else competes with it.
pub fn bake_background(c: &Canvas) {
    let (w, h) = (c.w, c.h);
    let buf = bg();
    let mut rng = Lcg(0x1337_c0de);

    let cx = w as f32 * 0.5;
    let cy = h as f32 * 0.42;
    let inv_maxd2 = 1.0 / (cx * cx + cy * cy);

    for y in 0..h {
        let v = y as f32 / h as f32;
        // Deepest at the top, lifting very slightly toward the floor.
        let sky = theme::mix(theme::VOID, theme::SLATE, v * v * 1.1);

        for x in 0..w {
            let dx = x as f32 - cx;
            let dy = y as f32 - cy;
            // Vignette straight from squared distance — no sqrt needed.
            let d2 = (dx * dx + dy * dy) * inv_maxd2;
            let col = theme::scale(sky, 1.0 - 0.90 * d2.min(1.0));

            // Fine grain, so the large flat areas don't band.
            let n = rng.below(7) as i32 - 3;
            let (r, g, b) = theme::parts(col);
            buf[y * w + x] = theme::rgb(
                (r as i32 + n).clamp(0, 255) as u32,
                (g as i32 + n).clamp(0, 255) as u32,
                (b as i32 + n).clamp(0, 255) as u32,
            );
        }
    }
}

// ---------------------------------------------------------------------------
// Light
// ---------------------------------------------------------------------------

/// Bake the light into `BGLIT`: a single soft halo centred behind the emblem.
///
/// The beam cone this used to have implied a projector standing somewhere, and
/// with the city gone there is nowhere for it to stand.
pub fn bake_glow(c: &Canvas, ecx: f32, ecy: f32) {
    let (w, h) = (c.w, c.h);
    let src = bg();
    let dst = bglit();

    let rx = w as f32 * 0.34;
    let ry = h as f32 * 0.46;
    let (inv_rx2, inv_ry2) = (1.0 / (rx * rx), 1.0 / (ry * ry));
    let (lr, lg, lb) = theme::parts(theme::BEAM);
    let mut rng = Lcg(0x9e37_79b9);

    for y in 0..h {
        for x in 0..w {
            let dx = x as f32 - ecx;
            let dy = y as f32 - ecy;
            let d2 = dx * dx * inv_rx2 + dy * dy * inv_ry2;
            let halo = exp_neg(d2 * 1.9) * 0.92;

            // Dither by a fraction of a level: the falloff is smooth enough
            // that 8-bit quantisation would otherwise show as rings.
            let i = y * w + x;
            let a = (a8(halo) + if rng.below(256) > 128 { 1 } else { 0 }).min(256);
            let d = src[i];
            let f = |dc: u32, s: u32| -> u32 {
                let v = dc + ((s * a) >> 8);
                if v > 255 { 255 } else { v }
            };
            dst[i] = (f((d >> 16) & 0xff, lr) << 16) | (f((d >> 8) & 0xff, lg) << 8) | f(d & 0xff, lb);
        }
    }
}

// ---------------------------------------------------------------------------
// Desktop
// ---------------------------------------------------------------------------

/// The part of the boot light that stays on behind the desktop, of 256.
const DESKTOP_LIGHT: f32 = 77.0; // 30%

/// Bake the desktop's ground into `bg()`: the boot ground and grain, the light
/// turned down, and the emblem.
///
/// This replaces what `compose_base` reads, so call it once the splash is over.
/// It may be called again.
pub fn ground(c: &Canvas) {
    let (w, h) = (c.w as i64, c.h as i64);
    if w == 0 || h == 0 {
        return;
    }
    // The light at squared distances of 0..=8 from its centre, 64 steps to 1,
    // with 8 fraction bits.
    const STEPS: usize = 64;
    let mut light = [0i64; 8 * STEPS + 2];
    let grey = theme::parts(theme::BEAM).1 as f32;
    for (i, v) in light.iter_mut().enumerate() {
        *v = (exp_neg(i as f32 / STEPS as f32 * 1.9) * 0.92 * grey * DESKTOP_LIGHT) as i64;
    }

    // Distances are squared with 16 fraction bits.
    let (cx, cy) = (w / 2, h * 42 / 100);
    let vignette = (1i64 << 32) / (cx * cx + cy * cy).max(1);
    let (rx, ry) = ((w * 34 / 100).max(1), (h * 46 / 100).max(1));
    let (light_x, light_y) = ((1i64 << 32) / (rx * rx), (1i64 << 32) / (ry * ry));
    // The light is behind the emblem, a little above its middle.
    let (ex, ey) = (w / 2, h * 41 / 80);
    let ly = h * 33 / 80;

    let buf = bg();
    let slate = theme::parts(theme::SLATE).1 as i64;
    let mut rng = Lcg(0x1337_c0de);
    for y in 0..h {
        let sky = slate * 256 * 11 * y * y / (10 * h * h);
        let (vy, dy) = ((y - cy) * (y - cy) * vignette, (y - ly) * (y - ly) * light_y);
        let row = &mut buf[(y * w) as usize..((y + 1) * w) as usize];
        for (x, out) in row.iter_mut().enumerate() {
            let dx = x as i64 - cx; // both are centred across
            let far = ((dx * dx * vignette + vy) >> 16).min(1 << 16);
            let dark = (sky * ((1 << 16) - far * 9 / 10)) >> 16;

            let d = (dx * dx * light_x + dy) >> 16;
            let d = d as usize * STEPS;
            let lit = match light.get(d >> 16..(d >> 16) + 2) {
                Some(l) => l[0] + (((l[1] - l[0]) * (d & 0xffff) as i64) >> 16),
                None => 0,
            };

            // Seven levels of grain, and a random fraction of one so that slow
            // gradients do not show as rings.
            let grain = rng.below(7 * 256) as i64 - 3 * 256;
            let v = ((dark + lit + grain) >> 8).clamp(0, 255) as u32;
            *out = theme::rgb(v, v, v);
        }
    }

    // 500 pixels wide on a 1280 pixel screen, at 80% brightness.
    let size = (w * 500 * 100 / (1280 * 88)) as usize;
    let emblem = sprite::bake_front(size, 80);
    let (left, top) = (ex - size as i64 / 2, ey - size as i64 / 2);
    for (i, (&g, &a)) in emblem.grey.iter().zip(&emblem.alpha).enumerate() {
        let (x, y) = (left + (i % size) as i64, top + (i / size) as i64);
        if a != 0 && x >= 0 && x < w && y >= 0 && y < h {
            let under = &mut buf[(y * w + x) as usize];
            let a = sprite::level(a);
            let v = (g as u32 * a + (*under & 0xff) * (256 - a)) >> 8;
            *under = theme::rgb(v, v, v);
        }
    }
}

/// Lay down the frame's base layer in one pass: the ground, lit to `beam`, the
/// whole thing faded up by `fade`.
pub fn compose_base(c: &Canvas, beam: f32, fade: f32) {
    let n = c.w * c.h;
    let dark = bg();
    let lit = bglit();
    let out = crate::canvas::back();
    let ba = a8(beam);
    let fa = a8(fade);

    for i in 0..n {
        let d = dark[i];
        let l = lit[i];
        let mix = |dc: u32, lc: u32| -> u32 {
            let v = dc as i32 + (((lc as i32 - dc as i32) * ba as i32) >> 8);
            ((v as u32) * fa) >> 8
        };
        out[i] = (mix((d >> 16) & 0xff, (l >> 16) & 0xff) << 16)
            | (mix((d >> 8) & 0xff, (l >> 8) & 0xff) << 8)
            | mix(d & 0xff, l & 0xff);
    }
}
