//! Processes: one address space, one handle table, one thread.

use crate::mem::space::{Space, USER_END};
use crate::mem::PAGE;
use crate::object::{Handle, Table};
use crate::sched::{self, Tid};
use crate::sync::{Lock, Masked};
use crate::{elf, gdt, log, time};
use alloc::string::String;
use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;
use core::arch::naked_asm;
use core::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use vos_abi::{Error, ProcessInfo, MAX_ARG, STATUS_FAULT, STATUS_KILLED};

const MAX_PROCESSES: usize = 64;
/// Of those, how many only the kernel may use, so that programs cannot stop it
/// from starting or restarting what the system needs.
const SYSTEM_SLOTS: usize = 8;
const STACK: u64 = 256 * 1024;
/// Memory a program asks for is handed out upwards from here.
const MAP_BASE: u64 = 0x10_0000_0000;

pub struct Process {
    pub id: u64,
    pub name: String,
    /// Gone once the process has ended.
    space: Lock<Option<Space>>,
    pub handles: Lock<Table>,
    next_map: Lock<u64>,
    entry: u64,
    arg_len: u64,
    handle_count: u64,
    thread: Lock<Option<Tid>>,
    /// Processes this one started. They end when it does, so nothing can be
    /// left running with nobody able to stop it.
    children: Lock<Vec<Arc<Process>>>,
    /// Channels this process created that still exist.
    pub channels: Arc<AtomicUsize>,
    /// Likewise for windows.
    pub windows: Arc<AtomicUsize>,
    /// Of those, the ones that are its own and not its children's.
    pub own_windows: Arc<AtomicUsize>,
    /// Microseconds of CPU used so far. The scheduler adds to it.
    pub cpu: AtomicU64,
    /// It has the LOW priority.
    low: AtomicBool,
    /// The user decided that, so the AI service leaves it alone.
    fixed: AtomicBool,
    stopping: AtomicBool,
    end: Lock<End>,
}

struct End {
    status: Option<u64>,
    waiters: Vec<Tid>,
}

