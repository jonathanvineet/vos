//! Tests user mode from the inside, mostly by misbehaving.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec::Vec;
use vos::{println, right, sys, Error, Handle, CONSOLE, STATUS_FAULT, STATUS_KILLED};
use vos_abi::{call, ProcessInfo, MAX_HANDLES, MAX_MESSAGE};

vos::main!(main);

const SPAWNER: Handle = Handle(1);
const ROOT: Handle = Handle(2);
const DESKTOP: Handle = Handle(3);
const SYSTEM: Handle = Handle(4);
const SECOND: u64 = 1_000_000;

type Test = Result<(), &'static str>;

macro_rules! ensure {
    ($cond:expr) => {
        if !$cond {
            return Err(concat!(stringify!($cond), " (line ", line!(), ")"));
        }
    };
}

fn main(_: usize, _: &[u8]) -> u32 {
    let tests: [(&str, fn() -> Test); 19] = [
        ("faults", faults),
        ("bad calls", bad_calls),
        ("rights", rights),
        ("channels", channels),
        ("moving handles", moving_handles),
        ("nested channels", nested_channels),
        ("memory", memory),
        ("vector registers", vector_registers),
        ("killing", killing),
        ("limits", limits),
        ("fuzzing", fuzzing),
        ("leftovers", leftovers),
        ("late stops", late_stops),
        ("orphans", orphans),
        ("exhaustion", exhaustion),
        ("chaos", chaos),
        ("files", files),
        ("windows", windows),
        ("processes", processes),
    ];
    let mut failed = 0;
    for (name, test) in tests {
        match test() {
            Ok(()) => println!("ok {name}"),
            Err(why) => {
                println!("FAILED {name}: {why}");
                failed += 1;
            }
        }
    }
    failed
}

fn run(name: &str, arg: &[u8], handles: &[Handle]) -> Result<u64, Error> {
    let p = sys::spawn(SPAWNER, name, arg, handles)?;
    let status = sys::wait(p, 20 * SECOND);
    sys::close(p)?;
    status
}

/// Every forbidden act ends the process, for the right reason.
fn faults() -> Test {
    const CASES: [(&str, u64); 23] = [
        ("null", 14), ("read-kernel", 14), ("read-heap", 14), ("read-direct", 14),
        ("write-kernel", 14), ("jump-kernel", 14), ("write-code", 14), ("run-stack", 14),
        ("run-heap", 14), ("dive", 14), ("wild", 13), ("hlt", 13), ("cli", 13), ("port", 13),
        ("cr3", 13), ("msr", 13), ("int80", 13), ("int3", 13), ("int-timer", 13),
        ("divide", 0), ("undefined", 6), ("trace", 1), ("x87", 16),
    ];
    let mut wrong = 0;
    for (name, vector) in CASES {
        let got = run("crash", name.as_bytes(), &[CONSOLE]);
        if got != Ok(STATUS_FAULT + vector) {
            println!("{name}: wanted exception {vector}, got {got:?}");
            wrong += 1;
        }
    }
    // QEMU's software CPU records unmasked SSE errors but does not raise them,
    // so surviving is allowed. It has to be said, though: this is untested there.
    match run("crash", b"sse", &[]) {
        Ok(s) if s == STATUS_FAULT + 19 => {}
        Ok(1) => println!("NOT TESTED: this CPU raised no SSE exception"),
        _ => wrong += 1,
    }
    ensure!(wrong == 0);
    Ok(())
}

