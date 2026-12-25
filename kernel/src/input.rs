//! PS/2 keyboard and mouse.
//!
//! The interrupt handlers decode bytes into events and queue them. Whoever owns
//! the screen drains the queue with `next`.

use crate::io::{inb, outb};
use crate::sched::{self, Tid};
use crate::sync::Lock;
use crate::{log, pic};
use alloc::collections::VecDeque;

const DATA: u16 = 0x60;
const STATUS: u16 = 0x64;
const OUT_FULL: u8 = 1 << 0;
const IN_FULL: u8 = 1 << 1;
const ACK: u8 = 0xfa;

const KEYBOARD_IRQ: u8 = 1;
const MOUSE_IRQ: u8 = 12;

/// Enough for seconds of input. Past this the newest events are dropped.
const QUEUE: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Key {
    Char(char),
    Enter,
    Escape,
    Backspace,
    Tab,
    Delete,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    F(u8),
    Shift,
    Ctrl,
    Alt,
    Super,
    CapsLock,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Mods {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub logo: bool,
}

#[derive(Clone, Copy, Debug)]
pub enum Event {
    Key { key: Key, down: bool, mods: Mods },
    /// Movement since the last event, positive right and down. Buttons are
    /// bit 0 left, bit 1 right, bit 2 middle.
    Mouse { dx: i16, dy: i16, wheel: i8, buttons: u8 },
}

struct State {
    queue: VecDeque<Event>,
    mods: Mods,
    caps: bool,
    extended: bool,
    /// Bytes left to ignore in a Pause sequence.
    skip: u8,
    packet: [u8; 4],
    have: usize,
    packet_len: usize,
}

static STATE: Lock<State> = Lock::new(State {
    queue: VecDeque::new(),
    mods: Mods { shift: false, ctrl: false, alt: false, logo: false },
    caps: false,
    extended: false,
    skip: 0,
    packet: [0; 4],
    have: 0,
    packet_len: 3,
});

const PLAIN: &[u8; 58] =
    b"\0\x001234567890-=\0\0qwertyuiop[]\0\0asdfghjkl;'`\0\\zxcvbnm,./\0*\0 ";
const SHIFTED: &[u8; 58] =
    b"\0\x00!@#$%^&*()_+\0\0QWERTYUIOP{}\0\0ASDFGHJKL:\"~\0|ZXCVBNM<>?\0*\0 ";

// --- controller -------------------------------------------------------------

/// Poll `STATUS` until `(status & bit != 0) == set`, for a bounded time.
unsafe fn wait(bit: u8, set: bool) -> bool {
    for _ in 0..200_000 {
        if (inb(STATUS) & bit != 0) == set {
            return true;
        }
        core::hint::spin_loop();
    }
    false
}

unsafe fn command(c: u8) {
    wait(IN_FULL, false);
    outb(STATUS, c);
}

unsafe fn write(b: u8) {
    wait(IN_FULL, false);
    outb(DATA, b);
}

unsafe fn read() -> Option<u8> {
    wait(OUT_FULL, true).then(|| inb(DATA))
}

unsafe fn mouse(b: u8) -> bool {
    command(0xd4); // the next byte goes to the mouse
    write(b);
    read() == Some(ACK)
}

/// Bring up both devices. Returns which ones answered.
///
/// # Safety
/// Call once, with interrupts off, after `pic::init`.
pub unsafe fn init() -> (bool, bool) {
    command(0xad); // both ports quiet while we configure
    command(0xa7);
    for _ in 0..64 {
        if inb(STATUS) & OUT_FULL == 0 {
            break;
        }
        inb(DATA);
    }

    command(0x20);
    let config = read().unwrap_or(0);
    command(0x60);
    // Both interrupts on, both clocks on, scancodes translated to set 1.
    write((config | 0b0100_0011) & !0b0011_0000);
    command(0xae);
    command(0xa8);

    write(0xf4); // keyboard: start scanning
    let keyboard = read() == Some(ACK);

    let mut has_mouse = mouse(0xf6); // defaults
    if has_mouse {
        // This exact rate sequence turns on the wheel, if there is one.
        for rate in [200, 100, 80] {
            mouse(0xf3);
            mouse(rate);
        }
        if mouse(0xf2) && read() == Some(3) {
            STATE.lock().packet_len = 4;
        }
        has_mouse = mouse(0xf4); // start reporting
    }

    // Reserve now: the handlers must not allocate.
    STATE.lock().queue.reserve_exact(QUEUE);
    if keyboard {
        pic::unmask(KEYBOARD_IRQ);
    }
    if has_mouse {
        pic::unmask(MOUSE_IRQ);
    }
    log!("input: keyboard {}, mouse {}", yes(keyboard), yes(has_mouse));
    (keyboard, has_mouse)
}

fn yes(b: bool) -> &'static str {
    if b {
        "ready"
    } else {
        "not found"
    }
}

