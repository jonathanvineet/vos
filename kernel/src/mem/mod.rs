//! Memory management.
//!
//! Layout of the kernel half of every address space:
//!
//!   direct map   all physical memory, at the offset the bootloader chose
//!   HEAP_BASE    kernel heap
//!   STACK_BASE   kernel stacks, each below an unmapped guard page
//!   top 2 GiB    the kernel image

pub mod frame;
pub mod heap;
pub mod paging;
pub mod space;

use crate::limine::{self, MEM_BOOTLOADER};
use crate::sync::Lock;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU64, Ordering};

pub const PAGE: u64 = 4096;
pub const HUGE: u64 = 2 * 1024 * 1024;

const HEAP_BASE: u64 = 0xffff_c000_0000_0000;
const STACK_BASE: u64 = 0xffff_d000_0000_0000;

static DIRECT_MAP: AtomicU64 = AtomicU64::new(0);
static NEXT_STACK: Lock<u64> = Lock::new(STACK_BASE);
/// Frames spent on stacks, page tables included. Stacks are reused, never freed.
static STACK_FRAMES: AtomicU64 = AtomicU64::new(0);

pub fn phys_to_virt(p: u64) -> u64 {
    p + DIRECT_MAP.load(Ordering::Relaxed)
}

pub fn virt_to_phys(v: u64) -> u64 {
    v - DIRECT_MAP.load(Ordering::Relaxed)
}

/// # Safety
/// Call once, on the bootloader's stack and page tables.
pub unsafe fn init(fb: &limine::Framebuffer) {
    let hhdm = limine::HHDM.get().expect("no direct map");
    DIRECT_MAP.store(hhdm.offset, Ordering::Relaxed);
    let map = limine::memory_map();
    frame::init(map);
    paging::init(map, fb);
}

/// Take back the memory the bootloader was using: its stack, its page tables
/// and every structure it passed us.
///
/// # Safety
/// We must be off the bootloader's stack, and nothing it provided may be used
/// afterwards.
pub unsafe fn reclaim_bootloader() {
    // The map itself is in this memory. Donating only marks frames free, so it
    // stays readable until the next allocation.
    for e in limine::memory_map().iter().filter(|e| e.kind == MEM_BOOTLOADER) {
        frame::donate(e.base, e.length);
    }
}

/// Map a new kernel stack and return its top. Overflowing it faults.
pub fn alloc_stack(size: u64) -> u64 {
    let size = size.next_multiple_of(PAGE);
    let mut next = NEXT_STACK.lock();
    let bottom = *next + PAGE; // the guard
    // Interrupts are masked by the lock, so nobody else allocates meanwhile.
    let before = frame::stats().0;
    for off in (0..size).step_by(PAGE as usize) {
        paging::map_kernel_page(bottom + off).expect("mapping a kernel stack");
    }
    STACK_FRAMES.fetch_add((before - frame::stats().0) as u64, Ordering::Relaxed);
    *next = bottom + size;
    *next
}

/// Free frames, counting pooled stacks as free: how many threads were ever alive
/// at once depends on timing, and is not a leak.
#[cfg(any(feature = "user-suite", feature = "soak"))]
pub fn free_or_pooled() -> usize {
    frame::stats().0 + STACK_FRAMES.load(Ordering::Relaxed) as usize
}

/// Exercise all three layers. Returns the first thing that went wrong.
pub fn self_test() -> Result<(), &'static str> {
    if !paging::check_protection() {
        return Err("kernel image permissions");
    }

    let before = frame::stats().0;
    let a = frame::alloc().ok_or("frame alloc")?;
    let b = frame::alloc().ok_or("frame alloc")?;
    let run = frame::alloc_run(512, 512).ok_or("2 MiB run")?;
    let inside = |p: u64| p >= run && p < run + HUGE;
    if a == b || run % HUGE != 0 || inside(a) || inside(b) {
        return Err("frames overlap");
    }
    unsafe {
        let last = phys_to_virt(run + HUGE - 8) as *mut u64;
        last.write_volatile(0x5641_4d50);
        if last.read_volatile() != 0x5641_4d50 {
            return Err("frame contents");
        }
        frame::free(a);
        frame::free(b);
        for i in 0..512 {
            frame::free(run + i * PAGE);
        }
    }
    if frame::stats().0 != before {
        return Err("frame leak");
    }

    // Mixed sizes, freed out of order, each filled and checked for overlap.
    let used = heap::stats().0;
    {
        let mut live: Vec<(u8, Vec<u8>)> = Vec::new();
        let mut seed = 0x2545_f491u32;
        for i in 0..2000u32 {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            if live.len() > 64 {
                let (tag, v) = live.swap_remove(seed as usize % live.len());
                if v.iter().any(|&x| x != tag) {
                    return Err("heap overlap");
                }
            }
            let size = if i % 16 == 0 { seed % 40_000 } else { seed % 600 };
            live.push((i as u8, alloc::vec![i as u8; size as usize]));
        }
        if live.iter().any(|(tag, v)| v.iter().any(|x| x != tag)) {
            return Err("heap overlap");
        }
    }
    if heap::stats().0 != used {
        return Err("heap leak");
    }
    Ok(())
}
