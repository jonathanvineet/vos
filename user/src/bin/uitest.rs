//! For the desktop tests: a window that says what it is told, and can misbehave
//! on request.

#![no_std]
#![no_main]

use vos::ui::*;
use vos::{println, Handle, FOREVER};

vos::main!(main);

fn scene(w: i32, h: i32, line: &str) -> Scene {
    let mut s = Scene::new();
    s.frame([4, 4, w - 8, h - 8], 1, STEEL);
    s.text(BODY, "c: crash   f: flood   anything else is repeated", 16, 16, FOG);
    s.label(HEAD, line, [16, 60, w - 32, 25], CENTRE, SIGNAL);
    s
}

fn main(_: usize, _: &[u8]) -> u32 {
    let Ok(window) = Window::open(Handle(1), "Test window", 500, 300) else { return 1 };
    let (mut w, mut h) = (0, 0);
    loop {
        let Ok(Some(e)) = window.event(FOREVER) else { return 2 };
        if e.kind != event::MOVE {
            println!("event {} code {} mods {} at {},{};", e.kind, e.code, e.mods, e.x, e.y);
        }
        match (e.kind, e.code) {
            (event::SIZE, _) => (w, h) = (e.x, e.y),
            (event::CLOSE, _) => return 0,
            (event::KEY, 0x63) => unsafe { core::ptr::write_volatile(8 as *mut u32, 1) },
            // As much drawing as is allowed, as often as possible, and never
            // looking at another event.
            (event::KEY, 0x66) => loop {
                let mut s = Scene::new();
                for i in 0..6 {
                    s.fill([0, 0, 1280, 780], i);
                }
                if window.draw(&s).is_err() {
                    println!("flood refused");
                    return 3;
                }
            },
            _ => {}
        }
        if window.draw(&scene(w, h, "Ready")).is_err() {
            return 4;
        }
    }
}
