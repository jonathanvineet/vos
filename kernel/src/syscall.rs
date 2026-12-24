//! System calls. Everything that arrives here is untrusted.

use crate::io::wrmsr;
use crate::object::{self, Endpoint, Handle, Message, Object};
use crate::process::{self, Process};
use crate::{gdt, sched, time};
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::arch::naked_asm;
use core::sync::atomic::AtomicU64;
use vos_abi::{call, right, Error, SpawnArgs, MAX_ARG, MAX_HANDLES, MAX_MESSAGE, NO_HANDLE, STATUS_KILLED};

const IA32_STAR: u32 = 0xc000_0081;
const IA32_LSTAR: u32 = 0xc000_0082;
const IA32_FMASK: u32 = 0xc000_0084;

/// Flags cleared on entry: trap, interrupt, direction, I/O privilege, nested
/// task and alignment check.
const FMASK: u64 = 1 << 8 | 1 << 9 | 1 << 10 | 3 << 12 | 1 << 14 | 1 << 18;

const MAX_NAME: usize = 64;
const MAX_WRITE: usize = 512;

/// Top of the running thread's kernel stack. The scheduler keeps it current.
pub static KERNEL_RSP: AtomicU64 = AtomicU64::new(0);
/// Holds the user stack pointer for the few instructions it takes to switch.
/// One core with interrupts masked, so one slot is enough.
static USER_RSP: AtomicU64 = AtomicU64::new(0);

/// # Safety
/// Call once, after `gdt::init` and `paging::init`.
pub unsafe fn init() {
    // `sysret` derives both user selectors from this base: data at +8, code at +16.
    let user = (gdt::USER_DATA - 8) as u64;
    wrmsr(IA32_STAR, user << 48 | (gdt::KERNEL_CODE as u64) << 32);
    wrmsr(IA32_LSTAR, entry as *const () as u64);
    wrmsr(IA32_FMASK, FMASK);
}

#[unsafe(naked)]
unsafe extern "C" fn entry() {
    naked_asm!(
        "mov [rip + {user}], rsp",
        "mov rsp, [rip + {kernel}]",
        "push qword ptr [rip + {user}]",
        "push r11", // flags
        "push rcx", // return address
        "sub rsp, 8", // keep the stack aligned
        "sti",
        // (rax, rdi, rsi, rdx, r10, r8) into C argument order.
        "mov r9, r8",
        "mov r8, r10",
        "mov rcx, rdx",
        "mov rdx, rsi",
        "mov rsi, rdi",
        "mov rdi, rax",
        "call {dispatch}",
        "cli",
        "add rsp, 8",
        // Leave nothing of the kernel's in the caller-saved registers.
        "xor edi, edi", "xor esi, esi", "xor edx, edx",
        "xor r8d, r8d", "xor r9d, r9d", "xor r10d, r10d",
        "pop rcx",
        "pop r11",
        "pop rsp",
        "sysretq",
        user = sym USER_RSP,
        kernel = sym KERNEL_RSP,
        dispatch = sym dispatch,
    )
}

extern "C" fn dispatch(n: u64, a: u64, b: u64, c: u64, d: u64, e: u64) -> i64 {
    // The scope makes sure everything is released before a possible exit.
    let result = {
        let p = process::current();
        if n == call::EXIT {
            drop(p);
            process::exit(a as u32 as u64);
        }
        run(&p, n, [a, b, c, d, e])
    };
    if process::stopping() {
        process::exit(STATUS_KILLED);
    }
    match result {
        Ok(v) => v as i64,
        Err(e) => -(e as i64),
    }
}

fn run(p: &Process, n: u64, [a, b, c, d, e]: [u64; 5]) -> Result<u64, Error> {
    match n {
        call::WRITE => write(p, a, b, c),
        call::SLEEP => {
            sched::sleep_us(a);
            Ok(0)
        }
        call::CLOCK => Ok(time::micros()),
        call::MAP => p.map(a),
        call::CLOSE => {
            let h = p.handles.lock().remove(handle(a)?)?;
            drop(h); // after the table is unlocked
            Ok(0)
        }
        call::DUP => {
            let mut t = p.handles.lock();
            let mut copy = t.get(handle(a)?, right::SHARE)?.clone();
            copy.rights &= b as u32;
            // The table is not full, or `insert` would have to drop the copy
            // while the lock is held.
            if !t.has_room(1) {
                drop(t);
                return Err(Error::Limit);
            }
            t.insert(copy).map(u64::from)
        }
        call::SPAWN => spawn(p, a, b),
        call::WAIT => find_process(p, a, right::WAIT)?.wait(deadline(b)),
        call::KILL => {
            find_process(p, a, right::KILL)?.kill();
            Ok(0)
        }
        call::CHANNEL => channel(p, a),
        call::SEND => send(p, a, b, c, d),
        call::RECV => recv(p, a, b, c, d, e),
        _ => Err(Error::BadCall),
    }
}

fn handle(v: u64) -> Result<u32, Error> {
    u32::try_from(v).map_err(|_| Error::BadHandle)
}

fn deadline(timeout: u64) -> u64 {
    time::micros().saturating_add(timeout)
}

/// Copy a bounded buffer in from the process.
fn copy_in(p: &Process, at: u64, len: u64, max: usize) -> Result<Vec<u8>, Error> {
    if len > max as u64 {
        return Err(Error::TooBig);
    }
    let mut v = alloc::vec![0; len as usize];
    p.read(at, &mut v)?;
    Ok(v)
}