fn bad_calls() -> Test {
    const KERNEL: u64 = 0xffff_ffff_8000_1000;
    let raw = |n, a, b, c, d, e| match unsafe { sys::raw(n, a, b, c, d, e) } {
        r if r < 0 => Err(Error::from_code(-r)),
        r => Ok(r as u64),
    };
    let console = CONSOLE.0 as u64;
    ensure!(raw(9999, 0, 0, 0, 0, 0) == Err(Error::BadCall));
    ensure!(raw(u64::MAX, 0, 0, 0, 0, 0) == Err(Error::BadCall));
    ensure!(raw(call::WRITE, console, KERNEL, 16, 0, 0) == Err(Error::BadAddress));
    ensure!(raw(call::WRITE, console, 0, 16, 0, 0) == Err(Error::BadAddress));
    ensure!(raw(call::WRITE, console, u64::MAX - 4, 16, 0, 0) == Err(Error::BadAddress));
    ensure!(raw(call::WRITE, console, 0x7ffe_ffff_fff0, 32, 0, 0) == Err(Error::BadAddress));
    ensure!(raw(call::WRITE, console, 0x40_0000, u64::MAX, 0, 0) == Err(Error::TooBig));
    ensure!(raw(call::WRITE, 63, 0x40_0000, 1, 0, 0) == Err(Error::BadHandle));
    ensure!(raw(call::WRITE, 1 << 32, 0x40_0000, 1, 0, 0) == Err(Error::BadHandle));
    ensure!(raw(call::CHANNEL, KERNEL, 0, 0, 0, 0) == Err(Error::BadAddress));
    // Our own code is mapped, but the kernel must not write to it for us.
    ensure!(raw(call::CHANNEL, main as *const () as u64, 0, 0, 0, 0) == Err(Error::BadAddress));
    ensure!(raw(call::SPAWN, SPAWNER.0 as u64, KERNEL, 0, 0, 0) == Err(Error::BadAddress));
    // The right kind of handle is not optional.
    ensure!(sys::wait(CONSOLE, 0) == Err(Error::Denied));
    ensure!(sys::send(SPAWNER, b"x", None) == Err(Error::Denied));
    ensure!(sys::spawn(SPAWNER, "no-such-program", b"", &[]) == Err(Error::NotFound));
    ensure!(sys::spawn(SPAWNER, "helper", &[0; 1025], &[]) == Err(Error::TooBig));
    ensure!(sys::spawn(SPAWNER, "helper", b"", &[Handle(50)]) == Err(Error::BadHandle));
    // Registers a call does not return anything in come back empty.
    let (mut di, mut si, mut dx, mut r8, mut r9, mut r10) = (1u64, 1u64, 1u64, 1u64, 1u64, 1u64);
    unsafe {
        core::arch::asm!("syscall", inlateout("rax") call::CLOCK => _,
            inlateout("rdi") di, inlateout("rsi") si, inlateout("rdx") dx,
            inlateout("r8") r8, inlateout("r9") r9, inlateout("r10") r10,
            lateout("rcx") _, lateout("r11") _);
    }
    ensure!([di, si, dx, r8, r9, r10] == [0; 6]);
    Ok(())
}

fn rights() -> Test {
    let mute = sys::dup(CONSOLE, right::SHARE).map_err(|_| "dup")?;
    ensure!(sys::write(mute, b"x") == Err(Error::Denied));
    // Rights that were given up stay given up.
    let again = sys::dup(mute, u32::MAX).map_err(|_| "dup")?;
    ensure!(sys::write(again, b"x") == Err(Error::Denied));
    let stuck = sys::dup(CONSOLE, right::WRITE).map_err(|_| "dup")?;
    ensure!(sys::dup(stuck, right::WRITE) == Err(Error::Denied));
    ensure!(sys::spawn(SPAWNER, "helper", b"", &[stuck]) == Err(Error::Denied));
    let (a, b) = sys::channel().map_err(|_| "channel")?;
    ensure!(sys::send(a, b"", Some(stuck)) == Err(Error::Denied));
    ensure!(sys::write(stuck, b"still ours after a refused send\n") == Ok(()));

    let watch = sys::spawn(SPAWNER, "helper", b"spin", &[]).map_err(|_| "spawn")?;
    let only_wait = sys::dup(watch, right::WAIT).map_err(|_| "dup")?;
    ensure!(sys::kill(only_wait) == Err(Error::Denied));
    ensure!(sys::wait(only_wait, 1000) == Err(Error::TimedOut));
    ensure!(sys::kill(watch) == Ok(()));
    ensure!(sys::wait(only_wait, SECOND) == Ok(STATUS_KILLED));

    // A child has exactly what it was given.
    ensure!(run("helper", b"", &[]) == Ok(0));
    ensure!(run("helper", b"", &[CONSOLE, SPAWNER]) == Ok(2));
    for h in [mute, again, stuck, a, b, watch, only_wait] {
        ensure!(sys::close(h) == Ok(()));
        ensure!(sys::close(h) == Err(Error::BadHandle));
    }
    Ok(())
}

