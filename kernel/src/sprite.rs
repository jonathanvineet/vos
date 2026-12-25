//! Pictures of the 3D models, baked once and then only composited.
//!
//! This follows `tools/preview_models.py`, which is the reference. Everything
//! after the rotation matrix is integer, because the kernel has no hardware
//! floats and may itself be emulated.
//!
//! Baking takes milliseconds, so it never happens in the frame loop and never
//! under a `sync::Lock`.

use crate::mathx::sin_deg;
use crate::models::{Model, MATERIALS, MODELS};
use crate::sync::Lock;
use crate::{log, time};
use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicI64, Ordering};

/// Grey and straight (not premultiplied) alpha, `w * h` of each.
pub struct Sprite {
    pub w: usize,
    pub h: usize,
    pub grey: Vec<u8>,
    pub alpha: Vec<u8>,
}

/// An 8-bit alpha as the 0..=256 that blending uses, so that opaque is opaque.
#[inline(always)]
pub fn level(alpha: u8) -> u32 {
    alpha as u32 + (alpha >> 7) as u32
}

/// In the order of `models::MODELS`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Icon {
    Emblem,
    Cowl,
    Batarang,
    Signal,
    Grapple,
    Car,
    Gargoyle,
    Tower,
    Console,
    Capsule,
}

const ICONS: usize = MODELS.len();

/// Frames in one turn of a launcher tile.
pub const TURN: usize = 24;

/// Up to this size the emblem is drawn front-on and brighter. Turned away it
/// loses its outline, and at its true grey it disappears.
const TINY: usize = 36;

impl Icon {
    pub const ALL: [Icon; ICONS] = [
        Icon::Emblem,
        Icon::Cowl,
        Icon::Batarang,
        Icon::Signal,
        Icon::Grapple,
        Icon::Car,
        Icon::Gargoyle,
        Icon::Tower,
        Icon::Console,
        Icon::Capsule,
    ];

    pub fn from_index(i: u8) -> Option<Icon> {
        Self::ALL.get(i as usize).copied()
    }

    fn model(self) -> &'static Model {
        &MODELS[self as usize]
    }

    /// The best resting angle: yaw and pitch in degrees.
    fn rest(self) -> (i32, i32) {
        match self {
            Icon::Emblem => (-24, 10),
            Icon::Cowl => (-30, 4),
            Icon::Batarang => (-28, 28),
            Icon::Signal => (-38, 8),
            Icon::Grapple => (-24, 14),
            Icon::Car => (-40, 16),
            Icon::Gargoyle => (-20, 6),
            Icon::Tower => (-32, 14),
            Icon::Console => (-28, 18),
            Icon::Capsule => (-26, 10),
        }
    }
}

// ---------------------------------------------------------------------------
// Cache
// ---------------------------------------------------------------------------

/// The sizes the interface uses, and so the only ones worth keeping. All of
/// them for every icon come to 0.9 MB.
pub const SIZES: [usize; 6] = [24, 36, 48, 64, 96, 160];

type Slots = [[Option<Arc<Sprite>>; SIZES.len()]; ICONS];
static CACHE: Lock<Slots> = Lock::new([const { [const { None }; SIZES.len()] }; ICONS]);

/// `icon` at rest, baked the first time it is asked for. Any size works, but
/// one that is not in `SIZES` is baked again each time.
pub fn get(icon: Icon, size: usize) -> Arc<Sprite> {
    let slot = SIZES.iter().position(|&s| s == size);
    if let Some(s) = slot {
        if let Some(found) = &CACHE.lock()[icon as usize][s] {
            return found.clone();
        }
    }
    let begin = time::micros();
    let fresh = Arc::new(bake(icon, size, None));
    log!("sprite: {} at {} px in {} us", icon.model().name, size, time::micros() - begin);
    let Some(s) = slot else { return fresh };
    // Two threads may both have baked it. Then the first one in is kept, and
    // the other is freed after the lock is released.
    let kept = CACHE.lock()[icon as usize][s].get_or_insert_with(|| fresh.clone()).clone();
    kept
}

