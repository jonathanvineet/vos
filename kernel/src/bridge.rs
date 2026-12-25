//! The second serial port, which leads to a model outside this machine. It exists
//! only if the machine was started with one, and only the AI service may use it.
//! What arrives is as untrusted as anything else the service says.

use crate::io::{inb, outb};
use core::sync::atomic::{AtomicBool, Ordering};

const COM2: u16 = 0x2f8;
const LINE_STATUS: u16 = COM2 + 5;
const SCRATCH: u16 = COM2 + 7;
const RECEIVED: u8 = 1;
const THR_EMPTY: u8 = 1 << 5;

static PRESENT: AtomicBool = AtomicBool::new(false);

pub fn init() {
    let there = unsafe {
        // Only a real port remembers what it is told.
        [0x5a, 0xa5].iter().all(|&v| {
            outb(SCRATCH, v);
            inb(SCRATCH) == v
        })
    };
    if !there {
        return;
    }
    unsafe {
        outb(COM2 + 1, 0x00); // no interrupts
        outb(COM2 + 3, 0x80); // expose the divisor latch
        outb(COM2, 0x01); // 115200 baud
        outb(COM2 + 1, 0x00);
        outb(COM2 + 3, 0x03); // 8N1, latch hidden again
        outb(COM2 + 2, 0xc7); // FIFOs on and cleared
        outb(COM2 + 4, 0x03); // DTR, RTS
    }
    PRESENT.store(true, Ordering::Relaxed);
    crate::log!("bridge: a second serial port is there: the AI service may use it");
}

pub fn present() -> bool {
    PRESENT.load(Ordering::Relaxed)
}

pub fn write(data: &[u8]) {
    for &b in data {
        unsafe {
            // Bounded, so a stuck port cannot hold anyone up for long.
            for _ in 0..100_000 {
                if inb(LINE_STATUS) & THR_EMPTY != 0 {
                    break;
                }
                core::hint::spin_loop();
            }
            outb(COM2, b);
        }
    }
}

/// Take what has arrived, without waiting. The port holds back what does not fit
/// yet, so asking every few milliseconds loses nothing.
pub fn read(out: &mut [u8]) -> usize {
    let mut n = 0;
    while n < out.len() && unsafe { inb(LINE_STATUS) } & RECEIVED != 0 {
        out[n] = unsafe { inb(COM2) };
        n += 1;
    }
    n
}
