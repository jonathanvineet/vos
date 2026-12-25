//! Anti-aliased rasteriser.
//!
//! Two kinds of thing get baked into 8-bit coverage masks here: filled
//! contours (the bat emblem) and stroked polylines (every glyph the system
//! face sets). Masks are baked once at startup and only composited afterwards,
//! so this code never runs inside the frame loop and can afford to supersample.
//!
//! Fill rule is even-odd, so a shape with a hole is just two contours.

use core::cell::UnsafeCell;

use crate::canvas::{Shared, MAX_W};
use crate::mathx::{ceil, fabs, sqrt};

/// 3x3 supersampling — 9 coverage levels, plenty for static art.
const SS: usize = 3;

const ARENA_BYTES: usize = 2 * 1024 * 1024;

static ARENA: Shared<[u8; ARENA_BYTES]> = Shared(UnsafeCell::new([0; ARENA_BYTES]));
static ARENA_USED: Shared<usize> = Shared(UnsafeCell::new(0));
static ROW_ACC: Shared<[u8; MAX_W]> = Shared(UnsafeCell::new([0; MAX_W]));

pub type Point = (f32, f32);

/// An 8-bit coverage bitmap living in the static arena.
#[derive(Clone, Copy)]
pub struct Mask {
    pub w: usize,
    pub h: usize,
    off: usize,
}

impl Mask {
    pub const EMPTY: Mask = Mask { w: 0, h: 0, off: 0 };

    pub fn data(&self) -> &'static mut [u8] {
        unsafe {
            core::slice::from_raw_parts_mut((ARENA.0.get() as *mut u8).add(self.off), self.w * self.h)
        }
    }
}

fn alloc(w: usize, h: usize) -> Mask {
    unsafe {
        let used = &mut *ARENA_USED.0.get();
        let off = *used;
        let n = w * h;
        assert!(off + n <= ARENA_BYTES, "raster arena exhausted");
        *used += n;
        let m = Mask { w, h, off };
        for p in m.data().iter_mut() {
            *p = 0;
        }
        m
    }
}

/// A new, empty mask, for shapes that work out their own coverage.
pub fn blank(w: usize, h: usize) -> Mask {
    alloc(w, h)
}

/// Bytes of the arena used so far, and its size.
pub fn arena() -> (usize, usize) {
    (unsafe { *ARENA_USED.0.get() }, ARENA_BYTES)
}

/// Scan-convert `contours` (already in mask pixel space) and add the coverage
/// into `m`, saturating. Adding rather than replacing is what lets a glyph be
/// built from many overlapping stroke quads. `E` is the most edges there can be;
/// clearing room for them is most of the cost of a small shape.
fn scan_add<const E: usize>(m: &Mask, contours: &[&[Point]]) {
    let (w, h) = (m.w, m.h);
    let out = m.data();

    let mut edges: [(f32, f32, f32, f32); E] = [(0.0, 0.0, 0.0, 0.0); E];
    let mut n_edges = 0usize;
    let (mut ytop, mut ybot) = (f32::MAX, f32::MIN);
    for c in contours {
        for i in 0..c.len() {
            let a = c[i];
            let b = c[(i + 1) % c.len()];
            if a.1 == b.1 {
                continue; // horizontal edges contribute no crossings
            }
            if n_edges >= edges.len() {
                break;
            }
            edges[n_edges] = (a.0, a.1, b.0, b.1);
            n_edges += 1;
            ytop = ytop.min(a.1.min(b.1));
            ybot = ybot.max(a.1.max(b.1));
        }
    }
    if n_edges == 0 {
        return;
    }

    let y_from = (ytop.max(0.0)) as usize;
    let y_to = (ceil(ybot).max(0.0) as usize).min(h);

    let acc = unsafe { core::slice::from_raw_parts_mut(ROW_ACC.0.get() as *mut u8, MAX_W) };
    let mut xs: [f32; 64] = [0.0; 64];

    for py in y_from..y_to {
        for a in acc[..w].iter_mut() {
            *a = 0;
        }

        for sy in 0..SS {
            let y = py as f32 + (sy as f32 + 0.5) / SS as f32;

            let mut n = 0usize;
            for e in &edges[..n_edges] {
                let (x0, y0, x1, y1) = *e;
                if (y0 <= y) != (y1 <= y) && n < xs.len() {
                    xs[n] = x0 + (y - y0) * (x1 - x0) / (y1 - y0);
                    n += 1;
                }
            }
            if n < 2 {
                continue;
            }

            // Insertion sort — n is small.
            for i in 1..n {
                let v = xs[i];
                let mut j = i;
                while j > 0 && xs[j - 1] > v {
                    xs[j] = xs[j - 1];
                    j -= 1;
                }
                xs[j] = v;
            }

            // Even-odd: fill between consecutive pairs, at subpixel columns.
            let mut i = 0;
            while i + 1 < n {
                let sa = ceil(xs[i] * SS as f32) as i32;
                let sb = ceil(xs[i + 1] * SS as f32) as i32;
                for s in sa.max(0)..sb.min((w * SS) as i32) {
                    acc[s as usize / SS] += 1;
                }
                i += 2;
            }
        }

        let row = &mut out[py * w..py * w + w];
        for (px, a) in acc[..w].iter().enumerate() {
            if *a == 0 {
                continue;
            }
            let cov = *a as u32 * 255 / (SS * SS) as u32;
            let v = row[px] as u32 + cov;
            row[px] = if v > 255 { 255 } else { v as u8 };
        }
    }
}

