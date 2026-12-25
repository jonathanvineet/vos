//! The text editor.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use vos::files::{self, name, resolve, why, DESKTOP};
use vos::ui::*;
use vos::widgets::*;
use vos::{sys, Error, FOREVER};

vos::main!(main);

const GUTTER: i32 = 48;
const CELL: i32 = 8;
const ROW: i32 = 18;
const STATUS: i32 = 24;
const MAX_FILE: usize = 512 * 1024;
const UNDO: usize = 200;
/// Characters all of them may hold.
const UNDO_SIZE: usize = 1 << 20;

enum Asking {
    /// Close, or stay.
    Unsaved,
    /// Where to save, and whether to close afterwards.
    Where(bool),
    /// Another program changed the file since it was opened.
    Changed(bool),
}

/// One change: at `at`, `old` lines were replaced by `new` lines.
struct Edit {
    at: usize,
    old: Vec<Vec<char>>,
    new: usize,
    caret: (usize, usize),
    /// Typing on one line counts as one change.
    typing: bool,
}

struct App {
    window: Window,
    size: (i32, i32),
    /// Empty until the document has a name.
    path: String,
    lines: Vec<Vec<char>>,
    row: usize,
    col: usize,
    /// Column to return to when moving through shorter lines.
    want: usize,
    first: usize,
    left: usize,
    undo: Vec<Edit>,
    dirty: bool,
    /// The version of the file that this document came from or was saved as.
    seen: Option<u32>,
    note: Option<String>,
    dialog: Option<(Dialog, Asking)>,
    done: bool,
}

fn main(_: usize, arg: &[u8]) -> u32 {
    let Ok(window) = Window::open(DESKTOP, "Editor", 720, 452) else { return 1 };
    let mut a = App {
        window,
        size: (720, 452),
        path: String::new(),
        lines: alloc::vec![Vec::new()],
        row: 0,
        col: 0,
        want: 0,
        first: 0,
        left: 0,
        undo: Vec::new(),
        dirty: false,
        seen: None,
        note: None,
        dialog: None,
        done: false,
    };
    if !arg.is_empty() {
        a.load(core::str::from_utf8(arg).unwrap_or(""));
    }
    a.retitle();
    while !a.done {
        if a.draw().is_err() {
            return 2;
        }
        let Ok(Some(e)) = a.window.event(FOREVER) else { return 3 };
        a.event(e);
        // Take whatever else is waiting before drawing.
        while let Ok(Some(e)) = a.window.event(0) {
            a.event(e);
        }
    }
    0
}

fn split(text: &str) -> Vec<Vec<char>> {
    text.split('\n').map(|l| l.chars().collect()).collect()
}

impl App {
    fn load(&mut self, path: &str) {
        let path = resolve("/home", path);
        // First, so that a change while it is being read is noticed later.
        let version = files::stat(&path).ok().map(|s| s.version);
        let refused = match files::read(&path, MAX_FILE) {
            // Never guess: saving a file we could not read exactly would ruin it.
            Ok(data) => match String::from_utf8(data) {
                Ok(text) => {
                    self.lines = split(&text);
                    self.seen = version;
                    None
                }
                Err(_) => Some("is not a text file"),
            },
            // A new file with this name.
            Err(Error::NotFound) => None,
            Err(e) => Some(why(e)),
        };
        match refused {
            None => self.path = path,
            Some(why) => self.note = Some(format!("{} {why}", name(&path))),
        }
    }

    fn text(&self) -> String {
        let mut s = String::new();
        for (i, l) in self.lines.iter().enumerate() {
            if i > 0 {
                s.push('\n');
            }
            s.extend(l);
        }
        s
    }

    fn retitle(&self) {
        let what = if self.path.is_empty() { "Untitled" } else { name(&self.path) };
        let _ = self.window.title(&format!("{}Editor - {what}", if self.dirty { "*" } else { "" }));
    }

