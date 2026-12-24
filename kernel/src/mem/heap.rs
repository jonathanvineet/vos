//! The kernel heap.
//!
//! Small requests come from slabs: single pages cut into equal pieces. An empty
//! slab goes back for general use, so a burst of one size does not pin memory.
//! Everything else comes from one address-ordered list that merges neighbours
//! when they are freed.
//!
//! The heap never fails for lack of physical memory: `unmapped` tells
//! `mem::space` how much it must leave for the heap to reach its full size.

use super::{paging, HEAP_BASE, PAGE};
use crate::sync::Lock;
use core::alloc::{GlobalAlloc, Layout};
use core::ptr::null_mut;
use core::sync::atomic::{AtomicU64, Ordering};

const HEAP_MAX: u64 = 48 * 1024 * 1024;
const GROW_MIN: u64 = 256 * 1024;
const GRAIN: usize = 16;
const CLASSES: usize = 6; // 16, 32, ... 512
const LARGEST_CLASS: usize = GRAIN << (CLASSES - 1);
const SLAB: usize = PAGE as usize;

struct Node {
    size: usize,
    next: *mut Node,
}

/// Header at the start of a slab's page. The pieces follow it.
struct Slab {
    prev: *mut Slab,
    next: *mut Slab,
    free: *mut Node,
    live: usize,
}

struct Heap {
    /// For each size, the slabs with a piece to spare.
    classes: [*mut Slab; CLASSES],
    large: *mut Node,
    /// Bytes handed out, after rounding.
    used: usize,
}

unsafe impl Send for Heap {}

static HEAP: Lock<Heap> = Lock::new(Heap {
    classes: [null_mut(); CLASSES],
    large: null_mut(),
    used: 0,
});

/// Bytes mapped so far.
static MAPPED: AtomicU64 = AtomicU64::new(0);

/// How much more physical memory the heap could still ask for.
pub fn unmapped() -> u64 {
    HEAP_MAX - MAPPED.load(Ordering::Relaxed)
}

struct KernelAlloc;

#[global_allocator]
static ALLOC: KernelAlloc = KernelAlloc;

fn class_of(layout: &Layout) -> Option<usize> {
    let size = layout.size().max(layout.align()).max(GRAIN).next_power_of_two();
    (size <= LARGEST_CLASS).then(|| (size / GRAIN).trailing_zeros() as usize)
}

unsafe impl GlobalAlloc for KernelAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // Far above anything the heap can hold, and safe to round and add to.
        if layout.size() as u64 > HEAP_MAX || layout.align() as u64 > HEAP_MAX {
            return null_mut();
        }
        let mut h = HEAP.lock();
        match class_of(&layout) {
            Some(c) => h.alloc_small(c),
            None => h.alloc_large(layout.size().next_multiple_of(GRAIN), layout.align()),
        }
    }

    unsafe fn dealloc(&self, p: *mut u8, layout: Layout) {
        let mut h = HEAP.lock();
        match class_of(&layout) {
            Some(c) => {
                h.free_small(p, c);
                h.used -= GRAIN << c;
            }
            None => {
                let size = layout.size().next_multiple_of(GRAIN);
                h.insert(p as usize, size);
                h.used -= size;
            }
        }
    }
}

impl Heap {
    unsafe fn alloc_small(&mut self, c: usize) -> *mut u8 {
        if self.classes[c].is_null() {
            let page = self.carve(SLAB, SLAB);
            if page.is_null() {
                return page;
            }
            // Pieces start at a multiple of their size, past the header, so
            // each is aligned to its size.
            let size = GRAIN << c;
            let mut free = null_mut();
            for at in (size_of::<Slab>().next_multiple_of(size)..SLAB - size + 1).step_by(size).rev() {
                let node = page.add(at) as *mut Node;
                (*node).next = free;
                free = node;
            }
            let slab = page as *mut Slab;
            slab.write(Slab { prev: null_mut(), next: null_mut(), free, live: 0 });
            self.classes[c] = slab;
        }
        let slab = self.classes[c];
        let node = (*slab).free;
        (*slab).free = (*node).next;
        (*slab).live += 1;
        if (*slab).free.is_null() {
            self.unlink(slab, c);
        }
        self.used += GRAIN << c;
        node as *mut u8
    }

