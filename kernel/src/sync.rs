//! A lock for data shared with interrupt handlers.
//!
//! VOS runs on one core, so masking interrupts is what provides the exclusion.
//! The flag only catches a lock being taken twice, which would otherwise hand
//! out two mutable references.

use core::arch::asm;
use core::cell::UnsafeCell;
use core::ops::{Deref, DerefMut};
use core::sync::atomic::{AtomicBool, Ordering};

const IF: u64 = 1 << 9;

/// Interrupts are off while this exists, then return to how they were.
pub struct Masked {
    were_on: bool,
}

impl Masked {
    pub fn new() -> Self {
        let flags: u64;
        // Not `nomem`: the compiler must not move protected accesses over it.
        unsafe { asm!("pushfq", "pop {}", "cli", out(reg) flags) };
        Self { were_on: flags & IF != 0 }
    }
}

impl Drop for Masked {
    fn drop(&mut self) {
        if self.were_on {
            unsafe { asm!("sti") };
        }
    }
}

pub struct Lock<T> {
    held: AtomicBool,
    value: UnsafeCell<T>,
}

unsafe impl<T: Send> Sync for Lock<T> {}

pub struct Guard<'a, T> {
    lock: &'a Lock<T>,
    // Dropped after `Guard::drop` has released the lock.
    _masked: Masked,
}

impl<T> Lock<T> {
    pub const fn new(value: T) -> Self {
        Self { held: AtomicBool::new(false), value: UnsafeCell::new(value) }
    }

    #[track_caller]
    pub fn lock(&self) -> Guard<'_, T> {
        let masked = Masked::new();
        if self.held.swap(true, Ordering::Acquire) {
            panic!("lock taken twice");
        }
        Guard { lock: self, _masked: masked }
    }
}

impl<T> Deref for Guard<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        unsafe { &*self.lock.value.get() }
    }
}

impl<T> DerefMut for Guard<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        unsafe { &mut *self.lock.value.get() }
    }
}

impl<T> Drop for Guard<'_, T> {
    fn drop(&mut self) {
        self.lock.held.store(false, Ordering::Release);
    }
}
