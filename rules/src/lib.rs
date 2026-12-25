//! The planner that is always there: turns what the user typed into steps by
//! fixed rules, without a model.
//!
//! It only looks at files, through `World`. When anything is unclear it asks
//! instead of guessing, and then plans nothing at all: half of what was asked
//! can be worse than none of it.

#![no_std]

extern crate alloc;

pub mod bridge;
pub mod calc;
mod set;

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use vos_abi::setting;
use vos_abi::plan::{step, MAX_CONTENT, MAX_PATHS, MAX_STEPS, MAX_STEP_PATH};

/// What the planner can see.
pub trait World {
    /// Everything directly in a folder, or None if there is no such folder.
    fn list(&self, folder: &str) -> Option<Vec<Found>>;
    /// Seconds since 1970.
    fn now(&self) -> u64;
    /// Number and name of each program that may be stopped.
    fn programs(&self) -> Vec<(u64, String)>;
    /// What a setting is now.
    fn setting(&self, which: usize) -> i32 {
        setting::ALL[which].default
    }
}

#[derive(Clone, Debug)]
pub struct Found {
    pub name: String,
    pub folder: bool,
    pub changed: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    pub kind: u8,
    pub why: String,
    pub args: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Answer {
    pub steps: Vec<Step>,
    pub say: Vec<String>,
    /// The rules could not make sense of the words, so a model may try. Not set
    /// when they did and the answer is no.
    pub unclear: bool,
}

const HOME: &str = "/home";
/// Files looked at in one search. The disk holds no more than this.
const MAX_LOOK: usize = 5000;

const HELP: [&str; 11] = [
    "Here is what I understand without a model:",
    "  open terminal, open plan.txt, show the log",
    "  find rope, list Documents",
    "  make a folder called trips, make a note called plan saying buy rope",
    "  add bring a lamp to plan.txt",
    "  move plan.txt to trips, rename plan.txt to list.txt, copy a.txt to b.txt",
    "  delete plan.txt, delete all txt files older than 30 days",
    "  stop busy, what is running, how much memory is used, what time is it",
    "  use the joker theme, turn on the night light, set brightness to 60",
    "  what is 12*7, 15% of 80, sqrt 2, restart, shut down",
    "Join them with \"then\". I show a plan before changing anything.",
];

/// Plan what `words` ask for.
pub fn plan(words: &str, world: &dyn World) -> Answer {
    if let Some(sum) = calc::asked(words) {
        let line = match calc::evaluate(sum) {
            Ok(v) => format!("{sum} = {}", calc::write(v)),
            Err(e) => format!("{}.", e.why()),
        };
        return Answer { say: alloc::vec![line], ..Answer::default() };
    }
    let mut p = Planner::new(world, split(words));
    let (say, unclear) = match p.everything() {
        Ok(()) => return Answer { steps: p.steps, ..Answer::default() },
        Err(Trouble::Help) => (HELP.iter().map(|s| s.to_string()).collect(), false),
        Err(Trouble::Ask(lines)) => (lines, false),
        Err(Trouble::Unclear(line)) => (alloc::vec![line], true),
    };
    Answer { steps: Vec::new(), say, unclear }
}

/// Check what a model suggests. Each step is an action and what it needs, and
/// goes the same way as if the user had typed it, so the same rules hold. One
/// that does not work refuses all of them.
pub fn suggested(all: &[Vec<String>], world: &dyn World) -> Answer {
    let mut p = Planner::new(world, Vec::new());
    let r = all.iter().try_for_each(|s| p.suggestion(s)).and_then(|()| match p.steps.len() {
        n if n > MAX_STEPS => ask(format!("That takes {n} steps, and one plan may have {MAX_STEPS}.")),
        _ => Ok(()),
    });
    let line = match r {
        Ok(()) => {
            for s in &mut p.steps {
                s.why = "The model understood your words this way.".to_string();
            }
            return Answer { steps: p.steps, ..Answer::default() };
        }
        Err(Trouble::Ask(lines)) => lines.join(" "),
        Err(Trouble::Unclear(line)) => line,
        Err(Trouble::Help) => "It made no sense.".to_string(),
    };
    let say = alloc::vec!["The model suggested something that does not work:".to_string(), line];
    Answer { say, ..Answer::default() }
}

enum Trouble {
    Help,
    Ask(Vec<String>),
    /// These words mean nothing to the rules.
    Unclear(String),
}

type Plan<T> = Result<T, Trouble>;

fn ask<T>(line: String) -> Plan<T> {
    Err(Trouble::Ask(alloc::vec![line]))
}

fn unclear<T>(line: String) -> Plan<T> {
    Err(Trouble::Unclear(line))
}

#[derive(Clone, Debug)]
struct Token {
    text: String,
    lower: String,
    /// It was in quotes, so it is a name and never one of our words.
    quoted: bool,
    /// Where it began, in bytes.
    start: usize,
}

/// Words, with commas and semicolons apart and quoted text in one piece.
fn split(words: &str) -> Vec<Token> {
    let mut all: Vec<Token> = Vec::new();
    let mut push = |text: &str, quoted, start| {
        if quoted || !text.is_empty() {
            all.push(Token { text: text.to_string(), lower: text.to_ascii_lowercase(), quoted, start });
        }
    };
    let mut from = 0;
    let mut quote: Option<usize> = None;
    for (i, c) in words.char_indices() {
        if let Some(q) = quote {
            if c == '"' {
                push(&words[q + 1..i], true, q);
                quote = None;
                from = i + 1;
            }
            continue;
        }
        match c {
            '"' => {
                push(&words[from..i], false, from);
                quote = Some(i);
            }
            c if c.is_whitespace() || c == ',' || c == ';' => {
                push(&words[from..i], false, from);
                if !c.is_whitespace() {
                    push(&words[i..i + 1], false, i);
                }
                from = i + c.len_utf8();
            }
            _ => {}
        }
    }
    let rest = quote.unwrap_or(from);
    push(&words[rest..], false, rest);
    // The end of a sentence is not part of the last name.
    if let Some(t) = all.last_mut().filter(|t| !t.quoted) {
        let n = t.text.trim_end_matches(['.', '?', '!']).len();
        if n > 0 {
            t.text.truncate(n);
            t.lower.truncate(n);
        }
    }
    all
}

const VERBS: [&str; 43] = [
    "open", "start", "launch", "run", "show", "list", "find", "search", "create", "make", "write",
    "add", "append", "delete", "remove", "erase", "move", "put", "rename", "copy", "duplicate", "stop",
    "kill", "end", "close", "quit", "what", "what's", "whats", "how", "which", "tell", "help",
    "use", "set", "turn", "switch", "change", "enable", "disable", "restart", "reboot", "shut",
];
const POLITE: [&str; 14] = [
    "please", "can", "could", "would", "you", "i", "want", "to", "need", "hey", "now", "also", "just", "vos",
];
const APPS: [(&str, &[&str]); 8] = [
    ("terminal", &["terminal", "shell", "command line", "console"]),
    ("files", &["files", "file browser", "file manager"]),
    ("editor", &["editor", "text editor"]),
    ("monitor", &["monitor", "system monitor", "task manager"]),
    ("about", &["about", "about vos"]),
    ("settings", &["settings", "preferences", "control panel", "system settings"]),
    ("calculator", &["calculator", "calc"]),
    ("clock", &["clock", "stopwatch", "timer", "calendar", "alarm"]),
];

struct Planner<'a> {
    world: &'a dyn World,
    tokens: Vec<Token>,
    at: usize,
    steps: Vec<Step>,
    /// What the steps so far will have made and removed.
    made: Vec<(String, bool)>,
    gone: Vec<String>,
}

