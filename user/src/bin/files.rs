//! The file browser.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use vos::files::{self, join, name, parent, why, DESKTOP};
use vos::ui::*;
use vos::widgets::*;
use vos::{sys, text, Stat};

vos::main!(main);

const SIDE: i32 = 150;
const TOOLS: i32 = 44;
const HEAD_ROW: i32 = 26;
const ROW: i32 = 24;
const FOOT: i32 = 26;
const PLACES: [(&str, &str); 4] =
    [("Home", "/home"), ("Documents", "/home/Documents"), ("System", "/system"), ("Disk", "/")];
const ACTIONS: [&str; 4] = ["New file", "New folder", "Rename", "Delete"];
/// Other programs change files too, so look again this often.
const LOOK_US: u64 = 2_000_000;

enum Asking {
    NewFile,
    NewFolder,
    Rename(String),
    Delete(String),
}

struct App {
    window: Window,
    size: (i32, i32),
    at: String,
    list: Vec<(String, Stat)>,
    selected: usize,
    first: usize,
    /// Something to tell the user, until they do something else.
    note: Option<String>,
    dialog: Option<(Dialog, Asking)>,
    focused: bool,
}

fn main(_: usize, arg: &[u8]) -> u32 {
    let Ok(window) = Window::open(DESKTOP, "Files", 680, 420) else { return 1 };
    let mut a = App {
        window,
        size: (680, 420),
        at: String::new(),
        list: Vec::new(),
        selected: 0,
        first: 0,
        note: None,
        dialog: None,
        focused: true,
    };
    a.go("/home", None);
    // A folder to show, or a file to show where it is.
    match core::str::from_utf8(arg) {
        Ok(p) if !p.is_empty() => match files::stat(p) {
            Ok(s) if s.folder == 0 => a.go(parent(p), Some(name(p))),
            _ => a.go(p, None),
        },
        _ => {}
    }
    loop {
        if a.draw().is_err() {
            return 2;
        }
        match a.window.event(LOOK_US) {
            Ok(Some(e)) if e.kind == event::CLOSE => return 0,
            Ok(Some(e)) => a.event(e),
            // Not under a dialog, which is about something in this folder.
            Ok(None) if a.dialog.is_none() => a.refresh(),
            Ok(None) => {}
            Err(_) => return 3,
        }
    }
}

impl App {
    fn go(&mut self, path: &str, select: Option<&str>) {
        match files::list(path) {
            Ok(list) => {
                self.selected = select.and_then(|s| list.iter().position(|(n, _)| n == s)).unwrap_or(0);
                (self.list, self.first) = (list, 0);
                self.at = String::from(path);
                let _ = self.window.title(&format!("Files - {path}"));
            }
            Err(e) => self.note = Some(format!("{path} {}", why(e))),
        }
    }

    fn refresh(&mut self) {
        let keep = self.list.get(self.selected).map(|(n, _)| n.clone());
        match files::list(&self.at) {
            Ok(list) => {
                let last = list.len().saturating_sub(1);
                let same = keep.and_then(|k| list.iter().position(|(n, _)| *n == k));
                self.selected = same.unwrap_or(self.selected.min(last));
                self.list = list;
            }
            // The folder is gone. Go to one that is not.
            Err(_) => {
                let up = String::from(parent(&self.at));
                self.go(if up == self.at { "/home" } else { &up }, None);
            }
        }
    }

    fn rows(&self) -> usize {
        ((self.size.1 - TOOLS - HEAD_ROW - FOOT) / ROW).max(1) as usize
    }

    fn action(&self, i: usize) -> Rect {
        let x: i32 = ACTIONS[..i].iter().map(|a| button_width(a) + 8).sum();
        [SIDE + 13 + x, 8, button_width(ACTIONS[i]), 28]
    }

    fn can_change(&self) -> bool {
        self.at == "/home" || self.at.starts_with("/home/")
    }

