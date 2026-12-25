//! System calls, as safe functions where they can be.

use core::arch::asm;
use vos_abi::ui::{Event, Item, WindowArgs};
use alloc::string::String;
use alloc::vec::Vec;
use vos_abi::{
    call, mode, setting, Entry, Error, ProcessInfo, SpawnArgs, Stat, SystemInfo, MAX_CLIP, MAX_IO, MAX_LISTED, MAX_NOTICE,
    NO_HANDLE,
};

pub type Result<T> = core::result::Result<T, Error>;

/// A reference to a kernel object. Not closed automatically.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(transparent)]
pub struct Handle(pub u32);

/// # Safety
/// Some calls write to memory the arguments point at.
pub unsafe fn raw(n: u64, a: u64, b: u64, c: u64, d: u64, e: u64) -> i64 {
    let r: i64;
    asm!(
        "syscall",
        inlateout("rax") n as i64 => r,
        inlateout("rdi") a => _,
        inlateout("rsi") b => _,
        inlateout("rdx") c => _,
        inlateout("r10") d => _,
        inlateout("r8") e => _,
        lateout("rcx") _,
        lateout("r11") _,
        lateout("r9") _,
        options(nostack),
    );
    r
}

fn check(r: i64) -> Result<u64> {
    if r < 0 {
        Err(Error::from_code(-r))
    } else {
        Ok(r as u64)
    }
}

fn call5(n: u64, a: u64, b: u64, c: u64, d: u64, e: u64) -> Result<u64> {
    check(unsafe { raw(n, a, b, c, d, e) })
}

pub fn exit(status: u32) -> ! {
    unsafe { raw(call::EXIT, status as u64, 0, 0, 0, 0) };
    unreachable!()
}

pub fn write(console: Handle, data: &[u8]) -> Result<()> {
    call5(call::WRITE, console.0 as u64, data.as_ptr() as u64, data.len() as u64, 0, 0).map(drop)
}

pub fn sleep_ms(ms: u64) {
    let _ = call5(call::SLEEP, ms.saturating_mul(1000), 0, 0, 0, 0);
}

/// Microseconds since boot.
pub fn clock() -> u64 {
    call5(call::CLOCK, 0, 0, 0, 0, 0).unwrap_or(0)
}

/// Fresh zeroed memory, page aligned. It is never given back.
pub fn map(bytes: usize) -> Result<*mut u8> {
    call5(call::MAP, bytes as u64, 0, 0, 0, 0).map(|a| a as *mut u8)
}

pub fn close(h: Handle) -> Result<()> {
    call5(call::CLOSE, h.0 as u64, 0, 0, 0, 0).map(drop)
}

/// Another handle to the same object, with at most `rights`.
pub fn dup(h: Handle, rights: u32) -> Result<Handle> {
    call5(call::DUP, h.0 as u64, rights as u64, 0, 0, 0).map(|h| Handle(h as u32))
}

/// Start a program with copies of `handles`.
pub fn spawn(spawner: Handle, name: &str, arg: &[u8], handles: &[Handle]) -> Result<Handle> {
    let args = SpawnArgs {
        name: name.as_ptr() as u64,
        name_len: name.len() as u64,
        arg: arg.as_ptr() as u64,
        arg_len: arg.len() as u64,
        handles: handles.as_ptr() as u64,
        handle_count: handles.len() as u64,
    };
    call5(call::SPAWN, spawner.0 as u64, &args as *const _ as u64, 0, 0, 0).map(|h| Handle(h as u32))
}

/// Wait for a process to end, for at most `timeout` microseconds.
pub fn wait(process: Handle, timeout: u64) -> Result<u64> {
    call5(call::WAIT, process.0 as u64, timeout, 0, 0, 0)
}

pub fn kill(process: Handle) -> Result<()> {
    call5(call::KILL, process.0 as u64, 0, 0, 0, 0).map(drop)
}

/// Two connected ends. What one sends, the other receives.
pub fn channel() -> Result<(Handle, Handle)> {
    let mut h = [0u32; 2];
    call5(call::CHANNEL, h.as_mut_ptr() as u64, 0, 0, 0, 0)?;
    Ok((Handle(h[0]), Handle(h[1])))
}

/// Send a message, moving `handle` to the receiver if there is one.
pub fn send(channel: Handle, data: &[u8], handle: Option<Handle>) -> Result<()> {
    let h = handle.map_or(NO_HANDLE, |h| h.0);
    call5(call::SEND, channel.0 as u64, data.as_ptr() as u64, data.len() as u64, h as u64, 0).map(drop)
}

