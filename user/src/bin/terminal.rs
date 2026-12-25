//! The terminal, with the shell built in.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use vos::files::{self, resolve, why, DESKTOP, DISK, HOME, SPAWNER, SYSTEM, TERMINAL_SETTINGS};
use vos::ui::*;
use vos::widgets::{scrollbar, Field};
use vos::{right, setting, sys, text, Error, Handle, FOREVER, STATUS_FAULT, STATUS_KILLED};

vos::main!(main);

const PAD: i32 = 10;
const ROW: i32 = 18;
const KEEP: usize = 1000;
/// Most that `cat` and a program's output to a file may handle.
const MAX_FILE: usize = 1 << 20;
const POLL_US: u64 = 30_000;

const HELP: [(&str, &str); 25] = [
    ("help", "this list"),
    ("ls [-a] [folder]", "list files, with -a hidden ones too"),
    ("cd folder", "go to a folder"),
    ("pwd", "where you are"),
    ("cat file", "show a file"),
    ("echo words", "repeat words"),
    ("mkdir folder", "create a folder"),
    ("rm file ...", "delete files or empty folders for good"),
    ("trash file ...", "put files in the trash"),
    ("mv old new", "move or rename"),
    ("cp old new", "copy a file or a folder"),
    ("find word [folder]", "find files by name"),
    ("ps", "programs that are running"),
    ("kill number", "stop a program"),
    ("run program", "run a program here, Ctrl+C stops it"),
    ("edit [file]", "open the editor"),
    ("open app", "open an app"),
    ("settings", "what is set, and what can be"),
    ("set name value", "change a setting"),
    ("free", "memory in use"),
    ("date", "date and time"),
    ("uptime", "time since start"),
    ("log file", "copy a file to the system log"),
    ("clear", "empty the screen"),
    ("exit", "close the terminal"),
];

struct Term {
    window: Window,
    lines: Vec<(String, u8)>,
    size: (i32, i32),
    /// Rows scrolled back from the end.
    back: usize,
    /// The first row that shows.
    first: usize,
    /// What is selected with the mouse: row and column where it began, and ends.
    marked: Option<((usize, usize), (usize, usize))>,
    dragging: bool,
    input: Field,
    history: Vec<String>,
    recall: usize,
    at: String,
    focused: bool,
    /// A running program and the end of the channel its output comes from.
    child: Option<(Handle, Handle, String)>,
    quit: bool,
}

/// What a command says. Collected first, so that it can go to a file instead.
#[derive(Default)]
struct Out(Vec<(String, u8)>);

impl Out {
    fn say(&mut self, s: impl Into<String>) {
        self.0.push((s.into(), ICE));
    }
    fn dim(&mut self, s: impl Into<String>) {
        self.0.push((s.into(), FOG));
    }
    fn error(&mut self, s: impl core::fmt::Display) {
        self.0.push((format!("error: {s}"), SIGNAL));
    }
}

fn main(_: usize, _: &[u8]) -> u32 {
    let Ok(window) = Window::open(DESKTOP, "Terminal", 660, 384) else { return 1 };
    let mut t = Term {
        window,
        lines: Vec::new(),
        size: (660, 384),
        back: 0,
        first: 0,
        marked: None,
        dragging: false,
        input: Field::default(),
        history: Vec::new(),
        recall: 0,
        at: String::from("/home"),
        focused: true,
        child: None,
        quit: false,
    };
    t.print("VOS terminal. Type help for a list of commands.", FOG);
    loop {
        let wait = if t.child.is_some() { POLL_US } else { FOREVER };
        let mut changed = t.follow_child();
        match t.window.event(wait) {
            Ok(Some(e)) => {
                t.event(e);
                changed = true;
                // Take whatever else is waiting before drawing.
                while let Ok(Some(e)) = t.window.event(0) {
                    t.event(e);
                }
            }
            Ok(None) => {}
            Err(_) => return 2,
        }
        if t.quit {
            return 0;
        }
        if changed && t.draw().is_err() {
            return 3;
        }
    }
}

/// Split into words. Double quotes keep spaces together.
fn words(line: &str) -> Vec<String> {
    let mut all = Vec::new();
    let (mut word, mut quoted, mut any) = (String::new(), false, false);
    for c in line.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                any = true;
            }
            ' ' if !quoted => {
                if any {
                    all.push(core::mem::take(&mut word));
                    any = false;
                }
            }
            c => {
                word.push(c);
                any = true;
            }
        }
    }
    if any {
        all.push(word);
    }
    all
}

