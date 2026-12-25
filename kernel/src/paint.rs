//! Drawing for the desktop. Everything is clipped to one rectangle, so only what
//! changed has to be drawn again.

use crate::canvas::{self, blend, View, MAX_W};
use crate::font;
use crate::limine::Framebuffer;
use crate::marks;
use crate::raster::Mask;
use crate::sprite::{self, Sprite};
use crate::theme::{self, Pixel, GLOW, PARTS};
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
    /// With the room its shadow takes.
    pub fn shaded(&self) -> Rect {
        if self.is_empty() {
            return *self;
        }
        rect(self.x - SOFT, self.y - SOFT + DROP, self.w + 2 * SOFT, self.h + 2 * SOFT).or(self)
    }
}

/// How far a shadow reaches past what casts it, and how much lower it lies.
const SOFT: i32 = 26;
const DROP: i32 = 8;

pub fn width(style: u8, text: &[u8]) -> i32 {
    ui::measure(style, text)
}

/// Height of a style's capitals.
pub fn cap(style: u8) -> i32 {
    ui::METRICS[style as usize].0
}

pub fn colour(c: u8) -> Pixel {
    [
        theme::VOID,
        theme::COAL,
        theme::SLATE,
        theme::IRON,
        theme::STEEL,
        theme::FOG,
        theme::ICE,
        theme::SIGNAL,
        theme::ACCENT,
    ][c as usize]
}

/// An 8-bit coverage as the 0..=256 that blending uses, so that full is full.
#[inline(always)]
fn level(a: u8) -> u32 {
    a as u32 + (a >> 7) as u32
}

pub struct Painter {
    /// Width of the picture.
    pub w: i32,
    pub clip: Rect,
    /// Draw into `canvas::layer` instead of `canvas::back`.
    pub apart: bool,
}

/// The pixels under a window's corners, to round them after it is drawn.
pub struct Corners([Pixel; 4 * (Corners::MAX * Corners::MAX)]);

impl Corners {
    const MAX: usize = 12;
}

impl Painter {
    pub fn new(w: i32, clip: Rect) -> Painter {
        Painter { w, clip, apart: false }
    }

    /// The same, but only within `r`.
    pub fn within(&self, r: &Rect) -> Painter {
        Painter { clip: self.clip.and(r), ..*self }
    }