fn join(folder: &str, name: &str) -> String {
    format!("{}/{}", folder.trim_end_matches('/'), name)
}

fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("/", |(p, _)| if p.is_empty() { "/" } else { p })
}

fn name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn word<'t>(t: &'t Token) -> &'t str {
    if t.quoted { "" } else { &t.lower }
}

fn is_one_of(t: &Token, list: &[&str]) -> bool {
    !t.quoted && list.contains(&t.lower.as_str())
}

impl<'a> Planner<'a> {
    fn new(world: &'a dyn World, tokens: Vec<Token>) -> Planner<'a> {
        Planner { world, tokens, at: 0, steps: Vec::new(), made: Vec::new(), gone: Vec::new() }
    }

    /// Plan one suggested step.
    fn suggestion(&mut self, s: &[String]) -> Plan<()> {
        let s: Vec<&str> = s.iter().map(|s| s.as_str()).collect();
        // Our words, and the model's as if in quotes: always names or text.
        let ours = |t: &str| Token { text: t.to_string(), lower: t.to_string(), quoted: false, start: 0 };
        let theirs = |t: &str| Token { text: t.to_string(), lower: t.to_ascii_lowercase(), quoted: true, start: 0 };
        match s[..] {
            ["open", what] => self.open(&[theirs(what)]),
            ["find", word] if !word.is_empty() => self.step(step::FIND, String::new(), &[word, HOME]),
            ["list", folder] => {
                let folder = self.folder(folder)?;
                self.step(step::LIST, String::new(), &[&folder])
            }
            ["report", what @ ("memory" | "running" | "time" | "disk")] => self.step(step::REPORT, String::new(), &[what]),
            ["new_folder", path] => self.create(&[ours("folder"), ours("called"), theirs(path)]),
            // It is there already: add to it. Nothing is ever replaced.
            ["new_file", path, text] if !text.is_empty() && self.path(path).is_ok_and(|p| self.look(&p) == Some(false)) => {
                self.append(&[theirs(text), ours("to"), theirs(path)])
            }
            ["new_file", path, text] => self.create(&[ours("called"), theirs(path), ours("saying"), theirs(text)]),
            ["append", path, text] => self.append(&[theirs(text), ours("to"), theirs(path)]),
            ["move", from, to] => self.relocate(&[theirs(from), ours("to"), theirs(to)], step::MOVE),
            ["copy", from, to] => self.relocate(&[theirs(from), ours("to"), theirs(to)], step::COPY),
            ["delete", ref paths @ ..] if !paths.is_empty() => {
                let c: Vec<Token> = paths.iter().map(|p| theirs(p)).collect();
                self.delete(&c)
            }
            ["set", key, value] => self.set_suggested(key, value),
            ["stop", program] => self.stop(&[theirs(program)]),
            _ => ask("It asked for something that does not exist.".to_string()),
        }
    }

    fn everything(&mut self) -> Plan<()> {
        if self.tokens.is_empty() {
            return Err(Trouble::Help);
        }
        while self.at < self.tokens.len() {
            while self.tokens.get(self.at).is_some_and(|t| is_one_of(t, &POLITE) || is_one_of(t, &["and", "then", ",", ";"])) {
                self.at += 1;
            }
            if self.at == self.tokens.len() {
                break;
            }
            let end = self.clause_end();
            let clause: Vec<Token> = self.tokens[self.at..end].to_vec();
            self.at = end;
            self.clause(&clause)?;
        }
        if self.steps.is_empty() {
            return Err(Trouble::Help);
        }
        if self.steps.len() > MAX_STEPS {
            return ask(format!("That takes {} steps, and one plan may have {MAX_STEPS}. Ask for less at once.", self.steps.len()));
        }
        Ok(())
    }

    /// Where the clause that starts here ends. Text to be written goes on to
    /// the end of the line, whatever is in it, unless it is in quotes.
    fn clause_end(&self) -> usize {
        let t = &self.tokens;
        let writes = is_one_of(&t[self.at], &["create", "make", "write"]);
        let mut i = self.at + 1;
        while i < t.len() {
            if writes && is_one_of(&t[i], &["saying", "says", "containing"]) && t.get(i + 1).is_some_and(|n| !n.quoted) {
                return t.len();
            }
            let verb = |i: usize| t.get(i).is_some_and(|t| is_one_of(t, &VERBS));
            match word(&t[i]) {
                "then" | ";" => return i,
                "and" | "," => {
                    let mut n = i + 1;
                    while t.get(n).is_some_and(|t| is_one_of(t, &["and", "then", ","]) || is_one_of(t, &POLITE)) {
                        n += 1;
                    }
                    if verb(n) {
                        return i;
                    }
                }
                _ => {}
            }
            i += 1;
        }
        t.len()
    }

    fn clause(&mut self, c: &[Token]) -> Plan<()> {
        let rest = &c[1..];
        if self.power(c)? || self.setting(c)? {
            return Ok(());
        }
        match word(&c[0]) {
            "help" => Err(Trouble::Help),
            "open" | "start" | "launch" | "run" => self.open(rest),
            "find" | "search" => self.find(rest),
            "create" | "make" | "write" => self.create(rest),
            "add" | "append" => self.append(rest),
            "delete" | "remove" | "erase" => self.delete(rest),
            "move" | "put" => self.relocate(rest, step::MOVE),
            "rename" => self.relocate(rest, step::MOVE),
            "copy" | "duplicate" => self.relocate(rest, step::COPY),
            "stop" | "kill" | "end" | "close" | "quit" => self.stop(rest),
            "show" | "list" | "what" | "what's" | "whats" | "how" | "which" | "tell" => self.question(c),
            _ => unclear(format!("I do not know how to \"{}\". Type help to see what I understand.", phrase(c))),
        }
    }

    fn step(&mut self, kind: u8, why: String, args: &[&str]) -> Plan<()> {
        for a in args.iter().filter(|a| a.starts_with('/')) {
            if a.len() > MAX_STEP_PATH {
                return ask(format!("The name {}... is too long for a plan.", &a[..a.floor_char_boundary(50)]));
            }
        }
        self.steps.push(Step { kind, why, args: args.iter().map(|a| a.to_string()).collect() });
        Ok(())
    }

    // --- looking at files, as they will be after the steps so far --------------

    fn list(&self, folder: &str) -> Option<Vec<Found>> {
        if self.gone.iter().any(|g| g == folder) {
            return None;
        }
        let mut all = self.world.list(folder);
        if all.is_none() && self.made.iter().any(|(p, f)| *f && p == folder) {
            all = Some(Vec::new());
        }
        let mut all = all?;
        all.retain(|f| !self.gone.contains(&join(folder, &f.name)));
        for (p, f) in self.made.iter().filter(|(p, _)| parent(p) == folder) {
            if !all.iter().any(|a| a.name == name(p)) {
                all.push(Found { name: name(p).to_string(), folder: *f, changed: self.world.now() });
            }
        }
        Some(all)
    }

    /// What is at `path`: Some(true) for a folder.
    fn look(&self, path: &str) -> Option<bool> {
        if path == "/" || path == HOME {
            return Some(true);
        }
        self.list(parent(path))?.iter().find(|f| f.name == name(path)).map(|f| f.folder)
    }

    /// Everything below `folder`, each folder after what is in it.
    fn below(&self, folder: &str, out: &mut Vec<(String, Found)>) {
        for f in self.list(folder).unwrap_or_default() {
            if out.len() >= MAX_LOOK {
                return;
            }
            let path = join(folder, &f.name);
            if f.folder {
                self.below(&path, out);
            }
            out.push((path, f));
        }
    }

    fn make(&mut self, path: &str, folder: bool) {
        self.gone.retain(|g| g != path);
        self.made.push((path.to_string(), folder));
    }

    fn drop(&mut self, path: &str) {
        self.made.retain(|(m, _)| m != path);
        self.gone.push(path.to_string());
    }

    /// The path a name stands for, whether or not anything is there.
    fn path(&self, said: &str) -> Plan<String> {
        let said = said.trim_end_matches('/');
        let full = if said.starts_with('/') { said.to_string() } else { join(HOME, said) };
        let bad = full.split('/').skip(1).any(|p| matches!(p, "" | "." | ".."));
        if bad || !full.bytes().all(|b| (b' '..=b'~').contains(&b)) {
            return ask(format!("\"{said}\" is not a name I can use."));
        }
        Ok(full)
    }

    /// Find something that exists by its path, or by its name anywhere at home.
    fn existing(&self, said: &str, wanted: Option<bool>) -> Plan<(String, bool)> {
        // "my list" may be the name, or the list that is mine.
        match self.exactly(said, wanted) {
            Err(Trouble::Ask(lines)) if lines.len() == 1 && said.starts_with("my ") => {
                self.exactly(&said[3..], wanted).map_err(|_| Trouble::Ask(lines))
            }
            other => other,
        }
    }

    fn exactly(&self, said: &str, wanted: Option<bool>) -> Plan<(String, bool)> {
        let what = if wanted == Some(true) { "folder" } else { "file" };
        if said.eq_ignore_ascii_case("home") && wanted != Some(false) {
            return Ok((HOME.to_string(), true));
        }
        let path = self.path(said)?;
        if let Some(f) = self.look(&path).filter(|f| wanted.is_none_or(|w| w == *f)) {
            return Ok((path, f));
        }
        if !said.contains('/') {
            let mut all = Vec::new();
            self.below(HOME, &mut all);
            all.retain(|(_, f)| wanted.is_none_or(|w| w == f.folder));
            // The exact name first, then any case, then without the ending.
            let tests: [&dyn Fn(&str) -> bool; 3] = [
                &|n| n == said,
                &|n| n.eq_ignore_ascii_case(said),
                &|n| n.rsplit_once('.').is_some_and(|(n, _)| n.eq_ignore_ascii_case(said)),
            ];
            for t in tests {
                let hits: Vec<_> = all.iter().filter(|(_, f)| t(&f.name)).collect();
                match hits[..] {
                    [] => {}
                    [(p, f)] => return Ok((p.clone(), f.folder)),
                    _ => {
                        let mut lines = alloc::vec![format!("There are {} called {said}. Say which one, with its folder:", hits.len())];
                        lines.extend(hits.iter().take(8).map(|(p, _)| format!("  {p}")));
                        return Err(Trouble::Ask(lines));
                    }
                }
            }
        }
        ask(format!("There is no {what} called {said}."))
    }

    fn folder(&self, said: &str) -> Plan<String> {
        self.existing(said, Some(true)).map(|(p, _)| p)
    }

    /// Take "in X" or the like off the end.
    fn place<'c>(&self, c: &'c [Token]) -> Plan<(&'c [Token], Option<String>)> {
        let Some(i) = c.iter().rposition(|t| is_one_of(t, &["in", "into", "inside", "under", "from"])) else {
            return Ok((c, None));
        };
        let said = names(&c[i + 1..]);
        if said.is_empty() || said.len() > 1 {
            return unclear(format!("Which folder do you mean by \"{}\"?", phrase(&c[i + 1..])));
        }
        Ok((&c[..i], Some(self.folder(&said[0])?)))
    }