    fn draw(&mut self) -> sys::Result<()> {
        let (w, h) = self.size;
        let mut s = Scene::new();
        s.fill([0, 0, SIDE, h], VOID);
        s.fill([SIDE, 0, 1, h], STEEL);
        for (i, (label, path)) in PLACES.iter().enumerate() {
            let y = 8 + i as i32 * ROW;
            if *path == self.at {
                s.fill([0, y, SIDE, ROW], IRON);
                s.fill([0, y, 3, ROW], SIGNAL);
            }
            s.label(BODY, label, [16, y, SIDE - 20, ROW], LEFT, ICE);
        }

        for (i, label) in ACTIONS.iter().enumerate() {
            let usable = self.can_change() && (i < 2 || !self.list.is_empty());
            button(&mut s, self.action(i), label, if usable { Look::Plain } else { Look::Disabled });
        }

        let left = SIDE + 18;
        let (size_at, date_at) = (w - 190, w - 14);
        let head = |s: &mut Scene, text, x, w, align| s.label(LABEL, text, [x, TOOLS, w, HEAD_ROW], align, FOG);
        head(&mut s, "Name", left, 200, LEFT);
        head(&mut s, "Size", size_at - 100, 100, RIGHT);
        head(&mut s, "Changed", date_at - 100, 100, RIGHT);
        s.fill([SIDE + 1, TOOLS + HEAD_ROW - 1, w, 1], STEEL);

        let rows = self.rows();
        self.first = follow(self.first, self.selected, rows).min(self.list.len().saturating_sub(rows));
        let now = sys::time();
        for (i, (n, st)) in self.list.iter().enumerate().skip(self.first).take(rows) {
            let y = TOOLS + HEAD_ROW + (i - self.first) as i32 * ROW;
            let (mut strong, mut weak) = (ICE, FOG);
            if i == self.selected {
                let r = [SIDE + 6, y, w - SIDE - 16, ROW];
                s.fill(r, if self.focused { ICE } else { IRON });
                strong = if self.focused { VOID } else { ICE };
                weak = strong;
            }
            let folder = st.folder != 0;
            let shown = format!("{n}{}", if folder { "/" } else { "" });
            s.label(BODY, &shown, [left, y, size_at - 80 - left, ROW], LEFT, strong);
            let size = if folder { String::from("-") } else { text::size(st.size) };
            s.label(BODY, &size, [size_at - 100, y, 100, ROW], RIGHT, weak);
            s.label(BODY, &text::when(st.changed, now), [date_at - 110, y, 110, ROW], RIGHT, weak);
        }
        if self.list.is_empty() {
            s.model(icon::CAPSULE, 160, SIDE + (w - SIDE - 160) / 2, TOOLS + HEAD_ROW + 20);
            s.label(BODY, "This folder is empty", [SIDE, TOOLS + HEAD_ROW + 190, w - SIDE, 20], CENTRE, ICE);
        }
        let list_area = [SIDE, TOOLS + HEAD_ROW, w - SIDE, rows as i32 * ROW];
        scrollbar(&mut s, list_area, self.first, rows, self.list.len());

        let foot = [left, h - FOOT, w - left - 8, FOOT];
        match (&self.note, self.can_change()) {
            (Some(n), _) => s.label(LABEL, n, foot, LEFT, SIGNAL),
            (None, false) => s.label(LABEL, "Only files under /home can be changed", foot, LEFT, FOG),
            (None, true) => {
                let n = self.list.len();
                let line = format!("{n} item{}", if n == 1 { "" } else { "s" });
                s.label(LABEL, &line, foot, LEFT, FOG);
            }
        }
        if let Some((d, _)) = &mut self.dialog {
            d.draw(&mut s, w, h);
        }
        self.window.draw(&s)
    }

    fn event(&mut self, e: Event) {
        match e.kind {
            event::SIZE => return self.size = (e.x, e.y),
            event::FOCUS => return self.focused = e.code == 1,
            event::MOVE | event::RELEASE => return,
            _ => {}
        }
        if let Some((d, _)) = &mut self.dialog {
            if let Some(b) = d.event(&e) {
                self.answer(b);
            }
            return;
        }
        self.note = None;
        let last = self.list.len().saturating_sub(1);
        match (e.kind, e.code) {
            (event::KEY, key::UP) => self.selected = self.selected.saturating_sub(1),
            (event::KEY, key::DOWN) => self.selected = (self.selected + 1).min(last),
            (event::KEY, key::HOME) => self.selected = 0,
            (event::KEY, key::END) => self.selected = last,
            (event::KEY, key::PAGE_UP) => self.selected = self.selected.saturating_sub(self.rows()),
            (event::KEY, key::PAGE_DOWN) => self.selected = (self.selected + self.rows()).min(last),
            (event::KEY, key::ENTER) => self.open(),
            (event::KEY, key::BACKSPACE) => {
                let (up, from) = (String::from(parent(&self.at)), String::from(name(&self.at)));
                self.go(&up, Some(&from));
            }
            (event::KEY, key::DELETE) => self.act(3),
            (event::KEY, c) if c == key::F1 + 1 => self.act(2),
            (event::KEY, c) if e.mods & CTRL != 0 && c == 'n' as u32 => self.act(0),
            // Typing a letter goes to the next name that begins with it.
            (event::KEY, c @ 0x21..=0x7e) => {
                let c = (c as u8).to_ascii_lowercase();
                let n = self.list.len();
                let hit = |i: &usize| self.list[*i].0.as_bytes().first().map(|b| b.to_ascii_lowercase()) == Some(c);
                if let Some(i) = (1..=n).map(|k| (self.selected + k) % n).find(hit) {
                    self.selected = i;
                }
            }
            (event::WHEEL, _) => {
                self.selected = self.selected.saturating_add_signed(3 * e.y as isize).min(last);
            }
            (event::PRESS, 1) => self.press(e),
            _ => {}
        }
    }

