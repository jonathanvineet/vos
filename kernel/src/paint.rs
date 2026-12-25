//! Drawing for the desktop. Everything goes to the back buffer and is clipped
//! to one rectangle, so only what changed has to be drawn again.

use crate::canvas::{self, View, MAX_W};
use crate::font::Face;
use crate::limine::Framebuffer;
use crate::raster::Mask;
use crate::sprite::Sprite;
use crate::theme::{self, Rgb};
use alloc::vec::Vec;
use vos_abi::ui;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

pub const fn rect(x: i32, y: i32, w: i32, h: i32) -> Rect {
    Rect { x, y, w, h }
}

impl Rect {
    pub fn right(&self) -> i32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> i32 {
        self.y + self.h
    }
    pub fn is_empty(&self) -> bool {
        self.w <= 0 || self.h <= 0
    }
    pub fn has(&self, x: i32, y: i32) -> bool {
        x >= self.x && y >= self.y && x < self.right() && y < self.bottom()
    }
    pub fn covers(&self, o: &Rect) -> bool {
        o.x >= self.x && o.y >= self.y && o.right() <= self.right() && o.bottom() <= self.bottom()
    }
    pub fn and(&self, o: &Rect) -> Rect {
        let (x, y) = (self.x.max(o.x), self.y.max(o.y));
        rect(x, y, self.right().min(o.right()) - x, self.bottom().min(o.bottom()) - y)
    }
    pub fn or(&self, o: &Rect) -> Rect {
        let (x, y) = (self.x.min(o.x), self.y.min(o.y));
        rect(x, y, self.right().max(o.right()) - x, self.bottom().max(o.bottom()) - y)
    }
    pub fn inset(&self, n: i32) -> Rect {
        rect(self.x + n, self.y + n, self.w - 2 * n, self.h - 2 * n)
    }
}

/// The five text styles, in the order of `ui::METRICS`.
pub struct Type {
    pub faces: [Face; 5],
}

impl Type {
    pub fn bake() -> Type {
        let pen = [1.15, 1.2, 1.3, 1.7, 2.2];
        let faces = core::array::from_fn(|i| Face::bake_text(ui::METRICS[i].0 as usize, pen[i]));
        Type { faces }
    }
}

pub fn width(style: u8, chars: usize) -> i32 {
    ui::METRICS[style as usize].1 * chars as i32
}

pub fn colour(c: u8) -> Rgb {
    [
        theme::VOID,
        theme::COAL,
        theme::SLATE,
        theme::IRON,
        theme::STEEL,
        theme::FOG,
        theme::ICE,
        theme::SIGNAL,
    ][c as usize]
}

pub struct Painter<'a> {
    pub w: i32,
    pub clip: Rect,
    pub fonts: &'a Type,
}

impl Painter<'_> {
    /// The part of `r` that will show, and the back buffer.
    fn rows(&self, r: Rect) -> (Rect, &'static mut [Rgb]) {
        (r.and(&self.clip), canvas::back())
    }

    pub fn ground(&self) {
        let (r, back) = self.rows(self.clip);
        let bg = canvas::bg();
        for y in r.y..r.bottom() {
            let at = (y * self.w + r.x) as usize;
            back[at..at + r.w as usize].copy_from_slice(&bg[at..at + r.w as usize]);
        }
    }

    pub fn fill(&self, r: Rect, c: u8) {
        let (r, back) = self.rows(r);
        if r.is_empty() {
            return;
        }
        for y in r.y..r.bottom() {
            let at = (y * self.w + r.x) as usize;
            back[at..at + r.w as usize].fill(colour(c));
        }
    }

    pub fn frame(&self, r: Rect, t: i32, c: u8) {
        self.fill(rect(r.x, r.y, r.w, t), c);
        self.fill(rect(r.x, r.bottom() - t, r.w, t), c);
        self.fill(rect(r.x, r.y + t, t, r.h - 2 * t), c);
        self.fill(rect(r.right() - t, r.y + t, t, r.h - 2 * t), c);
    }

    /// Halve the brightness of everything drawn so far within `r`.
    pub fn dim(&self, r: Rect) {
        let (r, back) = self.rows(r);
        if r.is_empty() {
            return;
        }
        for y in r.y..r.bottom() {
            let at = (y * self.w + r.x) as usize;
            for p in &mut back[at..at + r.w as usize] {
                *p = (*p >> 1) & 0x7f7f7f;
            }
        }
    }

    pub fn mask(&self, m: &Mask, x: i32, y: i32, c: u8) {
        let (r, back) = self.rows(rect(x, y, m.w as i32, m.h as i32));
        if r.is_empty() {
            return;
        }
        // Text is grey on grey, so one channel stands for all three.
        let grey = (colour(c) & 0xff) as i32;
        let data = m.data();
        for yy in r.y..r.bottom() {
            let from = (yy - y) as usize * m.w + (r.x - x) as usize;
            let at = (yy * self.w + r.x) as usize;
            let n = r.w as usize;
            for (p, &a) in back[at..at + n].iter_mut().zip(&data[from..from + n]) {
                if a != 0 {
                    let old = (*p & 0xff) as i32;
                    *p = (old + (grey - old) * (a as i32 + 1) / 256) as u32 * 0x010101;
                }
            }
        }
    }

    pub fn sprite(&self, s: &Sprite, x: i32, y: i32) {
        let (r, back) = self.rows(rect(x, y, s.w as i32, s.h as i32));
        if r.is_empty() {
            return;
        }
        for yy in r.y..r.bottom() {
            let from = (yy - y) as usize * s.w + (r.x - x) as usize;
            let at = (yy * self.w + r.x) as usize;
            for i in 0..r.w as usize {
                let a = s.alpha[from + i] as i32;
                if a != 0 {
                    let p = &mut back[at + i];
                    let old = (*p & 0xff) as i32;
                    *p = (old + (s.grey[from + i] as i32 - old) * (a + 1) / 256) as u32 * 0x010101;
                }
            }
        }
    }

    /// Text with its origin at `x` and its cap line at `y`.
    pub fn text(&self, style: u8, text: &[u8], x: i32, y: i32, c: u8) {
        let face = &self.fonts.faces[style as usize];
        let step = ui::METRICS[style as usize].1;
        if y + face.cap as i32 + face.descent as i32 + 2 < self.clip.y || y - 4 > self.clip.bottom() {
            return;
        }
        // Start and stop near the clip: a line can be far longer than it.
        let first = ((self.clip.x - x) / step - 1).max(0) as usize;
        let last = ((self.clip.right() - x) / step + 2).max(0) as usize;
        for (i, &b) in text.iter().enumerate().take(last).skip(first) {
            let (m, bearing) = face.glyph(b);
            if m.w != 0 {
                self.mask(m, x + i as i32 * step + bearing, y + bearing, c);
            }
        }
    }

    /// One line of text within `r`, vertically centred on its capitals, and cut
    /// off with "..." if it does not fit. A width of 0 means unlimited.
    pub fn label(&self, style: u8, text: &[u8], r: Rect, align: u8, c: u8) {
        let (cap, step, _) = ui::METRICS[style as usize];
        let y = r.y + (r.h - cap) / 2;
        let fits = if r.w > 0 { (r.w / step) as usize } else { usize::MAX };
        if text.len() > fits {
            let keep = fits.saturating_sub(3);
            self.text(style, &text[..keep], r.x, y, c);
            self.text(style, &b"..."[..fits.min(3)], r.x + width(style, keep), y, c);
            return;
        }
        let w = width(style, text.len());
        let x = match align {
            ui::RIGHT => r.right() - w,
            ui::CENTRE => r.x + (r.w - w) / 2,
            _ => r.x,
        };
        self.text(style, text, x, y, c);
    }
}

