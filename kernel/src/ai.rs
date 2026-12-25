//! The kernel's side of the AI service.
//!
//! The service is an ordinary process that can look at files and suggest plans.
//! It cannot change anything. Here its steps are checked, put into our own
//! words, shown to the user, carried out once allowed, and logged. So whatever
//! model answers, and whatever that model has read, nothing is changed that the
//! user did not see.
//!
//! Two threads: `keeper` keeps the service running and reads what it says, and
//! `runner` owns the plan. The desktop shows `view()` and never waits for them.

use crate::object::{self, Endpoint, Handle, Message, Object};
use crate::process::{self, Process};
use crate::sched::{self, Tid};
use crate::sync::Lock;
use crate::{bridge, desktop, files, log, mem, settings, time, window};
use alloc::collections::VecDeque;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::AtomicUsize;
use vos_abi::plan::{ask, step, tell, MAX_CONTENT, MAX_LINE, MAX_PATHS, MAX_SAY, MAX_STEPS, MAX_STEP_PATH};
use vos_abi::{plan, right, setting, Error, MAX_MESSAGE};
use vos_fs::{Id, ROOT};

/// How long the service may take over a plan.
const PLANNING_US: u64 = 60_000_000;
const LOG: &str = "system/actions.log";
const OLD_LOG: &str = "system/actions.old";
/// What the service does by itself, kept apart so that however much there is, it
/// cannot push out what was asked and done.
const OWN_LOG: &str = "system/ai.log";
const OWN_OLD_LOG: &str = "system/ai.old";
const MAX_LOG: u64 = 256 * 1024;
/// Lines one step may show as its result.
const MAX_RESULT: usize = 40;
/// Changes the service may make by itself in a minute.
const MAX_PRIORITY: u32 = 30;

