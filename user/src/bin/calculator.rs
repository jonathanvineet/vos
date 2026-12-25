//! A calculator that takes whole sums, with keys or with buttons, and keeps the last
//! ones. The ask bar works them out the same way.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use vos::files::DESKTOP;
use vos::ui::*;
use vos::widgets::*;
use vos::{sys, FOREVER};
use vos_rules::calc::{evaluate, write, Wrong};

vos::main!(main);

const PAD: i32 = 12;
const TOP: i32 = 136;
const GAP: i32 = 6;
/// What is on a button, and what it types. Nothing typed: `press` knows.
const KEYS: [[(&str, &str); 4]; 6] = [
    [("sqrt", "sqrt("), ("^", "^"), ("(", "("), (")", ")")],
    [("C", ""), ("Del", ""), ("%", "%"), ("/", "/")],
    [("7", "7"), ("8", "8"), ("9", "9"), ("x", "*")],
    [("4", "4"), ("5", "5"), ("6", "6"), ("-", "-")],
    [("1", "1"), ("2", "2"), ("3", "3"), ("+", "+")],
    [("0", "0"), (".", "."), ("pi", "pi"), ("=", "")],
];
/// Sums that are kept.
const KEEP: usize = 50;
/// Width from which they are listed at the side.
const WIDE: i32 = 480;

struct App {
    window: Window,
    size: (i32, i32),
    sum: Field,
    /// The field holds an answer, so a digit begins a new sum.
    answered: bool,
    past: Vec<(String, String)>,
    /// Which of them Up has brought back.
    recall: usize,
    wrong: Option<&'static str>,
    copied: bool,
    /// The button that is down.
    down: Option<(usize, usize)>,
}

fn main(_: usize, _: &[u8]) -> u32 {
    let Ok(window) = Window::open(DESKTOP, "Calculator", 520, 440) else { return 1 };
    let mut a = App {
        window,
        size: (520, 440),
        sum: Field::default(),
        answered: false,
        past: Vec::new(),
        recall: 0,
        wrong: None,
        copied: false,
        down: None,
    };
    loop {
        if a.draw().is_err() {
            return 2;
        }
        match a.window.event(FOREVER) {
            Ok(Some(e)) if e.kind == event::CLOSE => return 0,
            Ok(Some(e)) => a.event(e),
            _ => return 3,
        }
    }
}

impl App {
    fn pad(&self) -> i32 {
        if self.size.0 >= WIDE { (self.size.0 * 3 / 5).min(400) } else { self.size.0 }
    }

    fn button(&self, row: usize, col: usize) -> Rect {
        let w = (self.pad() - 2 * PAD - 3 * GAP) / 4;
        let h = ((self.size.1 - TOP - PAD - 5 * GAP) / 6).max(16);
        [PAD + col as i32 * (w + GAP), TOP + row as i32 * (h + GAP), w, h]
    }

    fn draw(&self) -> sys::Result<()> {
        let (w, h) = self.size;
        let wide = self.pad();
        let mut s = Scene::new();
        let text = self.sum.text();
        self.sum.draw(&mut s, [PAD, 14, wide - 2 * PAD, 34]);
        // What it comes to so far, while it is being typed.
        let (answer, colour) = match (self.wrong, evaluate(&text)) {
            (Some(why), _) => (String::from(why), SIGNAL),
            (None, Ok(v)) => (write(v), SIGNAL),
            (None, Err(Wrong::Unfinished)) if text.is_empty() => (String::from("0"), FOG),
            (None, Err(Wrong::Unfinished)) => (String::new(), FOG),
            (None, Err(e)) => (String::from(e.why()), FOG),
        };
        let style = if width(FIGURE, &answer) < wide - 2 * PAD { FIGURE } else { BODY };
        s.label(style, &answer, [PAD, 58, wide - 2 * PAD, 40], RIGHT, colour);
        let hint = if self.copied { "Copied" } else { "Enter works it out, Ctrl+C copies the answer" };
        s.label(LABEL, hint, [PAD, 104, wide - 2 * PAD, 18], RIGHT, FOG);

        for (r, row) in KEYS.iter().enumerate() {
            for (c, (name, _)) in row.iter().enumerate() {
                let at = self.button(r, c);
                let digit = r >= 2 && c < 3;
                let (body, ink) = match *name {
                    "=" => (ACCENT, VOID),
                    _ if digit => (IRON, SIGNAL),
                    _ => (SLATE, ICE),
                };
                let body = if self.down == Some((r, c)) { STEEL } else { body };
                s.round(at, 9, body);
                s.label(INPUT, name, at, CENTRE, ink);
            }
        }

        if wide < w {
            s.fill([wide, 0, w - wide, h], SLATE);
            s.fill([wide, 0, 1, h], VOID);
            s.label(LABEL, "Before", [wide + 14, 10, 100, 18], LEFT, FOG);
            let rows = ((h - 40) / 46).max(0) as usize;
            for (i, (sum, answer)) in self.past.iter().rev().take(rows).enumerate() {
                let y = 34 + i as i32 * 46;
                s.label(LABEL, sum, [wide + 14, y, w - wide - 28, 16], RIGHT, FOG);
                s.label(INPUT, answer, [wide + 14, y + 16, w - wide - 28, 22], RIGHT, ICE);
            }
            if self.past.is_empty() {
                s.label(LABEL, "Nothing yet", [wide + 14, 34, 120, 18], LEFT, FOG);
            }
        }
        self.window.draw(&s)
    }

