//! Windows for programs: build a `Scene`, draw it, wait for events.

use crate::sys::{self, Handle, Result};
use alloc::string::String;
use alloc::vec::Vec;
pub use vos_abi::ui::*;
use vos_abi::Error;

/// What a window will show, built up from back to front.
#[derive(Default)]
pub struct Scene {
    items: Vec<Item>,
    text: Vec<u8>,
}

impl Scene {
    pub fn new() -> Scene {
        Scene::default()
    }

    fn push(&mut self, kind: u8, colour: u8, style: u8, [x, y, w, h]: [i32; 4]) -> &mut Item {
        let c = |v: i32| v.clamp(i16::MIN as i32, i16::MAX as i32) as i16;
        let item = Item { kind, colour, style, x: c(x), y: c(y), w: c(w.max(0)), h: c(h.max(0)), ..Item::default() };
        self.items.push(item);
        let last = self.items.len() - 1;
        &mut self.items[last]
    }

    pub fn fill(&mut self, r: [i32; 4], colour: u8) {
        self.push(kind::FILL, colour, 0, r);
    }

    /// A rectangle with corners of this radius.
    pub fn round(&mut self, r: [i32; 4], radius: u8, colour: u8) {
        self.push(kind::FILL, colour, radius, r);
    }

    pub fn frame(&mut self, r: [i32; 4], thickness: u8, colour: u8) {
        self.push(kind::FRAME, colour, thickness, r);
    }

    /// A border one pixel thick with round corners.
    pub fn ring(&mut self, r: [i32; 4], radius: u8, colour: u8) {
        self.push(kind::FRAME, colour, 1, r).flags = radius;
    }

    /// A sample of a theme, whichever is chosen.
    pub fn sample(&mut self, r: [i32; 4], theme: usize, colour: u8) {
        self.push(kind::FILL, colour, 0, r).flags = theme as u8 + 1;
    }

    pub fn icon(&mut self, icon: u8, size: i32, x: i32, y: i32) {
        self.push(kind::ICON, SIGNAL, icon, [x, y, size, size]);
    }

    /// One line, cut to fit `r` and centred in its height.
    pub fn label(&mut self, style: u8, text: &str, r: [i32; 4], align: u8, colour: u8) {
        let start = self.text.len() as u32;
        // The face has printable ASCII. Anything else shows as one box.
        self.text.extend(text.chars().map(|c| if (' '..='~').contains(&c) { c as u8 } else { 0x7f }));
        let len = self.text.len() as u32 - start;
        let i = self.push(kind::TEXT, colour, style, r);
        (i.start, i.len, i.flags) = (start, len, align);
    }

    /// One line at `x`, `y`, as long as it needs to be.
    pub fn text(&mut self, style: u8, text: &str, x: i32, y: i32, colour: u8) {
        self.label(style, text, [x, y, 0, METRICS[style as usize].1], LEFT, colour);
    }
}

pub fn width(style: u8, text: &str) -> i32 {
    (text.chars().map(|c| advance(style, if (' '..='~').contains(&c) { c as u8 } else { 0x7f })).sum::<i32>() + 15) / 16
}

pub struct Window(pub Handle);

impl Window {
    pub fn open(desktop: Handle, title: &str, w: u32, h: u32) -> Result<Window> {
        sys::window(desktop, title, w, h).map(Window)
    }

    pub fn draw(&self, s: &Scene) -> Result<()> {
        sys::draw(self.0, &s.items, &s.text)
    }

    pub fn title(&self, title: &str) -> Result<()> {
        let mut title = String::from(title);
        while title.len() > MAX_TITLE {
            title.pop();
        }
        sys::title(self.0, &title)
    }

    /// The next event, or None after `timeout` microseconds.
    pub fn event(&self, timeout: u64) -> Result<Option<Event>> {
        match sys::event(self.0, timeout) {
            Ok(e) => Ok(Some(e)),
            Err(Error::TimedOut) => Ok(None),
            Err(e) => Err(e),
        }
    }
}
