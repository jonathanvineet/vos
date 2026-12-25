//! The AI service. It is given nothing that can change anything: it reads files
//! and the list of programs, and suggests. `kernel/src/ai.rs` does the rest.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::{String, ToString};
use alloc::vec::Vec;
use vos::files;
use vos::{setting, sys, Error, Handle, MAX_MESSAGE};
use vos_abi::plan::{self, ask, tell, Message, MAX_LINE};
use vos_rules::bridge::{self, Heard, Reader};
use vos_rules::{Answer, Found, World};

vos::main!(main);

const KERNEL: Handle = Handle(1);
const SYSTEM: Handle = files::SYSTEM;
const LOOK_US: u64 = 2_000_000;
/// Only there if VOS was started with a model.
const BRIDGE: Handle = Handle(5);
/// It says that it is thinking more often than this.
const SILENCE_US: u64 = 10_000_000;
/// The kernel waits a little longer than this.
const THINKING_US: u64 = 55_000_000;

struct Machine;

impl World for Machine {
    fn setting(&self, which: usize) -> i32 {
        sys::settings(SYSTEM).map_or(setting::ALL[which].default, |s| s[which])
    }
    fn list(&self, folder: &str) -> Option<Vec<Found>> {
        let all = files::list(folder).ok()?;
        // Not what begins with a dot: the trash, and files being saved.
        Some(all.into_iter().filter(|(n, _)| !n.starts_with('.')).map(|(name, s)| Found { name, folder: s.folder != 0, changed: s.changed }).collect())
    }
    fn now(&self) -> u64 {
        sys::time()
    }
    fn programs(&self) -> Vec<(u64, String)> {
        let all = sys::processes(SYSTEM).unwrap_or_default();
        all.iter().filter(|p| p.system == 0).map(|p| (p.id, p.name().to_string())).collect()
    }
}

fn main(_: usize, _: &[u8]) -> u32 {
    send(Message::new(tell::HELLO, 0).field("Rules"));
    let mut model = Model::default();
    model.look();
    let mut watch = Watch { when: sys::clock(), seen: Vec::new() };
    let mut buf = [0; MAX_MESSAGE];
    loop {
        match sys::recv(KERNEL, &mut buf, LOOK_US) {
            Ok((n, _)) => {
                let Some((ask::PLAN, request, mut fields)) = plan::open(&buf[..n]) else { continue };
                if let Some(Some(words)) = fields.next() {
                    answer(request, words, &mut model);
                }
            }
            Err(Error::TimedOut) => {
                watch.look();
                model.look();
            }
            Err(_) => return 0,
        }
    }
}

fn send(m: Message) {
    let Some(data) = m.bytes() else { return };
    // The kernel takes messages as fast as it can deal with them.
    while sys::send(KERNEL, data, None) == Err(Error::Limit) {
        sys::sleep_ms(2);
    }
}

fn answer(request: u32, words: &str, model: &mut Model) {
    let mut a = vos_rules::plan(words, &Machine);
    let mut by = "Rules";
    let allowed = sys::settings(SYSTEM).map_or(true, |s| s[setting::MODEL] != 0);
    if a.unclear && !model.name.is_empty() && allowed {
        match model.ask(request, words) {
            Some(b) => {
                a = b;
                by = &model.name;
            }
            None => a.say.insert(0, "The model did not answer. Without it:".to_string()),
        }
    }
    for line in a.say {
        // Too long for one line: break it between words.
        let mut rest = line.as_str();
        while rest.len() > MAX_LINE {
            let end = rest.floor_char_boundary(MAX_LINE);
            let at = rest[..end].rfind(' ').filter(|&i| i > 0).unwrap_or(end);
            send(Message::new(tell::SAY, request).field(&rest[..at]));
            rest = rest[at..].trim_start();
        }
        send(Message::new(tell::SAY, request).field(rest));
    }
    for s in a.steps {
        let kind = [s.kind];
        let mut m = Message::new(tell::STEP, request).field(core::str::from_utf8(&kind).unwrap_or("")).field(&s.why);
        for arg in &s.args {
            m = m.field(arg);
        }
        if m.bytes().is_none() {
            // Better no plan than part of one.
            send(Message::new(tell::STEP, request));
            break;
        }
        send(m);
    }
    send(Message::new(tell::END, request).field(by));
}

