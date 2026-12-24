//! The first program. For now it proves that programs are isolated: it starts
//! one that reads kernel memory, and checks that only that one dies.

#![no_std]
#![no_main]

use vos::{println, sys, Handle, CONSOLE, STATUS_FAULT};

vos::main!(main);

const SPAWNER: Handle = Handle(1);
const PAGE_FAULT: u64 = 14;

fn main(_: usize, _: &[u8]) -> u32 {
    let child = match sys::spawn(SPAWNER, "crash", b"read-kernel", &[CONSOLE]) {
        Ok(c) => c,
        Err(e) => {
            println!("could not start a program: {e:?}");
            return 1;
        }
    };
    match sys::wait(child, 5_000_000) {
        Ok(s) if s == STATUS_FAULT + PAGE_FAULT => 0,
        other => {
            println!("a program read kernel memory: {other:?}");
            2
        }
    }
}