/// The thread to wake when there is something to read.
static READER: Lock<Option<Tid>> = Lock::new(None);

pub fn attach(reader: Tid) {
    *READER.lock() = Some(reader);
}

/// Handle a keyboard or mouse interrupt.
pub fn interrupt() {
    collect();
    if let Some(t) = *READER.lock() {
        sched::unpark_soon(t);
    }
}

fn collect() {
    let mut s = STATE.lock();
    unsafe {
        // Bounded, in case the port reads as all ones.
        for _ in 0..16 {
            let status = inb(STATUS);
            if status & OUT_FULL == 0 {
                break;
            }
            let b = inb(DATA);
            if status & (1 << 5) != 0 {
                s.mouse_byte(b);
            } else {
                s.key_byte(b);
            }
        }
    }
}

/// The oldest event not yet seen.
pub fn next() -> Option<Event> {
    STATE.lock().queue.pop_front()
}

// --- decoding ---------------------------------------------------------------

impl State {
    fn push(&mut self, e: Event) {
        // Merge plain movement, so a fast mouse cannot crowd out key presses.
        if let (
            Event::Mouse { dx, dy, wheel: 0, buttons },
            Some(Event::Mouse { dx: px, dy: py, wheel: 0, buttons: pb }),
        ) = (e, self.queue.back_mut())
        {
            if *pb == buttons {
                *px = px.saturating_add(dx);
                *py = py.saturating_add(dy);
                return;
            }
        }
        if self.queue.len() < QUEUE {
            self.queue.push_back(e);
        }
    }

    fn mouse_byte(&mut self, b: u8) {
        // Bit 3 of the first byte is always set. If not, we lost our place.
        if self.have == 0 && b & 0x08 == 0 {
            return;
        }
        self.packet[self.have] = b;
        self.have += 1;
        if self.have < self.packet_len {
            return;
        }
        self.have = 0;
        let [flags, x, y, z] = self.packet;
        if flags & 0xc0 != 0 {
            return; // movement overflowed: the numbers are meaningless
        }
        let sign = |v: u8, bit: u8| v as i16 - if flags & bit != 0 { 256 } else { 0 };
        // The wheel is a signed 4-bit number.
        let wheel = if self.packet_len == 4 { ((z << 4) as i8) >> 4 } else { 0 };
        self.push(Event::Mouse {
            dx: sign(x, 0x10),
            dy: -sign(y, 0x20),
            wheel,
            buttons: flags & 0x07,
        });
    }

    fn key_byte(&mut self, b: u8) {
        if self.skip > 0 {
            self.skip -= 1;
            return;
        }
        match b {
            0xe0 => {
                self.extended = true;
                return;
            }
            0xe1 => {
                self.skip = 5; // Pause: six bytes, and no release
                return;
            }
            _ => {}
        }
        let extended = core::mem::take(&mut self.extended);
        let down = b & 0x80 == 0;
        let code = b & 0x7f;
        let Some(key) = self.decode(code, extended) else { return };
        match key {
            Key::Shift => self.mods.shift = down,
            Key::Ctrl => self.mods.ctrl = down,
            Key::Alt => self.mods.alt = down,
            Key::Super => self.mods.logo = down,
            Key::CapsLock if down => self.caps = !self.caps,
            _ => {}
        }
        self.push(Event::Key { key, down, mods: self.mods });
    }

    fn decode(&self, code: u8, extended: bool) -> Option<Key> {
        if extended {
            return Some(match code {
                0x1c => Key::Enter,
                0x1d => Key::Ctrl,
                0x35 => Key::Char('/'),
                0x38 => Key::Alt,
                0x47 => Key::Home,
                0x48 => Key::Up,
                0x49 => Key::PageUp,
                0x4b => Key::Left,
                0x4d => Key::Right,
                0x4f => Key::End,
                0x50 => Key::Down,
                0x51 => Key::PageDown,
                0x53 => Key::Delete,
                0x5b | 0x5c => Key::Super,
                _ => return None, // includes the fake shifts around arrows
            });
        }
        Some(match code {
            0x01 => Key::Escape,
            0x0e => Key::Backspace,
            0x0f => Key::Tab,
            0x1c => Key::Enter,
            0x1d => Key::Ctrl,
            0x2a | 0x36 => Key::Shift,
            0x38 => Key::Alt,
            0x3a => Key::CapsLock,
            0x3b..=0x44 => Key::F(code - 0x3a),
            0x57 => Key::F(11),
            0x58 => Key::F(12),
            _ => {
                let plain = *PLAIN.get(code as usize)?;
                let upper = self.mods.shift != (self.caps && !self.mods.ctrl && plain.is_ascii_lowercase());
                match if upper { SHIFTED[code as usize] } else { plain } {
                    0 => return None,
                    c => Key::Char(c as char),
                }
            }
        })
    }
}
