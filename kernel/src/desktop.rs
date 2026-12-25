//! The desktop: windows, dock, launcher, dialogs and the pointer. One HIGH
//! thread owns all of it. `docs/UI.md` has the numbers.
//!
//! Programs cannot hold it up. It never waits for them, their drawing was
//! checked and bounded when they sent it, and between frames it always sleeps
//! at least as long as the frame took.

use crate::canvas::{Canvas, View};
use crate::input::{self, Key, Mods};
use crate::limine::Framebuffer;
use crate::marks::{self, Mark};
use crate::object::{Handle, Object};
use crate::paint::{self, rect, width, Damage, Painter, Pointer, Rect, Type};
use crate::process::{self, Process};
use crate::sprite::{self, Icon};
use crate::window::{self, Scene, Window};
use crate::sync::Lock;
use crate::{bridge, files, log, mem, sched, time};
use alloc::collections::VecDeque;
use alloc::format;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use vos_abi::ui::*;
use vos_abi::{Error, STATUS_FAULT, STATUS_KILLED};

mod plan;

const BAR: i32 = 28;
const DOCK: i32 = 72;
const TITLE: i32 = 28;
const MIN: (i32, i32) = (320, 200);
/// Close enough to an edge to grab it.
const GRAB: i32 = 6;
/// How much of a title bar must stay on the screen.
const KEEP: i32 = 64;
const FRAME_US: u64 = 16_000;
const DOUBLE_CLICK_US: u64 = 400_000;
const NOTE_US: u64 = 6_000_000;
const MAX_NOTES: usize = 32;
const MAX_INTENT: usize = 300;
const TURN_FRAMES: usize = 24;
const TURN_US: u64 = 100_000;

/// A program the launcher offers.
struct App {
    title: &'static str,
    about: &'static str,
    program: &'static str,
    icon: Icon,
    /// What it is given beyond a window and files.
    extra: &'static [Object],
}

static APPS: &[App] = &[
    App {
        title: "Terminal",
        about: "Type commands",
        program: "terminal",
        icon: Icon::Console,
        extra: &[Object::System, Object::Spawner],
    },
    App { title: "Files", about: "Browse and organise", program: "files", icon: Icon::Capsule, extra: &[] },
    App { title: "Editor", about: "Write and edit text", program: "editor", icon: Icon::Batarang, extra: &[] },
    App {
        title: "System monitor",
        about: "Watch what is running",
        program: "monitor",
        icon: Icon::Gargoyle,
        extra: &[Object::System],
    },
    App { title: "About VOS", about: "What this system is", program: "about", icon: Icon::Car, extra: &[] },
    #[cfg(feature = "desktop-test")]
    App { title: "Test window", about: "For tests", program: "uitest", icon: Icon::Emblem, extra: &[] },
];

/// Apps that may run at once, and how many of those other programs may open, so
/// that they cannot keep the user from opening one.
const MAX_APPS: usize = 24;
const MAX_REQUESTED: usize = 16;

/// Apps that programs asked for: which one, and its argument.
static REQUESTS: Lock<Vec<(usize, Vec<u8>)>> = Lock::new(Vec::new());

/// What the user knows an app as.
pub fn app_title(program: &str) -> Option<&'static str> {
    APPS.iter().find(|a| a.program == program).map(|a| a.title)
}

/// Ask for an app to be opened. Only what the launcher offers can be.
pub fn request(program: &[u8], arg: Vec<u8>) -> Result<(), Error> {
    let app = APPS.iter().position(|a| a.program.as_bytes() == program).ok_or(Error::NotFound)?;
    {
        let mut r = REQUESTS.lock();
        if r.len() >= 4 {
            return Err(Error::Limit);
        }
        r.push((app, arg));
    }
    window::notify();
    Ok(())
}

/// A window with everything the desktop knows about it.
struct Win {
    window: Arc<Window>,
    title: String,
    scene: Arc<Scene>,
    icon: Icon,
    rect: Rect,
    /// Where it was before it was maximised or put on one half.
    restore: Option<Rect>,
    minimised: bool,
    /// Counts up, for the order in the dock.
    number: i32,
}