/// Receive a message into `buf`, waiting for at most `timeout` microseconds.
pub fn recv(channel: Handle, buf: &mut [u8], timeout: u64) -> Result<(usize, Option<Handle>)> {
    let mut h = NO_HANDLE;
    let n = call5(
        call::RECV,
        channel.0 as u64,
        buf.as_mut_ptr() as u64,
        buf.len() as u64,
        &mut h as *mut u32 as u64,
        timeout,
    )?;
    Ok((n as usize, (h != NO_HANDLE).then_some(Handle(h))))
}

// --- files. A folder handle reaches everything below it and nothing else. ----

fn open_as(folder: Handle, path: &str, how: u64) -> Result<Handle> {
    call5(call::OPEN, folder.0 as u64, path.as_ptr() as u64, path.len() as u64, how, 0)
        .map(|h| Handle(h as u32))
}

/// Open a file or folder that exists.
pub fn open(folder: Handle, path: &str) -> Result<Handle> {
    open_as(folder, path, mode::EXISTING)
}

/// Open a file, creating it if it is not there.
pub fn create(folder: Handle, path: &str) -> Result<Handle> {
    open_as(folder, path, mode::CREATE)
}

pub fn new_folder(folder: Handle, path: &str) -> Result<Handle> {
    open_as(folder, path, mode::NEW_FOLDER)
}

/// Read up to `MAX_IO` bytes. Zero means the end.
pub fn read(file: Handle, offset: u64, out: &mut [u8]) -> Result<usize> {
    call5(call::READ, file.0 as u64, out.as_mut_ptr() as u64, out.len() as u64, offset, 0)
        .map(|n| n as usize)
}

/// Write all of `data`. Large writes are done in parts.
pub fn write_at(file: Handle, mut offset: u64, data: &[u8]) -> Result<()> {
    for part in data.chunks(MAX_IO) {
        call5(call::WRITE_AT, file.0 as u64, part.as_ptr() as u64, part.len() as u64, offset, 0)?;
        offset += part.len() as u64;
    }
    Ok(())
}

pub fn truncate(file: Handle, len: u64) -> Result<()> {
    call5(call::TRUNCATE, file.0 as u64, len, 0, 0, 0).map(drop)
}

pub fn stat(h: Handle) -> Result<Stat> {
    let mut s = Stat::default();
    call5(call::STAT, h.0 as u64, &mut s as *mut Stat as u64, 0, 0, 0)?;
    Ok(s)
}

/// Size of the disk that a folder is on, and what is free on it.
pub fn disk(folder: Handle) -> Result<(u64, u64)> {
    let mut s = [0u64; 2];
    call5(call::SPACE, folder.0 as u64, s.as_mut_ptr() as u64, 0, 0, 0)?;
    Ok((s[0], s[1]))
}

/// The entry after `entry`, by name. Start with `first_entry()`.
pub fn next(folder: Handle, entry: &mut Entry) -> Result<bool> {
    call5(call::NEXT, folder.0 as u64, entry as *mut Entry as u64, 0, 0, 0).map(|n| n != 0)
}

pub fn first_entry() -> Entry {
    Entry { stat: Stat::default(), name_len: 0, name: [0; vos_abi::MAX_NAME] }
}

pub fn entry_name(e: &Entry) -> &str {
    core::str::from_utf8(&e.name[..e.name_len as usize]).unwrap_or("?")
}

pub fn remove(folder: Handle, path: &str) -> Result<()> {
    call5(call::REMOVE, folder.0 as u64, path.as_ptr() as u64, path.len() as u64, 0, 0).map(drop)
}

/// Move or rename. A file at `new` is replaced in one step.
pub fn rename(folder: Handle, old: &str, new: &str) -> Result<()> {
    let (o, n) = (old.as_bytes(), new.as_bytes());
    let folder = folder.0 as u64;
    call5(call::RENAME, folder, o.as_ptr() as u64, o.len() as u64, n.as_ptr() as u64, n.len() as u64)
        .map(drop)
}

/// Returns once every change so far, to any file, would survive a power cut.
/// `any` is any file or folder.
pub fn sync(any: Handle) -> Result<()> {
    call5(call::SYNC, any.0 as u64, 0, 0, 0, 0).map(drop)
}