    fn event(&mut self, e: Event) {
        match e.kind {
            event::SIZE => self.size = (e.x, e.y),
            event::RELEASE => self.down = None,
            event::PRESS if e.code == 1 => {
                let all = (0..6).flat_map(|r| (0..4).map(move |c| (r, c)));
                let mut all = all.filter(|&(r, c)| hit(self.button(r, c), e.x, e.y));
                if let Some((r, c)) = all.next() {
                    self.down = Some((r, c));
                    self.press(KEYS[r][c]);
                } else if e.x > self.pad() && e.y >= 34 {
                    // An old answer goes into the sum.
                    let i = ((e.y - 34) / 46) as usize;
                    if let Some((_, answer)) = self.past.iter().rev().nth(i).cloned() {
                        self.add(&answer);
                    }
                }
            }
            event::KEY => self.key(e),
            _ => {}
        }
    }

    fn press(&mut self, (name, types): (&str, &str)) {
        match name {
            "C" => (self.sum, self.answered, self.wrong) = (Field::default(), false, None),
            "Del" => {
                self.sum.key(&Event { kind: event::KEY, code: key::BACKSPACE, ..Event::default() });
                (self.answered, self.wrong) = (false, None);
            }
            "=" => self.work_out(),
            _ => self.add(types),
        }
    }

    fn add(&mut self, text: &str) {
        // After an answer, a sign goes on with it, and anything else begins again.
        if self.answered && !text.starts_with(['+', '-', '*', '/', '^', '%']) {
            self.sum = Field::default();
        }
        (self.answered, self.wrong, self.copied) = (false, None, false);
        if self.sum.text().len() + text.len() < 200 {
            self.sum.insert(text);
        }
    }

    fn work_out(&mut self) {
        let sum = self.sum.text();
        if sum.trim().is_empty() || self.answered {
            return;
        }
        match evaluate(&sum) {
            Ok(v) => {
                let answer = write(v);
                if self.past.len() == KEEP {
                    self.past.remove(0);
                }
                self.past.push((format!("{} =", sum.trim()), answer.clone()));
                self.recall = self.past.len();
                self.sum = Field::new(&answer);
                self.answered = true;
            }
            Err(e) => self.wrong = Some(e.why()),
        }
    }

    fn key(&mut self, e: Event) {
        self.copied = false;
        match e.code {
            c if e.mods & CTRL != 0 && c == 'c' as u32 => {
                if let Ok(v) = evaluate(&self.sum.text()) {
                    self.copied = sys::copy(DESKTOP, &write(v)).is_ok();
                }
            }
            key::ENTER => self.work_out(),
            c if c == '=' as u32 => self.work_out(),
            key::ESCAPE => self.press(("C", "")),
            key::UP | key::DOWN => {
                let to = if e.code == key::UP { self.recall.saturating_sub(1) } else { self.recall + 1 };
                self.recall = to.min(self.past.len());
                let sum = self.past.get(self.recall).map_or("", |(s, _)| s.trim_end_matches(" ="));
                (self.sum, self.answered, self.wrong) = (Field::new(sum), false, None);
            }
            c @ 0x20..=0x7e if e.mods & (CTRL | ALT) == 0 => {
                let mut b = [0; 4];
                self.add((c as u8 as char).encode_utf8(&mut b));
            }
            _ => {
                if self.sum.key(&e) {
                    (self.answered, self.wrong) = (false, None);
                }
            }
        }
    }
}
