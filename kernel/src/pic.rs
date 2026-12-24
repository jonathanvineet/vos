//! The legacy 8259 interrupt controllers.

use crate::io::{inb, outb};

/// IRQ 0-15 arrive as vectors 32-47, clear of the CPU's own exceptions.
pub const FIRST_VECTOR: u64 = 32;

const CMD: [u16; 2] = [0x20, 0xa0];
const DATA: [u16; 2] = [0x21, 0xa1];
const CASCADE: u8 = 2;
const EOI: u8 = 0x20;
const READ_IN_SERVICE: u8 = 0x0b;

/// Remap both controllers and leave every line masked.
///
/// # Safety
/// Call once, with interrupts off and the IDT loaded.
pub unsafe fn init() {
    let base = FIRST_VECTOR as u8;
    for (i, wiring) in [1 << CASCADE, CASCADE].into_iter().enumerate() {
        outb(CMD[i], 0x11); // start initialisation, expect three more bytes
        outb(DATA[i], base + 8 * i as u8);
        outb(DATA[i], wiring);
        outb(DATA[i], 0x01); // 8086 mode
        outb(DATA[i], 0xff);
    }
}

pub fn unmask(irq: u8) {
    unsafe {
        if irq >= 8 {
            outb(DATA[1], inb(DATA[1]) & !(1 << (irq - 8)));
            outb(DATA[0], inb(DATA[0]) & !(1 << CASCADE));
        } else {
            outb(DATA[0], inb(DATA[0]) & !(1 << irq));
        }
    }
}

/// True if a line 7 or 15 interrupt is noise and must not be handled.
pub fn spurious(irq: u8) -> bool {
    let chip = match irq {
        7 => 0,
        15 => 1,
        _ => return false,
    };
    unsafe {
        outb(CMD[chip], READ_IN_SERVICE);
        if inb(CMD[chip]) & 0x80 != 0 {
            return false;
        }
        if chip == 1 {
            outb(CMD[0], EOI); // the first chip did see a real cascade
        }
    }
    true
}

pub fn done(irq: u8) {
    unsafe {
        if irq >= 8 {
            outb(CMD[1], EOI);
        }
        outb(CMD[0], EOI);
    }
}
