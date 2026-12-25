//! Interrupt descriptor table and CPU exception reports.
//!
//! Every vector enters through a 16-byte stub that leaves the same frame on the
//! stack, whether or not the CPU pushed an error code, then a common path saves
//! the registers and calls `trap_entry`.

use crate::canvas::Shared;
use crate::gdt::{self, TablePtr};
use crate::{block, input, log, pic, process, sched, stop, time};
use core::arch::{asm, global_asm};
use core::cell::UnsafeCell;
use core::mem::size_of;
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use vos_abi::STATUS_KILLED;

const STUB_SIZE: u64 = 16;

const BREAKPOINT: u64 = 3;
const NMI: u64 = 2;
const DOUBLE_FAULT: u64 = 8;
const MACHINE_CHECK: u64 = 18;
const PAGE_FAULT: u64 = 14;

// The vector is emitted as raw bytes (`push imm32`) so every stub has the same
// length and the assembler evaluates the counter immediately.
global_asm!(
    r#"
.section .text
.balign 16
.global trap_stubs
trap_stubs:
.set vec, 0
.rept 256
    .balign 16
    .if (vec == 8) || ((vec >= 10) && (vec <= 14)) || (vec == 17) || (vec == 21) || (vec == 29) || (vec == 30)
    .else
        pushq $0
    .endif
    .byte 0x68
    .long vec
    jmp trap_common
    .set vec, vec + 1
.endr

.balign 16
trap_common:
    pushq %rax
    pushq %rbx
    pushq %rcx
    pushq %rdx
    pushq %rsi
    pushq %rdi
    pushq %rbp
    pushq %r8
    pushq %r9
    pushq %r10
    pushq %r11
    pushq %r12
    pushq %r13
    pushq %r14
    pushq %r15
    cld
    # Interrupt gates leave AC as the program set it, which would turn SMAP off.
    pushfq
    andq $~0x40000, (%rsp)
    popfq
    movq %rsp, %rdi
    call trap_entry
    popq %r15
    popq %r14
    popq %r13
    popq %r12
    popq %r11
    popq %r10
    popq %r9
    popq %r8
    popq %rbp
    popq %rdi
    popq %rsi
    popq %rdx
    popq %rcx
    popq %rbx
    popq %rax
    addq $16, %rsp
    iretq
"#,
    options(att_syntax)
);

extern "C" {
    static trap_stubs: u8;
}

