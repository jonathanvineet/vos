//! The VOS system face.
//!
//! Outlines live in `glyphs`; this module turns them into something drawable.
//! A `Face` is one optical size: it bakes every character once at a given cap
//! height and pen weight, then setting text is just blitting coverage masks.
//!
//! The face is monospaced. That is a design decision rather than a shortcut —
//! the boot screen is an instrument readout, columns of it want to line up, and
//! a geometric monospace is what the subject calls for.
//!
//! There are two cuts. `bake` keeps the drawn proportions exactly and suits
//! large type and the splash. `bake_text` fits the strokes to the pixel grid and
//! uses unmistakable forms of 0, 1, I and the full stop; use it for anything a
//! person has to read at length.

use crate::canvas::Canvas;
use crate::glyphs::{self, Glyph, DESCENDER, FIRST, GLYPHS, X_LINE};
use crate::raster::{self, Mask, Point};
use crate::theme::Rgb;

/// Advance width as a fraction of cap height.
const ADVANCE: f32 = 0.72;
/// Glyph outlines are drawn within this width, in cap-height units.
const INK_W: f32 = 0.60;
/// Middle of a glyph, and the distance from there to its outer stems.
const MIDDLE: f32 = 0.30;
const STEM: f32 = 0.22;

/// Strokes with more points than this contain an arc.
const CURVE: usize = 6;

/// Printable ASCII, then the box that stands in for everything else.
const SLOTS: usize = GLYPHS.len() + 1;
const MISSING: usize = GLYPHS.len();

pub struct Face {
    masks: [Mask; SLOTS],
    /// Distance from one character's origin to the next, in pixels.
    pub advance: usize,
    pub cap: usize,
    /// How far ink can reach below the baseline, in pixels. Text drawn at `y`
    /// covers `y` to `y + cap + descent`.
    #[allow(dead_code)] // for the desktop
    pub descent: usize,
    /// Comfortable distance from one line to the next, in pixels.
    #[allow(dead_code)] // for the desktop
    pub line: usize,
    /// Left edge of the ink relative to the character origin, and the top edge
    /// relative to the cap line.
    bearing: i32,
}

fn round(v: f32) -> f32 {
    // Casting truncates towards zero, and some strokes start above the cap line.
    ((v + 64.5) as i32 - 64) as f32
}

/// Moves outline points onto a pixel grid for one cap height.
struct Fit {
    cap: f32,
    middle: f32,
    stem: f32,
    x_line: f32,
    descender: f32,
}

impl Fit {
    fn new(cap: f32) -> Fit {
        Fit {
            cap,
            middle: round(MIDDLE * cap),
            stem: round(STEM * cap),
            x_line: round(X_LINE * cap),
            descender: round(DESCENDER * cap),
        }
    }

    fn x(&self, x: f32) -> f32 {
        let d = x - MIDDLE;
        // Beyond the stems keep the drawn size, or W would run into its
        // neighbours wherever the stems were rounded outwards.
        if d > STEM {
            self.middle + self.stem + (d - STEM) * self.cap
        } else if d < -STEM {
            self.middle - self.stem + (d + STEM) * self.cap
        } else {
            self.middle + d * self.stem / STEM
        }
    }

    /// The cap line, x-height, baseline and descender each land on a pixel row,
    /// and what lies between them stretches to suit.
    fn y(&self, y: f32) -> f32 {
        if y < 0.0 {
            y * self.cap
        } else if y < X_LINE {
            y * self.x_line / X_LINE
        } else if y < 1.0 {
            self.x_line + (y - X_LINE) * (self.cap - self.x_line) / (1.0 - X_LINE)
        } else {
            self.cap + (y - 1.0) * (self.descender - self.cap) / (DESCENDER - 1.0)
        }
    }

    /// Fit one stroke: `out` receives the points in pixels. Returns how many.
    fn stroke(&self, line: &[Point], out: &mut [Point]) -> usize {
        for (p, o) in line.iter().zip(out.iter_mut()) {
            *o = (self.x(p.0), self.y(p.1));
        }
        // Straight stems and bars go exactly onto one column or row.
        for i in 1..line.len() {
            if line[i - 1].0 == line[i].0 {
                out[i - 1].0 = round(out[i - 1].0);
                out[i].0 = out[i - 1].0;
            }
            if line[i - 1].1 == line[i].1 {
                out[i - 1].1 = round(out[i - 1].1);
                out[i].1 = out[i - 1].1;
            }
        }
        // The pen's coverage adds up where its discs overlap, so the many short
        // steps of a small curve would come out bolder than a stem. Keep them
        // about a pixel apart, and never drop the end of a straight run.
        if line.len() <= CURVE {
            return line.len();
        }
        let straight = |i: usize| line[i - 1].0 == line[i].0 || line[i - 1].1 == line[i].1;
        let last = line.len() - 1;
        let mut n = 1;
        for i in 1..=last {
            let (dx, dy) = (out[i].0 - out[n - 1].0, out[i].1 - out[n - 1].1);
            if i == last || straight(i) || straight(i + 1) || dx * dx + dy * dy >= 1.0 {
                out[n] = out[i];
                n += 1;
            }
        }
        n
    }
}

