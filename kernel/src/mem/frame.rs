//! Physical memory: one bit per 4 KiB frame, set when the frame is in use.

use super::{phys_to_virt, PAGE};
use crate::limine::{MemEntry, MEM_BOOTLOADER, MEM_USABLE};
use crate::sync::Lock;

/// Firmware and real-mode structures live down here. Never handed out.
const LOW_LIMIT: u64 = 0x10_0000;

struct Frames {
    bits: &'static mut [u64],
    total: usize,
    free: usize,
    /// Word to start the next search from.
    hint: usize,
}

static FRAMES: Lock<Frames> = Lock::new(Frames { bits: &mut [], total: 0, free: 0, hint: 0 });

impl Frames {
    fn used(&self, f: usize) -> bool {
        self.bits[f / 64] & (1 << (f % 64)) != 0
    }

    fn take(&mut self, f: usize) {
        debug_assert!(!self.used(f));
        self.bits[f / 64] |= 1 << (f % 64);
        self.free -= 1;
    }

    fn release(&mut self, f: usize) {
        assert!(f < self.bits.len() * 64 && self.used(f), "freeing a free frame");
        self.bits[f / 64] &= !(1 << (f % 64));
        self.free += 1;
        self.hint = self.hint.min(f / 64);
    }
}

/// # Safety
/// Call once, with the bootloader's memory map and direct map still in place.
pub unsafe fn init(map: &[&MemEntry]) {
    let end = map
        .iter()
        .filter(|e| e.kind == MEM_USABLE || e.kind == MEM_BOOTLOADER)
        .map(|e| e.base + e.length)
        .max()
        .expect("no usable memory");
    let words = (end / PAGE).div_ceil(64) as usize;
    let bytes = (words as u64 * 8).next_multiple_of(PAGE);

    let home = map
        .iter()
        .find(|e| e.kind == MEM_USABLE && e.base >= LOW_LIMIT && e.length >= bytes)
        .expect("no room for the frame bitmap")
        .base;
    let bits = core::slice::from_raw_parts_mut(phys_to_virt(home) as *mut u64, words);
    bits.fill(u64::MAX);

    {
        let mut fr = FRAMES.lock();
        fr.bits = bits;
    }
    for e in map.iter().filter(|e| e.kind == MEM_USABLE) {
        if e.base == home {
            donate(e.base + bytes, e.length - bytes);
        } else {
            donate(e.base, e.length);
        }
    }
}

/// Hand a range of unused physical memory to the allocator.
///
/// # Safety
/// Nothing may still be using the range.
pub unsafe fn donate(base: u64, len: u64) {
    let from = base.max(LOW_LIMIT).next_multiple_of(PAGE) / PAGE;
    let to = (base + len) / PAGE;
    let mut fr = FRAMES.lock();
    for f in from..to.max(from) {
        fr.release(f as usize);
        fr.total += 1;
    }
}

/// One frame, contents undefined.
pub fn alloc() -> Option<u64> {
    let mut fr = FRAMES.lock();
    let n = fr.bits.len();
    for i in 0..n {
        let w = (fr.hint + i) % n;
        if fr.bits[w] != u64::MAX {
            let f = w * 64 + fr.bits[w].trailing_ones() as usize;
            fr.take(f);
            fr.hint = w;
            return Some(f as u64 * PAGE);
        }
    }
    None
}

/// One frame, filled with zeroes.
pub fn alloc_zeroed() -> Option<u64> {
    let p = alloc()?;
    unsafe { core::ptr::write_bytes(phys_to_virt(p) as *mut u8, 0, PAGE as usize) };
    Some(p)
}

/// `count` consecutive frames, the first aligned to `align` frames.
pub fn alloc_run(count: usize, align: usize) -> Option<u64> {
    assert!(count > 0 && align.is_power_of_two());
    let mut fr = FRAMES.lock();
    let limit = fr.bits.len() * 64;
    let mut start = 0;
    'search: while start + count <= limit {
        for f in start..start + count {
            if fr.used(f) {
                start = (f + 1).next_multiple_of(align);
                continue 'search;
            }
        }
        for f in start..start + count {
            fr.take(f);
        }
        return Some(start as u64 * PAGE);
    }
    None
}

/// # Safety
/// The frame came from this allocator and nothing refers to it any more.
pub unsafe fn free(phys: u64) {
    FRAMES.lock().release((phys / PAGE) as usize);
}

/// (free, total) in frames.
pub fn stats() -> (usize, usize) {
    let fr = FRAMES.lock();
    (fr.free, fr.total)
}