impl Term {
    fn columns(&self) -> usize {
        ((self.size.0 - 2 * PAD) / CELL).max(10) as usize
    }
    fn rows(&self) -> usize {
        ((self.size.1 - 2 * PAD) / ROW).max(1) as usize
    }

    fn print(&mut self, text: &str, colour: u8) {
        let n = self.columns();
        for line in text.split('\n') {
            let chars: Vec<char> = line.chars().collect();
            if chars.is_empty() {
                self.lines.push((String::new(), colour));
            }
            for part in chars.chunks(n) {
                self.lines.push((part.iter().collect(), colour));
            }
        }
        if self.lines.len() > KEEP {
            self.lines.drain(..self.lines.len() - KEEP);
            self.marked = None;
        }
    }

    fn prompt(&self) -> String {
        format!("{}> ", self.at)
    }

    /// The part of row `i` that is selected.
    fn marked_in(&self, i: usize) -> Option<(usize, usize)> {
        let (a, b) = self.marked.map(|(a, b)| (a.min(b), a.max(b)))?;
        let len = self.lines.get(i)?.0.chars().count();
        let from = if i == a.0 { a.1.min(len) } else { 0 };
        let to = if i == b.0 { b.1.min(len) } else { len };
        ((a.0..=b.0).contains(&i) && from < to).then_some((from, to))
    }

    fn copy(&mut self) -> bool {
        let part = |i: usize| self.marked_in(i).map(|(a, b)| self.lines[i].0.chars().skip(a).take(b - a).collect::<String>());
        let all: Vec<String> = (0..self.lines.len()).filter_map(part).collect();
        self.marked = None;
        !all.is_empty() && sys::copy(DESKTOP, &all.join("\n")).is_ok()
    }

    /// Row and column under the pointer.
    fn under(&self, e: Event) -> (usize, usize) {
        let row = self.first + ((e.y - PAD).max(0) / ROW) as usize;
        (row, ((e.x - PAD + CELL / 2).max(0) / CELL) as usize)
    }

    fn draw(&mut self) -> vos::sys::Result<()> {
        let mut s = Scene::new();
        let (rows, n) = (self.rows(), self.columns());
        // The line being typed wraps like everything else.
        let mut typed: Vec<char> = Vec::new();
        let mut caret = None;
        if self.child.is_none() {
            let p = self.prompt();
            typed.extend(p.chars().chain(self.input.text().chars()));
            caret = Some(p.chars().count() + self.input.caret());
        }
        let typing = if self.child.is_none() { typed.len().max(caret.unwrap_or(0) + 1).div_ceil(n) } else { 0 };
        let total = self.lines.len() + typing;
        let first = total.saturating_sub(rows + self.back);
        self.first = first;
        for (i, at) in (first..total.min(first + rows)).enumerate() {
            let y = PAD + i as i32 * ROW;
            if let Some((text, colour)) = self.lines.get(at) {
                if let Some((a, b)) = self.marked_in(at) {
                    s.fill([PAD + a as i32 * CELL, y, (b - a) as i32 * CELL, ROW], STEEL);
                }
                s.text(MONO, text, PAD, y, *colour);
                continue;
            }
            let row = at - self.lines.len();
            let part: String = typed.iter().skip(row * n).take(n).collect();
            // The prompt stands out from what is typed.
            let lead = if row == 0 { self.prompt().chars().count().min(part.len()) } else { 0 };
            let (a, b): (String, String) = (part.chars().take(lead).collect(), part.chars().skip(lead).collect());
            s.text(MONO, &a, PAD, y, ACCENT);
            s.text(MONO, &b, PAD + lead as i32 * CELL, y, ICE);
            if let Some(c) = caret.filter(|c| c / n == row) {
                let r = [PAD + (c % n) as i32 * CELL, y + 2, CELL, 14];
                if self.focused {
                    s.fill(r, ICE);
                    if let Some(ch) = typed.get(c) {
                        s.text(MONO, &ch.to_string(), r[0], y, VOID);
                    }
                } else {
                    s.frame(r, 1, FOG);
                }
            }
        }
        scrollbar(&mut s, [0, 2, self.size.0, self.size.1 - 4], first, rows, total);
        self.window.draw(&s)
    }

    fn scroll(&mut self, by: isize) {
        let most = (self.lines.len() + 1).saturating_sub(self.rows());
        self.back = self.back.saturating_add_signed(by).min(most);
    }

