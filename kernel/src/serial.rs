//! COM1 debug log: 115200 8N1, polled.
//!
//! This is the first thing brought up and the last thing to stop working, so it
//! uses no locks, no allocation and no interrupts. The boot tests read it.

use crate::io::{inb, outb};
use core::fmt::{self, Write};

const COM1: u16 = 0x3f8;
const LINE_STATUS: u16 = COM1 + 5;
const THR_EMPTY: u8 = 1 << 5;

pub fn init() {
    unsafe {
        outb(COM1 + 1, 0x00); // no interrupts
        outb(COM1 + 3, 0x80); // expose the divisor latch
        outb(COM1, 0x01); // divisor 1: 115200 baud
        outb(COM1 + 1, 0x00);
        outb(COM1 + 3, 0x03); // 8N1, latch hidden again
        outb(COM1 + 2, 0xc7); // FIFOs on and cleared
        outb(COM1 + 4, 0x03); // DTR, RTS
    }
}

struct Port;

impl Port {
    fn byte(&self, b: u8) {
        unsafe {
            // Bounded, so a missing or stuck UART cannot hang the kernel.
            for _ in 0..100_000 {
                if inb(LINE_STATUS) & THR_EMPTY != 0 {
                    break;
                }
                core::hint::spin_loop();
            }
            outb(COM1, b);
        }
    }
}

impl Write for Port {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        for b in s.bytes() {
            if b == b'\n' {
                self.byte(b'\r');
            }
            self.byte(b);
        }
        Ok(())
    }
}

pub fn print(args: fmt::Arguments) {
    // Lines from different threads must not interleave.
    let _masked = crate::sync::Masked::new();
    let _ = Port.write_fmt(args);
}

/// Write one line to the debug log.
#[macro_export]
macro_rules! log {
    ($($arg:tt)*) => {
        $crate::serial::print(format_args!("{}\n", format_args!($($arg)*)))
    };
}
