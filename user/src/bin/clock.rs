//! The time with a calendar, a stopwatch, and a timer that calls when it is done.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use vos::files::DESKTOP;
use vos::ui::*;
use vos::widgets::*;
use vos::{calendar, days_in, setting, sys, weekday, DAYS, MONTHS};

vos::main!(main);

const PAGES: [&str; 3] = ["Clock", "Stopwatch", "Timer"];
const DAY: u64 = 86_400;
const SECOND: u64 = 1_000_000;
/// While something runs that shows tenths.
const FAST_US: u64 = 100_000;
/// Lengths of a timer that are one press away, in minutes.
const SHORT: [(&str, u64); 5] = [("1 min", 1), ("5 min", 5), ("10 min", 10), ("25 min", 25), ("1 hour", 60)];
const MOST: u64 = 24 * 3600 - 60;

struct App {
    window: Window,
    size: (i32, i32),
    page: usize,
    /// The month that shows, as months from this one.
    month: i64,
    /// When the stopwatch was started, if it runs, and what it had before.
    since: Option<u64>,
    before: u64,
    laps: Vec<u64>,
    /// The timer: its length in seconds, when it ends, and what was left when it was
    /// stopped.
    length: u64,
    ends: Option<u64>,
    left: Option<u64>,
    done: bool,
}

fn main(_: usize, arg: &[u8]) -> u32 {
    let Ok(window) = Window::open(DESKTOP, "Clock", 480, 460) else { return 1 };
    let mut a = App {
        window,
        size: (480, 460),
        page: PAGES.iter().position(|p| p.as_bytes() == arg).unwrap_or(0),
        month: 0,
        since: None,
        before: 0,
        laps: Vec::new(),
        length: 300,
        ends: None,
        left: None,
        done: false,
    };
    loop {
        a.ring();
        if a.draw().is_err() {
            return 2;
        }
        match a.window.event(a.pause()) {
            Ok(Some(e)) if e.kind == event::CLOSE => return 0,
            Ok(Some(e)) => a.event(e),
            Ok(None) => {}
            Err(_) => return 3,
        }
    }
}

/// Which bars of a digit are lit: top, upper left, upper right, middle, lower left,
/// lower right, bottom.
const LIT: [u8; 10] = [0b1110111, 0b0010010, 0b1011101, 0b1011011, 0b0111010, 0b1101011, 0b1101111, 0b1010010, 0b1111111, 0b1111011];

/// Large digits made of bars, in the middle of `r`. Colons and points are narrow.
fn figures(s: &mut Scene, text: &str, r: Rect, h: i32, colour: u8) {
    let (w, t) = (h * 11 / 20, (h / 10).max(3));
    let step = |c: char| if c.is_ascii_digit() { w + t * 2 } else { t * 4 };
    let all: i32 = text.chars().map(step).sum();
    let mut x = r[0] + (r[2] - all) / 2 + t;
    let y = r[1] + (r[3] - h) / 2;
    let m = (h - t) / 2;
    for c in text.chars() {
        if let Some(d) = c.to_digit(10) {
            let bars = [
                [x + t, y, w - 2 * t, t],
                [x, y + t, t, m - t],
                [x + w - t, y + t, t, m - t],
                [x + t, y + m, w - 2 * t, t],
                [x, y + m + t, t, m - t],
                [x + w - t, y + m + t, t, m - t],
                [x + t, y + 2 * m, w - 2 * t, t],
            ];
            for (i, b) in bars.iter().enumerate() {
                let on = LIT[d as usize] >> (6 - i) & 1 == 1;
                s.round(*b, (t / 2) as u8, if on { colour } else { SLATE });
            }
        } else if c == ':' {
            s.round([x, y + h / 4, t, t], (t / 2) as u8, colour);
            s.round([x, y + h * 3 / 4 - t, t, t], (t / 2) as u8, colour);
        } else {
            s.round([x, y + h - t, t, t], (t / 2) as u8, colour);
        }
        x += step(c);
    }
}

/// Hours only once there are any.
fn long(seconds: u64) -> String {
    let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m:02}:{s:02}") }
}

fn tenths(us: u64) -> String {
    format!("{}.{}", long(us / SECOND), us / 100_000 % 10)
}

impl App {
    fn watch(&self) -> u64 {
        self.before + self.since.map_or(0, |t| sys::clock() - t)
    }

    /// How long to wait before looking at the time again.
    fn pause(&self) -> u64 {
        let now = sys::clock();
        match self.page {
            1 if self.since.is_some() => FAST_US,
            0 => SECOND / 2,
            _ => self.ends.map_or(vos::FOREVER, |t| t.saturating_sub(now).clamp(1000, SECOND / 4)),
        }
        // The timer is not late because another page shows.
        .min(self.ends.map_or(vos::FOREVER, |t| t.saturating_sub(now).max(1000)))
    }

    /// Say that the timer is done.
    fn ring(&mut self) {
        if self.ends.is_some_and(|t| sys::clock() >= t) {
            (self.ends, self.left, self.done) = (None, None, true);
            let _ = sys::notify(DESKTOP, &format!("The timer of {} is done.", long(self.length)));
        }
    }