/// Draw `icon` in a `size` x `size` frame: at rest, or at one frame of its turn,
/// which begins and ends at rest.
pub fn bake(icon: Icon, size: usize, turn: Option<usize>) -> Sprite {
    let tiny = icon == Icon::Emblem && size <= TINY && turn.is_none();
    let rest = if tiny { (0, 0) } else { icon.rest() };
    let gain = if tiny { 220 } else { 100 };
    let model = icon.model();
    let mut fit = Fit::around(model, &Pose::new(rest.0, rest.1));
    let mut yaw = rest.0;
    if let Some(frame) = turn {
        // One scale and centre for the whole turn, or it would seem to breathe.
        // Finding the scale means trying every frame, so remember it.
        let known = &TURN_SPAN[icon as usize];
        if known.load(Ordering::Relaxed) == 0 {
            for f in 0..TURN {
                fit.include(model, &Pose::new(rest.0 + step(f), rest.1));
            }
            known.store(fit.span, Ordering::Relaxed);
        }
        fit.span = known.load(Ordering::Relaxed);
        yaw += step(frame % TURN);
    }
    render(model, &Pose::new(yaw, rest.1), &fit, size, gain)
}

static TURN_SPAN: [AtomicI64; ICONS] = [const { AtomicI64::new(0) }; ICONS];

fn step(frame: usize) -> i32 {
    (frame * 360 / TURN) as i32
}

/// The emblem seen from straight ahead, with `gain` percent of its brightness.
/// It fills 88% of the frame's width.
pub fn bake_front(size: usize, gain: i64) -> Sprite {
    let model = Icon::Emblem.model();
    let pose = Pose::new(0, 0);
    render(model, &pose, &Fit::around(model, &pose), size, gain)
}

// ---------------------------------------------------------------------------
// Geometry
// ---------------------------------------------------------------------------

/// Fixed-point 1.0 for positions, normals and light.
const ONE: i64 = 1 << 14;
/// Camera distance, 4.2 units.
const CAMERA: i64 = 68_813;
/// Fraction bits of `1 / distance`. It stays below 0.32, so it fits in 24 bits.
const W_BITS: u32 = 25;

type V3 = [i64; 3];

fn dot(a: &V3, b: &V3) -> i64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// A rotation: turn by yaw, then tip by pitch.
struct Pose([V3; 3]);

impl Pose {
    fn new(yaw: i32, pitch: i32) -> Pose {
        let (sy, cy) = (sin_deg(yaw), sin_deg(yaw + 90));
        let (sp, cp) = (sin_deg(pitch), sin_deg(pitch + 90));
        let row = |r: [f32; 3]| r.map(|v| (v * ONE as f32) as i64);
        Pose([row([cy, 0.0, sy]), row([sp * sy, cp, -sp * cy]), row([-cp * sy, sp, cp * cy])])
    }

    /// `v` in camera space, scaled up by `ONE`.
    fn turn(&self, v: V3) -> V3 {
        [dot(&self.0[0], &v), dot(&self.0[1], &v), dot(&self.0[2], &v)]
    }

    fn place(&self, p: &[i16; 3]) -> V3 {
        self.turn(p.map(|v| v as i64)).map(|v| v >> 14)
    }
}

/// Where a point in camera space lands, before scaling, and its `1 / distance`.
fn project(p: &V3) -> (i64, i64, i64) {
    let w = (1i64 << (W_BITS + 14)) / (CAMERA - p[2]);
    (p[0] * w, p[1] * w, w)
}

/// How projected points are scaled and centred in the frame.
struct Fit {
    mid: (i64, i64),
    /// This much of the projection covers `FILL` percent of the frame.
    span: i64,
}

/// The part of the frame a resting model covers, and the most a turning one may.
const FILL: i64 = 88;
const FILL_TURNING: i64 = 98;

impl Fit {
    fn around(model: &Model, pose: &Pose) -> Fit {
        let (mut lo, mut hi) = ((i64::MAX, i64::MAX), (i64::MIN, i64::MIN));
        for p in model.positions {
            let (x, y, _) = project(&pose.place(p));
            lo = (lo.0.min(x), lo.1.min(y));
            hi = (hi.0.max(x), hi.1.max(y));
        }
        Fit {
            mid: ((lo.0 + hi.0) / 2, (lo.1 + hi.1) / 2),
            span: (hi.0 - lo.0).max(hi.1 - lo.1).max(1),
        }
    }