/// Bake one character. `pad` is the distance from the mask's corner to the
/// glyph's origin.
fn bake_glyph(glyph: Glyph, cap: f32, weight: f32, pad: f32, fit: Option<&Fit>) -> Mask {
    if glyph.is_empty() {
        return Mask::EMPTY;
    }
    let mut points = [(0.0f32, 0.0f32); 256];
    let mut refs: [&[Point]; 8] = [&[]; 8];
    let mut rest = &mut points[..];
    let mut n = 0;
    // Only characters that reach below the baseline pay for the extra rows.
    let mut bottom = cap;

    for line in glyph.iter().take(refs.len()) {
        let len = line.len().min(rest.len());
        let (out, tail) = rest.split_at_mut(len);
        rest = tail;
        let used = match fit {
            Some(f) => f.stroke(&line[..len], out),
            None => {
                for (p, o) in line.iter().zip(out.iter_mut()) {
                    *o = (p.0 * cap, p.1 * cap);
                }
                len
            }
        };
        let out = &mut out[..used];
        for o in out.iter_mut() {
            bottom = bottom.max(o.1);
            *o = (pad + o.0, pad + o.1);
        }
        refs[n] = out;
        n += 1;
    }

    // Fitted glyphs start further in, and rounding can widen them.
    let (right, below) = if fit.is_some() { (2.5, 1.5) } else { (0.0, 0.0) };
    let w = (INK_W * cap + weight + 2.0 + right) as usize;
    let h = (bottom + weight + 2.0 + below) as usize;
    raster::bake_strokes(&refs[..n], weight, w, h)
}

impl Face {
    /// Bake every character at `cap` pixels tall with a pen `weight` pixels
    /// wide, exactly as drawn. Costs a few milliseconds once; free thereafter.
    pub fn bake(cap: usize, weight: f32) -> Face {
        let pad = weight * 0.5 + 1.0;
        Self::build(cap, weight, pad, None)
    }

    /// Like `bake`, but fitted to the pixel grid, for text.
    #[allow(dead_code)] // for the desktop
    pub fn bake_text(cap: usize, weight: f32) -> Face {
        // Whole positions in the glyph fall on pixel centres.
        let pad = (weight * 0.5 + 1.0) as i32 as f32 + 1.5;
        Self::build(cap, weight, pad, Some(&Fit::new(cap as f32)))
    }

    fn build(cap: usize, weight: f32, pad: f32, fit: Option<&Fit>) -> Face {
        let capf = cap as f32;
        let mut masks = [Mask::EMPTY; SLOTS];
        for (i, mask) in masks.iter_mut().enumerate() {
            let mut glyph = GLYPHS.get(i).copied().unwrap_or(glyphs::MISSING);
            if fit.is_none() {
                glyph = glyphs::display(FIRST + i as u8).unwrap_or(glyph);
            }
            *mask = bake_glyph(glyph, capf, weight, pad, fit);
        }

        Face {
            masks,
            advance: (ADVANCE * capf) as usize,
            cap,
            descent: ((DESCENDER - 1.0) * capf + weight * 0.5 + 1.0) as usize,
            line: cap * 3 / 2 + 3,
            bearing: -(pad as i32),
        }
    }

    /// Which mask shows `ch`. Anything but printable ASCII gets the box.
    fn slot(ch: char) -> usize {
        (ch as usize).checked_sub(FIRST as usize).filter(|&i| i < MISSING).unwrap_or(MISSING)
    }

    /// The mask for one byte of text, and where its corner goes relative to the
    /// character's origin.
    pub fn glyph(&self, b: u8) -> (&Mask, i32) {
        (&self.masks[Self::slot(b as char)], self.bearing)
    }

    /// Width of `text` when set with `track` extra pixels between characters.
    pub fn width(&self, text: &str, track: i32) -> i32 {
        let n = text.chars().count() as i32;
        if n == 0 {
            return 0;
        }
        n * (self.advance as i32 + track) - track
    }

    /// Set `text` with its origin at (`x`, `y`); `y` is the cap line.
    pub fn draw(&self, c: &Canvas, text: &str, x: i32, y: i32, track: i32, col: Rgb, a: f32) {
        let mut pen = x;
        for ch in text.chars() {
            let m = &self.masks[Self::slot(ch)];
            if m.w != 0 {
                c.mask(m, pen + self.bearing, y + self.bearing, col, a);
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