fn find_process(p: &Process, h: u64, need: u32) -> Result<Arc<Process>, Error> {
    match &p.handles.lock().get(handle(h)?, need)?.object {
        Object::Process(q) => Ok(q.clone()),
        _ => Err(Error::BadHandle),
    }
}

fn find_channel(p: &Process, h: u64, need: u32) -> Result<Arc<Endpoint>, Error> {
    match &p.handles.lock().get(handle(h)?, need)?.object {
        Object::Channel(e) => Ok(e.clone()),
        _ => Err(Error::BadHandle),
    }
}

fn write(p: &Process, h: u64, at: u64, len: u64) -> Result<u64, Error> {
    if !matches!(p.handles.lock().get(handle(h)?, right::WRITE)?.object, Object::Console) {
        return Err(Error::BadHandle);
    }
    let mut data = copy_in(p, at, len, MAX_WRITE)?;
    // Printable text only, one line at a time and always labelled, so a program
    // cannot pass its output off as the kernel's.
    for b in data.iter_mut() {
        if !(b' '..=b'~').contains(b) && *b != b'\n' {
            *b = b'?';
        }
    }
    let text = core::str::from_utf8(&data).unwrap_or("?");
    for line in text.lines() {
        crate::log!("[{}] {}", p.name, line);
    }
    Ok(len)
}

fn spawn(p: &Process, spawner: u64, at: u64) -> Result<u64, Error> {
    if !matches!(p.handles.lock().get(handle(spawner)?, right::SPAWN)?.object, Object::Spawner) {
        return Err(Error::BadHandle);
    }
    let raw = copy_in(p, at, size_of::<SpawnArgs>() as u64, size_of::<SpawnArgs>())?;
    // Plain integers, so any bytes are valid.
    let args: SpawnArgs = unsafe { core::ptr::read_unaligned(raw.as_ptr() as *const _) };

    let name = String::from_utf8(copy_in(p, args.name, args.name_len, MAX_NAME)?)
        .map_err(|_| Error::NotFound)?;
    let arg = copy_in(p, args.arg, args.arg_len, MAX_ARG)?;
    if args.handle_count > MAX_HANDLES as u64 {
        return Err(Error::Limit);
    }
    let list = copy_in(p, args.handles, args.handle_count * 4, MAX_HANDLES * 4)?;

    let mut given = Vec::with_capacity(args.handle_count as usize);
    for h in list.chunks_exact(4) {
        let h = u32::from_le_bytes([h[0], h[1], h[2], h[3]]);
        let copy = p.handles.lock().get(h, right::SHARE).cloned();
        given.push(copy?);
    }
    // Before starting anything, so a full table cannot orphan the child.
    if !p.handles.lock().has_room(1) {
        return Err(Error::Limit);
    }
    let child = process::spawn(&name, &arg, given, Some(p))?;
    p.handles.lock().insert(Handle::new(Object::Process(child))).map(u64::from)
}

fn channel(p: &Process, out: u64) -> Result<u64, Error> {
    if !p.handles.lock().has_room(2) {
        return Err(Error::Limit);
    }
    // Make sure the answer can be delivered before creating anything.
    p.write(out, &[0; 8])?;
    let (a, b) = object::channel(&p.channels)?;
    let (a, b) = {
        let mut t = p.handles.lock();
        (t.insert(a)?, t.insert(b)?)
    };
    let mut both = [0u8; 8];
    both[..4].copy_from_slice(&a.to_le_bytes());
    both[4..].copy_from_slice(&b.to_le_bytes());
    p.write(out, &both)?;
    Ok(0)
}

fn send(p: &Process, h: u64, at: u64, len: u64, moved: u64) -> Result<u64, Error> {
    let end = find_channel(p, h, right::WRITE)?;
    let data = copy_in(p, at, len, MAX_MESSAGE)?;
    let moved = moved as u32;
    let handle = if moved == NO_HANDLE {
        None
    } else {
        let mut t = p.handles.lock();
        t.get(moved, right::SHARE)?;
        Some(t.remove(moved)?)
    };
    match end.send(Message { data, handle }) {
        Ok(()) => Ok(0),
        Err((e, message)) => {
            if let Some(h) = message.handle {
                // A process has one thread, so its slot is still empty.
                p.handles.lock().restore(moved, h);
            }
            Err(e)
        }
    }
}

fn recv(p: &Process, h: u64, at: u64, cap: u64, out_handle: u64, timeout: u64) -> Result<u64, Error> {
    let end = find_channel(p, h, right::READ)?;
    let m = end.recv(deadline(timeout), |m| {
        if m.data.len() as u64 > cap {
            return Err(Error::TooBig);
        }
        if m.handle.is_some() && !p.handles.lock().has_room(1) {
            return Err(Error::Limit);
        }
        // Prove the buffers are writable while the message can still stay put.
        p.write(at, &m.data)?;
        p.write(out_handle, &NO_HANDLE.to_le_bytes())
    })?;
    let len = m.data.len() as u64;
    if let Some(handle) = m.handle {
        let n = p.handles.lock().insert(handle)?;
        p.write(out_handle, &n.to_le_bytes())?;
    }
    Ok(len)
}