    fn pixels(&self) -> &'static mut [Pixel] {
        if self.apart { canvas::layer() } else { canvas::back() }
    }

    fn hidden(&self, r: Rect) -> bool {
        r.and(&self.clip).is_empty()
    }

    /// The part of row `y` from `x0` to `x1` that is within the clip. `y` must be.
    fn span(&self, y: i32, x0: i32, x1: i32) -> &'static mut [Pixel] {
        let (a, b) = (x0.max(self.clip.x), x1.min(self.clip.right()));
        let at = (y * self.w) as usize;
        if a >= b { &mut [] } else { &mut self.pixels()[at + a as usize..at + b as usize] }
    }

    fn rows(&self, r: Rect) -> core::ops::Range<i32> {
        r.y.max(self.clip.y)..r.bottom().min(self.clip.bottom())
    }

    fn dot(&self, x: i32, y: i32, grey: Pixel, a: u32) {
        if self.clip.has(x, y) {
            blend(&mut self.pixels()[(y * self.w + x) as usize], grey, a);
        }
    }

    pub fn ground(&self) {
        let r = self.clip;
        let (to, bg) = (self.pixels(), canvas::bg());
        for y in r.y..r.bottom() {
            let at = (y * self.w + r.x) as usize;
            to[at..at + r.w as usize].copy_from_slice(&bg[at..at + r.w as usize]);
        }
    }

    pub fn fill(&self, r: Rect, c: u8) {
        for y in self.rows(r) {
            self.span(y, r.x, r.right()).fill(colour(c));
        }
    }

    /// Fill `r`, whose corners are round, `a` of 256 opaque.
    pub fn glass(&self, r: Rect, radius: i32, c: u8, a: u32) {
        if self.hidden(r) {
            return;
        }
        let grey = colour(c);
        let n = radius.min(r.w / 2).min(r.h / 2).max(0);
        let corner = marks::corner(n as usize);
        for y in self.rows(r) {
            let deep = (y - r.y).min(r.bottom() - 1 - y);
            let row = if deep < n { &corner[(deep * n) as usize..((deep + 1) * n) as usize] } else { &[] };
            for (i, &v) in row.iter().enumerate() {
                let part = level(v) * a >> 8;
                self.dot(r.x + i as i32, y, grey, part);
                self.dot(r.right() - 1 - i as i32, y, grey, part);
            }
            let k = row.len() as i32;
            let middle = self.span(y, r.x + k, r.right() - k);
            if a >= 256 {
                middle.fill(colour(c));
            } else {
                canvas::tint_row(middle, grey, a);
            }
        }
    }

    /// A sample of theme `i`, whichever is chosen.
    pub fn sample(&self, r: Rect, i: usize, c: u8) {
        for y in self.rows(r) {
            self.span(y, r.x, r.right()).fill(theme::as_in(i, colour(c)));
        }
    }

    pub fn round(&self, r: Rect, radius: i32, c: u8) {
        self.glass(r, radius, c, 256);
    }

    /// A border `t` pixels thick inside `r`, `a` of 256 opaque.
    pub fn ring(&self, r: Rect, radius: i32, t: i32, c: u8, a: u32) {
        if self.hidden(r) || t <= 0 {
            return;
        }
        let grey = colour(c);
        let n = radius.min(r.w / 2).min(r.h / 2).max(0);
        let inner = (n - t).max(0);
        let (outside, inside) = (marks::corner(n as usize), marks::corner(inner as usize));
        for y in self.rows(r) {
            let deep = (y - r.y).min(r.bottom() - 1 - y);
            if deep < n {
                for i in 0..n {
                    let (u, v) = (i - t, deep - t);
                    let hole = match (u >= 0 && v >= 0, u < inner && v < inner) {
                        (false, _) => 0,
                        (true, true) => inside[(v * inner + u) as usize],
                        (true, false) => 255,
                    };
                    let part = level(outside[(deep * n + i) as usize].saturating_sub(hole)) * a >> 8;
                    self.dot(r.x + i, y, grey, part);
                    self.dot(r.right() - 1 - i, y, grey, part);
                }
            }
            let k = if deep < n { n } else { 0 };
            if deep < t {
                canvas::tint_row(self.span(y, r.x + k, r.right() - k), grey, a);
            } else if k == 0 {
                canvas::tint_row(self.span(y, r.x, r.x + t), grey, a);
                canvas::tint_row(self.span(y, r.right() - t, r.right()), grey, a);
            }
        }
    }

    /// Light that spreads outwards from the edge of `r`.
    pub fn halo(&self, r: Rect, radius: i32, reach: i32, a: u32) {
        for i in 1..=reach {
            let left = (reach + 1 - i) as u32;
            let n = (reach + 1) as u32;
            self.ring(r.inset(-i), radius + i, 1, ui::ACCENT, a * left * left / (n * n));
        }
    }

    /// A round light about `x`, `y`.
    pub fn glow(&self, x: i32, y: i32, reach: i32, a: u32) {
        let full = reach * reach;
        let r = rect(x - reach, y - reach, 2 * reach, 2 * reach).and(&self.clip);
        for v in r.y..r.bottom() {
            for u in r.x..r.right() {
                let near = (full - (u - x) * (u - x) - (v - y) * (v - y)).max(0) as u32 * 256 / full as u32;
                self.dot(u, v, GLOW, near * near / 256 * a >> 8);
            }
        }
    }

    /// A fine line of light, brightest in its middle and gone at its ends.
    pub fn glint(&self, r: Rect, a: u32) {
        let half = (r.w / 2).max(1);
        for y in self.rows(r) {
            for x in r.x.max(self.clip.x)..r.right().min(self.clip.right()) {
                let off = (x - r.x - half).abs().min(half) * 256 / half;
                self.dot(x, y, GLOW, (65536 - off * off) as u32 / 256 * a >> 8);
            }
        }
    }

    /// The soft shadow of something with round corners, `a` of 256 strong.
    /// Nothing is drawn where it would be covered anyway.
    pub fn shadow(&self, r: Rect, radius: i32, a: u32) {
        let s = rect(r.x, r.y + DROP, r.w, r.h);
        let outer = s.inset(-SOFT);
        if self.hidden(outer) {
            return;
        }
        // How dark at a distance inside (or outside) one edge.
        let edge = |d: i32| {
            let t = (d + SOFT).clamp(0, 2 * SOFT);
            (t * t * (3 * 2 * SOFT - 2 * t) * 256 / (8 * SOFT * SOFT * SOFT)) as u32
        };
        let solid = rect(r.x, r.y + radius, r.w, r.h - 2 * radius);
        for y in self.rows(outer) {
            let down = edge((y - s.y).min(s.bottom() - 1 - y)) * a >> 8;
            let side = |from: i32, to: i32| {
                for x in from.max(self.clip.x)..to.min(self.clip.right()) {
                    let across = edge((x - s.x).min(s.right() - 1 - x));
                    let p = &mut self.pixels()[(y * self.w + x) as usize];
                    blend(p, 0, down * across >> 8);
                }
            };
            if y >= solid.y && y < solid.bottom() {
                side(outer.x, r.x);
                side(r.right(), outer.right());
                continue;
            }
            // Past here the sides no longer make a difference.
            let (left, right) = (s.x + SOFT, s.right() - SOFT);
            if left >= right {
                side(outer.x, outer.right());
                continue;
            }
            side(outer.x, left);
            if y < r.y || y >= r.bottom() {
                canvas::tint_row(self.span(y, left, right), 0, down);
            }
            side(right, outer.right());
        }
    }

    /// Darken everything drawn so far within `r`.
    pub fn dim(&self, r: Rect) {
        for y in self.rows(r) {
            canvas::tint_row(self.span(y, r.x, r.right()), 0, 128);
        }
    }

    pub fn under_corners(&self, r: Rect) -> Corners {
        let mut out = Corners([0; 4 * Corners::MAX * Corners::MAX]);
        each_corner(r, |i, x, y| {
            if self.clip.has(x, y) {
                out.0[i] = self.pixels()[(y * self.w + x) as usize];
            }
        });
        out
    }

    /// Put back what was under the corners of `r`, outside `radius`.
    pub fn cut_corners(&self, r: Rect, radius: i32, under: &Corners) {
        let n = radius as usize;
        let shape = marks::corner(n);
        each_corner(r, |i, x, y| {
            let at = i % (Corners::MAX * Corners::MAX);
            let (u, v) = (at % Corners::MAX, at / Corners::MAX);
            if u < n && v < n && self.clip.has(x, y) {
                let p = &mut self.pixels()[(y * self.w + x) as usize];
                blend(p, under.0[i], 256 - level(shape[v * n + u]));
            }
        });
    }

    /// Copy `part` of the layer to `to`, larger or smaller if need be, with round
    /// corners and `a` of 256 opaque.
    pub fn lift(&self, part: Rect, to: Rect, radius: i32, a: u32) {
        let size = (part.w, part.h);
        if self.hidden(to) || a == 0 || size.0 < 2 || size.1 < 2 {
            return;
        }
        let from = &canvas::layer()[(part.y * self.w + part.x) as usize..];
        let n = radius.min(to.w / 2).min(to.h / 2).max(0);
        let corner = marks::corner(n as usize);
        let same = (to.w, to.h) == size;
        let (step_x, step_y) = ((size.0 << 16) / to.w.max(1), (size.1 << 16) / to.h.max(1));
        let mut line = [0; MAX_W];
        for y in self.rows(to) {
            let (x0, x1) = (to.x.max(self.clip.x), to.right().min(self.clip.right()));
            let out = self.span(y, to.x, to.right());
            let line = &mut line[..out.len()];
            let row: &[Pixel] = if same {
                let at = ((y - to.y) * self.w + x0 - to.x) as usize;
                &from[at..at + out.len()]
            } else {
                // Between the two nearest rows, and the two nearest pixels.
                let v = ((y - to.y) * step_y).min((size.1 - 2) << 16);
                let (down, fy) = ((v >> 16) * self.w, (v >> 8 & 0xff) as u32);
                let one = &from[down as usize..][..size.0 as usize];
                let two = &from[(down + self.w) as usize..][..size.0 as usize];
                let last = (size.0 - 2) << 16;
                let mut u = (x0 - to.x) * step_x;
                for p in line.iter_mut() {
                    let at = u.min(last);
                    let (i, fx) = ((at >> 16) as usize, (at >> 8 & 0xff) as u32);
                    let mix = |a: Pixel, b: Pixel, f: u32| (((a & PARTS) * (256 - f) + (b & PARTS) * f) >> 8) & PARTS;
                    *p = mix(mix(one[i], one[i + 1], fx), mix(two[i], two[i + 1], fx), fy);
                    u += step_x;
                }
                line
            };
            let deep = (y - to.y).min(to.bottom() - 1 - y);
            let k = if deep < n { n } else { 0 };
            for x in (x0..x1.min(to.x + k)).chain((to.right() - k).max(x0)..x1) {
                let i = (x - to.x).min(to.right() - 1 - x);
                let part = level(corner[(deep * n + i) as usize]) * a >> 8;
                blend(&mut out[(x - x0) as usize], row[(x - x0) as usize], part);
            }
            let (l, r) = ((to.x + k - x0).max(0), (to.right() - k - x0).min(out.len() as i32));
            if l < r {
                let (l, r) = (l as usize, r as usize);
                if a >= 256 {
                    out[l..r].copy_from_slice(&row[l..r]);
                } else {
                    canvas::mix_row(&mut out[l..r], &row[l..r], a);
                }
            }
        }
    }

    /// Blend one grey through some coverage.
    fn cover(&self, bits: &[u8], w: usize, h: usize, x: i32, y: i32, c: u8) {
        let r = rect(x, y, w as i32, h as i32).and(&self.clip);
        if r.is_empty() {
            return;
        }
        let grey = colour(c);
        for yy in r.y..r.bottom() {
            let from = (yy - y) as usize * w + (r.x - x) as usize;
            let n = r.w as usize;
            for (p, &a) in self.span(yy, r.x, r.right()).iter_mut().zip(&bits[from..from + n]) {
                if a != 0 {
                    blend(p, grey, level(a));
                }
            }
        }
    }

    pub fn mask(&self, m: &Mask, x: i32, y: i32, c: u8) {
        self.cover(m.data(), m.w, m.h, x, y, c);
    }

    /// The small emblem, vertically centred on `y`.
    pub fn emblem(&self, x: i32, y: i32, c: u8) {
        let (w, h, bits) = sprite::mark();
        self.cover(bits, w, h, x, y - h as i32 / 2, c);
    }

    pub fn sprite(&self, s: &Sprite, x: i32, y: i32) {
        let r = rect(x, y, s.w as i32, s.h as i32).and(&self.clip);
        if r.is_empty() {
            return;
        }
        for yy in r.y..r.bottom() {
            let from = (yy - y) as usize * s.w + (r.x - x) as usize;
            for (i, p) in self.span(yy, r.x, r.right()).iter_mut().enumerate() {
                let a = s.alpha[from + i];
                if a != 0 {
                    blend(p, theme::pixel(s.grey[from + i] as u32, s.heat(s.grey[from + i])), level(a));
                }
            }
        }
    }

    /// Text that starts at `x`, with the top of its capitals at `y`.
    pub fn text(&self, style: u8, text: &[u8], x: i32, y: i32, c: u8) {
        if y + 2 * cap(style) < self.clip.y || y - cap(style) > self.clip.bottom() {
            return;
        }
        // In sixteenths of a pixel. A line can be far longer than the clip.
        let mut pen = x * 16;
        let (start, end) = ((self.clip.x - 40) * 16, (self.clip.right() + 8) * 16);
        for &b in text {
            if pen > end {
                break;
            }
            if pen >= start && b != b' ' {
                let g = font::glyph(style, (pen >> 2 & 3) as usize, b);
                self.cover(g.bits, g.w, g.h, (pen >> 4) + g.x, y + g.y, c);
            }
            pen += ui::advance(style, b);
        }
    }

    /// One line of text within `r`, vertically centred on its capitals, and cut
    /// off with "..." if it does not fit. A width of 0 means unlimited.
    pub fn label(&self, style: u8, text: &[u8], r: Rect, align: u8, c: u8) {
        let y = r.y + (r.h - cap(style)) / 2;
        let fits = if r.w > 0 { ui::fitting(style, text, r.w) } else { text.len() };
        if fits < text.len() {
            let dots = b"...";
            let keep = ui::fitting(style, text, r.w - width(style, dots));
            self.text(style, &text[..keep], r.x, y, c);
            let room = r.w - width(style, &text[..keep]);
            self.text(style, &dots[..ui::fitting(style, dots, room)], r.x + width(style, &text[..keep]), y, c);
            return;
        }
        let x = match align {
            ui::LEFT => r.x,
            ui::RIGHT => r.right() - width(style, text),
            _ => r.x + (r.w - width(style, text)) / 2,
        };
        self.text(style, text, x, y, c);
    }
}