    fn event(&mut self, e: Event) {
        match e.kind {
            event::SIZE => self.size = (e.x, e.y),
            event::FOCUS => self.focused = e.code == 1,
            event::CLOSE => self.quit = true,
            event::WHEEL => self.scroll(-3 * e.y as isize),
            event::PRESS if e.code == 1 => {
                let at = self.under(e);
                (self.marked, self.dragging) = (Some((at, at)), true);
            }
            event::MOVE if self.dragging => {
                let at = self.under(e);
                self.marked = self.marked.map(|(from, _)| (from, at));
            }
            event::RELEASE => self.dragging = false,
            event::KEY => self.key(e),
            _ => {}
        }
    }

    fn key(&mut self, e: Event) {
        let page = self.rows() as isize - 1;
        match e.code {
            key::PAGE_UP => return self.scroll(page),
            key::PAGE_DOWN => return self.scroll(-page),
            _ => {}
        }
        self.back = 0;
        let ctrl = e.mods & CTRL != 0;
        // With something selected it means copy, and otherwise stop.
        if ctrl && e.code == 'c' as u32 && self.copy() {
            return;
        }
        self.marked = None;
        if let Some((p, ..)) = &self.child {
            if ctrl && e.code == 'c' as u32 {
                let _ = sys::kill(*p);
            }
            return;
        }
        match e.code {
            c if ctrl && c == 'c' as u32 => {
                let line = self.prompt() + &self.input.text() + "^C";
                self.print(&line, FOG);
                self.input = Field::default();
            }
            c if ctrl && c == 'l' as u32 => self.lines.clear(),
            key::ENTER => {
                let line = self.input.text();
                self.input = Field::default();
                self.enter(&line);
            }
            key::UP | key::DOWN => {
                let to = if e.code == key::UP { self.recall.saturating_sub(1) } else { self.recall + 1 };
                self.recall = to.min(self.history.len());
                self.input = Field::new(self.history.get(self.recall).map_or("", |s| s));
            }
            key::TAB => self.complete(),
            _ => drop(self.input.key(&e)),
        }
    }

    /// Finish the file name being typed, as far as it is certain.
    fn complete(&mut self) {
        let line = self.input.text();
        let word = line.rsplit(' ').next().unwrap_or("");
        let (folder, start) = word.rsplit_once('/').map_or(("", word), |(f, s)| (f, s));
        let folder = if word.starts_with('/') && folder.is_empty() { "/" } else { folder };
        let Ok(list) = files::list(&resolve(&self.at, folder)) else { return };
        let mut hits = list.iter().filter(|(n, _)| n.starts_with(start));
        let Some((first, stat)) = hits.next() else { return };
        let (mut end, mut only) = (first.len(), true);
        for (n, _) in hits {
            only = false;
            end = first.char_indices().map(|(i, _)| i).chain([first.len()]).take_while(|&i| i <= end && n.starts_with(&first[..i])).last().unwrap_or(0);
        }
        if end > start.len() {
            self.input.insert(&first[start.len()..end]);
        }
        if only {
            self.input.insert(if stat.folder != 0 { "/" } else { " " });
        }
    }

    // --- commands -----------------------------------------------------------

    fn enter(&mut self, line: &str) {
        let shown = self.prompt() + line;
        self.print(&shown, SIGNAL);
        if line.trim().is_empty() {
            return;
        }
        if self.history.last().map(|l| l.as_str()) != Some(line) {
            self.history.push(String::from(line));
        }
        self.recall = self.history.len();

        let mut list = words(line);
        // "command > file" puts the output in the file.
        let mut to = None;
        if let Some(i) = list.iter().position(|w| w == ">") {
            if list.len() != i + 2 || i == 0 {
                return self.print("error: use it as: command > file", SIGNAL);
            }
            to = list.pop();
            list.pop();
        }
        let args: Vec<&str> = list.iter().map(|s| s.as_str()).collect();
        let mut out = Out::default();
        self.command(args[0], &args[1..], &mut out);
        let failed = out.0.iter().any(|(s, c)| *c == SIGNAL && s.starts_with("error:"));
        if let Some(name) = to.filter(|_| !failed) {
            let mut all = String::new();
            for (l, _) in &out.0 {
                all += l;
                all.push('\n');
            }
            let path = resolve(&self.at, &name);
            out = Out::default();
            if let Err(e) = files::save(&path, all.as_bytes()) {
                out.error(format!("{path} {}", why(e)));
            }
        }
        for (l, c) in out.0 {
            self.print(&l, c);
        }
    }

