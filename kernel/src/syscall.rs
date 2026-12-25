//! System calls. Everything that arrives here is untrusted.

use crate::io::wrmsr;
use crate::object::{self, Endpoint, Handle, Message, Object};
use crate::process::{self, Process};
use crate::{bridge, clip, desktop, files, gdt, mem, sched, settings, time, window};
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::arch::naked_asm;
use core::sync::atomic::AtomicU64;
use vos_abi::ui::{Item, WindowArgs, MAX_ITEMS, MAX_TEXT, MAX_TITLE};
use vos_abi::{
    call, mode, right, setting, Entry, Error, SpawnArgs, Stat, MAX_ARG, MAX_CLIP, MAX_HANDLES, MAX_IO,
    MAX_MESSAGE, MAX_NOTICE, MAX_PATH, NO_HANDLE, STATUS_KILLED, SystemInfo,
};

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
        call::OPEN => open(p, a, b, c, d),
        call::READ => read(p, a, b, c, d),
        call::WRITE_AT => write_at(p, a, b, c, d),
        call::TRUNCATE => {
            let (id, now) = (find_file(p, a, right::WRITE)?, time::wall());
            files::with(|fs| fs.truncate(id, b, now)).map(|_| 0)
        }
        call::STAT => {
            let id = match p.handles.lock().get(handle(a)?, right::READ)?.object {
                Object::File(id) | Object::Folder(id) => id,
                _ => return Err(Error::BadHandle),
            };
            let s = files::with(|fs| fs.stat(id))?;
            p.write(b, bytes_of(&stat(s))).map(|_| 0)
        }
        call::NEXT => next(p, a, b),
        call::SPACE => {
            find_folder(p, a, right::READ)?;
            let (free, all) = files::with(|fs| Ok(fs.space()))?;
            p.write(b, bytes_of(&[all, free])).map(|_| 0)
        }
        call::REMOVE => {
            let folder = find_folder(p, a, right::WRITE)?;
            let path = path(p, b, c)?;
            files::with(|fs| fs.remove(folder, &path, time::wall())).map(|_| 0)
        }
        call::RENAME => {
            let folder = find_folder(p, a, right::WRITE)?;
            let (old, new) = (path(p, b, c)?, path(p, d, e)?);
            files::with(|fs| fs.rename(folder, &old, &new, time::wall())).map(|_| 0)
        }
        call::SYNC => {
            // Any file or folder will do: it shows the caller deals in files.
            match p.handles.lock().get(handle(a)?, 0)?.object {
                Object::File(_) | Object::Folder(_) => {}
                _ => return Err(Error::BadHandle),
            }
            files::with(|fs| fs.commit()).map(|_| 0)
        }
        call::TIME => Ok(time::wall()),
        call::WINDOW => {
            find_desktop(p, a)?;
            let raw = copy_in(p, b, size_of::<WindowArgs>() as u64, size_of::<WindowArgs>())?;
            // Plain integers, so any bytes are valid.
            let args: WindowArgs = unsafe { core::ptr::read_unaligned(raw.as_ptr() as *const _) };
            let title = copy_in(p, args.title, args.title_len, MAX_TITLE)?;
            if !p.handles.lock().has_room(1) {
                return Err(Error::Limit);
            }
            let w = window::open(&process::current(), title, (args.w, args.h))?;
            p.handles.lock().insert(Handle::new(Object::Window(w))).map(u64::from)
        }
        call::DRAW => {
            let w = find_window(p, a, right::WRITE)?;
            let items = copy_in(p, b, c.saturating_mul(size_of::<Item>() as u64), MAX_ITEMS * size_of::<Item>())?;
            let text = copy_in(p, d, e, MAX_TEXT)?;
            // Plain integers again.
            let items = items
                .chunks_exact(size_of::<Item>())
                .map(|i| unsafe { core::ptr::read_unaligned(i.as_ptr() as *const Item) })
                .collect();
            w.draw(items, text).map(|_| 0)
        }
        call::EVENT => {
            let event = find_window(p, a, right::READ)?.next_event(deadline(c))?;
            p.write(b, bytes_of(&event)).map(|_| 0)
        }
        call::TITLE => {
            let title = copy_in(p, b, c, MAX_TITLE)?;
            find_window(p, a, right::WRITE)?.set_title(title);
            Ok(0)
        }
        call::PROCESSES => {
            find_system(p, a, right::READ)?;
            let list = process::list();
            let n = list.len().min(c as usize);
            for (i, info) in list[..n].iter().enumerate() {
                let at = b.checked_add((i * size_of_val(info)) as u64).ok_or(Error::BadAddress)?;
                p.write(at, bytes_of(info))?;
            }
            Ok(n as u64)
        }
        call::SYSTEM => {
            find_system(p, a, right::READ)?;
            let (idle, time) = sched::load();
            let (free, total) = mem::frame::stats();
            let (disk_free, disk) = files::with(|fs| Ok(fs.space()))?;
            let info = SystemInfo {
                time,
                idle,
                memory: total as u64 * mem::PAGE,
                memory_free: free as u64 * mem::PAGE,
                disk,
                disk_free,
                lasting: files::lasting() as u64,
            };
            p.write(b, bytes_of(&info)).map(|_| 0)
        }
        call::END => {
            find_system(p, a, right::KILL)?;
            process::end(b).map(|_| 0)
        }
        call::LAUNCH => {
            find_desktop(p, a)?;
            let name = copy_in(p, b, c, MAX_NAME)?;
            desktop::request(&name, copy_in(p, d, e, MAX_ARG)?).map(|_| 0)
        }
        call::SETTINGS => {
            if !matches!(p.handles.lock().get(handle(a)?, 0)?.object, Object::Desktop | Object::System | Object::Settings) {
                return Err(Error::BadHandle);
            }
            let all = settings::all();
            p.write(b, bytes_of(&all)).map(|_| all.len() as u64)
        }
        call::SET => {
            if !matches!(p.handles.lock().get(handle(a)?, right::WRITE)?.object, Object::Settings) {
                return Err(Error::BadHandle);
            }
            let value = i32::try_from(c as i64).map_err(|_| Error::BadArgument)?;
            settings::set(b.min(setting::COUNT as u64) as usize, value).map(|_| 0)
        }
        call::COPY => {
            find_desktop(p, a)?;
            clip::copy(p.id, copy_in(p, b, c, MAX_CLIP)?).map(|_| 0)
        }
        call::PASTE => {
            find_desktop(p, a)?;
            let text = clip::paste(p.id)?;
            if text.len() as u64 > c {
                return Err(Error::TooBig);
            }
            p.write(b, &text).map(|_| text.len() as u64)
        }
        call::NOTIFY => {
            find_desktop(p, a)?;
            desktop::notice(&p.name, copy_in(p, b, c, MAX_NOTICE)?).map(|_| 0)
        }
        call::PRIORITY => {
            find_system(p, a, right::KILL)?;
            process::choose_low(b, c != 0).map(|_| 0)
        }
        _ => Err(Error::BadCall),
    }
}

