//! Page tables.
//!
//! The kernel builds its own instead of keeping the bootloader's, so that every
//! page has exactly the permissions it needs: nothing is both writable and
//! executable, and no kernel page is visible to user mode.

use super::{frame, phys_to_virt, virt_to_phys, HEAP_BASE, HUGE, PAGE, STACK_BASE};
use crate::io::{rdmsr, wrmsr};
use crate::limine::{self, MemEntry, MEM_BAD, MEM_FRAMEBUFFER, MEM_RESERVED};
use crate::sync::Lock;
use core::arch::asm;

pub const PRESENT: u64 = 1;
pub const WRITE: u64 = 1 << 1;
pub const USER: u64 = 1 << 2;
const WRITE_THROUGH: u64 = 1 << 3;
const HUGE_BIT: u64 = 1 << 7;
const GLOBAL: u64 = 1 << 8;
pub const NO_EXEC: u64 = 1 << 63;
pub const ADDR: u64 = 0x000f_ffff_ffff_f000;

/// Selects write-combining through the PAT, whose select bit moves with the
/// page size.
const COMBINE_4K: u64 = WRITE_THROUGH | (1 << 7);
const COMBINE_2M: u64 = WRITE_THROUGH | (1 << 12);

const IA32_PAT: u32 = 0x277;
const IA32_EFER: u32 = 0xc000_0080;
/// WB, WT, UC-, UC, WP, WC, UC, UC. Limine uses the same layout.
const PAT_LAYOUT: u64 = 0x0000_0105_0007_0406;

const KERNEL_RW: u64 = PRESENT | WRITE | GLOBAL | NO_EXEC;
const KERNEL_RO: u64 = PRESENT | GLOBAL | NO_EXEC;
const KERNEL_RX: u64 = PRESENT | GLOBAL;

/// Physical address of the kernel's top-level table.
static ROOT: Lock<u64> = Lock::new(0);

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MapError {
    OutOfMemory,
    AlreadyMapped,
}

unsafe fn table(phys: u64) -> *mut u64 {
    phys_to_virt(phys) as *mut u64
}

fn index(va: u64, level: u32) -> usize {
    ((va >> (12 + 9 * level)) & 511) as usize
}

/// Point `va` at `pa` in the tree under `root`. `leaf` is 0 for a 4 KiB page
/// and 1 for a 2 MiB one.
unsafe fn map_in(root: u64, va: u64, pa: u64, flags: u64, leaf: u32) -> Result<(), MapError> {
    let mut t = table(root);
    for level in (leaf + 1..4).rev() {
        let e = t.add(index(va, level));
        if *e & PRESENT == 0 {
            let new = frame::alloc_zeroed().ok_or(MapError::OutOfMemory)?;
            // The leaf decides the real permissions.
            *e = new | PRESENT | WRITE | (flags & USER);
        } else if *e & HUGE_BIT != 0 {
            return Err(MapError::AlreadyMapped);
        }
        t = table(*e & ADDR);
    }
    let e = t.add(index(va, leaf));
    if *e & PRESENT != 0 {
        return Err(MapError::AlreadyMapped);
    }
    *e = pa | flags | if leaf == 1 { HUGE_BIT } else { 0 };
    Ok(())
}

/// Map a physical range into the direct map, with 2 MiB pages where they fit.
unsafe fn map_direct(root: u64, base: u64, len: u64, combine: bool) {
    let mut p = base & !(PAGE - 1);
    let end = (base + len).next_multiple_of(PAGE);
    while p < end {
        let huge = p % HUGE == 0 && p + HUGE <= end;
        let (leaf, extra) = match (huge, combine) {
            (true, true) => (1, COMBINE_2M),
            (true, false) => (1, 0),
            (false, true) => (0, COMBINE_4K),
            (false, false) => (0, 0),
        };
        match map_in(root, phys_to_virt(p), p, KERNEL_RW | extra, leaf) {
            // Ranges that share a page after rounding are already covered.
            Ok(()) | Err(MapError::AlreadyMapped) => {}
            Err(e) => panic!("building the direct map: {:?}", e),
        }
        p += if huge { HUGE } else { PAGE };
    }
}

extern "C" {
    static __requests_start: u8;
    static __requests_end: u8;
    static __text_start: u8;
    static __text_end: u8;
    static __rodata_start: u8;
    static __rodata_end: u8;
    static __data_start: u8;
    static __data_end: u8;
}

macro_rules! addr {
    ($s:ident) => {
        core::ptr::addr_of!($s) as u64
    };
}

