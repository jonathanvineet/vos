//! Threads and the scheduler.
//!
//! Preemptive, priority first, round robin between equals. A thread that is
//! ready but not chosen gains priority the longer it waits, so nothing starves
//! however busy the machine is. Priorities are plain data: they are the knob
//! the AI service turns, and the scheduler never waits for anyone to turn it.

use crate::sync::{Lock, Masked};
use crate::mem::paging;
use crate::process::Process;
use crate::{gdt, mem, syscall, time};
use alloc::boxed::Box;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::arch::{asm, naked_asm};
use core::sync::atomic::Ordering;

const STACK: u64 = 64 * 1024;
/// Timer ticks a thread may run before an equal gets a turn: 20 ms.
const SLICE: u32 = 5;
/// Ticks of waiting that are worth one level of priority: 48 ms.
const AGING: u64 = 12;

/// Levels of priority a thread gets for having waited for a device. Without
/// this, every block read beside a busy program would cost a whole time slice.
/// Less than the distance between NORMAL and HIGH.
const PROMPT: u64 = 4;

/// Higher runs first.
pub type Priority = u8;
pub const LOW: Priority = 4;
pub const NORMAL: Priority = 12;
pub const HIGH: Priority = 20;
/// Reserved for the idle thread, which only runs when nothing else can.
const IDLE: Priority = 0;

/// Slot in the low half, generation in the high half, so the id of a finished
/// thread never refers to a newer one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tid(u64);

impl Tid {
    fn slot(self) -> usize {
        self.0 as u32 as usize
    }
}

#[derive(Clone, Copy, PartialEq)]
enum State {
    Ready,
    Running,
    /// Until `time::micros` reaches this.
    Sleeping(u64),
    /// Until unparked, or `time::micros` reaches this.
    Parked(u64),
    Dead,
}

/// The SSE and x87 registers of a user thread. The kernel itself uses none, so
/// they only need saving when switching between threads.
#[repr(C, align(16))]
struct Fpu([u8; 512]);

impl Fpu {
    /// The state a program expects to start with.
    fn new() -> Box<Fpu> {
        let mut f = Box::new(Fpu([0; 512]));
        f.0[0..2].copy_from_slice(&0x037fu16.to_le_bytes()); // x87 control
        f.0[24..28].copy_from_slice(&0x1f80u32.to_le_bytes()); // MXCSR
        f
    }
}

struct Thread {
    id: Tid,
    state: State,
    priority: Priority,
    /// Saved stack pointer while not running.
    rsp: u64,
    /// Top of the stack, or 0 for the boot thread, whose stack is not pooled.
    stack: u64,
    ready_since: u64,
    slice: u32,
    /// An `unpark` that arrived before the matching `park`.
    token: bool,
    joiner: Option<Tid>,
    /// Top-level page table to run on.
    root: u64,
    /// Both present only for threads of a process.
    fpu: Option<Box<Fpu>>,
    process: Option<Arc<Process>>,
}

struct Sched {
    threads: Vec<Option<Box<Thread>>>,
    current: usize,
    generation: u64,
    free_stacks: Vec<u64>,
    /// Microseconds with nothing to do.
    idle: u64,
    /// When the current thread got the CPU, and the time the kernel's own
    /// threads have used, in microseconds.
    since: u64,
    kernel: u64,
    running: bool,
}

static SCHED: Lock<Sched> = Lock::new(Sched {
    threads: Vec::new(),
    current: 0,
    generation: 0,
    free_stacks: Vec::new(),
    idle: 0,
    since: 0,
    kernel: 0,
    running: false,
});

impl Sched {
    fn get(&mut self, id: Tid) -> Option<&mut Thread> {
        self.threads.get_mut(id.slot())?.as_deref_mut().filter(|t| t.id == id)
    }

    fn current(&mut self) -> &mut Thread {
        let i = self.current;
        self.threads[i].as_deref_mut().expect("no current thread")
    }

    fn make_ready(t: &mut Thread) {
        t.state = State::Ready;
        t.ready_since = time::ticks();
    }

    /// The ready thread that should run next, and its aged priority.
    fn best(&self) -> Option<(usize, u64)> {
        let now = time::ticks();
        self.threads
            .iter()
            .enumerate()
            .filter_map(|(i, t)| {
                let t = t.as_deref()?;
                if t.state != State::Ready {
                    return None;
                }
                let waited = now - t.ready_since;
                let level = if t.priority == IDLE { 0 } else { t.priority as u64 + waited / AGING };
                Some((i, level, waited))
            })
            .max_by_key(|&(_, level, waited)| (level, waited))
            .map(|(i, level, _)| (i, level))
    }