    /// Zoom out if this pose would leave the frame.
    fn include(&mut self, model: &Model, pose: &Pose) {
        for p in model.positions {
            let (x, y, _) = project(&pose.place(p));
            let reach = (x - self.mid.0).abs().max((y - self.mid.1).abs());
            self.span = self.span.max(reach * 2 * FILL / FILL_TURNING);
        }
    }
}

// ---------------------------------------------------------------------------
// Light
// ---------------------------------------------------------------------------

// Unit vectors towards the light. One wide source behind and above, so that both
// edges catch it, and a faint fill from the front.
const BACK_LEFT: V3 = [-10_187, 8_215, -9_858];
const BACK_RIGHT: V3 = [10_813, 5_570, -10_977];
const TOP: V3 = [0, 15_407, -5_573];
const FRONT: V3 = [-7_382, 5_742, 13_452];
const SIDE: V3 = [13_120, 1_640, 9_676];

/// Grey level of a face. `n` is its normal in model space and `at` its middle in
/// camera space.
fn shade(pose: &Pose, n: &[i8; 3], at: &V3, material: usize) -> i64 {
    let m = &MATERIALS[material];
    if m.emissive {
        return m.grey as i64;
    }
    let n = n.map(|v| v as i64);
    let len = ((dot(&n, &n) as u64) << 16).isqrt().max(1) as i64;
    let n = pose.turn(n).map(|v| v * 256 / len);

    let facing = |l: &V3| (dot(&n, l) >> 14).max(0);
    let back = facing(&BACK_LEFT).max(facing(&BACK_RIGHT));
    let top = facing(&TOP);
    // 0.14, 0.80, 0.38, 1.05 and 1.60.
    let lit = 2_294
        + ((13_107 * facing(&FRONT) + 6_226 * facing(&SIDE) + 17_203 * top + 26_214 * back) >> 14);

    // Faces nearly edge-on to the viewer catch the light behind.
    let eye = [-at[0], -at[1], CAMERA - at[2]];
    let towards = dot(&n, &eye) / (dot(&eye, &eye) as u64).isqrt().max(1) as i64;
    let graze = ONE - towards.clamp(0, ONE);
    let rim = (120 * back.max(top * 6 / 10) * ((graze * graze) >> 14)) >> 14;

    let x = m.grey as i64 * lit + rim;
    // A knee, so that only lamps reach white.
    let knee = 150 * ONE;
    if x < knee { x >> 14 } else { ((knee + (x - knee) / 2) >> 14).min(240) }
}

// ---------------------------------------------------------------------------
// Drawing
// ---------------------------------------------------------------------------

/// Samples per pixel along each axis.
const SS: usize = 3;
/// Fraction bits of a position on the screen, in samples.
const SUB: i64 = 16;
/// Samples held at once: 512 KB. Larger pictures are drawn in bands.
const BUFFER: usize = 128 * 1024;

struct Corner {
    x: i64,
    y: i64,
    w: i64,
    at: V3,
}