fn channels() -> Test {
    let (a, b) = sys::channel().map_err(|_| "channel")?;
    let mut buf = [0u8; MAX_MESSAGE];
    ensure!(sys::recv(a, &mut buf, 0) == Err(Error::TimedOut));
    let start = sys::clock();
    ensure!(sys::recv(a, &mut buf, 50_000) == Err(Error::TimedOut));
    ensure!(sys::clock() - start >= 50_000);

    // Order is kept, and a full queue refuses rather than loses.
    let mut sent = 0u8;
    while sys::send(a, &[sent], None).is_ok() {
        sent += 1;
    }
    ensure!(sent == 16);
    let mut big = 0;
    ensure!(sys::send(a, b"x", None) == Err(Error::Limit));
    for i in 0..sent {
        ensure!(sys::recv(b, &mut buf, 0) == Ok((1, None)) && buf[0] == i);
    }
    // Large messages hit the limit on bytes first.
    while sys::send(a, &[0; MAX_MESSAGE], None).is_ok() {
        big += 1;
    }
    ensure!(big == 4);
    for _ in 0..big {
        ensure!(sys::recv(b, &mut buf, 0) == Ok((MAX_MESSAGE, None)));
    }
    // A message that does not fit stays for a second try.
    ensure!(sys::send(a, &[7; 100], None) == Ok(()));
    ensure!(sys::recv(b, &mut buf[..50], 0) == Err(Error::TooBig));
    ensure!(sys::recv(b, &mut buf, 0) == Ok((100, None)));
    ensure!(sys::send(a, &[0; MAX_MESSAGE + 1], None) == Err(Error::TooBig));
    // What was sent before closing still arrives.
    ensure!(sys::send(a, b"last", None) == Ok(()));
    ensure!(sys::close(a) == Ok(()));
    ensure!(sys::recv(b, &mut buf, 0) == Ok((4, None)) && &buf[..4] == b"last");
    ensure!(sys::recv(b, &mut buf, vos::FOREVER) == Err(Error::Closed));
    ensure!(sys::send(b, b"x", None) == Err(Error::Closed));
    ensure!(sys::close(b) == Ok(()));

    // Between processes, many times over.
    let (mine, theirs) = sys::channel().map_err(|_| "channel")?;
    let echo = sys::spawn(SPAWNER, "helper", b"echo", &[CONSOLE, theirs]).map_err(|_| "spawn")?;
    ensure!(sys::close(theirs) == Ok(()));
    for i in 0..500u32 {
        ensure!(sys::send(mine, &i.to_le_bytes(), None) == Ok(()));
        ensure!(sys::recv(mine, &mut buf, SECOND) == Ok((4, None)) && buf[..4] == i.to_le_bytes());
    }
    ensure!(sys::close(mine) == Ok(()));
    ensure!(sys::wait(echo, SECOND) == Ok(0));
    ensure!(sys::close(echo) == Ok(()));

    // A process that dies hangs up.
    let (mine, theirs) = sys::channel().map_err(|_| "channel")?;
    let p = sys::spawn(SPAWNER, "helper", b"echo", &[CONSOLE, theirs]).map_err(|_| "spawn")?;
    ensure!(sys::close(theirs) == Ok(()));
    ensure!(sys::kill(p) == Ok(()));
    ensure!(sys::recv(mine, &mut buf, SECOND) == Err(Error::Closed));
    ensure!(sys::close(p) == Ok(()) && sys::close(mine) == Ok(()));
    Ok(())
}

