//! What the screen says when the kernel cannot go on.
//!
//! This runs from the panic handler and from fatal exceptions, when nothing can
//! be relied on: it takes no locks, allocates nothing, and uses only what is in
//! the kernel's image. Before `prepare` it does nothing, and the report is on the
//! serial port alone.

use crate::art;
use crate::canvas::{self, clear_display, Canvas, Shared, View};
use crate::limine::Framebuffer;
use crate::paint::{rect, Painter, Rect};
use crate::{sprite, theme};
use vos_abi::ui::*;
use core::cell::UnsafeCell;
use core::fmt::{self, Write};
use core::sync::atomic::{AtomicBool, Ordering};

struct Kit {
    fb: Framebuffer,
    size: Canvas,
    view: View,
}

static KIT: Shared<Option<Kit>> = Shared(UnsafeCell::new(None));
/// Set once `KIT` can be used, and cleared by the first to use it.
static READY: AtomicBool = AtomicBool::new(false);

/// What is known about the problem. Anything unknown shows as `-`.
#[derive(Clone, Copy, Default)]
pub struct Report<'a> {
    pub reason: Option<fmt::Arguments<'a>>,
    /// The address that could not be used.
    pub address: Option<u64>,
    /// Where the kernel was.
    pub instruction: Option<u64>,
    pub process: Option<&'a str>,
}

/// Remember where the screen is. Call once, during boot.
pub fn prepare(fb: &Framebuffer, c: &Canvas, view: &View) {
    let kit = Kit { fb: *fb, size: *c, view: *view };
    // Safety: nothing reads it until READY is set.
    unsafe { *KIT.0.get() = Some(kit) };
    READY.store(true, Ordering::Release);
}

/// Take over the screen. The caller halts afterwards. Only the first call draws,
/// so a fault in here cannot repeat itself.
pub fn show(report: &Report) {
    // Nobody may draw over this, or switch away from it.
    unsafe { core::arch::asm!("cli", options(nomem, nostack)) };
    if !READY.swap(false, Ordering::Acquire) {
        return;
    }
    // Safety: READY was set, so it has been written, and never will be again.
    let Some(kit) = (unsafe { &*KIT.0.get() }) else { return };
    let (w, h) = (kit.size.w as i32, kit.size.h as i32);
    canvas::back().fill(theme::BLACK);
    let p = Painter::new(w, rect(0, 0, w, h));

    // Laid out for 1280 x 800, and kept in the middle of anything else. The
    // emblem stays where it was, with its light out.
    let y0 = (h - 800) / 2;
    let e = sprite::emblem();
    p.sprite(&e, (w - e.w as i32) / 2, h * art::EMBLEM_Y as i32 / 80 - e.h as i32 / 2);
    let line = |y, h| rect(0, y0 + y, w, h);
    p.label(HEAD, b"VOS has stopped", line(464, 28), CENTRE, SIGNAL);
    p.label(BODY, b"Something went wrong in the system itself. Unsaved work may be lost.", line(498, 18), CENTRE, ICE);
    p.label(BODY, b"Hold the power button to turn off, then start again.", line(518, 18), CENTRE, ICE);

    let left = (w / 2 - 320).max(8);
    let area: Rect = rect(left, y0 + 560, w - 2 * left, 5 * 24 + 20);
    let mut y = area.y + 10;
    let mut row = |label: &str, value: Option<fmt::Arguments>| {
        let mut line = Line::new();
        // Formatting can only fail by running out of room, which `Line` shows.
        let _ = line.write_fmt(value.unwrap_or(format_args!("-")));
        p.label(BODY, label.as_bytes(), rect(area.x + 16, y, 100, 24), LEFT, FOG);
        p.label(MONO, line.text().as_bytes(), rect(area.x + 116, y, area.w - 132, 24), RIGHT, ICE);
        y += 24;
    };
    row("Reason", report.reason);
    match report.address {
        Some(a) => row("Address", Some(format_args!("{:#018x}", a))),
        None => row("Address", None),
    }
    match report.instruction {
        Some(a) => row("Instruction", Some(format_args!("{:#018x}", a))),
        None => row("Instruction", None),
    }
    match report.process {
        Some(p) => row("Process", Some(format_args!("{}", p))),
        None => row("Process", None),
    }
    row("Build", Some(format_args!("VOS {}", env!("CARGO_PKG_VERSION"))));

    clear_display(&kit.fb);
    for y in 0..kit.size.h {
        let row = &canvas::back()[y * kit.size.w..][..kit.size.w];
        canvas::put(&kit.fb, kit.view.ox, kit.view.oy + y, row);
    }
}

/// One line of text, on the stack. What does not fit is cut, and ends in dots.
struct Line {
    bytes: [u8; Line::MAX],
    len: usize,
}

impl Line {
    /// More than fit beside a label.
    const MAX: usize = 100;

    fn new() -> Line {
        Line { bytes: [0; Line::MAX], len: 0 }
    }

    fn text(&self) -> &str {
        core::str::from_utf8(&self.bytes[..self.len]).unwrap_or("?")
    }
}

impl Write for Line {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        for ch in s.chars() {
            if self.len == Line::MAX {
                self.bytes[Line::MAX - 3..].fill(b'.');
                return Err(fmt::Error);
            }
            // The face has only ASCII, and a message may contain line breaks.
            self.bytes[self.len] = match ch {
                ' '..='~' => ch as u8,
                '\n' | '\t' => b' ',
                _ => b'?',
            };
            self.len += 1;
        }
        Ok(())
    }
}
