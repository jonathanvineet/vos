//! What the screen says when the kernel cannot go on.
//!
//! This runs from the panic handler and from fatal exceptions, when nothing can
//! be relied on: it takes no locks, allocates nothing, and uses only what
//! `prepare` baked during boot. Before that it does nothing, and the report is
//! on the serial port alone.

use crate::art;
use crate::canvas::{clear_display, Canvas, Shared, View};
use crate::font::Face;
use crate::limine::Framebuffer;
use crate::raster::Mask;
use crate::theme;
use core::cell::UnsafeCell;
use core::fmt::{self, Write};
use core::sync::atomic::{AtomicBool, Ordering};

struct Kit {
    fb: Framebuffer,
    size: (usize, usize),
    offset: (usize, usize),
    emblem: Mask,
    head: Face,
    body: Face,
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

/// Bake what `show` needs. Call once, during boot.
pub fn prepare(fb: &Framebuffer, c: &Canvas, view: &View, head: &Face, body: &Face) {
    let kit = Kit {
        fb: *fb,
        size: (c.w, c.h),
        offset: (view.ox, view.oy),
        emblem: art::bake_emblem(240),
        head: head.clone(),
        body: body.clone(),
    };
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
    let c = Canvas { w: kit.size.0, h: kit.size.1 };
    let view = View { ox: kit.offset.0, oy: kit.offset.1 };
    crate::canvas::back().fill(theme::VOID);

    // Laid out for 1280 x 800, and kept in the middle of anything else.
    let mid = c.w as i32 / 2;
    let y0 = (c.h as i32 - 800) / 2;
    c.mask(&kit.emblem, mid - 120, y0 + 200 - kit.emblem.h as i32 / 2, theme::STEEL, 1.0);
    kit.head.draw_centered(&c, "VOS has stopped", mid, y0 + 320, 1, theme::SIGNAL, 1.0);
    for (y, line) in [
        (356, "Something went wrong in the system itself. Unsaved work may be lost."),
        (380, "Hold the power button to turn off, then start again."),
    ] {
        kit.body.draw_centered(&c, line, mid, y0 + y, 1, theme::ICE, 1.0);
    }

    let (left, right) = (mid - 384, mid + 384);
    c.rect(left, y0 + 432, right - left, 1, theme::STEEL, 1.0);
    let mut y = y0 + 452;
    let mut row = |label: &str, value: Option<fmt::Arguments>| {
        let mut line = Line::new();
        // Formatting can only fail by running out of room, which `Line` shows.
        let _ = line.write_fmt(value.unwrap_or(format_args!("-")));
        kit.body.draw(&c, label, left, y, 1, theme::FOG, 1.0);
        kit.body.draw_right(&c, line.text(), right, y, 1, theme::ICE, 1.0);
        y += kit.body.line as i32 + 4;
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
    c.present(&kit.fb, &view);
}

/// One line of text, on the stack. What does not fit is cut, and ends in dots.
struct Line {
    bytes: [u8; Line::MAX],
    len: usize,
}

impl Line {
    /// As many characters as fit beside the widest label.
    const MAX: usize = 80;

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