fn moving_handles() -> Test {
    let (mine, theirs) = sys::channel().map_err(|_| "channel")?;
    let echo = sys::spawn(SPAWNER, "helper", b"echo", &[CONSOLE, theirs]).map_err(|_| "spawn")?;
    ensure!(sys::close(theirs) == Ok(()));
    let (a, b) = sys::channel().map_err(|_| "channel")?;
    ensure!(sys::send(b, b"through", None) == Ok(()));
    ensure!(sys::send(mine, b"take this", Some(a)) == Ok(()));
    // Moved, not copied.
    ensure!(sys::send(a, b"x", None) == Err(Error::BadHandle));
    let mut buf = [0; 32];
    let back = match sys::recv(mine, &mut buf, SECOND) {
        Ok((9, Some(h))) => h,
        _ => return Err("handle did not come back"),
    };
    // Still the same channel, with its message still in it.
    ensure!(sys::recv(back, &mut buf, 0) == Ok((7, None)) && &buf[..7] == b"through");
    for h in [mine, back, b] {
        ensure!(sys::close(h) == Ok(()));
    }
    ensure!(sys::wait(echo, SECOND) == Ok(0));
    ensure!(sys::close(echo) == Ok(()));
    Ok(())
}

/// Channels inside channels: rings are refused, deep chains are freed. The
/// kernel compares memory use before and after to catch what is not.
fn nested_channels() -> Test {
    let (a, b) = sys::channel().map_err(|_| "channel")?;
    ensure!(sys::send(a, b"", Some(b)) == Err(Error::BadArgument));
    ensure!(sys::send(a, b"", Some(a)) == Err(Error::BadArgument));
    let (c, d) = sys::channel().map_err(|_| "channel")?;
    ensure!(sys::send(a, b"", Some(d)) == Ok(())); // d waits inside b
    ensure!(sys::send(c, b"", Some(b)) == Err(Error::BadArgument)); // b inside d: a ring
    for h in [a, b, c] {
        ensure!(sys::close(h) == Ok(()));
    }

    // Each new end goes into the one before it, 120 deep.
    let (mut tail, head) = sys::channel().map_err(|_| "channel")?;
    for _ in 0..120 {
        let (next, inner) = sys::channel().map_err(|_| "channel")?;
        ensure!(sys::send(tail, b"", Some(inner)) == Ok(()));
        ensure!(sys::close(tail) == Ok(()));
        tail = next;
    }
    ensure!(sys::close(head) == Ok(()));
    // Closing the first one closed them all.
    ensure!(sys::send(tail, b"x", None) == Err(Error::Closed));
    ensure!(sys::close(tail) == Ok(()));
    Ok(())
}

fn memory() -> Test {
    ensure!(sys::map(0) == Err(Error::BadArgument));
    ensure!(sys::map(usize::MAX) == Err(Error::NoMemory));
    ensure!(sys::map(1 << 40) == Err(Error::NoMemory));
    let p = sys::map(1 << 20).map_err(|_| "map")?;
    let s = unsafe { core::slice::from_raw_parts_mut(p, 1 << 20) };
    ensure!(s.iter().all(|&b| b == 0));
    s.fill(0xa5);
    ensure!(s.iter().all(|&b| b == 0xa5));

    let mut seed = 1u32;
    let mut live: Vec<(u8, Vec<u8>)> = Vec::new();
    for i in 0..3000u32 {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        if live.len() > 50 {
            let (tag, v) = live.swap_remove(seed as usize % live.len());
            ensure!(v.iter().all(|&b| b == tag));
        }
        live.push((i as u8, alloc::vec![i as u8; (seed >> 20) as usize]));
    }
    Ok(())
}

fn vector_registers() -> Test {
    let mut kids = Vec::new();
    for seed in 1..=3u8 {
        kids.push(sys::spawn(SPAWNER, "helper", &[b'f', b'p', b'u', seed], &[]).map_err(|_| "spawn")?);
    }
    for k in kids {
        ensure!(sys::wait(k, 20 * SECOND) == Ok(0));
        ensure!(sys::close(k) == Ok(()));
    }
    Ok(())
}

/// Whatever a process is doing, it can be stopped.
fn killing() -> Test {
    let (mine, theirs) = sys::channel().map_err(|_| "channel")?;
    for job in [&b"spin"[..], b"sleep", b"receive"] {
        for delay in [0, 30] {
            let p = sys::spawn(SPAWNER, "helper", job, &[CONSOLE, theirs]).map_err(|_| "spawn")?;
            sys::sleep_ms(delay);
            ensure!(sys::kill(p) == Ok(()));
            ensure!(sys::wait(p, SECOND) == Ok(STATUS_KILLED));
            ensure!(sys::kill(p) == Ok(())); // harmless once dead
            ensure!(sys::close(p) == Ok(()));
        }
    }
    ensure!(sys::close(mine) == Ok(()) && sys::close(theirs) == Ok(()));
    Ok(())
}

