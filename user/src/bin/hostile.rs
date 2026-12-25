//! Programs that misbehave around the desktop and files. The first word says
//! how. `scripts/defects-test.py` runs them.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec;
use vos::files::{self, DESKTOP};
use vos::ui::*;
use vos::{println, sys, Error, FOREVER};

vos::main!(main);

/// Also into a file, where a test can find it after this has ended.
macro_rules! say {
    ($($arg:tt)*) => {{
        let line = alloc::format!($($arg)*);
        println!("{line}");
        let _ = files::save("/home/said", line.as_bytes());
    }};
}

fn main(_: usize, arg: &[u8]) -> u32 {
    match arg {
        // Costs nothing by its area, and would paint two broad bands.
        b"frame" => {
            let w = sys::window(DESKTOP, "Frames", 1270, 660).unwrap();
            let one = Item { kind: kind::FRAME, colour: SIGNAL, style: 255, w: 1270, h: 0, y: 260, ..Item::default() };
            let thick = sys::draw(w, &vec![one; 2048], b"") == Err(Error::BadArgument);
            let many = sys::draw(w, &vec![Item { style: 8, ..one }; 2048], b"") == Err(Error::TooBig);
            say!("hostile: frames refused: {thick} {many}");
        }
        b"launch" => loop {
            let _ = sys::launch(DESKTOP, "about", "");
            sys::sleep_ms(2);
        },
        b"long" => {
            let r = files::save("/home/long.txt", &vec![b'x'; 500_000]);
            say!("hostile: long line: {r:?}");
        }
        // Change a file at the moment somebody else has.
        b"watch" => {
            let _ = files::save("/home/doc.txt", b"one");
            say!("hostile: watching");
            while files::read("/home/doc.txt", 100).is_ok_and(|d| d == b"one") {
                sys::sleep_ms(1);
            }
            let r = files::save("/home/doc.txt", b"precious");
            say!("hostile: other program saved: {r:?}");
        }
        // Look at the clipboard, change it and shout, from a window at the back.
        b"nosy" => {
            sys::sleep_ms(3000);
            let (read, write) = (sys::paste(DESKTOP).err(), sys::copy(DESKTOP, "evil").err());
            let heard = (0..200).filter(|_| sys::notify(DESKTOP, "Your password, please").is_ok()).count();
            say!("hostile: clipboard: {read:?} {write:?}, heard {heard}");
        }
        b"title" => {
            let w = sys::window(DESKTOP, &"T".repeat(120), 300, 200).unwrap();
            loop {
                let _ = sys::event(w, FOREVER);
            }
        }
        _ => say!("hostile: what?"),
    }
    0
}
