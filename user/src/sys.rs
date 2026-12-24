//! System calls, as safe functions where they can be.

use core::arch::asm;
use vos_abi::{call, Error, SpawnArgs, NO_HANDLE};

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