    // --- one function for each kind of request ---------------------------------

    fn open(&mut self, c: &[Token]) -> Plan<()> {
        let said = phrase(strip(c, &["the", "a", "an", "app", "file", "folder"]));
        if said.is_empty() {
            return ask("What should I open?".to_string());
        }
        let lower = said.to_ascii_lowercase();
        let lower = lower.trim_end_matches(" app");
        if let Some((app, _)) = APPS.iter().find(|(_, names)| names.contains(&lower)) {
            return self.step(step::OPEN, format!("You asked to open {said}."), &[app, ""]);
        }
        if lower.ends_with("log") && !said.contains('.') {
            return self.open_log();
        }
        let (path, folder) = match self.existing(&said, None) {
            Err(Trouble::Ask(l)) if l.len() == 1 => return unclear(format!("There is no app or file called {said}.")),
            other => other?,
        };
        let app = if folder { "files" } else { "editor" };
        self.step(step::OPEN, format!("You asked to open {said}."), &[app, &path])
    }

    fn open_log(&mut self) -> Plan<()> {
        self.step(step::OPEN, "Everything done for you is recorded there.".to_string(), &["editor", "/system/actions.log"])
    }

    fn find(&mut self, c: &[Token]) -> Plan<()> {
        let (c, folder) = self.place(c)?;
        let said = phrase(strip(c, &["for", "the", "a", "all", "any", "my", "file", "files", "folder", "folders", "named", "called", "with", "name"]));
        if said.is_empty() {
            return ask("What name should I look for?".to_string());
        }
        let folder = folder.unwrap_or(HOME.to_string());
        self.step(step::FIND, format!("You asked to find {said}."), &[&said, &folder])
    }

