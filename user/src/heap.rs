//! Program heap: a free list for each power of two, refilled from the kernel.
//! Programs have one thread, so there is nothing to lock.

use crate::sys;
use core::alloc::{GlobalAlloc, Layout};
use core::cell::UnsafeCell;
use core::ptr::null_mut;

const SMALLEST: u32 = 4; // 16 bytes
const CLASSES: usize = 24; // up to 128 MiB, more than a program can have
const CHUNK: usize = 64 * 1024;
const PAGE: usize = 4096;

struct Heap(UnsafeCell<State>);

struct State {
    free: [*mut u8; CLASSES],
    next: usize,
    end: usize,
}

unsafe impl Sync for Heap {}

#[global_allocator]
static HEAP: Heap = Heap(UnsafeCell::new(State { free: [null_mut(); CLASSES], next: 0, end: 0 }));

fn class(layout: &Layout) -> Option<usize> {
    let bits = layout.size().max(layout.align()).max(1).checked_next_power_of_two()?.trailing_zeros();
    let c = bits.max(SMALLEST) - SMALLEST;
    ((c as usize) < CLASSES).then_some(c as usize)
}

unsafe impl GlobalAlloc for Heap {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let Some(c) = class(&layout) else { return null_mut() };
        let s = &mut *self.0.get();
        let p = s.free[c];
        if !p.is_null() {
            s.free[c] = *(p as *mut *mut u8);
            return p;
        }
        let size = 1usize << (c as u32 + SMALLEST);
        if size >= CHUNK {
            // Memory from the kernel is only page aligned.
            if layout.align() > PAGE {
                return null_mut();
            }
            return sys::map(size).unwrap_or(null_mut());
        }
        let at = s.next.next_multiple_of(size);
        if s.end == 0 || at + size > s.end {
            // The page alignment of a chunk covers every class up to a page.
            if layout.align() > PAGE {
                return null_mut();
            }
            let Ok(p) = sys::map(CHUNK) else { return null_mut() };
            s.next = p as usize + size;
            s.end = p as usize + CHUNK;
            return p;
        }
        s.next = at + size;
        at as *mut u8
    }

    unsafe fn dealloc(&self, p: *mut u8, layout: Layout) {
        if let Some(c) = class(&layout) {
            let s = &mut *self.0.get();
            *(p as *mut *mut u8) = s.free[c];
            s.free[c] = p;
        }
    }
}
