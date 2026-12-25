//! What the user has set: the values, and the file they are kept in. Reading one
//! never waits, so the desktop and interrupt handlers may.
//!
//! `/system/settings` has a line for each: `key = value`. Whatever in it makes no
//! sense is left out, and that setting keeps its usual value.

use crate::{files, log, sched, time, window};
use alloc::format;
use alloc::string::String;
use core::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, Ordering::Relaxed};
use vos_abi::setting::{find, ALL, COUNT, THEME};
use vos_abi::Error;

const FILE: &str = "system/settings";
/// Where only the theme was, before there were other settings.
const OLD_FILE: &str = "system/theme";
const MAX_FILE: usize = 4096;
/// A slider that is dragged makes many changes, which are saved together.
const PATIENCE_MS: u64 = 400;

static VALUES: [AtomicI32; COUNT] = {
    let mut v = [const { AtomicI32::new(0) }; COUNT];
    let mut i = 0;
    while i < COUNT {
        v[i] = AtomicI32::new(ALL[i].default);
        i += 1;
    }
    v
};
/// Goes up with each change.
static VERSION: AtomicU32 = AtomicU32::new(0);
static SAVING: AtomicBool = AtomicBool::new(false);

pub fn get(which: usize) -> i32 {
    VALUES[which].load(Relaxed)
}

pub fn on(which: usize) -> bool {
    get(which) != 0
}

pub fn version() -> u32 {
    VERSION.load(Relaxed)
}

pub fn all() -> [i32; COUNT] {
    core::array::from_fn(get)
}

/// Change a setting, at once, and remember it.
pub fn set(which: usize, value: i32) -> Result<(), Error> {
    if !ALL.get(which).ok_or(Error::BadArgument)?.allows(value) {
        return Err(Error::BadArgument);
    }
    if VALUES[which].swap(value, Relaxed) == value {
        return Ok(());
    }
    VERSION.fetch_add(1, Relaxed);
    window::notify();
    if !SAVING.swap(true, Relaxed) {
        sched::spawn(sched::NORMAL, saver, 0);
    }
    Ok(())
}

fn shown(which: usize) -> String {
    let v = get(which);
    ALL[which].name(v).map_or_else(|| format!("{v}"), String::from)
}

extern "C" fn saver(_: usize) {
    loop {
        // Until nothing has changed for a while.
        let mut at = version();
        loop {
            sched::sleep_ms(PATIENCE_MS);
            let now = version();
            if now == at {
                break;
            }
            at = now;
        }
        let mut text = String::new();
        for (i, s) in ALL.iter().enumerate() {
            text += &format!("{} = {}\n", s.key, shown(i));
        }
        match save(text.as_bytes()) {
            Ok(()) => log!("settings: saved"),
            Err(e) => log!("settings: could not be saved: {:?}", e),
        }
        SAVING.store(false, Relaxed);
        // It may have changed again meanwhile.
        if version() == at || SAVING.swap(true, Relaxed) {
            return;
        }
    }
}

/// Wait until what was changed last is saved, but not for ever.
pub fn settle() {
    for _ in 0..100 {
        if !SAVING.load(Relaxed) {
            return;
        }
        sched::sleep_ms(30);
    }
}

fn save(text: &[u8]) -> Result<(), Error> {
    let now = time::wall();
    files::with(|fs| {
        let id = fs.find(vos_fs::ROOT, FILE).or_else(|_| fs.create(vos_fs::ROOT, FILE, false, now))?;
        fs.truncate(id, 0, now)?;
        fs.write(id, 0, text, now)?;
        if fs.find(vos_fs::ROOT, OLD_FILE).is_ok() {
            fs.remove(vos_fs::ROOT, OLD_FILE, now)?;
        }
        fs.commit()
    })
}

fn read(path: &str) -> Option<String> {
    let mut data = alloc::vec![0; MAX_FILE];
    let n = files::with(|fs| {
        let id = fs.find(vos_fs::ROOT, path)?;
        fs.read(id, 0, &mut data)
    });
    data.truncate(n.ok()?);
    String::from_utf8(data).ok()
}

/// Take over what was set last time. Needs the files.
pub fn load() {
    let store = |which: usize, text: &str| {
        if let Some(v) = ALL[which].parse(text.trim()) {
            if VALUES[which].swap(v, Relaxed) != v {
                log!("settings: {} is {}", ALL[which].key, shown(which));
            }
        }
    };
    if let Some(text) = read(FILE) {
        for (key, value) in text.lines().filter_map(|l| l.split_once('=')) {
            if let Some(i) = find(key.trim()) {
                store(i, value);
            }
        }
    } else if let Some(name) = read(OLD_FILE) {
        store(THEME, &name);
    }
}
