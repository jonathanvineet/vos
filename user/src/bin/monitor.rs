//! The task manager: what is running, how much it takes, and a way to stop it or to
//! give it less.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::cmp::Ordering;
use vos::files::{DESKTOP, SYSTEM};
use vos::ui::*;
use vos::widgets::*;
use vos::{sys, text, ProcessInfo, SystemInfo};

vos::main!(main);

const SECOND: u64 = 1_000_000;
const POINTS: usize = 60;
const BAR: i32 = 54;
const HEADS: i32 = 26;
const TOP: i32 = BAR + HEADS;
const ROW: i32 = 26;
const FOOT: i32 = 46;
const PAGES: [&str; 2] = ["Processes", "Performance"];
/// Heads of the columns after the first.
const COLUMNS: [&str; 5] = ["Name", "State", "Processor", "Memory", "Time used"];
const GRAPHS: [(&str, u8); 3] = [("Processor", icon::MONITOR), ("Memory", icon::APPS), ("Disk", icon::FILES)];

/// A process, with its share of the last second in tenths of a percent.
type Task = (ProcessInfo, u64);

/// A line of the list: the head of a group and how many are in it, or a task.
#[derive(Clone, Copy)]
enum Line {
    Group(&'static str, usize),
    Task(usize),
}

struct App {
    window: Window,
    size: (i32, i32),
    page: usize,
    graph: usize,
    /// Percentages of the last minute: processor, memory, disk.
    points: [Vec<u32>; 3],
    last: SystemInfo,
    list: Vec<Task>,
    lines: Vec<Line>,
    /// The column it is sorted by, and whether the largest comes first.
    sort: (usize, bool),
    search: Field,
    selected: u64,
    first: usize,
    when: u64,
    dialog: Option<(Dialog, u64)>,
    note: Option<String>,
}

fn main(_: usize, _: &[u8]) -> u32 {
    let Ok(window) = Window::open(DESKTOP, "Task manager", 760, 500) else { return 1 };
    let mut a = App {
        window,
        size: (760, 500),
        page: 0,
        graph: 0,
        points: Default::default(),
        last: sys::system(SYSTEM).unwrap_or_default(),
        list: Vec::new(),
        lines: Vec::new(),
        sort: (2, true),
        search: Field::default(),
        selected: u64::MAX,
        first: 0,
        when: sys::clock(),
        dialog: None,
        note: None,
    };
    a.measure();
    let mut next = sys::clock() + SECOND;
    loop {
        if a.draw().is_err() {
            return 2;
        }
        match a.window.event(next.saturating_sub(sys::clock())) {
            Ok(Some(e)) if e.kind == event::CLOSE => return 0,
            Ok(Some(e)) => a.event(e),
            Ok(None) => {}
            Err(_) => return 3,
        }
        if sys::clock() >= next {
            a.measure();
            next = sys::clock() + SECOND;
        }
    }
}

/// What people call a program, and its picture.
fn known(name: &str) -> (&str, u8) {
    match name {
        "System" => ("VOS itself", icon::EMBLEM),
        "ai" => ("AI service", icon::SHIELD),
        "terminal" => ("Terminal", icon::TERMINAL),
        "files" => ("Files", icon::FILES),
        "editor" => ("Editor", icon::EDITOR),
        "monitor" => ("Task manager", icon::MONITOR),
        "settings" => ("Settings", icon::SETTINGS),
        "calculator" => ("Calculator", icon::CALCULATOR),
        "clock" => ("Clock", icon::CLOCK),
        "about" => ("About VOS", icon::EMBLEM),
        other => (other, icon::APPS),
    }
}

fn title(t: Option<&Task>) -> String {
    String::from(t.map_or("-", |(p, _)| known(p.name()).0))
}

fn percent(tenths: u64) -> String {
    format!("{}.{}%", tenths / 10, tenths % 10)
}

impl App {
    fn measure(&mut self) {
        let now = sys::clock();
        let took = (now - self.when).max(1);
        self.when = now;
        if let Ok(i) = sys::system(SYSTEM) {
            let time = i.time.saturating_sub(self.last.time);
            // The first time there is nothing to compare with.
            if self.last.time > 0 && time > 0 {
                let busy = time.saturating_sub(i.idle.saturating_sub(self.last.idle));
                push(&mut self.points[0], ((busy * 100 + time / 2) / time) as u32);
            }
            let part = |all: u64, free: u64| ((all - free) * 100 / all.max(1)) as u32;
            push(&mut self.points[1], part(i.memory, i.memory_free));
            push(&mut self.points[2], part(i.disk, i.disk_free));
            self.last = i;
        }
        let before = core::mem::take(&mut self.list);
        self.list = sys::processes(SYSTEM)
            .unwrap_or_default()
            .into_iter()
            .map(|p| {
                let was = before.iter().find(|(q, _)| q.id == p.id).map_or(p.cpu, |(q, _)| q.cpu);
                (p, p.cpu.saturating_sub(was) * 1000 / took)
            })
            .collect();
        self.arrange();
    }

