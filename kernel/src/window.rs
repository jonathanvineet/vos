//! Windows as programs hold them: a title, a list of things to draw, and a
//! queue of events. Where they are on the screen is the desktop's business.

use crate::sched::{self, Tid};
use crate::sync::Lock;
use crate::process::{self, Process};
use crate::time;
use alloc::collections::VecDeque;
use alloc::string::String;
use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;
use core::sync::atomic::{AtomicUsize, Ordering};
use vos_abi::ui::*;
use vos_abi::{setting, Error};

/// Windows in the whole system, and those of one program with its children.
/// The contents of all of them together fit easily in the kernel's heap.
const MAX_WINDOWS: usize = 32;
const MAX_WINDOWS_EACH: usize = 8;
const MAX_EVENTS: usize = 64;

/// What a window shows. Already checked: drawing can trust it.
#[derive(Default)]
pub struct Scene {
    pub items: Vec<Item>,
    pub text: Vec<u8>,
}

pub struct Window {
    /// The program that opened it.
    pub app: String,
    /// Size of the body the program asked for.
    pub wanted: (i32, i32),
    inner: Lock<Inner>,
    account: Arc<AtomicUsize>,
    /// How many its own program has open.
    own: Arc<AtomicUsize>,
    owner: Weak<Process>,
}

struct Inner {
    title: String,
    scene: Arc<Scene>,
    /// Something changed since the desktop last looked.
    changed: bool,
    /// The program has let go of it.
    closed: bool,
    /// When it was asked to close, if it has not read that yet.
    asked: Option<u64>,
    events: VecDeque<Event>,
    waiter: Option<Tid>,
}

/// What handles refer to. The window closes when the last one goes away.
pub struct Owner(Arc<Window>);

static WINDOWS: AtomicUsize = AtomicUsize::new(0);
/// Opened, and not yet seen by the desktop.
static NEW: Lock<Vec<Arc<Window>>> = Lock::new(Vec::new());
static DESKTOP: Lock<Option<Tid>> = Lock::new(None);

/// Wake `desktop` whenever a window changes.
pub fn attach(desktop: Tid) {
    *DESKTOP.lock() = Some(desktop);
}

pub fn notify() {
    if let Some(t) = *DESKTOP.lock() {
        sched::unpark(t);
    }
}

pub fn take_new() -> Vec<Arc<Window>> {
    core::mem::take(&mut NEW.lock())
}

fn clean(title: Vec<u8>) -> String {
    title.into_iter().map(|b| if (b' '..=b'~').contains(&b) { b as char } else { '?' }).collect()
}

pub fn open(p: &Arc<Process>, title: Vec<u8>, (w, h): (u32, u32)) -> Result<Arc<Owner>, Error> {
    let account = &p.windows;
    if account.fetch_add(1, Ordering::Relaxed) >= MAX_WINDOWS_EACH {
        account.fetch_sub(1, Ordering::Relaxed);
        return Err(Error::Limit);
    }
    if WINDOWS.fetch_add(1, Ordering::Relaxed) >= MAX_WINDOWS {
        WINDOWS.fetch_sub(1, Ordering::Relaxed);
        account.fetch_sub(1, Ordering::Relaxed);
        return Err(Error::Limit);
    }
    p.own_windows.fetch_add(1, Ordering::Relaxed);
    let window = Arc::new(Window {
        app: p.name.clone(),
        wanted: (w.min(4096) as i32, h.min(4096) as i32),
        inner: Lock::new(Inner {
            title: clean(title),
            scene: Arc::default(),
            changed: true,
            closed: false,
            asked: None,
            events: VecDeque::new(),
            waiter: None,
        }),
        account: p.windows.clone(),
        own: p.own_windows.clone(),
        owner: Arc::downgrade(p),
    });
    NEW.lock().push(window.clone());
    notify();
    Ok(Arc::new(Owner(window)))
}

impl Drop for Window {
    fn drop(&mut self) {
        WINDOWS.fetch_sub(1, Ordering::Relaxed);
        self.account.fetch_sub(1, Ordering::Relaxed);
        self.own.fetch_sub(1, Ordering::Relaxed);
    }
}

impl Drop for Owner {
    fn drop(&mut self) {
        self.0.inner.lock().closed = true;
        // It may never have been seen.
        let unseen = {
            let mut new = NEW.lock();
            let at = new.iter().position(|w| Arc::ptr_eq(w, &self.0));
            at.map(|i| new.remove(i))
        };
        drop(unseen);
        notify();
    }
}

/// Windows that exist right now.
#[cfg(feature = "user-suite")]
pub fn count() -> usize {
    WINDOWS.load(Ordering::Relaxed)
}

/// Thickest frame there is.
const MAX_FRAME: u8 = 8;
/// How long a program may leave a request to close unread.
const PATIENCE_US: u64 = 3_000_000;

