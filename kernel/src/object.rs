//! Kernel objects, and the handles programs hold them by.
//!
//! A program can only name what is in its own handle table, and can only do
//! what the handle's rights allow. Rights can be dropped but never gained. This
//! is the capability manager in `VISION.md`: the AI service goes through it like
//! everyone else.

use crate::process::Process;
use crate::sched::{self, Tid};
use crate::sync::{Lock, Masked};
use crate::time;
use alloc::collections::VecDeque;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicUsize, Ordering};
use vos_abi::{right, Error, MAX_HANDLES};

/// Messages that may wait in one direction of a channel.
const DEPTH: usize = 16;
/// Memory those messages may take. With the limits below, all the messages in
/// the system fit in well under the kernel's heap.
const DEPTH_BYTES: usize = 4096;
/// Channels in the whole system, and those created by any one program together
/// with everything it started.
const MAX_CHANNELS: usize = 1024;
const MAX_CHANNELS_EACH: usize = 128;

#[derive(Clone)]
pub enum Object {
    /// The debug log.
    Console,
    /// Permission to start programs.
    Spawner,
    Process(Arc<Process>),
    Channel(Arc<Endpoint>),
    File(vos_fs::Id),
    /// Everything below this folder, and nothing outside it.
    Folder(vos_fs::Id),
    /// Permission to open windows.
    Desktop,
    Window(Arc<crate::window::Owner>),
    /// Permission to see what is running, and to stop it.
    System,
    /// The way to a model outside this machine. Reading and writing it is all
    /// there is: it cannot be passed on.
    Bridge,
    /// Permission to change what the user has set.
    Settings,
}

#[derive(Clone)]
pub struct Handle {
    pub object: Object,
    pub rights: u32,
}

impl Handle {
    pub fn new(object: Object) -> Handle {
        let rights = right::SHARE
            | match object {
                Object::Console | Object::Desktop => right::WRITE,
                Object::Spawner => right::SPAWN,
                Object::Process(_) => right::WAIT | right::KILL,
                Object::System => right::READ | right::KILL,
                Object::Bridge => return Handle { object, rights: right::READ | right::WRITE },
                Object::Channel(_) | Object::File(_) | Object::Folder(_) | Object::Window(_) | Object::Settings => {
                    right::READ | right::WRITE
                }
            };
        Handle { object, rights }
    }
}

/// One process's handles. The number a program uses is an index into this.
pub struct Table(Vec<Option<Handle>>);

impl Table {
    pub fn new(initial: Vec<Handle>) -> Table {
        Table(initial.into_iter().map(Some).collect())
    }

    /// Look up a handle and check that it carries `need`.
    pub fn get(&self, h: u32, need: u32) -> Result<&Handle, Error> {
        let handle = self.0.get(h as usize).and_then(|s| s.as_ref()).ok_or(Error::BadHandle)?;
        if handle.rights & need != need {
            return Err(Error::Denied);
        }
        Ok(handle)
    }

    pub fn has_room(&self, n: usize) -> bool {
        let live = self.0.iter().flatten().count();
        live + n <= MAX_HANDLES
    }

    pub fn insert(&mut self, handle: Handle) -> Result<u32, Error> {
        if !self.has_room(1) {
            return Err(Error::Limit);
        }
        let i = match self.0.iter().position(|s| s.is_none()) {
            Some(i) => i,
            None => {
                self.0.push(None);
                self.0.len() - 1
            }
        };
        self.0[i] = Some(handle);
        Ok(i as u32)
    }

    /// Take a handle out. The caller must drop it after releasing the table's
    /// lock, because dropping can wake other threads.
    pub fn remove(&mut self, h: u32) -> Result<Handle, Error> {
        self.0.get_mut(h as usize).and_then(|s| s.take()).ok_or(Error::BadHandle)
    }

    /// Undo a `remove` that has just happened.
    pub fn restore(&mut self, h: u32, handle: Handle) {
        let slot = &mut self.0[h as usize];
        debug_assert!(slot.is_none());
        *slot = Some(handle);
    }

    /// Empty the table, with the same care needed as `remove`.
    pub fn take_all(&mut self) -> Vec<Option<Handle>> {
        core::mem::take(&mut self.0)
    }
}

// --- channels ---------------------------------------------------------------

pub struct Message {
    pub data: Vec<u8>,
    pub handle: Option<Handle>,
}

struct Side {
    /// Messages waiting for this side to receive.
    inbox: VecDeque<Message>,
    /// What `inbox` costs in memory.
    bytes: usize,
    waiter: Option<Tid>,
    open: bool,
}

struct Channel {
    sides: Lock<[Side; 2]>,
    /// The creator's count of channels, wherever the ends are by now.
    account: Arc<AtomicUsize>,
}

/// What a message's data takes from the heap, which rounds up.
fn cost(m: &Message) -> usize {
    m.data.len().next_power_of_two()
}

/// One end of a channel. It closes when the last handle to it goes away.
pub struct Endpoint {
    channel: Arc<Channel>,
    side: usize,
}

static CHANNELS: AtomicUsize = AtomicUsize::new(0);