    /// Put what matches the search in groups, each in order.
    fn arrange(&mut self) {
        let want = self.search.text().trim().to_ascii_lowercase();
        let title = |t: &Task| known(t.0.name()).0.to_ascii_lowercase();
        let (column, down) = self.sort;
        let order = |a: &usize, b: &usize| {
            let (a, b) = (&self.list[*a], &self.list[*b]);
            let r = match column {
                0 => title(a).cmp(&title(b)),
                1 => a.0.running.cmp(&b.0.running),
                2 => a.1.cmp(&b.1),
                3 => a.0.memory.cmp(&b.0.memory),
                _ => a.0.cpu.cmp(&b.0.cpu),
            };
            // Whatever is equal keeps its place from one second to the next.
            (if down { r.reverse() } else { r }).then(a.0.id.cmp(&b.0.id))
        };
        let mut lines = Vec::new();
        let groups: [(&str, fn(&ProcessInfo) -> bool); 3] = [
            ("Apps", |p| p.system == 0 && p.windows > 0),
            ("In the background", |p| p.system == 0 && p.windows == 0),
            ("System", |p| p.system != 0),
        ];
        for (name, belongs) in groups {
            let here = |t: &Task| belongs(&t.0) && (title(t).contains(&want) || t.0.name().contains(&want[..]));
            let mut all: Vec<usize> = (0..self.list.len()).filter(|&i| here(&self.list[i])).collect();
            all.sort_by(|a, b| -> Ordering { order(a, b) });
            if !all.is_empty() {
                lines.push(Line::Group(name, all.len()));
                lines.extend(all.into_iter().map(Line::Task));
            }
        }
        self.lines = lines;
        if self.at().is_none() {
            self.selected = self.lines.iter().find_map(|l| self.id(l)).unwrap_or(u64::MAX);
        }
    }

    fn id(&self, l: &Line) -> Option<u64> {
        match l {
            Line::Task(i) => Some(self.list[*i].0.id),
            Line::Group(..) => None,
        }
    }

    /// The line of the selected task.
    fn at(&self) -> Option<usize> {
        self.lines.iter().position(|l| self.id(l) == Some(self.selected))
    }

    fn task(&self) -> Option<&Task> {
        self.at()?;
        self.list.iter().find(|(p, _)| p.id == self.selected)
    }

    // --- layout -------------------------------------------------------------

    fn pages(&self) -> Rect {
        [14, 13, 220, 30]
    }
    fn field(&self) -> Rect {
        [self.size.0 - 234, 13, 220, 30]
    }
    fn stop_button(&self) -> Rect {
        let w = button_width("End task");
        [self.size.0 - 14 - w, self.size.1 - 37, w, 28]
    }
    fn slow_button(&self) -> Rect {
        let w = button_width("Normal share");
        [self.stop_button()[0] - 8 - w, self.size.1 - 37, w, 28]
    }
    fn rows(&self) -> usize {
        ((self.size.1 - TOP - FOOT) / ROW).max(1) as usize
    }
    /// Left edge and width of a column. All but the first two are aligned right.
    fn column(&self, i: usize) -> (i32, i32) {
        let w = self.size.0;
        match i {
            0 => (20, w - 460),
            1 => (w - 430, 110),
            _ => (w - 320 + (i as i32 - 2) * 100, 90),
        }
    }
    fn card(&self, i: usize) -> Rect {
        [14, BAR + 6 + i as i32 * 74, 200, 66]
    }

    // --- drawing ------------------------------------------------------------

