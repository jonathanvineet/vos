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
    Find,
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
    redo: Vec<Edit>,
    /// The other end of what is selected.
    mark: Option<(usize, usize)>,
    /// The button of the mouse is down.
    dragging: bool,
    /// What was last looked for.
    find: String,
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
        redo: Vec::new(),
        mark: None,
        dragging: false,
        find: String::new(),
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
            let d = Dialog::input(icon::EDITOR, "Save in /home as", "", "Save");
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
            let d = Dialog::ask(icon::EDITOR, title, lines, alloc::vec!["Keep editing", "Replace it"]);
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
            icon::EDITOR,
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
            (Asking::Find, _) => {
                self.find = d.field.as_ref().map_or(String::new(), |f| f.text());
                self.find_next();
            }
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
        self.redo.clear();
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
        if let Some(u) = self.undo.pop() {
            let back = self.turn_back(u);
            self.redo.push(back);
        }
    }

    fn redo(&mut self) {
        if let Some(u) = self.redo.pop() {
            let back = self.turn_back(u);
            self.undo.push(back);
        }
    }

    /// Take a change back. Returns the change that makes it again.
    fn turn_back(&mut self, u: Edit) -> Edit {
        let new = u.old.len();
        let old = self.lines.splice(u.at..u.at + u.new, u.old).collect();
        let back = Edit { at: u.at, old, new, caret: (self.row, self.col), typing: false };
        let row = u.caret.0.min(self.lines.len() - 1);
        (self.row, self.col) = (row, u.caret.1.min(self.lines[row].len()));
        self.want = self.col;
        self.mark = None;
        self.set_dirty(true);
        back
    }

    /// What is selected, from where to where.
    fn selection(&self) -> Option<((usize, usize), (usize, usize))> {
        let (m, here) = (self.mark?, (self.row, self.col));
        (m != here).then(|| (m.min(here), m.max(here)))
    }

    fn selected(&self) -> Option<String> {
        let ((r, c), (r2, c2)) = self.selection()?;
        let mut s = String::new();
        for i in r..=r2 {
            let l = &self.lines[i];
            let from = if i == r { c } else { 0 };
            let to = if i == r2 { c2 } else { l.len() };
            s.extend(&l[from..to]);
            if i < r2 {
                s.push('\n');
            }
        }
        Some(s)
    }

    /// Put `text` in the place of what is selected, or at the caret.
    fn put(&mut self, text: &str) {
        let here = (self.row, self.col);
        let ((r, c), (r2, c2)) = self.selection().unwrap_or((here, here));
        if self.full() && !text.is_empty() || text.len() > MAX_FILE {
            self.note = Some(String::from("The document has reached the largest size"));
            return;
        }
        let mut new = split(text);
        let last = new.len() - 1;
        let col = new[last].len() + if last == 0 { c } else { 0 };
        new[last].extend_from_slice(&self.lines[r2][c2..]);
        new[0].splice(0..0, self.lines[r][..c].iter().copied());
        self.replace(r, r2 - r + 1, new, false);
        (self.row, self.col, self.want) = (r + last, col, col);
        self.mark = None;
    }

    fn copy(&mut self) -> bool {
        // Without a selection it is the line.
        let text = self.selected().unwrap_or_else(|| self.lines[self.row].iter().chain(&['\n']).collect());
        match sys::copy(DESKTOP, &text) {
            Ok(()) => true,
            Err(e) => {
                self.note = Some(format!("Not copied: this {}", why(e)));
                false
            }
        }
    }

    /// Go to the next place with what is looked for, from the top again if need be.
    fn find_next(&mut self) {
        let want: Vec<char> = self.find.to_lowercase().chars().collect();
        if want.is_empty() {
            return;
        }
        let n = self.lines.len();
        for k in 0..=n {
            let i = (self.row + k) % n;
            let from = if k == 0 { self.col } else { 0 };
            let line = &self.lines[i];
            let same = |w: &[char]| w.iter().zip(&want).all(|(a, b)| a.to_ascii_lowercase() == *b);
            if let Some(at) = line.get(from..).and_then(|l| l.windows(want.len()).position(same)) {
                self.mark = Some((i, from + at));
                (self.row, self.col) = (i, from + at + want.len());
                self.want = self.col;
                return;
            }
        }
        self.note = Some(format!("There is no \"{}\"", self.find));
    }

    fn full(&self) -> bool {
        // Close enough: characters rather than bytes.
        self.lines.iter().map(|l| l.len() + 1).sum::<usize>() >= MAX_FILE
    }

    fn insert(&mut self, c: char) {
        if self.selection().is_some() {
            self.put("");
        }
        self.mark = None;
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
        if self.selection().is_some() {
            return self.put("");
        }
        self.mark = None;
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
        if self.selection().is_some() {
            return self.put("");
        }
        self.mark = None;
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
            event::RELEASE => return self.dragging = false,
            event::MOVE if self.dragging && self.dialog.is_none() => return self.point(e),
            event::CLOSE | event::MOVE | event::FOCUS => return,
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
        let moves = matches!(e.code, key::UP | key::DOWN | key::LEFT | key::RIGHT | key::HOME | key::END | key::PAGE_UP | key::PAGE_DOWN);
        if e.kind == event::KEY && moves {
            if e.mods & SHIFT != 0 {
                self.mark = self.mark.or(Some((self.row, self.col)));
            } else {
                self.mark = None;
            }
        }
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
                'y' => self.redo(),
                'c' => drop(self.copy()),
                'x' => {
                    if self.copy() {
                        if self.selection().is_some() {
                            self.put("");
                        } else {
                            self.cut_line();
                        }
                    }
                }
                'v' => match sys::paste(DESKTOP) {
                    Ok(t) if t.is_empty() => self.note = Some(String::from("The clipboard is empty")),
                    Ok(t) => self.put(&t),
                    Err(_) => {}
                },
                'a' => {
                    self.mark = Some((0, 0));
                    self.want = usize::MAX;
                    self.to_row(usize::MAX);
                    self.want = self.col;
                }
                'f' => self.dialog = Some((Dialog::input(icon::EDITOR, "Find", &self.find, "Find next"), Asking::Find)),
                'g' => self.find_next(),
                'w' => self.close(),
                'k' => self.cut_line(),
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
            (event::KEY, key::ESCAPE) => self.mark = None,
            (event::KEY, c) if c == key::F1 + 2 => self.find_next(),
            (event::KEY, key::ENTER) => self.insert('\n'),
            (event::KEY, key::TAB) => (0..4 - self.col % 4).for_each(|_| self.insert(' ')),
            (event::KEY, key::BACKSPACE) => self.delete_back(),
            (event::KEY, key::DELETE) => self.delete_ahead(),
            (event::KEY, c @ 0x20..=0x7e) => self.insert(c as u8 as char),
            (event::WHEEL, _) => {
                self.mark = None;
                self.to_row(self.row.saturating_add_signed(3 * e.y as isize));
            }
            (event::PRESS, 1) => {
                if e.mods & SHIFT != 0 {
                    self.mark = self.mark.or(Some((self.row, self.col)));
                }
                self.point(e);
                if e.mods & SHIFT == 0 {
                    self.mark = Some((self.row, self.col));
                }
                self.dragging = true;
                if e.mods & DOUBLE != 0 {
                    self.select_word();
                }
            }
            _ => {}
        }
    }

    /// Take the whole line away.
    fn cut_line(&mut self) {
        let last = self.lines.len() == 1;
        self.replace(self.row, 1, if last { alloc::vec![Vec::new()] } else { Vec::new() }, false);
        self.mark = None;
        self.to_row(self.row);
    }

    /// Put the caret where the pointer is.
    fn point(&mut self, e: Event) {
        let row = (self.first as i32 + e.y.div_euclid(ROW)).max(0) as usize;
        self.want = self.left + ((e.x - GUTTER - 6 + CELL / 2).max(0) / CELL) as usize;
        self.to_row(row);
        self.want = self.col;
    }

    fn select_word(&mut self) {
        let line = &self.lines[self.row];
        let word = |c: &char| c.is_alphanumeric() || *c == '_';
        let from = line[..self.col].iter().rposition(|c| !word(c)).map_or(0, |i| i + 1);
        let to = line[self.col..].iter().position(|c| !word(c)).map_or(line.len(), |i| self.col + i);
        if from < to {
            self.mark = Some((self.row, from));
            (self.col, self.want, self.dragging) = (to, to, false);
        }
    }

    fn draw(&mut self) -> sys::Result<()> {
        let (w, h) = self.size;
        let (rows, columns) = (self.rows(), self.columns());
        self.first = follow(self.first, self.row, rows);
        self.left = follow(self.left, self.col, columns);
        let mut s = Scene::new();
        for (i, line) in self.lines.iter().enumerate().skip(self.first).take(rows) {
            let y = (i - self.first) as i32 * ROW;
            let here = i == self.row;
            if here {
                s.round([GUTTER - 2, y, w - GUTTER - 10, ROW], 4, SLATE);
            }
            if let Some((a, b)) = self.selection().filter(|(a, b)| (a.0..=b.0).contains(&i)) {
                let from = if i == a.0 { a.1 } else { 0 };
                // An end of line that is selected shows as half a character.
                let to = if i == b.0 { b.1 } else { line.len() };
                let end = if i < b.0 { CELL / 2 } else { 0 };
                let x = |c: usize| c.saturating_sub(self.left).min(columns) as i32 * CELL;
                s.fill([GUTTER + 6 + x(from), y, x(to) - x(from) + end, ROW], STEEL);
            }
            let number = format!("{}", i + 1);
            s.label(MONO, &number, [0, y, GUTTER - 8, ROW], RIGHT, if here { ICE } else { FOG });
            let shown: String =
                line.iter().skip(self.left).take(columns).map(|&c| if c == '\t' { ' ' } else { c }).collect();
            // Headings stand out and comments step back.
            let start = line.iter().find(|c| **c != ' ').copied();
            let colour = match start {
                Some('#') => ACCENT,
                Some('/') if line.windows(2).any(|p| p == ['/', '/']) => FOG,
                _ => ICE,
            };
            s.text(MONO, &shown, GUTTER + 6, y, colour);
            if here {
                let x = GUTTER + 6 + (self.col - self.left) as i32 * CELL;
                s.fill([x - 1, y + 1, 2, ROW - 2], ACCENT);
            }
        }
        scrollbar(&mut s, [0, 0, w, h - STATUS], self.first, rows, self.lines.len());
        let y = h - STATUS;
        s.fill([0, y, w, STATUS], SLATE);
        s.fill([0, y, w, 1], VOID);
        let state = match (&self.note, self.dirty) {
            (Some(n), _) => n.as_str(),
            (None, true) => "Not saved. Ctrl+S saves",
            (None, false) if self.path.is_empty() => "New document",
            (None, false) => "Saved",
        };
        let strong = self.note.is_some();
        s.label(LABEL, state, [12, y, w - 200, STATUS], LEFT, if strong { SIGNAL } else { FOG });
        let place = match self.selection() {
            Some((a, b)) if a.0 == b.0 => format!("{} selected", b.1 - a.1),
            Some((a, b)) => format!("{} lines selected", b.0 - a.0 + 1),
            None => format!("Line {}, column {}", self.row + 1, self.col + 1),
        };
        s.label(LABEL, &place, [w - 192, y, 180, STATUS], RIGHT, FOG);
        if let Some((d, _)) = &mut self.dialog {
            d.draw(&mut s, w, h);
        }
        self.window.draw(&s)
    }
}
