//! The Gotham art: bat emblem, VOS wordmark, city skyline, and the searchlight
//! glow map. Everything here is baked once at startup and then only composited.

use crate::canvas::{a8, bg, Canvas, Shared, MAX_PIX};
use crate::mathx::{exp_neg, fabs};
use crate::raster::{self, Mask, Point};
use crate::theme::{self, Rgb};
use core::cell::UnsafeCell;

/// The background with the searchlight at full strength already composited in.
/// Every frame is a lerp between `bg` and this, which keeps the per-pixel work
/// down to a single pass.
static BGLIT: Shared<[Rgb; MAX_PIX]> = Shared(UnsafeCell::new([0; MAX_PIX]));

pub fn bglit() -> &'static mut [Rgb] {
    unsafe { core::slice::from_raw_parts_mut(BGLIT.0.get() as *mut Rgb, MAX_PIX) }
}

// ---------------------------------------------------------------------------
// Bat emblem
// ---------------------------------------------------------------------------

/// Emblem width : height. Real bat emblems are wide; 2.6:1 reads right.
pub const EMBLEM_ASPECT: f32 = 2.6;

/// Upper edge of the right wing, centre out to the tip. x: 0 = centre,
/// 1 = wing tip. y spans -0.5..0.5, top to bottom.
#[rustfmt::skip]
const TOP: [Point; 9] = [
    ( 0.000, -0.215), // crown, the dip between the ears
    ( 0.048, -0.300), // inner ear
    ( 0.105, -0.425), // ear tip
    ( 0.162, -0.262), // outer ear
    ( 0.235, -0.205), // shoulder
    ( 0.400, -0.240),
    ( 0.600, -0.295),
    ( 0.800, -0.340),
    ( 1.000, -0.370), // wing tip, leading edge
];

/// Where the underside's scallops meet, from the wing tip inward. The membrane
/// hangs between consecutive anchors as an arc.
#[rustfmt::skip]
const NOTCHES: [Point; 5] = [
    ( 0.975, -0.205), // wing tip, trailing edge
    ( 0.845, -0.145),
    ( 0.660, -0.100),
    ( 0.470, -0.055),
    ( 0.268, -0.005),
];

/// How far each scallop sags below the straight line between its anchors.
/// They deepen toward the body, which is what makes a wing read as a wing.
const SAGS: [f32; 4] = [0.075, 0.088, 0.098, 0.105];

const TAIL: Point = (0.000, 0.470);
/// Control point for the body edge, from the innermost notch down to the tail.
const BODY_CTRL: Point = (0.205, 0.190);

/// Sample a quadratic Bezier at `t`.
#[inline]
fn quad(p0: Point, p1: Point, p2: Point, t: f32) -> Point {
    let u = 1.0 - t;
    (
        u * u * p0.0 + 2.0 * u * t * p1.0 + t * t * p2.0,
        u * u * p0.1 + 2.0 * u * t * p1.1 + t * t * p2.1,
    )
}

const ARC_STEPS: usize = 10;
const MAX_HALF: usize = TOP.len() + (SAGS.len() + 1) * (ARC_STEPS + 1) + 2;

/// Bake the emblem `w` pixels wide.
///
/// The outline is built rather than tabulated: straight segments along the top,
/// then Bezier arcs for the underside, so the wing curves instead of showing
/// polygon teeth.
pub fn bake_emblem(w: usize) -> Mask {
    let h = (w as f32 / EMBLEM_ASPECT) as usize;
    let mut half = [(0.0f32, 0.0f32); MAX_HALF];
    let mut n = 0usize;

    // Upper edge, centre out to the wing tip.
    for p in TOP.iter() {
        half[n] = *p;
        n += 1;
    }

    // Underside: one sagging arc per scallop, working back in from the tip.
    for i in 0..SAGS.len() {
        let a = NOTCHES[i];
        let b = NOTCHES[i + 1];
        // A quadratic reaches half its control offset at the midpoint, so the
        // control sits twice the desired sag below the chord.
        let ctrl = ((a.0 + b.0) * 0.5, (a.1 + b.1) * 0.5 + SAGS[i] * 2.0);
        for s in 0..ARC_STEPS {
            half[n] = quad(a, ctrl, b, s as f32 / ARC_STEPS as f32);
            n += 1;
        }
    }

    // Body: from the innermost notch down to the tail point.
    let a = NOTCHES[NOTCHES.len() - 1];
    for s in 0..=ARC_STEPS {
        half[n] = quad(a, BODY_CTRL, TAIL, s as f32 / ARC_STEPS as f32);
        n += 1;
    }

    // Mirror into one closed contour, in unit-square space.
    let mut pts = [(0.0f32, 0.0f32); MAX_HALF * 2];
    let mut m = 0usize;
    for p in half[..n].iter() {
        pts[m] = (0.5 + p.0 * 0.5, 0.5 + p.1);
        m += 1;
    }
    // Walk back down the left half, skipping the two shared centre points.
    for i in 1..n - 1 {
        let p = half[n - 1 - i];
        pts[m] = (0.5 - p.0 * 0.5, 0.5 + p.1);
        m += 1;
    }

    raster::bake(&[&pts[..m]], w, h)
}

