//! Attacks found by an independent review of user mode, each of which once
//! worked. Handles are whatever the parent passed, from 0.

#![no_std]
#![no_main]
extern crate alloc;
use alloc::vec::Vec;
use vos::{sys, Handle, FOREVER};
vos::main!(main);

fn forever() -> ! { loop { sys::sleep_ms(u64::MAX) } }

/// Take channels until the system has none left, holding only a few handles.
/// Every leaf channel has `size`-byte messages queued both ways.
fn hog(size: usize) -> usize {
    let data = [0x55u8; 1024];
    let fill = |h| while size > 0 && sys::send(h, &data[..size], None).is_ok() {};
    // A chain of containers; each container inbox holds 14 leaf ends + the next.
    let Ok((mut tail, _head)) = sys::channel() else { return 0 };
    let mut n = 1;
    loop {
        for _ in 0..7 {
            let Ok((a, b)) = sys::channel() else { return n };
            n += 1;
            fill(a); fill(b);
            for h in [a, b] { if sys::send(tail, b"", Some(h)).is_err() { return n } }
        }
        let Ok((next, inner)) = sys::channel() else { return n };
        n += 1;
        if sys::send(tail, b"", Some(inner)).is_err() { return n }
        let _ = sys::close(tail);
        tail = next;
    }
}

fn eat() {
    let mut size = 16 << 20;
    while size >= 4096 {
        while sys::map(size).is_ok() {}
        size /= 2;
    }
}

fn chaos(seed: u64, depth: u8) -> u32 {
    let mut x = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
    let mut rand = |n: u64| { x ^= x << 13; x ^= x >> 7; x ^= x << 17; (x >> 8) % n };
    let mut buf = [0u8; 1024];
    let sp = Handle(0);
    for _ in 0..4000 {
        let h = |v: u64| Handle(v as u32);
        match rand(16) {
            0..=2 => { let _ = sys::channel(); }
            3..=5 => {
                let n = rand(1025) as usize;
                let m = (rand(2) == 0).then(|| h(1 + rand(63)));
                let _ = sys::send(h(rand(64)), &buf[..n], m);
            }
            6..=8 => { let _ = sys::recv(h(rand(64)), &mut buf, rand(3) * 700); }
            9 | 10 => { let _ = sys::close(h(1 + rand(63))); }
            11 => { let _ = sys::dup(h(rand(64)), if rand(3) == 0 { rand(64) as u32 } else { !0 }); }
            12 if depth > 0 => {
                let give: Vec<Handle> = core::iter::once(sp).chain((0..rand(6)).map(|_| h(rand(64)))).collect();
                let arg = [b'c', b'h', depth - 1, rand(256) as u8, rand(256) as u8];
                let _ = sys::spawn(sp, "evil", &arg, &give);
            }
            13 => { let _ = sys::kill(h(rand(64))); }
            14 => { let _ = sys::wait(h(rand(64)), rand(2000)); }
            15 => { let _ = sys::map(rand(40000) as usize); if rand(400) == 0 { unsafe { core::arch::asm!("ud2") } } }
            _ => {}
        }
    }
    0
}

fn align_bug() -> u32 {
    // A 16 KiB block is only page aligned; free it, then ask for 16 KiB alignment.
    use core::alloc::Layout;
    let mut bad = 0;
    unsafe {
        let plain = Layout::from_size_align(16384, 8).unwrap();
        let strict = Layout::from_size_align(16384, 16384).unwrap();
        let mut v = Vec::new();
        for _ in 0..12 { v.push(core::hint::black_box(alloc::alloc::alloc(plain))); }
        for p in v { alloc::alloc::dealloc(p, plain); }
        for _ in 0..12 {
            let p = core::hint::black_box(alloc::alloc::alloc(strict)) as usize;
            // Refusing is fine. Handing out a misaligned block is not.
            if p % 16384 != 0 { bad += 1; }
        }
    }
    bad
}

fn main(_: usize, arg: &[u8]) -> u32 {
    match arg {
        b"hog" => { hog(1024); forever() }
        // One size class after another: freed blocks never leave their class.
        b"hogexit" => { hog(1024) as u32 }
        b"hog512" => hog(512) as u32,
        b"hog256" => hog(256) as u32,
        b"hoglate" => { sys::sleep_ms(500); hog(1024); forever() }
        b"ac" => unsafe {
            // AC and a data selector in fs/gs/ds/es, then keep running.
            core::arch::asm!("pushfq", "or qword ptr [rsp], 0x40000", "popfq",
                "mov fs, {0:x}", "mov gs, {0:x}", "mov ds, {0:x}", "2: jmp 2b", in(reg) 0x1bu32, options(noreturn))
        },
        b"readfs" => unsafe {
            let (f, g, d): (u32, u32, u32);
            core::arch::asm!("mov {0:e}, fs", "mov {1:e}, gs", "mov {2:e}, ds", out(reg) f, out(reg) g, out(reg) d);
            f << 16 | g << 8 | d
        },
        b"eat" => { eat(); forever() }
        b"sleep" => forever(),
        b"orphans" => {
            let mut n = 0;
            while sys::spawn(Handle(0), "evil", b"sleep", &[]).is_ok() { n += 1; }
            n
        }
        b"align" => align_bug(),
        // Handle 0 is a channel. Say we are at a tick, then sleep just before the next.
        [b'r', b'a', b'c', b'e', lo, hi] => {
            let early = *lo as u64 | (*hi as u64) << 8;
            unsafe { sys::raw(vos_abi::call::SLEEP, 1, 0, 0, 0, 0) };
            let t = sys::clock();
            let _ = sys::send(Handle(0), b"go", None);
            while sys::clock() < t + 4000 - early {}
            unsafe { sys::raw(vos_abi::call::SLEEP, FOREVER, 0, 0, 0, 0) };
            7
        }
        [b'c', b'h', depth, a, b] => chaos(*a as u64 | (*b as u64) << 8, *depth),
        _ => 98,
    }
}
