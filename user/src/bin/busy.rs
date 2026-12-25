//! Never stops and never waits, to show that this bothers nobody else.

#![no_std]
#![no_main]

use vos::println;

vos::main!(main);

fn main(_: usize, _: &[u8]) -> u32 {
    println!("Busy. Press Ctrl+C to stop.");
    loop {
        core::hint::spin_loop();
    }
}