impl Win {
    fn body(&self) -> Rect {
        let r = self.rect;
        rect(r.x + 1, r.y + TITLE, r.w - 2, r.h - TITLE - 1)
    }
    /// Minimise, maximise and close: 0, 1, 2.
    fn control(&self, i: i32) -> Rect {
        rect(self.rect.right() - 1 - (3 - i) * TITLE, self.rect.y, TITLE, TITLE)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Focus {
    Window,
    Bar,
    /// The buttons of the plan panel.
    Plan,
    Dock(usize),
    Launcher,
}

#[derive(Clone, Copy, PartialEq)]
enum Grab {
    Move,
    /// Which edges follow the pointer: left, top, right, bottom.
    Size([bool; 4]),
}

/// A window being moved or sized. Only its outline shows until it is let go.
struct Drag {
    window: Arc<Window>,
    grab: Grab,
    from: Rect,
    /// Where the pointer was, or None when the arrow keys do it.
    start: Option<(i32, i32)>,
    now: Rect,
    moved: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Tile {
    Launcher,
    Window(usize),
    More,
    Notes,
}

struct Launcher {
    search: String,
    selected: usize,
    /// The selected model turning, baked one frame at a time.
    turn: Vec<sprite::Sprite>,
    of: Option<usize>,
    since: u64,
}

/// The app that stopped working, and which button has the focus.
struct Crash {
    app: usize,
    arg: Vec<u8>,
    why: String,
    button: usize,
}

struct Note {
    icon: Icon,
    title: String,
    line: String,
    until: u64,
}

struct Switcher {
    selected: usize,
    /// It was opened from the dock, so it waits for a choice instead of for Alt
    /// to be let go.
    stays: bool,
}

/// An outline on its way between a window and the dock.
struct Zoom {
    from: Rect,
    to: Rect,
    since: u64,
    time: u64,
    /// Shown once the outline has arrived.
    window: Option<Arc<Window>>,
    now: Rect,
}

struct Desk {
    w: i32,
    h: i32,
    /// Back to front.
    wins: Vec<Win>,
    focus: Focus,
    pointer: Pointer,
    shape: marks::Cursor,
    buttons: u8,
    drag: Option<Drag>,
    /// The window that got the last button press, until it is released.
    pressed: Option<Arc<Window>>,
    click: (u64, i32, i32),
    hover: Option<Hover>,
    launcher: Option<Launcher>,
    switcher: Option<Switcher>,
    zoom: Option<Zoom>,
    /// Until then, nothing is said about apps that programs could not open.
    quiet_until: u64,
    /// The key that is down, and whether this is a repeat of it.
    held: Option<Key>,
    repeated: bool,
    crash: Option<Crash>,
    notes: Vec<Note>,
    history: VecDeque<(u64, String, String)>,
    show_history: bool,
    unread: usize,
    intent: String,
    ai: Option<Arc<crate::ai::View>>,
    panel: plan::Panel,
    caret: bool,
    /// Which app, what it was asked to open, and its process.
    running: Vec<(usize, Vec<u8>, Arc<Process>)>,
    opened: i32,
    clock: String,
    cpu: String,
    memory: String,
    load: (u64, u64),
    damage: Damage,
}

#[derive(Clone, PartialEq)]
enum Hover {
    Control(usize, i32),
    Tile(usize),
    App(usize),
    Button(usize),
    Plan(usize),
}

/// The handles an app starts with: console, desktop, its files, all files, and
/// then any extras. `user/src/files.rs` has the same list.
fn handles(app: &App) -> Vec<Handle> {
    let mut h: Vec<Handle> = [Object::Console, Object::Desktop].map(Handle::new).into();
    h.extend(files::app_handles());
    h.extend(app.extra.iter().cloned().map(Handle::new));
    h
}

fn event(kind: u32, code: u32, mods: u32, x: i32, y: i32) -> Event {
    Event { kind, code, mods, x, y }
}

/// Take over the screen. `fb`, `c` and `view` are the splash's.
pub fn run(fb: &Framebuffer, c: &Canvas, view: &View, fonts: &Type) -> ! {
    let me = sched::current();
    window::attach(me);
    input::attach(me);
    let (w, h) = (c.w as i32, c.h as i32);
    let mut d = Desk::new(w, h);
    d.damage.add(rect(0, 0, w, h));
    d.every_second();
    log!("desktop: ready");
    let mut next_second = 0;
    let mut next_blink = 0;
    let mut slowest = 0;
    loop {
        let begin = time::micros();
        let was = d.pointer.area();
        while let Some(e) = input::next() {
            match e {
                input::Event::Key { key, down, mods } => d.key(key, down, mods),
                input::Event::Mouse { dx, dy, wheel, buttons } => d.mouse(dx, dy, wheel, buttons),
            }
        }
        d.follow_windows();
        d.follow_programs();
        d.follow_plan();
        if begin >= next_second {
            next_second = begin + 1_000_000;
            d.every_second();
        }
        if begin >= next_blink {
            next_blink = begin + 500_000;
            d.caret = !d.caret;
            if d.focus == Focus::Bar || d.launcher.is_some() || d.planning() {
                d.damage_text_fields();
            }
        }
        d.expire_notes(begin);
        d.turn_model(begin);
        d.move_zoom();
        d.choose_pointer();

        let size = (w, h);
        for r in d.damage.take() {
            let r = r.and(&rect(0, 0, w, h));
            if r.is_empty() {
                continue;
            }
            d.paint(&Painter { w, clip: r, fonts });
            paint::present(fb, view, size, r, &d.pointer);
        }
        let is = d.pointer.area();
        if was != is {
            for r in if was.and(&is).is_empty() { [was, is] } else { [was.or(&is), Rect::default()] } {
                paint::present(fb, view, size, r, &d.pointer);
            }
        }

        // Leave the machine to others for at least as long as this took.
        let took = time::micros() - begin;
        if took > slowest && took > 50_000 {
            slowest = took;
            log!("desktop: slowest frame so far {} ms", took / 1000);
        }
        let busy = d.turning();
        sched::sleep_us(FRAME_US.saturating_sub(took).max(took));
        if !busy {
            let wake = next_second.min(next_blink).min(d.next_note());
            sched::park_until(wake);
        }
    }
}

impl Desk {
    fn new(w: i32, h: i32) -> Desk {
        Desk {
            w,
            h,
            wins: Vec::new(),
            focus: Focus::Window,
            pointer: Pointer::new(marks::Cursor::Arrow, w / 2, h / 2),
            shape: marks::Cursor::Arrow,
            buttons: 0,
            drag: None,
            pressed: None,
            click: (0, 0, 0),
            hover: None,
            launcher: None,
            switcher: None,
            zoom: None,
            quiet_until: 0,
            held: None,
            repeated: false,
            crash: None,
            notes: Vec::new(),
            history: VecDeque::new(),
            show_history: false,
            unread: 0,
            intent: String::new(),
            ai: None,
            panel: plan::Panel::default(),
            caret: true,
            running: Vec::new(),
            opened: 0,
            clock: String::new(),
            cpu: String::new(),
            memory: String::new(),
            load: sched::load(),
            damage: Damage::default(),
        }
    }

    // --- layout -------------------------------------------------------------

    fn screen(&self) -> Rect {
        rect(0, 0, self.w, self.h)
    }
    fn work(&self) -> Rect {
        rect(0, BAR, self.w, self.h - BAR - DOCK)
    }
    fn dock(&self) -> Rect {
        rect(0, self.h - DOCK, self.w, DOCK)
    }
    fn bar(&self) -> Rect {
        let w = (self.w - 560).min(720);
        rect((self.w - w) / 2, self.h - 64, w, 44)
    }

    /// Windows in the dock keep the order they were opened in.
    fn tiles(&self) -> Vec<(Tile, Rect)> {
        let at = |x| rect(x, self.h - 64, 44, 44);
        let mut list = alloc::vec![(Tile::Launcher, at(16))];
        let n = self.wins.len();
        let shown = if n > 4 { 3 } else { n };
        let mut order: Vec<usize> = (0..n).collect();
        order.sort_by_key(|&i| self.wins[i].number);
        for (slot, &i) in order.iter().take(shown).enumerate() {
            list.push((Tile::Window(i), at(68 + 52 * slot as i32)));
        }
        if n > shown {
            list.push((Tile::More, at(68 + 52 * 3)));
        }
        list.push((Tile::Notes, at(self.w - 60)));
        list
    }

    fn launcher_rect(&self) -> Rect {
        rect(16, self.h - DOCK - 8 - 508, 648, 508)
    }
    fn launcher_search(&self) -> Rect {
        let r = self.launcher_rect();
        rect(r.x + 16, r.y + 16, 616, 28)
    }
    fn launcher_tile(&self, i: usize) -> Rect {
        let r = self.launcher_rect();
        let (col, row) = ((i % 4) as i32, (i / 4) as i32);
        rect(r.x + 16 + col * 156, r.y + 60 + row * 156, 144, 144)
    }
    fn found(&self) -> Vec<usize> {
        let want = self.launcher.as_ref().map_or(String::new(), |l| l.search.to_ascii_lowercase());
        let hit = |a: &App| {
            a.title.to_ascii_lowercase().contains(&want) || a.about.to_ascii_lowercase().contains(&want)
        };
        (0..APPS.len()).filter(|&i| hit(&APPS[i])).collect()
    }

    fn crash_rect(&self) -> Rect {
        rect((self.w - 480) / 2, 200, 480, 172)
    }
    fn crash_button(&self, i: usize) -> Rect {
        let r = self.crash_rect();
        let w = [88, 120][i];
        rect(r.right() - 16 - [120 + 8 + 88, 120][i], r.bottom() - 44, w, 28)
    }

    fn note_rect(&self, i: usize) -> Rect {
        rect(self.w - 376, 40 + i as i32 * 80, 360, 72)
    }
    fn history_rect(&self) -> Rect {
        let rows = self.history.len().clamp(1, 8) as i32;
        let h = 42 + rows * 40 + 12;
        rect(self.w - 376, self.h - DOCK - 8 - h, 360, h)
    }
    /// Height of a row in the switcher, so that all of them fit.
    fn switcher_row(&self) -> i32 {
        ((self.work().h - 32) / self.wins.len().max(1) as i32).min(44)
    }
    fn switcher_rect(&self) -> Rect {
        let h = 16 + self.wins.len() as i32 * self.switcher_row();
        rect((self.w - 480) / 2, (self.h - h) / 2, 480, h)
    }

    // --- windows ------------------------------------------------------------

    fn top(&self) -> Option<usize> {
        self.wins.iter().rposition(|w| !w.minimised)
    }

    fn find(&self, w: &Arc<Window>) -> Option<usize> {
        self.wins.iter().position(|x| Arc::ptr_eq(&x.window, w))
    }

    /// The window the keyboard goes to.
    fn focused(&self) -> Option<usize> {
        (self.focus == Focus::Window && self.crash.is_none()).then(|| self.top()).flatten()
    }

    /// Carry out something that may move the focus, and tell the windows.
    fn refocus(&mut self, f: impl FnOnce(&mut Self)) {
        let before = self.focused().map(|i| self.wins[i].window.clone());
        f(self);
        let after = self.focused().map(|i| self.wins[i].window.clone());
        let same = match (&before, &after) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        for (w, code) in [(before, 0), (after, 1)] {
            let Some(w) = w else { continue };
            w.send(event(event::FOCUS, code, 0, 0, 0));
            if let Some(i) = self.find(&w) {
                self.damage.add(self.wins[i].rect);
                if code == 1 {
                    log!("desktop: focus {}", self.wins[i].title);
                }
            }
        }
        self.damage.add(rect(0, 0, self.w, BAR));
        self.damage.add(self.dock());
    }

    fn raise(&mut self, i: usize) {
        let w = self.wins[i].window.clone();
        self.refocus(|d| {
            let mut win = d.wins.remove(i);
            win.minimised = false;
            d.damage.add(win.rect);
            d.wins.push(win);
            d.focus = Focus::Window;
        });
        // Its place in the pile changed even if the focus did not.
        if let Some(i) = self.find(&w) {
            self.damage.add(self.wins[i].rect);
        }
    }

    /// Give a window a new place, within reason, and tell it its size.
    fn place(&mut self, i: usize, mut r: Rect) {
        let work = self.work();
        r.w = r.w.clamp(MIN.0, self.w);
        r.h = r.h.clamp(MIN.1, work.h);
        r.x = r.x.clamp(KEEP - r.w, self.w - KEEP);
        r.y = r.y.clamp(work.y, work.bottom() - TITLE);
        let old = self.wins[i].rect;
        self.damage.add(old);
        self.damage.add(r);
        self.wins[i].rect = r;
        if (old.w, old.h) != (r.w, r.h) {
            let b = self.wins[i].body();
            self.wins[i].window.send(event(event::SIZE, 0, 0, b.w, b.h));
        }
        log!("desktop: {} at {},{} {}x{}", self.wins[i].title, r.x, r.y, r.w, r.h);
    }

    /// Fill the work area, or part of it, or go back.
    fn snap(&mut self, i: usize, to: Option<Rect>) {
        let win = &mut self.wins[i];
        let r = match to {
            Some(r) => {
                win.restore.get_or_insert(win.rect);
                r
            }
            None => match win.restore.take() {
                Some(r) => r,
                None => return,
            },
        };
        self.place(i, r);
    }

    fn maximise(&mut self, i: usize) {
        let work = self.work();
        let full = self.wins[i].rect == work;
        self.snap(i, (!full).then_some(work));
    }

    fn half(&self, right: bool) -> Rect {
        let r = self.work();
        rect(if right { r.w / 2 } else { 0 }, r.y, r.w / 2, r.h)
    }

    fn ask_close(&mut self, i: usize) {
        if !self.wins[i].window.close() {
            let (icon, title) = (self.wins[i].icon, self.wins[i].title.clone());
            self.notify(icon, title, String::from("It was not responding, so it was ended."));
        }
    }

    fn minimise(&mut self, i: usize) {
        log!("desktop: minimised {}", self.wins[i].title);
        let (from, to) = (self.wins[i].rect, self.tile_of(i));
        self.zoom(from, to, 90_000, None);
        self.damage.add(self.wins[i].rect);
        self.damage.add(self.dock());
        self.refocus(|d| d.wins[i].minimised = true);
    }

    /// The dock tile that stands for a window.
    fn tile_of(&self, i: usize) -> Rect {
        let tiles = self.tiles();
        let own = tiles.iter().find(|(t, _)| *t == Tile::Window(i));
        own.or(tiles.iter().find(|(t, _)| *t == Tile::More)).or(tiles.first()).map_or(Rect::default(), |t| t.1)
    }

    /// Send an outline from one place to another. A new one replaces the last.
    fn zoom(&mut self, from: Rect, to: Rect, time: u64, window: Option<Arc<Window>>) {
        self.end_zoom();
        self.zoom = Some(Zoom { from, to, since: time::micros(), time, window, now: from });
    }

    fn end_zoom(&mut self) {
        let Some(z) = self.zoom.take() else { return };
        self.damage_outline(z.now);
        if let Some(i) = z.window.and_then(|w| self.find(&w)) {
            self.damage.add(self.wins[i].rect);
        }
    }

    fn move_zoom(&mut self) {
        let Some(z) = &mut self.zoom else { return };
        let before = z.now;
        let gone = time::micros() - z.since;
        if gone >= z.time {
            return self.end_zoom();
        }
        // 1 - (1 - t)^2, of 256.
        let left = 256 - (gone * 256 / z.time) as i32;
        let t = 256 - left * left / 256;
        let part = |a: i32, b: i32| a + (b - a) * t / 256;
        let (a, b) = (z.from, z.to);
        z.now = rect(part(a.x, b.x), part(a.y, b.y), part(a.w, b.w), part(a.h, b.h));
        let now = z.now;
        self.damage_outline(before);
        self.damage_outline(now);
    }

    fn follow_windows(&mut self) {
        for window in window::take_new() {
            let step = 32 * (self.opened % 8);
            self.opened += 1;
            let (w, h) = window.wanted;
            let work = self.work();
            let (w, h) = ((w + 2).clamp(MIN.0, self.w), (h + TITLE + 1).clamp(MIN.1, work.h));
            // Stepped, but wholly on the screen where it fits.
            let r = rect((56 + step).min(self.w - w), (64 + step).min(work.bottom() - h), w, h);
            let icon = APPS.iter().find(|a| a.program == window.app).map_or(Icon::Emblem, |a| a.icon);
            let (title, scene) = window.changes().unwrap_or_default();
            log!("desktop: opened {}", title);
            let win = Win {
                window: window.clone(),
                title,
                scene,
                icon,
                rect: r,
                restore: None,
                minimised: false,
                number: self.opened,
            };
            let b = win.body();
            window.send(event(event::SIZE, 0, 0, b.w, b.h));
            self.refocus(|d| {
                d.wins.push(win);
                // Not while the user is in the middle of typing here.
                if d.launcher.is_none() && !(d.focus == Focus::Bar && !d.intent.is_empty()) {
                    d.focus = Focus::Window;
                }
                d.damage.add(r);
                d.damage.add(d.dock());
            });
            let tile = self.tile_of(self.wins.len() - 1);
            self.zoom(tile, r, 120_000, Some(window));
        }
        let mut i = 0;
        while i < self.wins.len() {
            if self.wins[i].window.closed() {
                log!("desktop: closed {}", self.wins[i].title);
                let gone = self.wins[i].window.clone();
                if self.drag.as_ref().is_some_and(|d| Arc::ptr_eq(&d.window, &gone)) {
                    self.end_drag(false);
                }
                self.switcher = None;
                self.hover = None;
                self.damage.add(self.screen());
                if !self.wins[i].minimised {
                    let (from, to) = (self.wins[i].rect, self.tile_of(i));
                    self.zoom(from, to, 90_000, None);
                }
                self.refocus(|d| drop(d.wins.remove(i)));
                continue;
            }
            if let Some((title, scene)) = self.wins[i].window.changes() {
                let win = &mut self.wins[i];
                if win.title != title {
                    win.title = title;
                    self.damage.add(rect(0, 0, self.w, BAR));
                    let r = self.wins[i].rect;
                    self.damage.add(rect(r.x, r.y, r.w, TITLE));
                }
                self.wins[i].scene = scene;
                if !self.wins[i].minimised {
                    self.damage.add(self.wins[i].body());
                }
            }
            i += 1;
        }
    }

    // --- programs -----------------------------------------------------------

    /// Open an app because the user chose it.
    fn choose_app(&mut self, app: usize) {
        self.close_launcher();
        self.start(app, Vec::new(), MAX_APPS);
    }

    fn start(&mut self, app: usize, arg: Vec<u8>, limit: usize) {
        let a = &APPS[app];
        let started = if self.running.len() < limit {
            process::spawn(a.program, &arg, handles(a), None)
        } else {
            Err(Error::Limit)
        };
        match started {
            Ok(p) => {
                log!("desktop: started {}", a.title);
                self.running.push((app, arg, p));
            }
            Err(e) => {
                // A program that keeps asking must not bury everything else.
                let now = time::micros();
                if limit == MAX_REQUESTED && now < self.quiet_until {
                    return;
                }
                self.quiet_until = now + 10_000_000;
                let why = match e {
                    Error::Limit => "Too many programs are running.",
                    Error::NoMemory => "There is not enough memory.",
                    _ => "The program could not be loaded.",
                };
                self.notify(a.icon, format!("{} did not open", a.title), String::from(why));
            }
        }
    }

    fn follow_programs(&mut self) {
        let asked = core::mem::take(&mut *REQUESTS.lock());
        for (app, arg) in asked {
            self.start(app, arg, MAX_REQUESTED);
        }
        let mut ended = Vec::new();
        self.running.retain_mut(|(app, arg, p)| match p.status() {
            Some(s) => {
                ended.push((*app, core::mem::take(arg), s));
                false
            }
            None => true,
        });
        for (app, arg, status) in ended {
            let title = APPS[app].title;
            let why = match status {
                0 | STATUS_KILLED => continue,
                s if s >= STATUS_FAULT => format!("Fault {} in {}", s - STATUS_FAULT, APPS[app].program),
                s => format!("{} ended with error {}", APPS[app].program, s),
            };
            log!("desktop: {} stopped working: {}", title, why);
            self.end_drag(false);
            self.close_launcher();
            self.refocus(|d| d.crash = Some(Crash { app, arg, why, button: 0 }));
            self.damage.add(self.screen());
        }
    }

    fn answer_crash(&mut self, button: usize) {
        let Some(c) = self.crash.take() else { return };
        self.damage.add(self.screen());
        self.hover = None;
        if let Some(i) = self.focused() {
            self.wins[i].window.send(event(event::FOCUS, 1, 0, 0, 0));
        }
        if button == 1 {
            self.start(c.app, c.arg, MAX_APPS);
        }
    }

    // --- notifications ------------------------------------------------------

    fn notify(&mut self, icon: Icon, title: String, line: String) {
        log!("desktop: note: {}: {}", title, line);
        if self.notes.len() == 3 {
            self.notes.remove(0);
        }
        self.history.push_front((time::wall(), title.clone(), line.clone()));
        self.history.truncate(MAX_NOTES);
        self.unread += 1;
        self.notes.push(Note { icon, title, line, until: time::micros() + NOTE_US });
        self.damage_notes();
        self.damage.add(self.dock());
    }

    fn damage_notes(&mut self) {
        for i in 0..3 {
            self.damage.add(self.note_rect(i));
        }
    }

    fn next_note(&self) -> u64 {
        self.notes.iter().map(|n| n.until).min().unwrap_or(u64::MAX)
    }

    fn expire_notes(&mut self, now: u64) {
        let (x, y) = (self.pointer.x, self.pointer.y);
        for i in 0..self.notes.len() {
            // Not while the pointer is on it.
            if self.notes[i].until <= now && self.note_rect(i).has(x, y) {
                self.notes[i].until = now + 1_000_000;
            }
        }
        let n = self.notes.len();
        self.notes.retain(|note| note.until > now);
        if self.notes.len() != n {
            self.damage_notes();
        }
    }

    // --- launcher -----------------------------------------------------------

    fn open_launcher(&mut self) {
        self.show_history = false;
        self.refocus(|d| {
            d.launcher = Some(Launcher {
                search: String::new(),
                selected: 0,
                turn: Vec::new(),
                of: None,
                since: 0,
            });
            d.focus = Focus::Launcher;
        });
        log!("desktop: launcher open");
        self.damage.add(self.screen());
    }

    fn close_launcher(&mut self) {
        if self.launcher.take().is_some() {
            self.hover = None;
            self.damage.add(self.screen());
            self.refocus(|d| d.focus = Focus::Window);
        }
    }

    fn turning(&self) -> bool {
        self.zoom.is_some() || self.launcher.as_ref().is_some_and(|l| l.of.is_some() && l.turn.len() < TURN_FRAMES)
    }

    /// Bake one more frame of the selected model, or show the next one.
    fn turn_model(&mut self, now: u64) {
        let found = self.found();
        let Some(l) = &mut self.launcher else { return };
        let of = found.get(l.selected).copied();
        if l.of != of {
            l.of = of;
            l.turn = Vec::new();
            l.since = now;
        }
        let Some(app) = of else { return };
        if l.turn.len() < TURN_FRAMES {
            l.turn.push(sprite::bake(APPS[app].icon, 96, Some(l.turn.len())));
            l.since = now;
        } else {
            let tile = self.launcher_tile(self.launcher.as_ref().map_or(0, |l| l.selected));
            self.damage.add(tile);
        }
    }

    // --- keyboard -----------------------------------------------------------

    fn key(&mut self, key: Key, down: bool, mods: Mods) {
        if !down {
            self.held = self.held.filter(|&k| k != key);
            if key == Key::Alt && self.switcher.as_ref().is_some_and(|s| !s.stays) {
                self.choose_window();
            }
            return;
        }
        self.repeated = self.held == Some(key);
        self.held = Some(key);
        if self.crash.is_some() {
            return self.key_crash(key);
        }
        if self.drag.as_ref().is_some_and(|d| d.start.is_none()) {
            return self.key_drag(key);
        }
        if self.switcher.as_ref().is_some_and(|s| s.stays) {
            match key {
                Key::Enter | Key::Char(' ') => return self.choose_window(),
                Key::Tab | Key::Down if !mods.alt => return self.switch(mods.shift),
                Key::Up => return self.switch(true),
                _ => {}
            }
            self.switcher = None;
            self.damage.add(self.switcher_rect());
            if key == Key::Escape {
                return;
            }
        }
        // What works everywhere.
        let top = self.top();
        match key {
            Key::Super => return self.toggle_bar(),
            Key::Char(' ') if mods.ctrl => return self.toggle_bar(),
            Key::Escape if mods.ctrl => {
                return if self.launcher.is_some() { self.close_launcher() } else { self.open_launcher() }
            }
            Key::Tab if mods.alt => return self.switch(mods.shift),
            Key::F(6) => return self.cycle(),
            Key::F(4) if mods.alt => {
                if let Some(i) = top {
                    self.ask_close(i);
                }
                return;
            }
            Key::F(f @ (7 | 8)) if mods.alt => {
                if let Some(i) = top {
                    let grab = if f == 7 { Grab::Move } else { Grab::Size([false, false, true, true]) };
                    self.begin_drag(i, grab, None);
                }
                return;
            }
            Key::Up | Key::Down | Key::Left | Key::Right if mods.alt => {
                if let Some(i) = top {
                    match key {
                        Key::Up => self.maximise(i),
                        Key::Down => self.minimise(i),
                        _ => self.snap(i, Some(self.half(key == Key::Right))),
                    }
                }
                return;
            }
            _ => {}
        }
        match self.focus {
            Focus::Bar => self.key_bar(key, mods),
            Focus::Plan => self.key_plan(key, mods),
            Focus::Launcher => self.key_launcher(key, mods),
            Focus::Dock(i) => self.key_dock(i, key),
            Focus::Window => {
                if key == Key::Escape && self.show_history {
                    return self.toggle_history();
                }
                if let (Some(i), Some(code)) = (self.focused(), code(key)) {
                    let mods = mods.shift as u32 * SHIFT | mods.ctrl as u32 * CTRL | mods.alt as u32 * ALT;
                    self.wins[i].window.send(event(event::KEY, code, mods, 0, 0));
                }
            }
        }
    }

    fn toggle_bar(&mut self) {
        self.close_launcher();
        self.refocus(|d| d.focus = if d.focus == Focus::Bar { Focus::Window } else { Focus::Bar });
        self.caret = true;
        self.damage.add(self.dock());
    }

    fn cycle(&mut self) {
        self.close_launcher();
        self.refocus(|d| {
            d.focus = match d.focus {
                Focus::Window if d.has_plan() => Focus::Plan,
                Focus::Window | Focus::Plan => Focus::Bar,
                Focus::Bar => Focus::Dock(0),
                _ => Focus::Window,
            }
        });
        self.damage.add(self.dock());
        self.damage.add(self.panel_rect());
        self.damage.add(rect(0, self.h - DOCK - 40, self.w, 40));
    }

    fn switch(&mut self, back: bool) {
        let n = self.wins.len();
        if n == 0 {
            return;
        }
        let (at, stays) = self.switcher.as_ref().map_or((0, false), |s| (s.selected, s.stays));
        let selected = (at + if back { n - 1 } else { 1 }) % n;
        self.close_launcher();
        self.switcher = Some(Switcher { selected, stays });
        self.damage.add(self.switcher_rect());
    }

    /// Go to the window selected in the switcher.
    fn choose_window(&mut self) {
        let Some(s) = self.switcher.take() else { return };
        self.damage.add(self.screen());
        if let Some(i) = self.wins.len().checked_sub(1 + s.selected) {
            self.raise(i);
        }
    }

    fn key_crash(&mut self, key: Key) {
        let Some(c) = &mut self.crash else { return };
        match key {
            Key::Tab | Key::Left | Key::Right => {
                c.button = 1 - c.button;
                self.damage.add(self.crash_rect());
            }
            Key::Enter | Key::Char(' ') => {
                let b = c.button;
                self.answer_crash(b);
            }
            Key::Escape => self.answer_crash(0),
            _ => {}
        }
    }

    fn key_dock(&mut self, i: usize, key: Key) {
        let n = self.tiles().len();
        self.focus = match key {
            Key::Left => Focus::Dock((i + n - 1) % n),
            Key::Right | Key::Tab => Focus::Dock((i + 1) % n),
            Key::Enter | Key::Char(' ') => {
                let tile = self.tiles()[i.min(n - 1)].0;
                if let Tile::Window(w) = tile {
                    return self.raise(w);
                }
                self.refocus(|d| d.focus = Focus::Window);
                return self.press_tile(tile);
            }
            Key::Escape => return self.refocus(|d| d.focus = Focus::Window),
            _ => return,
        };
        self.damage.add(self.dock());
        self.damage.add(rect(0, self.h - DOCK - 40, self.w, 40));
    }

    fn key_launcher(&mut self, key: Key, mods: Mods) {
        let found = self.found();
        let Some(l) = &mut self.launcher else { return };
        let n = found.len();
        let to = |i: usize| i.min(n.saturating_sub(1));
        match key {
            Key::Escape => return self.close_launcher(),
            Key::Enter => {
                if let Some(&app) = found.get(l.selected) {
                    self.choose_app(app);
                }
                return;
            }
            Key::Left => l.selected = l.selected.saturating_sub(1),
            Key::Right | Key::Tab => l.selected = to(l.selected + 1),
            Key::Up => l.selected = l.selected.checked_sub(4).unwrap_or(l.selected),
            Key::Down if l.selected + 4 < n => l.selected += 4,
            Key::Backspace => {
                l.search.pop();
                l.selected = 0;
            }
            Key::Char(c) if !mods.ctrl && !mods.alt && l.search.len() < 40 => {
                l.search.push(c);
                l.selected = 0;
            }
            _ => return,
        }
        self.damage.add(self.launcher_rect());
    }

    // --- moving and sizing --------------------------------------------------

    fn begin_drag(&mut self, i: usize, grab: Grab, start: Option<(i32, i32)>) {
        let win = &self.wins[i];
        self.drag = Some(Drag {
            window: win.window.clone(),
            grab,
            from: win.rect,
            start,
            now: win.rect,
            moved: start.is_none(),
        });
        if start.is_none() {
            self.damage_outline(self.wins[i].rect);
        }
    }

    fn damage_outline(&mut self, r: Rect) {
        // Four thin strips. Added separately they would merge into the whole
        // rectangle, which is what happens anyway when they are short.
        for s in edges(r) {
            self.damage.add(s);
        }
    }

    fn drag_to(&mut self, now: Rect) {
        let Some(d) = &mut self.drag else { return };
        if d.now == now && d.moved {
            return;
        }
        let old = core::mem::replace(&mut d.now, now);
        if core::mem::replace(&mut d.moved, true) {
            self.damage_outline(old);
        }
        self.damage_outline(now);
    }

    fn end_drag(&mut self, accept: bool) {
        let Some(d) = self.drag.take() else { return };
        if !d.moved {
            return;
        }
        self.damage_outline(d.now);
        let Some(i) = self.find(&d.window).filter(|_| accept) else { return };
        let (x, y) = (self.pointer.x, self.pointer.y);
        if d.grab == Grab::Move && d.start.is_some() {
            if y <= BAR {
                return self.snap(i, Some(self.work()));
            }
            if x <= 0 || x >= self.w - 1 {
                return self.snap(i, Some(self.half(x > 0)));
            }
        }
        self.wins[i].restore = None;
        self.place(i, d.now);
    }

    fn key_drag(&mut self, key: Key) {
        let Some(d) = &self.drag else { return };
        let (dx, dy) = match key {
            Key::Left => (-16, 0),
            Key::Right => (16, 0),
            Key::Up => (0, -16),
            Key::Down => (0, 16),
            Key::Enter => return self.end_drag(true),
            Key::Escape => return self.end_drag(false),
            _ => return,
        };
        let r = apply(d.now, d.grab, dx, dy);
        self.drag_to(r);
    }

    // --- mouse --------------------------------------------------------------

    fn mouse(&mut self, dx: i16, dy: i16, wheel: i8, buttons: u8) {
        self.pointer.x = (self.pointer.x + dx as i32).clamp(0, self.w - 1);
        self.pointer.y = (self.pointer.y + dy as i32).clamp(0, self.h - 1);
        let (x, y) = (self.pointer.x, self.pointer.y);
        let before = core::mem::replace(&mut self.buttons, buttons);

        if let Some(d) = &self.drag {
            if let Some((sx, sy)) = d.start {
                if (x, y) != (sx, sy) {
                    let r = apply(d.from, d.grab, x - sx, y - sy);
                    self.drag_to(r);
                }
                if buttons & 1 == 0 {
                    self.end_drag(true);
                }
            }
            return;
        }

        let on = self.on(x, y);
        if on != self.hover {
            for h in [core::mem::replace(&mut self.hover, on.clone()), on] {
                self.damage_hover(h);
            }
        }

        // The window that got the press gets everything until the release.
        if let Some(w) = self.pressed.clone() {
            if let Some(i) = self.find(&w) {
                let b = self.wins[i].body();
                let (x, y) = (x - b.x, y - b.y);
                w.send(event(event::MOVE, buttons as u32, 0, x, y));
                for bit in [1, 2, 4] {
                    if before & bit != 0 && buttons & bit == 0 {
                        w.send(event(event::RELEASE, bit as u32, 0, x, y));
                    }
                }
            }
            if buttons == 0 {
                self.pressed = None;
            }
            return;
        }
        let new = buttons & !before;
        if new & 1 != 0 {
            let now = time::micros();
            let (t, cx, cy) = self.click;
            let double = now - t < DOUBLE_CLICK_US && (x - cx).abs() < 4 && (y - cy).abs() < 4;
            self.click = (if double { 0 } else { now }, x, y);
            return self.press(x, y, double);
        }
        if wheel != 0 && self.crash.is_none() && self.panel_rect().has(x, y) {
            return self.wheel_plan(wheel as i32);
        }
        if let Some(i) = self.window_at(x, y).filter(|_| self.crash.is_none()) {
            let b = self.wins[i].body();
            if b.has(x, y) {
                let w = self.wins[i].window.clone();
                if new != 0 {
                    self.pressed = Some(w.clone());
                    w.send(event(event::PRESS, new as u32, 0, x - b.x, y - b.y));
                } else if wheel != 0 {
                    w.send(event(event::WHEEL, 0, 0, 0, wheel as i32));
                } else if dx != 0 || dy != 0 {
                    w.send(event(event::MOVE, 0, 0, x - b.x, y - b.y));
                }
            }
        }
    }

    /// The front window at a point that nothing else covers.
    fn window_at(&self, x: i32, y: i32) -> Option<usize> {
        let over = !self.work().has(x, y)
            || self.launcher.is_some() && self.launcher_rect().has(x, y)
            || self.panel_rect().has(x, y)
            || self.show_history && self.history_rect().has(x, y)
            || (0..self.notes.len()).any(|i| self.note_rect(i).has(x, y));
        if over {
            return None;
        }
        self.wins.iter().rposition(|w| !w.minimised && w.rect.has(x, y))
    }

    /// Which edges of a window the pointer could grab.
    fn edges_at(&self, i: usize, x: i32, y: i32) -> Option<[bool; 4]> {
        let r = self.wins[i].rect;
        let e = [x < r.x + GRAB, y < r.y + 3, x >= r.right() - GRAB, y >= r.bottom() - GRAB];
        // The controls reach into the corner, and win.
        (e.contains(&true) && !(0..3).any(|c| self.wins[i].control(c).has(x, y))).then_some(e)
    }

    fn on(&self, x: i32, y: i32) -> Option<Hover> {
        if self.crash.is_some() {
            return (0..2).find(|&i| self.crash_button(i).has(x, y)).map(Hover::Button);
        }
        let covered = self.switcher.is_some()
            || self.show_history && self.history_rect().has(x, y)
            || (0..self.notes.len()).any(|i| self.note_rect(i).has(x, y));
        if covered {
            return None;
        }
        if self.launcher.is_some() && self.launcher_rect().has(x, y) {
            return (0..self.found().len()).find(|&i| self.launcher_tile(i).has(x, y)).map(Hover::App);
        }
        if self.panel_rect().has(x, y) {
            return self.plan_button_at(x, y).map(Hover::Plan);
        }
        if let Some(i) = self.tiles().iter().position(|(_, r)| r.has(x, y)) {
            return Some(Hover::Tile(i));
        }
        let i = self.window_at(x, y)?;
        (0..3).find(|&c| self.wins[i].control(c).has(x, y)).map(|c| Hover::Control(i, c))
    }

    fn damage_hover(&mut self, h: Option<Hover>) {
        let r = match h {
            Some(Hover::Control(i, c)) if i < self.wins.len() => self.wins[i].control(c),
            Some(Hover::Tile(_)) => rect(0, self.h - DOCK - 40, self.w, DOCK + 40),
            Some(Hover::App(i)) => self.launcher_tile(i),
            Some(Hover::Button(_)) => self.crash_rect(),
            Some(Hover::Plan(_)) => self.panel_rect(),
            _ => return,
        };
        self.damage.add(r);
    }

    fn press(&mut self, x: i32, y: i32, double: bool) {
        if self.crash.is_some() {
            if let Some(i) = (0..2).find(|&i| self.crash_button(i).has(x, y)) {
                self.answer_crash(i);
            }
            return;
        }
        if self.switcher.is_some() {
            let r = self.switcher_rect();
            let row = (y - r.y - 8).div_euclid(self.switcher_row().max(1));
            if r.has(x, y) && (0..self.wins.len() as i32).contains(&row) {
                self.switcher = Some(Switcher { selected: row as usize, stays: true });
                return self.choose_window();
            }
            self.switcher = None;
            return self.damage.add(r);
        }
        // From here on in the order things are painted, the topmost first: a
        // press must never reach what is hidden.
        if let Some(i) = (0..self.notes.len()).find(|&i| self.note_rect(i).has(x, y)) {
            self.notes.remove(i);
            return self.damage_notes();
        }
        if self.show_history && self.history_rect().has(x, y) {
            return;
        }
        if self.launcher.is_some() {
            if self.launcher_rect().has(x, y) {
                let found = self.found();
                if let Some(i) = (0..found.len()).find(|&i| self.launcher_tile(i).has(x, y)) {
                    self.choose_app(found[i]);
                }
                return;
            }
            self.close_launcher();
            if self.tiles()[0].1.has(x, y) {
                return; // that press was to close it
            }
        }
        if self.panel_rect().has(x, y) {
            return self.press_plan(x, y);
        }
        if let Some(&(tile, _)) = self.tiles().iter().find(|(_, r)| r.has(x, y)) {
            return self.press_tile(tile);
        }
        if self.bar().has(x, y) {
            if self.focus != Focus::Bar {
                self.toggle_bar();
            }
            return;
        }
        if self.show_history {
            self.toggle_history();
        }
        let Some(i) = self.window_at(x, y) else { return };
        let hit = self.wins[i].window.clone();
        if self.top() != Some(i) || self.focus != Focus::Window {
            self.raise(i);
        }
        let Some(i) = self.find(&hit) else { return };
        if let Some(c) = (0..3).find(|&c| self.wins[i].control(c).has(x, y)) {
            match c {
                0 => self.minimise(i),
                1 => self.maximise(i),
                _ => self.ask_close(i),
            }
            return;
        }
        if let Some(e) = self.edges_at(i, x, y) {
            return self.begin_drag(i, Grab::Size(e), Some((x, y)));
        }
        let b = self.wins[i].body();
        if b.has(x, y) {
            let w = self.wins[i].window.clone();
            w.send(event(event::PRESS, 1, double as u32 * DOUBLE, x - b.x, y - b.y));
            self.pressed = Some(w);
        } else if double {
            self.maximise(i);
        } else {
            self.begin_drag(i, Grab::Move, Some((x, y)));
        }
    }

    fn press_tile(&mut self, tile: Tile) {
        match tile {
            Tile::Launcher => self.open_launcher(),
            Tile::Window(i) if self.focused() == Some(i) => self.minimise(i),
            Tile::Window(i) => self.raise(i),
            Tile::More => {
                self.close_launcher();
                self.switcher = Some(Switcher { selected: 0, stays: true });
                self.damage.add(self.switcher_rect());
            }
            Tile::Notes => self.toggle_history(),
        }
    }

    fn toggle_history(&mut self) {
        self.damage.add(self.history_rect());
        self.show_history = !self.show_history;
        self.unread = 0;
        self.damage.add(self.dock());
    }

    fn choose_pointer(&mut self) {
        let (x, y) = (self.pointer.x, self.pointer.y);
        let grab = match &self.drag {
            Some(d) => match d.grab {
                Grab::Size(e) => Some(e),
                Grab::Move => None,
            },
            None if self.crash.is_some() => None,
            None => self.window_at(x, y).and_then(|i| self.edges_at(i, x, y)),
        };
        use marks::Cursor::*;
        let shape = match grab {
            Some([true, true, ..]) | Some([_, _, true, true]) => SizeFalling,
            Some([_, true, true, _]) | Some([true, _, _, true]) => SizeRising,
            Some([true, ..]) | Some([_, _, true, _]) => SizeWide,
            Some(_) => SizeTall,
            None if self.bar().has(x, y) => Beam,
            None => Arrow,
        };
        if shape != self.shape {
            self.shape = shape;
            // The old shape may be larger.
            self.damage.add(self.pointer.area());
            self.pointer = Pointer::new(shape, x, y);
        }
    }

    // --- time ---------------------------------------------------------------

    fn every_second(&mut self) {
        #[cfg(feature = "soak")]
        if time::micros() / 1_000_000 % 2 == 0 {
            let (heap, mapped) = mem::heap::stats();
            log!(
                "soak: free {} heap {} mapped {} processes {} windows {} files {}",
                mem::free_or_pooled(), heap, mapped, process::list().len() - 1, self.wins.len(), files::count(),
            );
        }
        let now = time::wall() / 60;
        let (idle, all) = sched::load();
        let (was_idle, was_all) = core::mem::replace(&mut self.load, (idle, all));
        let ticks = (all - was_all).max(1);
        let cpu = 100 - (idle - was_idle) * 100 / ticks;
        let (free, total) = mem::frame::stats();
        let texts = [
            format!("{:02}:{:02}", now / 60 % 24, now % 60),
            format!("CPU {cpu}%"),
            format!("Mem {} MB", (total - free) / 256),
        ];
        let [clock, cpu, memory] = texts;
        if (&clock, &cpu, &memory) != (&self.clock, &self.cpu, &self.memory) {
            (self.clock, self.cpu, self.memory) = (clock, cpu, memory);
            self.damage.add(rect(self.w - 300, 0, 300, BAR));
        }
    }

    fn damage_text_fields(&mut self) {
        if self.launcher.is_some() {
            self.damage.add(self.launcher_search());
        }
        if self.focus == Focus::Bar || self.planning() {
            self.damage.add(self.bar());
        }
    }

    // --- drawing ------------------------------------------------------------

    fn paint(&self, p: &Painter) {
        // Start from the front window that hides everything behind it.
        // Not while its outline is still on the way.
        let opening = self.zoom.as_ref().and_then(|z| z.window.as_ref());
        let there = |w: &Win| !w.minimised && !opening.is_some_and(|o| Arc::ptr_eq(o, &w.window));
        let shown = |w: &&Win| there(w) && !w.rect.and(&p.clip).is_empty();
        let first = self.wins.iter().rposition(|w| there(w) && w.rect.covers(&p.clip));
        if first.is_none() {
            p.ground();
        }
        let top = self.top().map(|i| &self.wins[i].window);
        for w in self.wins[first.unwrap_or(0)..].iter().filter(shown) {
            let front = top.is_some_and(|t| Arc::ptr_eq(t, &w.window));
            self.paint_window(p, w, front && self.focused().is_some());
        }
        self.paint_status(p);
        self.paint_dock(p);
        self.paint_bar(p);
        self.paint_plan(p);
        if let Some(l) = &self.launcher {
            self.paint_launcher(p, l);
        }
        if self.show_history {
            self.paint_history(p);
        }
        for (i, n) in self.notes.iter().enumerate() {
            self.paint_note(p, n, self.note_rect(i));
        }
        if let Some(s) = &self.switcher {
            self.paint_switcher(p, s);
        }
        if let Some(z) = &self.zoom {
            p.frame(z.now, 2, FOG);
        }
        if let Some(d) = self.drag.as_ref().filter(|d| d.moved) {
            p.frame(d.now, 2, SIGNAL);
        }
        if let Some(c) = &self.crash {
            p.dim(self.work());
            self.paint_crash(p, c);
        }
    }

    fn panel(&self, p: &Painter, r: Rect) {
        p.fill(r, COAL);
        p.frame(r, 1, FOG);
        p.fill(rect(r.x, r.y, r.w, 2), SIGNAL);
    }

    fn icon(&self, p: &Painter, icon: Icon, size: i32, x: i32, y: i32) {
        if !rect(x, y, size, size).and(&p.clip).is_empty() {
            p.sprite(&sprite::get(icon, size as usize), x, y);
        }
    }

    fn mark(&self, p: &Painter, mark: Mark, cx: i32, cy: i32, c: u8) {
        let m = marks::get(mark);
        p.mask(&m, cx - m.w as i32 / 2, cy - m.h as i32 / 2, c);
    }

    fn paint_window(&self, p: &Painter, w: &Win, focused: bool) {
        let r = w.rect;
        p.fill(r, COAL);
        if focused {
            p.fill(rect(r.x, r.y, r.w, TITLE), SLATE);
        }
        let rule = if focused { STEEL } else { SLATE };
        p.fill(rect(r.x, r.y + TITLE - 1, r.w, 1), rule);
        let title = rect(r.x + 12, r.y, r.w - 24 - 3 * TITLE, TITLE);
        p.label(BODY, w.title.as_bytes(), title, LEFT, if focused { SIGNAL } else { FOG });
        let here = self.wins.iter().position(|x| Arc::ptr_eq(&x.window, &w.window));
        let maximised = w.rect == self.work();
        for (i, m) in [Mark::Minimise, if maximised { Mark::Restore } else { Mark::Maximise }, Mark::Close]
            .into_iter()
            .enumerate()
        {
            let cell = w.control(i as i32);
            let hover = matches!((&self.hover, here), (Some(Hover::Control(a, c)), Some(b)) if *a == b && *c == i as i32);
            let mut c = if focused { ICE } else { FOG };
            if hover {
                p.fill(cell, if i == 2 { ICE } else { IRON });
                c = if i == 2 { VOID } else { ICE };
            }
            self.mark(p, m, cell.x + TITLE / 2, cell.y + TITLE / 2, c);
        }
        self.paint_scene(p, &w.scene, w.body());
        p.frame(r, 1, if focused { FOG } else { STEEL });
        if focused {
            p.fill(rect(r.x, r.y, r.w, 2), SIGNAL);
        }
    }

    fn paint_scene(&self, p: &Painter, s: &Scene, body: Rect) {
        let p = Painter { w: p.w, clip: p.clip.and(&body), fonts: p.fonts };
        if p.clip.is_empty() {
            return;
        }
        for i in &s.items {
            let r = rect(body.x + i.x as i32, body.y + i.y as i32, i.w as i32, i.h as i32);
            match i.kind {
                kind::FILL => p.fill(r, i.colour),
                kind::FRAME => p.frame(r, i.style as i32, i.colour),
                kind::TEXT => {
                    let text = &s.text[i.start as usize..(i.start + i.len) as usize];
                    p.label(i.style, text, r, i.flags, i.colour);
                }
                kind::MODEL => {
                    if let Some(icon) = Icon::from_index(i.style) {
                        self.icon(&p, icon, r.w, r.x, r.y);
                    }
                }
                _ => {}
            }
        }
    }

    fn paint_status(&self, p: &Painter) {
        let r = rect(0, 0, self.w, BAR);
        if r.and(&p.clip).is_empty() {
            return;
        }
        p.fill(r, VOID);
        p.fill(rect(0, BAR - 1, self.w, 1), STEEL);
        self.icon(p, Icon::Emblem, 24, 13, 2);
        let line = |x, w| rect(x, 0, w, BAR - 1);
        p.label(BODY, b"VOS", line(46, 0), LEFT, SIGNAL);
        if let Some(i) = self.top() {
            let title = &self.wins[i].title;
            let app = title.split(" - ").next().unwrap_or("").trim_start_matches('*');
            p.label(BODY, app.as_bytes(), line(92, 400), LEFT, ICE);
        }
        let ai = self.ai_status();
        p.label(BODY, ai.as_bytes(), line(self.w - 520, 200), RIGHT, FOG);
        if bridge::present() {
            // What is asked may leave this machine.
            p.fill(rect(self.w - 320 - width(BODY, ai.len()) - 16, 10, 8, 8), SIGNAL);
        }
        p.label(BODY, self.cpu.as_bytes(), line(self.w - 288, 0), LEFT, FOG);
        p.label(BODY, self.memory.as_bytes(), line(self.w - 208, 0), LEFT, FOG);
        p.label(BODY, self.clock.as_bytes(), line(self.w - 116, 100), RIGHT, SIGNAL);
    }

    fn paint_dock(&self, p: &Painter) {
        for (i, (tile, r)) in self.tiles().into_iter().enumerate() {
            let hover = self.hover == Some(Hover::Tile(i));
            let ringed = self.focus == Focus::Dock(i);
            let (icon, name) = match tile {
                Tile::Launcher => (Some(Icon::Emblem), "Apps"),
                Tile::Window(w) => (Some(self.wins[w].icon), self.wins[w].title.as_str()),
                Tile::More => (None, "Other windows"),
                Tile::Notes => (Some(Icon::Signal), "Notifications"),
            };
            if hover || ringed {
                let w = (width(LABEL, name.len()) + 16).min(self.w - 8);
                let x = (r.x + 22 - w / 2).clamp(4, self.w - w - 4);
                let tip = rect(x, r.y - 32, w, 24);
                p.fill(tip, VOID);
                p.frame(tip, 1, STEEL);
                p.label(LABEL, name.as_bytes(), tip, CENTRE, ICE);
            }
            if r.inset(-4).and(&p.clip).is_empty() {
                continue;
            }
            let focused = matches!(tile, Tile::Window(w) if self.focused() == Some(w));
            p.fill(r, if focused { IRON } else if hover { SLATE } else { COAL });
            p.frame(r, 1, if focused { FOG } else { STEEL });
            match icon {
                Some(icon) => self.icon(p, icon, 36, r.x + 4, r.y + 4),
                None => p.label(BODY, format!("+{}", self.wins.len() - 3).as_bytes(), r, CENTRE, ICE),
            }
            if matches!(tile, Tile::Window(_)) {
                p.fill(rect(r.x + 14, r.bottom() - 3, 16, 2), if focused { SIGNAL } else { FOG });
            }
            if tile == Tile::Notes && self.unread > 0 {
                let badge = rect(r.right() - 13, r.y - 4, 17, 17);
                p.fill(badge, SIGNAL);
                p.label(LABEL, format!("{}", self.unread.min(9)).as_bytes(), badge, CENTRE, VOID);
            }
            if ringed {
                p.frame(r.inset(-4), 2, SIGNAL);
            }
        }
    }

    fn paint_launcher(&self, p: &Painter, l: &Launcher) {
        let r = self.launcher_rect();
        if r.and(&p.clip).is_empty() {
            return;
        }
        self.panel(p, r);
        let s = self.launcher_search();
        p.fill(s, VOID);
        p.frame(s, 2, SIGNAL);
        let line = rect(s.x + 10, s.y, s.w - 20, s.h);
        if l.search.is_empty() {
            p.label(BODY, b"Search apps", line, LEFT, FOG);
        } else {
            p.label(BODY, l.search.as_bytes(), line, LEFT, ICE);
        }
        if self.caret {
            p.fill(rect(line.x + width(BODY, l.search.len()), s.y + 7, 2, 14), SIGNAL);
        }
        let found = self.found();
        if found.is_empty() {
            p.label(BODY, b"No app matches", rect(r.x, r.y + 200, r.w, 28), CENTRE, ICE);
        }
        for (i, &app) in found.iter().enumerate() {
            let a = &APPS[app];
            let t = self.launcher_tile(i);
            let selected = i == l.selected;
            if selected {
                p.fill(t, IRON);
                p.frame(t, 1, SIGNAL);
            } else if self.hover == Some(Hover::App(i)) {
                p.fill(t, SLATE);
            }
            let (x, y) = (t.x + 24, t.y + 10);
            let frame = (time::micros().saturating_sub(l.since) / TURN_US) as usize % TURN_FRAMES;
            match l.turn.get(frame).filter(|_| selected && l.turn.len() == TURN_FRAMES) {
                Some(s) => p.sprite(s, x, y),
                None => self.icon(p, a.icon, 96, x, y),
            }
            p.label(BODY, a.title.as_bytes(), rect(t.x + 4, t.y + 112, t.w - 8, 24), CENTRE, ICE);
        }
    }

    fn paint_note(&self, p: &Painter, n: &Note, r: Rect) {
        if r.and(&p.clip).is_empty() {
            return;
        }
        p.fill(r, COAL);
        p.frame(r, 1, FOG);
        self.icon(p, n.icon, 36, r.x + 16, r.y + 18);
        let w = r.w - 80;
        p.label(BODY, n.title.as_bytes(), rect(r.x + 68, r.y + 12, w, 24), LEFT, SIGNAL);
        p.label(BODY, n.line.as_bytes(), rect(r.x + 68, r.y + 36, w, 24), LEFT, ICE);
    }

    fn paint_history(&self, p: &Painter) {
        let r = self.history_rect();
        if r.and(&p.clip).is_empty() {
            return;
        }
        self.panel(p, r);
        p.label(INPUT, b"Notifications", rect(r.x + 16, r.y, 200, 42), LEFT, SIGNAL);
        p.fill(rect(r.x + 16, r.y + 41, r.w - 32, 1), STEEL);
        if self.history.is_empty() {
            p.label(BODY, b"Nothing yet", rect(r.x + 16, r.y + 46, 300, 36), LEFT, FOG);
        }
        for (i, (when, title, line)) in self.history.iter().take(8).enumerate() {
            let y = r.y + 46 + i as i32 * 40;
            let m = when / 60;
            let when = format!("{:02}:{:02}", m / 60 % 24, m % 60);
            p.label(BODY, title.as_bytes(), rect(r.x + 16, y, r.w - 90, 20), LEFT, ICE);
            p.label(LABEL, when.as_bytes(), rect(r.right() - 76, y, 60, 20), RIGHT, FOG);
            p.label(LABEL, line.as_bytes(), rect(r.x + 16, y + 18, r.w - 32, 18), LEFT, FOG);
        }
    }

    fn paint_switcher(&self, p: &Painter, s: &Switcher) {
        let r = self.switcher_rect();
        if r.and(&p.clip).is_empty() {
            return;
        }
        self.panel(p, r);
        for (i, w) in self.wins.iter().rev().enumerate() {
            let h = self.switcher_row();
            let row = rect(r.x + 8, r.y + 8 + i as i32 * h, r.w - 16, h);
            if i == s.selected {
                p.fill(row, IRON);
                p.frame(row, 1, SIGNAL);
            }
            if h >= 40 {
                self.icon(p, w.icon, 36, row.x + 8, row.y + (h - 36) / 2);
            }
            p.label(BODY, w.title.as_bytes(), rect(row.x + 56, row.y, row.w - 64, h), LEFT, ICE);
        }
    }

    fn button(&self, p: &Painter, r: Rect, text: &str, focused: bool, hover: bool) {
        p.fill(r, if hover { IRON } else { COAL });
        p.frame(r, 1, FOG);
        p.label(BODY, text.as_bytes(), r, CENTRE, ICE);
        if focused {
            p.frame(r.inset(-4), 2, SIGNAL);
        }
    }

    fn paint_crash(&self, p: &Painter, c: &Crash) {
        let r = self.crash_rect();
        if r.and(&p.clip).is_empty() {
            return;
        }
        p.fill(r, COAL);
        p.frame(r, 2, SIGNAL);
        self.icon(p, Icon::Gargoyle, 64, r.x + 16, r.y + 16);
        let title = format!("{} stopped working.", APPS[c.app].title);
        let line = |y, h| rect(r.x + 96, r.y + y, r.w - 112, h);
        p.label(INPUT, title.as_bytes(), line(16, 24), LEFT, SIGNAL);
        p.label(BODY, b"Your other windows are fine.", line(46, 20), LEFT, ICE);
        p.label(LABEL, c.why.as_bytes(), line(72, 18), LEFT, FOG);
        for (i, text) in ["Close", "Open again"].into_iter().enumerate() {
            self.button(p, self.crash_button(i), text, c.button == i, self.hover == Some(Hover::Button(i)));
        }
    }
}

/// The four strips an outline is made of.
fn edges(r: Rect) -> [Rect; 4] {
    [
        rect(r.x, r.y, r.w, 2),
        rect(r.x, r.bottom() - 2, r.w, 2),
        rect(r.x, r.y + 2, 2, r.h - 4),
        rect(r.right() - 2, r.y + 2, 2, r.h - 4),
    ]
}

/// Move or size `r` by a distance, never below the smallest size.
fn apply(r: Rect, grab: Grab, dx: i32, dy: i32) -> Rect {
    let Grab::Size([left, top, right, bottom]) = grab else {
        return rect(r.x + dx, r.y + dy, r.w, r.h);
    };
    let mut o = r;
    if left {
        o.w = (r.w - dx).max(MIN.0);
        o.x = r.right() - o.w;
    } else if right {
        o.w = (r.w + dx).max(MIN.0);
    }
    if top {
        o.h = (r.h - dy).max(MIN.1);
        o.y = r.bottom() - o.h;
    } else if bottom {
        o.h = (r.h + dy).max(MIN.1);
    }
    o
}

/// The code programs see for a key, if they see it at all.
fn code(key: Key) -> Option<u32> {
    Some(match key {
        Key::Char(c) => c as u32,
        Key::Enter => key::ENTER,
        Key::Escape => key::ESCAPE,
        Key::Backspace => key::BACKSPACE,
        Key::Tab => key::TAB,
        Key::Delete => key::DELETE,
        Key::Up => key::UP,
        Key::Down => key::DOWN,
        Key::Left => key::LEFT,
        Key::Right => key::RIGHT,
        Key::Home => key::HOME,
        Key::End => key::END,
        Key::PageUp => key::PAGE_UP,
        Key::PageDown => key::PAGE_DOWN,
        Key::F(n) => key::F1 + n as u32 - 1,
        Key::Shift | Key::Ctrl | Key::Alt | Key::Super | Key::CapsLock => return None,
    })
}