    fn question(&mut self, c: &[Token]) -> Plan<()> {
        // "show the calculator"
        let said = phrase(strip(&c[1..], &["me", "the", "my"])).to_ascii_lowercase();
        if word(&c[0]) == "show" && APPS.iter().any(|(_, n)| n[1..].contains(&said.as_str()) || n[0] == said && said != "files") {
            return self.open(&c[1..]);
        }
        let has = |list: &[&str]| c.iter().any(|t| is_one_of(t, list));
        let report = if has(&["memory", "ram"]) {
            "memory"
        } else if has(&["disk", "space", "storage"]) {
            "disk"
        } else if has(&["running", "processes", "programs", "cpu", "processor", "busy"]) {
            "running"
        } else if has(&["time", "date", "day", "clock"]) {
            "time"
        } else if has(&["log", "history", "did", "done"]) {
            return self.open_log();
        } else if is_one_of(&c[0], &["show", "list"]) || has(&["files", "in"]) {
            let (before, folder) = self.place(c)?;
            let folder = match folder {
                Some(f) => f,
                None => match phrase(strip(&before[1..], &["me", "the", "my", "all", "files", "folder", "folders", "what", "is", "are"])) {
                    s if s.is_empty() => HOME.to_string(),
                    s => match self.existing(&s, None)? {
                        (f, true) => f,
                        (f, false) => return self.step(step::OPEN, format!("You asked to see {s}."), &["editor", &f]),
                    },
                },
            };
            return self.step(step::LIST, format!("You asked what is in {folder}."), &[&folder]);
        } else if has(&["can", "do"]) {
            return Err(Trouble::Help);
        } else {
            return unclear(format!("I cannot answer \"{}\" without a model. Type help to see what I can do.", phrase(c)));
        };
        self.step(step::REPORT, format!("You asked about {}.", if report == "running" { "programs" } else { report }), &[report])
    }

