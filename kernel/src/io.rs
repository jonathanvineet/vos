//! x86 port I/O.

use core::arch::asm;

/// # Safety
/// Writing to a port can do anything the device behind it can do.
#[inline]
pub unsafe fn outb(port: u16, val: u8) {
    asm!("out dx, al", in("dx") port, in("al") val, options(nomem, nostack, preserves_flags));
}

/// # Safety
/// Reading a port can have side effects on the device behind it.
#[inline]
pub unsafe fn inb(port: u16) -> u8 {
    let val: u8;
    asm!("in al, dx", out("al") val, in("dx") port, options(nomem, nostack, preserves_flags));
    val
}
