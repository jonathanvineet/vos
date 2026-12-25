//! Coverage masks for the small shapes in `marks`: 8 bits per pixel, baked once
//! during boot into a static arena, and only composited afterwards.

use crate::canvas::Shared;
use core::cell::UnsafeCell;

const ARENA_BYTES: usize = 64 * 1024;

static ARENA: Shared<[u8; ARENA_BYTES]> = Shared(UnsafeCell::new([0; ARENA_BYTES]));
static ARENA_USED: Shared<usize> = Shared(UnsafeCell::new(0));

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