/// Running out of anything is an error for the program, not the kernel.
fn limits() -> Test {
    let mut held = Vec::new();
    while let Ok(h) = sys::dup(CONSOLE, u32::MAX) {
        held.push(h);
    }
    ensure!(held.len() == MAX_HANDLES - 5);
    ensure!(sys::channel() == Err(Error::Limit));
    ensure!(sys::spawn(SPAWNER, "helper", b"", &[]) == Err(Error::Limit));
    for h in held {
        ensure!(sys::close(h) == Ok(()));
    }

    // Children share their parent's allowance of channels.
    let (a, b) = sys::channel().map_err(|_| "channel")?;
    let mut got = 0;
    for _ in 0..12 {
        let p = sys::spawn(SPAWNER, "helper", b"channels", &[]).map_err(|_| "spawn")?;
        ensure!(sys::wait(p, 5 * SECOND).is_ok_and(|n| { got = n; n < 128 }));
        ensure!(sys::close(p) == Ok(()));
    }
    ensure!(got > 10); // and get it back when the children end
    ensure!(sys::close(a) == Ok(()) && sys::close(b) == Ok(()));

    let mut kids = Vec::new();
    let stopped = loop {
        match sys::spawn(SPAWNER, "helper", b"sleep", &[]) {
            Ok(h) => kids.push(h),
            Err(e) => break e,
        }
    };
    ensure!(stopped == Error::Limit && kids.len() > 40);
    for k in &kids {
        ensure!(sys::kill(*k) == Ok(()));
    }
    for k in kids {
        ensure!(sys::wait(k, 5 * SECOND) == Ok(STATUS_KILLED));
        ensure!(sys::close(k) == Ok(()));
    }
    Ok(())
}

fn fuzzing() -> Test {
    for seed in 0..4u8 {
        // Without a console, so it cannot flood the log; with a spawner, since
        // that is the most dangerous thing to hand it.
        let p = sys::spawn(SPAWNER, "helper", &[b'f', b'u', b'z', b'z', seed], &[SPAWNER, SPAWNER, DESKTOP])
            .map_err(|_| "spawn")?;
        let status = sys::wait(p, 60 * SECOND);
        if status.is_err() {
            let _ = sys::kill(p);
            let _ = sys::wait(p, SECOND);
        }
        ensure!(sys::close(p) == Ok(()));
        ensure!(status == Ok(0) || status == Ok(STATUS_KILLED));
    }
    Ok(())
}

fn evil(arg: &[u8], handles: &[Handle]) -> Result<Handle, &'static str> {
    sys::spawn(SPAWNER, "evil", arg, handles).map_err(|_| "spawn")
}

fn stop(p: Handle) -> Test {
    ensure!(sys::kill(p) == Ok(()));
    ensure!(sys::wait(p, 5 * SECOND) == Ok(STATUS_KILLED));
    ensure!(sys::close(p) == Ok(()));
    Ok(())
}

/// Nothing one program leaves in the CPU is there for the next.
fn leftovers() -> Test {
    let p = evil(b"ac", &[])?;
    sys::sleep_ms(50);
    for _ in 0..20 {
        ensure!(run("evil", b"readfs", &[]) == Ok(0));
    }
    stop(p)?;
    ensure!(run("evil", b"align", &[]) == Ok(0));
    Ok(())
}

/// Stop programs right as they go to sleep for good.
fn late_stops() -> Test {
    let (mine, theirs) = sys::channel().map_err(|_| "channel")?;
    let mut buf = [0; 8];
    for i in 0..200u32 {
        let early = (i * 7 % 300) as u16;
        let [lo, hi] = early.to_le_bytes();
        let p = evil(&[b'r', b'a', b'c', b'e', lo, hi], &[theirs])?;
        ensure!(sys::recv(mine, &mut buf, SECOND) == Ok((2, None)));
        let at = sys::clock() + 4000 - (i % 40) as u64 * 10;
        while sys::clock() < at {}
        stop(p)?;
    }
    ensure!(sys::close(mine) == Ok(()) && sys::close(theirs) == Ok(()));
    Ok(())
}