// ---------------------------------------------------------------------------
// Wordmark — angular art-deco V O S
// ---------------------------------------------------------------------------

#[rustfmt::skip]
const LETTER_V: [Point; 7] = [
    (0.00, 0.00), (0.24, 0.00), (0.50, 0.66), (0.76, 0.00),
    (1.00, 0.00), (0.62, 1.00), (0.38, 1.00),
];

#[rustfmt::skip]
const LETTER_O_OUTER: [Point; 8] = [
    (0.22, 0.00), (0.78, 0.00), (1.00, 0.22), (1.00, 0.78),
    (0.78, 1.00), (0.22, 1.00), (0.00, 0.78), (0.00, 0.22),
];

#[rustfmt::skip]
const LETTER_O_INNER: [Point; 8] = [
    (0.38, 0.22), (0.62, 0.22), (0.78, 0.38), (0.78, 0.62),
    (0.62, 0.78), (0.38, 0.78), (0.22, 0.62), (0.22, 0.38),
];

#[rustfmt::skip]
const LETTER_S: [Point; 12] = [
    (0.00, 0.00), (1.00, 0.00), (1.00, 0.22), (0.28, 0.22),
    (0.28, 0.39), (1.00, 0.39), (1.00, 1.00), (0.00, 1.00),
    (0.00, 0.78), (0.72, 0.78), (0.72, 0.61), (0.00, 0.61),
];

pub struct Wordmark {
    pub letters: [Mask; 3],
}

/// Bake V, O and S, each `w` x `h` pixels.
pub fn bake_wordmark(w: usize, h: usize) -> Wordmark {
    Wordmark {
        letters: [
            raster::bake(&[&LETTER_V[..]], w, h),
            raster::bake(&[&LETTER_O_OUTER[..], &LETTER_O_INNER[..]], w, h),
            raster::bake(&[&LETTER_S[..]], w, h),
        ],
    }
}

// ---------------------------------------------------------------------------
// Background: sky gradient, vignette, grain, skyline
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

pub fn bake_background(c: &Canvas) {
    let (w, h) = (c.w, c.h);
    let buf = bg();
    let mut rng = Lcg(0x1337_c0de);

    let cx = w as f32 * 0.5;
    let cy = h as f32 * 0.42;
    let inv_maxd2 = 1.0 / (cx * cx + cy * cy);

    for y in 0..h {
        let v = y as f32 / h as f32;
        // Sky: deepest at the top, lifting gently toward the horizon.
        let lift = v * v * 1.25;
        let sky = theme::mix(theme::VOID, theme::SLATE, lift);

        for x in 0..w {
            let dx = x as f32 - cx;
            let dy = y as f32 - cy;
            // Vignette straight from squared distance — no sqrt needed.
            let d2 = (dx * dx + dy * dy) * inv_maxd2;
            let vig = 1.0 - 0.85 * d2.min(1.0);
            let col = theme::scale(sky, vig);

            // Film grain, so the large flat areas don't band.
            let n = rng.below(7) as i32 - 3;
            let (r, g, b) = theme::parts(col);
            buf[y * w + x] = theme::rgb(
                (r as i32 + n).clamp(0, 255) as u32,
                (g as i32 + n).clamp(0, 255) as u32,
                (b as i32 + n + 1).clamp(0, 255) as u32,
            );
        }
    }

    skyline(c, &mut rng);
}

