//! The scene behind the type: the emblem mask, the ground, and the light.
//!
//! Everything here is baked once at startup and only composited afterwards.

use crate::canvas::{a8, bg, Canvas, Shared, MAX_PIX};
use crate::emblem;
use crate::mathx::exp_neg;
use crate::raster::{self, Mask};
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