    fn draw(&mut self) -> sys::Result<()> {
        let (w, h) = self.size;
        let mut s = Scene::new();
        segments(&mut s, self.pages(), &PAGES, self.page);
        if self.page == 0 {
            self.draw_list(&mut s);
        } else {
            self.draw_graphs(&mut s);
        }
        if let Some((d, _)) = &mut self.dialog {
            d.draw(&mut s, w, h);
        }
        self.window.draw(&s)
    }

    fn draw_list(&mut self, s: &mut Scene) {
        let (w, h) = self.size;
        self.search.draw(s, self.field());
        if self.search.text().is_empty() {
            let f = self.field();
            s.label(BODY, "Type to find", [f[0] + 16, f[1], 150, f[3]], LEFT, FOG);
        }
        for (i, name) in COLUMNS.iter().enumerate() {
            let (x, wide) = self.column(i);
            let on = self.sort.0 == i;
            let name = match (on, self.sort.1) {
                (true, true) => format!("{name} v"),
                (true, false) => format!("{name} ^"),
                _ => String::from(*name),
            };
            s.label(LABEL, &name, [x, BAR, wide, HEADS], if i < 2 { LEFT } else { RIGHT }, if on { ICE } else { FOG });
        }
        s.fill([14, TOP - 2, w - 28, 1], IRON);

        let rows = self.rows();
        let at = self.at();
        self.first = follow(self.first, at.unwrap_or(0), rows).min(self.lines.len().saturating_sub(rows));
        // The head of the first group belongs to its first task.
        if at == Some(1) {
            self.first = 0;
        }
        for (i, l) in self.lines.iter().enumerate().skip(self.first).take(rows) {
            let y = TOP + (i - self.first) as i32 * ROW;
            let (p, share) = match l {
                Line::Group(name, n) => {
                    s.label(STRONG, &format!("{name} ({n})"), [20, y, 300, ROW], LEFT, FOG);
                    continue;
                }
                Line::Task(t) => &self.list[*t],
            };
            let (mut c, mut weak) = (ICE, FOG);
            if Some(i) == at {
                s.round([12, y, w - 28, ROW - 1], 6, STEEL);
                (c, weak) = (SIGNAL, ICE);
            }
            let (title, icon) = known(p.name());
            let cell = |s: &mut Scene, i: usize, text: &str, c: u8| {
                let (x, wide) = self.column(i);
                s.label(BODY, text, [x, y, wide, ROW - 1], if i < 2 { LEFT } else { RIGHT }, c);
            };
            s.icon(icon, 20, 32, y + 2);
            let (x, wide) = self.column(0);
            s.label(BODY, title, [x + 42, y, wide - 42, ROW - 1], LEFT, c);
            let state = match (p.low != 0, p.running != 0) {
                (true, _) => "Smaller share",
                (_, true) => "Running",
                _ => "Waiting",
            };
            cell(s, 1, state, weak);
            // What takes a lot stands out.
            cell(s, 2, &percent(*share), if *share >= 300 { ACCENT } else { c });
            cell(s, 3, &text::size(p.memory), c);
            cell(s, 4, &format!("{}:{:02}", p.cpu / 60_000_000, p.cpu / 1_000_000 % 60), weak);
        }
        if self.lines.is_empty() {
            s.label(BODY, "Nothing with that name is running", [0, TOP + 60, w, 20], CENTRE, FOG);
        }
        scrollbar(s, [0, TOP, w, rows as i32 * ROW], self.first, rows, self.lines.len());

        let task = self.task();
        let system = task.is_none_or(|(p, _)| p.system != 0);
        let line = match (&self.note, task) {
            (Some(n), _) => n.clone(),
            (None, Some(_)) if system => String::from("The rest cannot run without this one"),
            _ => {
                let used = self.last.memory - self.last.memory_free;
                format!("{} running, processor {}%, memory {}", self.list.len(), self.points[0].last().unwrap_or(&0), text::size(used))
            }
        };
        s.label(LABEL, &line, [20, h - 37, self.slow_button()[0] - 30, 28], LEFT, if self.note.is_some() { SIGNAL } else { FOG });
        let low = task.is_some_and(|(p, _)| p.low != 0);
        let look = if system { Look::Disabled } else { Look::Plain };
        button(s, self.slow_button(), if low { "Normal share" } else { "Slow down" }, look);
        button(s, self.stop_button(), "End task", look);
    }