    fn set_dirty(&mut self, dirty: bool) {
        if self.dirty != dirty {
            self.dirty = dirty;
            self.retitle();
        }
    }

    fn save(&mut self, close: bool, anyway: bool) {
        if self.path.is_empty() {
            let d = Dialog::input(icon::BATARANG, "Save in /home as", "", "Save");
            self.dialog = Some((d, Asking::Where(close)));
            return;
        }
        let now = files::stat(&self.path).ok().map(|s| s.version);
        if !anyway && now.is_some() && now != self.seen {
            let lines = alloc::vec![
                String::from("Another program changed it since you opened it."),
                String::from("Saving replaces those changes."),
            ];
            let title = format!("{} has changed", name(&self.path));
            let d = Dialog::ask(icon::BATARANG, title, lines, alloc::vec!["Keep editing", "Replace it"]);
            self.dialog = Some((d, Asking::Changed(close)));
            return;
        }
        match files::save(&self.path, self.text().as_bytes()) {
            Ok(()) => {
                self.seen = files::stat(&self.path).ok().map(|s| s.version);
                self.set_dirty(false);
                self.done = close;
            }
            Err(e) => self.note = Some(format!("Not saved: {} {}", self.path, why(e))),
        }
    }

    fn close(&mut self) {
        if !self.dirty {
            self.done = true;
            return;
        }
        let what = if self.path.is_empty() { "this document" } else { name(&self.path) };
        let d = Dialog::ask(
            icon::BATARANG,
            format!("Save changes to {what}?"),
            alloc::vec![String::from("They are lost if you do not save them.")],
            alloc::vec!["Keep editing", "Discard", "Save"],
        );
        self.dialog = Some((d, Asking::Unsaved));
    }

    fn answer(&mut self, button: usize) {
        let Some((mut d, what)) = self.dialog.take() else { return };
        match (what, button) {
            (_, 0) => {}
            (Asking::Unsaved, 1) => self.done = true,
            (Asking::Unsaved, _) => self.save(true, false),
            (Asking::Changed(close), _) => self.save(close, true),
            (Asking::Where(close), _) => {
                let typed = d.field.as_ref().map_or(String::new(), |f| f.text());
                let path = resolve("/home", typed.trim());
                let problem = if typed.trim().is_empty() || typed.trim().ends_with('/') {
                    Some(String::from("Type a name first."))
                } else if files::stat(&path).is_ok() {
                    Some(format!("{path} already exists."))
                } else {
                    None
                };
                if let Some(p) = problem {
                    d.complain(p);
                    self.dialog = Some((d, Asking::Where(close)));
                    return;
                }
                self.path = path;
                self.save(close, false);
                if self.dirty {
                    // It did not work, so it still has no name.
                    self.path = String::new();
                }
                self.retitle();
            }
        }
    }

    // --- editing ------------------------------------------------------------

    /// Replace `n` lines at `at`, remembering how to go back.
    fn replace(&mut self, at: usize, n: usize, new: Vec<Vec<char>>, typing: bool) {
        let count = new.len();
        let old: Vec<_> = self.lines.splice(at..at + n, new).collect();
        let joins = |u: &Edit| typing && u.typing && u.at == at && u.new == 1 && n == 1 && count == 1;
        if !self.undo.last().is_some_and(joins) {
            if self.undo.len() == UNDO {
                self.undo.remove(0);
            }
            self.undo.push(Edit { at, old, new: count, caret: (self.row, self.col), typing });
            let size = |u: &Edit| u.old.iter().map(|l| l.len()).sum::<usize>();
            let mut total: usize = self.undo.iter().map(size).sum();
            while total > UNDO_SIZE && self.undo.len() > 1 {
                total -= size(&self.undo.remove(0));
            }
        }
        self.set_dirty(true);
    }

    fn undo(&mut self) {
        let Some(u) = self.undo.pop() else { return };
        self.lines.splice(u.at..u.at + u.new, u.old);
        (self.row, self.col) = u.caret;
        self.want = self.col;
        self.set_dirty(true);
    }