    fn insert(
        &mut self,
        stack: u64,
        rsp: u64,
        priority: Priority,
        state: State,
        user: Option<(Arc<Process>, u64)>,
    ) -> Tid {
        let slot = match self.threads.iter().position(|t| t.is_none()) {
            Some(i) => i,
            None => {
                self.threads.push(None);
                self.threads.len() - 1
            }
        };
        self.generation += 1;
        let (process, root) = match user {
            Some((p, root)) => (Some(p), root),
            None => (None, paging::kernel_root()),
        };
        let id = Tid(self.generation << 32 | slot as u64);
        self.threads[slot] = Some(Box::new(Thread {
            id,
            state,
            priority,
            rsp,
            stack,
            ready_since: time::ticks(),
            slice: SLICE,
            token: false,
            joiner: None,
            root,
            fpu: process.is_some().then(Fpu::new),
            process,
        }));
        id
    }

    /// Collect finished threads. Never the current one: it is still on its
    /// stack. The caller drops them once the lock is released.
    fn reap(&mut self) -> Vec<Box<Thread>> {
        let mut dead_threads = Vec::new();
        for i in 0..self.threads.len() {
            let dead = matches!(&self.threads[i], Some(t) if t.state == State::Dead);
            if dead && i != self.current {
                let t = self.threads[i].take().unwrap();
                self.free_stacks.push(t.stack);
                dead_threads.push(t);
            }
        }
        dead_threads
    }
}

/// Save the callee-saved registers on this stack, publish it through `save`,
/// and continue on `next`. Everything else is caller-saved, so already safe.
#[unsafe(naked)]
unsafe extern "C" fn switch(save: *mut u64, next: u64) {
    naked_asm!(
        "push rbp", "push rbx", "push r12", "push r13", "push r14", "push r15",
        "mov [rdi], rsp",
        "mov rsp, rsi",
        "pop r15", "pop r14", "pop r13", "pop r12", "pop rbx", "pop rbp",
        "ret",
    )
}

/// First thing a new thread runs: rbx is its function and r12 the argument.
#[unsafe(naked)]
unsafe extern "C" fn enter() {
    naked_asm!(
        "sti",
        "mov rdi, r12",
        "call rbx",
        "call {exit}",
        "ud2",
        exit = sym exit,
    )
}

/// Turn the running code into the first thread and start preemption.
pub fn init(priority: Priority) {
    {
        let mut s = SCHED.lock();
        let id = s.insert(0, 0, priority, State::Running, None);
        s.current = id.slot();
    }
    spawn(IDLE, idle, 0);
    SCHED.lock().running = true;
}

extern "C" fn idle(_: usize) {
    loop {
        unsafe { core::arch::asm!("hlt", options(nomem, nostack)) };
    }
}

/// Start a thread. It ends when `f` returns.
pub fn spawn(priority: Priority, f: extern "C" fn(usize), arg: usize) -> Tid {
    start(priority, f, arg, None)
}

/// Start a thread for a process, on the address space under `root`.
pub fn spawn_user(
    priority: Priority,
    f: extern "C" fn(usize),
    process: Arc<Process>,
    root: u64,
) -> Tid {
    start(priority, f, 0, Some((process, root)))
}

fn start(
    priority: Priority,
    f: extern "C" fn(usize),
    arg: usize,
    user: Option<(Arc<Process>, u64)>,
) -> Tid {
    let (finished, recycled) = {
        let mut s = SCHED.lock();
        (s.reap(), s.free_stacks.pop())
    };
    drop(finished);
    let stack = recycled.unwrap_or_else(|| mem::alloc_stack(STACK));
    // What `switch` pops: r15 r14 r13 r12 rbx rbp, then the return address.
    let frame = [0, 0, 0, arg as u64, f as usize as u64, 0, enter as *const () as u64];
    let rsp = stack - size_of_val(&frame) as u64;
    unsafe { (rsp as *mut [u64; 7]).write(frame) };
    SCHED.lock().insert(stack, rsp, priority, State::Ready, user)
}

/// Free finished threads now instead of when the next one starts, so that memory
/// use can be compared.
#[cfg(feature = "user-suite")]
pub fn tidy() {
    let finished = SCHED.lock().reap();
    drop(finished);
}

