//! The desktop: windows, dock, launcher, dialogs and the pointer. One HIGH
//! thread owns all of it. `docs/UI.md` has the numbers.
//!
//! Programs cannot hold it up. It never waits for them, their drawing was
//! checked and bounded when they sent it, and it always leaves time between frames.

use crate::canvas::{self, Canvas, View};
use crate::input::{self, Key, Mods};
use crate::limine::Framebuffer;
use crate::marks::{self, Mark};
use crate::object::{Handle, Object};
use crate::paint::{self, rect, width, Corners, Damage, Painter, Pointer, Rect};
use crate::process::{self, Process};
use crate::sprite::{self, Icon};
use crate::window::{self, Scene, Window};
use crate::sync::Lock;
use crate::splash::{ease, next_frame, FRAME_US};
use crate::{bridge, clip, files, log, sched, settings, theme, time};
use alloc::collections::VecDeque;
use alloc::format;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use vos_abi::ui::*;
use vos_abi::{setting, Error, STATUS_FAULT, STATUS_KILLED};

mod menu;
mod motes;
mod motion;
mod plan;
mod themes;

use motes::Motes;
use motion::{Motion, Picture};

const BAR: i32 = 28;
const DOCK: i32 = 72;
const TITLE: i32 = 28;
const MIN: (i32, i32) = (320, 200);
/// Close enough to an edge to grab it.
const GRAB: i32 = 6;
/// How much of a title bar must stay on the screen.
const KEEP: i32 = 64;
const NOTE_US: u64 = 6_000_000;
const MAX_NOTES: usize = 32;
const MAX_INTENT: usize = 300;
/// Corners of windows, of panels, and of what floats at the bottom.
const ROUND: i32 = 10;
const PANEL: i32 = 14;
const POD: i32 = 25;
/// Apps in a row of the launcher.
const COLUMNS: usize = 5;
/// How long a new window may take to say what is in it before it shows anyway.
const PATIENCE_US: u64 = 250_000;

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
        icon: Icon::Terminal,
        extra: &[Object::System, Object::Spawner, Object::Settings],
    },
    App { title: "Files", about: "Browse and organise", program: "files", icon: Icon::Files, extra: &[] },
    App { title: "Editor", about: "Write and edit text", program: "editor", icon: Icon::Editor, extra: &[] },
    App {
        title: "Settings",
        about: "Themes, clock, mouse, AI, preferences",
        program: "settings",
        icon: Icon::Settings,
        extra: &[Object::System, Object::Settings],
    },
    App {
        title: "Calculator",
        about: "Work out sums",
        program: "calculator",
        icon: Icon::Calculator,
        extra: &[],
    },
    App {
        title: "Clock",
        about: "Calendar, stopwatch and timer",
        program: "clock",
        icon: Icon::Clock,
        extra: &[],
    },
    App {
        title: "Task manager",
        about: "System monitor: see and stop what is running",
        program: "monitor",
        icon: Icon::Monitor,
        extra: &[Object::System],
    },
    App { title: "About VOS", about: "What this system is", program: "about", icon: Icon::Emblem, extra: &[] },
    #[cfg(feature = "desktop-test")]
    App { title: "Test window", about: "For tests", program: "uitest", icon: Icon::Emblem, extra: &[] },
];

/// Those that are always on the shelf, in this order.
const PINNED: [&str; 5] = ["files", "terminal", "editor", "monitor", "settings"];
/// Width of the pod they are in, with the launcher and the open windows.
const APPS_POD: i32 = 10 + 50 * (PINNED.len() as i32 + 2);

/// Apps that may run at once, and how many of those other programs may open, so
/// that they cannot keep the user from opening one.
const MAX_APPS: usize = 24;
const MAX_REQUESTED: usize = 16;

/// Apps that programs asked for: which one, and its argument.
static REQUESTS: Lock<Vec<(usize, Vec<u8>)>> = Lock::new(Vec::new());

/// What programs say, and whose words they are.
static NOTICES: Lock<Notices> = Lock::new(Notices { waiting: Vec::new(), last: VecDeque::new() });
/// Someone wants to leave: true to start again.
static LEAVE: Lock<Option<bool>> = Lock::new(None);
/// Leaving did not work: whether everything was saved at least.
static STAYED: Lock<Option<bool>> = Lock::new(None);

struct Notices {
    waiting: Vec<(String, String)>,
    /// Who said something lately, and when.
    last: VecDeque<(String, u64)>,
}

/// Show a line from a program, under its name so that it cannot pass for anyone
/// else. One that keeps talking is refused, and so are many together.
pub fn notice(program: &str, line: Vec<u8>) -> Result<(), Error> {
    const EACH_US: u64 = 3_000_000;
    const ALL_US: u64 = 30_000_000;
    const MOST: usize = 8;
    let line: String = line.into_iter().map(|b| if (b' '..=b'~').contains(&b) { b as char } else { '?' }).collect();
    let (now, name) = (time::micros(), String::from(program));
    {
        let mut n = NOTICES.lock();
        while n.last.front().is_some_and(|(_, t)| now >= t + ALL_US) {
            n.last.pop_front();
        }
        // The second only while there is no desktop yet to show them.
        if n.last.len() >= MOST || n.waiting.len() >= MOST || n.last.iter().any(|(p, t)| *p == name && now < t + EACH_US) {
            return Err(Error::Limit);
        }
        n.last.push_back((name.clone(), now));
        n.waiting.push((name, line));
    }
    window::notify();
    Ok(())
}

/// Drop what nobody has seen, with the memory for it. For a test that looks for leaks,
/// and makes programs say all kinds of things.
#[cfg(feature = "user-suite")]
pub fn forget_notices() {
    let mut n = NOTICES.lock();
    let old = core::mem::replace(&mut *n, Notices { waiting: Vec::new(), last: VecDeque::new() });
    core::mem::drop(n);
    core::mem::drop(old);
}

/// Close every window and switch off, or start again. The user has agreed.
pub fn leave(restart: bool) {
    *LEAVE.lock() = Some(restart);
    window::notify();
}

/// For `power`, if the machine is still on after that.
pub fn stayed_on(saved: bool) {
    *STAYED.lock() = Some(saved);
    window::notify();
}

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
    /// When it was opened, until it has something to show.
    blank: Option<u64>,
}