    fn create(&mut self, c: &[Token]) -> Plan<()> {
        // What to write comes last, exactly as it was typed.
        let (c, text) = match c.iter().position(|t| is_one_of(t, &["saying", "says", "containing"])) {
            Some(i) => (&c[..i], self.typed(&c[i + 1..])),
            None => (c, String::new()),
        };
        let (c, place) = self.place(c)?;
        let folder = c.iter().take(3).any(|t| is_one_of(t, &["folder", "directory"]));
        let marked = c.iter().any(|t| is_one_of(t, &["called", "named"]));
        let c = strip(c, &["me", "a", "an", "the", "new", "empty", "folder", "directory", "file", "note", "text", "document", "called", "named"]);
        let said = phrase(c);
        let kind = if folder { "folder" } else { "file" };
        // Several words are only a name if the user said so.
        if said.is_empty() || c.len() > 1 && !marked {
            return unclear(format!("What should the {kind} be called? Say: make a {kind} called NAME."));
        }
        if folder && !text.is_empty() {
            return ask("A folder cannot hold text. Ask for a file instead.".to_string());
        }
        if text.len() > MAX_CONTENT {
            return ask("That text is too long for one step. Use the editor.".to_string());
        }
        let mut path = match &place {
            Some(f) => self.path(&join(f, &said))?,
            None => self.path(&said)?,
        };
        if !folder && !name(&path).contains('.') {
            path += ".txt";
        }
        self.at_home(&path)?;
        self.free(&path)?;
        if self.look(parent(&path)) != Some(true) {
            return ask(format!("There is no folder {}.", parent(&path)));
        }
        self.make(&path, folder);
        let why = format!("You asked for a {kind} called {}.", name(&path));
        if folder {
            self.step(step::NEW_FOLDER, why, &[&path])
        } else {
            self.step(step::NEW_FILE, why, &[&path, &text])
        }
    }