fn check(items: &[Item], text: &[u8]) -> Result<(), Error> {
    let mut area = 0u64;
    for i in items {
        let ok = i.kind < kind::COUNT && i.colour < COLOURS && i.w >= 0 && i.h >= 0;
        let cost = match i.kind {
            kind::FILL if i.flags as usize > setting::THEMES.len() || i.flags > 0 && i.style > 0 => return Err(Error::BadArgument),
            // No screen is larger than this, and the rest is clipped away.
            kind::FILL => (i.w.min(1280) as u64) * (i.h.min(800) as u64),
            kind::FRAME => 2 * (i.w.min(1280) as u64 + i.h.min(800) as u64) * i.style as u64,
            kind::ICON => i.w as u64 * i.w as u64,
            _ => i.len as u64 * CHARACTER,
        };
        let ok = ok
            && match i.kind {
                kind::TEXT => {
                    let end = i.start.checked_add(i.len);
                    i.style < STYLES && i.flags <= CENTRE && end.is_some_and(|e| e as usize <= text.len())
                }
                kind::FILL => i.style <= MAX_RADIUS,
                kind::FRAME => i.style <= MAX_FRAME && i.flags <= MAX_RADIUS,
                kind::ICON => i.style < icon::COUNT && icon::SIZES.contains(&i.w),
                _ => true,
            };
        if !ok {
            return Err(Error::BadArgument);
        }
        area += cost;
    }
    if area > MAX_AREA {
        return Err(Error::TooBig);
    }
    Ok(())
}

/// For the program.
impl Owner {
    pub fn draw(&self, items: Vec<Item>, text: Vec<u8>) -> Result<(), Error> {
        check(&items, &text)?;
        let scene = Arc::new(Scene { items, text });
        let old = {
            let mut s = self.0.inner.lock();
            s.changed = true;
            core::mem::replace(&mut s.scene, scene)
        };
        drop(old);
        notify();
        Ok(())
    }

    pub fn set_title(&self, title: Vec<u8>) {
        let title = clean(title);
        let old = {
            let mut s = self.0.inner.lock();
            s.changed = true;
            core::mem::replace(&mut s.title, title)
        };
        drop(old);
        notify();
    }

    pub fn next_event(&self, deadline: u64) -> Result<Event, Error> {
        let me = sched::current();
        loop {
            {
                let mut s = self.0.inner.lock();
                if s.waiter == Some(me) {
                    s.waiter = None;
                }
                if let Some(e) = s.events.pop_front() {
                    if e.kind == event::CLOSE {
                        s.asked = None;
                    }
                    return Ok(e);
                }
                if process::stopping() {
                    return Err(Error::Killed);
                }
                if time::micros() >= deadline {
                    return Err(Error::TimedOut);
                }
                if s.waiter.is_some() {
                    return Err(Error::Busy);
                }
                s.waiter = Some(me);
            }
            sched::park_until(deadline);
        }
    }
}

/// For the desktop.
impl Window {
    /// Number of the process that opened it.
    pub fn process(&self) -> u64 {
        self.owner.upgrade().map_or(0, |p| p.id)
    }

    pub fn closed(&self) -> bool {
        self.inner.lock().closed
    }

    /// The title and contents, if they changed since the last call.
    pub fn changes(&self) -> Option<(String, Arc<Scene>)> {
        let mut s = self.inner.lock();
        core::mem::take(&mut s.changed).then(|| (s.title.clone(), s.scene.clone()))
    }

    /// It was asked to close a good while ago, and has not even read that.
    pub fn deaf(&self) -> bool {
        self.inner.lock().asked.is_some_and(|t| time::micros() >= t + PATIENCE_US)
    }

    /// Ask the program to close it. If it has had a good while and has not even
    /// read the last request, it is not listening, and is ended instead: then
    /// this returns false.
    pub fn close(&self) -> bool {
        let now = time::micros();
        let asked = {
            let mut s = self.inner.lock();
            let before = s.asked;
            s.asked = before.or(Some(now));
            before
        };
        if let Some(t) = asked {
            // It may be busy saving.
            if now - t < PATIENCE_US {
                return true;
            }
            if let Some(p) = self.owner.upgrade() {
                p.kill();
            }
            return false;
        }
        self.send(Event { kind: event::CLOSE, ..Event::default() });
        true
    }

    /// Queue an event. A program that does not read them loses the newest.
    pub fn send(&self, e: Event) {
        let waiter = {
            let mut s = self.inner.lock();
            // There is never more than one of these waiting.
            let room = s.events.len() < MAX_EVENTS || e.kind == event::CLOSE;
            match s.events.back_mut() {
                // Only the latest position or size matters.
                Some(last)
                    if last.kind == e.kind
                        && last.code == e.code
                        && matches!(e.kind, event::MOVE | event::SIZE) =>
                {
                    *last = e;
                }
                _ if room => s.events.push_back(e),
                _ => {}
            }
            s.waiter.take()
        };
        if let Some(t) = waiter {
            sched::unpark_soon(t);
        }
    }
}
