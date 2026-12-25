//! Things that move: windows that open, close, are dragged or change size, and
//! panels that unfold.
//!
//! Whatever moves is drawn once, apart, into `canvas::layer`. Each frame then only
//! copies that picture to its next place, which is what makes 60 frames a second
//! possible without any graphics hardware.

use super::*;

pub enum Picture {
    Window(Arc<Window>),
    Launcher,
    Plan,
}

impl Picture {
    fn is(&self, w: &Arc<Window>) -> bool {
        matches!(self, Picture::Window(x) if Arc::ptr_eq(x, w))
    }
}

#[derive(Clone, Copy, PartialEq)]
enum How {
    /// Its picture arrives, and then it is there.
    Arrive,
    /// It is gone already. Only the picture is left.
    Leave,
    /// The window itself, drawn anew each frame at another size.
    Stretch,
}

pub struct Motion {
    what: Picture,
    how: How,
    from: Rect,
    to: Rect,
    since: u64,
    time: u64,
    now: Rect,
    /// How opaque it is now, of 256.
    a: u32,
    /// For the log: frames so far, the slowest, and all together.
    frames: (u64, u64, u64),
}

/// Larger pictures than this only fade: making them another size takes too long.
const SCALED: i32 = 520_000;

/// `r` at `part` of 256 of its size, about its middle.
fn shrunk(r: Rect, part: i32) -> Rect {
    let (w, h) = (r.w * part / 256, r.h * part / 256);
    rect(r.x + (r.w - w) / 2, r.y + (r.h - h) / 2, w, h)
}

impl Desk {
    pub(super) fn moving(&self) -> bool {
        theme::moving() || self.motion.is_some() || self.drag.as_ref().is_some_and(|d| d.start.is_some())
    }

    /// Where something is moving, apart from windows that are where they say.
    pub(super) fn motion_rect(&self) -> Option<Rect> {
        self.motion.as_ref().map(|m| m.now.or(&m.to))
    }

    pub(super) fn count_frame(&mut self, took: u64) {
        if let Some(m) = &mut self.motion {
            m.frames = (m.frames.0 + 1, m.frames.1.max(took), m.frames.2 + took);
        } else if let Some(d) = self.drag.as_mut().filter(|d| d.moved) {
            d.frames = (d.frames.0 + 1, d.frames.1.max(took), d.frames.2, d.frames.3 + took);
        }
    }

    /// Where in the layer a picture is.
    fn source(&self, what: &Picture) -> Rect {
        match what {
            Picture::Window(w) => self.find(w).map_or(Rect::default(), |i| {
                let r = self.wins[i].rect;
                rect(0, 0, r.w, r.h)
            }),
            Picture::Launcher => self.launcher_rect(),
            Picture::Plan => self.panel_rect(),
        }
    }

    pub(super) fn draw_apart(&mut self, what: Picture) {
        let p = Painter { w: self.w, clip: self.screen(), apart: true };
        self.source = self.source(&what);
        match &what {
            Picture::Window(w) => {
                if let Some(i) = self.find(w) {
                    let front = self.focused() == Some(i);
                    self.paint_window(&p, &self.wins[i], self.source, front);
                }
            }
            Picture::Launcher => {
                if let Some(l) = &self.launcher {
                    self.paint_launcher(&p, l);
                }
            }
            Picture::Plan => self.paint_plan(&p),
        }
        self.apart = Some(what);
        self.redraw = false;
    }

    /// The picture of window `i`, or of whatever it is, is out of date.
    pub(super) fn stale(&mut self, i: Option<usize>) {
        self.redraw |= match (i, &self.apart) {
            (Some(i), Some(p)) => p.is(&self.wins[i].window),
            _ => true,
        };
    }