    fn command(&mut self, name: &str, args: &[&str], out: &mut Out) {
        let path = |a: &str| resolve(&self.at, a);
        match (name, args) {
            ("help", _) => {
                for (c, what) in HELP {
                    out.say(format!("{c:<20}{what}"));
                }
                out.dim("command > file      puts the output in a file");
            }
            ("ls", [] | [_] | ["-a", _]) => {
                let all = args.first() == Some(&"-a");
                let p = path(args.get(all as usize).unwrap_or(&""));
                match files::list(&p) {
                    Ok(mut list) => {
                        list.retain(|(n, _)| all || !n.starts_with('.'));
                        let now = sys::time();
                        for (n, s) in &list {
                            let size = if s.folder != 0 { String::from("-") } else { text::size(s.size) };
                            let n = format!("{n}{}", if s.folder != 0 { "/" } else { "" });
                            out.say(format!("{n:<32}{size:>9}   {}", text::when(s.changed, now)));
                        }
                        if list.is_empty() {
                            out.dim("empty");
                        }
                    }
                    Err(e) => out.error(format!("{p} {}", why(e))),
                }
            }
            ("cd", [] | [_]) => {
                let p = args.first().map_or(String::from("/home"), |a| path(a));
                match files::list(&p) {
                    Ok(_) => self.at = p,
                    Err(e) => out.error(format!("{p} {}", why(e))),
                }
            }
            ("pwd", []) => out.say(self.at.clone()),
            ("cat", [f]) => match files::read(&path(f), MAX_FILE) {
                Ok(data) => out.say(String::from_utf8_lossy(&data).trim_end_matches('\n')),
                Err(e) => out.error(format!("{} {}", path(f), why(e))),
            },
            ("echo", _) => out.say(args.join(" ")),
            ("mkdir", [f]) => check(out, &path(f), files::new_folder(&path(f))),
            ("rm", [_, ..]) => args.iter().for_each(|f| check(out, &path(f), files::remove(&path(f)))),
            ("trash", [_, ..]) => args.iter().for_each(|f| check(out, &path(f), files::trash(&path(f)).map(drop))),
            ("mv" | "cp", [a, b]) => {
                let (from, mut to) = (path(a), path(b));
                // Into a folder, under the same name.
                if files::stat(&to).is_ok_and(|s| s.folder != 0) {
                    to = files::join(&to, files::name(&from));
                }
                if name == "mv" {
                    let blame = if files::stat(&from).is_ok() { &to } else { &from };
                    check(out, blame, files::rename(&from, &to));
                } else {
                    let blame = if files::stat(&from).is_ok() { &to } else { &from };
                    check(out, blame, files::copy(&from, &to));
                }
            }
            ("find", [word] | [word, _]) => {
                let mut left = alloc::vec![path(args.get(1).unwrap_or(&""))];
                let word = word.to_ascii_lowercase();
                while let Some(folder) = left.pop() {
                    for (n, s) in files::list(&folder).unwrap_or_default() {
                        if n.starts_with('.') {
                            continue;
                        }
                        let p = files::join(&folder, &n);
                        if n.to_ascii_lowercase().contains(&word) {
                            out.say(p.clone());
                        }
                        if s.folder != 0 {
                            left.push(p);
                        }
                    }
                }
                if out.0.is_empty() {
                    out.dim("nothing found");
                }
            }
            ("ps", []) => {
                out.dim(format!("{:<8}{:<20}{:<10}{:>8}{:>10}", "Number", "Name", "State", "CPU s", "Memory"));
                for p in sys::processes(SYSTEM).unwrap_or_default() {
                    let state = if p.running != 0 { "running" } else { "waiting" };
                    let cpu = format!("{}.{}", p.cpu / 1_000_000, p.cpu / 100_000 % 10);
                    out.say(format!("{:<8}{:<20}{state:<10}{cpu:>8}{:>10}", p.id, p.name(), text::size(p.memory)));
                }
            }
            ("kill", [n]) => match n.parse().map(|n| sys::end(SYSTEM, n)) {
                Ok(Ok(())) => {}
                Ok(Err(Error::Denied)) => out.error(format!("{n} is part of the system")),
                Ok(Err(_)) => out.error(format!("no program has the number {n}")),
                Err(_) => out.error("kill needs a number. ps shows them"),
            },
            ("run", [program, rest @ ..]) => {
                let started = sys::channel().and_then(|(mine, theirs)| {
                    let give = sys::dup(theirs, right::WRITE | right::SHARE);
                    let r = give.and_then(|give| {
                        let r = sys::spawn(SPAWNER, program, rest.join(" ").as_bytes(), &[give, DESKTOP, HOME, DISK]);
                        let _ = sys::close(give);
                        r
                    });
                    let _ = sys::close(theirs);
                    if r.is_err() {
                        let _ = sys::close(mine);
                    }
                    r.map(|p| (p, mine))
                });
                match started {
                    Ok((p, out)) => self.child = Some((p, out, String::from(*program))),
                    Err(Error::NotFound) => out.error(format!("there is no program called {program}")),
                    Err(e) => out.error(format!("{program} could not start ({e:?})")),
                }
            }
            ("edit", [] | [_]) => {
                let p = args.first().map_or(String::new(), |a| path(a));
                if sys::launch(DESKTOP, "editor", &p).is_err() {
                    out.error("the editor could not be opened");
                }
            }
            ("open", [app]) => {
                if sys::launch(DESKTOP, app, "").is_err() {
                    out.error(format!("there is no app called {app}"));
                }
            }
            ("settings", []) => {
                let values = sys::settings(TERMINAL_SETTINGS).unwrap_or([0; setting::COUNT]);
                for (s, v) in setting::ALL.iter().zip(values) {
                    let now = s.name(v).map_or_else(|| format!("{v}"), |n| n.to_ascii_lowercase());
                    let can = if s.values.is_empty() { format!("{} to {}", s.min, s.max) } else { s.values.join(", ").to_ascii_lowercase() };
                    out.say(format!("{:<17}{now:<13}{can}", s.key));
                }
            }
            ("set", [name, words @ ..]) if !words.is_empty() => {
                let Some(i) = setting::find(name) else {
                    return out.error(format!("there is no setting called {name}. settings lists them"));
                };
                match setting::ALL[i].parse(&words.join(" ")) {
                    Some(v) => {
                        if sys::set(TERMINAL_SETTINGS, i, v).is_err() {
                            out.error("that is not allowed");
                        }
                    }
                    None => out.error(format!("{name} cannot be {}. settings lists what it can be", words.join(" "))),
                }
            }
            ("free", []) => match sys::system(SYSTEM) {
                Ok(i) => out.say(format!("{} of {} in use", text::size(i.memory - i.memory_free), text::size(i.memory))),
                Err(_) => out.error("not available"),
            },
            ("date", []) => out.say(text::date(sys::time())),
            ("uptime", []) => {
                let s = sys::clock() / 1_000_000;
                out.say(format!("{} h {} min {} s", s / 3600, s / 60 % 60, s % 60));
            }
            ("log", [f]) => match files::read(&path(f), 8192) {
                Ok(data) => vos::println!("{}", String::from_utf8_lossy(&data)),
                Err(e) => out.error(format!("{} {}", path(f), why(e))),
            },
            ("clear", []) => self.lines.clear(),
            ("exit", []) => self.quit = true,
            _ => match HELP.iter().find(|(c, _)| c.split(' ').next() == Some(name)) {
                Some((usage, _)) => out.error(format!("use it as: {usage}")),
                None => out.error(format!("there is no command called {name}. Type help for a list")),
            },
        }
    }