    fn full(&self) -> bool {
        // Close enough: characters rather than bytes.
        self.lines.iter().map(|l| l.len() + 1).sum::<usize>() >= MAX_FILE
    }

    fn insert(&mut self, c: char) {
        if self.full() {
            self.note = Some(String::from("The document has reached the largest size"));
            return;
        }
        let mut line = self.lines[self.row].clone();
        if c == '\n' {
            let rest = line.split_off(self.col);
            // Keep the indentation.
            let lead: Vec<char> = line.iter().copied().take_while(|c| *c == ' ').collect();
            let col = lead.len();
            let next = lead.into_iter().chain(rest).collect();
            self.replace(self.row, 1, alloc::vec![line, next], false);
            self.row += 1;
            self.col = col;
        } else {
            line.insert(self.col, c);
            self.replace(self.row, 1, alloc::vec![line], true);
            self.col += 1;
        }
        self.want = self.col;
    }

    fn delete_back(&mut self) {
        if self.col > 0 {
            let mut line = self.lines[self.row].clone();
            line.remove(self.col - 1);
            self.replace(self.row, 1, alloc::vec![line], true);
            self.col -= 1;
        } else if self.row > 0 {
            let mut line = self.lines[self.row - 1].clone();
            let col = line.len();
            line.extend(&self.lines[self.row]);
            self.replace(self.row - 1, 2, alloc::vec![line], false);
            self.row -= 1;
            self.col = col;
        }
        self.want = self.col;
    }

    fn delete_ahead(&mut self) {
        if self.col < self.lines[self.row].len() {
            let mut line = self.lines[self.row].clone();
            line.remove(self.col);
            self.replace(self.row, 1, alloc::vec![line], true);
        } else if self.row + 1 < self.lines.len() {
            let mut line = self.lines[self.row].clone();
            line.extend(&self.lines[self.row + 1]);
            self.replace(self.row, 2, alloc::vec![line], false);
        }
    }

    fn to_row(&mut self, row: usize) {
        self.row = row.min(self.lines.len() - 1);
        self.col = self.want.min(self.lines[self.row].len());
    }

    fn rows(&self) -> usize {
        ((self.size.1 - STATUS) / ROW).max(1) as usize
    }
    fn columns(&self) -> usize {
        ((self.size.0 - GUTTER - 20) / CELL).max(8) as usize
    }

    fn event(&mut self, e: Event) {
        match e.kind {
            event::SIZE => return self.size = (e.x, e.y),
            event::CLOSE if self.dialog.is_none() => return self.close(),
            event::CLOSE | event::MOVE | event::RELEASE | event::FOCUS => return,
            _ => {}
        }
        if let Some((d, _)) = &mut self.dialog {
            if let Some(b) = d.event(&e) {
                self.answer(b);
            }
            return;
        }
        self.note = None;
        let ctrl = e.mods & CTRL != 0;
        let len = self.lines[self.row].len();
        match (e.kind, e.code) {
            (event::KEY, c) if ctrl => match c as u8 as char {
                _ if c == key::HOME => (self.row, self.col, self.want) = (0, 0, 0),
                _ if c == key::END => {
                    self.want = usize::MAX;
                    self.to_row(usize::MAX);
                }
                _ if c > 0x7f => {}
                's' => self.save(false, false),
                'z' => self.undo(),
                'w' => self.close(),
                'k' => {
                    // Cut the whole line away.
                    let last = self.lines.len() == 1;
                    self.replace(self.row, 1, if last { alloc::vec![Vec::new()] } else { Vec::new() }, false);
                    self.to_row(self.row);
                }
                _ => {}
            },
            (event::KEY, key::UP) => self.to_row(self.row.saturating_sub(1)),
            (event::KEY, key::DOWN) => self.to_row(self.row + 1),
            (event::KEY, key::PAGE_UP) => self.to_row(self.row.saturating_sub(self.rows())),
            (event::KEY, key::PAGE_DOWN) => self.to_row(self.row + self.rows()),
            (event::KEY, key::LEFT | key::RIGHT | key::HOME | key::END) => {
                match e.code {
                    key::HOME => self.col = 0,
                    key::END => self.col = len,
                    key::LEFT if self.col > 0 => self.col -= 1,
                    key::RIGHT if self.col < len => self.col += 1,
                    key::LEFT if self.row > 0 => {
                        self.row -= 1;
                        self.col = self.lines[self.row].len();
                    }
                    key::RIGHT if self.row + 1 < self.lines.len() => {
                        self.row += 1;
                        self.col = 0;
                    }
                    _ => {}
                }
                self.want = self.col;
            }
            (event::KEY, key::ENTER) => self.insert('\n'),
            (event::KEY, key::TAB) => (0..4 - self.col % 4).for_each(|_| self.insert(' ')),
            (event::KEY, key::BACKSPACE) => self.delete_back(),
            (event::KEY, key::DELETE) => self.delete_ahead(),
            (event::KEY, c @ 0x20..=0x7e) => self.insert(c as u8 as char),
            (event::WHEEL, _) => self.to_row(self.row.saturating_add_signed(3 * e.y as isize)),
            (event::PRESS, 1) => {
                let row = self.first + (e.y.max(0) / ROW) as usize;
                self.want = self.left + ((e.x - GUTTER - 6 + CELL / 2).max(0) / CELL) as usize;
                self.to_row(row);
                self.want = self.col;
            }
            _ => {}
        }
    }

