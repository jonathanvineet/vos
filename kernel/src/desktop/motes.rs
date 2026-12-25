//! Motes of light that drift over the ground, and stream to where the AI works
//! while it plans.
//!
//! They live in the ground's own picture, `canvas::bg`: whatever draws the ground
//! again draws them too. Each frame only the few pixels of each one are copied, and
//! only where nothing covers the ground. When none can be seen, or nobody has
//! touched the machine for a while, there are none and the desktop sleeps.

use super::*;
use crate::canvas::blend;
use crate::theme::{Pixel, GLOW, SIGNAL};

const MOST: usize = 56;
/// Pixels each way that the largest can touch.
const SIDE: usize = 7;
/// After this long without a key or the mouse no new ones appear.
const REST_US: u64 = 30_000_000;
/// How long a frame of them may take on average. Above it there are fewer.
const BUDGET_US: u64 = 1_500;

/// Places and speeds are in 1/256 of a pixel, and ages in frames.
#[derive(Clone, Copy)]
struct Mote {
    x: i32,
    y: i32,
    vx: i32,
    vy: i32,
    age: i32,
    /// 0 when there is none.
    life: i32,
    /// In 1/16 of a pixel.
    radius: i32,
    bright: i32,
    colour: Pixel,
    /// Where it is drawn, and what was there.
    at: Rect,
    under: [Pixel; SIDE * SIDE],
}

const NONE: Mote = Mote {
    x: 0,
    y: 0,
    vx: 0,
    vy: 0,
    age: 0,
    life: 0,
    radius: 0,
    bright: 0,
    colour: 0,
    at: rect(0, 0, 0, 0),
    under: [0; SIDE * SIDE],
};

/// Kept on the heap: it is taken out while it changes.
#[derive(Default)]
pub struct Motes {
    all: Vec<Mote>,
    limit: usize,
    seed: u32,
    pub touched: u64,
    due: u64,
    /// For the budget: frames, and the time they took.
    spent: (u64, u64),
    told: bool,
}

impl Motes {
    pub fn new() -> Motes {
        let seed = time::micros() as u32 | 1;
        Motes { all: alloc::vec![NONE; MOST], limit: MOST, seed, touched: time::micros(), due: 0, spent: (0, 0), told: false }
    }

    /// When the next frame is due.
    pub fn next(&self) -> u64 {
        if self.all.iter().any(|m| m.life > 0) { self.due } else { u64::MAX }
    }

    fn random(&mut self, below: i32) -> i32 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        ((self.seed >> 8) % below.max(1) as u32) as i32
    }
}

impl Mote {
    fn area(&self) -> Rect {
        let half = (self.radius + 15) / 16;
        rect((self.x >> 8) - half, (self.y >> 8) - half, 2 * half + 1, 2 * half + 1)
    }

    fn erase(&mut self, w: i32) {
        let r = core::mem::take(&mut self.at);
        for v in 0..r.h {
            let row = &mut canvas::bg()[((r.y + v) * w + r.x) as usize..][..r.w as usize];
            for (p, &was) in row.iter_mut().zip(&self.under[(v * r.w) as usize..]) {
                *p = was;
            }
        }
    }

    fn draw(&mut self, w: i32) {
        let r = self.area();
        self.at = r;
        // It comes and goes slowly.
        let shown = (self.age.min(self.life - self.age) * 256 / 70).clamp(0, 256);
        let (full, bright) = (self.radius * self.radius, self.bright * shown / 256);
        for v in 0..r.h {
            let row = &mut canvas::bg()[((r.y + v) * w + r.x) as usize..][..r.w as usize];
            // From the middle of each pixel, in 1/16 of one.
            let dy = ((r.y + v) * 256 + 128 - self.y) >> 4;
            let mut dx = (r.x * 256 + 128 - self.x) >> 4;
            for (p, under) in row.iter_mut().zip(&mut self.under[(v * r.w) as usize..]) {
                *under = *p;
                let near = full - dx * dx - dy * dy;
                if near > 0 {
                    let a = near * 256 / full;
                    blend(p, self.colour, (a * a / 256 * bright / 256) as u32);
                }
                dx += 16;
            }
        }
    }
}

impl Desk {
    /// Everything that lies over the ground.
    fn covered(&self) -> Vec<Rect> {
        let mut all: Vec<Rect> = self.wins.iter().filter(|w| w.there()).map(|w| w.rect.shaded()).collect();
        all.extend([rect(0, 0, self.w, BAR), self.shelf().shaded()]);
        if matches!(self.hover, Some(Hover::Tile(_))) || matches!(self.focus, Focus::Dock(_)) {
            all.push(rect(0, self.h - DOCK - 60, self.w, 60));
        }
        if let Some(r) = self.motion_rect() {
            all.push(r.shaded());
        }
        if let Some(h) = self.drag.as_ref().and_then(|d| d.hint) {
            all.push(h);
        }
        if self.has_plan() {
            all.push(self.panel_rect().shaded());
        }
        if self.launcher.is_some() {
            all.push(self.launcher_rect().shaded());
        }
        if self.show_history {
            all.push(self.history_rect().shaded());
        }
        for r in [self.themes_rect(), self.menu_rect()] {
            if !r.is_empty() {
                all.push(r.shaded());
            }
        }
        if self.switcher.is_some() {
            all.push(self.switcher_rect().shaded());
        }
        all.extend((0..self.notes.len()).map(|i| self.note_rect(i).shaded()));
        if self.question.is_some() || self.is_leaving() {
            all.push(self.screen());
        }
        all
    }