    fn middle(&self, w: i32, n: i32, i: i32, y: i32) -> Rect {
        let all = n * w + (n - 1) * 8;
        [(self.size.0 - all) / 2 + i * (w + 8), y, w, 30]
    }
    fn pages(&self) -> Rect {
        [(self.size.0 - 330) / 2, 12, 330, 30]
    }
    /// Back and forth through the months.
    fn turn(&self, i: i32) -> Rect {
        [self.size.0 - 90 + i * 38, 206, 32, 26]
    }
    fn short(&self, i: usize) -> Rect {
        self.middle(76, 5, i as i32, 250)
    }
    fn adjust(&self, i: usize) -> Rect {
        self.middle(76, 4, i as i32, 288)
    }
    fn action(&self, i: usize) -> Rect {
        self.middle(110, 2, i as i32, if self.page == 1 { 180 } else { 196 })
    }

    fn draw(&self) -> sys::Result<()> {
        let mut s = Scene::new();
        segments(&mut s, self.pages(), &PAGES, self.page);
        match self.page {
            0 => self.draw_clock(&mut s),
            1 => self.draw_watch(&mut s),
            _ => self.draw_timer(&mut s),
        }
        self.window.draw(&s)
    }

    fn draw_clock(&self, s: &mut Scene) {
        let (w, h) = self.size;
        let now = sys::time();
        let (y, m, d, hour, min, sec) = calendar(now);
        let whole = sys::settings(DESKTOP).map_or(true, |v| v[setting::CLOCK] != 0);
        let shown = if whole { hour } else { (hour + 11) % 12 + 1 };
        let text = if whole { format!("{shown:02}:{min:02}:{sec:02}") } else { format!("{shown}:{min:02}:{sec:02}") };
        figures(s, &text, [0, 56, w, 90], 76, SIGNAL);
        if !whole {
            s.label(STRONG, if hour < 12 { "AM" } else { "PM" }, [w - 60, 118, 40, 20], LEFT, FOG);
        }
        s.label(BODY, &format!("{}, {d} {} {y}", DAYS[weekday(now)], MONTHS[m as usize - 1]), [0, 158, w, 22], CENTRE, ICE);

        let at = (y * 12 + m - 1).saturating_add_signed(self.month);
        let (year, month) = (at / 12, at % 12 + 1);
        s.round([16, 196, w - 32, h - 212], 9, SLATE);
        s.label(STRONG, &format!("{} {year}", MONTHS[month as usize - 1]), [30, 206, 200, 26], LEFT, SIGNAL);
        for (i, name) in ["<", ">"].iter().enumerate() {
            button(s, self.turn(i as i32), name, Look::Plain);
        }
        // The weekday of the first, from a day that is known.
        let past: u64 = (1970..year).map(|y| (1..=12).map(|m| days_in(y, m)).sum::<u64>()).sum::<u64>()
            + (1..month).map(|m| days_in(year, m)).sum::<u64>();
        let first = weekday(past * DAY) as i32;
        let cell = (w - 60) / 7;
        for (i, day) in DAYS.iter().enumerate() {
            s.label(LABEL, &day[..2], [30 + i as i32 * cell, 238, cell, 18], CENTRE, FOG);
        }
        let row = ((h - 280) / 6).clamp(18, 40);
        for n in 1..=days_in(year, month) {
            let i = first + n as i32 - 1;
            let r = [30 + i % 7 * cell, 260 + i / 7 * row, cell, row];
            let today = n == d && self.month == 0;
            if today {
                s.round([r[0] + cell / 2 - 16, r[1] + 1, 32, row - 2], 7, ACCENT);
            }
            let ink = if today { VOID } else if i % 7 > 4 { FOG } else { ICE };
            s.label(if today { STRONG } else { BODY }, &format!("{n}"), r, CENTRE, ink);
        }
    }

    fn draw_watch(&self, s: &mut Scene) {
        let (w, h) = self.size;
        let now = self.watch();
        figures(s, &tenths(now), [0, 66, w, 90], 76, if self.since.is_some() { SIGNAL } else { ICE });
        button(s, self.action(0), if self.since.is_some() { "Stop" } else { "Start" }, Look::Focused);
        let other = if self.since.is_some() { "Lap" } else { "Reset" };
        button(s, self.action(1), other, if now > 0 { Look::Plain } else { Look::Disabled });
        s.label(LABEL, "Space starts and stops, L notes a lap, R begins again", [0, 220, w, 18], CENTRE, FOG);
        let rows = ((h - 250) / 24).max(0) as usize;
        for (k, i) in (0..self.laps.len()).rev().take(rows).enumerate() {
            let y = 246 + k as i32 * 24;
            let from = if i > 0 { self.laps[i - 1] } else { 0 };
            s.label(BODY, &format!("Lap {}", i + 1), [90, y, 100, 22], LEFT, FOG);
            s.label(BODY, &tenths(self.laps[i] - from), [w / 2 - 50, y, 100, 22], CENTRE, ICE);
            s.label(BODY, &tenths(self.laps[i]), [w - 190, y, 100, 22], RIGHT, FOG);
        }
    }

