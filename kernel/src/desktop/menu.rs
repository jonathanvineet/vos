//! The system menu behind the emblem, and leaving: every window is asked to close
//! first, so that nothing unsaved is lost.

use super::*;
use crate::power;

const ROW: i32 = 32;

#[derive(Clone, Copy, PartialEq)]
enum Do {
    Open(&'static str),
    Themes,
    Leave(bool),
}

/// Name, keys, what it does, and whether a line goes above it.
const ITEMS: [(&str, &str, Do, bool); 6] = [
    ("About VOS", "", Do::Open("about"), false),
    ("Settings", "Alt+S", Do::Open("settings"), true),
    ("Themes", "Alt+T", Do::Themes, false),
    ("Task manager", "Ctrl+Shift+Esc", Do::Open("monitor"), false),
    ("Restart", "", Do::Leave(true), true),
    ("Shut down", "", Do::Leave(false), false),
];

/// How long windows get to close. Whoever is asked about unsaved work needs time.
const LEAVING_US: u64 = 60_000_000;

/// The machine is on its way off, or to a new start.
pub(super) struct Leaving {
    restart: bool,
    until: u64,
    /// Nothing is left to wait for.
    gone: bool,
}

impl Desk {
    fn menu_button(&self) -> Rect {
        rect(8, 0, 40, BAR)
    }

    /// Where the menu is, or nothing.
    pub(super) fn menu_rect(&self) -> Rect {
        if self.menu.is_none() {
            return Rect::default();
        }
        rect(12, BAR + 8, 272, 16 + ITEMS.len() as i32 * ROW + 2 * 9)
    }

    fn menu_row(&self, i: usize) -> Rect {
        let r = self.menu_rect();
        let lines = ITEMS[..=i].iter().filter(|m| m.3).count() as i32;
        rect(r.x + 8, r.y + 8 + i as i32 * ROW + lines * 9, r.w - 16, ROW)
    }

    pub(super) fn toggle_menu(&mut self) {
        self.close_launcher();
        self.damage_panel(self.menu_rect());
        self.menu = if self.menu.is_some() { None } else { Some(0) };
        self.damage_panel(self.menu_rect());
        self.damage.add(rect(0, 0, self.w, BAR));
        if self.menu.is_some() {
            log!("desktop: menu open");
        }
    }

    fn choose_item(&mut self, i: usize) {
        self.toggle_menu();
        match ITEMS[i].2 {
            Do::Open(app) => self.show_app(app),
            Do::Themes => self.toggle_themes(),
            Do::Leave(restart) => self.ask_leave(restart),
        }
    }

    /// Bring an app's window forward, or open it.
    pub(super) fn show_app(&mut self, program: &str) {
        let Some(app) = APPS.iter().position(|a| a.program == program) else { return };
        self.close_launcher();
        match self.windows_of(app).last() {
            Some(&i) => self.raise(i),
            // Not twice while the first is still on its way.
            None if self.running.iter().any(|(a, ..)| *a == app) => {}
            None => self.start(app, Vec::new(), MAX_APPS),
        }
    }

    /// A key while the menu shows. False if it is not for the menu.
    pub(super) fn key_menu(&mut self, key: Key) -> bool {
        let (Some(i), n) = (self.menu, ITEMS.len()) else { return false };
        match key {
            Key::Up => self.menu = Some((i + n - 1) % n),
            Key::Down | Key::Tab => self.menu = Some((i + 1) % n),
            Key::Enter | Key::Char(' ') if !self.repeated => {
                self.choose_item(i);
                return true;
            }
            Key::Shift | Key::Ctrl | Key::Alt | Key::Super | Key::CapsLock => return false,
            Key::Enter | Key::Char(' ') => {}
            _ => {
                self.toggle_menu();
                // Alt+M has closed it, which is all it should do.
                return matches!(key, Key::Escape | Key::Char('m' | 'M'));
            }
        }
        self.damage_panel(self.menu_rect());
        true
    }

    /// Whether a press was for the menu or its button.
    pub(super) fn press_menu(&mut self, x: i32, y: i32) -> bool {
        if self.menu_rect().has(x, y) {
            if let Some(i) = (0..ITEMS.len()).find(|&i| self.menu_row(i).has(x, y)) {
                self.choose_item(i);
            }
            return true;
        }
        let button = self.menu_button().has(x, y);
        if button || self.menu.is_some() {
            self.toggle_menu();
        }
        button
    }