    /// The last minute of `points` in `r`, the newest at the right.
    fn bars(s: &mut Scene, r: Rect, points: &[u32], gap: i32) {
        let each = (r[2] / POINTS as i32).max(1);
        for (i, &v) in points.iter().rev().enumerate() {
            let tall = (v.min(100) as i32 * r[3] / 100).max(1);
            let x = r[0] + r[2] - (i as i32 + 1) * each;
            s.fill([x, r[1] + r[3] - tall, (each - gap).max(1), tall], if i == 0 { SIGNAL } else { ACCENT });
        }
    }

    fn draw_graphs(&self, s: &mut Scene) {
        let (w, h) = self.size;
        let i = &self.last;
        let used = [0, i.memory - i.memory_free, i.disk - i.disk_free];
        for (n, (name, icon)) in GRAPHS.iter().enumerate() {
            let r @ [x, y, wide, tall] = self.card(n);
            let on = n == self.graph;
            s.round(r, 9, if on { IRON } else { SLATE });
            if on {
                s.ring(r, 9, ACCENT);
            }
            s.icon(*icon, 20, x + 12, y + 12);
            s.label(BODY, name, [x + 40, y + 13, 90, 18], LEFT, if on { SIGNAL } else { ICE });
            let value = if n == 0 { format!("{}%", self.points[0].last().unwrap_or(&0)) } else { text::size(used[n]) };
            s.label(BODY, &value, [x + 40, y + 34, 90, 18], LEFT, FOG);
            Self::bars(s, [x + wide - 72, y + 14, 60, tall - 28], &self.points[n], 0);
        }

        let left = 230;
        let room = w - left - 14;
        let (name, points) = (GRAPHS[self.graph].0, &self.points[self.graph]);
        s.label(HEAD, name, [left, BAR + 4, 200, 30], LEFT, SIGNAL);
        let now = points.last().map_or(String::from("-"), |v| format!("{v}%"));
        s.label(FIGURE, &now, [left, BAR + 2, room, 34], RIGHT, SIGNAL);
        let r = [left, BAR + 44, room, (h - BAR - 44 - 150).max(60)];
        s.round(r, 9, SLATE);
        let inner = [r[0] + 10, r[1] + 10, r[2] - 20, r[3] - 20];
        for q in 0..5 {
            s.fill([inner[0], inner[1] + q * inner[3] / 4, inner[2], 1], IRON);
        }
        Self::bars(s, inner, points, 2);
        let y = r[1] + r[3] + 6;
        s.label(LABEL, "60 seconds ago", [left, y, 120, 16], LEFT, FOG);
        s.label(LABEL, "Now", [left, y, room, 16], RIGHT, FOG);

        let busiest = self.list.iter().filter(|(p, _)| p.system == 0).max_by_key(|(_, share)| *share);
        let largest = self.list.iter().filter(|(p, _)| p.system == 0).max_by_key(|(p, _)| p.memory);
        let peak = format!("{}%", points.iter().max().unwrap_or(&0));
        let facts: [(&str, String); 4] = match self.graph {
            0 => [
                ("Most in this minute", peak),
                ("Running for", text::span(i.time / SECOND)),
                ("Programs", format!("{}", self.list.len())),
                ("Busiest program", title(busiest)),
            ],
            1 => [
                ("In use", text::size(used[1])),
                ("Free", text::size(i.memory_free)),
                ("Altogether", text::size(i.memory)),
                ("Largest program", title(largest)),
            ],
            _ => [
                ("In use", text::size(used[2])),
                ("Free", text::size(i.disk_free)),
                ("Altogether", text::size(i.disk)),
                ("Files", String::from(if i.lasting != 0 { "Kept on the disk" } else { "In memory only" })),
            ],
        };
        for (n, (name, value)) in facts.iter().enumerate() {
            let x = left + (n as i32 % 2) * room / 2;
            let y = y + 26 + (n as i32 / 2) * 46;
            s.label(LABEL, name, [x, y, room / 2 - 10, 16], LEFT, FOG);
            s.label(INPUT, value, [x, y + 16, room / 2 - 10, 24], LEFT, ICE);
        }
    }

    // --- events -------------------------------------------------------------