/// Bake filled `contours`, given normalised to the unit square, into a new
/// `w` x `h` mask.
pub fn bake(contours: &[&[Point]], w: usize, h: usize) -> Mask {
    let m = alloc(w, h);
    let mut scaled = [(0.0f32, 0.0f32); 1024];
    let mut refs: [&[Point]; 8] = [&[]; 8];
    let mut used = 0usize;
    let mut n_refs = 0usize;

    for c in contours.iter().take(8) {
        let start = used;
        for p in c.iter() {
            scaled[used] = (p.0 * w as f32, p.1 * h as f32);
            used += 1;
        }
        // Safety: `scaled` outlives this call and each slice is disjoint.
        refs[n_refs] = unsafe { core::slice::from_raw_parts(scaled.as_ptr().add(start), used - start) };
        n_refs += 1;
    }

    scan_add::<1024>(&m, &refs[..n_refs]);
    m
}

/// Sweep a round pen of diameter `width` along each polyline in `lines`, in
/// mask pixel space, and bake the result.
///
/// Each segment becomes a quad and each vertex a disc; they are scanned
/// separately and their coverage saturates together, which gives round caps
/// and joins without any polygon clipping.
pub fn bake_strokes(lines: &[&[Point]], width: f32, w: usize, h: usize) -> Mask {
    let m = alloc(w, h);
    let r = width * 0.5;
    // The pen. A decagon is indistinguishable from a circle at these sizes.
    let mut pen = [(0.0f32, 0.0f32); 10];
    for (k, d) in pen.iter_mut().enumerate() {
        let a = k as f32 * (core::f32::consts::TAU / 10.0);
        *d = (r * cos(a), r * sin(a));
    }

    for line in lines {
        for i in 0..line.len() {
            // Disc at every vertex: caps at the ends, joins in between.
            let p = line[i];
            let disc = pen.map(|d| (p.0 + d.0, p.1 + d.1));
            scan_add::<10>(&m, &[&disc[..]]);

            if i + 1 == line.len() {
                continue;
            }
            let q = line[i + 1];
            let (dx, dy) = (q.0 - p.0, q.1 - p.1);
            let len = sqrt(dx * dx + dy * dy);
            if len < 1e-4 {
                continue;
            }
            // Offset perpendicular to the segment by half the pen width.
            let (nx, ny) = (-dy / len * r, dx / len * r);
            let quad = [
                (p.0 + nx, p.1 + ny),
                (q.0 + nx, q.1 + ny),
                (q.0 - nx, q.1 - ny),
                (p.0 - nx, p.1 - ny),
            ];
            scan_add::<4>(&m, &[&quad[..]]);
        }
    }

    m
}

// Small-angle trig for the pen decagon. Only used while baking.
fn cos(a: f32) -> f32 {
    sin(a + core::f32::consts::FRAC_PI_2)
}

fn sin(a: f32) -> f32 {
    // Wrap into -pi..pi, then a 7th-order Taylor series, which is exact enough
    // well past the precision a coverage mask can show.
    let tau = core::f32::consts::TAU;
    let mut x = a - tau * ((a / tau) as i32 as f32);
    if x > core::f32::consts::PI {
        x -= tau;
    } else if x < -core::f32::consts::PI {
        x += tau;
    }
    let x2 = x * x;
    let r = x * (1.0 - x2 / 6.0 * (1.0 - x2 / 20.0 * (1.0 - x2 / 42.0)));
    if fabs(r) > 1.0 {
        if r > 0.0 {
            1.0
        } else {
            -1.0
        }
    } else {
        r
    }
}