    /// Move every mote on. Before anything else is drawn, so that all of it is drawn
    /// over the same ground. Says what to copy to the screen after that, and whether
    /// something may lie over it.
    pub(super) fn drift(&mut self, now: u64) -> Vec<(Rect, bool)> {
        let mut changed = Vec::new();
        if now < self.motes.due {
            return changed;
        }
        self.motes.due = now + FRAME_US;
        let covered = self.covered();
        let free = |r: &Rect| covered.iter().all(|c| c.and(r).is_empty());
        let inside = self.screen().inset(2);
        let mut m = core::mem::take(&mut self.motes);
        // What each one covered may be part of another: last drawn, first erased.
        let old: Vec<Rect> = m.all.iter().map(|x| x.at).collect();
        for x in m.all.iter_mut().rev() {
            x.erase(self.w);
        }

        // Where the AI is at work, everything streams to it.
        let goal = self.planning().then(|| {
            let r = if self.panel_rect().is_empty() { self.bar() } else { self.panel_rect() };
            (r.x + r.w / 2, r.y)
        });
        let wanted = settings::on(setting::MOTES);
        let mut tries = if wanted && now < m.touched + REST_US { 4 } else { 0 };
        for i in 0..MOST {
            let mut x = m.all[i];
            if x.life == 0 {
                if tries == 0 || i >= m.limit {
                    continue;
                }
                tries -= 1;
                // The nearer ones are larger, brighter and faster.
                let near = m.random(256);
                x = Mote {
                    x: m.random(self.w) << 8,
                    y: m.random(self.h) << 8,
                    vx: (m.random(128) - 64) * (near + 64) / 256,
                    vy: -(m.random(70) + 14) * (near + 64) / 256,
                    age: 0,
                    life: 260 + m.random(420),
                    radius: 18 + near * 28 / 256,
                    // One in three has the theme's colour.
                    colour: if i % 3 == 0 { GLOW } else { SIGNAL },
                    bright: 70 + near * 150 / 256,
                    ..NONE
                };
            }
            if let Some((gx, gy)) = goal {
                let (dx, dy) = (gx - (x.x >> 8), gy - (x.y >> 8));
                let far = dx.abs().max(dy.abs()).max(1);
                x.vx += dx * 34 / far - x.vx / 24;
                x.vy += dy * 34 / far - x.vy / 24;
            } else {
                x.vx += m.random(9) - 4 - x.vx / 128;
                x.vy += m.random(9) - 4 - (x.vy + 26) / 128;
                // The pointer pushes them gently aside.
                let (dx, dy) = ((x.x >> 8) - self.pointer.x, (x.y >> 8) - self.pointer.y);
                let push = 80 - dx.abs().max(dy.abs());
                if push > 0 {
                    x.vx += dx.signum() * push / 8;
                    x.vy += dy.signum() * push / 8;
                }
            }
            (x.vx, x.vy) = (x.vx.clamp(-1800, 1800), x.vy.clamp(-1800, 1800));
            (x.x, x.y, x.age) = (x.x + x.vx, x.y + x.vy, x.age + 1);
            let r = x.area();
            if !wanted || x.age >= x.life || !inside.covers(&r) || !free(&r) {
                x.life = 0;
            } else {
                x.draw(self.w);
            }
            m.all[i] = x;
        }
        for (old, x) in old.into_iter().zip(&m.all) {
            // One that was let go of far away is two places.
            let far = !old.is_empty() && !x.at.is_empty() && old.and(&x.at).is_empty();
            let parts = if old.is_empty() { [x.at, Rect::default()] }
                else if x.at.is_empty() { [old, Rect::default()] }
                else if far { [old, x.at] }
                else { [old.or(&x.at), Rect::default()] };
            changed.extend(parts.into_iter().filter(|r| !r.is_empty()).map(|r| (r, !free(&r))));
        }
        self.motes = m;
        changed
    }

    /// Hold them to their budget.
    pub(super) fn motes_took(&mut self, us: u64) {
        let m = &mut self.motes;
        m.spent = (m.spent.0 + 1, m.spent.1 + us);
        if m.spent.0 < 128 {
            return;
        }
        let each = m.spent.1 / m.spent.0;
        m.spent = (0, 0);
        if !m.told {
            m.told = true;
            log!("desktop: motes take {} us a frame", each);
        }
        if each > BUDGET_US && m.limit > 0 {
            m.limit = m.limit * 3 / 4;
            log!("desktop: motes took {} us a frame, now at most {}", each, m.limit);
        }
    }
}