/// The pointer. It is never in the back buffer: it goes on top while pixels are
/// on their way to the screen, so it cannot flicker or leave anything behind.
pub struct Pointer {
    pub x: i32,
    pub y: i32,
    pub fill: Mask,
    pub outline: Mask,
    /// Where in the masks the point is.
    pub hot: (i32, i32),
}

impl Pointer {
    pub fn new(shape: crate::marks::Cursor, x: i32, y: i32) -> Pointer {
        let (fill, outline, hot) = crate::marks::cursor(shape);
        Pointer { x, y, fill, outline, hot }
    }

    pub fn area(&self) -> Rect {
        let (w, h) = (self.fill.w.max(self.outline.w), self.fill.h.max(self.outline.h));
        rect(self.x - self.hot.0, self.y - self.hot.1, w as i32, h as i32)
    }

    fn over(&self, row: &mut [Rgb], from: i32, y: i32) {
        let a = self.area();
        for (m, c) in [(&self.outline, theme::VOID), (&self.fill, theme::SIGNAL)] {
            let line = y - a.y;
            if line < 0 || line >= m.h as i32 {
                continue;
            }
            let data = &m.data()[line as usize * m.w..][..m.w];
            for (i, &v) in data.iter().enumerate() {
                let at = a.x + i as i32 - from;
                if v != 0 && at >= 0 && (at as usize) < row.len() {
                    let old = (row[at as usize] & 0xff) as i32;
                    let new = old + ((c & 0xff) as i32 - old) * (v as i32 + 1) / 256;
                    row[at as usize] = new as u32 * 0x010101;
                }
            }
        }
    }
}

/// Copy part of the back buffer to the display, with the pointer on top.
pub fn present(fb: &Framebuffer, view: &View, size: (i32, i32), r: Rect, pointer: &Pointer) {
    let r = r.and(&rect(0, 0, size.0, size.1));
    if r.is_empty() {
        return;
    }
    let back = canvas::back();
    let mut line = [0; MAX_W];
    let line = &mut line[..r.w as usize];
    let p = pointer.area();
    for y in r.y..r.bottom() {
        let at = (y * size.0 + r.x) as usize;
        line.copy_from_slice(&back[at..at + r.w as usize]);
        if y >= p.y && y < p.bottom() {
            pointer.over(line, r.x, y);
        }
        canvas::put(fb, view.ox + r.x as usize, view.oy + y as usize, line);
    }
}

/// Parts of the screen that must be drawn again.
#[derive(Default)]
pub struct Damage(Vec<Rect>);

impl Damage {
    pub fn add(&mut self, mut r: Rect) {
        if r.is_empty() {
            return;
        }
        // Merge whatever overlaps, so nothing is drawn twice.
        while let Some(i) = self.0.iter().position(|o| !o.and(&r).is_empty()) {
            r = r.or(&self.0.swap_remove(i));
        }
        self.0.push(r);
        if self.0.len() > 12 {
            let all = self.0.iter().fold(self.0[0], |a, b| a.or(b));
            self.0.clear();
            self.0.push(all);
        }
    }

    pub fn take(&mut self) -> Vec<Rect> {
        core::mem::take(&mut self.0)
    }
}
