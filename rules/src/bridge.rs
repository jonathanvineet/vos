//! What VOS and `scripts/bridge.py` say to each other over the second serial port.
//!
//! Lines of fields separated by tabs, with tab, newline and backslash written as
//! `\\t`, `\\n` and `\\\\`. Every line about a request has its number, so an answer to
//! one that was given up is never taken for the answer to the next.
//!
//! To the model: `hello`; then for each request `ask` (number, date, words), any
//! number of `file` (number, "file" or "folder", days since it changed, path) and
//! `program` (number, name), and `go` (number).
//! From it: `name` (what it is called); `wait` (number) while it is thinking;
//! `say` (number, text), `step` (number, action, what it needs) and `end` (number).

use crate::{join, World, HOME};
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

pub const HELLO: &str = "\nhello\n";
/// Names of files that are sent along.
const MAX_FILES: usize = 150;
/// Longest line that is taken from the model.
const MAX_INPUT: usize = 4096;

fn line(fields: &[&str]) -> String {
    let mut s = String::new();
    for (i, f) in fields.iter().enumerate() {
        if i > 0 {
            s.push('\t');
        }
        for c in f.chars() {
            match c {
                '\t' => s += "\\t",
                '\n' => s += "\\n",
                '\\' => s += "\\\\",
                ' '..='~' => s.push(c),
                _ => s.push('?'),
            }
        }
    }
    s.push('\n');
    s
}

fn fields(line: &str) -> Vec<String> {
    let mut all = alloc::vec![String::new()];
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        let last = all.last_mut().unwrap();
        match c {
            '\t' => all.push(String::new()),
            '\\' => match chars.next() {
                Some('t') => last.push('\t'),
                Some('n') => last.push('\n'),
                Some(c) => last.push(c),
                None => {}
            },
            c => last.push(c),
        }
    }
    all
}

/// Everything that is sent about a request: the words, the names of the files at
/// home, and the names of programs. Never what is in a file.
pub fn request(id: u32, words: &str, world: &dyn World) -> String {
    let id = id.to_string();
    let now = world.now();
    let (y, m, d, h, min, _) = vos_abi::calendar(now);
    let mut s = line(&["ask", &id, &format!("{y}-{m:02}-{d:02} {h:02}:{min:02}"), words]);
    // Nearest first, so that what is left out is deep down.
    let mut folders = alloc::vec![HOME.to_string()];
    let (mut at, mut n) = (0, 0);
    while let Some(folder) = folders.get(at).cloned() {
        at += 1;
        for f in world.list(&folder).unwrap_or_default() {
            if n == MAX_FILES {
                folders.clear();
                break;
            }
            n += 1;
            let path = join(&folder, &f.name);
            let days = now.saturating_sub(f.changed) / 86_400;
            s += &line(&["file", &id, if f.folder { "folder" } else { "file" }, &days.to_string(), &path]);
            if f.folder {
                folders.push(path);
            }
        }
    }
    for (_, name) in world.programs() {
        s += &line(&["program", &id, &name]);
    }
    s + &line(&["go", &id])
}

#[derive(Debug, PartialEq)]
pub enum Heard {
    Name(String),
    Wait(u32),
    Say(u32, String),
    Step(u32, Vec<String>),
    End(u32),
}

/// Puts what arrives together into lines. What makes no sense is left out.
#[derive(Default)]
pub struct Reader {
    line: Vec<u8>,
    /// The line became too long, so the rest of it is dropped too.
    skip: bool,
}

impl Reader {
    pub fn take(&mut self, data: &[u8]) -> Vec<Heard> {
        let mut all = Vec::new();
        for &b in data {
            if b == b'\n' {
                if !core::mem::take(&mut self.skip) {
                    all.extend(core::str::from_utf8(&self.line).ok().and_then(understand));
                }
                self.line.clear();
            } else if self.line.len() < MAX_INPUT {
                self.line.push(b);
            } else {
                self.skip = true;
            }
        }
        all
    }
}

fn understand(line: &str) -> Option<Heard> {
    let mut f = fields(line).into_iter();
    let what = f.next()?;
    let first = f.next()?;
    if what == "name" {
        return Some(Heard::Name(first));
    }
    let id = first.parse().ok()?;
    match what.as_str() {
        "wait" => Some(Heard::Wait(id)),
        "say" => Some(Heard::Say(id, f.next()?)),
        "step" => Some(Heard::Step(id, f.collect())),
        "end" => Some(Heard::End(id)),
        _ => None,
    }
}
