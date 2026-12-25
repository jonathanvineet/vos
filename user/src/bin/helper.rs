//! Small jobs the test suite needs other processes to do.

#![no_std]
#![no_main]

use core::arch::asm;
use vos::{sys, Error, Handle, FOREVER};

vos::main!(main);

/// The channel the suite passes, after the console.
const CHANNEL: Handle = Handle(1);

fn main(handles: usize, arg: &[u8]) -> u32 {
    match arg {
        b"" => handles as u32,
        b"spin" => loop {
            core::hint::spin_loop();
        },
        b"sleep" => {
            sys::sleep_ms(u64::MAX);
            1
        }
        // Ask for the filesystem again and again, for as long as possible.
        b"read" => {
            let Ok(f) = sys::open(Handle(2), "big") else { return 1 };
            let mut buf = [0; 16 * 1024];
            loop {
                let _ = sys::read(f, 0, &mut buf);
            }
        }
        b"channels" => {
            let mut n = 0;
            while sys::channel().is_ok() {
                n += 1;
            }
            n
        }
        b"receive" => {
            let _ = sys::recv(CHANNEL, &mut [0; 8], FOREVER);
            1
        }
        // Send everything back, handles included, until the other end closes.
        b"echo" => {
            let mut buf = [0; vos_abi::MAX_MESSAGE];
            loop {
                match sys::recv(CHANNEL, &mut buf, FOREVER) {
                    Ok((n, h)) => {
                        if sys::send(CHANNEL, &buf[..n], h).is_err() {
                            return 1;
                        }
                    }
                    Err(Error::Closed) => return 0,
                    Err(_) => return 2,
                }
            }
        }
        [b'f', b'p', b'u', seed] => fpu(*seed),
        [b'f', b'u', b'z', b'z', seed] => fuzz(*seed),
        _ => 99,
    }
}

/// Keep a value in every SSE register across many timer interrupts and check
/// that no other process's values ever turn up there.
fn fpu(seed: u8) -> u32 {
    let mine = [seed as u64 * 0x0101_0101_0101_0101; 2];
    let end = sys::clock() + 400_000;
    while sys::clock() < end {
        let bad: u64;
        unsafe {
            asm!(
                "movups xmm0, [{v}]",
                "movaps xmm1, xmm0", "movaps xmm2, xmm0", "movaps xmm3, xmm0",
                "movaps xmm4, xmm0", "movaps xmm5, xmm0", "movaps xmm6, xmm0",
                "movaps xmm7, xmm0", "movaps xmm8, xmm0", "movaps xmm9, xmm0",
                "movaps xmm10, xmm0", "movaps xmm11, xmm0", "movaps xmm12, xmm0",
                "movaps xmm13, xmm0", "movaps xmm14, xmm0", "movaps xmm15, xmm0",
                "mov {n}, 200000",
                "2:", "dec {n}", "jnz 2b",
                "movups xmm0, [{v}]",
                "pxor xmm1, xmm0", "pxor xmm2, xmm0", "pxor xmm3, xmm0",
                "pxor xmm4, xmm0", "pxor xmm5, xmm0", "pxor xmm6, xmm0",
                "pxor xmm7, xmm0", "pxor xmm8, xmm0", "pxor xmm9, xmm0",
                "pxor xmm10, xmm0", "pxor xmm11, xmm0", "pxor xmm12, xmm0",
                "pxor xmm13, xmm0", "pxor xmm14, xmm0", "pxor xmm15, xmm0",
                "por xmm1, xmm2", "por xmm1, xmm3", "por xmm1, xmm4", "por xmm1, xmm5",
                "por xmm1, xmm6", "por xmm1, xmm7", "por xmm1, xmm8", "por xmm1, xmm9",
                "por xmm1, xmm10", "por xmm1, xmm11", "por xmm1, xmm12",
                "por xmm1, xmm13", "por xmm1, xmm14", "por xmm1, xmm15",
                "movhlps xmm2, xmm1", "por xmm1, xmm2", "movq {n}, xmm1",
                v = in(reg) &mine,
                n = out(reg) bad,
                out("xmm0") _, out("xmm1") _, out("xmm2") _, out("xmm3") _,
                out("xmm4") _, out("xmm5") _, out("xmm6") _, out("xmm7") _,
                out("xmm8") _, out("xmm9") _, out("xmm10") _, out("xmm11") _,
                out("xmm12") _, out("xmm13") _, out("xmm14") _, out("xmm15") _,
            );
        }
        if bad != 0 {
            return 1;
        }
    }
    0
}

/// Throw nonsense at every system call. The kernel must shrug it all off. This
/// process may well be killed by its own requests, which is fine.
fn fuzz(seed: u8) -> u32 {
    static mut SCRATCH: [u64; 512] = [0; 512];
    let scratch = core::ptr::addr_of_mut!(SCRATCH) as u64;
    let mut x = 0x9e37_79b9_7f4a_7c15u64 ^ (seed as u64) << 8;
    let mut rand = || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    };
    for _ in 0..30_000 {
        let n = rand() % (vos_abi::call::COUNT + 1);
        if n == vos_abi::call::EXIT || n == vos_abi::call::SLEEP {
            continue;
        }
        let mut arg = || match rand() % 12 {
            0 => 0,
            1 => u64::MAX,
            2 => rand(),
            3 => 0xffff_8000_0000_0000 + rand() % 0x1000_0000,
            // Around the end of user memory, but above our own stack: a result
            // written there would only show that we can crash ourselves.
            4 => 0x7fff_0000_0000 - rand() % 1000,
            5 => 1 << (rand() % 64),
            6 | 7 => scratch + rand() % 4096,
            _ => rand() % 72,
        };
        let (a, b, c, d) = (arg(), arg(), arg(), arg());
        // Short timeouts, or this would spend its life waiting.
        let (b, e) = if n == vos_abi::call::WAIT { (b % 500, 0) } else { (b, arg() % 500) };
        let c = if n == vos_abi::call::EVENT { c % 500 } else { c };
        unsafe { sys::raw(n, a, b, c, d, e) };
    }
    0
}