/// Procedural city silhouette occupying the bottom band of the frame.
fn skyline(c: &Canvas, rng: &mut Lcg) {
    let (w, h) = (c.w, c.h);
    let buf = bg();
    let base = h as i32;
    let min_h = (h as f32 * 0.055) as u32;
    let var_h = (h as f32 * 0.055) as u32;

    let mut x = -18i32;
    while x < w as i32 {
        let bw = 24 + rng.below(64) as i32;
        let bh = (min_h + rng.below(var_h)) as i32;
        let top = base - bh;

        for by in top.max(0)..base {
            for bx in x.max(0)..(x + bw).min(w as i32) {
                let i = by as usize * w + bx as usize;
                // Solid black mass with a one-pixel cold rim along the roof.
                buf[i] = if by == top {
                    theme::scale(theme::STEEL, 0.5)
                } else {
                    theme::VOID
                };
            }
        }

        // Sparse lit windows.
        let mut wy = top + 7;
        while wy < base - 5 {
            let mut wx = x + 5;
            while wx < x + bw - 4 {
                if rng.below(100) < 12 {
                    let lit = theme::scale(theme::EMBER, 0.3 + rng.below(50) as f32 / 100.0);
                    for dy in 0..2 {
                        for dx in 0..2 {
                            let (px, py) = (wx + dx, wy + dy);
                            if px >= 0 && px < w as i32 && py >= 0 && py < base {
                                buf[py as usize * w + px as usize] = lit;
                            }
                        }
                    }
                }
                wx += 7;
            }
            wy += 9;
        }

        x += bw + 2 + rng.below(9) as i32;
    }
}

// ---------------------------------------------------------------------------
// Searchlight
// ---------------------------------------------------------------------------

/// Bake the bat-signal into `BGLIT`: a soft halo behind the emblem plus the
/// projector cone climbing out of the rooftops, added over the background.
pub fn bake_glow(c: &Canvas, ecx: f32, ecy: f32) {
    let (w, h) = (c.w, c.h);
    let src = bg();
    let dst = bglit();

    let radius = h as f32 * 0.60;
    let inv_r2 = 1.0 / (radius * radius);
    let apex_x = w as f32 * 0.46;
    let apex_y = h as f32 * 1.02;
    let inv_climb = 1.0 / (h as f32 * 0.85);
    let (lr, lg, lb) = theme::parts(theme::BEAM);
    let mut rng = Lcg(0x9e37_79b9);

    for y in 0..h {
        for x in 0..w {
            let dx = x as f32 - ecx;
            let dy = y as f32 - ecy;
            let halo = exp_neg((dx * dx + dy * dy) * inv_r2 * 2.1);

            // Beam cone: distance off the axis, widening with height.
            let vx = x as f32 - apex_x;
            let vy = y as f32 - apex_y; // negative above the apex
            let cone = if vy < -1.0 {
                let spread = -vy * 0.55 + 40.0;
                let off = fabs(vx + vy * 0.10) / spread;
                // Fade as the beam climbs away from the projector.
                let rise = (-vy / (h as f32 * 0.30)).min(1.0);
                exp_neg(off * off * 1.9) * exp_neg(-vy * inv_climb) * rise * 0.72
            } else {
                0.0
            };

            let i = y * w + x;
            // Dither by a fraction of a level: the falloff is smooth enough
            // that 8-bit quantisation would otherwise show as rings.
            let dither = (rng.below(256) as f32 - 128.0) / 256.0;
            let a = a8((halo + cone).min(1.0)) + if dither > 0.0 { 1 } else { 0 };
            let a = a.min(256);
            let d = src[i];
            let f = |dc: u32, s: u32| -> u32 {
                let v = dc + ((s * a) >> 8);
                if v > 255 { 255 } else { v }
            };
            dst[i] = (f((d >> 16) & 0xff, lr) << 16)
                | (f((d >> 8) & 0xff, lg) << 8)
                | f(d & 0xff, lb);
        }
    }
}

/// Lay down the frame's base layer in one pass: the background, lit by the
/// searchlight at intensity `beam`, the whole thing faded up by `fade`.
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
