//! The palette: greys, no hue. Colours are plain 0x00RRGGBB; `canvas::put`
//! converts to the display's own format at the last moment.
//!
//! Every pixel is grey, and the drawing code relies on it: one channel stands
//! for all three.

pub type Rgb = u32;

pub const BLACK: Rgb = 0;
pub const VOID: Rgb = grey(0x0d); // fields, text on light
pub const COAL: Rgb = grey(0x1e); // window and panel body
pub const SLATE: Rgb = grey(0x2a); // title bars, sidebars, cards
pub const IRON: Rgb = grey(0x3c); // buttons, hover
pub const STEEL: Rgb = grey(0x4e); // rules, selection
pub const FOG: Rgb = grey(0x9e); // secondary text
pub const ICE: Rgb = grey(0xe2); // primary text
pub const SIGNAL: Rgb = grey(0xfc); // what needs the user

pub const fn grey(v: u32) -> Rgb {
    v * 0x01_0101
}

#[inline(always)]
pub fn parts(c: Rgb) -> (u32, u32, u32) {
    ((c >> 16) & 0xff, (c >> 8) & 0xff, c & 0xff)
}