/// Seconds since 1970.
pub fn time() -> u64 {
    call5(call::TIME, 0, 0, 0, 0, 0).unwrap_or(0)
}

// --- windows. `ui` is the comfortable way to use these. ----------------------

pub fn window(desktop: Handle, title: &str, w: u32, h: u32) -> Result<Handle> {
    let args = WindowArgs { title: title.as_ptr() as u64, title_len: title.len() as u64, w, h };
    call5(call::WINDOW, desktop.0 as u64, &args as *const _ as u64, 0, 0, 0).map(|h| Handle(h as u32))
}

pub fn draw(window: Handle, items: &[Item], text: &[u8]) -> Result<()> {
    let (i, t) = (items.as_ptr() as u64, text.as_ptr() as u64);
    call5(call::DRAW, window.0 as u64, i, items.len() as u64, t, text.len() as u64).map(drop)
}

pub fn title(window: Handle, title: &str) -> Result<()> {
    call5(call::TITLE, window.0 as u64, title.as_ptr() as u64, title.len() as u64, 0, 0).map(drop)
}

pub fn event(window: Handle, timeout: u64) -> Result<Event> {
    let mut e = Event::default();
    call5(call::EVENT, window.0 as u64, &mut e as *mut Event as u64, timeout, 0, 0)?;
    Ok(e)
}

// --- the system as a whole ----------------------------------------------------

/// Everything that is running, oldest first. The first is the system itself.
pub fn processes(system: Handle) -> Result<Vec<ProcessInfo>> {
    let mut v = alloc::vec![ProcessInfo::default(); MAX_LISTED];
    let n = call5(call::PROCESSES, system.0 as u64, v.as_mut_ptr() as u64, v.len() as u64, 0, 0)?;
    v.truncate(n as usize);
    Ok(v)
}

pub fn system(system: Handle) -> Result<SystemInfo> {
    let mut i = SystemInfo::default();
    call5(call::SYSTEM, system.0 as u64, &mut i as *mut SystemInfo as u64, 0, 0, 0)?;
    Ok(i)
}

/// Stop the process with this number, whoever started it.
pub fn end(system: Handle, id: u64) -> Result<()> {
    call5(call::END, system.0 as u64, id, 0, 0, 0).map(drop)
}

/// Give a program a smaller share of the processor, or its normal one.
pub fn slow_down(system: Handle, id: u64, low: bool) -> Result<()> {
    call5(call::PRIORITY, system.0 as u64, id, low as u64, 0, 0).map(drop)
}

/// What the user has set, in the order of `setting::ALL`. `any` is the desktop, the
/// system or the settings.
pub fn settings(any: Handle) -> Result<[i32; setting::COUNT]> {
    let mut all = [0; setting::COUNT];
    call5(call::SETTINGS, any.0 as u64, all.as_mut_ptr() as u64, 0, 0, 0)?;
    Ok(all)
}

pub fn set(settings: Handle, which: usize, value: i32) -> Result<()> {
    call5(call::SET, settings.0 as u64, which as u64, value as i64 as u64, 0, 0).map(drop)
}

/// Put text on the clipboard. Only while one of our windows has the keyboard.
pub fn copy(desktop: Handle, text: &str) -> Result<()> {
    call5(call::COPY, desktop.0 as u64, text.as_ptr() as u64, text.len() as u64, 0, 0).map(drop)
}

pub fn paste(desktop: Handle) -> Result<String> {
    let mut data = alloc::vec![0; MAX_CLIP];
    let n = call5(call::PASTE, desktop.0 as u64, data.as_mut_ptr() as u64, data.len() as u64, 0, 0)?;
    data.truncate(n as usize);
    Ok(String::from_utf8(data).unwrap_or_default())
}

/// Show a notification under the name of this app.
pub fn notify(desktop: Handle, line: &str) -> Result<()> {
    let line = &line.as_bytes()[..line.len().min(MAX_NOTICE)];
    call5(call::NOTIFY, desktop.0 as u64, line.as_ptr() as u64, line.len() as u64, 0, 0).map(drop)
}

/// Ask the desktop to open an app, as if from the launcher.
pub fn launch(desktop: Handle, app: &str, arg: &str) -> Result<()> {
    let (n, a) = (app.as_bytes(), arg.as_bytes());
    let desktop = desktop.0 as u64;
    call5(call::LAUNCH, desktop, n.as_ptr() as u64, n.len() as u64, a.as_ptr() as u64, a.len() as u64)
        .map(drop)
}
