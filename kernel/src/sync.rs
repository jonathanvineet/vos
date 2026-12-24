//! Locks. `Lock` is for data shared with interrupt handlers and for anything
//! held only briefly. `Mutex` is for work that has to wait, such as disk I/O.
//!
//! VOS runs on one core, so masking interrupts is what provides the exclusion.
//! The flag only catches a lock being taken twice, which would otherwise hand
//! out two mutable references.

use crate::sched::{self, Tid};
use alloc::collections::VecDeque;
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

/// A lock that lets other threads run while they wait for it.
pub struct Mutex<T> {
    state: Lock<Turn>,
    value: UnsafeCell<T>,
}

struct Turn {
    held: bool,
    /// The waiter it was handed to. Passing it on directly, instead of letting
    /// everyone race for it, is what stops one thread from keeping it by asking
    /// again and again.
    granted: Option<Tid>,
    waiting: VecDeque<Tid>,
}

unsafe impl<T: Send> Sync for Mutex<T> {}

pub struct MutexGuard<'a, T>(&'a Mutex<T>);

impl<T> Mutex<T> {
    pub const fn new(value: T) -> Self {
        let turn = Turn { held: false, granted: None, waiting: VecDeque::new() };
        Self { state: Lock::new(turn), value: UnsafeCell::new(value) }
    }

    pub fn lock(&self) -> MutexGuard<'_, T> {
        let me = sched::current();
        loop {
            {
                let mut s = self.state.lock();
                if s.granted == Some(me) {
                    s.granted = None;
                    return MutexGuard(self);
                }
                if !s.held {
                    s.held = true;
                    return MutexGuard(self);
                }
                // `park` can return early, and then we are still in line.
                if !s.waiting.contains(&me) {
                    s.waiting.push_back(me);
                }
            }
            sched::park();
        }
    }
}

impl<T> Deref for MutexGuard<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        unsafe { &*self.0.value.get() }
    }
}

impl<T> DerefMut for MutexGuard<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        unsafe { &mut *self.0.value.get() }
    }
}

impl<T> Drop for MutexGuard<'_, T> {
    fn drop(&mut self) {
        let next = {
            let mut s = self.0.state.lock();
            s.granted = s.waiting.pop_front();
            s.held = s.granted.is_some();
            s.granted
        };
        if let Some(t) = next {
            // Soon, because others may be waiting behind it.
            sched::unpark_soon(t);
        }
    }
}
