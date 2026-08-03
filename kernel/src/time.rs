//! Wall clock.
//!
//! The PIT is the only timer we can trust at this stage, but its counter wraps
//! every ~54.9 ms and we have no IDT to catch the interrupt — so if a frame
//! ever takes longer than one wrap (easy under full CPU emulation) we silently
//! lose time. Instead the PIT is used *once*, to calibrate the TSC, and every
//! subsequent reading comes from the TSC's free-running 64-bit counter.

use core::cell::UnsafeCell;

const PIT_CH0: u16 = 0x40;
const PIT_CMD: u16 = 0x43;
const PIT_HZ: f32 = 1_193_182.0;

/// How long to spend calibrating. Long enough to be accurate, short enough
/// that nobody notices it before the first frame.
const CALIBRATE_TICKS: u64 = 59_659; // ~50 ms

struct Shared<T>(UnsafeCell<T>);
unsafe impl<T> Sync for Shared<T> {}

static BASE_TSC: Shared<u64> = Shared(UnsafeCell::new(0));
static TSC_HZ: Shared<f32> = Shared(UnsafeCell::new(1.0));

#[inline]
unsafe fn outb(port: u16, val: u8) {
    core::arch::asm!("out dx, al", in("dx") port, in("al") val, options(nomem, nostack, preserves_flags));
}

#[inline]
unsafe fn inb(port: u16) -> u8 {
    let val: u8;
    core::arch::asm!("in al, dx", out("al") val, in("dx") port, options(nomem, nostack, preserves_flags));
    val
}

#[inline]
fn rdtsc() -> u64 {
    let (lo, hi): (u32, u32);
    unsafe {
        core::arch::asm!("rdtsc", out("eax") lo, out("edx") hi, options(nomem, nostack));
    }
    ((hi as u64) << 32) | lo as u64
}

unsafe fn read_counter() -> u16 {
    outb(PIT_CMD, 0); // latch channel 0
    let lo = inb(PIT_CH0) as u16;
    let hi = inb(PIT_CH0) as u16;
    (hi << 8) | lo
}

pub fn init() {
    unsafe {
        // Mask every legacy IRQ — nothing may fire while we have no IDT.
        outb(0x21, 0xff);
        outb(0xa1, 0xff);

        // Channel 0, lo/hi byte, mode 2 (rate generator), binary.
        outb(PIT_CMD, 0b0011_0100);
        outb(PIT_CH0, 0); // divisor 0 == 65536
        outb(PIT_CH0, 0);

        // Calibrate the TSC against it. The polling loop here is tight, so no
        // PIT wrap can be missed during this window.
        let mut last = read_counter();
        let mut elapsed: u64 = 0;
        let start = rdtsc();
        while elapsed < CALIBRATE_TICKS {
            let now = read_counter();
            elapsed += if now <= last {
                (last - now) as u64
            } else {
                (last as u64) + 65536 - now as u64
            };
            last = now;
        }
        let end = rdtsc();

        let hz = (end - start) as f32 * PIT_HZ / elapsed as f32;
        // Guard against a hypervisor handing us nonsense.
        *TSC_HZ.0.get() = if hz > 1_000_000.0 { hz } else { 1_000_000_000.0 };
        *BASE_TSC.0.get() = end;
    }
}

/// Seconds since `init`. Monotonic, and immune to how slow a frame was.
pub fn now() -> f32 {
    unsafe { (rdtsc() - *BASE_TSC.0.get()) as f32 / *TSC_HZ.0.get() }
}
