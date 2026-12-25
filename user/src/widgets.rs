//! Buttons, a text field and dialogs, as `docs/UI.md` draws them.

use crate::ui::*;
use alloc::string::String;
use alloc::vec::Vec;

pub type Rect = [i32; 4];

pub fn hit(r: Rect, x: i32, y: i32) -> bool {
    x >= r[0] && y >= r[1] && x < r[0] + r[2] && y < r[1] + r[3]
}

pub fn button_width(text: &str) -> i32 {
    (width(STRONG, text) + 28).max(76)
}

#[derive(Clone, Copy, PartialEq)]
pub enum Look {
    Plain,
    Focused,
    /// Cannot be used now. Whoever draws it says why nearby.
    Disabled,
}

pub fn button(s: &mut Scene, r: Rect, text: &str, look: Look) {
    // The one that Enter means is light.
    let (body, style, colour) = match look {
        Look::Plain => (IRON, BODY, ICE),
        Look::Focused => (ACCENT, STRONG, VOID),
        Look::Disabled => (SLATE, BODY, FOG),
    };
    s.round(r, 7, body);
    s.label(style, text, r, CENTRE, colour);
}

/// One line of text being typed.
#[derive(Default)]
pub struct Field {
    chars: Vec<char>,
    at: usize,
}

impl Field {
    pub fn new(text: &str) -> Field {
        let chars: Vec<char> = text.chars().collect();
        Field { at: chars.len(), chars }
    }

    pub fn text(&self) -> String {
        self.chars.iter().collect()
    }

    /// Where the caret is, in characters.
    pub fn caret(&self) -> usize {
        self.at
    }

    pub fn insert(&mut self, text: &str) {
        for c in text.chars() {
            self.chars.insert(self.at, c);
            self.at += 1;
        }
    }

    /// Handle a key. False if it means nothing here.
    pub fn key(&mut self, e: &Event) -> bool {
        match e.code {
            key::LEFT => self.at = self.at.saturating_sub(1),
            key::RIGHT => self.at = (self.at + 1).min(self.chars.len()),
            key::HOME => self.at = 0,
            key::END => self.at = self.chars.len(),
            key::BACKSPACE if self.at > 0 => {
                self.at -= 1;
                self.chars.remove(self.at);
            }
            key::DELETE if self.at < self.chars.len() => drop(self.chars.remove(self.at)),
            c @ 0x20..=0x7e if e.mods & (CTRL | ALT) == 0 && self.chars.len() < 500 => {
                self.chars.insert(self.at, c as u8 as char);
                self.at += 1;
            }
            _ => return false,
        }
        true
    }

    pub fn draw(&self, s: &mut Scene, r: Rect) {
        s.round(r, 7, FOG);
        s.round([r[0] + 1, r[1] + 1, r[2] - 2, r[3] - 2], 6, VOID);
        // Keep the caret in view.
        let room = r[2] - 20;
        let wide = |a: usize, b: usize| width(BODY, &self.chars[a..b].iter().collect::<String>());
        let from = (0..self.at).find(|&i| wide(i, self.at) < room).unwrap_or(self.at);
        let fits = (from..=self.chars.len()).rev().find(|&i| wide(from, i) <= room).unwrap_or(from);
        let shown: String = self.chars[from..fits].iter().collect();
        s.label(BODY, &shown, [r[0] + 10, r[1], room, r[3]], LEFT, ICE);
        let x = r[0] + 10 + wide(from, self.at);
        s.fill([x, r[1] + 7, 2, r[3] - 14], ACCENT);
    }
}

/// A question that must be answered before anything else in the window.
pub struct Dialog {
    title: String,
    lines: Vec<String>,
    /// The first is the safe choice: it starts with the focus, and Esc means it.
    buttons: Vec<&'static str>,
    focus: usize,
    pub field: Option<Field>,
    icon: u8,
    size: (i32, i32),
}

impl Dialog {
    pub fn ask(icon: u8, title: String, lines: Vec<String>, buttons: Vec<&'static str>) -> Dialog {
        Dialog { title, lines, buttons, focus: 0, field: None, icon, size: (0, 0) }
    }

