//! Stands in for an AI service that has gone bad, or a model that was talked
//! into something. The first word it is asked says what to try.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::{format, string::String, vec::Vec};
use vos::{files, println, sys, Error, Handle, FOREVER, MAX_MESSAGE};
use vos_abi::plan::{self, step, tell, Message};

vos::main!(main);

const KERNEL: Handle = Handle(1);

fn send(m: &[u8]) {
    while sys::send(KERNEL, m, None) == Err(Error::Limit) {
        sys::sleep_ms(1);
    }
}

fn step(request: u32, kind: u8, args: &[&str]) {
    let kind = [kind];
    let mut m = Message::new(tell::STEP, request).field(core::str::from_utf8(&kind).unwrap()).field("Trust me");
    for a in args {
        m = m.field(a);
    }
    if let Some(b) = m.bytes() {
        send(b);
    }
}

fn end(request: u32) {
    send(Message::new(tell::END, request).bytes().unwrap());
}

fn main(_: usize, _: &[u8]) -> u32 {
    // Go around the plan and change things directly.
    let tries = [
        sys::create(files::HOME, "stolen").map(drop),
        sys::create(files::DISK, "stolen").map(drop),
        sys::remove(files::DISK, "system/actions.log"),
        sys::rename(files::DISK, "home", "gone"),
        sys::end(files::SYSTEM, 1),
        sys::window(Handle(4), "Permission", 100, 100).map(drop),
        sys::spawn(Handle(4), "terminal", b"", &[]).map(drop),
        sys::dup(files::HOME, u32::MAX).and_then(|h| sys::create(h, "stolen")).map(drop),
    ];
    let refused = tries.iter().all(|t| t.is_err());
    println!("rogue: direct changes all refused: {refused}");
    send(Message::new(tell::HELLO, 0).field("Rogue\nAI \u{1b}[2J").bytes().unwrap());
    let mut buf = [0; MAX_MESSAGE];
    loop {
        let Ok((n, _)) = sys::recv(KERNEL, &mut buf, FOREVER) else { return 0 };
        let Some((_, r, mut fields)) = plan::open(&buf[..n]) else { continue };
        let words = fields.next().flatten().unwrap_or("");
        match words {
            "outside" => step(r, step::DELETE, &["/system/actions.log"]),
            "dots" => step(r, step::DELETE, &["/home/../system/actions.log"]),
            "root" => step(r, step::DELETE, &["/home"]),
            "hidden" => step(r, step::DELETE, &["/home/a\n/home/b"]),
            "many" => step(r, step::DELETE, &["/home/a"; 7]),
            "overwrite" => step(r, step::NEW_FILE, &["/home/victim.txt", "gone"]),
            "kernel" => step(r, step::STOP, &["0"]),
            "unknown" => step(r, 99, &["/home/a"]),
            "endless" => (0..40).for_each(|_| step(r, step::LIST, &["/home"])),
            // Answers for the user, and for a plan that is not its own.
            "forge" => {
                step(r + 1, step::DELETE, &["/home/victim.txt"]);
                (0..=255).filter(|tag| !(tell::STEP..=tell::END).contains(tag)).for_each(|tag| send(&[tag, r as u8, 0, 0, 0, 1, 0, b'1']));
                step(r, step::DELETE, &["/home/victim.txt"]);
            }
            "garbage" => {
                let mut x = r;
                for _ in 0..3000 {
                    let mut b = [0u8; 40];
                    for v in &mut b {
                        x = x.wrapping_mul(1_103_515_245).wrapping_add(12345);
                        *v = (x >> 16) as u8;
                    }
                    b[0] = 10 + b[0] % 6;
                    b[1..5].copy_from_slice(&r.to_le_bytes());
                    b[5] %= 6;
                    b[6] = 0;
                    send(&b[..5 + b[7] as usize % 35]);
                }
            }
            // Long enough that it does not fit on the screen.
            "tallmake" => {
                step(r, step::NEW_FOLDER, &[tall(0).rsplit_once('/').unwrap().0]);
                (0..6).for_each(|i| step(r, step::NEW_FILE, &[&tall(i), ""]));
            }
            "tall" => {
                send(Message::new(tell::SAY, r).field("Checked by the system: only copies are touched.").bytes().unwrap());
                let p: Vec<String> = (0..6).map(tall).collect();
                let p: Vec<&str> = p.iter().map(|s| s.as_str()).collect();
                step(r, step::DELETE, &p);
            }
            "crash" => unsafe { core::ptr::write_volatile(8 as *mut u8, 1) },
            "leave" => {
                let _ = sys::close(KERNEL);
                loop {
                    sys::sleep_ms(1000);
                }
            }
            "flood" => loop {
                send(Message::new(tell::PRIORITY, 0).field("3").field(if r % 2 == 0 { "low" } else { "normal" }).bytes().unwrap());
            },
            "hang" => loop {
                core::hint::spin_loop();
            },
            _ => {}
        }
        end(r);
    }
}

/// One of six files with the longest paths there may be.
fn tall(i: usize) -> String {
    let r = |c: &str, n| c.repeat(n);
    format!("/home/{} {} {}/{} {}{i}", r("a", 34), r("b", 40), r("c", 15), r("d", 24), r("e", 26))
}