    /// Show what the running program printed. True if anything changed.
    fn follow_child(&mut self) -> bool {
        let Some((p, out, name)) = &self.child else { return false };
        let (p, out, name) = (*p, *out, name.clone());
        // Look before reading, so that nothing printed just before the end is
        // missed.
        let ended = sys::wait(p, 0).ok();
        let mut buf = [0; vos::MAX_MESSAGE];
        let mut changed = false;
        // Bounded, so a chatty program cannot keep us from the keyboard.
        for _ in 0..32 {
            let Ok((n, extra)) = sys::recv(out, &mut buf, 0) else { break };
            if let Some(h) = extra {
                let _ = sys::close(h);
            }
            let text = String::from_utf8_lossy(&buf[..n]).into_owned();
            self.print(text.trim_end_matches('\n'), ICE);
            changed = true;
        }
        if let (Some(status), false) = (ended, changed) {
            match status {
                0 => {}
                STATUS_KILLED => self.print("stopped", FOG),
                s if s >= STATUS_FAULT => self.print(&format!("error: {name} crashed (fault {})", s - STATUS_FAULT), SIGNAL),
                s => self.print(&format!("error: {name} ended with error {s}"), SIGNAL),
            }
            let _ = sys::close(p);
            let _ = sys::close(out);
            self.child = None;
            return true;
        }
        changed
    }
}

fn check(out: &mut Out, path: &str, r: vos::sys::Result<()>) {
    if let Err(e) = r {
        out.error(format!("{path} {}", why(e)));
    }
}