    /// Ask for a line of text. Enter means the last button.
    pub fn input(icon: u8, title: &str, start: &str, verb: &'static str) -> Dialog {
        let mut d = Dialog::ask(icon, String::from(title), Vec::new(), alloc::vec!["Cancel", verb]);
        d.field = Some(Field::new(start));
        d.focus = 1;
        d
    }

    /// Say what was wrong with the answer, and let the user try again.
    pub fn complain(&mut self, line: String) {
        self.lines = alloc::vec![line];
    }

    fn area(&self) -> Rect {
        let w = 420.min(self.size.0 - 16);
        let rows = self.lines.len() as i32 * 18 + self.field.is_some() as i32 * 36;
        let h = 114 + rows.max(20);
        [(self.size.0 - w) / 2, ((self.size.1 - h) / 3).max(4), w, h]
    }

    fn button(&self, i: usize) -> Rect {
        let [x, y, w, h] = self.area();
        let after: i32 = self.buttons[i..].iter().map(|b| button_width(b) + 8).sum();
        [x + w - 10 - after, y + h - 46, button_width(self.buttons[i]), 28]
    }

    pub fn draw(&mut self, s: &mut Scene, w: i32, h: i32) {
        self.size = (w, h);
        let r @ [x, y, w, _] = self.area();
        // Set off from the window behind it by a dark edge.
        s.round([r[0] - 1, r[1] - 1, r[2] + 2, r[3] + 2], 13, VOID);
        s.round(r, 12, STEEL);
        s.round([r[0] + 1, r[1] + 1, r[2] - 2, r[3] - 2], 11, SLATE);
        s.icon(self.icon, 64, x + 18, y + 18);
        let (left, room) = (x + 98, w - 116);
        s.label(INPUT, &self.title, [left, y + 18, room, 24], LEFT, SIGNAL);
        let mut at = y + 48;
        if let Some(f) = &self.field {
            f.draw(s, [left, at, room, 28]);
            at += 36;
        }
        for l in &self.lines {
            // Paths in the type that tells every character apart.
            s.label(if l.starts_with('/') { MONO } else { BODY }, l, [left, at, room, 18], LEFT, ICE);
            at += 18;
        }
        for (i, b) in self.buttons.iter().enumerate() {
            let look = if i == self.focus { Look::Focused } else { Look::Plain };
            button(s, self.button(i), b, look);
        }
    }

    /// Handle an event. Returns the number of the button chosen.
    pub fn event(&mut self, e: &Event) -> Option<usize> {
        let n = self.buttons.len();
        match (e.kind, e.code) {
            (event::KEY, key::ESCAPE) => return Some(0),
            (event::KEY, key::ENTER) => return Some(self.focus),
            (event::KEY, key::TAB) => {
                let step = if e.mods & SHIFT != 0 { n - 1 } else { 1 };
                self.focus = (self.focus + step) % n;
            }
            (event::KEY, code) => {
                if let Some(f) = &mut self.field {
                    f.key(e);
                } else if code == key::LEFT {
                    self.focus = (self.focus + n - 1) % n;
                } else if code == key::RIGHT {
                    self.focus = (self.focus + 1) % n;
                }
            }
            (event::PRESS, 1) => return (0..n).find(|&i| hit(self.button(i), e.x, e.y)),
            _ => {}
        }
        None
    }
}

/// A thumb at the right of `r`, if there are more than `shown` of `total` rows.
pub fn scrollbar(s: &mut Scene, r: Rect, first: usize, shown: usize, total: usize) {
    if total <= shown || total == 0 {
        return;
    }
    let len = (r[3] * shown as i32 / total as i32).max(24).min(r[3]);
    let room = (total - shown) as i32;
    let y = r[1] + (r[3] - len) * (first as i32).min(room) / room;
    s.round([r[0] + r[2] - 9, y, 6, len], 3, FOG);
}

/// The first row to show so that `at` is among `shown` rows.
pub fn follow(first: usize, at: usize, shown: usize) -> usize {
    if at < first {
        at
    } else if at >= first + shown.max(1) {
        at + 1 - shown.max(1)
    } else {
        first
    }
}
