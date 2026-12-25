//! Type. `tools/gen_art.py` draws every character ahead of time, at each size and
//! at four positions within a pixel, so that letters sit where they should and not
//! where the nearest pixel is. Here they are only looked up.
//!
//! How wide each one is lives in `vos_abi::ui`, because programs need it too.

use vos_abi::ui;

static DATA: &[u8] = include_bytes!("../art/type.bin");

/// Printable ASCII, then the box that stands for anything else.
const CHARS: usize = 96;
const PHASES: usize = 4;
const HEADER: usize = ui::STYLES as usize * PHASES * CHARS * 8;

/// One character's coverage, and where its corner goes relative to the start of
/// the character and the top of the capitals.
pub struct Glyph {
    pub w: usize,
    pub h: usize,
    pub x: i32,
    pub y: i32,
    pub bits: &'static [u8],
}

/// `quarter` is how many quarters of a pixel past a whole one it begins.
pub fn glyph(style: u8, quarter: usize, byte: u8) -> Glyph {
    let c = (byte as usize).wrapping_sub(0x20).min(CHARS - 1);
    let at = ((style as usize * PHASES + quarter % PHASES) * CHARS + c) * 8;
    let e: &[u8; 8] = DATA[at..at + 8].first_chunk().expect("eight bytes");
    let (w, h) = (e[4] as usize, e[5] as usize);
    let from = HEADER + u32::from_le_bytes([e[0], e[1], e[2], e[3]]) as usize;
    Glyph { w, h, x: e[6] as i8 as i32, y: e[7] as i8 as i32, bits: &DATA[from..from + w * h] }
}