// --- what the desktop sees --------------------------------------------------

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Service {
    Starting,
    Ready,
    Restarting,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Phase {
    Planning,
    /// Waiting for "Run plan".
    Review,
    Running,
    /// Waiting for an answer about the current step.
    Asking,
    Finished,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum State {
    Waiting,
    Running,
    Asking,
    Done,
    Skipped,
    Failed,
}

/// One step as the user sees it. All of it is in the system's words except
/// `why`.
#[derive(Clone)]
pub struct Row {
    pub title: String,
    pub permission: &'static str,
    pub why: String,
    pub state: State,
    /// Exactly what is touched, and later what came of it.
    pub lines: Vec<String>,
    /// For steps that ask: what cannot be undone, and the two answers.
    pub warning: &'static str,
    pub no: &'static str,
    pub yes: String,
}

#[derive(Clone)]
pub struct Plan {
    pub id: u32,
    pub words: String,
    pub phase: Phase,
    pub rows: Vec<Row>,
    /// The step being done or asked about.
    pub at: usize,
    /// Name of what made it, once it is complete.
    pub by: String,
    /// The service's words.
    pub said: Vec<String>,
    /// Ours, when something went wrong.
    pub trouble: Option<String>,
}

#[derive(Clone)]
pub struct View {
    pub service: Service,
    /// Name of what is answering.
    pub backend: String,
    pub plan: Option<Plan>,
}

static VIEW: Lock<Option<Arc<View>>> = Lock::new(None);

pub fn view() -> Option<Arc<View>> {
    VIEW.lock().clone()
}

// --- what the desktop asks for ----------------------------------------------

pub enum Command {
    Ask(String),
    /// Everything below names the plan, and `Answer` the step, so that a late
    /// key press cannot answer a question the user has not seen.
    Run(u32),
    Answer(u32, usize, bool),
    /// Give up planning, or do no more steps.
    Stop(u32),
    /// The user has read the result.
    Close(u32),
}

enum Input {
    Command(Command),
    Started(Arc<Endpoint>, Arc<Process>),
    Message(Vec<u8>),
    Ended,
}

static INPUT: Lock<VecDeque<Input>> = Lock::new(VecDeque::new());
static RUNNER: Lock<Option<Tid>> = Lock::new(None);

fn give(i: Input) {
    INPUT.lock().push_back(i);
    let runner = *RUNNER.lock();
    if let Some(t) = runner {
        sched::unpark(t);
    }
}

pub fn command(c: Command) {
    give(Input::Command(c));
}

pub fn init() {
    let t = sched::spawn(sched::NORMAL, runner, 0);
    *RUNNER.lock() = Some(t);
    sched::spawn(sched::NORMAL, keeper, 0);
}

// --- keeping the service alive ----------------------------------------------

extern "C" fn keeper(_: usize) {
    let account = Arc::new(AtomicUsize::new(0));
    let mut pause = 250;
    loop {
        let begin = time::micros();
        if let Err(e) = serve(&account) {
            log!("ai: the service could not start: {:?}", e);
        }
        give(Input::Ended);
        // Quickly the first time, then more slowly while it keeps failing.
        pause = if time::micros() - begin > 10_000_000 { 250 } else { (pause * 2).min(8000) };
        sched::sleep_ms(pause);
    }
}

/// Start the service and pass on what it says until it ends.
fn serve(account: &Arc<AtomicUsize>) -> Result<(), Error> {
    let (ours, theirs) = object::channel(account)?;
    let Object::Channel(end) = ours.object else { return Err(Error::BadHandle) };
    // It may look, and nothing else.
    let look = |object| Handle { object, rights: right::READ };
    let mut handles = alloc::vec![Handle::new(Object::Console), theirs];
    handles.extend(files::app_handles().map(|h| look(h.object)));
    handles.push(look(Object::System));
    if bridge::present() {
        handles.push(Handle::new(Object::Bridge));
    }
    // The rogue does its worst, to test everything below.
    let program = if cfg!(feature = "rogue-ai") { "rogue" } else { "ai" };
    let p = process::spawn(program, b"", handles, None)?;
    give(Input::Started(end.clone(), p.clone()));
    loop {
        match end.recv(u64::MAX, |_| Ok(())) {
            // A handle in a message is not wanted, and is closed here.
            Ok(m) => {
                // However much it says, it waits for the runner like anyone.
                while INPUT.lock().len() >= 32 {
                    sched::sleep_ms(5);
                }
                give(Input::Message(m.data));
            }
            Err(_) => break,
        }
    }
    // It may have closed the channel and carried on.
    p.kill();
    let _ = p.wait(u64::MAX);
    Ok(())
}

// --- steps ------------------------------------------------------------------

/// A step that has been checked.
enum Act {
    Open(String, String),
    Find(String, String),
    List(String),
    Report(String),
    NewFolder(String),
    NewFile(String, String),
    Append(String, String),
    Move(String, String),
    Copy(String, String),
    Set(usize, i32),
    Delete(Vec<String>),
    Stop(u64),
    Power(bool),
}

impl Act {
    /// It only looks.
    fn looks(&self) -> bool {
        matches!(self, Act::Open(..) | Act::Find(..) | Act::List(_) | Act::Report(_))
    }
    /// It cannot be undone, so the user is asked about it on its own.
    fn asks(&self) -> bool {
        matches!(self, Act::Delete(_) | Act::Stop(..) | Act::Power(_))
    }
}

/// Printable, on one line, and no longer than `max`.
fn clean(text: &str, max: usize) -> String {
    text.chars().take(max).map(|c| if (' '..='~').contains(&c) { c } else { '?' }).collect()
}

/// Break text into lines, between words where possible.
fn wrap(text: &str) -> Vec<String> {
    let mut lines = Vec::new();
    for part in text.split('\n') {
        let mut rest = clean(part, MAX_MESSAGE);
        while rest.len() > MAX_LINE {
            let at = rest[..MAX_LINE].rfind(' ').filter(|&i| i > MAX_LINE / 2).map_or(MAX_LINE, |i| i + 1);
            let tail = rest.split_off(at);
            lines.push(core::mem::replace(&mut rest, tail));
        }
        lines.push(rest);
    }
    lines
}

fn name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// A path that means exactly what it looks like.
fn path(p: &str) -> Result<String, String> {
    let plain = p.len() <= MAX_STEP_PATH && p.bytes().all(|b| (b' '..=b'~').contains(&b));
    let whole = p.strip_prefix('/').is_some_and(|r| {
        r.is_empty() || r.split('/').all(|n| !matches!(n, "" | "." | "..") && n.trim() == n)
    });
    if plain && whole { Ok(p.to_string()) } else { Err(format!("\"{}\" is not a path it may use", clean(p, 60))) }
}

/// A path whose contents a plan may change.
fn home(p: &str) -> Result<String, String> {
    let p = path(p)?;
    if p.starts_with("/home/") { Ok(p) } else { Err(format!("{p} is not something inside /home")) }
}

/// Turn what the service sent into a step we understand and can describe, or
/// say why not.
fn check(fields: &[&str]) -> Result<(Act, Row), String> {
    let [kind, why, args @ ..] = fields else { return Err("a step was incomplete".to_string()) };
    let &[kind] = kind.as_bytes() else { return Err("a step was incomplete".to_string()) };
    let mut lines = Vec::new();
    let mut at = |label: &str, p: &str| lines.extend(wrap(&format!("{label}{p}")));
    let (act, title, permission) = match (kind, args) {
        (step::OPEN, [app, what]) => {
            let title = desktop::app_title(app).ok_or("there is no such app")?;
            let what = if what.is_empty() { String::new() } else { path(what)? };
            let line = if what.is_empty() { format!("Open {title}") } else { format!("Open {} in {title}", name(&what)) };
            (Act::Open(app.to_string(), what), line, "Open apps")
        }
        (step::FIND, [word, folder]) if !word.is_empty() => {
            let (word, folder) = (clean(word, 60), path(folder)?);
            let line = format!("Find names with \"{word}\" in {folder}");
            (Act::Find(word, folder), line, "Look at files")
        }
        (step::LIST, [folder]) => {
            let folder = path(folder)?;
            let line = format!("List {folder}");
            (Act::List(folder), line, "Look at files")
        }
        (step::REPORT, [what @ ("memory" | "running" | "time" | "disk")]) => {
            let line = match *what {
                "memory" => "Look up how much memory is in use",
                "running" => "Look up what is running",
                "time" => "Look up the date and time",
                _ => "Look up how much room the disk has",
            };
            (Act::Report(what.to_string()), line.to_string(), "Look at the system")
        }
        (step::NEW_FOLDER, [p]) => {
            let p = home(p)?;
            at("", &p);
            let line = format!("Create the folder {}", name(&p));
            (Act::NewFolder(p), line, "Change files")
        }
        (step::NEW_FILE | step::APPEND, [p, text]) if text.len() <= MAX_CONTENT => {
            let p = home(p)?;
            let new = kind == step::NEW_FILE;
            at("", &p);
            if !text.is_empty() {
                at("Text: ", text);
            }
            let line = if new { format!("Create the file {}", name(&p)) } else { format!("Add text to {}", name(&p)) };
            let text = text.to_string();
            (if new { Act::NewFile(p, text) } else { Act::Append(p, text) }, line, "Change files")
        }
        (step::MOVE, [a, b]) => {
            let (a, b) = (home(a)?, home(b)?);
            at("From ", &a);
            at("To ", &b);
            let line = if name(&a) == name(&b) { format!("Move {}", name(&a)) } else { format!("Rename {} to {}", name(&a), name(&b)) };
            (Act::Move(a, b), line, "Change files")
        }
        (step::COPY, [a, b]) => {
            let (a, b) = (path(a)?, home(b)?);
            at("From ", &a);
            at("To ", &b);
            let line = format!("Copy {}", name(&a));
            (Act::Copy(a, b), line, "Change files")
        }
        (step::SET, [key, value]) => {
            let which = setting::find(key).ok_or("there is no such setting")?;
            let s = &setting::ALL[which];
            let to = s.parse(value).ok_or("a setting cannot have that value")?;
            let say = |v| s.name(v).map_or_else(|| format!("{v}"), String::from);
            at("", &format!("{} is {} now", s.key, say(settings::get(which))));
            // Only our words: the value has been read, and is written again.
            let line = format!("Set {} to {}", s.title.to_ascii_lowercase(), say(to));
            (Act::Set(which, to), line, "Change settings")
        }
        (step::DELETE, paths) if (1..=MAX_PATHS).contains(&paths.len()) => {
            let paths = paths.iter().map(|p| home(p)).collect::<Result<Vec<_>, _>>()?;
            for p in &paths {
                at("", p);
            }
            let line = if let [one] = &paths[..] { format!("Delete {}", name(one)) } else { format!("Delete {} items", paths.len()) };
            (Act::Delete(paths), line, "Delete files")
        }
        (step::STOP, [id]) => {
            let id: u64 = id.parse().map_err(|_| "a step was incomplete")?;
            // Its name comes from us, not from the service.
            let who = process::name(id).ok_or("that program is not running")?;
            at("", &format!("{who}, process {id}"));
            let line = format!("Stop {who}");
            (Act::Stop(id), line, "Stop programs")
        }
        (step::POWER, [what @ ("off" | "restart")]) => {
            let restart = *what == "restart";
            at("", "Every window is closed first");
            (Act::Power(restart), (if restart { "Restart VOS" } else { "Shut down VOS" }).to_string(), "Switch off")
        }
        _ => return Err(format!("a step of kind {kind} did not make sense")),
    };
    let (no, warning) = match act {
        Act::Delete(ref p) if p.len() == 1 => ("Keep it", "This cannot be undone."),
        Act::Delete(_) => ("Keep them", "This cannot be undone."),
        Act::Power(_) => ("Keep working", "You are asked about work that is not saved."),
        _ => ("Keep it running", "Work it has not saved is lost."),
    };
    let row = Row {
        yes: clean(&title, 30),
        title: clean(&title, 200),
        permission,
        why: clean(why, 150),
        state: State::Waiting,
        lines,
        warning,
        no,
    };
    Ok((act, row))
}

/// What an error means, after the name of what it happened to.
fn why(e: Error) -> String {
    e.why().to_string()
}

fn exists(fs: &files::Mounted, p: &str) -> bool {
    fs.find(ROOT, p).is_ok()
}

/// Identity and version of something, to notice if it is replaced or changed.
type Stamp = (Id, u64);

fn stamp(fs: &files::Mounted, p: &str) -> Result<Stamp, vos_fs::Error> {
    let s = fs.stat(fs.find(ROOT, p)?)?;
    Ok((s.id, s.version))
}

fn stamps(paths: &[String]) -> Result<Vec<Stamp>, String> {
    paths.iter().map(|p| files::with(|fs| stamp(fs, p)).map_err(|e| format!("{p} {}", why(e)))).collect()
}

/// The user wants the plan to stop, and the runner has not got to that yet.
fn stopping() -> bool {
    INPUT.lock().iter().any(|i| matches!(i, Input::Command(Command::Stop(_))))
}

fn size(bytes: u64) -> String {
    if bytes < 10 << 20 { format!("{} KB", bytes.div_ceil(1024)) } else { format!("{} MB", bytes >> 20) }
}

/// Carry out a step. The result is lines to show.
fn perform(act: &Act, asked: &[Stamp]) -> Result<Vec<String>, String> {
    let now = time::wall();
    let mut out = Vec::new();
    match act {
        Act::Open(app, what) => {
            desktop::request(app.as_bytes(), what.clone().into_bytes()).map_err(|_| "too much is being opened at once")?;
        }
        Act::Find(word, folder) => {
            let word = word.to_ascii_lowercase();
            let mut left = alloc::vec![folder.clone()];
            let mut more = 0;
            while let Some(f) = left.pop() {
                for (n, is_folder) in list(&f)? {
                    let p = format!("{}/{n}", f.trim_end_matches('/'));
                    if n.to_ascii_lowercase().contains(&word) {
                        if out.len() < MAX_RESULT { out.push(clean(&p, MAX_LINE)) } else { more += 1 }
                    }
                    if is_folder {
                        left.push(p);
                    }
                }
            }
            match (out.is_empty(), more) {
                (true, _) => out.push("Nothing found".to_string()),
                (_, 0) => {}
                _ => out.push(format!("and {more} more")),
            }
        }
        Act::List(folder) => {
            let all = list(folder)?;
            out.extend(all.iter().take(MAX_RESULT).map(|(n, f)| clean(&format!("{n}{}", if *f { "/" } else { "" }), MAX_LINE)));
            if all.is_empty() {
                out.push("It is empty".to_string());
            } else if all.len() > MAX_RESULT {
                out.push(format!("and {} more", all.len() - MAX_RESULT));
            }
        }
        Act::Report(what) => match what.as_str() {
            "memory" => {
                let (free, total) = mem::frame::stats();
                out.push(format!("{} of {} in use", size((total - free) as u64 * mem::PAGE), size(total as u64 * mem::PAGE)));
            }
            "disk" => {
                let (free, total) = files::with(|fs| Ok(fs.space())).map_err(why)?;
                out.push(format!("{} of {} free", size(free), size(total)));
            }
            "time" => {
                let (y, m, d, h, min, _) = vos_abi::calendar(now);
                out.push(format!("{y}-{m:02}-{d:02}, {h:02}:{min:02}"));
            }
            _ => {
                let mut all = process::list();
                all.sort_by_key(|p| core::cmp::Reverse(p.cpu));
                for p in all.iter().take(MAX_RESULT) {
                    let state = if p.running != 0 { "running" } else { "waiting" };
                    out.push(format!("{:<20}{state:<10}{:>6} s{:>10}", p.name(), p.cpu / 1_000_000, size(p.memory)));
                }
            }
        },
        Act::NewFolder(p) => {
            files::with(|fs| fs.create(ROOT, p, true, now)).map_err(|e| format!("{p} {}", why(e)))?;
        }
        Act::NewFile(p, text) => files::with(|fs| {
            let id = fs.create(ROOT, p, false, now)?;
            // All of it or nothing.
            fs.write(id, 0, text.as_bytes(), now).inspect_err(|_| {
                let _ = fs.remove(ROOT, p, now);
            })
        })
        .map_err(|e| format!("{p} {}", why(e)))?,
        Act::Append(p, text) => files::with(|fs| {
            let id = fs.find(ROOT, p)?;
            let size = fs.stat(id)?.size;
            let mut last = [b'\n'];
            if size > 0 {
                fs.read(id, size - 1, &mut last)?;
            }
            let line = format!("{}{text}\n", if last == [b'\n'] { "" } else { "\n" });
            fs.write(id, size, line.as_bytes(), now)
        })
        .map_err(|e| format!("{p} {}", why(e)))?,
        Act::Move(a, b) => files::with(|fs| {
            if exists(fs, b) {
                return Err(vos_fs::Error::Exists);
            }
            fs.rename(ROOT, a, b, now)
        })
        .map_err(|e| format!("{} {}", if e == Error::Exists { b } else { a }, why(e)))?,
        Act::Copy(a, b) => {
            let (from, size) = files::with(|fs| {
                let id = fs.find(ROOT, a)?;
                Ok((id, fs.stat(id)?.size))
            })
            .map_err(|e| format!("{a} {}", why(e)))?;
            let to = files::with(|fs| fs.create(ROOT, b, false, now)).map_err(|e| format!("{b} {}", why(e)))?;
            // In parts, so that others can use files in between.
            let mut buf = alloc::vec![0; 64 * 1024];
            let mut at = 0;
            // No more than there was at first, or a growing file never ends.
            let trouble = loop {
                if at >= size {
                    break None;
                }
                if stopping() {
                    break Some("the copy was stopped".to_string());
                }
                let n = files::with(|fs| {
                    let n = fs.read(from, at, &mut buf)?;
                    fs.write(to, at, &buf[..n], now)?;
                    Ok(n)
                });
                match n {
                    Ok(0) => break None,
                    Ok(n) => at += n as u64,
                    Err(e) => break Some(format!("{a} {}", why(e))),
                }
            };
            if let Some(t) = trouble {
                // Only what was made here, if it is still there.
                let _ = files::with(|fs| if fs.find(ROOT, b)? == to { fs.remove(ROOT, b, now) } else { Ok(()) });
                return Err(t);
            }
        }
        Act::Delete(paths) => {
            // What was approved, or nothing. Nobody else gets at the files
            // between looking and deleting.
            let r = files::with(|fs| {
                let same = paths.len() == asked.len() && paths.iter().zip(asked).all(|(p, s)| stamp(fs, p) == Ok(*s));
                if !same {
                    return Ok(Err("something changed after you were asked, so nothing was deleted".to_string()));
                }
                for (i, p) in paths.iter().enumerate() {
                    if let Err(e) = fs.remove(ROOT, p, now) {
                        return Ok(Err(format!("{p} {}, after {i} of {} were deleted", why(files::plain(e)), paths.len())));
                    }
                }
                Ok(Ok(()))
            });
            r.map_err(why)??;
        }
        Act::Set(which, value) => settings::set(*which, *value).map_err(why)?,
        Act::Power(restart) => desktop::leave(*restart),
        Act::Stop(id) => process::end(*id).map_err(|_| "it had already ended")?,
    }
    if !act.looks() {
        files::with(|fs| fs.commit()).map_err(|_| "the disk reported an error, so this may not last")?;
    }
    Ok(out)
}

/// Names in a folder, and whether each is a folder.
fn list(folder: &str) -> Result<Vec<(String, bool)>, String> {
    let id = files::with(|fs| fs.find(ROOT, folder)).map_err(|e| format!("{folder} {}", why(e)))?;
    let mut all: Vec<(String, bool)> = Vec::new();
    loop {
        let after = all.last().map_or("", |(n, _)| n.as_str());
        let next = files::with(|fs| Ok(fs.next(id, after)?.map(|(n, s)| (n.to_string(), s.folder))));
        match next.map_err(|e| format!("{folder} {}", why(e)))? {
            Some(n) => all.push(n),
            // What begins with a dot is not for people: the trash, unfinished files.
            None => {
                all.retain(|(n, _)| !n.starts_with('.'));
                return Ok(all);
            }
        }
    }
}

/// Add a line to the log that the user can read, and make it last.
fn record(line: &str) -> Result<(), Error> {
    write_log(LOG, OLD_LOG, line)
}

fn write_log(path: &str, old: &str, line: &str) -> Result<(), Error> {
    log!("ai: {}", line);
    let now = time::wall();
    let (y, m, d, h, min, s) = vos_abi::calendar(now);
    let line = format!("{y}-{m:02}-{d:02} {h:02}:{min:02}:{s:02}  {line}\n");
    files::with(|fs| {
        if fs.find(ROOT, path).and_then(|id| fs.stat(id)).is_ok_and(|s| s.size > MAX_LOG) {
            fs.rename(ROOT, path, old, now)?;
        }
        let id = match fs.find(ROOT, path) {
            Err(vos_fs::Error::NotFound) => fs.create(ROOT, path, false, now)?,
            other => other?,
        };
        let end = fs.stat(id)?.size;
        fs.write(id, end, line.as_bytes(), now)?;
        fs.commit()
    })
}

// --- the plan ---------------------------------------------------------------

struct Runner {
    view: View,
    /// One for each row of the plan.
    acts: Vec<Act>,
    /// What the step being asked about would touch, as it was when asked.
    stamp: Vec<Stamp>,
    service: Option<(Arc<Endpoint>, Arc<Process>)>,
    /// Whether the service has been given the current request.
    sent: bool,
    since: u64,
    next_id: u32,
    /// Start of the minute in which `changes` priorities were changed.
    minute: u64,
    changes: u32,
}

extern "C" fn runner(_: usize) {
    let mut r = Runner {
        view: View { service: Service::Starting, backend: String::new(), plan: None },
        acts: Vec::new(),
        stamp: Vec::new(),
        service: None,
        sent: false,
        since: 0,
        next_id: 1,
        minute: 0,
        changes: 0,
    };
    r.publish();
    loop {
        // The user goes ahead of the service, however much that has to say.
        let next = {
            let mut q = INPUT.lock();
            let first = q.iter().position(|i| matches!(i, Input::Command(_))).unwrap_or(0);
            q.remove(first)
        };
        let service = matches!(next, Some(Input::Message(_)));
        match next {
            Some(Input::Command(c)) => r.command(c),
            Some(Input::Started(end, p)) => r.service = Some((end, p)),
            Some(Input::Message(m)) => r.message(&m),
            Some(Input::Ended) => r.ended(),
            None if r.phase() == Some(Phase::Running) => r.advance(),
            None if r.phase() == Some(Phase::Planning) => {
                let deadline = r.since + PLANNING_US;
                if time::micros() >= deadline {
                    r.fail("The AI service took too long. It is being restarted.");
                    r.restart();
                } else {
                    sched::park_until(deadline);
                }
            }
            None => sched::park(),
        }
        // Nor can it hold up a plan that is under way.
        if service && r.phase() == Some(Phase::Running) {
            r.advance();
        }
    }
}

impl Runner {
    fn publish(&self) {
        let new = Some(Arc::new(self.view.clone()));
        let old = core::mem::replace(&mut *VIEW.lock(), new);
        drop(old);
        window::notify();
    }

    fn phase(&self) -> Option<Phase> {
        self.view.plan.as_ref().map(|p| p.phase)
    }

    /// The current plan, if it is this one.
    fn plan(&mut self, id: u32) -> Option<&mut Plan> {
        self.view.plan.as_mut().filter(|p| p.id == id)
    }

    /// Log something about the current plan.
    fn note(&self, line: &str) -> Result<(), Error> {
        let id = self.view.plan.as_ref().map_or(0, |p| p.id);
        record(&format!("#{id} {line}"))
    }

    /// End the plan with something the user should know.
    fn fail(&mut self, trouble: &str) {
        let _ = self.note(&format!("ended: {trouble}"));
        if let Some(p) = &mut self.view.plan {
            p.trouble = Some(trouble.to_string());
        }
        self.finish();
    }

    fn finish(&mut self) {
        if let Some(p) = &mut self.view.plan {
            for r in p.rows.iter_mut().filter(|r| matches!(r.state, State::Waiting | State::Asking | State::Running)) {
                r.state = State::Skipped;
            }
            p.phase = Phase::Finished;
        }
        self.publish();
    }

    fn restart(&mut self) {
        if let Some((_, p)) = &self.service {
            p.kill();
            // From now on, so that the next request waits for the new one.
            self.view.service = Service::Restarting;
            self.publish();
        }
    }

    fn command(&mut self, c: Command) {
        match c {
            Command::Ask(words) => {
                if !matches!(self.phase(), None | Some(Phase::Finished)) {
                    return;
                }
                let plan = Plan {
                    id: self.next_id,
                    words: clean(&words, 400),
                    phase: Phase::Planning,
                    rows: Vec::new(),
                    at: 0,
                    by: String::new(),
                    said: Vec::new(),
                    trouble: None,
                };
                self.next_id += 1;
                let line = format!("asked: {}", plan.words);
                self.view.plan = Some(plan);
                self.acts.clear();
                self.sent = false;
                self.since = time::micros();
                self.publish();
                let _ = self.note(&line);
                self.send();
            }
            Command::Run(id) => {
                let Some(p) = self.plan(id).filter(|p| p.phase == Phase::Review) else { return };
                p.phase = Phase::Running;
                let _ = self.note("started by you");
                self.publish();
            }
            Command::Answer(id, step, yes) => {
                let Some(p) = self.plan(id).filter(|p| p.phase == Phase::Asking && p.at == step) else { return };
                p.phase = Phase::Running;
                p.rows[step].state = if yes { State::Running } else { State::Skipped };
                let _ = self.note(&format!("step {} {} by you", step + 1, if yes { "approved" } else { "refused" }));
                if yes {
                    self.perform(step);
                } else {
                    self.view.plan.as_mut().unwrap().at += 1;
                    self.publish();
                }
            }
            Command::Stop(id) => match self.plan(id).map(|p| p.phase) {
                Some(Phase::Planning) => {
                    let _ = self.note("cancelled by you");
                    self.view.plan = None;
                    self.publish();
                    // It may still be thinking about it.
                    if self.sent {
                        self.restart();
                    }
                }
                Some(Phase::Review) => {
                    let _ = self.note("discarded by you");
                    self.view.plan = None;
                    self.publish();
                }
                Some(Phase::Running | Phase::Asking) => self.fail("You stopped the plan."),
                _ => {}
            },
            Command::Close(id) => {
                if self.plan(id).is_some_and(|p| p.phase == Phase::Finished) {
                    self.view.plan = None;
                    self.publish();
                }
            }
        }
    }

    /// Hand the request to the service, now or once it is ready.
    fn send(&mut self) {
        let Some(p) = self.view.plan.as_ref().filter(|p| p.phase == Phase::Planning) else { return };
        if self.sent || self.view.service != Service::Ready {
            return;
        }
        let Some((end, _)) = &self.service else { return };
        let m = plan::Message::new(ask::PLAN, p.id).field(&p.words);
        let data = m.bytes().unwrap_or(&[]).to_vec();
        self.sent = end.send(Message { data, handle: None }).is_ok();
    }

    fn ended(&mut self) {
        self.service = None;
        self.view.service = Service::Restarting;
        // Without anyone to look after them, everyone is equal again.
        process::reset_priorities();
        let _ = write_log(OWN_LOG, OWN_OLD_LOG, "the AI service stopped and is being restarted");
        if self.sent && self.phase() == Some(Phase::Planning) {
            // Not asked again: this request may be what stopped it.
            self.fail("The AI service stopped while planning. Nothing was changed.");
        }
        self.publish();
    }

    fn message(&mut self, m: &[u8]) {
        let Some((tag, request, fields)) = plan::open(m) else { return };
        let Some(fields) = fields.collect::<Option<Vec<&str>>>() else { return };
        match (tag, &fields[..]) {
            (tell::HELLO, [backend]) if self.view.service != Service::Ready => {
                self.view.service = Service::Ready;
                self.view.backend = clean(backend, 24);
                let _ = write_log(OWN_LOG, OWN_OLD_LOG, &format!("the AI service is ready: {}", self.view.backend));
                self.publish();
                self.send();
            }
            // A model was found. Only then may it go by another name.
            (tell::HELLO, [backend]) if bridge::present() && self.allowed() && clean(backend, 24) != self.view.backend => {
                self.changes += 1;
                self.view.backend = clean(backend, 24);
                let _ = write_log(OWN_LOG, OWN_OLD_LOG, &format!("the AI service now uses {}", self.view.backend));
                self.publish();
            }
            (tell::PRIORITY, [id, level]) => self.priority(id, level),
            (tell::STEP | tell::SAY | tell::END, _) => {
                if self.plan(request).is_none_or(|p| p.phase != Phase::Planning) {
                    return; // for a plan that was cancelled
                }
                self.planned(tag, &fields);
            }
            _ => {}
        }
    }

    fn planned(&mut self, tag: u8, fields: &[&str]) {
        let Some(p) = &mut self.view.plan else { return };
        match tag {
            tell::SAY => {
                if let (true, [line]) = (p.said.len() < MAX_SAY, fields) {
                    let line = clean(line, MAX_LINE);
                    p.said.push(line.clone());
                    let _ = self.note(&format!("answered: {line}"));
                }
            }
            tell::STEP => {
                let checked = if p.rows.len() < MAX_STEPS { check(fields) } else { Err("it had too many steps".to_string()) };
                match checked {
                    Ok((act, row)) => {
                        self.acts.push(act);
                        p.rows.push(row);
                    }
                    Err(e) => {
                        // All or nothing: the rest may depend on this one.
                        p.rows.clear();
                        self.acts.clear();
                        self.fail(&format!("The plan was refused: {e}."));
                    }
                }
            }
            _ => {
                let count = p.rows.len();
                let looks = self.acts.iter().all(|a| a.looks());
                p.by = if fields == ["Rules"] { "Rules".to_string() } else { self.view.backend.clone() };
                let by = p.by.clone();
                p.phase = match (count, looks) {
                    (0, _) => Phase::Finished,
                    (_, true) => Phase::Running,
                    _ => Phase::Review,
                };
                let _ = self.note(&format!("planned by {by}: {count} steps"));
                self.publish();
            }
        }
    }

    /// Do the next step, or ask about it.
    fn advance(&mut self) {
        let Some(p) = &mut self.view.plan else { return };
        let i = p.at;
        if i == p.rows.len() {
            let _ = self.note("finished");
            return self.finish();
        }
        if self.acts[i].asks() {
            if let Act::Delete(paths) = &self.acts[i] {
                match stamps(paths) {
                    Ok(s) => self.stamp = s,
                    Err(e) => return self.failed(i, e),
                }
            }
            p.phase = Phase::Asking;
            p.rows[i].state = State::Asking;
            log!("ai: waiting for an answer: {}", p.rows[i].title);
            return self.publish();
        }
        p.rows[i].state = State::Running;
        self.publish();
        self.perform(i);
    }

    fn perform(&mut self, i: usize) {
        let Some(p) = &self.view.plan else { return };
        // In the log first. What cannot be logged is not done.
        let what = format!("step {}: {}{}{}", i + 1, p.rows[i].title, if p.rows[i].lines.is_empty() { "" } else { ": " }, p.rows[i].lines.join(", "));
        if self.note(&what).is_err() && !self.acts[i].looks() {
            return self.failed(i, "it could not be written to the log, so it was not done".to_string());
        }
        match perform(&self.acts[i], &self.stamp) {
            Ok(lines) => {
                let _ = self.note(&format!("step {} done", i + 1));
                if let Some(p) = &mut self.view.plan {
                    p.rows[i].state = State::Done;
                    p.rows[i].lines.extend(lines);
                    p.at += 1;
                }
                self.publish();
            }
            Err(e) => self.failed(i, e),
        }
    }

    /// Later steps may depend on this one, so the plan ends here.
    fn failed(&mut self, i: usize, why: String) {
        let _ = self.note(&format!("step {} failed: {why}", i + 1));
        if let Some(p) = &mut self.view.plan {
            p.rows[i].state = State::Failed;
            p.rows[i].lines = wrap(&format!("Failed: {why}"));
        }
        self.finish();
    }

    /// Whether the service has not done too much by itself in this minute.
    fn allowed(&mut self) -> bool {
        let now = time::micros();
        if now - self.minute > 60_000_000 {
            (self.minute, self.changes) = (now, 0);
        }
        self.changes < MAX_PRIORITY
    }

    /// The one thing the service may do by itself: give a program a smaller or
    /// its normal share of the processor. Never more, so it cannot hurt anyone
    /// else, and a waiting program still gets its turn in the end.
    fn priority(&mut self, id: &str, level: &str) {
        let allowed = settings::on(setting::SHARE) && self.allowed();
        let (Ok(id), true) = (id.parse(), allowed) else { return };
        let low = match level {
            "low" => true,
            "normal" => false,
            _ => return,
        };
        if let Some(name) = process::set_low(id, low) {
            self.changes += 1;
            let _ = write_log(OWN_LOG, OWN_OLD_LOG, &format!("{name}, process {id}, now has {level} priority"));
        }
    }
}
