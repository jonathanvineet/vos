//! The list of themes. Choosing one shows it at once, everywhere; `theme` does that
//! without anything being drawn again.

use super::*;
use crate::theme::THEMES;

const ROW: i32 = 46;

impl Desk {
    /// At the right end of the menu bar.
    pub(super) fn themes_button(&self) -> Rect {
        rect(self.w - 38, 0, 30, BAR)
    }

    /// Where the list is, or nothing.
    pub(super) fn themes_rect(&self) -> Rect {
        if self.themes.is_none() {
            return Rect::default();
        }
        rect(self.w - 332, BAR + 8, 320, 48 + THEMES.len() as i32 * ROW)
    }

    fn themes_row(&self, i: usize) -> Rect {
        let r = self.themes_rect();
        rect(r.x + 8, r.y + 40 + i as i32 * ROW, r.w - 16, ROW)
    }

    pub(super) fn toggle_themes(&mut self) {
        self.damage_panel(self.themes_rect());
        self.themes = if self.themes.is_some() { None } else { Some(theme::chosen()) };
        self.damage_panel(self.themes_rect());
        self.damage.add(rect(0, 0, self.w, BAR));
        if self.themes.is_none() {
            theme::keep();
        }
    }

    fn choose_theme(&mut self, i: usize) {
        theme::choose(i);
        self.themes = Some(i);
        self.damage_panel(self.themes_rect());
        log!("desktop: theme {}", THEMES[i].name);
    }

    /// A key while the list shows. False if it is not for the list.
    pub(super) fn key_themes(&mut self, key: Key) -> bool {
        let (Some(i), n) = (self.themes, THEMES.len()) else { return false };
        match key {
            Key::Up => self.choose_theme((i + n - 1) % n),
            Key::Down | Key::Tab => self.choose_theme((i + 1) % n),
            Key::Enter | Key::Escape => self.toggle_themes(),
            Key::Shift | Key::Ctrl | Key::Alt | Key::Super | Key::CapsLock => return false,
            _ => {
                self.toggle_themes();
                // Alt+T has closed it, which is all it should do.
                return matches!(key, Key::Char('t' | 'T'));
            }
        }
        true
    }

    /// Whether a press was for the list or its button.
    pub(super) fn press_themes(&mut self, x: i32, y: i32) -> bool {
        if self.themes_rect().has(x, y) {
            if let Some(i) = (0..THEMES.len()).find(|&i| self.themes_row(i).has(x, y)) {
                self.choose_theme(i);
            }
            return true;
        }
        let button = self.themes_button().has(x, y);
        if button || self.themes.is_some() {
            self.toggle_themes();
        }
        button
    }

    pub(super) fn paint_themes(&self, p: &Painter) {
        let r = self.themes_rect();
        if r.is_empty() || r.shaded().and(&p.clip).is_empty() {
            return;
        }
        self.panel(p, r);
        p.label(STRONG, b"Themes", rect(r.x + 20, r.y + 2, 200, 38), LEFT, SIGNAL);
        for (i, t) in THEMES.iter().enumerate() {
            let row = self.themes_row(i);
            let on = self.themes == Some(i);
            if on {
                p.round(row, 9, SLATE);
                p.ring(row, 9, 1, ACCENT, 190);
            }
            // Each in its own colours.
            let s = rect(row.x + 12, row.y + 11, 48, 24);
            p.sample(s, i, SLATE);
            p.sample(rect(s.x + 16, s.y, 16, s.h), i, STEEL);
            p.sample(rect(s.x + 32, s.y, 16, s.h), i, ACCENT);
            p.label(BODY, t.name.as_bytes(), rect(row.x + 74, row.y + 5, 180, 20), LEFT, if on { SIGNAL } else { ICE });
            p.label(LABEL, t.about.as_bytes(), rect(row.x + 74, row.y + 23, 180, 18), LEFT, FOG);
            if on {
                self.mark(p, Mark::Tick, row.right() - 18, row.y + ROW / 2, ACCENT);
            }
        }
    }
}
