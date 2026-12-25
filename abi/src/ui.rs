//! Windows. A program does not paint pixels: it lists what its window contains
//! and the desktop draws it, in the system's own type and greys.

/// Greys, darkest first.
pub const VOID: u8 = 0;
pub const COAL: u8 = 1;
pub const SLATE: u8 = 2;
pub const IRON: u8 = 3;
pub const STEEL: u8 = 4;
pub const FOG: u8 = 5;
pub const ICE: u8 = 6;
pub const SIGNAL: u8 = 7;
pub const COLOURS: u8 = 8;

/// Text styles.
pub const LABEL: u8 = 0;
pub const BODY: u8 = 1;
pub const INPUT: u8 = 2;
pub const HEAD: u8 = 3;
pub const FIGURE: u8 = 4;
/// For each style: height of capitals, distance between characters, and
/// distance between lines.
pub const METRICS: [(i32, i32, i32); 5] =
    [(9, 7, 16), (10, 8, 18), (12, 9, 21), (15, 11, 25), (20, 16, 33)];

/// 3D models, for `kind::MODEL`.
pub mod icon {
    pub const EMBLEM: u8 = 0;
    pub const COWL: u8 = 1;
    pub const BATARANG: u8 = 2;
    pub const SIGNAL: u8 = 3;
    pub const GRAPPLE: u8 = 4;
    pub const CAR: u8 = 5;
    pub const GARGOYLE: u8 = 6;
    pub const TOWER: u8 = 7;
    pub const CONSOLE: u8 = 8;
    pub const CAPSULE: u8 = 9;
    pub const COUNT: u8 = 10;
    pub const SIZES: [i16; 4] = [36, 64, 96, 160];
}

pub mod kind {
    /// A solid rectangle.
    pub const FILL: u8 = 0;
    /// A border, `style` pixels thick, inside the rectangle.
    pub const FRAME: u8 = 1;
    /// One line of text, its capitals centred in the height `h`. `flags` say
    /// how it sits in the width `w`, and it is cut to fit unless `w` is 0.
    pub const TEXT: u8 = 2;
    /// Model number `style`, `w` pixels in size, one of `icon::SIZES`.
    pub const MODEL: u8 = 3;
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
    /// `y`, `x` are in the body. `mods` has `DOUBLE` for a second quick click.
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