fn render(model: &Model, pose: &Pose, fit: &Fit, size: usize, gain: i64) -> Sprite {
    let mut out = Sprite { w: size, h: size, grey: vec![0; size * size], alpha: vec![0; size * size] };
    if size == 0 {
        return out;
    }
    let side = size * SS;
    let scale = side as i64 * SUB * FILL;
    let centre = side as i64 * SUB / 2;
    let place = |d: i64| d * scale / (fit.span * 100);
    let corners: Vec<Corner> = model
        .positions
        .iter()
        .map(|p| {
            let at = pose.place(p);
            let (x, y, w) = project(&at);
            Corner { x: centre + place(x - fit.mid.0), y: centre - place(y - fit.mid.1), w, at }
        })
        .collect();

    // Faces towards the viewer, with their grey and the rows they reach.
    let mut faces: Vec<([u16; 3], u8, i64, i64)> = Vec::with_capacity(model.triangles.len());
    for (i, t) in model.triangles.iter().enumerate() {
        let [a, b, c] = t.map(|v| &corners[v as usize]);
        // y points down here, so faces towards the viewer come out negative.
        if (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x) >= 0 {
            continue;
        }
        let middle = [0, 1, 2].map(|k| (a.at[k] + b.at[k] + c.at[k]) / 3);
        let grey = shade(pose, &model.normals[i], &middle, model.materials[i] as usize);
        let grey = (grey * gain / 100).clamp(0, 255) as u8;
        faces.push((*t, grey, a.y.min(b.y).min(c.y) / SUB, a.y.max(b.y).max(c.y) / SUB + 1));
    }

    // Each sample holds `1 / distance` in its upper 24 bits and the grey below,
    // so one comparison does for both. Zero is empty.
    let rows = (BUFFER / (side * SS)).clamp(1, size);
    let mut samples = vec![0u32; side * rows * SS];
    let mut first = 0;
    while first < size {
        let rows = rows.min(size - first);
        let (top, bottom) = ((first * SS) as i64, ((first + rows) * SS) as i64);
        let mut touched = false;
        for (t, grey, from, to) in &faces {
            if *from < bottom && *to >= top {
                if !touched {
                    samples.fill(0);
                    touched = true;
                }
                let [a, b, c] = t.map(|v| &corners[v as usize]);
                fill(&mut samples, side, (*from).max(top), (*to).min(bottom - 1), top, [a, b, c], *grey);
            }
        }
        if touched {
            for y in 0..rows {
                for x in 0..size {
                    let (mut n, mut sum) = (0u32, 0u32);
                    for sy in 0..SS {
                        let i = (y * SS + sy) * side + x * SS;
                        for &s in &samples[i..i + SS] {
                            n += (s != 0) as u32;
                            sum += s & 0xff;
                        }
                    }
                    if n != 0 {
                        let i = (first + y) * size + x;
                        out.grey[i] = ((sum + n / 2) / n) as u8;
                        out.alpha[i] = (n * 255 / (SS * SS) as u32) as u8;
                    }
                }
            }
        }
        first += rows;
    }
    out
}

/// Fill one triangle on rows `from..=to`. `samples` starts at row `top`.
fn fill(samples: &mut [u32], side: usize, from: i64, to: i64, top: i64, t: [&Corner; 3], grey: u8) {
    let [a, b, c] = t;
    // For the edge opposite each corner: how far inside a point is, as a value at
    // the origin and its change per sample along x and y.
    let edge = |p: &Corner, q: &Corner| {
        let (dx, dy) = (q.x - p.x, q.y - p.y);
        let half = SUB / 2;
        (dy * (half - p.x) - dx * (half - p.y), dy * SUB, -dx * SUB)
    };
    let edges = [edge(b, c), edge(c, a), edge(a, b)];
    let area = (b.y - a.y) * (c.x - a.x) - (b.x - a.x) * (c.y - a.y);
    let (wb, wc) = (b.w - a.w, c.w - a.w);
    let slope = ((edges[1].1 * wb + edges[2].1 * wc) << 8) / area;

    for y in from.max(0)..=to {
        // The run of samples inside all three edges.
        let (mut x0, mut x1) = (0, side as i64 - 1);
        for (at, dx, dy) in edges {
            let v = at + dy * y;
            if dx > 0 {
                x0 = x0.max(-v.div_euclid(dx));
            } else if dx < 0 {
                x1 = x1.min(v.div_euclid(-dx));
            } else if v < 0 {
                x1 = -1;
            }
        }
        if x0 > x1 {
            continue;
        }
        let inside = |e: (i64, i64, i64)| e.0 + e.1 * x0 + e.2 * y;
        // `1 / distance` is linear on the screen. Eight more fraction bits.
        let mut w = (a.w << 8) + ((inside(edges[1]) * wb + inside(edges[2]) * wc) << 8) / area;
        let row = (y - top) as usize * side;
        for s in &mut samples[row + x0 as usize..=row + x1 as usize] {
            let v = (w as u32 & !0xff) | grey as u32;
            if v > *s {
                *s = v;
            }
            w += slope;
        }
    }
}
