//! The system monitor.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use vos::files::{DESKTOP, SYSTEM};
use vos::ui::*;
use vos::widgets::*;
use vos::{sys, text, ProcessInfo, SystemInfo};

vos::main!(main);

const SECOND: u64 = 1_000_000;
const POINTS: usize = 60;
const TILE: i32 = 96;
const TOP: i32 = TILE + 24 + 26;
const ROW: i32 = 24;
const FOOT: i32 = 48;

struct App {
    window: Window,
    size: (i32, i32),
    cpu: Vec<u32>,
    memory: Vec<u32>,
    last: SystemInfo,
    /// Each process, with its share of the last second in tenths of a percent.
    list: Vec<(ProcessInfo, u64)>,
    selected: u64,
    first: usize,
    when: u64,
    dialog: Option<(Dialog, u64)>,
    note: Option<String>,
}

fn main(_: usize, _: &[u8]) -> u32 {
    let Ok(window) = Window::open(DESKTOP, "System monitor", 640, 440) else { return 1 };
    let mut a = App {
        window,
        size: (640, 440),
        cpu: Vec::new(),
        memory: Vec::new(),
        last: sys::system(SYSTEM).unwrap_or_default(),
        list: Vec::new(),
        selected: 0,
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

impl App {
    fn measure(&mut self) {
        let now = sys::clock();
        let took = (now - self.when).max(1);
        self.when = now;
        if let Ok(i) = sys::system(SYSTEM) {
            let time = i.time - self.last.time;
            // The first time there is nothing to compare with.
            if self.last.time > 0 && time > 0 {
                let busy = time.saturating_sub(i.idle - self.last.idle);
                push(&mut self.cpu, ((busy * 100 + time / 2) / time) as u32);
            }
            push(&mut self.memory, ((i.memory - i.memory_free) * 100 / i.memory.max(1)) as u32);
            self.last = i;
        }
        let list = sys::processes(SYSTEM).unwrap_or_default();
        let before = core::mem::take(&mut self.list);
        self.list = list
            .into_iter()
            .map(|p| {
                let was = before.iter().find(|(q, _)| q.id == p.id).map_or(p.cpu, |(q, _)| q.cpu);
                (p, (p.cpu - was) * 1000 / took)
            })
            .collect();
        if self.at().is_none() {
            self.selected = self.list.first().map_or(0, |(p, _)| p.id);
        }
    }

    fn at(&self) -> Option<usize> {
        self.list.iter().position(|(p, _)| p.id == self.selected)
    }

    fn stop_button(&self) -> Rect {
        let w = button_width("Stop process");
        [self.size.0 - 12 - w, self.size.1 - 38, w, 28]
    }

    fn rows(&self) -> usize {
        ((self.size.1 - TOP - FOOT) / ROW).max(1) as usize
    }

    fn tile(&self, s: &mut Scene, x: i32, w: i32, name: &str, value: &str, points: &[u32]) {
        let r = [x, 12, w, TILE];
        s.round(r, 10, SLATE);
        s.label(LABEL, name, [x + 12, 18, w, 16], LEFT, FOG);
        s.label(FIGURE, value, [x + 12, 44, 150, 40], LEFT, SIGNAL);
        // One bar for each second, the newest at the right and brightest.
        let tall = TILE - 24;
        for (i, &v) in points.iter().rev().enumerate() {
            let h = (v.min(100) as i32 * tall / 100).max(1);
            let bx = x + w - 14 - i as i32 * 2;
            s.fill([bx, 12 + TILE - 12 - h, 1, h], if i == 0 { SIGNAL } else { ACCENT });
        }
    }

    fn draw(&mut self) -> sys::Result<()> {
        let (w, h) = self.size;
        let mut s = Scene::new();
        let half = (w - 36) / 2;
        let cpu = self.cpu.last().map_or(String::from("-"), |v| format!("{v}%"));
        self.tile(&mut s, 12, half, "Processor", &cpu, &self.cpu);
        let used = text::size(self.last.memory - self.last.memory_free);
        self.tile(&mut s, 24 + half, half, "Memory", &used, &self.memory);

        let y = TILE + 24;
        let (state, cpu, mem) = (w * 45 / 100, w - 150, w - 24);
        s.label(LABEL, "Name", [24, y, 200, 26], LEFT, FOG);
        s.label(LABEL, "State", [state, y, 100, 26], LEFT, FOG);
        s.label(LABEL, "Processor", [cpu - 100, y, 100, 26], RIGHT, FOG);
        s.label(LABEL, "Memory", [mem - 100, y, 100, 26], RIGHT, FOG);
        s.fill([20, TOP - 2, w - 40, 1], IRON);

        let rows = self.rows();
        let at = self.at().unwrap_or(0);
        self.first = follow(self.first, at, rows).min(self.list.len().saturating_sub(rows));
        for (i, (p, share)) in self.list.iter().enumerate().skip(self.first).take(rows) {
            let y = TOP + (i - self.first) as i32 * ROW;
            let mut c = ICE;
            if i == at {
                s.round([12, y, w - 24, ROW], 6, STEEL);
                c = SIGNAL;
            }
            s.label(BODY, p.name(), [24, y, state - 32, ROW], LEFT, c);
            s.label(BODY, if p.running != 0 { "Running" } else { "Waiting" }, [state, y, 100, ROW], LEFT, c);
            s.label(BODY, &format!("{}.{}%", share / 10, share % 10), [cpu - 100, y, 100, ROW], RIGHT, c);
            s.label(BODY, &text::size(p.memory), [mem - 100, y, 100, ROW], RIGHT, c);
        }
        scrollbar(&mut s, [0, TOP, w, rows as i32 * ROW], self.first, rows, self.list.len());

        let system = self.list.get(at).is_some_and(|(p, _)| p.system != 0);
        let line = match (&self.note, system) {
            (Some(n), _) => n.clone(),
            (None, true) => String::from("The system needs this one, so it cannot be stopped"),
            (None, false) => format!("{} processes", self.list.len()),
        };
        s.label(LABEL, &line, [24, h - 38, w - 180, 28], LEFT, FOG);
        button(&mut s, self.stop_button(), "Stop process", if system { Look::Disabled } else { Look::Plain });
        if let Some((d, _)) = &mut self.dialog {
            d.draw(&mut s, w, h);
        }
        self.window.draw(&s)
    }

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
        let at = self.at().unwrap_or(0);
        let last = self.list.len().saturating_sub(1);
        let mut to = at;
        match (e.kind, e.code) {
            (event::KEY, key::UP) => to = at.saturating_sub(1),
            (event::KEY, key::DOWN) => to = (at + 1).min(last),
            (event::WHEEL, _) => to = at.saturating_add_signed(3 * e.y as isize).min(last),
            (event::KEY, key::DELETE) => self.ask(),
            (event::PRESS, 1) if hit(self.stop_button(), e.x, e.y) => self.ask(),
            (event::PRESS, 1) if e.y >= TOP && e.y < TOP + self.rows() as i32 * ROW => {
                to = (self.first + ((e.y - TOP) / ROW) as usize).min(last);
            }
            _ => {}
        }
        if let Some((p, _)) = self.list.get(to) {
            self.selected = p.id;
        }
    }

    fn ask(&mut self) {
        let Some((p, _)) = self.at().and_then(|i| self.list.get(i)) else { return };
        if p.system != 0 {
            return;
        }
        let lines = alloc::vec![String::from("Work it has not saved is lost.")];
        let title = format!("Stop {}?", p.name());
        let d = Dialog::ask(icon::WARNING, title, lines, alloc::vec!["Keep it running", "Stop process"]);
        self.dialog = Some((d, p.id));
    }
}

fn push(v: &mut Vec<u32>, x: u32) {
    if v.len() == POINTS {
        v.remove(0);
    }
    v.push(x);
}