    /// The pointer goes over the menu: what is under it is what Enter means.
    pub(super) fn point_menu(&mut self, x: i32, y: i32) {
        if self.menu.is_none() {
            return;
        }
        if let Some(i) = (0..ITEMS.len()).find(|&i| self.menu_row(i).has(x, y)) {
            if self.menu != Some(i) {
                self.menu = Some(i);
                self.damage_panel(self.menu_rect());
            }
        }
    }

    pub(super) fn paint_menu(&self, p: &Painter) {
        let r = self.menu_rect();
        if r.is_empty() || r.shaded().and(&p.clip).is_empty() {
            return;
        }
        self.panel(p, r);
        for (i, (name, keys, _, line)) in ITEMS.iter().enumerate() {
            let row = self.menu_row(i);
            if *line {
                p.fill(rect(row.x + 10, row.y - 5, row.w - 20, 1), IRON);
            }
            let on = self.menu == Some(i);
            if on {
                p.round(row, 8, STEEL);
            }
            let text = rect(row.x + 14, row.y, row.w - 28, ROW);
            p.label(BODY, name.as_bytes(), text, LEFT, if on { SIGNAL } else { ICE });
            p.label(LABEL, keys.as_bytes(), text, RIGHT, if on { ICE } else { FOG });
        }
    }

    // --- leaving ------------------------------------------------------------

    fn ask_leave(&mut self, restart: bool) {
        if self.leaving.is_none() {
            self.refocus(|d| d.question = Some(Question { what: About::Leave(restart), button: 0 }));
            self.damage.add(self.screen());
        }
    }

    /// Close everything, and then leave.
    pub(super) fn leave(&mut self, restart: bool) {
        if self.leaving.is_some() {
            return;
        }
        log!("desktop: leaving, {} windows to close", self.wins.len());
        self.close_launcher();
        self.end_drag(false);
        self.leaving = Some(Leaving { restart, until: time::micros() + LEAVING_US, gone: false });
        for i in 0..self.wins.len() {
            self.ask_close(i);
        }
        self.damage.add(rect(0, 0, self.w, BAR));
    }

    /// Say why the machine is still on.
    fn stay(&mut self, why: String) {
        self.leaving = None;
        self.damage.add(self.screen());
        self.notify(Icon::Warning, String::from("VOS is still on"), why);
    }

    pub(super) fn follow_leaving(&mut self) {
        if let Some(restart) = LEAVE.lock().take() {
            self.leave(restart);
        }
        let stayed = STAYED.lock().take();
        if let Some(saved) = stayed {
            let why = match &self.leaving {
                _ if !saved => "The disk did not take your last changes. Ask again to leave anyway.",
                Some(Leaving { restart: true, .. }) => "This computer did not start again by itself.",
                _ => "Everything is saved. You can switch the computer off.",
            };
            self.stay(String::from(why));
        }
        let now = time::micros();
        let Some(l) = &mut self.leaving else { return };
        if l.gone {
            return;
        }
        if self.wins.is_empty() && self.motion.is_none() {
            l.gone = true;
            power::leave(l.restart);
            return self.damage.add(self.screen());
        }
        if now >= l.until {
            let title = self.wins.last().map_or(String::new(), |w| w.title.clone());
            return self.stay(format!("{title} is still open."));
        }
        // Whoever does not even listen is ended.
        for i in 0..self.wins.len() {
            if self.wins[i].window.deaf() {
                self.ask_close(i);
            }
        }
    }

    /// The last thing there is to see.
    pub(super) fn paint_gone(&self, p: &Painter) -> bool {
        let Some(Leaving { restart, gone: true, .. }) = self.leaving else { return false };
        p.fill(self.screen(), VOID);
        p.emblem(self.w / 2 - 12, self.h / 2 - 30, SIGNAL);
        let text: &[u8] = if restart { b"Starting again" } else { b"Everything is saved" };
        p.label(BODY, text, rect(0, self.h / 2, self.w, 24), CENTRE, FOG);
        true
    }

    pub(super) fn is_leaving(&self) -> bool {
        self.leaving.is_some()
    }
}
