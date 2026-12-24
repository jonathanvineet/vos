//! Tests user mode from the inside, mostly by misbehaving.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec::Vec;
use vos::{println, right, sys, Error, Handle, CONSOLE, STATUS_FAULT, STATUS_KILLED};
use vos_abi::{call, MAX_HANDLES, MAX_MESSAGE};

vos::main!(main);

const SPAWNER: Handle = Handle(1);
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
    let tests: [(&str, fn() -> Test); 11] = [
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
    ensure!(sys::send(a, b"x", None) == Err(Error::Limit));
    for i in 0..sent {
        ensure!(sys::recv(b, &mut buf, 0) == Ok((1, None)) && buf[0] == i);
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

    // Each new end goes into the one before it, 300 deep.
    let (mut tail, head) = sys::channel().map_err(|_| "channel")?;
    for _ in 0..300 {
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
    ensure!(held.len() == MAX_HANDLES - 2);
    ensure!(sys::channel() == Err(Error::Limit));
    ensure!(sys::spawn(SPAWNER, "helper", b"", &[]) == Err(Error::Limit));
    for h in held {
        ensure!(sys::close(h) == Ok(()));
    }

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
        let p = sys::spawn(SPAWNER, "helper", &[b'f', b'u', b'z', b'z', seed], &[SPAWNER, SPAWNER])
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
