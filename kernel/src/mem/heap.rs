//! The kernel heap.
//!
//! Small requests come from per-size free lists and cost a few instructions.
//! Everything else comes from one address-ordered list that merges neighbours
//! when they are freed. The heap grows a page at a time as it is needed.

use super::{paging, HEAP_BASE, PAGE};
use crate::sync::Lock;
use core::alloc::{GlobalAlloc, Layout};
use core::ptr::null_mut;

const HEAP_MAX: u64 = 128 * 1024 * 1024;
const GROW_MIN: u64 = 256 * 1024;
const GRAIN: usize = 16;
const CLASSES: usize = 8; // 16, 32, ... 2048
const LARGEST_CLASS: usize = GRAIN << (CLASSES - 1);
const SLAB: usize = PAGE as usize;

struct Node {
    size: usize,
    next: *mut Node,
}

struct Heap {
    classes: [*mut Node; CLASSES],
    large: *mut Node,
    /// Bytes mapped so far.
    mapped: u64,
    /// Bytes handed out, after rounding.
    used: usize,
}

unsafe impl Send for Heap {}

static HEAP: Lock<Heap> = Lock::new(Heap {
    classes: [null_mut(); CLASSES],
    large: null_mut(),
    mapped: 0,
    used: 0,
});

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
                let node = p as *mut Node;
                (*node).next = h.classes[c];
                h.classes[c] = node;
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
        let size = GRAIN << c;
        if self.classes[c].is_null() {
            let slab = self.carve(SLAB, SLAB);
            if slab.is_null() {
                return slab;
            }
            for i in (0..SLAB / size).rev() {
                let node = slab.add(i * size) as *mut Node;
                (*node).next = self.classes[c];
                self.classes[c] = node;
            }
        }
        let node = self.classes[c];
        self.classes[c] = (*node).next;
        self.used += size;
        node as *mut u8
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
        if self.mapped + want > HEAP_MAX {
            return false;
        }
        let from = HEAP_BASE + self.mapped;
        let mut got = 0;
        while got < want && paging::map_kernel_page(from + got).is_ok() {
            got += PAGE;
        }
        if got > 0 {
            self.mapped += got;
            self.insert(from as usize, got as usize);
        }
        got == want
    }
}

/// (used, mapped) in bytes.
pub fn stats() -> (usize, u64) {
    let h = HEAP.lock();
    (h.used, h.mapped)
}
