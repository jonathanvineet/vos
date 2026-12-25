//! What the kernel and user programs agree on.
//!
//! A system call puts its number in `rax` and arguments in `rdi`, `rsi`, `rdx`,
//! `r10` and `r8`. The result comes back in `rax`: zero or more on success, a
//! negated `Error` otherwise. `rcx` and `r11` are lost, and the other argument
//! registers come back as zero.

#![no_std]

mod advance;
pub mod plan;
pub mod ui;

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
    /// (folder, path, len, mode) -> handle with the folder's rights
    pub const OPEN: u64 = 13;
    /// (file, ptr, len, offset) -> bytes read, 0 at the end
    pub const READ: u64 = 14;
    /// (file, ptr, len, offset), where offset is at most the file's size
    pub const WRITE_AT: u64 = 15;
    /// (file, len) shortens the file
    pub const TRUNCATE: u64 = 16;
    /// (file or folder, *Stat)
    pub const STAT: u64 = 17;
    /// (folder, *Entry) replaces the entry with the one after it by name;
    /// returns 0 when there are no more. Start with an empty name.
    pub const NEXT: u64 = 18;
    /// (folder, path, len) deletes a file or an empty folder
    pub const REMOVE: u64 = 19;
    /// (folder, old, len, new, len) replaces an existing file in one step
    pub const RENAME: u64 = 20;
    /// (any file or folder) returns once all changes to files, not just to that
    /// one, would survive a power cut
    pub const SYNC: u64 = 21;
    /// () -> seconds since 1970
    pub const TIME: u64 = 22;
    /// (desktop, *WindowArgs) -> window
    pub const WINDOW: u64 = 23;
    /// (window, *Item, count, text, len) replaces everything in the window
    pub const DRAW: u64 = 24;
    /// (window, *Event, timeout) waits for the next event
    pub const EVENT: u64 = 25;
    /// (window, ptr, len)
    pub const TITLE: u64 = 26;
    /// (system, *ProcessInfo, room for this many) -> how many were filled in
    pub const PROCESSES: u64 = 27;
    /// (system, *SystemInfo)
    pub const SYSTEM: u64 = 28;
    /// (system, number) stops the process with that number
    pub const END: u64 = 29;
    /// (desktop, name, len, argument, len) asks the desktop to open an app
    pub const LAUNCH: u64 = 30;
    /// One more than the highest number.
    pub const COUNT: u64 = 31;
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
    Exists = 15,
    NotFolder = 16,
    IsFolder = 17,
    NotEmpty = 18,
    /// The disk is full.
    NoSpace = 19,
    BadName = 20,
    /// The disk failed.
    Io = 21,
}

impl Error {
    pub fn from_code(code: i64) -> Error {
        use Error::*;
        const ALL: [Error; 21] = [
            BadCall, BadHandle, Denied, BadAddress, BadArgument, NoMemory, Limit, NotFound,
            TimedOut, Closed, TooBig, Busy, BadProgram, Killed, Exists,
            NotFolder, IsFolder, NotEmpty, NoSpace, BadName, Io,
        ];
        *ALL.iter().find(|e| **e as i64 == code).unwrap_or(&BadCall)
    }
}

impl Error {
    /// What went wrong, in words, to follow the name of what it happened to.
    pub fn why(self) -> &'static str {
        match self {
            Error::NotFound => "does not exist",
            Error::Exists => "already exists",
            Error::Denied => "cannot be changed: only files under /home can",
            Error::NotFolder => "is not a folder",
            Error::IsFolder => "is a folder",
            Error::NotEmpty => "is not empty",
            Error::NoSpace => "does not fit: the disk is full",
            Error::BadName => "is not a usable name",
            Error::TooBig => "is too large",
            Error::Limit => "cannot be added: there are too many files",
            Error::Io => "could not be reached: the disk reported an error",
            _ => "did not work",
        }
    }
}

/// (year, month, day, hour, minute, second) of a time in seconds since 1970.
pub fn calendar(t: u64) -> (u64, u64, u64, u64, u64, u64) {
    let (days, s) = (t / 86_400, t % 86_400);
    // Count years from March, so that leap days come last.
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z % 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    (yoe + era * 400 + (m <= 2) as u64, m, d, s / 3600, s / 60 % 60, s % 60)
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
pub const MAX_PATH: usize = 1024;
pub const MAX_NAME: usize = 100;
/// Most that one `READ` or `WRITE_AT` transfers.
pub const MAX_IO: usize = 64 * 1024;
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

/// Modes for `OPEN`.
pub mod mode {
    /// It must exist.
    pub const EXISTING: u64 = 0;
    /// Create an empty file if there is nothing there.
    pub const CREATE: u64 = 1;
    /// Create a folder. There must be nothing there.
    pub const NEW_FOLDER: u64 = 2;
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stat {
    /// Bytes in a file, entries in a folder.
    pub size: u64,
    /// Seconds since 1970.
    pub changed: u64,
    pub folder: u32,
    /// Different after every change, until the system starts again.
    pub version: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Entry {
    pub stat: Stat,
    pub name_len: u32,
    pub name: [u8; MAX_NAME],
}

const _: () = assert!(core::mem::size_of::<Entry>() == 128);

/// Most processes there can be, and one more for the system itself.
pub const MAX_LISTED: usize = 65;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct ProcessInfo {
    /// 0 is the system itself, which cannot be stopped.
    pub id: u64,
    /// Microseconds of processor time so far.
    pub cpu: u64,
    /// Bytes.
    pub memory: u64,
    /// Whether it wants the processor, as opposed to waiting for something.
    pub running: u32,
    pub system: u32,
    pub name_len: u32,
    pub name: [u8; 28],
}

const _: () = assert!(core::mem::size_of::<ProcessInfo>() == 64);

impl ProcessInfo {
    pub fn name(&self) -> &str {
        self.name.get(..self.name_len as usize).and_then(|n| core::str::from_utf8(n).ok()).unwrap_or("?")
    }

    /// Long names are cut.
    pub fn set_name(&mut self, name: &str) {
        let n = name.floor_char_boundary(self.name.len());
        self.name[..n].copy_from_slice(&name.as_bytes()[..n]);
        self.name_len = n as u32;
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemInfo {
    /// Microseconds since the start, and those with nothing to do.
    pub time: u64,
    pub idle: u64,
    /// Bytes.
    pub memory: u64,
    pub memory_free: u64,
}
