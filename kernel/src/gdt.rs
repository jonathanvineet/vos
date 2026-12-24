//! Segments and the task state segment.
//!
//! Long mode ignores most of segmentation, but still needs code segments for
//! the two privilege levels and a TSS, which holds the stacks the CPU switches
//! to for faults that cannot trust the current one.

use crate::canvas::Shared;
use core::arch::asm;
use core::cell::UnsafeCell;
use core::mem::size_of;

pub const KERNEL_CODE: u16 = 0x08;
pub const KERNEL_DATA: u16 = 0x10;
/// With the user privilege level already in the low bits.
pub const USER_DATA: u16 = 0x18 | 3;
pub const USER_CODE: u16 = 0x20 | 3;
const TSS_SEL: u16 = 0x28;

/// Interrupt stack table slots, numbered from 1 as the IDT does.
pub const IST_DOUBLE_FAULT: u8 = 1;
pub const IST_NMI: u8 = 2;
pub const IST_MACHINE_CHECK: u8 = 3;

const IST_STACK: usize = 16 * 1024;

#[repr(C, align(16))]
struct Stack([u8; IST_STACK]);

static IST_STACKS: Shared<[Stack; 3]> =
    Shared(UnsafeCell::new([const { Stack([0; IST_STACK]) }; 3]));

#[repr(C, packed(4))]
struct Tss {
    _r0: u32,
    rsp: [u64; 3],
    _r1: u64,
    ist: [u64; 7],
    _r2: u64,
    _r3: u16,
    iomap: u16,
}

const _: () = assert!(size_of::<Tss>() == 104);

static TSS: Shared<Tss> = Shared(UnsafeCell::new(Tss {
    _r0: 0,
    rsp: [0; 3],
    _r1: 0,
    ist: [0; 7],
    _r2: 0,
    _r3: 0,
    iomap: 104, // past the limit: no I/O bitmap
}));

/// User data sits before user code because `sysret` demands that order.
static GDT: Shared<[u64; 7]> = Shared(UnsafeCell::new([
    0,
    0x00af_9a00_0000_ffff, // 0x08 kernel code
    0x00cf_9200_0000_ffff, // 0x10 kernel data
    0x00cf_f200_0000_ffff, // 0x18 user data
    0x00af_fa00_0000_ffff, // 0x20 user code
    0,                     // 0x28 TSS, low half
    0,                     //      TSS, high half
]));

/// Operand for `lgdt` and `lidt`.
#[repr(C, packed)]
pub struct TablePtr {
    pub limit: u16,
    pub base: u64,
}

/// # Safety
/// Call once, early, with interrupts masked.
pub unsafe fn init() {
    let tss = TSS.0.get();
    let stacks = IST_STACKS.0.get() as u64;
    let mut ist = [0u64; 7];
    for (i, top) in ist.iter_mut().take(3).enumerate() {
        *top = stacks + ((i + 1) * IST_STACK) as u64; // stacks grow down
    }
    (*tss).ist = ist;

    let base = tss as u64;
    let limit = (size_of::<Tss>() - 1) as u64;
    let gdt = GDT.0.get();
    (*gdt)[5] = (limit & 0xffff)
        | ((base & 0x00ff_ffff) << 16)
        | (0x89 << 40) // present, available 64-bit TSS
        | (((base >> 24) & 0xff) << 56);
    (*gdt)[6] = base >> 32;

    let ptr = TablePtr {
        limit: (size_of::<[u64; 7]>() - 1) as u16,
        base: gdt as u64,
    };
    asm!(
        "lgdt [{ptr}]",
        // CS can only be reloaded by a far transfer.
        "push {code}",
        "lea {tmp}, [rip + 2f]",
        "push {tmp}",
        "retfq",
        "2:",
        "mov ds, {data:x}",
        "mov es, {data:x}",
        "mov ss, {data:x}",
        "ltr {tss:x}",
        ptr = in(reg) &ptr,
        code = in(reg) KERNEL_CODE as u64,
        data = in(reg) KERNEL_DATA as u32,
        tss = in(reg) TSS_SEL as u32,
        tmp = out(reg) _,
    );
}

/// Where the CPU puts the stack when an interrupt arrives in user mode.
pub fn set_kernel_stack(top: u64) {
    unsafe { core::ptr::addr_of_mut!((*TSS.0.get()).rsp[0]).write_unaligned(top) };
}
