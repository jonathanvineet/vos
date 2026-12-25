//! Clocks.
//!
//! The PIT's counter wraps every ~55 ms, so it is a poor way to measure elapsed
//! time. It is used once, to calibrate the TSC, and every later reading comes
//! from the TSC's free-running 64-bit counter. After that the PIT's only job is
//! the periodic interrupt.

use crate::io::{inb, outb};
use crate::{log, pic, settings};
use core::sync::atomic::{AtomicU64, Ordering};
use vos_abi::setting;

const PIT_CH0: u16 = 0x40;
const PIT_CMD: u16 = 0x43;
const PIT_HZ: u64 = 1_193_182;
const PIT_IRQ: u8 = 0;

/// Timer interrupts per second.
pub const TICK_HZ: u64 = 250;

/// How long to spend calibrating. Long enough to be accurate, short enough
/// that nobody notices it before the first frame.
const CALIBRATE_TICKS: u64 = 59_659; // ~50 ms

static BASE_TSC: AtomicU64 = AtomicU64::new(0);
static TSC_HZ: AtomicU64 = AtomicU64::new(1_000_000_000);
/// Seconds since 1970 when `micros` was zero.
static WALL_BASE: AtomicU64 = AtomicU64::new(0);
static TICKS: AtomicU64 = AtomicU64::new(0);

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

/// Set channel 0 to count down from `divisor`, over and over. 0 means 65536.
unsafe fn set_divisor(divisor: u16) {
    outb(PIT_CMD, 0b0011_0100); // channel 0, lo/hi byte, rate generator
    outb(PIT_CH0, divisor as u8);
    outb(PIT_CH0, (divisor >> 8) as u8);
}

/// Calibrate the TSC and start the periodic tick. Ticks arrive once interrupts
/// are enabled.
///
/// # Safety
/// Call once, with interrupts off, after `pic::init`.
pub unsafe fn init() {
    set_divisor(0);

    // The polling loop is tight, so no wrap can be missed in this window.
    let mut last = read_counter();
    let mut elapsed: u64 = 0;
    let start = rdtsc();
    while elapsed < CALIBRATE_TICKS {
        let now = read_counter();
        elapsed += last.wrapping_sub(now) as u64;
        last = now;
    }
    let end = rdtsc();

    let hz = (end - start).saturating_mul(PIT_HZ) / elapsed;
    // Guard against a hypervisor handing us nonsense.
    if hz > 1_000_000 {
        TSC_HZ.store(hz, Ordering::Relaxed);
    }
    BASE_TSC.store(end, Ordering::Relaxed);

    WALL_BASE.store(read_calendar().unwrap_or(0), Ordering::Relaxed);

    set_divisor((PIT_HZ / TICK_HZ) as u16);
    pic::unmask(PIT_IRQ);
    log!("time: TSC at {} MHz, {} ticks per second, wall clock {}", hz / 1_000_000, TICK_HZ, wall());
}

/// Handle a timer interrupt.
pub fn interrupt() {
    TICKS.fetch_add(1, Ordering::Relaxed);
}

/// Timer interrupts so far. Can run slow if interrupts are held off; use
/// `micros` to measure time.
pub fn ticks() -> u64 {
    TICKS.load(Ordering::Relaxed)
}

/// Microseconds since `init`. Monotonic.
pub fn micros() -> u64 {
    let hz = TSC_HZ.load(Ordering::Relaxed);
    let d = rdtsc() - BASE_TSC.load(Ordering::Relaxed);
    // Split so the multiplication cannot overflow.
    d / hz * 1_000_000 + d % hz * 1_000_000 / hz
}

/// Seconds since 1970, by the battery-backed clock and what the user adds to it.
/// There are no time zones: it is taken as the time here.
pub fn wall() -> u64 {
    let shift = settings::get(setting::SHIFT) as i64 * 60;
    (WALL_BASE.load(Ordering::Relaxed) + micros() / 1_000_000).saturating_add_signed(shift)
}

/// Read the battery-backed clock. None if it makes no sense.
unsafe fn read_calendar() -> Option<u64> {
    unsafe fn cmos(register: u8) -> u8 {
        outb(0x70, 0x80 | register);
        inb(0x71)
    }
    unsafe fn once() -> [u8; 6] {
        // Not while it is changing. Bounded, in case there is no clock.
        for _ in 0..100_000 {
            if cmos(0x0a) & 0x80 == 0 {
                break;
            }
        }
        [0, 2, 4, 7, 8, 9].map(|r| cmos(r))
    }
    let mut now = once();
    for _ in 0..10 {
        let again = once();
        if again == now {
            break;
        }
        now = again;
    }
    let format = cmos(0x0b);
    let pm = now[2] & 0x80 != 0;
    now[2] &= 0x7f;
    if format & 4 == 0 {
        now = now.map(|v| (v >> 4) * 10 + (v & 15)); // binary coded decimal
    }
    let [s, m, mut h, day, month, year] = now.map(u64::from);
    if format & 2 == 0 {
        h = h % 12 + if pm { 12 } else { 0 };
    }
    if s > 59 || m > 59 || h > 23 || !(1..=31).contains(&day) || !(1..=12).contains(&month) || year > 99 {
        return None;
    }
    // Days since 1970, counting years from March so leap days come last.
    let y = 2000 + year - (month <= 2) as u64;
    let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let days = y * 365 + y / 4 - y / 100 + y / 400 + of_year - 719_468;
    Some(days * 86_400 + h * 3600 + m * 60 + s)
}

/// Enable interrupts and check that ticks really arrive.
pub fn start() -> bool {
    unsafe { core::arch::asm!("sti", options(nomem, nostack)) };
    let (first, begin) = (ticks(), micros());
    while ticks() < first + 3 {
        if micros() - begin > 500_000 {
            return false;
        }
        core::hint::spin_loop();
    }
    true
}