    fn press(&mut self, e: Event) {
        if e.x < SIDE {
            if let Some((_, path)) = PLACES.get(((e.y - 8).max(0) / ROW) as usize) {
                self.go(path, None);
            }
            return;
        }
        if let Some(i) = (0..4).find(|&i| hit(self.action(i), e.x, e.y)) {
            return self.act(i);
        }
        let row = (e.y - TOOLS - HEAD_ROW).div_euclid(ROW);
        if row >= 0 && (row as usize) < self.rows() {
            let i = self.first + row as usize;
            if i < self.list.len() {
                self.selected = i;
                if e.mods & DOUBLE != 0 {
                    self.open();
                }
            }
        }
    }

    fn open(&mut self) {
        let Some((n, s)) = self.list.get(self.selected) else { return };
        let path = join(&self.at, n);
        if s.folder != 0 {
            self.go(&path, None);
        } else if sys::launch(DESKTOP, "editor", &path).is_err() {
            self.note = Some(String::from("The editor could not be opened"));
        }
    }

    fn act(&mut self, i: usize) {
        if !self.can_change() || (i >= 2 && self.list.is_empty()) {
            return;
        }
        let chosen = self.list.get(self.selected).map_or(String::new(), |(n, _)| n.clone());
        self.dialog = Some(match i {
            0 => (Dialog::input(icon::CAPSULE, "Name of the new file", "", "Create file"), Asking::NewFile),
            1 => (Dialog::input(icon::CAPSULE, "Name of the new folder", "", "Create folder"), Asking::NewFolder),
            2 => (Dialog::input(icon::CAPSULE, "New name", &chosen, "Rename"), Asking::Rename(chosen)),
            _ => {
                let lines = alloc::vec![join(&self.at, &chosen), String::from("This cannot be undone.")];
                let title = format!("Delete {chosen}?");
                (Dialog::ask(icon::GARGOYLE, title, lines, alloc::vec!["Keep", "Delete"]), Asking::Delete(chosen))
            }
        });
    }

    fn answer(&mut self, button: usize) {
        let Some((mut d, what)) = self.dialog.take() else { return };
        if button == 0 {
            return;
        }
        let typed = d.field.as_ref().map_or(String::new(), |f| f.text());
        let typed = typed.trim();
        if d.field.is_some() && (typed.is_empty() || typed.contains('/') || typed == "." || typed == "..") {
            d.complain(String::from("That is not a usable name."));
            self.dialog = Some((d, what));
            return;
        }
        let path = join(&self.at, typed);
        let r = match &what {
            Asking::NewFile if files::stat(&path).is_ok() => Err(vos::Error::Exists),
            Asking::NewFile => files::save(&path, b""),
            Asking::NewFolder => files::new_folder(&path),
            Asking::Rename(old) if old == typed => Ok(()),
            Asking::Rename(old) => files::rename(&join(&self.at, old), &path),
            Asking::Delete(n) => files::remove(&join(&self.at, n)),
        };
        match (r, &what) {
            (Ok(()), Asking::Delete(_)) => self.refresh(),
            (Ok(()), _) => {
                let at = self.at.clone();
                self.go(&at, Some(typed));
            }
            (Err(e), Asking::Delete(n)) => self.note = Some(format!("{n} {}", why(e))),
            (Err(e), _) => {
                d.complain(format!("{typed} {}", why(e)));
                self.dialog = Some((d, what));
            }
        }
    }
}
