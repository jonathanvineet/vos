//! User address spaces.
//!
//! The kernel never follows a user pointer directly. `read` and `write` walk the
//! page tables, check that user mode itself has access, and copy through the
//! direct map. A bad pointer is an error, never a kernel fault.

use super::paging::{self, MapError, NO_EXEC, PRESENT, USER, WRITE};
use super::{frame, heap, phys_to_virt, PAGE};
use vos_abi::Error;

/// Page zero and its neighbours stay unmapped, to catch null pointers.
pub const USER_MIN: u64 = 0x1_0000;
/// Well below the canonical limit, so `sysret` can never see a bad address.
pub const USER_END: u64 = 0x7fff_0000_0000;

/// Frames programs may never take, on top of what the heap could still need:
/// a kernel stack for every process, and page tables.
const RESERVE: usize = 2048; // 8 MiB
/// Most memory one program may have.
const MAX_PAGES: usize = 16 * 1024; // 64 MiB

pub struct Space {
    root: u64,
    pages: usize,
}

impl Space {
    pub fn new() -> Result<Space, Error> {
        let root = paging::new_user_root().ok_or(Error::NoMemory)?;
        Ok(Space { root, pages: 0 })
    }

    pub fn root(&self) -> u64 {
        self.root
    }

    /// Bytes mapped for the program.
    pub fn size(&self) -> u64 {
        self.pages as u64 * PAGE
    }

    /// Whether `pages` more would be allowed right now.
    pub fn has_room(&self, pages: usize) -> bool {
        let reserve = RESERVE + (heap::unmapped() / PAGE) as usize;
        pages <= MAX_PAGES - self.pages && frame::stats().0 >= reserve + pages
    }

    /// Map one zeroed page and return its frame, so a loader can fill it even
    /// if the program itself may not write to it.
    pub fn map(&mut self, va: u64, write: bool, exec: bool) -> Result<u64, Error> {
        if va % PAGE != 0 || !(USER_MIN..USER_END).contains(&va) || (write && exec) {
            return Err(Error::BadArgument);
        }
        if !self.has_room(1) {
            return Err(Error::NoMemory);
        }
        let pa = frame::alloc_zeroed().ok_or(Error::NoMemory)?;
        let flags = PRESENT
            | USER
            | if write { WRITE } else { 0 }
            | if exec { 0 } else { NO_EXEC };
        match unsafe { paging::map_user(self.root, va, pa, flags) } {
            Ok(()) => {
                self.pages += 1;
                Ok(pa)
            }
            Err(e) => {
                unsafe { frame::free(pa) };
                Err(match e {
                    MapError::OutOfMemory => Error::NoMemory,
                    MapError::AlreadyMapped => Error::BadArgument,
                })
            }
        }
    }

    /// Call `f(kernel pointer, bytes done so far, length)` for each piece of a
    /// user range, after checking all of the range.
    fn each(&self, va: u64, len: usize, need: u64, mut f: impl FnMut(*mut u8, usize, usize)) -> Result<(), Error> {
        let end = va.checked_add(len as u64).ok_or(Error::BadAddress)?;
        if len == 0 {
            return Ok(());
        }
        if va < USER_MIN || end > USER_END {
            return Err(Error::BadAddress);
        }
        for check in [true, false] {
            let mut at = va;
            while at < end {
                let e = paging::lookup(self.root, at).ok_or(Error::BadAddress)?;
                if e & need != need {
                    return Err(Error::BadAddress);
                }
                let n = (PAGE - at % PAGE).min(end - at);
                if !check {
                    let p = phys_to_virt((e & paging::ADDR) + at % PAGE);
                    f(p as *mut u8, (at - va) as usize, n as usize);
                }
                at += n;
            }
        }
        Ok(())
    }

    pub fn read(&self, va: u64, out: &mut [u8]) -> Result<(), Error> {
        let to = out.as_mut_ptr();
        self.each(va, out.len(), PRESENT | USER, |p, done, n| unsafe {
            core::ptr::copy_nonoverlapping(p, to.add(done), n)
        })
    }

    pub fn write(&self, va: u64, data: &[u8]) -> Result<(), Error> {
        self.each(va, data.len(), PRESENT | USER | WRITE, |p, done, n| unsafe {
            core::ptr::copy_nonoverlapping(data.as_ptr().add(done), p, n)
        })
    }
}

impl Drop for Space {
    fn drop(&mut self) {
        // The owner has already switched away from these tables.
        unsafe { paging::free_user_root(self.root) };
    }
}