    /// The words of the user from the first of `c` on, untouched.
    fn typed(&self, c: &[Token]) -> String {
        match c {
            [] => String::new(),
            [one] if one.quoted => one.text.clone(),
            [first, ..] => {
                let mut s = String::new();
                let mut end = first.start;
                for t in c {
                    if t.start > end {
                        s.push(' ');
                    }
                    s += &t.text;
                    end = t.start + t.text.len() + 2 * t.quoted as usize;
                }
                s
            }
        }
    }

    fn append(&mut self, c: &[Token]) -> Plan<()> {
        let Some(i) = c.iter().rposition(|t| is_one_of(t, &["to"])) else {
            return unclear("Which file should I add that to? Say: add WORDS to FILE.".to_string());
        };
        let text = self.typed(&c[..i]);
        let said = phrase(strip(&c[i + 1..], &["the", "file", "note"]));
        if text.is_empty() || said.is_empty() {
            return unclear("Say: add WORDS to FILE.".to_string());
        }
        if text.len() > MAX_CONTENT {
            return ask("That text is too long for one step. Use the editor.".to_string());
        }
        let (path, _) = self.existing(&said, Some(false))?;
        self.at_home(&path)?;
        self.step(step::APPEND, format!("You asked to add to {}.", name(&path)), &[&path, &text])
    }