fn find_desktop(p: &Process, h: u64) -> Result<(), Error> {
    match p.handles.lock().get(handle(h)?, right::WRITE)?.object {
        Object::Desktop => Ok(()),
        _ => Err(Error::BadHandle),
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

fn find_system(p: &Process, h: u64, need: u32) -> Result<(), Error> {
    match p.handles.lock().get(handle(h)?, need)?.object {
        Object::System => Ok(()),
        _ => Err(Error::BadHandle),
    }
}

fn find_channel(p: &Process, h: u64, need: u32) -> Result<Arc<Endpoint>, Error> {
    match &p.handles.lock().get(handle(h)?, need)?.object {
        Object::Channel(e) => Ok(e.clone()),
        _ => Err(Error::BadHandle),
    }
}

fn find_window(p: &Process, h: u64, need: u32) -> Result<Arc<window::Owner>, Error> {
    match &p.handles.lock().get(handle(h)?, need)?.object {
        Object::Window(w) => Ok(w.clone()),
        _ => Err(Error::BadHandle),
    }
}

fn write(p: &Process, h: u64, at: u64, len: u64) -> Result<u64, Error> {
    let bridge = match p.handles.lock().get(handle(h)?, right::WRITE)?.object {
        Object::Console => false,
        Object::Bridge => true,
        _ => return Err(Error::BadHandle),
    };
    let mut data = copy_in(p, at, len, MAX_WRITE)?;
    if bridge {
        // The user may have forbidden it, whatever the service thinks.
        if !settings::on(setting::MODEL) {
            return Err(Error::Denied);
        }
        bridge::write(&data);
        return Ok(len);
    }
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

// --- files ------------------------------------------------------------------

fn find_file(p: &Process, h: u64, need: u32) -> Result<vos_fs::Id, Error> {
    match p.handles.lock().get(handle(h)?, need)?.object {
        Object::File(id) => Ok(id),
        _ => Err(Error::BadHandle),
    }
}

fn find_folder(p: &Process, h: u64, need: u32) -> Result<vos_fs::Id, Error> {
    match p.handles.lock().get(handle(h)?, need)?.object {
        Object::Folder(id) => Ok(id),
        _ => Err(Error::BadHandle),
    }
}

fn path(p: &Process, at: u64, len: u64) -> Result<String, Error> {
    String::from_utf8(copy_in(p, at, len, MAX_PATH)?).map_err(|_| Error::BadName)
}

/// The bytes of one of the plain structures shared with programs, none of which
/// has padding.
fn bytes_of<T: Copy>(v: &T) -> &[u8] {
    unsafe { core::slice::from_raw_parts(v as *const T as *const u8, size_of::<T>()) }
}

fn stat(s: vos_fs::Stat) -> Stat {
    Stat { size: s.size, changed: s.changed, folder: s.folder as u32, version: s.version as u32 }
}

fn open(p: &Process, h: u64, at: u64, len: u64, how: u64) -> Result<u64, Error> {
    let need = match how {
        mode::EXISTING => 0,
        mode::CREATE | mode::NEW_FOLDER => right::WRITE,
        _ => return Err(Error::BadArgument),
    };
    let folder = find_folder(p, h, need)?;
    let rights = p.handles.lock().get(handle(h)?, 0)?.rights;
    let path = path(p, at, len)?;
    // Before creating anything there would be no way to reach.
    if !p.handles.lock().has_room(1) {
        return Err(Error::Limit);
    }
    let s = files::with(|fs| {
        let found = if how == mode::NEW_FOLDER {
            fs.create(folder, &path, true, time::wall())?
        } else {
            match fs.find(folder, &path) {
                Err(vos_fs::Error::NotFound) if how == mode::CREATE => {
                    fs.create(folder, &path, false, time::wall())?
                }
                other => other?,
            }
        };
        fs.stat(found)
    })?;
    let object = if s.folder { Object::Folder(s.id) } else { Object::File(s.id) };
    let mut new = Handle::new(object);
    new.rights &= rights;
    p.handles.lock().insert(new).map(u64::from)
}

fn read(p: &Process, h: u64, at: u64, len: u64, offset: u64) -> Result<u64, Error> {
    if matches!(p.handles.lock().get(handle(h)?, right::READ)?.object, Object::Bridge) {
        let mut data = [0; 512];
        let n = bridge::read(&mut data[..len.min(512) as usize]);
        p.write(at, &data[..n])?;
        return Ok(n as u64);
    }
    let id = find_file(p, h, right::READ)?;
    // Only as much as there is, so a small read does not cost a large buffer.
    let size = files::with(|fs| fs.stat(id))?.size;
    let len = len.min(MAX_IO as u64).min(size.saturating_sub(offset));
    let mut data = alloc::vec![0; len as usize];
    let n = files::with(|fs| fs.read(id, offset, &mut data))?;
    p.write(at, &data[..n])?;
    Ok(n as u64)
}

fn write_at(p: &Process, h: u64, at: u64, len: u64, offset: u64) -> Result<u64, Error> {
    let id = find_file(p, h, right::WRITE)?;
    let data = copy_in(p, at, len, MAX_IO)?;
    files::with(|fs| fs.write(id, offset, &data, time::wall()))?;
    Ok(len)
}

fn next(p: &Process, h: u64, at: u64) -> Result<u64, Error> {
    let folder = find_folder(p, h, right::READ)?;
    let raw = copy_in(p, at, size_of::<Entry>() as u64, size_of::<Entry>())?;
    // Plain integers, so any bytes are valid.
    let mut entry: Entry = unsafe { core::ptr::read_unaligned(raw.as_ptr() as *const _) };
    let after = entry.name.get(..entry.name_len as usize).ok_or(Error::BadArgument)?;
    let after = String::from(core::str::from_utf8(after).map_err(|_| Error::BadArgument)?);
    let found = files::with(|fs| {
        Ok(fs.next(folder, &after)?.map(|(name, s)| (String::from(name), s)))
    })?;
    let Some((name, s)) = found else { return Ok(0) };
    entry = Entry { stat: stat(s), name_len: name.len() as u32, name: [0; vos_abi::MAX_NAME] };
    entry.name[..name.len()].copy_from_slice(name.as_bytes());
    p.write(at, bytes_of(&entry))?;
    Ok(1)
}