/// A program that fills the system with children takes them with it.
fn orphans() -> Test {
    let made = run("evil", b"orphans", &[SPAWNER]);
    ensure!(matches!(made, Ok(n) if n > 40));
    let give_up = sys::clock() + 2 * SECOND;
    loop {
        // Room for this many only if the orphans are gone.
        let kids: Vec<_> = (0..40).map_while(|_| evil(b"sleep", &[]).ok()).collect();
        let enough = kids.len() == 40;
        for k in kids {
            stop(k)?;
        }
        if enough {
            return Ok(());
        }
        ensure!(sys::clock() < give_up);
    }
}

/// Take all the memory programs can have, then make the kernel need some.
fn exhaustion() -> Test {
    for size in [&b"hogexit"[..], b"hog512", b"hog256"] {
        ensure!(matches!(run("evil", size, &[]), Ok(n) if n < 200));
    }
    let mut all = Vec::new();
    for _ in 0..8 {
        all.push(evil(b"hoglate", &[])?);
    }
    for _ in 0..5 {
        all.push(evil(b"eat", &[])?);
    }
    sys::sleep_ms(1500);
    // Full, but still answering.
    ensure!(sys::spawn(SPAWNER, "evil", b"sleep", &[]) == Err(Error::NoMemory));
    for p in all {
        stop(p)?;
    }
    ensure!(run("helper", b"", &[]) == Ok(0));
    Ok(())
}

/// Trees of programs that start, message, stop and crash each other at random.
fn chaos() -> Test {
    for round in 0..3u8 {
        let kids: Vec<_> = (0..3u8)
            .filter_map(|i| evil(&[b'c', b'h', 2, round, i], &[SPAWNER]).ok())
            .collect();
        ensure!(kids.len() == 3);
        for k in kids {
            if sys::wait(k, 5 * SECOND).is_err() {
                ensure!(sys::kill(k) == Ok(()));
                ensure!(sys::wait(k, 5 * SECOND).is_ok());
            }
            ensure!(sys::close(k) == Ok(()));
        }
    }
    Ok(())
}

fn files() -> Test {
    let dir = sys::new_folder(ROOT, "suite").map_err(|_| "new folder")?;
    ensure!(sys::new_folder(ROOT, "suite") == Err(Error::Exists));
    ensure!(sys::open(dir, "a") == Err(Error::NotFound));
    let a = sys::create(dir, "a").map_err(|_| "create")?;

    // Large enough to cross blocks and calls.
    let data: Vec<u8> = (0..300_000u32).map(|i| (i * 7 >> 3) as u8).collect();
    ensure!(sys::write_at(a, 0, &data) == Ok(()));
    ensure!(sys::write_at(a, 300_001, b"x") == Err(Error::BadArgument));
    let mut back = alloc::vec![0; 300_000];
    let mut n = 0;
    while n < back.len() {
        match sys::read(a, n as u64, &mut back[n..]) {
            Ok(0) | Err(_) => return Err("read"),
            Ok(got) => n += got,
        }
    }
    ensure!(back == data);
    ensure!(sys::read(a, 300_000, &mut back) == Ok(0));
    ensure!(sys::read(a, u64::MAX, &mut back) == Ok(0));
    ensure!(sys::truncate(a, 5) == Ok(()));
    let s = sys::stat(a).map_err(|_| "stat")?;
    ensure!(s.size == 5 && s.folder == 0);
    // The clock is past 2025, and the file was changed just now.
    ensure!(s.changed > 1_735_689_600 && sys::time() - s.changed < 60);

    // Listing, in order.
    for name in ["c", "b", "d"] {
        ensure!(sys::create(dir, name).and_then(sys::close) == Ok(()));
    }
    let (mut e, mut names) = (sys::first_entry(), alloc::string::String::new());
    while sys::next(dir, &mut e).map_err(|_| "next")? {
        names += sys::entry_name(&e);
    }
    ensure!(names == "abcd");
    ensure!(sys::rename(dir, "a", "d") == Ok(())); // replaces it
    ensure!(sys::open(dir, "a") == Err(Error::NotFound));
    ensure!(sys::stat(a).map(|s| s.size) == Ok(5)); // same file, new name

    // A folder is a boundary.
    for path in ["..", "../home", "x/../../home", "/../home"] {
        ensure!(sys::open(dir, path) == Err(Error::BadName));
    }
    ensure!(sys::open(dir, "/home") == Err(Error::NotFound));
    let look = sys::dup(dir, right::READ).map_err(|_| "dup")?;
    ensure!(sys::create(look, "new") == Err(Error::Denied));
    ensure!(sys::remove(look, "d") == Err(Error::Denied));
    ensure!(sys::rename(look, "d", "e") == Err(Error::Denied));
    let d = sys::open(look, "d").map_err(|_| "open")?;
    ensure!(sys::write_at(d, 0, b"x") == Err(Error::Denied));
    ensure!(sys::truncate(d, 0) == Err(Error::Denied));
    ensure!(sys::dup(d, right::WRITE) == Err(Error::Denied));
    ensure!(sys::read(d, 0, &mut back) == Ok(5));

    // A file that is gone stays gone for whoever still has it open.
    ensure!(sys::remove(ROOT, "suite") == Err(Error::NotEmpty));
    for name in ["b", "c", "d"] {
        ensure!(sys::remove(dir, name) == Ok(()));
    }
    ensure!(sys::read(d, 0, &mut back) == Err(Error::NotFound));
    ensure!(sys::remove(ROOT, "suite") == Ok(()));
    ensure!(sys::create(dir, "ghost") == Err(Error::NotFound));
    ensure!(sys::sync(look) == Ok(()));
    ensure!(sys::sync(CONSOLE) == Err(Error::BadHandle));
    for h in [dir, a, look, d] {
        ensure!(sys::close(h) == Ok(()));
    }
    Ok(())
}