/// The model at the other end of the bridge.
#[derive(Default)]
struct Model {
    /// Empty until it has answered.
    name: String,
    reader: Reader,
    /// There is no bridge.
    none: bool,
}

impl Model {
    fn write(&mut self, text: &str) {
        for part in text.as_bytes().chunks(512) {
            match sys::write(BRIDGE, part) {
                Ok(()) => {}
                // The user does not want it to be asked, for now.
                Err(Error::Denied) => return,
                Err(_) => return self.none = true,
            }
        }
    }

    fn read(&mut self) -> Vec<Heard> {
        let mut buf = [0; 512];
        let n = if self.none { 0 } else { sys::read(BRIDGE, 0, &mut buf).unwrap_or(0) };
        self.reader.take(&buf[..n])
    }

    /// See whether there is a model by now. Never waits.
    fn look(&mut self) {
        if self.none || !self.name.is_empty() {
            return;
        }
        for h in self.read() {
            if let Heard::Name(n) = h {
                self.name = n;
                send(Message::new(tell::HELLO, 0).field(&self.name));
                return;
            }
        }
        self.write(bridge::HELLO);
    }

    /// None if it does not answer.
    fn ask(&mut self, request: u32, words: &str) -> Option<Answer> {
        self.write(&bridge::request(request, words, &Machine));
        let begin = sys::clock();
        let mut heard = begin;
        let (mut steps, mut say) = (Vec::new(), String::new());
        loop {
            let now = sys::clock();
            if now - heard > SILENCE_US || now - begin > THINKING_US {
                return None;
            }
            let all = self.read();
            if all.is_empty() {
                sys::sleep_ms(2);
            }
            for h in all {
                match h {
                    Heard::Wait(r) if r == request => heard = now,
                    Heard::Say(r, text) if r == request => say = text,
                    Heard::Step(r, s) if r == request && steps.len() < 32 => steps.push(s),
                    Heard::End(r) if r == request => {
                        let mut a = vos_rules::suggested(&steps, &Machine);
                        if !say.is_empty() {
                            a.say.splice(0..0, say.lines().map(|l| l.to_string()));
                        }
                        return Some(a);
                    }
                    _ => {}
                }
            }
        }
    }
}

/// Looks after how the processor is shared: a program that keeps it busy for a
/// while gets a smaller share, until it calms down.
struct Watch {
    when: u64,
    seen: Vec<Seen>,
}

struct Seen {
    id: u64,
    cpu: u64,
    /// Looks in a row at which it was busy, or if negative, calm.
    run: i32,
    low: bool,
}

/// Looks in a row before anything is done.
const PATIENCE: i32 = 3;

impl Watch {
    fn look(&mut self) {
        let now = sys::clock();
        let took = (now - self.when).max(1);
        self.when = now;
        let all = sys::processes(SYSTEM).unwrap_or_default();
        self.seen.retain(|s| all.iter().any(|p| p.id == s.id));
        for p in all.iter().filter(|p| p.system == 0) {
            let Some(s) = self.seen.iter_mut().find(|s| s.id == p.id) else {
                self.seen.push(Seen { id: p.id, cpu: p.cpu, run: 0, low: false });
                continue;
            };
            let share = (p.cpu - s.cpu) * 100 / took;
            s.cpu = p.cpu;
            s.run = match share {
                70.. => s.run.max(0) + 1,
                0..=20 => s.run.min(0) - 1,
                _ => 0,
            };
            let low = if s.low { s.run > -PATIENCE } else { s.run >= PATIENCE };
            if low != s.low {
                s.low = low;
                let level = if low { "low" } else { "normal" };
                send(Message::new(tell::PRIORITY, 0).field(&s.id.to_string()).field(level));
            }
        }
    }
}