impl Drop for Channel {
    fn drop(&mut self) {
        CHANNELS.fetch_sub(1, Ordering::Relaxed);
        self.account.fetch_sub(1, Ordering::Relaxed);
    }
}

/// Channels that exist right now.
#[cfg(feature = "user-suite")]
pub fn channels() -> usize {
    CHANNELS.load(Ordering::Relaxed)
}

/// Create a channel, charged to `account` until both ends are gone.
pub fn channel(account: &Arc<AtomicUsize>) -> Result<(Handle, Handle), Error> {
    if account.fetch_add(1, Ordering::Relaxed) >= MAX_CHANNELS_EACH {
        account.fetch_sub(1, Ordering::Relaxed);
        return Err(Error::Limit);
    }
    if CHANNELS.fetch_add(1, Ordering::Relaxed) >= MAX_CHANNELS {
        CHANNELS.fetch_sub(1, Ordering::Relaxed);
        account.fetch_sub(1, Ordering::Relaxed);
        return Err(Error::Limit);
    }
    let side = || Side { inbox: VecDeque::new(), bytes: 0, waiter: None, open: true };
    let channel =
        Arc::new(Channel { sides: Lock::new([side(), side()]), account: account.clone() });
    let end = |side| {
        Handle::new(Object::Channel(Arc::new(Endpoint { channel: channel.clone(), side })))
    };
    Ok((end(0), end(1)))
}

impl Endpoint {
    /// Queue a message for the other end. On failure the message comes back, so
    /// that a handle inside it is not lost.
    pub fn send(&self, message: Message) -> Result<(), (Error, Message)> {
        // Checking the moved channel and queueing must be one step.
        let _masked = Masked::new();
        if let Some(Handle { object: Object::Channel(moved), .. }) = &message.handle {
            // A channel end that already has handles in its inbox may not be
            // moved. Without this, ends could be queued inside each other in a
            // ring that nobody can reach and nothing would ever free. The last
            // step in closing a ring always moves such an end.
            if Arc::ptr_eq(&moved.channel, &self.channel) || moved.holds_handles() {
                return Err((Error::BadArgument, message));
            }
        }
        let waiter = {
            let mut sides = self.channel.sides.lock();
            let to = &mut sides[1 - self.side];
            if !to.open {
                return Err((Error::Closed, message));
            }
            if to.inbox.len() >= DEPTH || to.bytes + cost(&message) > DEPTH_BYTES {
                return Err((Error::Limit, message));
            }
            to.bytes += cost(&message);
            to.inbox.push_back(message);
            to.waiter.take()
        };
        if let Some(t) = waiter {
            sched::unpark(t);
        }
        Ok(())
    }

    fn holds_handles(&self) -> bool {
        self.channel.sides.lock()[self.side].inbox.iter().any(|m| m.handle.is_some())
    }

    /// Take the next message, waiting until `deadline` (in `time::micros`).
    /// `accept` can refuse a message, which leaves it in the queue.
    pub fn recv(
        &self,
        deadline: u64,
        accept: impl Fn(&Message) -> Result<(), Error>,
    ) -> Result<Message, Error> {
        let me = sched::current();
        loop {
            {
                let mut sides = self.channel.sides.lock();
                let peer_open = sides[1 - self.side].open;
                let mine = &mut sides[self.side];
                if mine.waiter == Some(me) {
                    mine.waiter = None;
                }
                if let Some(m) = mine.inbox.front() {
                    accept(m)?;
                    let m = mine.inbox.pop_front().unwrap();
                    mine.bytes -= cost(&m);
                    return Ok(m);
                }
                if !peer_open {
                    return Err(Error::Closed);
                }
                if crate::process::stopping() {
                    return Err(Error::Killed);
                }
                if time::micros() >= deadline {
                    return Err(Error::TimedOut);
                }
                if mine.waiter.is_some() {
                    return Err(Error::Busy);
                }
                mine.waiter = Some(me);
            }
            sched::park_until(deadline);
        }
    }
}

/// Objects found in the inbox of a closed channel, waiting to be dropped.
struct Grave {
    bodies: Vec<Handle>,
    digging: bool,
}

static GRAVE: Lock<Grave> = Lock::new(Grave { bodies: Vec::new(), digging: false });

impl Drop for Endpoint {
    fn drop(&mut self) {
        let (inbox, waiter) = {
            let mut sides = self.channel.sides.lock();
            sides[self.side].open = false;
            (
                core::mem::take(&mut sides[self.side].inbox),
                sides[1 - self.side].waiter.take(),
            )
        };
        if let Some(t) = waiter {
            sched::unpark(t);
        }
        // Handles in the inbox may be channel ends with handles in their own
        // inboxes, and so on. Dropping them here would recurse as deep as a
        // program cared to nest them, so the outermost drop works through a
        // list instead.
        {
            let mut g = GRAVE.lock();
            g.bodies.extend(inbox.into_iter().filter_map(|m| m.handle));
            if g.digging {
                return;
            }
            g.digging = true;
        }
        loop {
            let body = {
                let mut g = GRAVE.lock();
                match g.bodies.pop() {
                    Some(b) => b,
                    None => {
                        g.digging = false;
                        g.bodies = Vec::new();
                        return;
                    }
                }
            };
            drop(body);
        }
    }
}