static NEXT_ID: AtomicU64 = AtomicU64::new(1);
static LIVE: AtomicUsize = AtomicUsize::new(0);
/// Every process that has not ended. `LIVE` makes sure there is a free slot.
static ALL: Lock<[Option<Weak<Process>>; MAX_PROCESSES]> = Lock::new([const { None }; MAX_PROCESSES]);
static PROGRAMS: Lock<Vec<(String, &'static [u8])>> = Lock::new(Vec::new());

/// Register the programs that came with the boot image.
pub fn install(programs: Vec<(String, &'static [u8])>) {
    *PROGRAMS.lock() = programs;
}

/// Processes that have not ended.
#[cfg(feature = "user-suite")]
pub fn live() -> usize {
    LIVE.load(Ordering::Relaxed)
}

/// Start a program with copies of `handles`, numbered from 0. `parent` is None
/// for programs the kernel starts itself.
pub fn spawn(
    name: &str,
    arg: &[u8],
    handles: Vec<Handle>,
    parent: Option<&Process>,
) -> Result<Arc<Process>, Error> {
    if arg.len() > MAX_ARG {
        return Err(Error::TooBig);
    }
    let file = PROGRAMS
        .lock()
        .iter()
        .find(|(n, _)| n == name)
        .map(|(_, f)| *f)
        .ok_or(Error::NotFound)?;
    let limit = MAX_PROCESSES - if parent.is_some() { SYSTEM_SLOTS } else { 0 };
    if LIVE.fetch_add(1, Ordering::Relaxed) >= limit {
        LIVE.fetch_sub(1, Ordering::Relaxed);
        return Err(Error::Limit);
    }
    let built = build(name, file, arg, handles, parent);
    if built.is_err() {
        LIVE.fetch_sub(1, Ordering::Relaxed);
    }
    let (p, root) = built?;

    // The parent is the caller, so it cannot be past its own exit yet.
    if let Some(parent) = parent {
        let mut children = parent.children.lock();
        children.retain(|c| !c.ended());
        children.push(p.clone());
    }

    // It must not run, or be stopped, before we know its thread.
    let _masked = Masked::new();
    let t = sched::spawn_user(sched::NORMAL, main, p.clone(), root);
    *p.thread.lock() = Some(t);
    let mut all = ALL.lock();
    if let Some(slot) = all.iter_mut().find(|s| s.is_none()) {
        *slot = Some(Arc::downgrade(&p));
    }
    drop(all);
    Ok(p)
}

/// Every process, oldest first. The caller must not hold a lock when it drops
/// them, because one may have ended meanwhile.
fn all() -> Vec<Arc<Process>> {
    let mut list = Vec::with_capacity(MAX_PROCESSES);
    list.extend(ALL.lock().iter().flatten().filter_map(|p| p.upgrade()));
    list.sort_by_key(|p| p.id);
    list
}

/// What is running, starting with the system itself.
pub fn list() -> Vec<ProcessInfo> {
    let mut system = ProcessInfo {
        cpu: sched::kernel_time(),
        memory: crate::mem::heap::stats().1,
        running: 1,
        system: 1,
        ..Default::default()
    };
    system.set_name("System");
    let mut out = alloc::vec![system];
    for p in all() {
        let thread = *p.thread.lock();
        let mut i = ProcessInfo {
            id: p.id,
            cpu: p.cpu.load(Ordering::Relaxed),
            memory: p.space.lock().as_ref().map_or(0, |s| s.size()),
            running: thread.is_some_and(sched::busy) as u32,
            low: p.low.load(Ordering::Relaxed) as u32,
            windows: p.own_windows.load(Ordering::Relaxed) as u32,
            ..Default::default()
        };
        i.set_name(&p.name);
        out.push(i);
    }
    out
}

pub fn name(id: u64) -> Option<String> {
    all().iter().find(|p| p.id == id).map(|p| p.name.clone())
}

/// Give a process a low or its normal priority. Returns its name if that is a
/// change. This is for the AI service: what the user chose stays.
pub fn set_low(id: u64, low: bool) -> Option<String> {
    let all = all();
    let p = all.iter().find(|p| p.id == id && !p.fixed.load(Ordering::Relaxed))?;
    change_low(p, low)
}

/// The same for the user.
pub fn choose_low(id: u64, low: bool) -> Result<(), Error> {
    if id == 0 {
        return Err(Error::Denied);
    }
    let all = all();
    let p = all.iter().find(|p| p.id == id).ok_or(Error::NotFound)?;
    // Back to normal also means that the service may look after it again.
    p.fixed.store(low, Ordering::Relaxed);
    change_low(p, low);
    Ok(())
}

fn change_low(p: &Process, low: bool) -> Option<String> {
    let thread = (*p.thread.lock())?;
    if p.low.swap(low, Ordering::Relaxed) == low {
        return None;
    }
    sched::set_priority(thread, if low { sched::LOW } else { sched::NORMAL });
    Some(p.name.clone())
}

pub fn reset_priorities() {
    for p in all() {
        set_low(p.id, false);
    }
}

/// Stop the process with this number.
pub fn end(id: u64) -> Result<(), Error> {
    if id == 0 {
        return Err(Error::Denied);
    }
    all().iter().find(|p| p.id == id).map(|p| p.kill()).ok_or(Error::NotFound)
}

fn build(
    name: &str,
    file: &[u8],
    arg: &[u8],
    handles: Vec<Handle>,
    parent: Option<&Process>,
) -> Result<(Arc<Process>, u64), Error> {
    let mut space = Space::new()?;
    let entry = elf::load(file, &mut space)?;
    for page in (USER_END - STACK..USER_END).step_by(PAGE as usize) {
        space.map(page, true, false)?;
    }
    space.write(USER_END - MAX_ARG as u64, arg)?;
    let root = space.root();
    let p = Process {
        id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
        name: String::from(name),
        space: Lock::new(Some(space)),
        handle_count: handles.len() as u64,
        handles: Lock::new(Table::new(handles)),
        next_map: Lock::new(MAP_BASE),
        entry,
        arg_len: arg.len() as u64,
        thread: Lock::new(None),
        children: Lock::new(Vec::new()),
        // Shared with the parent, or starting children would be a way around
        // the limit.
        channels: parent.map_or_else(Default::default, |p| p.channels.clone()),
        windows: parent.map_or_else(Default::default, |p| p.windows.clone()),
        own_windows: Arc::default(),
        cpu: AtomicU64::new(0),
        low: AtomicBool::new(false),
        fixed: AtomicBool::new(false),
        stopping: AtomicBool::new(false),
        end: Lock::new(End { status: None, waiters: Vec::new() }),
    };
    Ok((Arc::new(p), root))
}

/// Kernel side of a new process's thread.
extern "C" fn main(_: usize) {
    let (entry, handles, arg_len) = {
        let p = current();
        (p.entry, p.handle_count, p.arg_len)
    };
    if stopping() {
        exit(STATUS_KILLED);
    }
    let arg = USER_END - MAX_ARG as u64;
    // As if `_start` had been called: 16-byte aligned, less a return address.
    unsafe { enter_user(entry, arg - 8, handles, arg, arg_len) }
}

/// Drop to user mode with nothing of the kernel's left in the registers.
#[unsafe(naked)]
unsafe extern "C" fn enter_user(rip: u64, rsp: u64, handles: u64, arg: u64, len: u64) -> ! {
    naked_asm!(
        "cli",
        "push {data}",
        "push rsi",
        "push 0x202", // interrupts on
        "push {code}",
        "push rdi",
        "mov rdi, rdx",
        "mov rsi, rcx",
        "mov rdx, r8",
        "xor eax, eax", "xor ebx, ebx", "xor ecx, ecx", "xor ebp, ebp",
        "xor r8d, r8d", "xor r9d, r9d", "xor r10d, r10d", "xor r11d, r11d",
        "xor r12d, r12d", "xor r13d, r13d", "xor r14d, r14d", "xor r15d, r15d",
        "iretq",
        data = const gdt::USER_DATA,
        code = const gdt::USER_CODE,
    )
}

/// The process whose thread is running. Only for code that serves one.
pub fn current() -> Arc<Process> {
    sched::process().expect("not in a process")
}

/// True if the running thread belongs to a process that has been told to stop.
/// Anything that waits on behalf of a process must check this.
pub fn stopping() -> bool {
    sched::process().is_some_and(|p| p.stopping.load(Ordering::Relaxed))
}

/// End the current process.
pub fn exit(status: u64) -> ! {
    {
        let p = current();
        // Closing handles can wake others, so not while holding the lock.
        let handles = p.handles.lock().take_all();
        drop(handles);
        let children = core::mem::take(&mut *p.children.lock());
        for c in children {
            c.kill();
        }
        sched::leave_user_space();
        let space = p.space.lock().take();
        drop(space);
        // Here `p` still keeps it alive, so this frees nothing under the lock.
        if let Some(slot) = ALL.lock().iter_mut().find(|s| s.as_ref().is_some_and(|w| w.as_ptr() == Arc::as_ptr(&p))) {
            *slot = None;
        }
        LIVE.fetch_sub(1, Ordering::Relaxed);
        let waiters = {
            let mut end = p.end.lock();
            end.status = Some(status);
            core::mem::take(&mut end.waiters)
        };
        for t in waiters {
            sched::unpark(t);
        }
    }
    sched::exit()
}

/// The CPU caught the current process doing something it may not.
pub fn fault(vector: u64, what: &str, rip: u64, address: Option<u64>) -> ! {
    {
        let p = current();
        match address {
            Some(a) => log!("process {} ({}) stopped: {} at {:#x}, address {:#x}", p.name, p.id, what, rip, a),
            None => log!("process {} ({}) stopped: {} at {:#x}", p.name, p.id, what, rip),
        }
    }
    exit(STATUS_FAULT + vector)
}

impl Process {
    /// How it ended, or None if it has not.
    pub fn status(&self) -> Option<u64> {
        self.end.lock().status
    }

    fn ended(&self) -> bool {
        self.end.lock().status.is_some()
    }

    /// Ask the process to stop. It ends the next time it would run user code.
    pub fn kill(&self) {
        self.stopping.store(true, Ordering::Relaxed);
        if let Some(t) = *self.thread.lock() {
            sched::interrupt(t);
        }
    }

    /// Wait for the process to end, until `deadline`.
    pub fn wait(&self, deadline: u64) -> Result<u64, Error> {
        let me = sched::current();
        loop {
            {
                let mut end = self.end.lock();
                end.waiters.retain(|t| *t != me);
                if let Some(s) = end.status {
                    return Ok(s);
                }
                if stopping() {
                    return Err(Error::Killed);
                }
                if time::micros() >= deadline {
                    return Err(Error::TimedOut);
                }
                end.waiters.push(me);
            }
            sched::park_until(deadline);
        }
    }

    pub fn read(&self, va: u64, out: &mut [u8]) -> Result<(), Error> {
        self.space.lock().as_ref().ok_or(Error::BadAddress)?.read(va, out)
    }

    pub fn write(&self, va: u64, data: &[u8]) -> Result<(), Error> {
        self.space.lock().as_ref().ok_or(Error::BadAddress)?.write(va, data)
    }

    /// Give the process `len` more bytes of zeroed memory.
    pub fn map(&self, len: u64) -> Result<u64, Error> {
        if len == 0 {
            return Err(Error::BadArgument);
        }
        let pages = len.div_ceil(PAGE);
        let base = *self.next_map.lock();
        // Check first, so a refusal does not leave half of it behind.
        if !self.space.lock().as_ref().ok_or(Error::BadAddress)?.has_room(pages as usize) {
            return Err(Error::NoMemory);
        }
        for i in 0..pages {
            // Locked per page: a large request must not hold off interrupts.
            let mut space = self.space.lock();
            let r = space.as_mut().ok_or(Error::BadAddress)?.map(base + i * PAGE, true, false);
            if let Err(e) = r {
                // Memory ran out under us. Never reuse the part we did map.
                *self.next_map.lock() = base + (i + 1) * PAGE;
                return Err(e);
            }
        }
        // An unmapped page between requests catches overruns.
        *self.next_map.lock() = base + (pages + 1) * PAGE;
        Ok(base)
    }
}