    fn start_motion(&mut self, what: Picture, how: How, from: Rect, to: Rect, time: u64) {
        if !settings::on(setting::MOTION) {
            self.damage.add(from.shaded());
            return self.damage.add(to.shaded());
        }
        let a = if how == How::Arrive { 0 } else { 256 };
        self.motion = Some(Motion { what, how, from, to, since: time::micros(), time, now: from, a, frames: (0, 0, 0) });
        self.damage.add(from.shaded());
    }

    /// A window that has something to show appears.
    pub(super) fn bring_in(&mut self, i: usize) {
        self.stop_motion();
        let r = self.wins[i].rect;
        if self.wins[i].minimised || self.drag.is_some() {
            return self.damage_window(i);
        }
        let w = self.wins[i].window.clone();
        self.draw_apart(Picture::Window(w.clone()));
        let from = if r.w * r.h > SCALED { r } else { shrunk(r, 240) };
        self.start_motion(Picture::Window(w), How::Arrive, from, r, 190_000);
    }

    /// Window `i` is about to go: into a tile, or for good.
    pub(super) fn send_off(&mut self, i: usize, tile: Option<Rect>) {
        self.stop_motion();
        if self.drag.is_some() {
            return;
        }
        let (r, w) = (self.wins[i].rect, self.wins[i].window.clone());
        self.draw_apart(Picture::Window(w.clone()));
        let (to, time) = match tile {
            Some(t) => (t, 260_000),
            None if r.w * r.h > SCALED => (r, 130_000),
            None => (shrunk(r, 244), 130_000),
        };
        self.start_motion(Picture::Window(w), How::Leave, r, to, time);
    }

    /// Window `i` has gone from one size to another at once. Show the way.
    pub(super) fn stretch(&mut self, i: usize, from: Rect) {
        self.stop_motion();
        let to = self.wins[i].rect;
        if self.wins[i].there() && from != to {
            let w = self.wins[i].window.clone();
            self.start_motion(Picture::Window(w), How::Stretch, from, to, 200_000);
        }
    }

    /// A panel comes up from the shelf.
    pub(super) fn unfold(&mut self, what: Picture, r: Rect) {
        self.stop_motion();
        if self.drag.is_some() || r.is_empty() {
            return;
        }
        let again = match &what {
            Picture::Launcher => Picture::Launcher,
            _ => Picture::Plan,
        };
        self.draw_apart(what);
        self.start_motion(again, How::Arrive, rect(r.x, r.y + 16, r.w, r.h), r, 170_000);
    }

    /// The panel is another one than when it began to come up.
    pub(super) fn follow_panel(&mut self) {
        let r = self.panel_rect();
        if let Some(m) = self.motion.as_mut().filter(|m| matches!(m.what, Picture::Plan)) {
            if r.is_empty() {
                return self.stop_motion();
            }
            (m.from, m.to) = (rect(r.x, r.y + 16, r.w, r.h), r);
            self.redraw = true;
        }
    }

    pub(super) fn stop_motion(&mut self) {
        let Some(m) = self.motion.take() else { return };
        self.damage.add(m.now.shaded());
        self.damage.add(m.to.shaded());
        let (n, slowest, sum) = m.frames;
        if n > 1 {
            let ms = (time::micros() - m.since) / 1000;
            log!("desktop: moved for {} ms, {} frames of {} us, slowest {}", ms, n, sum / n, slowest);
        }
    }

    pub(super) fn move_on(&mut self) {
        let used = self.motion.as_ref().is_some_and(|m| m.how == How::Arrive)
            || self.drag.as_ref().is_some_and(|d| d.grab == Grab::Move);
        if self.redraw && used {
            if let Some(p) = self.apart.take() {
                self.draw_apart(p);
            }
        }
        self.redraw = false;
        let Some(m) = &mut self.motion else { return };
        let gone = time::micros() - m.since;
        if gone >= m.time {
            return self.stop_motion();
        }
        let before = m.now;
        let t = ease(gone, m.time) as i32;
        let part = |a: i32, b: i32| a + (b - a) * t / 256;
        let (a, b) = (m.from, m.to);
        m.now = rect(part(a.x, b.x), part(a.y, b.y), part(a.w, b.w), part(a.h, b.h));
        m.a = match m.how {
            How::Arrive => t as u32,
            How::Leave => 256 - t as u32,
            How::Stretch => 256,
        };
        let now = m.now;
        self.damage.add(before.shaded());
        self.damage.add(now.shaded());
    }

