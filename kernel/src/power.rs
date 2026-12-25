//! Switching the machine off, and starting it again.
//!
//! Off needs the machine's own tables (ACPI), which say where its switch is. They are
//! read once at the start, while everything the bootloader mapped is still there.

use crate::io::{inb, inw, outb, outw};
use crate::{files, limine, log, sched};
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

/// How to switch off: port, value, second port or 0, second value. 0 if unknown.
static SWITCH: AtomicU64 = AtomicU64::new(0);
/// Port and value that hand power management over to us. 0 if that is not needed.
static ENABLE: AtomicU64 = AtomicU64::new(0);

/// A table in memory below 4 GiB, all of which the bootloader has mapped.
struct Table(*const u8, usize);

impl Table {
    /// The one at a physical address, if it has this name.
    unsafe fn at(phys: u64, name: &[u8; 4]) -> Option<Table> {
        const END: u64 = 1 << 32;
        if phys == 0 || phys + 36 > END {
            return None;
        }
        let t = Table((phys + limine::HHDM.get()?.offset) as *const u8, 36);
        let len = t.long(4)? as usize;
        let named = t.bytes(0, 4)? == name;
        (named && (36..4 << 20).contains(&len) && phys + len as u64 <= END).then_some(Table(t.0, len))
    }
    unsafe fn bytes(&self, at: usize, n: usize) -> Option<&[u8]> {
        (at + n <= self.1).then(|| core::slice::from_raw_parts(self.0.add(at), n))
    }
    unsafe fn long(&self, at: usize) -> Option<u32> {
        Some(u32::from_le_bytes(self.bytes(at, 4)?.try_into().ok()?))
    }
}

/// The two values that mean "off", from the program in the DSDT. Only this one
/// constant is needed: `Name (_S5, Package () {a, b, ...})`.
fn off_values(code: &[u8]) -> Option<(u16, u16)> {
    let at = code.windows(5).position(|w| w == b"_S5_\x12")? + 5;
    // The length of the package takes up to four bytes, then how many are in it.
    let mut rest = code.get(at + 1 + (*code.get(at)? >> 6) as usize + 1..)?;
    let mut value = || {
        let (v, n) = match rest {
            [0x0a, v, ..] => (*v, 2),
            [v @ (0 | 1), ..] => (*v, 1),
            _ => return None,
        };
        rest = &rest[n..];
        Some(v as u16 & 7)
    };
    Some((value()?, value()?))
}

/// # Safety
/// Only on the bootloader's page tables.
pub unsafe fn prepare() {
    let found = || -> Option<()> {
        let root = limine::RSDP.get()?.address;
        if core::slice::from_raw_parts(root, 8) != b"RSD PTR " {
            return None;
        }
        let list = Table::at(root.add(16).cast::<u32>().read_unaligned() as u64, b"RSDT")?;
        let fadt = (36..list.1 - 3).step_by(4).find_map(|i| Table::at(list.long(i)? as u64, b"FACP"))?;
        let dsdt = Table::at(fadt.long(40)? as u64, b"DSDT")?;
        let (a, b) = off_values(dsdt.bytes(36, dsdt.1 - 36)?)?;
        let (port_a, port_b) = (fadt.long(64)? as u16, fadt.long(68)? as u16);
        let on = 1 << 13;
        let word = |v: u16, i: u32| (v as u64) << (16 * i);
        SWITCH.store(word(port_a, 0) | word(a << 10 | on, 1) | word(port_b, 2) | word(b << 10 | on, 3), Relaxed);
        ENABLE.store(word(fadt.long(48)? as u16, 0) | word(fadt.bytes(52, 1)?[0] as u16, 1), Relaxed);
        Some(())
    };
    log!("power: {}", if found().is_some() { "can switch the machine off" } else { "no way to switch off was found" });
}

static TOLD: AtomicBool = AtomicBool::new(false);

/// Save everything, then switch off or start again. Waits for files, so not for the
/// desktop itself: see `leave`.
fn end(restart: bool) {
    crate::settings::settle();
    let saved = files::with(|fs| fs.commit());
    log!("power: {}, files {}", if restart { "restart" } else { "off" }, if saved.is_ok() { "saved" } else { "NOT saved" });
    // Tell the user once. A disk that failed goes on failing, so then it is up to them.
    if saved.is_err() && !TOLD.swap(true, Relaxed) {
        return crate::desktop::stayed_on(false);
    }
    if cfg!(feature = "soak") {
        return crate::desktop::stayed_on(true); // The test presses anything, and goes on.
    }
    unsafe {
        if restart {
            // The keyboard controller holds the reset line. Then the newer way.
            for _ in 0..100_000 {
                if inb(0x64) & 2 == 0 {
                    break;
                }
            }
            outb(0x64, 0xfe);
            sched::sleep_ms(100);
            outb(0xcf9, 6);
        } else {
            let part = |v: u64, i: u32| (v >> (16 * i)) as u16;
            let (s, e) = (SWITCH.load(Relaxed), ENABLE.load(Relaxed));
            if part(s, 0) != 0 {
                if inw(part(s, 0)) & 1 == 0 && part(e, 0) != 0 {
                    outb(part(e, 0), part(e, 1) as u8);
                    for _ in 0..100 {
                        if inw(part(s, 0)) & 1 != 0 {
                            break;
                        }
                        sched::sleep_ms(10);
                    }
                }
                outw(part(s, 0), part(s, 1));
                if part(s, 2) != 0 {
                    outw(part(s, 2), part(s, 3));
                }
            }
        }
    }
    sched::sleep_ms(1000);
    crate::desktop::stayed_on(true);
}

extern "C" fn thread(restart: usize) {
    end(restart != 0);
}

/// End for good. Every window should be closed by now.
pub fn leave(restart: bool) {
    sched::spawn(sched::NORMAL, thread, restart as usize);
}
