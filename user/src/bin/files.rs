//! The file browser.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::cmp::Reverse;
use vos::files::{self, join, name, parent, why, Trashed, DESKTOP, DISK, TRASH};
use vos::ui::*;
use vos::widgets::*;
use vos::{sys, text, Stat};

vos::main!(main);

const SIDE: i32 = 150;
const TOOLS: i32 = 44;
const HEAD_ROW: i32 = 26;
const ROW: i32 = 26;
const FOOT: i32 = 28;
const PLACES: [(&str, &str, u8); 5] = [
    ("Home", "/home", icon::FILES),
    ("Documents", "/home/Documents", icon::EDITOR),
    ("Trash", TRASH, icon::TRASH),
    ("System", "/system", icon::SHIELD),
    ("Disk", "/", icon::APPS),
];
const ACTIONS: [&str; 4] = ["New file", "New folder", "Rename", "Delete"];
const TRASH_ACTIONS: [&str; 3] = ["Put back", "Delete for good", "Empty the trash"];
/// Other programs change files too, so look again this often.
const LOOK_US: u64 = 2_000_000;
/// Changes that can be undone.
const UNDO: usize = 20;
/// Most of a file that is read to show what is in it, and lines shown.
const PEEK: usize = 64 * 1024;
const PEEK_LINES: usize = 14;

enum Asking {
    NewFile,
    NewFolder,
    Rename(String),
    /// For good. Paths.
    Delete(Vec<String>),
    Empty,
}

/// Something that was done, and what there is to take back.
enum Done {
    Trashed(Vec<String>),
    /// From, to.
    Moved(Vec<(String, String)>),
}

/// A line of the list.
#[derive(Clone)]
struct Item {
    name: String,
    stat: Stat,
    /// In the trash, all there is to know about it.
    trashed: Option<Trashed>,
}

struct App {
    window: Window,
    size: (i32, i32),
    at: String,
    list: Vec<Item>,
    /// Where the keyboard is.
    selected: usize,
    /// Everything that is selected, by name. Empty if it is only that one.
    marked: Vec<String>,
    /// Where a selection with Shift began.
    anchor: usize,
    first: usize,
    /// Column to sort by, and whether the largest comes first.
    sort: (usize, bool),
    hidden: bool,
    /// What was cut here, as it is on the clipboard.
    cut: String,
    undo: Vec<Done>,
    /// Something to tell the user, until they do something else.
    note: Option<String>,
    dialog: Option<(Dialog, Asking)>,
    /// What is in a file, in lines.
    peek: Option<(String, Vec<String>)>,
    /// Of the disk: all, free.
    space: (u64, u64),
    focused: bool,
}