    // --- drawing ------------------------------------------------------------

    fn paint_picture(&self, p: &Painter, to: Rect, round: i32, a: u32) {
        p.shadow(to, round, 150 * a >> 8);
        p.lift(self.source, to, round, a);
        lit_edge(p, to, round, a);
    }

    /// Draw window `w` if it is on its way somewhere. False if it is not.
    pub(super) fn paint_moving(&self, p: &Painter, w: &Win, focused: bool) -> bool {
        if let Some(d) = self.drag.as_ref().filter(|d| Arc::ptr_eq(&d.window, &w.window) && d.grab == Grab::Move) {
            if let Some(h) = d.hint {
                p.glass(h.inset(6), PANEL, SIGNAL, 26);
                p.ring(h.inset(6), PANEL, 1, SIGNAL, 90);
            }
            self.paint_picture(p, w.rect, ROUND, 256);
            return true;
        }
        match self.motion.as_ref().filter(|m| m.what.is(&w.window)) {
            Some(m) if m.how == How::Arrive => self.paint_picture(p, m.now, ROUND, m.a),
            Some(m) if m.how == How::Stretch => self.paint_window(p, w, m.now, focused),
            _ => return false,
        }
        true
    }

    /// Window `w` is drawn where `Win::rect` says, and hides what is behind it.
    pub(super) fn is_still(&self, w: &Win) -> bool {
        !self.motion.as_ref().is_some_and(|m| m.what.is(&w.window))
    }

    /// The last of a window that has gone.
    pub(super) fn paint_leaving(&self, p: &Painter) {
        if let Some(m) = self.motion.as_ref().filter(|m| m.how == How::Leave) {
            self.paint_picture(p, m.now, ROUND, m.a);
        }
    }

    /// Draw a panel that is on its way up. False if it is not.
    pub(super) fn paint_unfolding(&self, p: &Painter, launcher: bool) -> bool {
        let ours = |m: &&Motion| match m.what {
            Picture::Launcher => launcher,
            Picture::Plan => !launcher,
            _ => false,
        };
        let Some(m) = self.motion.as_ref().filter(ours) else { return false };
        self.paint_picture(p, m.now, PANEL, m.a);
        true
    }

    /// The whole desktop comes up over the picture the splash left.
    pub(super) fn appear(&mut self, fb: &Framebuffer, view: &View) {
        let (w, h) = (self.w as usize, self.h as usize);
        canvas::layer()[..w * h].copy_from_slice(&canvas::back()[..w * h]);
        self.paint(&Painter::new(self.w, self.screen()));
        let rows = |y: usize| y * w..(y + 1) * w;
        let changed: Vec<usize> = (0..h).filter(|&y| canvas::layer()[rows(y)] != canvas::back()[rows(y)]).collect();
        let since = time::micros();
        let (mut due, mut frames, mut slowest) = (since, 0, 0);
        let mut line = [0; canvas::MAX_W];
        let line = &mut line[..w];
        loop {
            let a = ease(time::micros() - since, 420_000);
            for &y in &changed {
                line.copy_from_slice(&canvas::layer()[rows(y)]);
                canvas::mix_row(line, &canvas::back()[rows(y)], a);
                canvas::put(fb, view.ox, view.oy + y, line);
            }
            (frames, slowest) = (frames + 1, slowest.max(next_frame(&mut due)));
            if a >= 256 {
                break;
            }
        }
        log!("desktop: appeared in {} frames, slowest {} us", frames, slowest);
        self.damage.add(self.screen());
    }
}