    fn remaining(&self) -> u64 {
        match (self.ends, self.left) {
            // Whole seconds that have begun, so it ends as it gets to 0.
            (Some(t), _) => t.saturating_sub(sys::clock()).div_ceil(SECOND),
            (None, Some(us)) => us.div_ceil(SECOND),
            _ => self.length,
        }
    }

    fn draw_timer(&self, s: &mut Scene) {
        let w = self.size.0;
        let left = self.remaining();
        figures(s, &long(left), [0, 66, w, 90], 76, if self.done { ACCENT } else { SIGNAL });
        let room = [w / 2 - 150, 170, 300, 8];
        gauge(s, room, if self.done { 1000 } else { 1000 - left * 1000 / self.length.max(1) });
        button(s, self.action(0), if self.ends.is_some() { "Stop" } else { "Start" }, Look::Focused);
        let begun = self.ends.is_some() || self.left.is_some() || self.done;
        button(s, self.action(1), "Reset", if begun { Look::Plain } else { Look::Disabled });
        let look = if begun { Look::Disabled } else { Look::Plain };
        for (i, (name, _)) in SHORT.iter().enumerate() {
            button(s, self.short(i), name, look);
        }
        for (i, name) in ["-1 min", "+1 min", "-10 s", "+10 s"].iter().enumerate() {
            button(s, self.adjust(i), name, look);
        }
        let line = if self.done { "Done" } else { "You are told when it is done, as long as this window is open or put away." };
        s.label(LABEL, line, [0, 336, w, 18], CENTRE, if self.done { SIGNAL } else { FOG });
    }

    fn event(&mut self, e: Event) {
        match e.kind {
            event::SIZE => self.size = (e.x, e.y),
            event::PRESS if e.code == 1 => {
                let on = |r: Rect| hit(r, e.x, e.y);
                if let Some(i) = (0..PAGES.len()).find(|&i| on(segment(self.pages(), PAGES.len(), i))) {
                    self.page = i;
                } else if self.page == 0 {
                    if let Some(i) = (0..2).find(|&i| on(self.turn(i))) {
                        self.go(2 * i as i64 - 1);
                    }
                } else if let Some(i) = (0..2).find(|&i| on(self.action(i))) {
                    self.act(i);
                } else if self.page == 2 {
                    if let Some(i) = (0..SHORT.len()).find(|&i| on(self.short(i))) {
                        self.set(SHORT[i].1 * 60);
                    } else if let Some(i) = (0..4).find(|&i| on(self.adjust(i))) {
                        self.set(self.length.saturating_add_signed([-60, 60, -10, 10][i]));
                    }
                }
            }
            event::WHEEL if self.page == 0 => self.go(e.y as i64),
            event::KEY => self.key(e.code),
            _ => {}
        }
    }

    fn key(&mut self, code: u32) {
        match (self.page, code) {
            (_, key::TAB) => self.page = (self.page + 1) % PAGES.len(),
            (0, key::LEFT | key::PAGE_UP) => self.go(-1),
            (0, key::RIGHT | key::PAGE_DOWN) => self.go(1),
            (0, key::HOME) => self.month = 0,
            (1 | 2, 0x20 | key::ENTER) => self.act(0),
            (1, c) if c == 'l' as u32 && self.since.is_some() => self.act(1),
            (1 | 2, c) if c == 'r' as u32 => self.reset(),
            (2, key::UP) => self.set(self.length + 60),
            (2, key::DOWN) => self.set(self.length.saturating_sub(60)),
            (2, key::RIGHT) => self.set(self.length + 10),
            (2, key::LEFT) => self.set(self.length.saturating_sub(10)),
            _ => {}
        }
    }

    fn go(&mut self, by: i64) {
        // A hundred years either way, and not before 1970.
        let least = 1970 * 12 - (calendar(sys::time()).0 * 12 + calendar(sys::time()).1 - 1) as i64;
        self.month = (self.month + by).clamp(least, 1200);
    }

    fn set(&mut self, seconds: u64) {
        if self.ends.is_none() && self.left.is_none() {
            (self.length, self.done) = (seconds.clamp(10, MOST), false);
        }
    }

    fn act(&mut self, i: usize) {
        let now = sys::clock();
        match (self.page, i) {
            (1, 0) => match self.since.take() {
                Some(t) => self.before += now - t,
                None => self.since = Some(now),
            },
            (1, _) if self.since.is_some() => {
                if self.laps.len() < 200 {
                    self.laps.push(self.watch());
                }
            }
            (2, 0) => match self.ends.take() {
                Some(t) => self.left = Some(t.saturating_sub(now)),
                None => {
                    self.ends = Some(now + self.left.take().unwrap_or(self.length * SECOND));
                    self.done = false;
                }
            },
            _ => self.reset(),
        }
    }

    fn reset(&mut self) {
        if self.page == 1 {
            self.before = 0;
            self.since = self.since.map(|_| sys::clock());
            self.laps.clear();
        } else {
            (self.ends, self.left, self.done) = (None, None, false);
        }
    }
}