/// Call `f` for each pixel near the corners of `r`, counted from the outside in.
fn each_corner(r: Rect, mut f: impl FnMut(usize, i32, i32)) {
    let n = Corners::MAX as i32;
    for v in 0..n {
        for u in 0..n {
            let (l, t, rr, b) = (r.x + u, r.y + v, r.right() - 1 - u, r.bottom() - 1 - v);
            for (k, (x, y)) in [(l, t), (rr, t), (l, b), (rr, b)].into_iter().enumerate() {
                f(((k as i32 * n + v) * n + u) as usize, x, y);
            }
        }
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
    pub fn new(shape: marks::Cursor, x: i32, y: i32) -> Pointer {
        let (fill, outline, hot) = marks::cursor(shape);
        Pointer { x, y, fill, outline, hot }
    }

    pub fn area(&self) -> Rect {
        let (w, h) = (self.fill.w.max(self.outline.w), self.fill.h.max(self.outline.h));
        rect(self.x - self.hot.0, self.y - self.hot.1, w as i32, h as i32)
    }

    fn over(&self, row: &mut [Pixel], from: i32, y: i32) {
        let a = self.area();
        for (m, c) in [(&self.outline, theme::SIGNAL), (&self.fill, theme::BLACK)] {
            let line = y - a.y;
            if line < 0 || line >= m.h as i32 {
                continue;
            }
            let data = &m.data()[line as usize * m.w..][..m.w];
            for (i, &v) in data.iter().enumerate() {
                let at = a.x + i as i32 - from;
                if v != 0 && at >= 0 && (at as usize) < row.len() {
                    blend(&mut row[at as usize], c, level(v));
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
        let row = &back[at..at + r.w as usize];
        let (x, y) = (view.ox + r.x as usize, view.oy + y as usize);
        if (y - view.oy) as i32 >= p.y && ((y - view.oy) as i32) < p.bottom() {
            line.copy_from_slice(row);
            pointer.over(line, r.x, (y - view.oy) as i32);
            canvas::put(fb, x, y, line);
        } else {
            canvas::put(fb, x, y, row);
        }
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