impl Win {
    fn body(&self) -> Rect {
        let r = self.rect;
        rect(r.x + 1, r.y + TITLE, r.w - 2, r.h - TITLE - 1)
    }
    /// Close, minimise and maximise: 0, 1, 2.
    fn control(&self, i: i32) -> Rect {
        rect(self.rect.x + 9 + i * 20, self.rect.y, 20, TITLE)
    }
    /// It is open and has not been put away.
    fn there(&self) -> bool {
        !self.minimised && self.blank.is_none()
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

/// A window being moved or sized. It follows the pointer.
struct Drag {
    window: Arc<Window>,
    grab: Grab,
    from: Rect,
    /// Where the pointer was, or None when the arrow keys do it.
    start: Option<(i32, i32)>,
    now: Rect,
    moved: bool,
    /// Where it will go if it is let go here.
    hint: Option<Rect>,
    /// For the log: frames so far, the slowest, when it began, and all together.
    frames: (u64, u64, u64, u64),
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Tile {
    Launcher,
    /// One of `APPS`.
    App(usize),
    Windows,
    Notes,
}

struct Launcher {
    search: String,
    selected: usize,
}

/// Something the user must answer before anything else, and which button has the
/// focus. The first is always the safe answer.
struct Question {
    what: About,
    button: usize,
}

enum About {
    /// An app stopped working: which, what it was opened with, and why.
    Crash(usize, Vec<u8>, String),
    /// Switch off, or start again.
    Leave(bool),
}

impl Question {
    fn buttons(&self) -> [&'static str; 2] {
        match self.what {
            About::Crash(..) => ["Close", "Open again"],
            About::Leave(true) => ["Keep working", "Restart"],
            About::Leave(false) => ["Keep working", "Shut down"],
        }
    }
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
    motion: Option<Motion>,
    motes: Motes,
    /// What the layer shows, where in it, and whether that is out of date.
    apart: Option<Picture>,
    source: Rect,
    redraw: bool,
    /// Until then, nothing is said about apps that programs could not open.
    quiet_until: u64,
    /// The key that is down, and whether this is a repeat of it.
    held: Option<Key>,
    repeated: bool,
    question: Option<Question>,
    /// Which row of the system menu is selected, while it shows.
    menu: Option<usize>,
    leaving: Option<menu::Leaving>,
    /// The settings that are in effect, and what is left of slow movements of the
    /// pointer, in 1/256 of a pixel.
    known: u32,
    /// Shift, Ctrl and Alt, as programs are told.
    mods: u32,
    rest: (i32, i32),
    notes: Vec<Note>,
    history: VecDeque<(u64, String, String)>,
    show_history: bool,
    /// Which row of the list of themes is selected, while it shows.
    themes: Option<usize>,
    unread: usize,
    intent: String,
    ai: Option<Arc<crate::ai::View>>,
    panel: plan::Panel,
    caret: bool,
    /// Which app, what it was asked to open, and its process.
    running: Vec<(usize, Vec<u8>, Arc<Process>)>,
    opened: i32,
    clock: String,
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
pub fn run(fb: &Framebuffer, c: &Canvas, view: &View) -> ! {
    let me = sched::current();
    window::attach(me);
    input::attach(me);
    let (w, h) = (c.w as i32, c.h as i32);
    let mut d = Desk::new(w, h);
    d.every_second();
    d.damage.take();
    d.appear(fb, view);
    log!("desktop: ready");
    let mut next_second = 0;
    let mut next_blink = 0;
    let mut slowest = 0;
    let mut due = 0;
    loop {
        let begin = time::micros();
        let was = d.pointer.area();
        while let Some(e) = input::next() {
            d.motes.touched = begin;
            #[cfg(feature = "input-log")]
            log!("event: {:?}", e);
            match e {
                input::Event::Key { key, down, mods } => d.key(key, down, mods),
                input::Event::Mouse { dx, dy, wheel, buttons } => d.mouse(dx, dy, wheel, buttons),
            }
        }
        d.follow_windows();
        d.follow_programs();
        d.follow_plan();
        d.follow_leaving();
        d.follow_settings();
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
        d.move_on();
        d.choose_pointer();
        if d.working() {
            d.damage.add(d.bar());
        }
        let mut light = time::micros();
        let motes = d.drift(begin);
        light = time::micros() - light;

        let size = (w, h);
        let recolour = theme::step();
        for r in d.damage.take() {
            let r = r.and(&rect(0, 0, w, h));
            if r.is_empty() {
                continue;
            }
            d.paint(&Painter::new(w, r));
            if !recolour {
                paint::present(fb, view, size, r, &d.pointer);
            }
        }
        if recolour {
            // The same picture in other colours.
            paint::present(fb, view, size, rect(0, 0, w, h), &d.pointer);
        }
        if !motes.is_empty() {
            let from = time::micros();
            for (r, over) in motes {
                let p = Painter::new(w, r);
                if over { d.paint(&p) } else { p.ground() }
                paint::present(fb, view, size, r, &d.pointer);
            }
            d.motes_took(light + time::micros() - from);
        }
        let is = d.pointer.area();
        if was != is {
            for r in if was.and(&is).is_empty() { [was, is] } else { [was.or(&is), Rect::default()] } {
                paint::present(fb, view, size, r, &d.pointer);
            }
        }

        let took = time::micros() - begin;
        if took > slowest && took > 50_000 {
            slowest = took;
            log!("desktop: slowest frame so far {} ms", took / 1000);
        }
        if d.moving() {
            // Evenly, but always with some time for everyone else.
            d.count_frame(took);
            due = (due + FRAME_US).max(begin + took + took / 4);
            due = due.min(begin + took + FRAME_US);
            sched::sleep_us(due - begin - took);
        } else {
            // Leave the machine to others for at least as long as this took.
            sched::sleep_us((FRAME_US / 2).max(took));
            let mut until = next_second.min(next_blink).min(d.next_note()).min(d.next_blank()).min(d.motes.next());
            if d.working() {
                until = until.min(begin + FRAME_US);
            }
            sched::park_until(until);
            due = time::micros();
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
            motion: None,
            motes: Motes::new(),
            apart: None,
            source: Rect::default(),
            redraw: false,
            quiet_until: 0,
            held: None,
            repeated: false,
            question: None,
            menu: None,
            leaving: None,
            known: settings::version(),
            mods: 0,
            rest: (0, 0),
            notes: Vec::new(),
            history: VecDeque::new(),
            show_history: false,
            themes: None,
            unread: 0,
            intent: String::new(),
            ai: None,
            panel: plan::Panel::default(),
            caret: true,
            running: Vec::new(),
            opened: 0,
            clock: String::new(),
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
    /// The floating shelf along the bottom.
    fn shelf(&self) -> Rect {
        let w = (self.w - 24).min(1000);
        rect((self.w - w) / 2, self.h - 66, w, 58)
    }
    /// Where the user says what they want.
    fn bar(&self) -> Rect {
        let s = self.shelf();
        rect(s.x + APPS_POD + 10, s.y + 4, s.w - APPS_POD - 10 - 60, 50)
    }

    /// What the tiles stand on: apps, and notifications.
    fn pods(&self) -> [Rect; 2] {
        let s = self.shelf();
        [rect(s.x, s.y + 4, APPS_POD, 50), rect(s.right() - 50, s.y + 4, 50, 50)]
    }

    fn tiles(&self) -> Vec<(Tile, Rect)> {
        let s = self.shelf();
        let at = |i: usize| rect(s.x + 9 + 50 * i as i32, s.y + 7, 44, 44);
        let mut list = alloc::vec![(Tile::Launcher, at(0))];
        for name in PINNED {
            if let Some(app) = APPS.iter().position(|a| a.program == name) {
                list.push((Tile::App(app), at(list.len())));
            }
        }
        list.push((Tile::Windows, at(list.len())));
        list.push((Tile::Notes, rect(s.right() - 47, s.y + 7, 44, 44)));
        list
    }

    /// The windows of an app, back to front.
    fn windows_of(&self, app: usize) -> Vec<usize> {
        (0..self.wins.len()).filter(|&i| self.wins[i].window.app == APPS[app].program).collect()
    }

    fn launcher_rect(&self) -> Rect {
        let h = 72 + APPS.len().div_ceil(COLUMNS) as i32 * 128 + 8;
        rect((self.w - 648) / 2, self.shelf().y - 12 - h, 648, h)
    }
    fn launcher_search(&self) -> Rect {
        let r = self.launcher_rect();
        rect(r.x + 16, r.y + 16, r.w - 32, 40)
    }
    fn launcher_tile(&self, i: usize) -> Rect {
        let r = self.launcher_rect();
        let (col, row) = ((i % COLUMNS) as i32, (i / COLUMNS) as i32);
        rect(r.x + 14 + col * 124, r.y + 68 + row * 128, 124, 122)
    }
    fn found(&self) -> Vec<usize> {
        let want = self.launcher.as_ref().map_or(String::new(), |l| l.search.to_ascii_lowercase());
        // Those whose name begins with it come first, then other names.
        let rank = |i: &usize| {
            let (title, about) = (APPS[*i].title.to_ascii_lowercase(), APPS[*i].about.to_ascii_lowercase());
            match title.find(&want) {
                Some(0) => 0,
                Some(_) => 1,
                None if about.contains(&want) => 2,
                None => 3,
            }
        };
        let mut all: Vec<usize> = (0..APPS.len()).filter(|i| rank(i) < 3).collect();
        all.sort_by_key(rank);
        all
    }

    fn question_rect(&self) -> Rect {
        rect((self.w - 460) / 2, (self.h - 176) * 2 / 5, 460, 176)
    }
    fn question_button(&self, i: usize) -> Rect {
        let r = self.question_rect();
        rect(r.right() - 20 - [112 + 10 + 116, 112][i], r.bottom() - 48, [116, 112][i], 30)
    }

    fn note_rect(&self, i: usize) -> Rect {
        rect(self.w - 372, 40 + i as i32 * 82, 360, 72)
    }
    fn history_rect(&self) -> Rect {
        let rows = self.history.len().clamp(1, 8) as i32;
        let h = 46 + rows * 42 + 10;
        let s = self.shelf();
        rect(s.right() - 360, s.y - 12 - h, 360, h)
    }
    /// Height of a row in the switcher, so that all of them fit.
    fn switcher_row(&self) -> i32 {
        ((self.work().h - 32) / self.wins.len().max(1) as i32).min(48)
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
        (self.focus == Focus::Window && self.question.is_none()).then(|| self.top()).flatten()
    }

    /// Carry out something that may move the focus, and tell the windows.
    fn refocus(&mut self, f: impl FnOnce(&mut Self)) {
        let before = self.focused().map(|i| self.wins[i].window.clone());
        f(self);
        let after = self.focused().map(|i| self.wins[i].window.clone());
        clip::hold(after.as_ref().map_or(0, |w| w.process()));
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
                self.damage_window(i);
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
            d.wins.push(win);
            d.focus = Focus::Window;
        });
        // Its place in the pile changed even if the focus did not.
        if let Some(i) = self.find(&w) {
            self.damage_window(i);
        }
    }

    fn damage_window(&mut self, i: usize) {
        self.damage.add(self.wins[i].rect.shaded());
        self.stale(Some(i));
    }

    /// Something that floats: it has a shadow.
    fn damage_panel(&mut self, r: Rect) {
        self.damage.add(r.shaded());
        self.redraw = true;
    }

    /// The nearest place to `r` that a window may have.
    fn reach(&self, mut r: Rect) -> Rect {
        let work = self.work();
        r.w = r.w.clamp(MIN.0, self.w);
        r.h = r.h.clamp(MIN.1, work.h);
        r.x = r.x.clamp(KEEP - r.w, self.w - KEEP);
        r.y = r.y.clamp(work.y, work.bottom() - TITLE);
        r
    }

    /// Give a window a new place, within reason, and tell it its size.
    fn place(&mut self, i: usize, r: Rect) {
        let r = self.reach(r);
        let old = self.wins[i].rect;
        self.damage_window(i);
        self.wins[i].rect = r;
        self.damage_window(i);
        if (old.w, old.h) != (r.w, r.h) {
            let b = self.wins[i].body();
            self.wins[i].window.send(event(event::SIZE, 0, 0, b.w, b.h));
        }
        log!("desktop: {} at {},{} {}x{}", self.wins[i].title, r.x, r.y, r.w, r.h);
    }

    /// Fill the work area, or part of it, or go back.
    fn snap(&mut self, i: usize, to: Option<Rect>) {
        let from = self.wins[i].rect;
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
        self.stretch(i, from);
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
        self.damage_window(i);
        self.send_off(i, Some(self.tile_of(i)));
        self.damage.add(self.dock());
        self.refocus(|d| d.wins[i].minimised = true);
    }

    /// The tile that stands for a window.
    fn tile_of(&self, i: usize) -> Rect {
        let app = &self.wins[i].window.app;
        let tiles = self.tiles();
        let own = tiles.iter().find(|(t, _)| matches!(t, Tile::App(a) if APPS[*a].program == app));
        own.or(tiles.iter().find(|(t, _)| *t == Tile::Windows)).map_or(Rect::default(), |t| t.1)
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
                blank: Some(time::micros()),
            };
            let b = win.body();
            window.send(event(event::SIZE, 0, 0, b.w, b.h));
            self.refocus(|d| {
                d.wins.push(win);
                // Not while the user is in the middle of typing here.
                if d.launcher.is_none() && !(d.focus == Focus::Bar && !d.intent.is_empty()) {
                    d.focus = Focus::Window;
                }
                d.damage.add(d.dock());
            });
        }
        let mut i = 0;
        while i < self.wins.len() {
            if self.wins[i].window.closed() {
                log!("desktop: closed {}", self.wins[i].title);
                let gone = self.wins[i].window.clone();
                if self.drag.as_ref().is_some_and(|d| Arc::ptr_eq(&d.window, &gone)) {
                    self.end_drag(false);
                }
                if self.switcher.is_some() {
                    self.damage_panel(self.switcher_rect());
                    self.switcher = None;
                }
                self.hover = None;
                self.damage_window(i);
                self.damage.add(self.dock());
                self.damage.add(rect(0, 0, self.w, BAR));
                if self.wins[i].there() {
                    self.send_off(i, None);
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
                    self.stale(Some(i));
                }
                self.wins[i].scene = scene;
                if self.wins[i].there() {
                    self.damage.add(self.wins[i].body());
                    self.stale(Some(i));
                }
            }
            let now = time::micros();
            let ready = |w: &Win| w.blank.is_some_and(|t| !w.scene.items.is_empty() || now >= t + PATIENCE_US);
            if ready(&self.wins[i]) {
                self.wins[i].blank = None;
                self.bring_in(i);
            }
            i += 1;
        }
    }

    /// When to look again at a window that has not drawn anything.
    fn next_blank(&self) -> u64 {
        self.wins.iter().filter_map(|w| w.blank).min().map_or(u64::MAX, |t| t + PATIENCE_US)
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
        let said = core::mem::take(&mut NOTICES.lock().waiting);
        for (program, line) in said {
            let app = APPS.iter().find(|a| a.program == program);
            log!("desktop: notice from {}", app.map_or(program.as_str(), |a| a.title));
            self.notify(app.map_or(Icon::Emblem, |a| a.icon), app.map_or(program, |a| String::from(a.title)), line);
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
            self.refocus(|d| d.question = Some(Question { what: About::Crash(app, arg, why), button: 0 }));
            self.damage.add(self.screen());
        }
    }

    fn answer(&mut self, button: usize) {
        let mut q = None;
        self.refocus(|d| q = d.question.take());
        self.damage.add(self.screen());
        self.hover = None;
        match q {
            Some(Question { what: About::Crash(app, arg, _), .. }) if button == 1 => self.start(app, arg, MAX_APPS),
            Some(Question { what: About::Leave(restart), .. }) if button == 1 => self.leave(restart),
            _ => {}
        }
    }

    /// Whatever the user has set differently since the last look.
    fn follow_settings(&mut self) {
        let now = settings::version();
        if core::mem::replace(&mut self.known, now) == now {
            return;
        }
        // The rest is looked up whenever it is needed.
        self.clock.clear();
        self.show_clock();
        self.damage.add(rect(0, 0, self.w, BAR));
        if self.themes.is_some() {
            self.themes = Some(theme::chosen());
            self.damage_panel(self.themes_rect());
        }
    }

    // --- notifications ------------------------------------------------------

    fn notify(&mut self, icon: Icon, title: String, line: String) {
        log!("desktop: note: {}: {}", title, line);
        if self.notes.len() == 3 && !settings::on(setting::QUIET) {
            self.notes.remove(0);
        }
        self.history.push_front((time::wall(), title.clone(), line.clone()));
        self.history.truncate(MAX_NOTES);
        self.unread += 1;
        self.damage.add(self.dock());
        if !settings::on(setting::QUIET) {
            self.notes.push(Note { icon, title, line, until: time::micros() + NOTE_US });
            self.damage_notes();
        }
    }

    fn damage_notes(&mut self) {
        for i in 0..3 {
            self.damage_panel(self.note_rect(i));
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
            });
            d.focus = Focus::Launcher;
        });
        log!("desktop: launcher open");
        let r = self.launcher_rect();
        self.damage_panel(r);
        self.unfold(Picture::Launcher, r);
    }

    fn close_launcher(&mut self) {
        if self.launcher.is_some() {
            self.hover = None;
            self.damage_panel(self.launcher_rect());
            if self.motion.is_some() {
                self.stop_motion();
            }
            self.launcher = None;
            self.refocus(|d| d.focus = Focus::Window);
        }
    }

    // --- keyboard -----------------------------------------------------------

    fn key(&mut self, key: Key, down: bool, mods: Mods) {
        self.mods = mods.shift as u32 * SHIFT + mods.ctrl as u32 * CTRL + mods.alt as u32 * ALT;
        if !down {
            self.held = self.held.filter(|&k| k != key);
            if key == Key::Alt && self.switcher.as_ref().is_some_and(|s| !s.stays) {
                self.choose_window();
            }
            return;
        }
        self.repeated = self.held == Some(key);
        self.held = Some(key);
        if self.question.is_some() {
            return self.key_question(key);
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
            self.damage_panel(self.switcher_rect());
            if key == Key::Escape {
                return;
            }
        }
        if self.menu.is_some() && self.key_menu(key) {
            return;
        }
        if self.themes.is_some() && self.key_themes(key) {
            return;
        }
        // What works everywhere.
        let top = self.top();
        match key {
            Key::Super => return self.toggle_bar(),
            Key::Char(' ') if mods.ctrl => return self.toggle_bar(),
            Key::Escape if mods.ctrl && mods.shift => return self.show_app("monitor"),
            Key::Delete if mods.ctrl && mods.alt => return self.toggle_menu(),
            Key::Escape if mods.ctrl => {
                return if self.launcher.is_some() { self.close_launcher() } else { self.open_launcher() }
            }
            Key::Tab if mods.alt => return self.switch(mods.shift),
            Key::Char('t' | 'T') if mods.alt => return self.toggle_themes(),
            Key::Char('m' | 'M') if mods.alt => return self.toggle_menu(),
            Key::Char('s' | 'S') if mods.alt => return self.show_app("settings"),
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
        self.damage_panel(self.panel_rect());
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
        self.damage_panel(self.switcher_rect());
    }

    /// Go to the window selected in the switcher.
    fn choose_window(&mut self) {
        self.damage_panel(self.switcher_rect());
        let Some(s) = self.switcher.take() else { return };
        if let Some(i) = self.wins.len().checked_sub(1 + s.selected) {
            self.raise(i);
        }
    }

    fn key_question(&mut self, key: Key) {
        let repeated = self.repeated;
        let Some(c) = &mut self.question else { return };
        match key {
            Key::Tab | Key::Left | Key::Right => {
                c.button = 1 - c.button;
                self.damage.add(self.question_rect());
            }
            Key::Enter | Key::Char(' ') if !repeated => {
                let b = c.button;
                self.answer(b);
            }
            Key::Escape => self.answer(0),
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
            Key::Up => l.selected = l.selected.checked_sub(COLUMNS).unwrap_or(l.selected),
            Key::Down if l.selected + COLUMNS < n => l.selected += COLUMNS,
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
        self.damage_panel(self.launcher_rect());
    }

    // --- moving and sizing --------------------------------------------------

    fn begin_drag(&mut self, i: usize, grab: Grab, start: Option<(i32, i32)>) {
        self.stop_motion();
        let win = &self.wins[i];
        self.drag = Some(Drag {
            window: win.window.clone(),
            grab,
            from: win.rect,
            start,
            now: win.rect,
            moved: start.is_none(),
            hint: None,
            frames: (0, 0, time::micros(), 0),
        });
        if grab == Grab::Move {
            self.draw_apart(Picture::Window(self.wins[i].window.clone()));
        }
        if start.is_none() {
            self.damage_window(i);
        }
    }

    fn drag_to(&mut self, to: Rect) {
        let to = self.reach(to);
        let (x, y) = (self.pointer.x, self.pointer.y);
        let Some(d) = &self.drag else { return };
        let hint = if d.grab != Grab::Move || d.start.is_none() {
            None
        } else if y <= BAR {
            Some(self.work())
        } else if x <= 0 || x >= self.w - 1 {
            Some(self.half(x > 0))
        } else {
            None
        };
        let Some(i) = self.find(&d.window) else { return };
        if d.now == to && d.moved && d.hint == hint {
            return;
        }
        self.damage.add(self.wins[i].rect.shaded());
        self.wins[i].rect = to;
        self.damage.add(to.shaded());
        let Some(d) = &mut self.drag else { return };
        d.moved = true;
        d.now = to;
        let (old, live) = (core::mem::replace(&mut d.hint, hint), d.grab != Grab::Move);
        for h in [old, hint].into_iter().flatten().filter(|_| old != hint) {
            self.damage.add(h);
        }
        if live {
            // The program follows as fast as it can.
            let b = self.wins[i].body();
            self.wins[i].window.send(event(event::SIZE, 0, 0, b.w, b.h));
        }
    }

    fn end_drag(&mut self, accept: bool) {
        let Some(d) = self.drag.take() else { return };
        if let Some(h) = d.hint {
            self.damage.add(h);
        }
        let Some(i) = self.find(&d.window) else { return };
        self.damage_window(i);
        if !d.moved {
            return;
        }
        let (n, slowest, since, sum) = d.frames;
        if n > 1 {
            log!("desktop: dragged for {} ms, {} frames of {} us, slowest {}", (time::micros() - since) / 1000, n, sum / n, slowest);
        }
        // `place` and `snap` start from where it was.
        self.wins[i].rect = d.from;
        if !accept {
            let b = self.wins[i].body();
            self.wins[i].window.send(event(event::SIZE, 0, 0, b.w, b.h));
            return self.damage_window(i);
        }
        if let Some(to) = d.hint {
            self.snap(i, Some(to));
            // It is where it was let go, not where it was picked up.
            return self.stretch(i, d.now);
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
        // In 1/256. Whatever is less than a pixel is kept for the next time.
        const SPEEDS: [i32; 9] = [80, 112, 150, 200, 256, 330, 420, 530, 660];
        let speed = SPEEDS[(settings::get(setting::POINTER) - 1).clamp(0, 8) as usize];
        let (ax, ay) = (dx as i32 * speed + self.rest.0, dy as i32 * speed + self.rest.1);
        self.rest = (ax & 255, ay & 255);
        self.pointer.x = (self.pointer.x + (ax >> 8)).clamp(0, self.w - 1);
        self.pointer.y = (self.pointer.y + (ay >> 8)).clamp(0, self.h - 1);
        let wheel = if settings::on(setting::SCROLL) { wheel.saturating_neg() } else { wheel };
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

        self.point_menu(x, y);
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
            let double = now - t < settings::get(setting::DOUBLE) as u64 * 1000 && (x - cx).abs() < 4 && (y - cy).abs() < 4;
            self.click = (if double { 0 } else { now }, x, y);
            return self.press(x, y, double);
        }
        if wheel != 0 && self.question.is_none() && self.panel_rect().has(x, y) {
            return self.wheel_plan(wheel as i32);
        }
        if let Some(i) = self.window_at(x, y).filter(|_| self.question.is_none()) {
            let b = self.wins[i].body();
            if b.has(x, y) {
                let w = self.wins[i].window.clone();
                if new != 0 {
                    self.pressed = Some(w.clone());
                    w.send(event(event::PRESS, new as u32, self.mods, x - b.x, y - b.y));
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
            || self.themes_rect().has(x, y)
            || self.menu_rect().has(x, y)
            || (0..self.notes.len()).any(|i| self.note_rect(i).has(x, y));
        if over {
            return None;
        }
        self.wins.iter().rposition(|w| w.there() && w.rect.has(x, y))
    }

    /// Which edges of a window the pointer could grab.
    fn edges_at(&self, i: usize, x: i32, y: i32) -> Option<[bool; 4]> {
        let r = self.wins[i].rect;
        let e = [x < r.x + GRAB, y < r.y + 3, x >= r.right() - GRAB, y >= r.bottom() - GRAB];
        // The controls reach into the corner, and win.
        (e.contains(&true) && !(0..3).any(|c| self.wins[i].control(c).has(x, y))).then_some(e)
    }

    fn on(&self, x: i32, y: i32) -> Option<Hover> {
        if self.question.is_some() {
            return (0..2).find(|&i| self.question_button(i).has(x, y)).map(Hover::Button);
        }
        let covered = self.switcher.is_some()
            || self.show_history && self.history_rect().has(x, y)
            || self.themes_rect().has(x, y)
            || self.menu_rect().has(x, y)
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
            Some(Hover::Control(i, _)) if i < self.wins.len() => {
                let w = &self.wins[i];
                w.control(0).or(&w.control(2))
            }
            Some(Hover::Tile(_)) => rect(0, self.h - DOCK - 40, self.w, DOCK + 40),
            Some(Hover::App(i)) => self.launcher_tile(i),
            Some(Hover::Button(_)) => self.question_rect(),
            Some(Hover::Plan(_)) => self.panel_rect(),
            _ => return,
        };
        self.damage.add(r);
    }

    fn press(&mut self, x: i32, y: i32, double: bool) {
        if self.question.is_some() {
            if let Some(i) = (0..2).find(|&i| self.question_button(i).has(x, y)) {
                self.answer(i);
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
            return self.damage_panel(r);
        }
        // From here on in the order things are painted, the topmost first: a
        // press must never reach what is hidden.
        if let Some(i) = (0..self.notes.len()).find(|&i| self.note_rect(i).has(x, y)) {
            self.notes.remove(i);
            return self.damage_notes();
        }
        if self.press_menu(x, y) || self.press_themes(x, y) {
            return;
        }
        if self.clock_rect().has(x, y) {
            return self.show_app("clock");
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
                0 => self.ask_close(i),
                1 => self.minimise(i),
                _ => self.maximise(i),
            }
            return;
        }
        if let Some(e) = self.edges_at(i, x, y) {
            return self.begin_drag(i, Grab::Size(e), Some((x, y)));
        }
        let b = self.wins[i].body();
        if b.has(x, y) {
            let w = self.wins[i].window.clone();
            w.send(event(event::PRESS, 1, double as u32 * DOUBLE + self.mods, x - b.x, y - b.y));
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
            Tile::App(app) => {
                self.close_launcher();
                let own = self.windows_of(app);
                match (own.first(), own.last()) {
                    // Its only window is in front already.
                    (Some(_), Some(&i)) if own.len() == 1 && self.top() == Some(i) => self.minimise(i),
                    // Through all of them in turn, the one longest unseen first.
                    (Some(&first), Some(&i)) if self.top() == Some(i) => self.raise(first),
                    (_, Some(&i)) => self.raise(i),
                    // Not twice while the first is still on its way.
                    _ if self.running.iter().any(|(a, ..)| *a == app) => {}
                    _ => self.start(app, Vec::new(), MAX_APPS),
                }
            }
            Tile::Windows => {
                self.close_launcher();
                if !self.wins.is_empty() {
                    self.switcher = Some(Switcher { selected: 0, stays: true });
                    self.damage_panel(self.switcher_rect());
                }
            }
            Tile::Notes => self.toggle_history(),
        }
    }

    fn toggle_history(&mut self) {
        self.damage_panel(self.history_rect());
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
            None if self.question.is_some() => None,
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
            let (heap, mapped) = crate::mem::heap::stats();
            log!(
                "soak: free {} heap {} mapped {} processes {} windows {} files {}",
                crate::mem::free_or_pooled(), heap, mapped, process::list().len() - 1, self.wins.len(), files::count(),
            );
        }
        self.show_clock();
    }

    fn show_clock(&mut self) {
        let now = time::wall();
        let (_, m, d, h, min, s) = vos_abi::calendar(now);
        let (hour, half) = match (settings::on(setting::CLOCK), h) {
            (true, _) => (format!("{h:02}"), ""),
            (false, 0..12) => (format!("{}", (h + 11) % 12 + 1), " AM"),
            (false, _) => (format!("{}", (h + 11) % 12 + 1), " PM"),
        };
        let seconds = if settings::on(setting::SECONDS) { format!(":{s:02}") } else { String::new() };
        let day = &vos_abi::DAYS[vos_abi::weekday(now)][..3];
        let clock = format!("{day} {d} {}  {hour}:{min:02}{seconds}{half}", &vos_abi::MONTHS[m as usize - 1][..3]);
        if clock != self.clock {
            self.damage.add(self.clock_rect());
            self.clock = clock;
            self.damage.add(self.clock_rect());
        }
    }

    /// The time in the menu bar. As wide as if every digit were a 0, so that nothing
    /// beside it moves.
    fn clock_rect(&self) -> Rect {
        let widest: Vec<u8> = self.clock.bytes().map(|b| if b.is_ascii_digit() { b'0' } else { b }).collect();
        let w = width(BODY, &widest) + 12;
        rect(self.w - 44 - w, 0, w, BAR)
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
        if self.paint_gone(p) {
            return;
        }
        // Start from the front window that hides everything behind it.
        let hides = |w: &Win| {
            let r = w.rect;
            w.there() && self.is_still(w) && rect(r.x, r.y + ROUND, r.w, r.h - 2 * ROUND).covers(&p.clip)
        };
        let first = self.wins.iter().rposition(hides);
        if first.is_none() {
            p.ground();
        }
        let top = self.top();
        for (i, w) in self.wins.iter().enumerate().skip(first.unwrap_or(0)).filter(|(_, w)| w.there()) {
            let focused = top == Some(i) && self.focused().is_some();
            if !self.paint_moving(p, w, focused) && !w.rect.shaded().and(&p.clip).is_empty() {
                self.paint_window(p, w, w.rect, focused);
            }
        }
        self.paint_leaving(p);
        self.paint_status(p);
        self.paint_dock(p);
        self.paint_bar(p);
        if self.has_plan() && !self.paint_unfolding(p, false) {
            self.paint_plan(p);
        }
        if let Some(l) = &self.launcher {
            if !self.paint_unfolding(p, true) {
                self.paint_launcher(p, l);
            }
        }
        if self.show_history {
            self.paint_history(p);
        }
        self.paint_themes(p);
        self.paint_menu(p);
        for (i, n) in self.notes.iter().enumerate() {
            self.paint_note(p, n, self.note_rect(i));
        }
        if let Some(s) = &self.switcher {
            self.paint_switcher(p, s);
        }
        if let Some(q) = &self.question {
            p.dim(self.screen());
            self.paint_dialog(p, q);
        }
    }

    /// Something that floats above the windows.
    fn panel(&self, p: &Painter, r: Rect) {
        if p.apart {
            p.fill(r, COAL); // its corners and shadow come when it is put in place
        } else {
            p.shadow(r, PANEL, 150);
            p.round(r, PANEL, COAL);
        }
        p.ring(r, PANEL, 1, SIGNAL, 40);
        if !p.apart {
            lit_edge(p, r, PANEL, 256);
        }
    }

    /// Dark glass that floats at the bottom of the screen.
    fn pod(&self, p: &Painter, r: Rect) {
        p.shadow(r, POD, 130);
        p.glass(r, POD, VOID, 190);
        p.ring(r, POD, 1, SIGNAL, 46);
        lit_edge(p, r, POD, 256);
    }

    fn icon(&self, p: &Painter, icon: Icon, size: i32, x: i32, y: i32) {
        p.sprite(&sprite::get(icon, size as usize), x, y);
    }

    fn mark(&self, p: &Painter, mark: Mark, cx: i32, cy: i32, c: u8) {
        let m = marks::get(mark);
        p.mask(&m, cx - m.w as i32 / 2, cy - m.h as i32 / 2, c);
    }

    /// Draw a window at `r`, which is usually its own place.
    fn paint_window(&self, p: &Painter, w: &Win, r: Rect, focused: bool) {
        let corners: Option<Corners> = (!p.apart).then(|| {
            p.shadow(r, ROUND, if focused { 170 } else { 100 });
            p.under_corners(r)
        });
        let title = rect(r.x, r.y, r.w, TITLE);
        p.fill(title, if focused { SLATE } else { COAL });
        p.fill(rect(r.x, r.y + TITLE, r.w, r.h - TITLE), COAL);
        p.fill(rect(r.x, r.y + TITLE - 1, r.w, 1), VOID);
        let here = self.wins.iter().position(|x| Arc::ptr_eq(&x.window, &w.window));
        // Pointing at any of the three says what each of them does.
        let on = match (&self.hover, here) {
            (Some(Hover::Control(a, c)), Some(b)) if *a == b => Some(*c),
            _ => None,
        };
        let maximised = w.rect == self.work();
        let marks = [Mark::Close, Mark::Minimise, if maximised { Mark::Restore } else { Mark::Maximise }];
        for (i, m) in marks.into_iter().enumerate() {
            let cell = w.control(i as i32);
            let (cx, cy) = (cell.x - w.rect.x + r.x + 10, cell.y - w.rect.y + r.y + TITLE / 2);
            let c = match (on, focused) {
                (Some(o), _) if o == i as i32 => ACCENT,
                (Some(_), _) => FOG,
                (None, true) => [ACCENT, FOG, FOG][i],
                (None, false) => STEEL,
            };
            let disc = rect(cx - 6, cy - 6, 12, 12);
            if on.is_none() {
                p.ring(disc, 6, 1, c, 256);
                if i == 0 && focused {
                    p.round(rect(cx - 2, cy - 2, 4, 4), 2, ACCENT);
                }
            } else {
                p.round(disc, 6, c);
                self.mark(p, m, cx, cy, VOID);
            }
        }
        // In the middle, or as far to the right as the controls push it.
        let left = 78;
        let wide = width(STRONG, w.title.as_bytes()).min(r.w - left - 12);
        let at = ((r.w - wide) / 2).max(left);
        p.label(STRONG, w.title.as_bytes(), rect(r.x + at, r.y, r.w - at - 12, TITLE), LEFT, if focused { ICE } else { FOG });
        self.paint_scene(p, &w.scene, rect(r.x + 1, r.y + TITLE, r.w - 2, r.h - TITLE - 1));
        if let Some(under) = corners {
            p.cut_corners(r, ROUND, &under);
        }
        p.ring(r, ROUND, 1, SIGNAL, if focused { 58 } else { 28 });
        if !p.apart && focused {
            lit_edge(p, r, ROUND, 256);
        }
    }

    fn paint_scene(&self, p: &Painter, s: &Scene, body: Rect) {
        let p = p.within(&body);
        if p.clip.is_empty() {
            return;
        }
        for i in &s.items {
            let r = rect(body.x + i.x as i32, body.y + i.y as i32, i.w as i32, i.h as i32);
            match i.kind {
                kind::FILL if i.flags > 0 => p.sample(r, i.flags as usize - 1, i.colour),
                kind::FILL if i.style == 0 => p.fill(r, i.colour),
                kind::FILL => p.round(r, i.style as i32, i.colour),
                kind::FRAME => p.ring(r, i.flags as i32, i.style as i32, i.colour, 256),
                kind::TEXT => {
                    let text = &s.text[i.start as usize..(i.start + i.len) as usize];
                    p.label(i.style, text, r, i.flags, i.colour);
                }
                kind::ICON => {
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
        p.glass(r, 0, VOID, 130);
        p.glint(rect(0, BAR - 1, self.w, 1), 60);
        let line = |x, w| rect(x, 0, w, BAR);
        p.emblem(16, BAR / 2, if self.menu.is_some() { ACCENT } else { SIGNAL });
        let app = match self.top() {
            _ if self.is_leaving() => "Closing everything",
            Some(i) => self.wins[i].title.split(" - ").next().unwrap_or("").trim_start_matches('*'),
            None => "VOS",
        };
        p.label(STRONG, app.as_bytes(), line(54, 400), LEFT, SIGNAL);
        let clock = self.clock_rect();
        p.label(BODY, self.clock.as_bytes(), rect(clock.x, 0, clock.w - 6, BAR), RIGHT, SIGNAL);
        // The way to the themes: half light, half accent.
        let s = self.themes_button();
        let disc = rect(s.x + 8, s.y + 7, 14, 14);
        p.round(disc, 7, ICE);
        p.within(&rect(disc.x + 7, disc.y, 7, 14)).round(disc, 7, ACCENT);
        if self.themes.is_some() {
            p.halo(disc, 7, 4, 200);
        }
        let ai = self.ai_status();
        let right = clock.x - 14;
        p.label(BODY, ai.as_bytes(), line(right - 260, 260), RIGHT, FOG);
        if bridge::present() && settings::on(setting::MODEL) {
            // What is asked may leave this machine.
            let x = right - width(BODY, ai.as_bytes()).min(260) - 16;
            p.fill(rect(x, 10, 8, 8), ACCENT);
        }
    }

    fn paint_dock(&self, p: &Painter) {
        let s = self.shelf();
        for r in self.pods() {
            self.pod(p, r);
        }
        for (i, (tile, r)) in self.tiles().into_iter().enumerate() {
            let hover = self.hover == Some(Hover::Tile(i));
            let ringed = self.focus == Focus::Dock(i);
            let (icon, name) = match tile {
                Tile::Launcher => (Icon::Apps, "Apps"),
                Tile::App(a) => (APPS[a].icon, APPS[a].title),
                Tile::Windows => (Icon::Windows, "Open windows"),
                Tile::Notes => (Icon::Bell, "Notifications"),
            };
            // Not beside what it has opened.
            let shown = tile == Tile::Notes && self.show_history || tile == Tile::Launcher && self.launcher.is_some();
            if (hover || ringed) && !shown {
                let w = width(BODY, name.as_bytes()) + 24;
                let x = (r.x + 22 - w / 2).clamp(4, self.w - w - 4);
                let tip = rect(x, s.y - 34, w, 28);
                p.shadow(tip, 14, 90);
                p.glass(tip, 14, VOID, 220);
                p.ring(tip, 14, 1, SIGNAL, 60);
                p.label(BODY, name.as_bytes(), tip, CENTRE, SIGNAL);
            }
            if r.inset(-6).and(&p.clip).is_empty() {
                continue;
            }
            if hover || shown {
                p.glow(r.x + 22, r.y + 22, 22, 70);
            }
            self.icon(p, icon, 44, r.x, r.y);
            let open = match tile {
                Tile::App(a) => !self.windows_of(a).is_empty(),
                Tile::Windows => !self.wins.is_empty(),
                _ => false,
            };
            if open {
                // A light under it, wider for the one in front.
                let front = matches!(tile, Tile::App(a) if self.top().is_some_and(|t| self.wins[t].window.app == APPS[a].program));
                let n = if front { 26 } else { 12 };
                p.glint(rect(r.x + 22 - n / 2, r.bottom() - 2, n, 2), 256);
            }
            if tile == Tile::Notes && self.unread > 0 {
                let badge = rect(r.right() - 17, r.y - 1, 18, 18);
                p.round(badge, 9, ACCENT);
                p.label(LABEL, format!("{}", self.unread.min(9)).as_bytes(), badge, CENTRE, VOID);
            }
            if ringed {
                p.ring(r.inset(1), 21, 2, ACCENT, 256);
            }
        }
    }

    fn paint_launcher(&self, p: &Painter, l: &Launcher) {
        let r = self.launcher_rect();
        if r.shaded().and(&p.clip).is_empty() {
            return;
        }
        self.panel(p, r);
        let s = self.launcher_search();
        p.round(s, 20, VOID);
        p.ring(s, 20, 1, SIGNAL, 70);
        let line = rect(s.x + 20, s.y, s.w - 40, s.h);
        if l.search.is_empty() {
            p.label(INPUT, b"Search apps", line, LEFT, FOG);
        } else {
            p.label(INPUT, l.search.as_bytes(), line, LEFT, ICE);
        }
        if self.caret {
            p.fill(rect(line.x - 2 + width(INPUT, l.search.as_bytes()).min(line.w), s.y + 11, 2, 18), ACCENT);
        }
        let found = self.found();
        if found.is_empty() {
            p.label(BODY, b"No app matches", rect(r.x, r.y + 100, r.w, 28), CENTRE, FOG);
        }
        for (i, &app) in found.iter().enumerate() {
            let a = &APPS[app];
            let t = self.launcher_tile(i);
            if i == l.selected {
                p.round(t.inset(3), 12, SLATE);
                p.ring(t.inset(3), 12, 1, ACCENT, 150);
                p.glow(t.x + 62, t.y + 48, 56, 50);
            } else if self.hover == Some(Hover::App(i)) {
                p.round(t.inset(3), 12, SLATE);
            }
            self.icon(p, a.icon, 64, t.x + 30, t.y + 16);
            p.label(BODY, a.title.as_bytes(), rect(t.x + 4, t.y + 86, t.w - 8, 24), CENTRE, ICE);
        }
    }

    fn paint_note(&self, p: &Painter, n: &Note, r: Rect) {
        if r.shaded().and(&p.clip).is_empty() {
            return;
        }
        self.panel(p, r);
        self.icon(p, n.icon, 44, r.x + 14, r.y + 14);
        let w = r.w - 86;
        p.label(STRONG, n.title.as_bytes(), rect(r.x + 70, r.y + 14, w, 22), LEFT, SIGNAL);
        p.label(BODY, n.line.as_bytes(), rect(r.x + 70, r.y + 35, w, 22), LEFT, ICE);
    }

    fn paint_history(&self, p: &Painter) {
        let r = self.history_rect();
        if r.shaded().and(&p.clip).is_empty() {
            return;
        }
        self.panel(p, r);
        p.label(STRONG, b"Notifications", rect(r.x + 18, r.y + 2, 200, 42), LEFT, SIGNAL);
        if self.history.is_empty() {
            p.label(BODY, b"Nothing yet", rect(r.x + 18, r.y + 46, 300, 36), LEFT, FOG);
        }
        for (i, (when, title, line)) in self.history.iter().take(8).enumerate() {
            let y = r.y + 46 + i as i32 * 42;
            p.fill(rect(r.x + 18, y - 3, r.w - 36, 1), IRON);
            let m = when / 60;
            let when = format!("{:02}:{:02}", m / 60 % 24, m % 60);
            p.label(BODY, title.as_bytes(), rect(r.x + 18, y, r.w - 94, 20), LEFT, ICE);
            p.label(LABEL, when.as_bytes(), rect(r.right() - 78, y, 60, 20), RIGHT, FOG);
            p.label(LABEL, line.as_bytes(), rect(r.x + 18, y + 18, r.w - 36, 18), LEFT, FOG);
        }
    }

    fn paint_switcher(&self, p: &Painter, s: &Switcher) {
        let r = self.switcher_rect();
        if r.shaded().and(&p.clip).is_empty() {
            return;
        }
        self.panel(p, r);
        for (i, w) in self.wins.iter().rev().enumerate() {
            let h = self.switcher_row();
            let row = rect(r.x + 8, r.y + 8 + i as i32 * h, r.w - 16, h);
            if i == s.selected {
                p.round(row, 9, STEEL);
            }
            if h >= 36 {
                self.icon(p, w.icon, 32, row.x + 10, row.y + (h - 32) / 2);
            }
            let c = if i == s.selected { SIGNAL } else { ICE };
            p.label(BODY, w.title.as_bytes(), rect(row.x + 56, row.y, row.w - 68, h), LEFT, c);
        }
    }

    /// The one that Enter means is light.
    fn button(&self, p: &Painter, r: Rect, text: &str, focused: bool, hover: bool) {
        let (body, c) = match (focused, hover) {
            (true, true) => (SIGNAL, VOID),
            (true, false) => (ACCENT, VOID),
            (false, true) => (STEEL, SIGNAL),
            (false, false) => (IRON, ICE),
        };
        p.round(r, 7, body);
        if !focused {
            p.ring(r, 7, 1, SIGNAL, 40);
        }
        p.label(if focused { STRONG } else { BODY }, text.as_bytes(), r, CENTRE, c);
    }

    fn paint_dialog(&self, p: &Painter, q: &Question) {
        let r = self.question_rect();
        if r.shaded().and(&p.clip).is_empty() {
            return;
        }
        self.panel(p, r);
        let (icon, title, first, second) = match &q.what {
            About::Crash(app, _, why) => {
                (Icon::Warning, format!("{} stopped working", APPS[*app].title), "Your other windows are fine.", why.as_str())
            }
            About::Leave(restart) => (
                Icon::Emblem,
                String::from(if *restart { "Restart VOS?" } else { "Shut VOS down?" }),
                "Every window is closed first.",
                "You are asked about work that is not saved.",
            ),
        };
        self.icon(p, icon, 64, r.x + 20, r.y + 20);
        let line = |y, h| rect(r.x + 100, r.y + y, r.w - 120, h);
        p.label(INPUT, title.as_bytes(), line(20, 24), LEFT, SIGNAL);
        p.label(BODY, first.as_bytes(), line(48, 20), LEFT, ICE);
        p.label(LABEL, second.as_bytes(), line(72, 18), LEFT, FOG);
        for (i, text) in q.buttons().into_iter().enumerate() {
            self.button(p, self.question_button(i), text, q.button == i, self.hover == Some(Hover::Button(i)));
        }
    }
}

/// The light from above catches the upper edge of whatever is made of glass.
fn lit_edge(p: &Painter, r: Rect, radius: i32, a: u32) {
    let n = (r.w / 8).max(radius * 3 / 4);
    p.glint(rect(r.x + n, r.y, r.w - 2 * n, 1), 170 * a >> 8);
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