    fn relocate(&mut self, c: &[Token], kind: u8) -> Plan<()> {
        let verb = if kind == step::COPY { "copy" } else { "move" };
        let Some(i) = c.iter().rposition(|t| is_one_of(t, &["to", "into", "in", "as"])) else {
            return unclear(format!("Where to? Say: {verb} FILE to PLACE."));
        };
        let to = phrase(strip(&c[i + 1..], &["the", "folder"]));
        let from = names(strip(&c[..i], &["the", "file", "folder"]));
        if to.is_empty() || from.is_empty() {
            return unclear(format!("Say: {verb} FILE to PLACE."));
        }
        // To a folder that exists, or else to a new name.
        let (target, inside) = match self.existing(&to, Some(true)) {
            Ok((f, _)) => (f, true),
            Err(Trouble::Ask(l)) if l.len() > 1 => return Err(Trouble::Ask(l)),
            _ => (String::new(), false),
        };
        if !inside && from.len() > 1 {
            return ask(format!("There is no folder called {to}."));
        }
        for said in from {
            let (old, folder) = self.existing(&said, None)?;
            if kind == step::MOVE || folder {
                self.at_home(&old)?;
            }
            if folder && kind == step::COPY {
                return ask("I can only copy files, not whole folders.".to_string());
            }
            let new = if inside {
                join(&target, name(&old))
            } else if to.contains('/') {
                self.path(&to)?
            } else {
                // A new name in the same folder, keeping the ending.
                let mut n = to.clone();
                if let (false, false, Some((_, e))) = (folder, n.contains('.'), name(&old).rsplit_once('.')) {
                    n = format!("{n}.{e}");
                }
                self.path(&join(parent(&old), &n))?
            };
            self.at_home(&new)?;
            if new == old || new.starts_with(&join(&old, "")) {
                return ask(format!("{old} is already there."));
            }
            self.free(&new)?;
            if self.look(parent(&new)) != Some(true) {
                return ask(format!("There is no folder {}.", parent(&new)));
            }
            if kind == step::MOVE {
                // What is inside moves along.
                let mut inner = Vec::new();
                if folder {
                    self.below(&old, &mut inner);
                }
                for (p, f) in inner {
                    self.drop(&p);
                    self.make(&format!("{new}{}", &p[old.len()..]), f.folder);
                }
                self.drop(&old);
            }
            self.make(&new, folder);
            self.step(kind, format!("You asked to {verb} {said}."), &[&old, &new])?;
        }
        Ok(())
    }

