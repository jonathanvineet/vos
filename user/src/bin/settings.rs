//! Everything the user can set. Changes hold at once: there is nothing to apply.
//! Typing looks through all of it.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use vos::files::{DESKTOP, SETTINGS, SYSTEM};
use vos::setting::{self, Setting, ALL};
use vos::ui::*;
use vos::widgets::*;
use vos::{sys, text, SystemInfo};

vos::main!(main);

const SIDE: i32 = 196;
const TOP: i32 = 58;
const NAV: i32 = 36;
const GAP: i32 = 8;
/// Values may be changed elsewhere too, and time goes on.
const LOOK_US: u64 = 1_000_000;

/// One thing in a list.
#[derive(Clone, Copy, PartialEq)]
enum Row {
    Set(usize),
    /// Name of a key, and what it does.
    Keys(&'static str, &'static str),
    /// Something to know, which `App::fact` looks up.
    Fact(&'static str),
    Text(&'static str),
    Disk,
    Memory,
    /// An app, what to open in it, and what is written.
    Open(&'static str, &'static str, &'static str, &'static str),
    Reset,
}
use Row::*;

static SECTIONS: [(&str, u8, &[Row]); 7] = [
    ("Appearance", icon::EMBLEM, &[
        Set(setting::THEME), Set(setting::BRIGHTNESS), Set(setting::WARMTH), Set(setting::MOTES), Set(setting::MOTION),
    ]),
    ("Notifications", icon::BELL, &[
        Set(setting::QUIET), Text("Whatever is missed is kept behind the bell at the bottom right."),
    ]),
    ("Date and time", icon::CLOCK, &[
        Fact("Now"), Set(setting::CLOCK), Set(setting::SECONDS), Set(setting::SHIFT),
        Text("VOS shows the clock of the computer it runs on. Shift it for another time zone."),
    ]),
    ("Mouse and keyboard", icon::WINDOWS, &[
        Set(setting::POINTER), Set(setting::SCROLL), Set(setting::DOUBLE),
        Keys("Ctrl+Space", "Ask VOS for something"),
        Keys("Ctrl+Esc", "Open an app"),
        Keys("Ctrl+Shift+Esc", "Task manager"),
        Keys("Alt+S", "Settings"),
        Keys("Alt+M", "System menu: restart, shut down"),
        Keys("Alt+T", "Themes"),
        Keys("Alt+Tab", "Next window"),
        Keys("Alt+F4", "Close a window"),
        Keys("Alt+Up, Alt+Down", "Fill the screen, put away"),
        Keys("Alt+Left, Alt+Right", "Fill half of the screen"),
        Keys("Ctrl+C, Ctrl+X, Ctrl+V", "Copy, cut, paste"),
        Keys("F6", "Go between window, plan, bar and dock"),
    ]),
    ("AI and privacy", icon::SHIELD, &[
        Set(setting::MODEL), Set(setting::SHARE),
        Text("The AI only suggests. VOS shows every change, and asks before what cannot be undone."),
        Text("A model sees what you type and the names of files and programs, never what is in a file."),
        Open("editor", "/system/actions.log", "Everything it did for you", "Open the log"),
        Open("editor", "/system/ai.log", "What it did by itself", "Open the log"),
    ]),
    ("Storage", icon::FILES, &[Disk, Memory, Open("files", "/home", "Your files", "Open Files")]),
    ("About", icon::MONITOR, &[
        Fact("System"), Fact("Processor"), Fact("Memory"), Fact("Files"), Fact("Running for"), Reset,
    ]),
];

struct App {
    window: Window,
    size: (i32, i32),
    values: [i32; setting::COUNT],
    info: SystemInfo,
    processor: String,
    section: usize,
    search: Field,
    at: usize,
    scroll: i32,
    /// The slider that follows the pointer.
    held: Option<(usize, Rect)>,
    note: Option<String>,
    dialog: Option<Dialog>,
    focused: bool,
}

fn main(_: usize, arg: &[u8]) -> u32 {
    let Ok(window) = Window::open(DESKTOP, "Settings", 760, 520) else { return 1 };
    let mut a = App {
        window,
        size: (760, 520),
        values: [0; setting::COUNT],
        info: SystemInfo::default(),
        processor: processor(),
        section: SECTIONS.iter().position(|s| s.0.as_bytes() == arg).unwrap_or(0),
        search: Field::default(),
        at: 0,
        scroll: 0,
        held: None,
        note: None,
        dialog: None,
        focused: true,
    };
    loop {
        a.look();
        if a.draw().is_err() {
            return 2;
        }
        match a.window.event(LOOK_US) {
            Ok(Some(e)) if e.kind == event::CLOSE => return 0,
            Ok(Some(e)) => a.event(e),
            Ok(None) => {}
            Err(_) => return 3,
        }
        while let Ok(Some(e)) = a.window.event(0) {
            if e.kind == event::CLOSE {
                return 0;
            }
            a.event(e);
        }
    }
}

/// What the processor calls itself.
fn processor() -> String {
    #[allow(unused_unsafe)]
    let ask = |n| unsafe { core::arch::x86_64::__cpuid(n) };
    if ask(0x8000_0000).eax < 0x8000_0004 {
        return String::from("Unknown");
    }
    let mut name = Vec::new();
    for n in 0x8000_0002..=0x8000_0004u32 {
        let r = ask(n);
        [r.eax, r.ebx, r.ecx, r.edx].iter().for_each(|v| name.extend(v.to_le_bytes()));
    }
    name.retain(|&b| b != 0);
    String::from(String::from_utf8_lossy(&name).trim())
}

impl App {
    fn look(&mut self) {
        self.values = sys::settings(SETTINGS).unwrap_or(self.values);
        self.info = sys::system(SYSTEM).unwrap_or(self.info);
    }

    /// What is listed: a section, or all that matches what is typed.
    fn rows(&self) -> Vec<Row> {
        let want = self.search.text().trim().to_ascii_lowercase();
        if want.is_empty() {
            return SECTIONS[self.section].2.to_vec();
        }
        let has = |t: &str| t.to_ascii_lowercase().contains(&want);
        let hit = |name: &str, r: &Row| match *r {
            Set(i) => has(ALL[i].title) || has(ALL[i].about) || has(ALL[i].key) || ALL[i].values.iter().any(|v| has(v)) || has(name),
            Keys(a, b) => has(a) || has(b) || has(name),
            Fact(a) => has(a) || has(name),
            Text(_) => false,
            Disk => has("disk storage space"),
            Memory => has("memory ram"),
            Open(_, _, a, b) => has(a) || has(b),
            Reset => has("restore the usual settings reset default"),
        };
        SECTIONS.iter().flat_map(|(n, _, rows)| rows.iter().filter(move |r| hit(n, r))).copied().collect()
    }

    fn height(&self, r: Row) -> i32 {
        match r {
            Set(setting::THEME) => 40 + 2 * 78 + 6,
            Set(_) | Open(..) | Reset => 54,
            Disk | Memory => 74,
            Keys(..) | Fact(_) => 32,
            Text(_) => 26,
        }
    }

    /// Each row with its place in the window.
    fn places(&self) -> Vec<(Row, Rect)> {
        let mut y = TOP - self.scroll;
        let w = self.size.0 - SIDE - 40;
        let mut all = Vec::new();
        for r in self.rows() {
            let h = self.height(r);
            all.push((r, [SIDE + 18, y, w, h]));
            y += h + GAP;
        }
        all
    }

    /// Where the control of a setting is in its row.
    fn control(s: &Setting, [x, y, w, h]: Rect) -> Rect {
        if s.is_switch() {
            [x + w - 90, y, 74, h]
        } else if s.values.is_empty() {
            [x + w - 260, y, 180, h]
        } else {
            [x + w - 196, y + 12, 180, h - 24]
        }
    }

    fn theme_card([x, y, w, _]: Rect, i: usize) -> Rect {
        let each = (w - 24 - 20) / 3;
        [x + 12 + (i as i32 % 3) * (each + 10), y + 38 + (i as i32 / 3) * 78, each, 70]
    }

    fn step(s: &Setting) -> i32 {
        match s.max - s.min {
            0..=10 => 1,
            11..=100 => 5,
            101..=1000 => 50,
            _ => 30,
        }
    }

    fn written(i: usize, v: i32) -> String {
        match i {
            setting::BRIGHTNESS => format!("{v}%"),
            setting::WARMTH if v == 0 => String::from("Off"),
            setting::WARMTH => format!("{v}%"),
            setting::DOUBLE => format!("{v} ms"),
            setting::SHIFT if v == 0 => String::from("None"),
            setting::SHIFT => format!("{}{}:{:02} h", if v < 0 { "-" } else { "+" }, v.abs() / 60, v.abs() % 60),
            _ => format!("{v}"),
        }
    }

    fn fact(&self, name: &str) -> String {
        match name {
            "Now" => text::date(sys::time()),
            "System" => String::from(concat!("VOS ", env!("CARGO_PKG_VERSION"), ", pilot")),
            "Processor" => self.processor.clone(),
            "Memory" => text::size(self.info.memory),
            "Files" => String::from(if self.info.lasting != 0 { "Kept on the disk" } else { "In memory only: lost when VOS stops" }),
            _ => text::span(self.info.time / 1_000_000),
        }
    }

    fn set(&mut self, i: usize, value: i32) {
        let s = &ALL[i];
        if sys::set(SETTINGS, i, value.clamp(s.min, s.max)).is_err() {
            self.note = Some(format!("{} could not be changed", s.title));
        }
        self.look();
    }

    // --- drawing ------------------------------------------------------------

    fn draw(&mut self) -> sys::Result<()> {
        let (w, h) = self.size;
        let mut s = Scene::new();
        let rows = self.places();
        self.at = self.at.min(rows.len().saturating_sub(1));
        for (i, (row, r)) in rows.iter().enumerate() {
            if r[1] + r[3] > TOP - 60 && r[1] < h {
                self.draw_row(&mut s, *row, *r, i == self.at && self.focused);
            }
        }
        let searching = !self.search.text().trim().is_empty();
        if rows.is_empty() {
            s.label(BODY, "Nothing matches", [SIDE, 160, w - SIDE, 20], CENTRE, FOG);
        }

        // Over what is scrolled up.
        s.fill([SIDE, 0, w - SIDE, TOP - 8], COAL);
        let title = if searching { "Found" } else { SECTIONS[self.section].0 };
        s.label(HEAD, title, [SIDE + 20, 12, w - SIDE - 40, 32], LEFT, SIGNAL);
        if let Some(n) = &self.note {
            s.label(LABEL, n, [SIDE + 20, 12, w - SIDE - 40, 32], RIGHT, SIGNAL);
        }

        s.fill([0, 0, SIDE, h], SLATE);
        s.fill([SIDE, 0, 1, h], VOID);
        let field = [12, 12, SIDE - 24, 30];
        self.search.draw(&mut s, field);
        if self.search.text().is_empty() {
            s.label(BODY, "Search settings", [field[0] + 16, field[1], 140, field[3]], LEFT, FOG);
        }
        for (i, (name, icon, _)) in SECTIONS.iter().enumerate() {
            let y = TOP + i as i32 * NAV;
            let on = i == self.section && !searching;
            if on {
                s.round([8, y, SIDE - 16, NAV - 4], 7, STEEL);
                s.round([8, y + 8, 3, NAV - 20], 1, ACCENT);
            }
            s.icon(*icon, 20, 20, y + 6);
            s.label(BODY, name, [50, y, SIDE - 60, NAV - 4], LEFT, if on { SIGNAL } else { ICE });
        }
        let all = rows.last().map_or(0, |(_, r)| r[1] + r[3] + self.scroll - TOP);
        let room = h - TOP - 12;
        scrollbar(&mut s, [SIDE, TOP, w - SIDE, room], self.scroll.max(0) as usize, room.max(1) as usize, all.max(0) as usize);
        if let Some(d) = &mut self.dialog {
            d.draw(&mut s, w, h);
        }
        self.window.draw(&s)
    }

    fn draw_row(&self, s: &mut Scene, row: Row, r: Rect, here: bool) {
        let [x, y, w, h] = r;
        let left = x + 16;
        if !matches!(row, Text(_)) {
            s.round(r, 9, SLATE);
            if here && matches!(row, Set(_) | Open(..) | Reset) {
                s.ring(r, 9, ACCENT);
            }
        }
        let names = |s: &mut Scene, title: &str, about: &str, room: i32| {
            s.label(BODY, title, [left, y + 9, room, 18], LEFT, ICE);
            s.label(LABEL, about, [left, y + 28, room, 16], LEFT, FOG);
        };
        match row {
            Set(setting::THEME) => {
                s.label(BODY, "Theme", [left, y + 10, 200, 18], LEFT, ICE);
                for (i, name) in setting::THEMES.iter().enumerate() {
                    let c @ [cx, cy, cw, _] = Self::theme_card(r, i);
                    let on = self.values[setting::THEME] == i as i32;
                    s.round(c, 8, if on { IRON } else { COAL });
                    if on {
                        s.ring(c, 8, ACCENT);
                    }
                    // A small window in the colours of that theme.
                    let p = [cx + 8, cy + 8, cw - 16, 32];
                    s.sample(p, i, SLATE);
                    s.sample([p[0], p[1], p[2], 7], i, STEEL);
                    s.sample([p[0] + 8, p[1] + 14, p[2] / 2, 3], i, ICE);
                    s.sample([p[0] + 8, p[1] + 21, p[2] / 3, 3], i, FOG);
                    s.sample([p[0] + p[2] - 34, p[1] + 17, 26, 8], i, ACCENT);
                    s.label(if on { STRONG } else { BODY }, name, [cx, cy + 44, cw, 22], CENTRE, if on { SIGNAL } else { ICE });
                }
            }
            Set(i) => {
                let set = &ALL[i];
                let c = Self::control(set, r);
                names(s, set.title, set.about, c[0] - left - 12);
                let v = self.values[i];
                if set.is_switch() {
                    switch(s, c, v != 0);
                } else if set.values.is_empty() {
                    slider(s, c, v, set.min, set.max);
                    s.label(BODY, &Self::written(i, v), [x + w - 74, y, 60, h], RIGHT, ICE);
                } else {
                    segments(s, c, set.values, v as usize);
                }
            }
            Keys(keys, what) => {
                s.label(BODY, what, [left, y, w - 200, h], LEFT, ICE);
                s.label(MONO, keys, [x + w - 220, y, 204, h], RIGHT, FOG);
            }
            Fact(name) => {
                s.label(BODY, name, [left, y, 140, h], LEFT, FOG);
                s.label(BODY, &self.fact(name), [left + 140, y, w - 172, h], RIGHT, ICE);
            }
            Text(t) => s.label(LABEL, t, [left, y, w - 20, h], LEFT, FOG),
            Disk | Memory => {
                let (name, all, free) = if row == Disk {
                    ("Disk", self.info.disk, self.info.disk_free)
                } else {
                    ("Memory", self.info.memory, self.info.memory_free)
                };
                let used = all.saturating_sub(free);
                s.label(BODY, name, [left, y + 10, 200, 18], LEFT, ICE);
                let line = format!("{} of {} in use", text::size(used), text::size(all));
                s.label(BODY, &line, [left, y + 10, w - 32, 18], RIGHT, FOG);
                gauge(s, [left, y + 42, w - 32, 12], used * 1000 / all.max(1));
            }
            Open(_, what, title, verb) => {
                names(s, title, what, w - 180);
                button(s, action(r, verb), verb, Look::Plain);
            }
            Reset => {
                names(s, "The usual settings", "Everything as it was in the beginning. Files stay.", w - 180);
                button(s, action(r, "Restore them"), "Restore them", Look::Plain);
            }
        }
    }

    // --- events -------------------------------------------------------------

    fn event(&mut self, e: Event) {
        match e.kind {
            event::SIZE => {
                self.size = (e.x, e.y);
                return self.scroll_to(self.scroll);
            }
            event::FOCUS => return self.focused = e.code == 1,
            _ => {}
        }
        if let Some(d) = &mut self.dialog {
            match d.event(&e) {
                Some(0) => self.dialog = None,
                Some(_) => {
                    self.dialog = None;
                    ALL.iter().enumerate().for_each(|(i, s)| self.set(i, s.default));
                }
                None => {}
            }
            return;
        }
        match e.kind {
            event::MOVE | event::RELEASE => {
                if let Some((i, r)) = self.held {
                    let v = snapped(i, slider_value(r, e.x, ALL[i].min, ALL[i].max));
                    if v != self.values[i] {
                        self.set(i, v);
                    }
                    if e.kind == event::RELEASE {
                        self.held = None;
                    }
                }
            }
            event::WHEEL => self.scroll_to(self.scroll + 40 * e.y),
            event::PRESS if e.code == 1 => self.press(e.x, e.y),
            event::KEY => self.key(e),
            _ => {}
        }
    }

    fn scroll_to(&mut self, to: i32) {
        let rows = self.rows();
        let all: i32 = rows.iter().map(|r| self.height(*r) + GAP).sum();
        self.scroll = to.clamp(0, (all - (self.size.1 - TOP - 12)).max(0));
    }

    fn go(&mut self, section: usize) {
        (self.section, self.at, self.scroll) = (section, 0, 0);
        self.search = Field::default();
    }

    fn press(&mut self, x: i32, y: i32) {
        self.note = None;
        if x < SIDE {
            let i = (y - TOP).div_euclid(NAV);
            if (0..SECTIONS.len() as i32).contains(&i) {
                self.go(i as usize);
            }
            return;
        }
        if y < TOP - 8 {
            return;
        }
        let Some((i, (row, r))) = self.places().into_iter().enumerate().find(|(_, (_, r))| hit(*r, x, y)) else { return };
        self.at = i;
        match row {
            Set(setting::THEME) => {
                if let Some(t) = (0..setting::THEMES.len()).find(|&t| hit(Self::theme_card(r, t), x, y)) {
                    self.set(setting::THEME, t as i32);
                }
            }
            Set(i) => {
                let set = &ALL[i];
                let c = Self::control(set, r);
                if set.is_switch() {
                    self.set(i, 1 - self.values[i]);
                } else if set.values.is_empty() {
                    if x >= c[0] - 6 && x < c[0] + c[2] + 6 {
                        self.held = Some((i, c));
                        self.set(i, snapped(i, slider_value(c, x, set.min, set.max)));
                    }
                } else if let Some(v) = (0..set.values.len()).find(|&v| hit(segment(c, set.values.len(), v), x, y)) {
                    self.set(i, v as i32);
                }
            }
            Open(_, _, _, verb) if hit(action(r, verb), x, y) => self.act(row),
            Reset if hit(action(r, "Restore them"), x, y) => self.act(row),
            _ => {}
        }
    }

    fn act(&mut self, row: Row) {
        match row {
            Open(app, what, ..) => {
                if sys::launch(DESKTOP, app, what).is_err() {
                    self.note = Some(String::from("It could not be opened"));
                }
            }
            Reset => {
                let lines = alloc::vec![String::from("Theme, clock, mouse and all the others.")];
                let title = String::from("Restore the usual settings?");
                self.dialog = Some(Dialog::ask(icon::SETTINGS, title, lines, alloc::vec!["Keep mine", "Restore them"]));
            }
            Set(i) if ALL[i].is_switch() => self.set(i, 1 - self.values[i]),
            Set(i) if !ALL[i].values.is_empty() => self.set(i, (self.values[i] + 1) % ALL[i].values.len() as i32),
            _ => {}
        }
    }

    fn key(&mut self, e: Event) {
        self.note = None;
        let rows = self.places();
        let usable = |i: &usize| matches!(rows[*i].0, Set(_) | Open(..) | Reset);
        let here = rows.get(self.at).map(|r| r.0);
        match e.code {
            key::UP => self.at = (0..self.at.min(rows.len())).rev().find(usable).unwrap_or(self.at),
            key::DOWN => match (self.at + 1..rows.len()).find(usable) {
                Some(i) => self.at = i,
                // Below the last of them there may be more to read.
                None => return self.scroll_to(self.scroll + 60),
            },
            key::PAGE_UP => return self.go((self.section + SECTIONS.len() - 1) % SECTIONS.len()),
            key::PAGE_DOWN | key::TAB => return self.go((self.section + 1) % SECTIONS.len()),
            key::ENTER => return here.map_or((), |r| self.act(r)),
            key::ESCAPE => return self.search = Field::default(),
            key::LEFT | key::RIGHT => {
                if let Some(Set(i)) = here {
                    let by = if e.code == key::LEFT { -1 } else { 1 };
                    let step = if ALL[i].values.is_empty() { Self::step(&ALL[i]) } else { 1 };
                    self.set(i, self.values[i] + by * step);
                }
                return;
            }
            _ => {
                if self.search.key(&e) {
                    (self.at, self.scroll) = (0, 0);
                }
                return;
            }
        }
        // Keep it in view.
        if let Some((_, [_, y, _, h])) = rows.get(self.at) {
            if *y < TOP {
                self.scroll_to(self.scroll - (TOP - y));
            } else if y + h > self.size.1 - 12 {
                self.scroll_to(self.scroll + y + h - self.size.1 + 12);
            }
        }
    }
}

/// The time goes in quarters of an hour, and small steps elsewhere mean nothing.
fn snapped(i: usize, v: i32) -> i32 {
    let to = match i {
        setting::SHIFT => 15,
        setting::DOUBLE => 10,
        _ => 1,
    };
    (v + if v < 0 { -to / 2 } else { to / 2 }) / to * to
}

fn action([x, y, w, h]: Rect, verb: &str) -> Rect {
    let n = button_width(verb);
    [x + w - n - 14, y + (h - 28) / 2, n, 28]
}