    unsafe fn free_small(&mut self, p: *mut u8, c: usize) {
        let slab = (p as usize & !(SLAB - 1)) as *mut Slab;
        let node = p as *mut Node;
        let was_full = (*slab).free.is_null();
        (*node).next = (*slab).free;
        (*slab).free = node;
        (*slab).live -= 1;
        if was_full {
            let first = self.classes[c];
            (*slab).prev = null_mut();
            (*slab).next = first;
            if !first.is_null() {
                (*first).prev = slab;
            }
            self.classes[c] = slab;
        }
        // Keep the last one, so that a single piece going back and forth does
        // not build and tear down a slab every time.
        let only = (*slab).prev.is_null() && (*slab).next.is_null();
        if (*slab).live == 0 && !only {
            self.unlink(slab, c);
            self.insert(slab as usize, SLAB);
        }
    }

    unsafe fn unlink(&mut self, slab: *mut Slab, c: usize) {
        let (prev, next) = ((*slab).prev, (*slab).next);
        if prev.is_null() {
            self.classes[c] = next;
        } else {
            (*prev).next = next;
        }
        if !next.is_null() {
            (*next).prev = prev;
        }
        (*slab).prev = null_mut();
        (*slab).next = null_mut();
    }

    unsafe fn alloc_large(&mut self, size: usize, align: usize) -> *mut u8 {
        let p = self.carve(size, align);
        if !p.is_null() {
            self.used += size;
        }
        p
    }

    /// Cut a block out of the large list, growing the heap if none fits.
    unsafe fn carve(&mut self, size: usize, align: usize) -> *mut u8 {
        let p = self.first_fit(size, align);
        if !p.is_null() || !self.grow((size + align) as u64) {
            return p;
        }
        self.first_fit(size, align)
    }

    unsafe fn first_fit(&mut self, size: usize, align: usize) -> *mut u8 {
        let mut link: *mut *mut Node = &mut self.large;
        while !(*link).is_null() {
            let node = *link;
            let start = node as usize;
            let end = start + (*node).size;
            let at = start.next_multiple_of(align.max(GRAIN));
            if at + size <= end {
                let next = (*node).next;
                let mut tail = next;
                if at + size < end {
                    tail = (at + size) as *mut Node;
                    tail.write(Node { size: end - at - size, next });
                }
                if at > start {
                    (*node).size = at - start;
                    (*node).next = tail;
                } else {
                    *link = tail;
                }
                return at as *mut u8;
            }
            link = &mut (*node).next;
        }
        null_mut()
    }

    /// Return a block to the large list, merging it with its neighbours.
    unsafe fn insert(&mut self, at: usize, size: usize) {
        let mut prev: *mut Node = null_mut();
        let mut next = self.large;
        while !next.is_null() && (next as usize) < at {
            prev = next;
            next = (*next).next;
        }
        let node = at as *mut Node;
        node.write(Node { size, next });
        if !next.is_null() && at + size == next as usize {
            (*node).size += (*next).size;
            (*node).next = (*next).next;
        }
        if prev.is_null() {
            self.large = node;
        } else if prev as usize + (*prev).size == at {
            (*prev).size += (*node).size;
            (*prev).next = (*node).next;
        } else {
            (*prev).next = node;
        }
    }

    unsafe fn grow(&mut self, need: u64) -> bool {
        let want = need.max(GROW_MIN).next_multiple_of(PAGE);
        let mapped = MAPPED.load(Ordering::Relaxed);
        if mapped + want > HEAP_MAX {
            return false;
        }
        let from = HEAP_BASE + mapped;
        let mut got = 0;
        while got < want && paging::map_kernel_page(from + got).is_ok() {
            got += PAGE;
        }
        if got > 0 {
            MAPPED.store(mapped + got, Ordering::Relaxed);
            self.insert(from as usize, got as usize);
        }
        got == want
    }
}

/// (used, mapped) in bytes.
pub fn stats() -> (usize, u64) {
    let h = HEAP.lock();
    (h.used, MAPPED.load(Ordering::Relaxed))
}
