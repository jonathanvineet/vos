//! Files by path, for apps. An app may change what is under `/home` and look at
//! everything else, because those are the two folder handles it is given.

use crate::sys::{self, Handle, Result};
use alloc::string::String;
use alloc::vec::Vec;
use vos_abi::{Error, Stat, MAX_IO};

/// The handles every app starts with, in this order.
pub const DESKTOP: Handle = Handle(1);
pub const HOME: Handle = Handle(2);
pub const DISK: Handle = Handle(3);
/// Only for the terminal and the system monitor.
pub const SYSTEM: Handle = Handle(4);
/// Only for the terminal.
pub const SPAWNER: Handle = Handle(5);

/// `path` as seen from the folder `from`, absolute and without `.` or `..`.
pub fn resolve(from: &str, path: &str) -> String {
    let start = if path.starts_with('/') { "" } else { from };
    let mut parts: Vec<&str> = Vec::new();
    for p in start.split('/').chain(path.split('/')) {
        match p {
            "" | "." => {}
            ".." => drop(parts.pop()),
            p => parts.push(p),
        }
    }
    let mut s = String::from("/");
    s += &parts.join("/");
    s
}

pub fn parent(path: &str) -> &str {
    match path.rsplit_once('/') {
        Some(("", _)) | None => "/",
        Some((p, _)) => p,
    }
}

pub fn name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

pub fn join(folder: &str, name: &str) -> String {
    let mut s = String::from(folder.trim_end_matches('/'));
    s.push('/');
    s += name;
    s
}

/// Which handle reaches an absolute path, and the rest of the path from there.
fn place(path: &str) -> (Handle, &str) {
    match path.strip_prefix("/home") {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => (HOME, rest),
        _ => (DISK, path),
    }
}

/// Run `f` on an open file or folder, and close it whatever happens.
fn with<T>(h: Handle, f: impl FnOnce(Handle) -> Result<T>) -> Result<T> {
    let r = f(h);
    let _ = sys::close(h);
    r
}

fn open(path: &str) -> Result<Handle> {
    let (h, rest) = place(path);
    if rest.trim_matches('/').is_empty() {
        sys::dup(h, u32::MAX)
    } else {
        sys::open(h, rest)
    }
}

pub fn stat(path: &str) -> Result<Stat> {
    with(open(path)?, sys::stat)
}

/// Everything in a folder: folders first, then by name.
pub fn list(path: &str) -> Result<Vec<(String, Stat)>> {
    with(open(path)?, |h| {
        let mut all = Vec::new();
        let mut e = sys::first_entry();
        while sys::next(h, &mut e)? {
            all.push((String::from(sys::entry_name(&e)), e.stat));
        }
        all.sort_by_key(|(_, s)| s.folder == 0);
        Ok(all)
    })
}

/// A whole file, if it is no larger than `max`.
pub fn read(path: &str, max: usize) -> Result<Vec<u8>> {
    with(open(path)?, |h| {
        let s = sys::stat(h)?;
        if s.folder != 0 {
            return Err(Error::IsFolder);
        }
        if s.size > max as u64 {
            return Err(Error::TooBig);
        }
        let mut data = alloc::vec![0; s.size as usize];
        let mut n = 0;
        while n < data.len() {
            let end = data.len().min(n + MAX_IO);
            match sys::read(h, n as u64, &mut data[n..end])? {
                0 => break,
                got => n += got,
            }
        }
        data.truncate(n);
        Ok(data)
    })
}

/// Replace a file, or create it. Whatever goes wrong, and even if the power
/// fails, the file is afterwards either wholly the old one or wholly the new.
pub fn save(path: &str, data: &[u8]) -> Result<()> {
    let (h, rest) = place(path);
    if rest.trim_matches('/').is_empty() {
        return Err(Error::IsFolder);
    }
    if let Ok(s) = stat(path) {
        if s.folder != 0 {
            return Err(Error::IsFolder);
        }
    }
    // Its own name, so that two programs saving at once do not mix their data.
    let draft = join(parent(rest), &alloc::format!(".saving-{}", sys::clock()));
    let write = || {
        with(sys::create(h, &draft)?, |f| {
            sys::truncate(f, 0)?;
            sys::write_at(f, 0, data)
        })?;
        sys::rename(h, &draft, rest)?;
        sys::sync(h)
    };
    let r = write();
    if r.is_err() {
        let _ = sys::remove(h, &draft);
    }
    r
}

pub fn new_folder(path: &str) -> Result<()> {
    let (h, rest) = place(path);
    with(sys::new_folder(h, rest)?, |_| sys::sync(h))
}

/// Delete a file or an empty folder.
pub fn remove(path: &str) -> Result<()> {
    let (h, rest) = place(path);
    sys::remove(h, rest)?;
    sys::sync(h)
}

/// Move or rename. Refuses to replace anything.
pub fn rename(old: &str, new: &str) -> Result<()> {
    if stat(new).is_ok() {
        return Err(Error::Exists);
    }
    let ((h, old), (to, new)) = (place(old), place(new));
    if h != to {
        return Err(Error::Denied);
    }
    sys::rename(h, old, new)?;
    sys::sync(h)
}

/// What went wrong, in words, to follow the name of what it happened to.
pub fn why(e: Error) -> &'static str {
    match e {
        Error::NotFound => "does not exist",
        Error::Exists => "already exists",
        Error::Denied => "cannot be changed: only files under /home can",
        Error::NotFolder => "is not a folder",
        Error::IsFolder => "is a folder",
        Error::NotEmpty => "is not empty",
        Error::NoSpace => "does not fit: the disk is full",
        Error::BadName => "is not a usable name",
        Error::TooBig => "is too large",
        Error::Limit => "cannot be added: there are too many files",
        Error::Io => "could not be reached: the disk reported an error",
        _ => "did not work",
    }
}