fn main(_: usize, arg: &[u8]) -> u32 {
    let Ok(window) = Window::open(DESKTOP, "Files", 720, 440) else { return 1 };
    let mut a = App {
        window,
        size: (720, 440),
        at: String::new(),
        list: Vec::new(),
        selected: 0,
        marked: Vec::new(),
        anchor: 0,
        first: 0,
        sort: (0, false),
        hidden: false,
        cut: String::new(),
        undo: Vec::new(),
        note: None,
        dialog: None,
        peek: None,
        space: (0, 0),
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

fn count(n: usize) -> String {
    format!("{n} item{}", if n == 1 { "" } else { "s" })
}

impl App {
    fn in_trash(&self) -> bool {
        self.at == TRASH
    }

    fn can_change(&self) -> bool {
        !self.in_trash() && (self.at == "/home" || self.at.starts_with("/home/"))
    }

    /// Everything in the folder `path`, in order.
    fn load(&self, path: &str) -> sys::Result<Vec<Item>> {
        let mut all: Vec<Item> = if path == TRASH {
            // It is made when it is first needed.
            files::trashed().into_iter().map(|t| Item { name: t.name.clone(), stat: t.stat, trashed: Some(t) }).collect()
        } else {
            let shown = |n: &str| self.hidden || !n.starts_with('.');
            files::list(path)?.into_iter().filter(|(n, _)| shown(n)).map(|(name, stat)| Item { name, stat, trashed: None }).collect()
        };
        if path != TRASH || self.sort.0 != 0 {
            all.sort_by_cached_key(|i| i.name.to_ascii_lowercase());
            match self.sort {
                (1, down) => all.sort_by_key(|i| if down { (Reverse(i.stat.size), 0) } else { (Reverse(0), i.stat.size) }),
                (2, down) => all.sort_by_key(|i| if down { (Reverse(i.stat.changed), 0) } else { (Reverse(0), i.stat.changed) }),
                (_, true) => all.reverse(),
                _ => {}
            }
            all.sort_by_key(|i| i.stat.folder == 0);
        }
        Ok(all)
    }

    fn go(&mut self, path: &str, select: Option<&str>) {
        match self.load(path) {
            Ok(list) => {
                self.selected = select.and_then(|s| list.iter().position(|i| i.name == s)).unwrap_or(0);
                (self.list, self.first, self.anchor) = (list, 0, self.selected);
                self.marked.clear();
                self.at = String::from(path);
                self.measure();
                let title = if self.in_trash() { "Trash" } else { path };
                let _ = self.window.title(&format!("Files - {title}"));
            }
            Err(e) => self.note = Some(format!("{path} {}", why(e))),
        }
    }

    fn measure(&mut self) {
        self.space = sys::disk(DISK).unwrap_or(self.space);
    }

    fn refresh(&mut self) {
        let keep = self.list.get(self.selected).map(|i| i.name.clone());
        match self.load(&self.at) {
            Ok(list) => {
                let last = list.len().saturating_sub(1);
                let same = keep.and_then(|k| list.iter().position(|i| i.name == k));
                self.selected = same.unwrap_or(self.selected.min(last));
                self.anchor = self.anchor.min(last);
                self.marked.retain(|m| list.iter().any(|i| i.name == *m));
                self.list = list;
                self.measure();
            }
            // The folder is gone. Go to one that is not.
            Err(_) => {
                let up = String::from(parent(&self.at));
                self.go(if up == self.at { "/home" } else { &up }, None);
            }
        }
    }

    fn is_chosen(&self, i: usize) -> bool {
        if self.marked.is_empty() { i == self.selected } else { self.marked.contains(&self.list[i].name) }
    }

    fn chosen(&self) -> Vec<Item> {
        (0..self.list.len()).filter(|&i| self.is_chosen(i)).map(|i| self.list[i].clone()).collect()
    }

    fn paths(&self) -> Vec<String> {
        self.chosen().iter().map(|i| join(&self.at, &i.name)).collect()
    }

    /// Select from the anchor to here.
    fn mark_range(&mut self) {
        let (a, b) = (self.anchor.min(self.selected), self.anchor.max(self.selected));
        self.marked = self.list.iter().skip(a).take(b - a + 1).map(|i| i.name.clone()).collect();
    }

    // --- layout -------------------------------------------------------------

    fn rows(&self) -> usize {
        ((self.size.1 - TOOLS - HEAD_ROW - FOOT) / ROW).max(1) as usize
    }

    fn actions(&self) -> &'static [&'static str] {
        if self.in_trash() { &TRASH_ACTIONS } else { &ACTIONS }
    }

    fn action(&self, i: usize) -> Rect {
        let all = self.actions();
        let x: i32 = all[..i].iter().map(|a| button_width(a) + 8).sum();
        [SIDE + 13 + x, 8, button_width(all[i]), 28]
    }

    fn usable(&self, i: usize) -> bool {
        match i {
            _ if self.in_trash() => !self.list.is_empty(),
            0 | 1 => self.can_change(),
            // One name at a time.
            2 => self.can_change() && !self.list.is_empty() && self.marked.len() < 2,
            _ => self.can_change() && !self.list.is_empty(),
        }
    }

    /// Left edge and width of a column.
    fn column(&self, i: usize) -> (i32, i32) {
        let w = self.size.0;
        match i {
            0 => (SIDE + 18, w - 310 - SIDE),
            1 => (w - 290, 100),
            _ => (w - 134, 120),
        }
    }

    // --- drawing ------------------------------------------------------------

    fn draw(&mut self) -> sys::Result<()> {
        let (w, h) = self.size;
        let mut s = Scene::new();
        s.fill([0, 0, SIDE, h], SLATE);
        s.fill([SIDE, 0, 1, h], VOID);
        for (i, (label, path, icon)) in PLACES.iter().enumerate() {
            let y = 8 + i as i32 * 30;
            let on = *path == self.at;
            if on {
                s.round([8, y, SIDE - 16, 28], 6, STEEL);
            }
            s.icon(*icon, 20, 16, y + 4);
            s.label(BODY, label, [44, y, SIDE - 56, 28], LEFT, if on { SIGNAL } else { ICE });
        }
        let (all, free) = self.space;
        if h > 260 && all > 0 {
            s.label(LABEL, &format!("{} free", text::size(free)), [16, h - 48, SIDE - 32, 16], LEFT, FOG);
            gauge(&mut s, [16, h - 26, SIDE - 32, 8], (all - free) * 1000 / all);
        }

        for (i, label) in self.actions().iter().enumerate() {
            button(&mut s, self.action(i), label, if self.usable(i) { Look::Plain } else { Look::Disabled });
        }

        for (i, name) in ["Name", "Size", if self.in_trash() { "Deleted" } else { "Changed" }].iter().enumerate() {
            let (x, wide) = self.column(i);
            let on = self.sort.0 == i;
            let mark = match (on, self.sort.1) {
                (true, true) => format!("{name} v"),
                (true, false) => format!("{name} ^"),
                _ => String::from(*name),
            };
            s.label(LABEL, &mark, [x, TOOLS, wide, HEAD_ROW], if i == 0 { LEFT } else { RIGHT }, if on { ICE } else { FOG });
        }
        let left = SIDE + 18;
        s.fill([left, TOOLS + HEAD_ROW - 2, w - left - 14, 1], IRON);

        let rows = self.rows();
        self.first = follow(self.first, self.selected, rows).min(self.list.len().saturating_sub(rows));
        let now = sys::time();
        for (i, item) in self.list.iter().enumerate().skip(self.first).take(rows) {
            let y = TOOLS + HEAD_ROW + (i - self.first) as i32 * ROW;
            let (mut strong, mut weak) = (ICE, FOG);
            if self.is_chosen(i) {
                s.round([SIDE + 8, y, w - SIDE - 20, ROW - 1], 6, if self.focused { STEEL } else { IRON });
                (strong, weak) = (SIGNAL, ICE);
            }
            if i == self.selected && self.marked.len() > 1 {
                s.ring([SIDE + 8, y, w - SIDE - 20, ROW - 1], 6, FOG);
            }
            let folder = item.stat.folder != 0;
            s.icon(if folder { icon::FILES } else { icon::EDITOR }, 20, left - 4, y + 2);
            let cell = |s: &mut Scene, i: usize, text: &str, c: u8| {
                let (x, wide) = self.column(i);
                let shift = if i == 0 { 22 } else { 0 };
                s.label(BODY, text, [x + shift, y, wide - shift, ROW - 1], if i == 0 { LEFT } else { RIGHT }, c);
            };
            cell(&mut s, 0, &item.name, strong);
            let size = if folder { String::from("-") } else { text::size(item.stat.size) };
            cell(&mut s, 1, &size, weak);
            cell(&mut s, 2, &text::when(item.stat.changed, now), weak);
        }
        if self.list.is_empty() {
            let (icon, line) = if self.in_trash() { (icon::TRASH, "The trash is empty") } else { (icon::FILES, "This folder is empty") };
            s.icon(icon, 96, SIDE + (w - SIDE - 96) / 2, TOOLS + HEAD_ROW + 50);
            s.label(BODY, line, [SIDE, TOOLS + HEAD_ROW + 160, w - SIDE, 20], CENTRE, FOG);
        }
        let list_area = [SIDE, TOOLS + HEAD_ROW, w - SIDE, rows as i32 * ROW];
        scrollbar(&mut s, list_area, self.first, rows, self.list.len());

        let foot = [left, h - FOOT, w - left - 8, FOOT];
        let line = match (&self.note, self.list.get(self.selected).and_then(|i| i.trashed.as_ref())) {
            (Some(n), _) => n.clone(),
            (_, Some(t)) if self.marked.len() < 2 => format!("It was in {}", parent(&t.from)),
            _ if !self.can_change() && !self.in_trash() => String::from("Only files under /home can be changed"),
            _ if self.marked.len() > 1 => {
                let size: u64 = self.chosen().iter().map(|i| i.stat.size).sum();
                format!("{} of {} selected, {}", self.marked.len(), count(self.list.len()), text::size(size))
            }
            _ => count(self.list.len()),
        };
        s.label(LABEL, &line, foot, LEFT, if self.note.is_some() { SIGNAL } else { FOG });
        if let Some((title, lines)) = &self.peek {
            let wide = (w - 60).min(640);
            let tall = (PEEK_LINES as i32 * 18 + 62).min(h - 20);
            let r = [(w - wide) / 2, (h - tall) / 2, wide, tall];
            s.round([r[0] - 1, r[1] - 1, r[2] + 2, r[3] + 2], 13, VOID);
            s.round(r, 12, SLATE);
            s.ring(r, 12, STEEL);
            s.label(STRONG, title, [r[0] + 16, r[1] + 8, wide - 180, 24], LEFT, SIGNAL);
            s.label(LABEL, "Enter opens, Esc closes", [r[0] + 16, r[1] + 8, wide - 32, 24], RIGHT, FOG);
            for (i, l) in lines.iter().take(((tall - 56) / 18).max(1) as usize).enumerate() {
                s.label(MONO, l, [r[0] + 16, r[1] + 42 + i as i32 * 18, wide - 32, 18], LEFT, ICE);
            }
        }
        if let Some((d, _)) = &mut self.dialog {
            d.draw(&mut s, w, h);
        }
        self.window.draw(&s)
    }

    // --- events -------------------------------------------------------------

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
        if self.peek.is_some() {
            match (e.kind, e.code) {
                (event::KEY, key::ENTER) => {
                    self.peek = None;
                    self.open();
                }
                // Look through one after another.
                (event::KEY, key::UP | key::DOWN) => {
                    self.move_to(e, 0);
                    self.look_inside();
                }
                _ => self.peek = None,
            }
            return;
        }
        let last = self.list.len().saturating_sub(1);
        if e.kind == event::KEY && e.mods & CTRL != 0 {
            return self.command(e.code as u8 as char, e.code);
        }
        match (e.kind, e.code) {
            (event::KEY, key::UP | key::DOWN | key::HOME | key::END | key::PAGE_UP | key::PAGE_DOWN) => self.move_to(e, last),
            (event::KEY, key::ENTER) => self.open(),
            (event::KEY, key::ESCAPE) => self.marked.clear(),
            (event::KEY, key::BACKSPACE) => {
                let (up, from) = (String::from(parent(&self.at)), String::from(name(&self.at)));
                self.go(&up, Some(&from));
            }
            (event::KEY, key::DELETE) if self.in_trash() => self.act(1),
            (event::KEY, key::DELETE) if e.mods & SHIFT != 0 => self.ask_delete(),
            (event::KEY, key::DELETE) => self.act(3),
            (event::KEY, c) if c == key::F1 + 1 && !self.in_trash() => self.act(2),
            (event::KEY, 0x20) => self.look_inside(),
            // Typing a letter goes to the next name that begins with it.
            (event::KEY, c @ 0x21..=0x7e) => {
                let c = (c as u8).to_ascii_lowercase();
                let n = self.list.len();
                let hit = |i: &usize| self.list[*i].name.as_bytes().first().map(|b| b.to_ascii_lowercase()) == Some(c);
                if let Some(i) = (1..=n).map(|k| (self.selected + k) % n).find(hit) {
                    self.choose(i);
                }
            }
            (event::WHEEL, _) if self.marked.is_empty() => {
                self.choose(self.selected.saturating_add_signed(3 * e.y as isize).min(last));
            }
            (event::PRESS, 1) => self.press(e),
            _ => {}
        }
    }

    /// Only this one.
    fn choose(&mut self, i: usize) {
        (self.selected, self.anchor) = (i, i);
        self.marked.clear();
    }

    fn move_to(&mut self, e: Event, _: usize) {
        let last = self.list.len().saturating_sub(1);
        let to = match e.code {
            key::UP => self.selected.saturating_sub(1),
            key::DOWN => self.selected + 1,
            key::HOME => 0,
            key::END => last,
            key::PAGE_UP => self.selected.saturating_sub(self.rows()),
            _ => self.selected + self.rows(),
        };
        if e.mods & SHIFT != 0 {
            self.selected = to.min(last);
            self.mark_range();
        } else {
            self.choose(to.min(last));
        }
    }

    fn command(&mut self, c: char, code: u32) {
        if code > 0x7f {
            return;
        }
        match c {
            'n' if self.can_change() => self.act(0),
            'a' => self.marked = self.list.iter().map(|i| i.name.clone()).collect(),
            'c' | 'x' if !self.list.is_empty() && !self.in_trash() => {
                if c == 'x' && !self.can_change() {
                    return self.note = Some(String::from("These can be copied, but not moved away"));
                }
                let paths = self.paths().join("\n");
                let n = count(self.chosen().len());
                self.note = Some(match sys::copy(DESKTOP, &paths) {
                    Ok(()) => format!("{n} {}. Ctrl+V puts {} in a folder", if c == 'x' { "cut" } else { "copied" }, if c == 'x' { "them" } else { "a copy" }),
                    Err(e) => format!("Nothing copied: that {}", why(e)),
                });
                self.cut = if c == 'x' { paths } else { String::new() };
            }
            'v' => self.paste(),
            'z' => self.take_back(),
            'h' => {
                self.hidden = !self.hidden;
                self.refresh();
                self.note = Some(String::from(if self.hidden { "Hidden files are shown" } else { "Hidden files are not shown" }));
            }
            _ => {}
        }
    }

    fn press(&mut self, e: Event) {
        if e.x < SIDE {
            if let Some((_, path, _)) = PLACES.get(((e.y - 8).max(0) / 30) as usize) {
                self.go(path, None);
            }
            return;
        }
        if let Some(i) = (0..self.actions().len()).find(|&i| hit(self.action(i), e.x, e.y)) {
            return self.act(i);
        }
        if (TOOLS..TOOLS + HEAD_ROW).contains(&e.y) {
            let over = |i: &usize| {
                let (x, wide) = self.column(*i);
                e.x >= x && e.x < x + wide
            };
            if let Some(i) = (0..3).find(over) {
                // Names from A on, sizes and times from the largest on, at first.
                self.sort = (i, if self.sort.0 == i { !self.sort.1 } else { i != 0 });
                self.refresh();
            }
            return;
        }
        let row = (e.y - TOOLS - HEAD_ROW).div_euclid(ROW);
        let i = self.first + row.max(0) as usize;
        if row < 0 || row as usize >= self.rows() || i >= self.list.len() {
            return self.marked.clear();
        }
        if e.mods & SHIFT != 0 {
            self.selected = i;
            self.mark_range();
        } else if e.mods & CTRL != 0 {
            if self.marked.is_empty() {
                self.marked.push(self.list[self.selected].name.clone());
            }
            let n = self.list[i].name.clone();
            match self.marked.iter().position(|m| *m == n) {
                Some(at) => drop(self.marked.remove(at)),
                None => self.marked.push(n),
            }
            (self.selected, self.anchor) = (i, i);
        } else {
            self.choose(i);
            if e.mods & DOUBLE != 0 {
                self.open();
            }
        }
    }

    // --- doing things -------------------------------------------------------

    fn open(&mut self) {
        let Some(i) = self.list.get(self.selected) else { return };
        if self.in_trash() {
            return self.note = Some(String::from("Put it back to open it"));
        }
        let path = join(&self.at, &i.name);
        if i.stat.folder != 0 {
            self.go(&path, None);
        } else if sys::launch(DESKTOP, "editor", &path).is_err() {
            self.note = Some(String::from("The editor could not be opened"));
        }
    }

    /// Show what is in a file without opening it.
    fn look_inside(&mut self) {
        let Some(i) = self.list.get(self.selected) else { return };
        let path = match &i.trashed {
            Some(t) => join(&t.folder, &t.name),
            None => join(&self.at, &i.name),
        };
        let said = |s: &str| alloc::vec![String::from(s)];
        let lines = if i.stat.folder != 0 {
            match files::list(&path) {
                Ok(l) if l.is_empty() => said("An empty folder"),
                Ok(l) => l.iter().take(PEEK_LINES).map(|(n, s)| format!("{n}{}", if s.folder != 0 { "/" } else { "" })).collect(),
                Err(e) => said(&format!("It {}", why(e))),
            }
        } else {
            match files::read(&path, PEEK) {
                Ok(d) if d.is_empty() => said("An empty file"),
                Ok(d) => match core::str::from_utf8(&d) {
                    Ok(t) => t.lines().take(PEEK_LINES).map(|l| l.chars().take(200).map(|c| if c == '\t' { ' ' } else { c }).collect()).collect(),
                    Err(_) => said("Not a text file"),
                },
                Err(vos::Error::TooBig) => said("Too large to look into"),
                Err(e) => said(&format!("It {}", why(e))),
            }
        };
        self.peek = Some((format!("{}  {}", i.name, text::size(i.stat.size)), lines));
    }

    fn remember(&mut self, d: Done) {
        if self.undo.len() == UNDO {
            self.undo.remove(0);
        }
        self.undo.push(d);
    }

    fn act(&mut self, i: usize) {
        if !self.usable(i) {
            return;
        }
        let first = self.list.get(self.selected).map_or(String::new(), |i| i.name.clone());
        match (self.in_trash(), i) {
            (true, 0) => {
                let (mut n, mut problem) = (0, None);
                for t in self.chosen().into_iter().filter_map(|i| i.trashed) {
                    match files::restore(&t) {
                        Ok(_) => n += 1,
                        Err(e) => problem = Some(format!("{} {}", t.name, why(e))),
                    }
                }
                self.marked.clear();
                self.refresh();
                self.note = problem.or(Some(format!("{} put back", count(n))));
            }
            (true, 1) => {
                let folders = self.chosen().into_iter().filter_map(|i| i.trashed.map(|t| t.folder)).collect();
                self.ask(folders);
            }
            (true, _) => {
                let lines = alloc::vec![count(self.list.len()), String::from("This cannot be undone.")];
                let d = Dialog::ask(icon::TRASH, String::from("Empty the trash?"), lines, alloc::vec!["Keep", "Empty it"]);
                self.dialog = Some((d, Asking::Empty));
            }
            (_, 0) => self.dialog = Some((Dialog::input(icon::FILES, "Name of the new file", "", "Create file"), Asking::NewFile)),
            (_, 1) => self.dialog = Some((Dialog::input(icon::FILES, "Name of the new folder", "", "Create folder"), Asking::NewFolder)),
            (_, 2) => self.dialog = Some((Dialog::input(icon::FILES, "New name", &first, "Rename"), Asking::Rename(first))),
            _ => {
                let (mut folders, mut problem) = (Vec::new(), None);
                for p in self.paths() {
                    match files::trash(&p) {
                        Ok(f) => folders.push(f),
                        Err(e) => problem = Some(format!("{} {}", name(&p), why(e))),
                    }
                }
                let n = folders.len();
                if n > 0 {
                    self.remember(Done::Trashed(folders));
                }
                self.marked.clear();
                self.refresh();
                self.note = problem.or(Some(format!("{} in the trash. Ctrl+Z brings {} back", count(n), if n == 1 { "it" } else { "them" })));
            }
        }
    }

    fn ask_delete(&mut self) {
        if self.usable(3) {
            self.ask(self.paths());
        }
    }

    fn ask(&mut self, paths: Vec<String>) {
        let chosen = self.chosen();
        let title = if chosen.len() == 1 { format!("Delete {}?", chosen[0].name) } else { format!("Delete {}?", count(chosen.len())) };
        let mut lines: Vec<String> = chosen.iter().take(4).map(|i| i.trashed.as_ref().map_or_else(|| join(&self.at, &i.name), |t| t.from.clone())).collect();
        if chosen.len() > 4 {
            lines.push(format!("and {} more", chosen.len() - 4));
        }
        if chosen.iter().any(|i| i.stat.folder != 0) {
            lines.push(String::from("Folders go with all that is in them."));
        }
        lines.push(String::from("This cannot be undone."));
        self.dialog = Some((Dialog::ask(icon::WARNING, title, lines, alloc::vec!["Keep", "Delete"]), Asking::Delete(paths)));
    }

    fn paste(&mut self) {
        if !self.can_change() {
            return self.note = Some(String::from("Only a folder under /home can take them"));
        }
        let clip = sys::paste(DESKTOP).unwrap_or_default();
        let paths: Vec<&str> = clip.lines().filter(|l| l.starts_with('/') && files::stat(l).is_ok()).collect();
        if paths.is_empty() {
            return self.note = Some(String::from("There are no files on the clipboard"));
        }
        let moving = !self.cut.is_empty() && self.cut == clip;
        let (mut moved, mut n, mut problem, mut last) = (Vec::new(), 0, None, None);
        for p in paths {
            let to = join(&self.at, name(p));
            if moving && to == p {
                continue;
            }
            let to = files::free_name(&to);
            match if moving { files::rename(p, &to) } else { files::copy(p, &to) } {
                Ok(()) => {
                    n += 1;
                    last = Some(String::from(name(&to)));
                    moved.push((String::from(p), to));
                }
                Err(vos::Error::BadArgument) => problem = Some(format!("{} cannot go into itself", name(p))),
                Err(e) => problem = Some(format!("{} {}", name(p), why(e))),
            }
        }
        if moving {
            self.cut = String::new();
            if n > 0 {
                self.remember(Done::Moved(moved));
            }
        }
        let at = self.at.clone();
        self.go(&at, last.as_deref());
        self.note = problem.or(Some(format!("{} {} here", count(n), if moving { "moved" } else { "copied" })));
    }

    fn take_back(&mut self) {
        let Some(d) = self.undo.pop() else {
            return self.note = Some(String::from("There is nothing to undo"));
        };
        let (mut n, mut problem, mut last) = (0, None, None);
        match d {
            Done::Trashed(folders) => {
                for t in files::trashed().iter().filter(|t| folders.contains(&t.folder)) {
                    match files::restore(t) {
                        Ok(p) => (n, last) = (n + 1, Some(String::from(name(&p)))),
                        Err(e) => problem = Some(format!("{} {}", t.name, why(e))),
                    }
                }
            }
            Done::Moved(pairs) => {
                for (from, to) in pairs {
                    match files::rename(&to, &from) {
                        Ok(()) => (n, last) = (n + 1, Some(String::from(name(&from)))),
                        Err(e) => problem = Some(format!("{} {}", name(&from), why(e))),
                    }
                }
            }
        }
        let at = self.at.clone();
        self.go(&at, last.as_deref());
        self.note = problem.or(Some(format!("{} back where {} before", count(n), if n == 1 { "it was" } else { "they were" })));
    }

    fn answer(&mut self, button: usize) {
        let Some((mut d, what)) = self.dialog.take() else { return };
        if button == 0 {
            return;
        }
        let gone = match &what {
            Asking::Delete(paths) => paths.clone(),
            Asking::Empty => files::list(TRASH).unwrap_or_default().iter().map(|(n, _)| join(TRASH, n)).collect(),
            _ => Vec::new(),
        };
        if matches!(what, Asking::Delete(_) | Asking::Empty) {
            for p in gone {
                if let Err(e) = files::remove_all(&p) {
                    self.note = Some(format!("{} {}", name(&p), why(e)));
                }
            }
            self.marked.clear();
            return self.refresh();
        }
        let typed = d.field.as_ref().map_or(String::new(), |f| f.text());
        let typed = typed.trim();
        if typed.is_empty() || typed.contains('/') || typed == "." || typed == ".." {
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
            Asking::Rename(old) => {
                let old = join(&self.at, old);
                let r = files::rename(&old, &path);
                if r.is_ok() {
                    self.remember(Done::Moved(alloc::vec![(old, path)]));
                }
                r
            }
            _ => Ok(()),
        };
        match r {
            Ok(()) => {
                let at = self.at.clone();
                self.go(&at, Some(typed));
            }
            Err(e) => {
                d.complain(format!("{typed} {}", why(e)));
                self.dialog = Some((d, what));
            }
        }
    }
}