/// # Safety
/// Call once, after the frame allocator is up.
pub unsafe fn init(map: &[&MemEntry], fb: &limine::Framebuffer) {
    let kernel = limine::KERNEL_ADDRESS.get().expect("no kernel address");
    let root = frame::alloc_zeroed().expect("out of memory");

    let fb_phys = virt_to_phys(fb.address as u64);
    map_direct(root, fb_phys, fb.pitch * fb.height, true);
    for e in map {
        if e.kind != MEM_RESERVED && e.kind != MEM_BAD {
            map_direct(root, e.base, e.length, e.kind == MEM_FRAMEBUFFER);
        }
    }

    for (from, to, flags) in [
        (addr!(__requests_start), addr!(__requests_end), KERNEL_RW),
        (addr!(__text_start), addr!(__text_end), KERNEL_RX),
        (addr!(__rodata_start), addr!(__rodata_end), KERNEL_RO),
        (addr!(__data_start), addr!(__data_end), KERNEL_RW),
    ] {
        let mut va = from;
        while va < to {
            let pa = va - kernel.virtual_base + kernel.physical_base;
            map_in(root, va, pa, flags, 0).expect("mapping the kernel image");
            va += PAGE;
        }
    }

    // Every address space shares these top-level entries, so they must exist
    // before the first one is copied.
    for base in [HEAP_BASE, STACK_BASE] {
        let new = frame::alloc_zeroed().expect("out of memory");
        *table(root).add(index(base, 3)) = new | PRESENT | WRITE;
    }

    // Honour NO_EXEC, and allow `syscall`.
    wrmsr(IA32_EFER, rdmsr(IA32_EFER) | 1 << 11 | 1 << 0);
    wrmsr(IA32_PAT, PAT_LAYOUT);
    asm!(
        "mov {t}, cr0",
        "or {t}, 0x10000", // write protection applies to the kernel too
        "mov cr0, {t}",
        "mov cr3, {root}",
        "mov {t}, cr4",
        "or {t}, 0x80", // global pages survive address space switches
        "mov cr4, {t}",
        t = out(reg) _,
        root = in(reg) root,
    );
    *ROOT.lock() = root;
}

/// Map one fresh, zeroed, writable kernel page at `va`.
pub fn map_kernel_page(va: u64) -> Result<(), MapError> {
    let pa = frame::alloc_zeroed().ok_or(MapError::OutOfMemory)?;
    let root = ROOT.lock();
    let r = unsafe { map_in(*root, va, pa, KERNEL_RW, 0) };
    if r.is_err() {
        unsafe { frame::free(pa) };
    }
    r
}

pub fn kernel_root() -> u64 {
    *ROOT.lock()
}

/// Switch address spaces.
///
/// # Safety
/// `root` must be a live top-level table that shares the kernel half.
pub unsafe fn activate(root: u64) {
    asm!("mov cr3, {}", in(reg) root, options(nostack, preserves_flags));
}

/// Turn on what user mode needs: SSE, and the CPU's protections against the
/// kernel touching user memory by mistake.
///
/// # Safety
/// Call once, after `init`.
pub unsafe fn prepare_user_mode() {
    use core::arch::x86_64::__cpuid_count;
    let mut cr4 = 1 << 9 | 1 << 10; // fxsave, and SSE exceptions
    if __cpuid_count(0, 0).eax >= 7 {
        let f = __cpuid_count(7, 0);
        for (have, bit) in [
            (f.ebx & 1 << 7, 20),  // SMEP: never execute user pages
            (f.ebx & 1 << 20, 21), // SMAP: never access them either
            (f.ecx & 1 << 2, 11),  // UMIP: hide descriptor table addresses
        ] {
            if have != 0 {
                cr4 |= 1u64 << bit;
            }
        }
    }
    asm!(
        "mov {t}, cr0",
        "and {t}, {clear}", // no x87 emulation, no lazy switching
        "or {t}, 0x22",     // monitor coprocessor, native x87 errors
        "mov cr0, {t}",
        "mov {t}, cr4",
        "or {t}, {cr4}",
        "mov cr4, {t}",
        t = out(reg) _,
        clear = const !0b1100i32,
        cr4 = in(reg) cr4,
    );
}

/// A top-level table with the kernel half filled in and nothing else.
pub fn new_user_root() -> Option<u64> {
    let kernel = kernel_root();
    let root = frame::alloc_zeroed()?;
    unsafe { core::ptr::copy_nonoverlapping(table(kernel).add(256), table(root).add(256), 256) };
    Some(root)
}

/// # Safety
/// `root` came from `new_user_root`, `va` is in the user half, and `pa` is a
/// frame that nothing else owns.
pub unsafe fn map_user(root: u64, va: u64, pa: u64, flags: u64) -> Result<(), MapError> {
    map_in(root, va, pa, flags, 0)
}

/// Free every frame and table in the user half, then the root itself.
///
/// # Safety
/// The tables must not be in use by the CPU or anyone else.
pub unsafe fn free_user_root(root: u64) {
    unsafe fn free(phys: u64, level: u32) {
        if level > 0 {
            // The top level's other half belongs to the kernel.
            for i in 0..if level == 4 { 256 } else { 512 } {
                let e = *table(phys).add(i);
                if e & PRESENT != 0 {
                    free(e & ADDR, level - 1);
                }
            }
        }
        frame::free(phys);
    }
    free(root, 4);
}

/// The page table entry behind a kernel address, if it is mapped.
pub fn entry(va: u64) -> Option<u64> {
    lookup(kernel_root(), va)
}

/// The page table entry for `va` in the tree under `root`.
pub fn lookup(root: u64, va: u64) -> Option<u64> {
    let mut phys = root;
    for level in (0..4).rev() {
        let e = unsafe { *table(phys).add(index(va, level)) };
        if e & PRESENT == 0 {
            return None;
        }
        if level == 0 || e & HUGE_BIT != 0 {
            return Some(e);
        }
        phys = e & ADDR;
    }
    None
}

/// The kernel image has the permissions it was linked for.
pub fn check_protection() -> bool {
    let can = |va: u64| entry(va).map(|e| (e & WRITE != 0, e & NO_EXEC == 0));
    can(addr!(__text_start)) == Some((false, true))
        && can(addr!(__rodata_start)) == Some((false, false))
        && can(addr!(__data_start)) == Some((true, false))
}