fn windows() -> Test {
    use vos::ui::*;
    ensure!(sys::window(CONSOLE, "x", 10, 10) == Err(Error::BadHandle));
    ensure!(sys::window(DESKTOP, core::str::from_utf8(&[b'x'; 200]).unwrap(), 1, 1) == Err(Error::TooBig));
    let w = sys::window(DESKTOP, "Suite", u32::MAX, 0).map_err(|_| "open")?;
    ensure!(sys::title(w, "\n\u{fffd}") == Ok(()));

    let good = Item { kind: kind::TEXT, colour: ICE, style: BODY, len: 4, ..Item::default() };
    ensure!(sys::draw(w, &[good], b"text") == Ok(()));
    ensure!(sys::draw(w, &[], b"") == Ok(()));
    // Everything an item can get wrong.
    for bad in [
        Item { kind: kind::COUNT, ..good },
        Item { colour: COLOURS, ..good },
        Item { style: STYLES, ..good },
        Item { kind: kind::FILL, style: MAX_RADIUS + 1, ..good },
        Item { kind: kind::FRAME, style: 1, flags: MAX_RADIUS + 1, ..good },
        Item { flags: 3, ..good },
        Item { len: 5, ..good },
        Item { start: u32::MAX, len: 5, ..good },
        Item { w: -1, ..good },
        Item { h: i16::MIN, ..good },
        Item { kind: kind::ICON, style: icon::COUNT, w: 64, ..good },
        Item { kind: kind::ICON, style: 0, w: 63, ..good },
    ] {
        ensure!(sys::draw(w, &[good, bad], b"text") == Err(Error::BadArgument));
    }
    // Too much of it: items, text, and work for whoever draws it.
    let many = alloc::vec![good; MAX_ITEMS + 1];
    ensure!(sys::draw(w, &many, b"text") == Err(Error::TooBig));
    ensure!(sys::draw(w, &[good], &alloc::vec![b'x'; MAX_TEXT + 1]) == Err(Error::TooBig));
    let all = Item { kind: kind::FILL, style: 0, w: i16::MAX, h: i16::MAX, x: i16::MIN, ..good };
    ensure!(sys::draw(w, &[all; 5], b"") == Ok(()));
    ensure!(sys::draw(w, &[all; 6], b"") == Err(Error::TooBig));

    ensure!(sys::event(w, 1000) == Err(Error::TimedOut));
    let look = sys::dup(w, right::READ).map_err(|_| "dup")?;
    ensure!(sys::draw(look, &[good], b"text") == Err(Error::Denied));
    ensure!(sys::title(look, "x") == Err(Error::Denied));

    let mut more = Vec::new();
    let stopped = loop {
        match sys::window(DESKTOP, "More", 100, 100) {
            Ok(h) => more.push(h),
            Err(e) => break e,
        }
    };
    ensure!(stopped == Error::Limit && more.len() == 7);
    for h in more.into_iter().chain([look, w]) {
        ensure!(sys::close(h) == Ok(()));
    }
    Ok(())
}