    fn event(&mut self, e: Event) {
        match e.kind {
            event::SIZE => return self.size = (e.x, e.y),
            event::MOVE | event::RELEASE | event::FOCUS => return,
            _ => {}
        }
        if let Some((d, id)) = &mut self.dialog {
            let id = *id;
            match d.event(&e) {
                Some(0) => self.dialog = None,
                Some(_) => {
                    self.dialog = None;
                    if sys::end(SYSTEM, id).is_err() {
                        self.note = Some(String::from("It has already ended"));
                    }
                }
                None => {}
            }
            return;
        }
        self.note = None;
        if e.kind == event::PRESS && e.code == 1 {
            return self.press(e.x, e.y);
        }
        match (e.kind, e.code) {
            (event::KEY, key::TAB) => self.page = 1 - self.page,
            (event::KEY, key::UP | key::DOWN) if self.page == 1 => {
                let n = GRAPHS.len();
                self.graph = (self.graph + if e.code == key::UP { n - 1 } else { 1 }) % n;
            }
            _ if self.page == 1 => {}
            (event::KEY, key::UP) => self.go(-1),
            (event::KEY, key::DOWN) => self.go(1),
            (event::KEY, key::PAGE_UP) => self.go(-(self.rows() as isize)),
            (event::KEY, key::PAGE_DOWN) => self.go(self.rows() as isize),
            (event::WHEEL, _) => self.go(3 * e.y as isize),
            (event::KEY, key::DELETE) => self.ask(),
            (event::KEY, key::ESCAPE) => {
                self.search = Field::default();
                self.arrange();
            }
            (event::KEY, _) => {
                if self.search.key(&e) {
                    self.arrange();
                }
            }
            _ => {}
        }
    }

    /// Move the selection by so many tasks.
    fn go(&mut self, by: isize) {
        let ids: Vec<u64> = self.lines.iter().filter_map(|l| self.id(l)).collect();
        let at = ids.iter().position(|&i| i == self.selected).unwrap_or(0);
        let to = at.saturating_add_signed(by).min(ids.len().saturating_sub(1));
        self.selected = ids.get(to).copied().unwrap_or(u64::MAX);
    }

    fn press(&mut self, x: i32, y: i32) {
        if let Some(i) = (0..PAGES.len()).find(|&i| hit(segment(self.pages(), PAGES.len(), i), x, y)) {
            return self.page = i;
        }
        if self.page == 1 {
            if let Some(i) = (0..GRAPHS.len()).find(|&i| hit(self.card(i), x, y)) {
                self.graph = i;
            }
            return;
        }
        if hit(self.stop_button(), x, y) {
            return self.ask();
        }
        if hit(self.slow_button(), x, y) {
            return self.slow_down();
        }
        if (BAR..TOP).contains(&y) {
            let over = |i: &usize| {
                let (left, wide) = self.column(*i);
                x >= left && x < left + wide
            };
            if let Some(i) = (0..COLUMNS.len()).find(over) {
                // Names from A on, and numbers from the largest on, at first.
                self.sort = (i, if self.sort.0 == i { !self.sort.1 } else { i != 0 });
                self.arrange();
            }
            return;
        }
        let row = (y - TOP).div_euclid(ROW);
        if row >= 0 && (row as usize) < self.rows() {
            if let Some(id) = self.lines.get(self.first + row as usize).and_then(|l| self.id(l)) {
                self.selected = id;
            }
        }
    }

    fn slow_down(&mut self) {
        let Some((p, _)) = self.task().filter(|(p, _)| p.system == 0) else { return };
        let (id, low, name) = (p.id, p.low == 0, known(p.name()).0);
        self.note = Some(match (sys::slow_down(SYSTEM, id, low), low) {
            (Err(_), _) => String::from("It has already ended"),
            (Ok(()), true) => format!("{name} now waits while others need the processor"),
            (Ok(()), false) => format!("{name} has its normal share again"),
        });
        self.measure();
    }

    fn ask(&mut self) {
        let Some((p, _)) = self.task().filter(|(p, _)| p.system == 0) else { return };
        let mut lines = alloc::vec![String::from("Work it has not saved is lost.")];
        if p.name() == "ai" {
            lines = alloc::vec![String::from("What it is planning is lost. It starts again by itself.")];
        }
        let title = format!("End {}?", known(p.name()).0);
        let id = p.id;
        let d = Dialog::ask(icon::WARNING, title, lines, alloc::vec!["Keep it running", "End task"]);
        self.dialog = Some((d, id));
    }
}

fn push(v: &mut Vec<u32>, x: u32) {
    if v.len() == POINTS {
        v.remove(0);
    }
    v.push(x);
}