/// Give the CPU to the best ready thread, if there is one. The caller has
/// already set the current thread's new state.
fn reschedule() {
    let _masked = Masked::new();
    let (save, next) = {
        let mut s = SCHED.lock();
        if s.current().state == State::Running {
            Sched::make_ready(s.current());
        }
        let (i, _) = s.best().expect("nothing to run, not even idle");
        let old = s.current;
        s.current = i;
        let t = s.current();
        t.state = State::Running;
        t.slice = SLICE;
        if i == old {
            return;
        }
        let next = t.rsp;
        gdt::set_kernel_stack(t.stack);
        syscall::KERNEL_RSP.store(t.stack, Ordering::Relaxed);
        let (root, load) = (t.root, t.fpu.as_deref().map(|f| f as *const Fpu));
        let now = time::micros();
        let used = now - core::mem::replace(&mut s.since, now);
        let s = &mut *s;
        let was = s.threads[old].as_deref_mut().unwrap();
        match &was.process {
            Some(p) => drop(p.cpu.fetch_add(used, Ordering::Relaxed)),
            None if was.priority != IDLE => s.kernel += used,
            None => s.idle += used,
        }
        unsafe {
            // Interrupts are masked and the kernel uses none of these registers,
            // so this can happen before the stacks change over.
            if let Some(f) = was.fpu.as_deref_mut() {
                asm!("fxsave64 [{}]", in(reg) f, options(nostack));
            }
            if let Some(f) = load {
                asm!("fxrstor64 [{}]", in(reg) f, options(nostack));
                // Programs have no use for these, but can set them, and must
                // not find each other's values there.
                asm!(
                    "mov ds, {z:x}", "mov es, {z:x}", "mov fs, {z:x}", "mov gs, {z:x}",
                    z = in(reg) 0u32,
                    options(nostack, preserves_flags),
                );
            }
            if root != was.root {
                paging::activate(root);
            }
        }
        let save: *mut u64 = &mut was.rsp;
        (save, next)
    };
    // The lock is free but interrupts stay masked across the switch. `save`
    // stays valid: threads are boxed, and only a dead one is ever freed.
    unsafe { switch(save, next) };
}

/// Called on every timer tick, after the interrupt has been acknowledged.
pub fn tick() {
    let switch_now = {
        let mut s = SCHED.lock();
        if !s.running {
            return;
        }
        let now = time::micros();
        for t in s.threads.iter_mut().flatten() {
            if matches!(t.state, State::Sleeping(until) | State::Parked(until) if until <= now) {
                Sched::make_ready(t);
            }
        }
        let best = s.best();
        let cur = s.current();
        cur.slice = cur.slice.saturating_sub(1);
        let go = match best {
            Some((_, level)) => {
                let mine = cur.priority as u64;
                level > mine || (level == mine && cur.slice == 0)
            }
            None => false,
        };
        go
    };
    if switch_now {
        reschedule();
    }
}

/// Microseconds so far with nothing to do, and all of them. Counting timer ticks
/// instead would miss whatever wakes with a tick and is done before the next.
pub fn load() -> (u64, u64) {
    let mut s = SCHED.lock();
    let now = time::micros();
    let since = s.since;
    let idling = if s.current().priority == IDLE { now - since } else { 0 };
    (s.idle + idling, now)
}

/// Microseconds the kernel's own threads have run for.
pub fn kernel_time() -> u64 {
    SCHED.lock().kernel
}

/// Change how urgent a thread is.
pub fn set_priority(id: Tid, priority: Priority) {
    if let Some(t) = SCHED.lock().get(id) {
        t.priority = priority;
    }
}

/// Whether a thread wants the CPU, as opposed to waiting for something.
pub fn busy(id: Tid) -> bool {
    SCHED.lock().get(id).is_some_and(|t| matches!(t.state, State::Ready | State::Running))
}

/// Called after a device interrupt: run what it woke, if that is more urgent.
/// Otherwise it would wait for the next tick, even on an idle machine.
pub fn woke() {
    let better = {
        let mut s = SCHED.lock();
        if !s.running {
            return;
        }
        let best = s.best();
        let mine = s.current().priority as u64;
        best.is_some_and(|(_, level)| level > mine)
    };
    if better {
        reschedule();
    }
}

pub fn sleep_ms(ms: u64) {
    sleep_us(ms * 1000);
}

/// Sleep for at least `us`. Can end early if `interrupt` is called.
pub fn sleep_us(us: u64) {
    let until = time::micros().saturating_add(us);
    let _masked = Masked::new();
    // A stop request that arrived just before this would otherwise be slept
    // through. One that arrives later finds us asleep and wakes us.
    if crate::process::stopping() {
        return;
    }
    SCHED.lock().current().state = State::Sleeping(until);
    reschedule();
}

pub fn current() -> Tid {
    SCHED.lock().current().id
}

/// Wait until someone calls `unpark`. Returns at once if they already have.
pub fn park() {
    park_until(u64::MAX);
}

/// Like `park`, but also returns once `time::micros` reaches `deadline`.
pub fn park_until(deadline: u64) {
    let _masked = Masked::new();
    {
        let mut s = SCHED.lock();
        let t = s.current();
        if core::mem::take(&mut t.token) {
            return;
        }
        t.state = State::Parked(deadline);
    }
    reschedule();
}