/// Seeing and stopping others takes a handle that allows it.
fn processes() -> Test {
    ensure!(matches!(sys::processes(CONSOLE), Err(Error::Denied | Error::BadHandle)));
    ensure!(matches!(sys::end(DESKTOP, 1), Err(Error::Denied | Error::BadHandle)));
    let look = sys::dup(SYSTEM, right::READ).map_err(|_| "dup")?;
    let list = || sys::processes(look).map_err(|_| "processes");
    ensure!(list()?[0].id == 0 && list()?[0].system == 1);

    let p = sys::spawn(SPAWNER, "helper", b"spin", &[]).map_err(|_| "spawn")?;
    sys::sleep_ms(300);
    let all = list()?;
    let it = *all.iter().find(|i| i.name() == "helper").ok_or("not listed")?;
    ensure!(it.running == 1 && it.memory > 0 && it.system == 0);
    // It had the processor to itself while we slept.
    ensure!((100_000..5_000_000).contains(&it.cpu));
    ensure!(all.windows(2).all(|w| w[0].id < w[1].id));

    ensure!(sys::end(look, it.id) == Err(Error::Denied));
    ensure!(sys::end(SYSTEM, 0) == Err(Error::Denied));
    ensure!(sys::end(SYSTEM, u64::MAX) == Err(Error::NotFound));
    ensure!(sys::end(SYSTEM, it.id) == Ok(()));
    ensure!(sys::wait(p, 5 * SECOND) == Ok(STATUS_KILLED));
    ensure!(sys::end(SYSTEM, it.id) == Err(Error::NotFound));
    ensure!(list()?.iter().all(|i| i.id != it.id));

    // Only as many as there is room for, and only into our own memory.
    let ask = |at: u64, room: u64| unsafe { sys::raw(call::PROCESSES, SYSTEM.0 as u64, at, room, 0, 0) };
    let mut one = [ProcessInfo { id: 77, ..Default::default() }; 2];
    ensure!(ask(one.as_mut_ptr() as u64, 1) == 1 && one[1].id == 77);
    ensure!(ask(0xffff_ffff_8000_0000, 9) == -(Error::BadAddress as i64));
    ensure!(ask(u64::MAX - 8, u64::MAX) == -(Error::BadAddress as i64));
    let info = sys::system(look).map_err(|_| "system")?;
    ensure!(info.idle <= info.time && info.memory_free < info.memory);

    // Only apps can be opened this way.
    ensure!(sys::launch(DESKTOP, "helper", "") == Err(Error::NotFound));
    ensure!(sys::launch(CONSOLE, "about", "") == Err(Error::BadHandle));

    // Settings need their own handle, whatever else we hold.
    ensure!(sys::settings(DESKTOP).is_ok() && sys::settings(CONSOLE).is_err());
    ensure!([CONSOLE, DESKTOP].iter().all(|h| sys::set(*h, 0, 1) == Err(Error::BadHandle)));
    // Neither can be written to.
    ensure!([SYSTEM, look].iter().all(|h| sys::set(*h, 0, 1) == Err(Error::Denied)));
    ensure!(sys::disk(CONSOLE).is_err());
    // No window of ours has the keyboard.
    ensure!(sys::paste(DESKTOP) == Err(Error::Denied) && sys::copy(DESKTOP, "x") == Err(Error::Denied));
    ensure!(sys::close(p) == Ok(()) && sys::close(look) == Ok(()));
    Ok(())
}
