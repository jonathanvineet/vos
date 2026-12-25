//! The AI service. It is given nothing that can change anything: it reads files
//! and the list of programs, and suggests. `kernel/src/ai.rs` does the rest.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::{String, ToString};
use alloc::vec::Vec;
use vos::files;
use vos::{sys, Error, Handle, MAX_MESSAGE};
use vos_abi::plan::{self, ask, tell, Message, MAX_LINE};
use vos_rules::{Found, World};

vos::main!(main);

const KERNEL: Handle = Handle(1);
const SYSTEM: Handle = files::SYSTEM;
const LOOK_US: u64 = 2_000_000;

struct Machine;

impl World for Machine {
    fn list(&self, folder: &str) -> Option<Vec<Found>> {
        let all = files::list(folder).ok()?;
        Some(all.into_iter().map(|(name, s)| Found { name, folder: s.folder != 0, changed: s.changed }).collect())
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
    let mut watch = Watch { when: sys::clock(), seen: Vec::new() };
    let mut buf = [0; MAX_MESSAGE];
    loop {
        match sys::recv(KERNEL, &mut buf, LOOK_US) {
            Ok((n, _)) => {
                let Some((ask::PLAN, request, mut fields)) = plan::open(&buf[..n]) else { continue };
                if let Some(Some(words)) = fields.next() {
                    answer(request, words);
                }
            }
            Err(Error::TimedOut) => watch.look(),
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

fn answer(request: u32, words: &str) {
    let a = vos_rules::plan(words, &Machine);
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
    send(Message::new(tell::END, request));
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
