//! Windows. A program does not paint pixels: it lists what its window contains
//! and the desktop draws it, in the system's own type and colours.

/// From dark to light. The theme decides what they look like.
pub const VOID: u8 = 0;
pub const COAL: u8 = 1;
pub const SLATE: u8 = 2;
pub const IRON: u8 = 3;
pub const STEEL: u8 = 4;
pub const FOG: u8 = 5;
pub const ICE: u8 = 6;
pub const SIGNAL: u8 = 7;
/// The theme's own colour: what Enter means, what is on. Dark text goes on it.
pub const ACCENT: u8 = 8;
pub const COLOURS: u8 = 9;

/// Text styles.
pub const LABEL: u8 = 0;
pub const BODY: u8 = 1;
pub const INPUT: u8 = 2;
pub const HEAD: u8 = 3;
pub const FIGURE: u8 = 4;
/// Every character equally wide, `CELL` pixels: for code, paths and tables.
pub const MONO: u8 = 5;
pub const CELL: i32 = 8;
/// Like `BODY`, heavier: for titles.
pub const STRONG: u8 = 6;
pub const STYLES: u8 = 7;
/// For each style: height of capitals, and distance between lines.
pub use crate::advance::METRICS;
use crate::advance::ADVANCE;

/// Distance from the start of one character to the next, in sixteenths of a pixel.
pub fn advance(style: u8, byte: u8) -> i32 {
    let row = &ADVANCE[style as usize];
    row[(byte as usize).wrapping_sub(0x20).min(row.len() - 1)] as i32
}

/// How wide a line is, in whole pixels.
pub fn measure(style: u8, text: &[u8]) -> i32 {
    (text.iter().map(|&b| advance(style, b)).sum::<i32>() + 15) / 16
}

/// How many characters from the start of `text` fit in `width` pixels.
pub fn fitting(style: u8, text: &[u8], width: i32) -> usize {
    let mut at = 0;
    text.iter().take_while(|&&b| { at += advance(style, b); at <= width * 16 }).count()
}

/// Pictures, for `kind::ICON`.
pub mod icon {
    pub const EMBLEM: u8 = 0;
    pub const SHIELD: u8 = 1;
    pub const EDITOR: u8 = 2;
    pub const BELL: u8 = 3;
    pub const WINDOWS: u8 = 4;
    pub const APPS: u8 = 5;
    pub const MONITOR: u8 = 6;
    pub const WARNING: u8 = 7;
    pub const TERMINAL: u8 = 8;
    pub const FILES: u8 = 9;
    pub const SETTINGS: u8 = 10;
    pub const CALCULATOR: u8 = 11;
    pub const CLOCK: u8 = 12;
    pub const TRASH: u8 = 13;
    pub const COUNT: u8 = 14;
    pub const SIZES: [i16; 6] = [20, 32, 44, 64, 96, 128];
}

/// Roundest corner there is, in pixels.
pub const MAX_RADIUS: u8 = 20;

pub mod kind {
    /// A solid rectangle with corners of radius `style`. With `flags` it is a
    /// sample of theme `flags - 1`, whichever is chosen, and has no round corners.
    pub const FILL: u8 = 0;
    /// A border, `style` pixels thick, inside the rectangle, whose corners have
    /// radius `flags`.
    pub const FRAME: u8 = 1;
    /// One line of text, its capitals centred in the height `h`. `flags` say
    /// how it sits in the width `w`, and it is cut to fit unless `w` is 0.
    pub const TEXT: u8 = 2;
    /// Picture number `style`, `w` pixels in size, one of `icon::SIZES`.
    pub const ICON: u8 = 3;
    pub const COUNT: u8 = 4;
}

/// `flags` for text.
pub const LEFT: u8 = 0;
pub const RIGHT: u8 = 1;
pub const CENTRE: u8 = 2;

/// One thing in a window. Positions are pixels from the top left of its body.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Item {
    pub kind: u8,
    pub colour: u8,
    pub style: u8,
    pub flags: u8,
    pub x: i16,
    pub y: i16,
    pub w: i16,
    pub h: i16,
    /// For text: where it is in the text passed along with the items.
    pub start: u32,
    pub len: u32,
}

const _: () = assert!(core::mem::size_of::<Item>() == 20);

pub const MAX_ITEMS: usize = 2048;
pub const MAX_TEXT: usize = 32 * 1024;
/// Most that one window's items may cover together, in pixels, with each
/// character counted as `CHARACTER`. It bounds the time drawing can take.
pub const MAX_AREA: u64 = 6_000_000;
pub const CHARACTER: u64 = 150;
pub const MAX_TITLE: usize = 120;

pub mod event {
    /// `code` is a character or one of `key`. Sent when pressed or repeating.
    pub const KEY: u32 = 1;
    /// A button went down at `x`, `y`: `code` is 1 left, 2 right, 4 middle, and
    /// `y`, `x` are in the body. `mods` has `DOUBLE` for a second quick click,
    /// and the keys that are held.
    pub const PRESS: u32 = 2;
    pub const RELEASE: u32 = 3;
    /// The pointer moved. `code` is the buttons held.
    pub const MOVE: u32 = 4;
    /// `y` is the number of steps, positive towards the user.
    pub const WHEEL: u32 = 5;
    /// The body is now `x` by `y`. Always the first event.
    pub const SIZE: u32 = 6;
    /// `code` is 1 when the window gains the keyboard, 0 when it loses it.
    pub const FOCUS: u32 = 7;
    /// The user wants the window closed. Exiting is up to the program.
    pub const CLOSE: u32 = 8;
}

/// Codes of keys that are not characters.
pub mod key {
    pub const ENTER: u32 = 0x100;
    pub const ESCAPE: u32 = 0x101;
    pub const BACKSPACE: u32 = 0x102;
    pub const TAB: u32 = 0x103;
    pub const DELETE: u32 = 0x104;
    pub const UP: u32 = 0x105;
    pub const DOWN: u32 = 0x106;
    pub const LEFT: u32 = 0x107;
    pub const RIGHT: u32 = 0x108;
    pub const HOME: u32 = 0x109;
    pub const END: u32 = 0x10a;
    pub const PAGE_UP: u32 = 0x10b;
    pub const PAGE_DOWN: u32 = 0x10c;
    /// F1. The others follow.
    pub const F1: u32 = 0x111;
}

/// Bits of `Event::mods`.
pub const SHIFT: u32 = 1;
pub const CTRL: u32 = 2;
pub const ALT: u32 = 4;
pub const DOUBLE: u32 = 8;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Event {
    pub kind: u32,
    pub code: u32,
    pub mods: u32,
    pub x: i32,
    pub y: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct WindowArgs {
    pub title: u64,
    pub title_len: u64,
    /// Wanted size of the body. The desktop may give another.
    pub w: u32,
    pub h: u32,
}
