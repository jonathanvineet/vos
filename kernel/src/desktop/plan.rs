//! The intent bar and the plan panel: where the user asks, sees what will
//! happen, and allows it. `docs/UI.md` has the numbers.

use super::*;
use crate::ai::{self, Command, Phase, Plan, Row, Service, State, View};

const HEADER: i32 = 42;
const FOOTER: i32 = 44;
const MOST: i32 = 480;
const ROW: i32 = 32;
const LINE: i32 = 18;
/// Keys and clicks that allow something do nothing for this long after the
/// question appears, so that nobody allows what they have not seen.
const GUARD_US: u64 = 500_000;

#[derive(Default)]
pub struct Panel {
    /// The button that has the focus.
    pick: usize,
    /// When what is being asked appeared.
    since: u64,
    scroll: i32,
    /// All of what is being asked has been on the screen. Until then there is
    /// nothing to allow it with.
    read: bool,
    /// Plan, phase and step last seen.
    seen: Option<(u32, Phase, usize)>,
}

#[derive(Clone, Copy, PartialEq)]
enum Action {
    Stop,
    Run,
    Close,
    No,
    Yes,
    /// Show the next part of something long.
    More,
}

/// A part of the list, from top to bottom.
enum Part<'a> {
    Text(String, u8),
    /// The service's words, marked as such.
    Said(String),
    Step(usize, &'a Row),
    Ask(&'a Row),
}

/// Cut text into pieces that fit, so that none of it goes missing. It is ASCII.
fn fit(text: &str, columns: usize) -> Vec<String> {
    let mut v: Vec<String> = text.as_bytes().chunks(columns.max(1)).map(|c| String::from_utf8_lossy(c).into_owned()).collect();
    if v.is_empty() {
        v.push(String::new());
    }
    v
}

/// The parts of a plan with the height of each, for this many characters.
fn parts(p: &Plan, columns: usize) -> Vec<(Part<'_>, i32)> {
    let mut v = Vec::new();
    if !p.said.is_empty() {
        v.push((Part::Text(String::from("The AI service says:"), FOG), LINE));
    }
    for s in p.said.iter().flat_map(|s| fit(s, columns)) {
        v.push((Part::Said(s), LINE));
    }
    if let Some(t) = &p.trouble {
        v.push((Part::Text(t.clone(), SIGNAL), LINE + 4));
    }
    for (i, r) in p.rows.iter().enumerate() {
        if r.state == State::Asking {
            v.push((Part::Ask(r), 34 + card(r, columns).len() as i32 * LINE + 26 + 48 + 8));
            continue;
        }
        v.push((Part::Step(i, r), ROW));
        // What a waiting step will touch matters before "Run plan".
        for l in r.lines.iter().flat_map(|l| fit(l, columns)) {
            v.push((Part::Text(format!("    {l}"), if r.state == State::Failed { SIGNAL } else { FOG }), LINE));
        }
    }
    if p.phase == Phase::Planning {
        v.push((Part::Text(String::from("Planning..."), FOG), LINE));
    }
    v
}

/// The lines of a question: the service's reason, always marked as such, and
/// then exactly what is touched.
fn card(r: &Row, columns: usize) -> Vec<(String, u8)> {
    let why = fit(&format!("Why: {}", r.why), columns).into_iter().map(|l| (l, FOG));
    why.chain(r.lines.iter().flat_map(|l| fit(l, columns)).map(|l| (l, ICE))).collect()
}

/// "Run plan" has the focus at first, and in everything else the safe answer.
fn runs_first(p: Option<&Plan>) -> bool {
    p.is_some_and(|p| p.phase == Phase::Review)
}

impl Desk {
    fn plan(&self) -> Option<&Plan> {
        self.ai.as_ref()?.plan.as_ref()
    }

    pub(super) fn has_plan(&self) -> bool {
        self.plan().is_some()
    }

    pub(super) fn planning(&self) -> bool {
        self.plan().is_some_and(|p| p.phase == Phase::Planning)
    }

    /// Take in what has happened to the plan.
    pub(super) fn follow_plan(&mut self) {
        let new = ai::view();
        let same = match (&new, &self.ai) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            _ => new.is_none(),
        };
        if same {
            return;
        }
        let before = self.panel_rect();
        self.ai = new;
        let seen = self.plan().map(|p| (p.id, p.phase, p.at));
        if seen != self.panel.seen {
            let new_plan = seen.map(|s| s.0) != self.panel.seen.map(|s| s.0);
            self.panel.seen = seen;
            self.panel.since = time::micros();
            self.panel.read = false;
            if new_plan {
                self.panel.scroll = 0;
            }
            if let Some((id, phase, _)) = seen {
                // The safe answer comes first. Running a plan is itself safe:
                // whatever cannot be undone still asks.
                self.panel.pick = runs_first(self.plan()) as usize;
                self.show_current();
                self.follow_reading();
                let away = !matches!(self.focus, Focus::Plan | Focus::Bar);
                if away && matches!(phase, Phase::Review | Phase::Asking) {
                    let what = self.plan().and_then(|p| p.rows.get(p.at)).map_or(String::new(), |r| r.title.clone());
                    self.notify(Icon::Cowl, String::from("Waiting for you"), what);
                }
                // Nothing left to read when all it did was open something.
                let opened = |p: &Plan| {
                    p.trouble.is_none() && p.said.is_empty() && p.rows.iter().all(|r| r.permission == "Open apps" && r.state == State::Done)
                };
                if phase == Phase::Finished && self.plan().is_some_and(opened) {
                    ai::command(Command::Close(id));
                }
            }
        }
        if self.plan().is_none() && self.focus == Focus::Plan {
            self.refocus(|d| d.focus = Focus::Window);
        }
        self.damage.add(before);
        self.damage.add(self.panel_rect());
        self.damage.add(self.dock());
        self.damage.add(rect(0, 0, self.w, BAR));
        self.hover = None;
    }

    // --- layout -------------------------------------------------------------

    /// Empty when there is no plan.
    pub(super) fn panel_rect(&self) -> Rect {
        let Some(p) = self.plan() else { return Rect::default() };
        let content: i32 = parts(p, self.columns()).iter().map(|(_, h)| h).sum();
        let h = (HEADER + 8 + content + FOOTER).min(MOST).min(self.bar().y - BAR);
        // As wide as the bar, or wider where the bar is narrow.
        let w = (self.w - 32).min(720);
        rect((self.w - w) / 2, self.bar().y - h, w, h)
    }

    /// Characters in a line of a question.
    fn columns(&self) -> usize {
        (((self.w - 32).min(720) - 62) / width(BODY, 1)).max(1) as usize
    }

    /// Notice when the end of what is being asked has been on the screen. It is
    /// shown from its beginning, and never moves by more than can be seen.
    fn follow_reading(&mut self) {
        let Some(p) = self.plan() else { return };
        let (mut end, asking) = (4, p.phase == Phase::Asking);
        for (part, h) in parts(p, self.columns()) {
            end += h;
            if asking && matches!(part, Part::Ask(_)) {
                break;
            }
        }
        if !self.panel.read && end <= self.panel.scroll + self.list_rect().h {
            self.panel.read = true;
            self.panel.since = time::micros();
            self.panel.pick = runs_first(self.plan()) as usize;
        }
    }

    /// Where the list shows.
    fn list_rect(&self) -> Rect {
        let r = self.panel_rect();
        rect(r.x + 1, r.y + HEADER, r.w - 2, r.h - HEADER - FOOTER)
    }

    fn scroll_to(&mut self, y: i32) {
        let content: i32 = self.plan().map_or(0, |p| parts(p, self.columns()).iter().map(|(_, h)| h).sum::<i32>() + 8);
        self.panel.scroll = y.clamp(0, (content - self.list_rect().h).max(0));
        self.damage.add(self.panel_rect());
        self.follow_reading();
    }

    /// Scroll so that the current step, or a question from its beginning, can be
    /// seen.
    fn show_current(&mut self) {
        let Some(p) = self.plan() else { return };
        let (mut y, mut found) = (4, None);
        for (part, h) in parts(p, self.columns()) {
            match part {
                Part::Ask(_) => found = Some((y, h)),
                Part::Step(i, _) if i == p.at => found = Some((y, h)),
                _ => {}
            }
            y += h;
        }
        if let Some((y, h)) = found {
            let room = self.list_rect().h;
            let s = self.panel.scroll;
            self.scroll_to(if y < s || h > room { y - 4 } else if y + h > s + room { y + h - room + 4 } else { s });
        }
    }

    /// The buttons there are now, in Tab order.
    fn plan_buttons(&self) -> Vec<(Action, String, Rect)> {
        let Some(p) = self.plan() else { return Vec::new() };
        let mut v = Vec::new();
        let r = self.panel_rect();
        let wide = |t: &str| (width(BODY, t.len()) + 32).max(88);
        let row = |v: &mut Vec<_>, list: &[(Action, &str)], right: i32, y: i32| {
            let mut x = right - list.iter().map(|(_, t)| wide(t) + 12).sum::<i32>() + 12;
            for (a, t) in list {
                v.push((*a, String::from(*t), rect(x, y, wide(t), 28)));
                x += wide(t) + 12;
            }
        };
        if p.phase == Phase::Asking && self.panel.read {
            let mut y = self.list_rect().y + 4 - self.panel.scroll;
            for (part, h) in parts(p, self.columns()) {
                if let Part::Ask(q) = part {
                    row(&mut v, &[(Action::No, q.no), (Action::Yes, &q.yes)], r.right() - 28, y + h - 42);
                }
                y += h;
            }
        }
        let footer: &[(Action, &str)] = match p.phase {
            Phase::Planning => &[(Action::Stop, "Cancel")],
            Phase::Review if !self.panel.read => &[(Action::Stop, "Discard"), (Action::More, "Read on")],
            Phase::Asking if !self.panel.read => &[(Action::More, "Read on"), (Action::Stop, "Stop plan")],
            Phase::Review => &[(Action::Stop, "Discard"), (Action::Run, "Run plan")],
            Phase::Running => &[(Action::Stop, "Stop")],
            Phase::Asking => &[(Action::Stop, "Stop plan")],
            Phase::Finished => &[(Action::Close, "Close")],
        };
        row(&mut v, footer, r.right() - 16, r.bottom() - 36);
        v
    }

    pub(super) fn plan_button_at(&self, x: i32, y: i32) -> Option<usize> {
        let list = self.list_rect();
        self.plan_buttons().iter().position(|(a, _, r)| {
            r.has(x, y) && (!matches!(a, Action::No | Action::Yes) || list.has(x, y))
        })
    }

    // --- input --------------------------------------------------------------

    pub(super) fn press_plan(&mut self, x: i32, y: i32) {
        self.close_launcher();
        self.refocus(|d| d.focus = Focus::Plan);
        self.damage.add(self.panel_rect());
        if let Some(i) = self.plan_button_at(x, y) {
            self.panel.pick = i;
            self.choose();
        }
    }

    fn choose(&mut self) {
        let Some(&(action, ..)) = self.plan_buttons().get(self.panel.pick) else { return };
        let Some(p) = self.plan() else { return };
        let (id, at) = (p.id, p.at);
        if matches!(action, Action::Yes | Action::Run) && time::micros() - self.panel.since < GUARD_US {
            return;
        }
        ai::command(match action {
            Action::More => return self.scroll_to(self.panel.scroll + self.list_rect().h - 2 * LINE),
            Action::Stop => Command::Stop(id),
            Action::Run => Command::Run(id),
            Action::Close => Command::Close(id),
            Action::No => Command::Answer(id, at, false),
            Action::Yes => Command::Answer(id, at, true),
        });
    }

    pub(super) fn key_plan(&mut self, key: Key, mods: Mods) {
        let n = self.plan_buttons().len().max(1);
        let s = self.panel.scroll;
        match key {
            // A key that is still down from before is not an answer.
            Key::Enter if self.repeated => return,
            Key::Enter => self.choose(),
            // Whoever is typing meant it for something else, and is not reading.
            Key::Char(_) => {
                self.panel.pick = 0;
                self.panel.since = time::micros();
            }
            Key::Tab if mods.shift => self.panel.pick = (self.panel.pick + n - 1) % n,
            Key::Left => self.panel.pick = (self.panel.pick + n - 1) % n,
            Key::Tab | Key::Right => self.panel.pick = (self.panel.pick + 1) % n,
            Key::Up => self.scroll_to(s - LINE),
            Key::Down => self.scroll_to(s + LINE),
            Key::PageUp => self.scroll_to(s - 10 * LINE),
            Key::PageDown => self.scroll_to(s + 10 * LINE),
            Key::Escape => match self.plan().map(|p| (p.phase, p.id, p.at)) {
                // The safe answer, or put it away. A plan that is running goes
                // on: Esc only leaves the panel.
                Some((Phase::Running, ..)) | None => self.refocus(|d| d.focus = Focus::Window),
                Some((Phase::Asking, id, at)) => ai::command(Command::Answer(id, at, false)),
                Some((Phase::Finished, id, _)) => ai::command(Command::Close(id)),
                Some((_, id, _)) => ai::command(Command::Stop(id)),
            },
            _ => return,
        }
        self.damage.add(self.panel_rect());
    }

    pub(super) fn wheel_plan(&mut self, steps: i32) {
        self.scroll_to(self.panel.scroll + steps.clamp(-4, 4) * 3 * LINE);
    }

    pub(super) fn key_bar(&mut self, key: Key, mods: Mods) {
        match key {
            Key::Escape => self.toggle_bar(),
            Key::Backspace => {
                self.intent.pop();
            }
            Key::Enter if !self.intent.trim().is_empty() => {
                if self.plan().is_some_and(|p| p.phase != Phase::Finished) {
                    self.notify(Icon::Signal, String::from("One plan at a time"), String::from("Finish or stop the current one first."));
                } else {
                    ai::command(Command::Ask(core::mem::take(&mut self.intent)));
                    self.focus = Focus::Plan;
                }
            }
            Key::Char(c) if !mods.ctrl && !mods.alt && self.intent.len() < MAX_INTENT => self.intent.push(c),
            _ => {}
        }
        self.damage.add(self.dock());
    }

    // --- drawing ------------------------------------------------------------

    /// What the status bar says about the AI.
    pub(super) fn ai_status(&self) -> String {
        match self.ai.as_deref() {
            Some(View { service: Service::Ready, backend, .. }) => format!("AI: {backend}"),
            Some(View { service: Service::Restarting, .. }) => String::from("AI: Restarting"),
            _ => String::from("AI: Starting"),
        }
    }

    pub(super) fn paint_bar(&self, p: &Painter) {
        let r = self.bar();
        if r.and(&p.clip).is_empty() {
            return;
        }
        let focused = self.focus == Focus::Bar;
        p.fill(r, VOID);
        p.frame(r, if focused { 2 } else { 1 }, if focused { SIGNAL } else { FOG });
        let ready = self.ai.as_ref().is_some_and(|v| v.service == Service::Ready);
        let plan = self.plan();
        let step = plan.and_then(|p| p.rows.get(p.at)).map_or("", |r| r.title.as_str());
        let (mut mark, mut grey) = (Some(Mark::Diamond), SIGNAL);
        let mut hint = String::from("Tell VOS what you want done");
        match plan.map(|p| p.phase) {
            Some(Phase::Planning) if ready => {
                mark = self.caret.then_some(Mark::DiamondHollow);
                hint = String::from("Planning...");
            }
            Some(Phase::Running) => {
                mark = Some(Mark::DiamondHollow);
                let (at, n) = plan.map_or((0, 0), |p| (p.at + 1, p.rows.len()));
                hint = format!("Step {} of {n}: {step}", at.min(n));
            }
            Some(Phase::Review) => {
                p.frame(rect(r.x + 10, r.y + 10, 24, 24), 2, SIGNAL);
                hint = String::from("Waiting for you: Run this plan?");
            }
            Some(Phase::Asking) => {
                p.frame(rect(r.x + 10, r.y + 10, 24, 24), 2, SIGNAL);
                hint = format!("Waiting for you: {step}");
            }
            _ if !ready => {
                (mark, grey) = (Some(Mark::DiamondCrossed), FOG);
                hint = String::from("AI is starting. Apps still work.");
                if self.ai.as_ref().is_some_and(|v| v.service == Service::Restarting) {
                    hint = String::from("AI is restarting. Apps still work.");
                }
            }
            _ => {}
        }
        if let Some(m) = mark {
            self.mark(p, m, r.x + 22, r.y + 22, grey);
        }
        let line = rect(r.x + 44, r.y, r.w - 120, r.h);
        let mut end = 0;
        if self.intent.is_empty() {
            p.label(INPUT, hint.as_bytes(), line, LEFT, FOG);
        } else {
            // The end of a long line, where the typing is.
            let fits = (line.w / width(INPUT, 1)) as usize - 1;
            let shown = &self.intent[self.intent.len().saturating_sub(fits)..];
            p.label(INPUT, shown.as_bytes(), line, LEFT, ICE);
            p.label(LABEL, b"Enter", rect(r.right() - 76, r.y, 60, r.h), RIGHT, FOG);
            end = width(INPUT, shown.len());
        }
        if focused && self.caret {
            p.fill(rect(line.x + end, r.y + 14, 2, 16), SIGNAL);
        }
    }

    pub(super) fn paint_plan(&self, p: &Painter) {
        let r = self.panel_rect();
        let Some(plan) = self.plan().filter(|_| !r.and(&p.clip).is_empty()) else { return };
        self.panel(p, r);
        let by = match self.ai.as_deref() {
            Some(v) if !v.backend.is_empty() => format!("Plan by {}", v.backend),
            _ => String::new(),
        };
        let words = rect(r.x + 16, r.y, r.w - 48 - width(LABEL, by.len()), HEADER);
        p.label(INPUT, plan.words.as_bytes(), words, LEFT, SIGNAL);
        p.label(LABEL, by.as_bytes(), rect(r.x + 16, r.y, r.w - 32, HEADER), RIGHT, FOG);
        p.fill(rect(r.x + 16, r.y + HEADER - 1, r.w - 32, 1), STEEL);

        let list = self.list_rect();
        let buttons = self.plan_buttons();
        {
            let p = &Painter { w: p.w, clip: p.clip.and(&list), fonts: p.fonts };
            let mut y = list.y + 4 - self.panel.scroll;
            for (part, h) in parts(plan, self.columns()) {
                match part {
                    Part::Text(t, c) => p.label(BODY, t.as_bytes(), rect(r.x + 16, y, r.w - 32, h), LEFT, c),
                    Part::Said(t) => {
                        p.fill(rect(r.x + 18, y, 2, h), FOG);
                        p.label(BODY, t.as_bytes(), rect(r.x + 30, y, r.w - 46, h), LEFT, ICE);
                    }
                    Part::Step(i, s) => self.paint_step(p, i, s, rect(r.x, y, r.w, h)),
                    Part::Ask(s) => self.paint_question(p, s, rect(r.x + 16, y + 8, r.w - 32, h - 12)),
                }
                y += h;
            }
            self.paint_plan_buttons(p, &buttons, true);
            let content = y + self.panel.scroll - list.y + 4;
            if content > list.h {
                let bar = (list.h * list.h / content).max(24);
                let at = (list.h - bar) * self.panel.scroll / (content - list.h);
                p.fill(rect(list.right() - 8, list.y + at, 6, bar), FOG);
            }
        }
        self.paint_plan_buttons(p, &buttons, false);
    }

    /// The buttons inside the list, or those below it.
    fn paint_plan_buttons(&self, p: &Painter, all: &[(Action, String, Rect)], inside: bool) {
        for (i, (a, text, r)) in all.iter().enumerate() {
            if matches!(a, Action::No | Action::Yes) == inside {
                let focused = self.focus == Focus::Plan && self.panel.pick == i;
                self.button(p, *r, text, focused, self.hover == Some(Hover::Plan(i)));
            }
        }
    }

    fn paint_step(&self, p: &Painter, i: usize, s: &Row, r: Rect) {
        let (mark, c) = match s.state {
            State::Waiting => (Mark::Circle, ICE),
            State::Running => (Mark::CircleHalf, SIGNAL),
            State::Asking => (Mark::Diamond, SIGNAL),
            State::Done => (Mark::Tick, FOG),
            State::Skipped => (Mark::Dash, FOG),
            State::Failed => (Mark::Cross, SIGNAL),
        };
        self.mark(p, mark, r.x + 30, r.y + r.h / 2, c);
        p.label(BODY, format!("{}", i + 1).as_bytes(), rect(r.x + 48, r.y, 20, r.h), LEFT, FOG);
        let tail = if s.state == State::Skipped { "Skipped" } else { s.permission };
        let title = rect(r.x + 68, r.y, r.w - 100 - width(LABEL, tail.len()), r.h);
        p.label(BODY, s.title.as_bytes(), title, LEFT, c);
        p.label(LABEL, tail.as_bytes(), rect(r.x, r.y, r.w - 24, r.h), RIGHT, FOG);
    }

    fn paint_question(&self, p: &Painter, s: &Row, r: Rect) {
        p.fill(r, SLATE);
        p.frame(r, 1, SIGNAL);
        p.fill(rect(r.x, r.y, 4, r.h), SIGNAL);
        let mut y = r.y + 6;
        let mut line = |text: &str, c: u8, h: i32| {
            p.label(BODY, text.as_bytes(), rect(r.x + 18, y, r.w - 30, h), LEFT, c);
            y += h;
        };
        line(&s.title, SIGNAL, 26);
        for (l, c) in card(s, self.columns()) {
            line(&l, c, LINE);
        }
        line(s.warning, SIGNAL, 26);
    }
}
