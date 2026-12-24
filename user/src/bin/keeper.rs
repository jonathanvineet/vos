//! Saves the same file over and over, for the power cut test. The machine is
//! switched off at some point, and the next run checks what is left.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec::Vec;
use vos::{println, sys, Handle};

vos::main!(main);

const ROOT: Handle = Handle(2);
const SIZE: usize = 20_000;

/// Contents that can only be right for one value of `n`.
fn contents(n: u32) -> Vec<u8> {
    let mut x = n | 1 << 31;
    let mut v = Vec::from(n.to_le_bytes());
    while v.len() < SIZE {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        v.push(x as u8);
    }
    v
}

fn main(_: usize, _: &[u8]) -> u32 {
    let mut n = 0;
    match sys::open(ROOT, "keeper") {
        Ok(f) => {
            let mut v = alloc::vec![0; SIZE + 1];
            let got = sys::read(f, 0, &mut v).unwrap_or(0);
            n = u32::from_le_bytes([v[0], v[1], v[2], v[3]]);
            if got != SIZE || v[..SIZE] != contents(n) {
                println!("FAILED: the file is damaged, {got} bytes, number {n}");
                return 1;
            }
            println!("found {n} intact");
            let _ = sys::close(f);
        }
        Err(_) => println!("starting from nothing"),
    }
    loop {
        n += 1;
        let save = || -> sys::Result<()> {
            let f = sys::create(ROOT, "keeper.new")?;
            sys::truncate(f, 0)?;
            sys::write_at(f, 0, &contents(n))?;
            sys::close(f)?;
            sys::rename(ROOT, "keeper.new", "keeper")?;
            sys::sync(ROOT)
        };
        if let Err(e) = save() {
            println!("FAILED to save: {e:?}");
            return 1;
        }
        // Only claimed once it is safe.
        println!("saved {n};");
    }
}