/// Registers at the moment of the trap, in the order the stubs push them.
#[repr(C)]
pub struct Frame {
    pub r15: u64,
    pub r14: u64,
    pub r13: u64,
    pub r12: u64,
    pub r11: u64,
    pub r10: u64,
    pub r9: u64,
    pub r8: u64,
    pub rbp: u64,
    pub rdi: u64,
    pub rsi: u64,
    pub rdx: u64,
    pub rcx: u64,
    pub rbx: u64,
    pub rax: u64,
    pub vector: u64,
    pub error: u64,
    pub rip: u64,
    pub cs: u64,
    pub rflags: u64,
    pub rsp: u64,
    pub ss: u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Gate {
    off_lo: u16,
    sel: u16,
    ist: u8,
    attr: u8,
    off_mid: u16,
    off_hi: u32,
    _r: u32,
}

const _: () = assert!(size_of::<Gate>() == 16);

const NO_GATE: Gate = Gate { off_lo: 0, sel: 0, ist: 0, attr: 0, off_mid: 0, off_hi: 0, _r: 0 };

static IDT: Shared<[Gate; 256]> = Shared(UnsafeCell::new([NO_GATE; 256]));
static BREAKPOINTS: AtomicU32 = AtomicU32::new(0);
static REPORTING: AtomicBool = AtomicBool::new(false);

/// # Safety
/// Call once, after `gdt::init`, with interrupts masked.
pub unsafe fn init() {
    let idt = IDT.0.get();
    let stubs = core::ptr::addr_of!(trap_stubs) as u64;
    for v in 0..256usize {
        let addr = stubs + v as u64 * STUB_SIZE;
        (*idt)[v] = Gate {
            off_lo: addr as u16,
            sel: gdt::KERNEL_CODE,
            ist: match v {
                2 => gdt::IST_NMI,
                8 => gdt::IST_DOUBLE_FAULT,
                18 => gdt::IST_MACHINE_CHECK,
                _ => 0,
            },
            attr: 0x8e, // present, ring 0, interrupt gate
            off_mid: (addr >> 16) as u16,
            off_hi: (addr >> 32) as u32,
            _r: 0,
        };
    }
    let ptr = TablePtr {
        limit: (size_of::<[Gate; 256]>() - 1) as u16,
        base: idt as u64,
    };
    asm!("lidt [{}]", in(reg) &ptr, options(readonly, nostack, preserves_flags));
}

/// Take a real exception and return from it. True if the whole path works.
pub fn self_test() -> bool {
    let before = BREAKPOINTS.load(Ordering::Relaxed);
    unsafe { asm!("int3") };
    BREAKPOINTS.load(Ordering::Relaxed) == before + 1
}

#[no_mangle]
extern "C" fn trap_entry(f: &mut Frame) {
    if f.vector == BREAKPOINT {
        BREAKPOINTS.fetch_add(1, Ordering::Relaxed);
        return;
    }
    let from_user = f.cs & 3 == 3;
    if from_user && f.vector < pic::FIRST_VECTOR && !matches!(f.vector, NMI | DOUBLE_FAULT | MACHINE_CHECK) {
        let address = (f.vector == PAGE_FAULT).then(fault_address);
        // This thread's kernel stack holds nothing but this frame, so from here
        // on it is ordinary kernel code.
        unsafe { asm!("sti", options(nomem, nostack)) };
        process::fault(f.vector, name(f.vector), f.rip, address);
    }
    if (pic::FIRST_VECTOR..pic::FIRST_VECTOR + 16).contains(&f.vector) {
        let irq = (f.vector - pic::FIRST_VECTOR) as u8;
        if pic::spurious(irq) {
            return;
        }
        match irq {
            0 => time::interrupt(),
            1 | 12 => input::interrupt(),
            _ => block::interrupt(irq),
        }
        pic::done(irq);
        if irq == 0 {
            // May switch threads. This one resumes here when it next runs.
            sched::tick();
        } else {
            sched::woke();
        }
        if from_user && process::stopping() {
            // As above: only this frame is on the stack, and ending takes time.
            unsafe { asm!("sti", options(nomem, nostack)) };
            process::exit(STATUS_KILLED);
        }
        return;
    }
    fatal(f)
}

fn fatal(f: &Frame) -> ! {
    // A fault while reporting a fault must not recurse.
    if REPORTING.swap(true, Ordering::Relaxed) {
        crate::halt();
    }
    log!("");
    log!("EXCEPTION {} ({}) error={:#x}", f.vector, name(f.vector), f.error);
    if f.vector == DOUBLE_FAULT {
        log!("  last bad address {:#018x}, often a stack overflow", fault_address());
    }
    if f.vector == PAGE_FAULT {
        log!(
            "  {} {} at {:#018x}",
            if f.error & 1 != 0 { "protection violation," } else { "unmapped page," },
            if f.error & 16 != 0 {
                "execute"
            } else if f.error & 2 != 0 {
                "write"
            } else {
                "read"
            },
            fault_address()
        );
    }
    log!("  rip {:#018x} cs {:#x} rflags {:#x}", f.rip, f.cs, f.rflags);
    log!("  rsp {:#018x} ss {:#x} rbp {:#018x}", f.rsp, f.ss, f.rbp);
    log!("  rax {:#018x} rbx {:#018x} rcx {:#018x}", f.rax, f.rbx, f.rcx);
    log!("  rdx {:#018x} rsi {:#018x} rdi {:#018x}", f.rdx, f.rsi, f.rdi);
    log!("  r8  {:#018x} r9  {:#018x} r10 {:#018x}", f.r8, f.r9, f.r10);
    log!("  r11 {:#018x} r12 {:#018x} r13 {:#018x}", f.r11, f.r12, f.r13);
    log!("  r14 {:#018x} r15 {:#018x}", f.r14, f.r15);
    stop::show(&stop::Report {
        reason: Some(format_args!("{}, error {:#x}", name(f.vector), f.error)),
        address: matches!(f.vector, PAGE_FAULT | DOUBLE_FAULT).then(fault_address),
        instruction: Some(f.rip),
        process: None,
    });
    log!("SYSTEM HALTED");
    crate::halt()
}

/// The address behind the most recent page fault.
fn fault_address() -> u64 {
    let cr2: u64;
    unsafe { asm!("mov {}, cr2", out(reg) cr2, options(nomem, nostack, preserves_flags)) };
    cr2
}

fn name(vector: u64) -> &'static str {
    match vector {
        0 => "divide error",
        1 => "debug",
        2 => "non-maskable interrupt",
        4 => "overflow",
        5 => "bound range",
        6 => "invalid opcode",
        7 => "device not available",
        8 => "double fault",
        10 => "invalid TSS",
        11 => "segment not present",
        12 => "stack fault",
        13 => "general protection",
        14 => "page fault",
        16 => "x87 error",
        17 => "alignment check",
        18 => "machine check",
        19 => "SIMD error",
        20 => "virtualization",
        21 => "control protection",
        _ => "unexpected interrupt",
    }
}

/// Deliberate faults for the boot tests.
#[cfg(feature = "fault-page")]
pub fn provoke() {
    unsafe { core::ptr::read_volatile(0xffff_ffff_0000_0000 as *const u8) };
}

/// Faulting with an unusable stack makes the CPU fail to deliver the first
/// exception, which is what a double fault is.
#[cfg(feature = "fault-double")]
pub fn provoke() {
    unsafe {
        asm!("mov rsp, {}", "ud2", in(reg) 0xffff_ffff_0000_0000u64, options(noreturn))
    };
}

/// Recurse until the stack runs into its guard page.
#[cfg(feature = "fault-stack")]
pub fn provoke() {
    #[inline(never)]
    #[allow(unconditional_recursion)]
    fn dive(n: u64) -> u64 {
        let pad = core::hint::black_box([n; 64]);
        dive(n + 1) + pad[0]
    }
    log!("depth {}", dive(0));
}

/// Kernel code must not be writable, even by the kernel.
#[cfg(feature = "fault-write")]
pub fn provoke() {
    unsafe { core::ptr::write_volatile(trap_entry as *const () as *mut u8, 0) };
}
