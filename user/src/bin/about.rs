//! About VOS: what this is, in one window.

#![no_std]
#![no_main]

use vos::ui::*;
use vos::{Handle, FOREVER};

vos::main!(main);

const DESKTOP: Handle = Handle(1);

fn draw(w: i32, h: i32) -> Scene {
    let mut s = Scene::new();
    s.icon(icon::EMBLEM, 128, (w - 128) / 2, 22);
    s.label(HEAD, "VOS", [0, 162, w, 28], CENTRE, SIGNAL);
    let version = concat!("Version ", env!("CARGO_PKG_VERSION"), ", pilot");
    s.label(BODY, version, [0, 192, w, 18], CENTRE, FOG);
    s.label(BODY, "Say what you want done.", [0, 232, w, 18], CENTRE, ICE);
    s.label(BODY, "The system works out how, and asks before", [0, 250, w, 18], CENTRE, ICE);
    s.label(BODY, "anything that cannot be undone.", [0, 268, w, 18], CENTRE, ICE);
    s.label(LABEL, "Esc to close", [0, h - 30, w, 16], CENTRE, FOG);
    s
}

fn main(_: usize, _: &[u8]) -> u32 {
    let Ok(window) = Window::open(DESKTOP, "About VOS", 420, 330) else { return 1 };
    while let Ok(Some(e)) = window.event(FOREVER) {
        match e.kind {
            event::SIZE if window.draw(&draw(e.x, e.y)).is_err() => return 2,
            event::KEY if e.code == key::ESCAPE => return 0,
            event::CLOSE => return 0,
            _ => {}
        }
    }
    3
}
