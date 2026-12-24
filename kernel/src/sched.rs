//! Threads and the scheduler.
//!
//! Preemptive, priority first, round robin between equals. A thread that is
//! ready but not chosen gains priority the longer it waits, so nothing starves
//! however busy the machine is. Priorities are plain data: they are the knob
//! the AI service turns, and the scheduler never waits for anyone to turn it.

use crate::sync::{Lock, Masked};
use crate::{mem, time};
use alloc::boxed::Box;
use alloc::vec::Vec;
use core::arch::naked_asm;

const STACK: u64 = 64 * 1024;
/// Timer ticks a thread may run before an equal gets a turn: 20 ms.
const SLICE: u32 = 5;
/// Ticks of waiting that are worth one level of priority: 48 ms.
const AGING: u64 = 12;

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
    Parked,
    Dead,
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
}

struct Sched {
    threads: Vec<Option<Box<Thread>>>,
    current: usize,
    generation: u64,
    free_stacks: Vec<u64>,
    running: bool,
}

static SCHED: Lock<Sched> = Lock::new(Sched {
    threads: Vec::new(),
    current: 0,
    generation: 0,
    free_stacks: Vec::new(),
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

    fn insert(&mut self, stack: u64, rsp: u64, priority: Priority, state: State) -> Tid {
        let slot = match self.threads.iter().position(|t| t.is_none()) {
            Some(i) => i,
            None => {
                self.threads.push(None);
                self.threads.len() - 1
            }
        };
        self.generation += 1;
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
        }));
        id
    }

    /// Free finished threads. Never the current one: it is still on its stack.
    fn reap(&mut self) {
        for i in 0..self.threads.len() {
            let dead = matches!(&self.threads[i], Some(t) if t.state == State::Dead);
            if dead && i != self.current {
                let t = self.threads[i].take().unwrap();
                self.free_stacks.push(t.stack);
            }
        }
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
        let id = s.insert(0, 0, priority, State::Running);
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
    let recycled = {
        let mut s = SCHED.lock();
        s.reap();
        s.free_stacks.pop()
    };
    let stack = recycled.unwrap_or_else(|| mem::alloc_stack(STACK));
    // What `switch` pops: r15 r14 r13 r12 rbx rbp, then the return address.
    let frame = [0, 0, 0, arg as u64, f as usize as u64, 0, enter as *const () as u64];
    let rsp = stack - size_of_val(&frame) as u64;
    unsafe { (rsp as *mut [u64; 7]).write(frame) };
    SCHED.lock().insert(stack, rsp, priority, State::Ready)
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
        let save: *mut u64 = &mut s.threads[old].as_deref_mut().unwrap().rsp;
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
            if matches!(t.state, State::Sleeping(until) if until <= now) {
                Sched::make_ready(t);
            }
        }
        let best = s.best();
        let cur = s.current();
        cur.slice = cur.slice.saturating_sub(1);
        match best {
            Some((_, level)) => {
                let mine = cur.priority as u64;
                level > mine || (level == mine && cur.slice == 0)
            }
            None => false,
        }
    };
    if switch_now {
        reschedule();
    }
}

pub fn sleep_ms(ms: u64) {
    let until = time::micros() + ms * 1000;
    let _masked = Masked::new();
    SCHED.lock().current().state = State::Sleeping(until);
    reschedule();
}

pub fn current() -> Tid {
    SCHED.lock().current().id
}

/// Wait until someone calls `unpark`. Returns at once if they already have.
pub fn park() {
    let _masked = Masked::new();
    {
        let mut s = SCHED.lock();
        let t = s.current();
        if core::mem::take(&mut t.token) {
            return;
        }
        t.state = State::Parked;
    }
    reschedule();
}

/// Wake a parked thread, or let its next `park` return at once. Safe to call
/// from an interrupt handler.
pub fn unpark(id: Tid) {
    let mut s = SCHED.lock();
    if let Some(t) = s.get(id) {
        if t.state == State::Parked {
            Sched::make_ready(t);
        } else {
            t.token = true;
        }
    }
}

/// End the current thread.
extern "C" fn exit() -> ! {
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
    for _ in 0..60 {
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
