//! Anti-aliased polygon rasteriser.
//!
//! Shapes (the bat emblem, the wordmark letters) are defined as normalised
//! contours and baked once into 8-bit coverage masks, which the canvas then
//! composites cheaply every frame. Fill rule is even-odd, so a shape with a
//! hole is just two contours.

use core::cell::UnsafeCell;

use crate::canvas::{Shared, MAX_W};

/// 3x3 supersampling — 9 coverage levels, plenty for static art.
const SS: usize = 3;

const ARENA_BYTES: usize = 2 * 1024 * 1024;

static ARENA: Shared<[u8; ARENA_BYTES]> = Shared(UnsafeCell::new([0; ARENA_BYTES]));
static ARENA_USED: Shared<usize> = Shared(UnsafeCell::new(0));
static ROW_ACC: Shared<[u8; MAX_W]> = Shared(UnsafeCell::new([0; MAX_W]));

/// An 8-bit coverage bitmap living in the static arena.
pub struct Mask {
    pub w: usize,
    pub h: usize,
    off: usize,
}

impl Mask {
    pub fn data(&self) -> &'static mut [u8] {
        unsafe {
            core::slice::from_raw_parts_mut(
                (ARENA.0.get() as *mut u8).add(self.off),
                self.w * self.h,
            )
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

pub type Point = (f32, f32);

/// Rasterise `contours` (normalised to the unit square) into a `w` x `h` mask.
pub fn bake(contours: &[&[Point]], w: usize, h: usize) -> Mask {
    let m = alloc(w, h);
    let out = m.data();

    // Flatten every contour into edges in mask pixel space.
    let mut edges: [(f32, f32, f32, f32); 256] = [(0.0, 0.0, 0.0, 0.0); 256];
    let mut n_edges = 0usize;
    for c in contours {
        for i in 0..c.len() {
            let a = c[i];
            let b = c[(i + 1) % c.len()];
            if a.1 == b.1 {
                continue; // horizontal edges contribute no crossings
            }
            assert!(n_edges < edges.len(), "too many edges");
            edges[n_edges] = (a.0 * w as f32, a.1 * h as f32, b.0 * w as f32, b.1 * h as f32);
            n_edges += 1;
        }
    }

    let acc = unsafe { core::slice::from_raw_parts_mut(ROW_ACC.0.get() as *mut u8, MAX_W) };
    let mut xs: [f32; 64] = [0.0; 64];

    for py in 0..h {
        for a in acc[..w].iter_mut() {
            *a = 0;
        }

        for sy in 0..SS {
            let y = py as f32 + (sy as f32 + 0.5) / SS as f32;

            // Collect crossings of this scanline with every edge.
            let mut n = 0usize;
            for e in &edges[..n_edges] {
                let (x0, y0, x1, y1) = *e;
                if (y0 <= y) != (y1 <= y) {
                    if n < xs.len() {
                        xs[n] = x0 + (y - y0) * (x1 - x0) / (y1 - y0);
                        n += 1;
                    }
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
                let (xa, xb) = (xs[i], xs[i + 1]);
                let sa = crate::mathx::ceil(xa * SS as f32) as i32;
                let sb = crate::mathx::ceil(xb * SS as f32) as i32;
                for s in sa.max(0)..sb.min((w * SS) as i32) {
                    acc[s as usize / SS] += 1;
                }
                i += 2;
            }
        }

        let row = &mut out[py * w..py * w + w];
        for (px, a) in acc[..w].iter().enumerate() {
            let cov = *a as u32 * 255 / (SS * SS) as u32;
            row[px] = if cov > 255 { 255 } else { cov as u8 };
        }
    }

    m
}
