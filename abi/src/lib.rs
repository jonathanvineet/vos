//! What the kernel and user programs agree on.
//!
//! A system call puts its number in `rax` and arguments in `rdi`, `rsi`, `rdx`,
//! `r10` and `r8`. The result comes back in `rax`: zero or more on success, a
//! negated `Error` otherwise. `rcx` and `r11` are lost, and the other argument
//! registers come back as zero.

#![no_std]

/// System call numbers.
pub mod call {
    /// (status)
    pub const EXIT: u64 = 0;
    /// (console, ptr, len)
    pub const WRITE: u64 = 1;
    /// (microseconds)
    pub const SLEEP: u64 = 2;
    /// () -> microseconds since boot
    pub const CLOCK: u64 = 3;
    /// (bytes) -> address of fresh zeroed memory
    pub const MAP: u64 = 4;
    /// (handle)
    pub const CLOSE: u64 = 5;
    /// (handle, rights) -> handle to the same object with no more rights
    pub const DUP: u64 = 6;
    /// (spawner, *SpawnArgs) -> process handle
    pub const SPAWN: u64 = 7;
    /// (process, timeout in microseconds) -> status
    pub const WAIT: u64 = 8;
    /// (process)
    pub const KILL: u64 = 9;
    /// (*[u32; 2]) fills in two connected channel handles
    pub const CHANNEL: u64 = 10;
    /// (channel, ptr, len, handle to move or NO_HANDLE)
    pub const SEND: u64 = 11;
    /// (channel, ptr, capacity, *u32 for a received handle, timeout) -> length
    pub const RECV: u64 = 12;
}

/// Why a call failed. Returned negated.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i64)]
pub enum Error {
    BadCall = 1,
    BadHandle = 2,
    /// The handle exists but does not carry the right this needs.
    Denied = 3,
    BadAddress = 4,
    BadArgument = 5,
    NoMemory = 6,
    /// A fixed limit was reached: handles, channels, processes or queue space.
    Limit = 7,
    NotFound = 8,
    TimedOut = 9,
    /// The other end of the channel is gone.
    Closed = 10,
    TooBig = 11,
    Busy = 12,
    BadProgram = 13,
    /// This process is being stopped. Never seen by the process itself.
    Killed = 14,
}

impl Error {
    pub fn from_code(code: i64) -> Error {
        use Error::*;
        const ALL: [Error; 14] = [
            BadCall, BadHandle, Denied, BadAddress, BadArgument, NoMemory, Limit, NotFound,
            TimedOut, Closed, TooBig, Busy, BadProgram, Killed,
        ];
        *ALL.iter().find(|e| **e as i64 == code).unwrap_or(&BadCall)
    }
}

/// What a handle allows its holder to do.
pub mod right {
    pub const READ: u32 = 1 << 0;
    pub const WRITE: u32 = 1 << 1;
    pub const WAIT: u32 = 1 << 2;
    pub const KILL: u32 = 1 << 3;
    pub const SPAWN: u32 = 1 << 4;
    /// May be duplicated, or given to another process.
    pub const SHARE: u32 = 1 << 5;
}

/// In place of a handle, where one is optional.
pub const NO_HANDLE: u32 = u32::MAX;
/// As a timeout: never give up.
pub const FOREVER: u64 = u64::MAX;

pub const MAX_MESSAGE: usize = 1024;
pub const MAX_ARG: usize = 1024;
pub const MAX_HANDLES: usize = 64;

/// Exit statuses are `u32`. These mark the ways of ending that are not `EXIT`.
pub const STATUS_FAULT: u64 = 1 << 32; // plus the CPU exception number
pub const STATUS_KILLED: u64 = 1 << 33;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SpawnArgs {
    pub name: u64,
    pub name_len: u64,
    pub arg: u64,
    pub arg_len: u64,
    /// Handles to copy into the new process, where they are numbered from 0.
    pub handles: u64,
    pub handle_count: u64,
}
