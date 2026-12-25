//! The clipboard: text, for the program whose window has the keyboard. No other
//! program can see what was copied, or replace it behind the user's back.

use crate::sync::Lock;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU64, Ordering::Relaxed};
use vos_abi::Error;

static CLIP: Lock<Option<Arc<Vec<u8>>>> = Lock::new(None);
/// Number of the process whose window has the keyboard, or 0. The desktop says so.
static HOLDER: AtomicU64 = AtomicU64::new(0);

pub fn hold(process: u64) {
    HOLDER.store(process, Relaxed);
}

fn check(process: u64) -> Result<(), Error> {
    if HOLDER.load(Relaxed) == process { Ok(()) } else { Err(Error::Denied) }
}

pub fn copy(process: u64, text: Vec<u8>) -> Result<(), Error> {
    check(process)?;
    core::str::from_utf8(&text).map_err(|_| Error::BadArgument)?;
    // Dropped only after the lock is.
    let old = CLIP.lock().replace(Arc::new(text));
    drop(old);
    Ok(())
}

pub fn paste(process: u64) -> Result<Arc<Vec<u8>>, Error> {
    check(process)?;
    Ok(CLIP.lock().clone().unwrap_or_default())
}

/// For the desktop's own fields.
pub fn text() -> Arc<Vec<u8>> {
    CLIP.lock().clone().unwrap_or_default()
}