/// Wake a parked thread, or let its next `park` return at once. Safe to call
/// from an interrupt handler.
pub fn unpark(id: Tid) {
    let mut s = SCHED.lock();
    if let Some(t) = s.get(id) {
        if let State::Parked(_) = t.state {
            Sched::make_ready(t);
        } else {
            t.token = true;
        }
    }
}

/// Like `unpark`, for a thread that has something brief to do: it goes ahead of
/// others of its priority, once.
pub fn unpark_soon(id: Tid) {
    let mut s = SCHED.lock();
    if let Some(t) = s.get(id) {
        if let State::Parked(_) = t.state {
            Sched::make_ready(t);
            t.ready_since = t.ready_since.saturating_sub(PROMPT * AGING);
        } else {
            t.token = true;
        }
    }
}

/// Wake a thread out of any kind of wait, so it can notice it should stop.
pub fn interrupt(id: Tid) {
    let mut s = SCHED.lock();
    if let Some(t) = s.get(id) {
        t.token = true;
        if let State::Parked(_) | State::Sleeping(_) = t.state {
            Sched::make_ready(t);
        }
    }
}

/// The process the running thread belongs to.
pub fn process() -> Option<Arc<Process>> {
    let mut s = SCHED.lock();
    if s.threads.is_empty() {
        return None;
    }
    s.current().process.clone()
}

/// Move the current thread onto the kernel's own page tables, so that its
/// process's can be freed.
pub fn leave_user_space() {
    let root = paging::kernel_root();
    let mut s = SCHED.lock();
    s.current().root = root;
    unsafe { paging::activate(root) };
}

/// End the current thread.
pub extern "C" fn exit() -> ! {
    let _masked = Masked::new();
    let joiner = {
        let mut s = SCHED.lock();
        let t = s.current();
        t.state = State::Dead;
        t.joiner.take()
    };
    if let Some(id) = joiner {
        unpark(id);
    }
    reschedule();
    unreachable!("a dead thread ran");
}

/// Wait for a thread to finish. Only one thread may wait for each.
pub fn join(id: Tid) {
    let me = current();
    loop {
        {
            let mut s = SCHED.lock();
            match s.get(id) {
                Some(t) if t.state != State::Dead => t.joiner = Some(me),
                _ => return,
            }
        }
        park();
    }
}

// --- self-test --------------------------------------------------------------

/// Prove the properties the rest of the system relies on. Returns the first
/// one that does not hold.
pub fn self_test() -> Result<(), &'static str> {
    use core::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

    static STOP: AtomicBool = AtomicBool::new(false);
    static COUNT: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];
    static PING: AtomicU64 = AtomicU64::new(0);

    extern "C" fn spin(i: usize) {
        while !STOP.load(Relaxed) {
            COUNT[i].fetch_add(1, Relaxed);
        }
    }
    extern "C" fn pong(main: usize) {
        for _ in 0..500 {
            park();
            PING.fetch_add(1, Relaxed);
            unpark(Tid(main as u64));
        }
    }
    extern "C" fn nothing(_: usize) {}

    // Two loops that never yield, and one below them that must not starve.
    let spinners = [spawn(NORMAL, spin, 0), spawn(NORMAL, spin, 1), spawn(LOW, spin, 2)];
    let mut late = 0;
    // Threads are promoted after a number of ticks, and an emulator on a busy
    // computer loses some. So go on until there have been enough.
    let (begin, enough) = (time::micros(), time::ticks() + 150);
    let mut rounds = 0;
    while rounds < 60 || time::ticks() < enough && time::micros() - begin < 10_000_000 {
        rounds += 1;
        let due = time::micros() + 10_000;
        sleep_ms(10);
        late = late.max(time::micros().saturating_sub(due));
    }
    STOP.store(true, Relaxed);
    for t in spinners {
        join(t);
    }
    let [a, b, low] = [0, 1, 2].map(|i| COUNT[i].load(Relaxed));
    if a == 0 || b == 0 {
        return Err("no preemption");
    }
    if a.max(b) > a.min(b) * 4 {
        return Err("equals not sharing");
    }
    if low == 0 {
        return Err("starvation");
    }
    if late > 100_000 {
        return Err("urgent thread woke late");
    }

    let t = spawn(NORMAL, pong, current().0 as usize);
    for _ in 0..500 {
        unpark(t);
        park();
    }
    join(t);
    if PING.load(Relaxed) != 500 {
        return Err("lost wakeup");
    }

    // Threads and their stacks are recycled, not leaked.
    join(spawn(NORMAL, nothing, 0));
    join(spawn(NORMAL, nothing, 0));
    let before = (mem::frame::stats().0, mem::heap::stats().0);
    for _ in 0..300 {
        join(spawn(NORMAL, nothing, 0));
    }
    if (mem::frame::stats().0, mem::heap::stats().0) != before {
        return Err("thread leak");
    }
    Ok(())
}