    fn draw(&mut self) -> sys::Result<()> {
        let (w, h) = self.size;
        let (rows, columns) = (self.rows(), self.columns());
        self.first = follow(self.first, self.row, rows);
        self.left = follow(self.left, self.col, columns);
        let mut s = Scene::new();
        s.fill([0, 0, GUTTER, h - STATUS], VOID);
        for (i, line) in self.lines.iter().enumerate().skip(self.first).take(rows) {
            let y = (i - self.first) as i32 * ROW;
            let here = i == self.row;
            if here {
                s.fill([GUTTER, y, w - GUTTER, ROW], SLATE);
            }
            let number = format!("{}", i + 1);
            s.label(BODY, &number, [0, y, GUTTER - 8, ROW], RIGHT, if here { ICE } else { FOG });
            let shown: String =
                line.iter().skip(self.left).take(columns).map(|&c| if c == '\t' { ' ' } else { c }).collect();
            // Headings stand out and comments step back.
            let start = line.iter().find(|c| **c != ' ').copied();
            let colour = match start {
                Some('#') => SIGNAL,
                Some('/') if line.windows(2).any(|p| p == ['/', '/']) => FOG,
                _ => ICE,
            };
            s.text(BODY, &shown, GUTTER + 6, y, colour);
            if here {
                let x = GUTTER + 6 + (self.col - self.left) as i32 * CELL;
                s.fill([x - 1, y + 1, 2, ROW - 2], SIGNAL);
            }
        }
        scrollbar(&mut s, [0, 0, w, h - STATUS], self.first, rows, self.lines.len());
        let y = h - STATUS;
        s.fill([0, y, w, STATUS], VOID);
        s.fill([0, y, w, 1], STEEL);
        let state = match (&self.note, self.dirty) {
            (Some(n), _) => n.as_str(),
            (None, true) => "Not saved. Ctrl+S saves",
            (None, false) if self.path.is_empty() => "New document",
            (None, false) => "Saved",
        };
        let strong = self.note.is_some();
        s.label(LABEL, state, [12, y, w - 200, STATUS], LEFT, if strong { SIGNAL } else { FOG });
        let place = format!("Line {}, column {}", self.row + 1, self.col + 1);
        s.label(LABEL, &place, [w - 192, y, 180, STATUS], RIGHT, FOG);
        if let Some((d, _)) = &mut self.dialog {
            d.draw(&mut s, w, h);
        }
        self.window.draw(&s)
    }
}
