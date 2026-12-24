//! The VOS system face.
//!
//! Outlines live in `glyphs`; this module turns them into something drawable.
//! A `Face` is one optical size: it bakes every character once at a given cap
//! height and pen weight, then setting text is just blitting coverage masks.
//!
//! The face is monospaced. That is a design decision rather than a shortcut —
//! the boot screen is an instrument readout, columns of it want to line up, and
//! a geometric monospace is what the subject calls for.

use crate::canvas::Canvas;
use crate::glyphs::{strokes, CHARSET};
use crate::raster::{self, Mask, Point};
use crate::theme::Rgb;

/// Advance width as a fraction of cap height.
const ADVANCE: f32 = 0.72;
/// Glyph outlines are drawn within this width, in cap-height units.
const INK_W: f32 = 0.60;

pub struct Face {
    masks: [Mask; 64],
    /// Distance from one character's origin to the next, in pixels.
    pub advance: usize,
    pub cap: usize,
    /// Left edge of the ink relative to the character origin.
    bearing: i32,
}

impl Face {
    /// Bake every character at `cap` pixels tall with a pen `weight` pixels
    /// wide. Costs a few milliseconds once; free thereafter.
    pub fn bake(cap: usize, weight: f32) -> Face {
        let capf = cap as f32;
        let pad = weight * 0.5 + 1.0;
        let bw = (INK_W * capf + weight + 2.0) as usize;
        let bh = (capf + weight + 2.0) as usize;

        let mut masks = [Mask::EMPTY; 64];
        let mut scaled = [(0.0f32, 0.0f32); 256];
        let mut refs: [&[Point]; 8] = [&[]; 8];

        for (i, ch) in CHARSET.iter().enumerate() {
            if i >= masks.len() {
                break;
            }
            let polys = strokes(*ch);
            if polys.is_empty() {
                continue;
            }

            let mut used = 0usize;
            let mut n = 0usize;
            for p in polys.iter().take(refs.len()) {
                let start = used;
                for pt in p.iter() {
                    if used >= scaled.len() {
                        break;
                    }
                    scaled[used] = (pad + pt.0 * capf, pad + pt.1 * capf);
                    used += 1;
                }
                // Safety: `scaled` outlives the bake call below and the slices
                // it hands out are disjoint.
                refs[n] = unsafe {
                    core::slice::from_raw_parts(scaled.as_ptr().add(start), used - start)
                };
                n += 1;
            }

            masks[i] = raster::bake_strokes(&refs[..n], weight, bw, bh);
        }

        Face {
            masks,
            advance: (ADVANCE * capf) as usize,
            cap,
            bearing: -(pad as i32),
        }
    }

    fn index(ch: u8) -> Option<usize> {
        let c = ch.to_ascii_uppercase();
        CHARSET.iter().position(|&g| g == c)
    }

    /// Width of `text` when set with `track` extra pixels between characters.
    pub fn width(&self, text: &str, track: i32) -> i32 {
        if text.is_empty() {
            return 0;
        }
        text.len() as i32 * (self.advance as i32 + track) - track
    }

    /// Set `text` with its origin at (`x`, `y`); `y` is the cap line.
    pub fn draw(&self, c: &Canvas, text: &str, x: i32, y: i32, track: i32, col: Rgb, a: f32) {
        let mut pen = x;
        for ch in text.bytes() {
            if let Some(i) = Self::index(ch) {
                let m = self.masks[i];
                if m.w != 0 {
                    c.mask(&m, pen + self.bearing, y + self.bearing, col, a);
                }
            }
            pen += self.advance as i32 + track;
        }
    }

    /// Set `text` centred on `cx`.
    pub fn draw_centered(&self, c: &Canvas, text: &str, cx: i32, y: i32, track: i32, col: Rgb, a: f32) {
        self.draw(c, text, cx - self.width(text, track) / 2, y, track, col, a);
    }

    /// Set `text` with its right edge at `x`.
    pub fn draw_right(&self, c: &Canvas, text: &str, x: i32, y: i32, track: i32, col: Rgb, a: f32) {
        self.draw(c, text, x - self.width(text, track), y, track, col, a);
    }
}