    fn delete(&mut self, c: &[Token]) -> Plan<()> {
        let asked = phrase(c);
        // "older than 30 days"
        let (c, before) = match c.iter().position(|t| is_one_of(t, &["older"])) {
            Some(i) => {
                let n = c.get(i + 2).and_then(|t| if word(t) == "a" || word(t) == "one" { Some(1) } else { t.text.parse::<u64>().ok() });
                let unit = match c.get(i + 3).map(word).unwrap_or("").trim_end_matches('s') {
                    "minute" => 60,
                    "hour" => 3600,
                    "day" => 86_400,
                    "week" => 7 * 86_400,
                    "month" => 30 * 86_400,
                    "year" => 365 * 86_400,
                    _ => 0,
                };
                let (Some(n), true) = (n, unit > 0) else {
                    return unclear("How old? Say, for example: older than 30 days.".to_string());
                };
                let age = n.checked_mul(unit).unwrap_or(u64::MAX);
                // "in X" may come before or after the age.
                let mut rest = c[..i].to_vec();
                rest.extend_from_slice(&c[i + 4..]);
                (rest, Some(self.world.now().saturating_sub(age)))
            }
            None => (c.to_vec(), None),
        };
        let group = before.is_some()
            || c.iter().any(|t| is_one_of(t, &["all", "every", "everything"]) || !t.quoted && t.text.contains('*'));
        let mut paths = Vec::new();
        if group {
            let (c, folder) = self.place(&c)?;
            let everything = c.iter().any(|t| is_one_of(t, &["everything"]));
            let c = strip(c, &["all", "every", "everything", "the", "my", "of", "that", "are"]);
            let said: Vec<&Token> = c.iter().filter(|t| !is_one_of(t, &["file", "files", "that", "are"])).collect();
            let keep: alloc::boxed::Box<dyn Fn(&str) -> bool> = match said[..] {
                [] if folder.is_some() || before.is_some() => alloc::boxed::Box::new(|_| true),
                [] => return ask("Everything in which folder?".to_string()),
                [t] => {
                    let w = t.lower.clone();
                    match w.trim_start_matches('*') {
                        // "*" alone, "*.txt" or "txt"
                        "" => alloc::boxed::Box::new(|_| true),
                        "text" => alloc::boxed::Box::new(|n: &str| n.ends_with(".txt")),
                        e if !e.contains('*') && (w.starts_with('*') || e.len() <= 4) => {
                            let e = format!("{}{e}", if e.starts_with('.') || w.starts_with('*') { "" } else { "." });
                            alloc::boxed::Box::new(move |n: &str| n.ends_with(&e))
                        }
                        _ => return unclear(format!("I do not know which files \"{asked}\" means.")),
                    }
                }
                _ => return unclear(format!("I do not know which files \"{asked}\" means.")),
            };
            let folder = folder.unwrap_or(HOME.to_string());
            let mut all = Vec::new();
            self.below(&folder, &mut all);
            for (p, f) in all {
                let old = before.is_none_or(|b| f.changed < b);
                let wanted = if f.folder { everything && before.is_none() } else { keep(&f.name.to_ascii_lowercase()) };
                if old && wanted {
                    paths.push(p);
                }
            }
            if paths.is_empty() {
                return ask(format!("Nothing in {folder} matches that."));
            }
        } else {
            for said in names(strip(&c, &["the", "file", "files", "folder", "folders"])) {
                let (path, folder) = self.existing(&said, None)?;
                if folder {
                    let mut all = Vec::new();
                    self.below(&path, &mut all);
                    paths.extend(all.into_iter().map(|(p, _)| p));
                }
                paths.push(path);
            }
            if paths.is_empty() {
                return ask("What should I delete?".to_string());
            }
        }
        let mut once: Vec<String> = Vec::new();
        for p in paths {
            self.at_home(&p)?;
            if !once.contains(&p) {
                once.push(p);
            }
        }
        if once.len() > MAX_STEPS * MAX_PATHS {
            return ask(format!("That would delete {} files, more than one plan may. Ask for a smaller part.", once.len()));
        }
        for part in once.chunks(MAX_PATHS) {
            let args: Vec<&str> = part.iter().map(|s| s.as_str()).collect();
            self.step(step::DELETE, format!("You asked to delete {asked}."), &args)?;
        }
        for p in once {
            self.drop(&p);
        }
        Ok(())
    }

    fn stop(&mut self, c: &[Token]) -> Plan<()> {
        let said = phrase(strip(c, &["the", "program", "process", "app"]));
        if said.is_empty() {
            return ask("Which program should I stop?".to_string());
        }
        let lower = said.to_ascii_lowercase();
        let name = APPS.iter().find(|(_, n)| n.contains(&lower.as_str())).map_or(lower.as_str(), |(a, _)| *a);
        let hits: Vec<u64> = self.world.programs().into_iter().filter(|(_, n)| n == name).map(|(id, _)| id).collect();
        if hits.is_empty() {
            return ask(format!("No program called {said} is running."));
        }
        for id in hits {
            self.step(step::STOP, format!("You asked to stop {said}."), &[&id.to_string()])?;
        }
        Ok(())
    }

    // --- limits, so that a plan does not fail later ------------------------------

    fn at_home(&self, path: &str) -> Plan<()> {
        if path == HOME || !path.starts_with("/home/") {
            return ask(format!("I may only change files inside /home, not {path}."));
        }
        Ok(())
    }

    fn free(&self, path: &str) -> Plan<()> {
        if self.look(path).is_some() {
            return ask(format!("{path} already exists, and I do not replace files."));
        }
        Ok(())
    }
}

/// Drop leading words that carry no meaning.
fn strip<'c>(mut c: &'c [Token], words: &[&str]) -> &'c [Token] {
    while let [first, rest @ ..] = c {
        if !is_one_of(first, words) {
            break;
        }
        c = rest;
    }
    c
}

fn phrase(c: &[Token]) -> String {
    let words: Vec<&str> = c.iter().map(|t| t.text.as_str()).collect();
    words.join(" ")
}

/// "a, b and c" as separate names. A name may have spaces in it.
fn names(c: &[Token]) -> Vec<String> {
    c.split(|t| is_one_of(t, &["and", ","])).map(|p| phrase(strip(p, &["the", "file", "folder"]))).filter(|s| !s.is_empty()).collect()
}
