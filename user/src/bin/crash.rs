//! Does the one forbidden thing its argument names. Surviving is a failure.

#![no_std]
#![no_main]

use core::arch::asm;
use core::hint::black_box;
use core::ptr::{read_volatile, write_volatile};
use vos::{println, sys};

vos::main!(main);

const KERNEL_IMAGE: usize = 0xffff_ffff_8000_1000;
const KERNEL_HEAP: usize = 0xffff_c000_0000_0000;
const DIRECT_MAP: usize = 0xffff_8000_0010_0000;

unsafe fn jump(to: usize) {
    asm!("call {}", in(reg) to, clobber_abi("C"));
}

#[inline(never)]
#[allow(unconditional_recursion)]
fn dive(n: u64) -> u64 {
    let pad = black_box([n; 64]);
    dive(n + 1) + pad[0]
}

fn main(_: usize, arg: &[u8]) -> u32 {
    unsafe {
        match arg {
            b"null" => drop(read_volatile(black_box(8usize) as *const u32)),
            b"read-kernel" => drop(read_volatile(black_box(KERNEL_IMAGE) as *const u8)),
            b"read-heap" => drop(read_volatile(black_box(KERNEL_HEAP) as *const u8)),
            b"read-direct" => drop(read_volatile(black_box(DIRECT_MAP) as *const u8)),
            b"write-kernel" => write_volatile(black_box(KERNEL_IMAGE) as *mut u8, 0),
            b"jump-kernel" => jump(KERNEL_IMAGE),
            b"write-code" => write_volatile(main as *const () as *mut u8, 0),
            b"run-stack" => {
                let code = black_box([0xc3u8; 16]); // ret
                jump(code.as_ptr() as usize)
            }
            b"run-heap" => {
                let p = sys::map(4096).unwrap();
                p.write(0xc3);
                jump(p as usize)
            }
            b"wild" => drop(read_volatile(black_box(0x8000_0000_0000usize) as *const u8)),
            b"dive" => drop(black_box(dive(0))),
            b"hlt" => asm!("hlt"),
            b"cli" => asm!("cli"),
            b"port" => asm!("out dx, al", in("dx") 0x3f8u16, in("al") b'X'),
            b"cr3" => asm!("mov {}, cr3", out(reg) _),
            b"msr" => asm!("rdmsr", in("ecx") 0xc000_0082u32, out("eax") _, out("edx") _),
            b"int80" => asm!("int 0x80"),
            b"int3" => asm!("int3"),
            // The timer's vector: a program must not be able to fake a tick.
            b"int-timer" => asm!("int 0x20"),
            b"divide" => asm!("div {0:e}", in(reg) 0u32, inout("eax") 1u32 => _, inout("edx") 0u32 => _),
            b"undefined" => asm!("ud2"),
            b"trace" => asm!("pushfq", "or qword ptr [rsp], 0x100", "popfq", "nop"),
            b"x87" => {
                // The same through the older unit, which reports it on the
                // next instruction.
                let control = 0x0340u16;
                asm!("fldcw [{}]", "fldz", "fldz", "fdivp", "fwait", in(reg) &control,
                    out("st(0)") _, out("st(1)") _, out("st(2)") _, out("st(3)") _,
                    out("st(4)") _, out("st(5)") _, out("st(6)") _, out("st(7)") _);
            }
            b"sse" => {
                // Unmask every SSE exception, then divide zero by zero.
                let mxcsr = 0u32;
                asm!("ldmxcsr [{}]", "xorps {x}, {x}", "divss {x}, {x}", in(reg) &mxcsr, x = out(xmm_reg) _);
            }
            _ => println!("unknown crash"),
        }
    }
    println!("survived {}", core::str::from_utf8(arg).unwrap_or("?"));
    1
}
