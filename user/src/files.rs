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
/// Only for the terminal, the task manager and the settings.
pub const SYSTEM: Handle = Handle(4);
/// Only for the settings.
pub const SETTINGS: Handle = Handle(5);
/// Only for the terminal, which may change settings too.
pub const SPAWNER: Handle = Handle(5);
pub const TERMINAL_SETTINGS: Handle = Handle(6);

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

/// Run `f` on what is at `path`.
fn at<T>(path: &str, f: impl FnOnce(Handle) -> Result<T>) -> Result<T> {
    let (h, rest) = place(path);
    if rest.trim_matches('/').is_empty() {
        // The folder we were given. It stays open.
        f(h)
    } else {
        with(sys::open(h, rest)?, f)
    }
}

pub fn stat(path: &str) -> Result<Stat> {
    at(path, sys::stat)
}

/// Where deleted things go, each in a folder of its own.
pub const TRASH: &str = "/home/.Trash";
/// In such a folder, the path something had.
const FROM: &str = ".from";
/// Folders in folders that are followed.
const DEEPEST: usize = 40;

/// Everything in a folder: folders first, then by name.
pub fn list(path: &str) -> Result<Vec<(String, Stat)>> {
    at(path, |h| {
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
    at(path, |h| {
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

/// Copy a file or everything in a folder. Refuses to replace anything. What a folder
/// has got when something goes wrong is taken away again.
pub fn copy(from: &str, to: &str) -> Result<()> {
    if stat(to).is_ok() {
        return Err(Error::Exists);
    }
    if to.starts_with(&join(from, "")) {
        // A folder into itself has no end.
        return Err(Error::BadArgument);
    }
    let r = copy_deep(from, to, DEEPEST);
    if r.is_err() {
        let _ = remove_all(to);
    }
    r
}

fn copy_deep(from: &str, to: &str, deeper: usize) -> Result<()> {
    if deeper == 0 {
        return Err(Error::Limit);
    }
    if stat(from)?.folder == 0 {
        return copy_file(from, to);
    }
    new_folder(to)?;
    for (n, _) in list(from)? {
        copy_deep(&join(from, &n), &join(to, &n), deeper - 1)?;
    }
    Ok(())
}

/// In parts, so that a large file does not need as much memory.
fn copy_file(from: &str, to: &str) -> Result<()> {
    let (h, rest) = place(to);
    let draft = join(parent(rest), &alloc::format!(".saving-{}", sys::clock()));
    let write = || {
        at(from, |f| {
            with(sys::create(h, &draft)?, |t| {
                let mut part = alloc::vec![0; MAX_IO];
                let mut n = 0;
                loop {
                    match sys::read(f, n, &mut part)? {
                        0 => return Ok(()),
                        got => {
                            sys::write_at(t, n, &part[..got])?;
                            n += got as u64;
                        }
                    }
                }
            })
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

/// Delete a file, or a folder with all that is in it.
pub fn remove_all(path: &str) -> Result<()> {
    fn go(path: &str, deeper: usize) -> Result<()> {
        if deeper > 0 && stat(path)?.folder != 0 {
            for (n, _) in list(path)? {
                go(&join(path, &n), deeper - 1)?;
            }
        }
        let (h, rest) = place(path);
        sys::remove(h, rest)
    }
    go(path, DEEPEST)?;
    sys::sync(HOME)
}

/// Something in the trash.
#[derive(Clone)]
pub struct Trashed {
    /// The folder made for it.
    pub folder: String,
    pub name: String,
    pub stat: Stat,
    /// The path it had.
    pub from: String,
}

/// Put something in the trash. Returns the folder it is in there, for `restore`.
pub fn trash(path: &str) -> Result<String> {
    let known = stat(path)?;
    if !path.starts_with("/home/") || path == TRASH || path.starts_with(&join(TRASH, "")) {
        return Err(Error::Denied);
    }
    if stat(TRASH).is_err() {
        new_folder(TRASH)?;
    }
    // When, and something that no other has.
    let folder = join(TRASH, &alloc::format!("{}-{}", sys::time(), sys::clock()));
    new_folder(&folder)?;
    let r = save(&join(&folder, FROM), path.as_bytes()).and_then(|_| {
        // Still what was meant, and not something else that has taken its name.
        if stat(path)?.folder != known.folder {
            return Err(Error::NotFound);
        }
        rename(path, &join(&folder, name(path)))
    });
    match r {
        Ok(()) => Ok(folder),
        Err(e) => {
            let _ = remove_all(&folder);
            Err(e)
        }
    }
}

/// All that is in the trash, the latest first. `stat.changed` is when it was put there.
pub fn trashed() -> Vec<Trashed> {
    let mut all = Vec::new();
    for (id, _) in list(TRASH).unwrap_or_default() {
        let folder = join(TRASH, &id);
        let when = id.split('-').next().and_then(|t| t.parse().ok()).unwrap_or(0);
        for (name, mut stat) in list(&folder).unwrap_or_default() {
            if name != FROM {
                stat.changed = when;
                let from = read(&join(&folder, FROM), 4096).ok().and_then(|d| String::from_utf8(d).ok());
                let from = from.unwrap_or_else(|| join("/home", &name));
                all.push(Trashed { folder: folder.clone(), name, stat, from });
            }
        }
    }
    all.sort_by(|a, b| b.stat.changed.cmp(&a.stat.changed).then_with(|| b.folder.cmp(&a.folder)));
    all
}

/// Put something back where it was, or in `/home` if that folder is gone. Returns
/// where it is now.
pub fn restore(t: &Trashed) -> Result<String> {
    let from = resolve("/home", &t.from);
    let there = stat(parent(&from)).is_ok_and(|s| s.folder != 0) && from.starts_with("/home/");
    let to = free_name(&if there { from } else { join("/home", &t.name) });
    rename(&join(&t.folder, &t.name), &to)?;
    remove_all(&t.folder)?;
    Ok(to)
}

/// `path`, or if there is something there already, one like it that is free.
pub fn free_name(path: &str) -> String {
    if stat(path).is_err() {
        return String::from(path);
    }
    let file = name(path);
    // A name that only begins with a dot has no ending.
    let (stem, ending) = match file.rfind('.') {
        Some(i) if i > 0 => file.split_at(i),
        _ => (file, ""),
    };
    (1..)
        .map(|n| if n == 1 { alloc::format!("{stem} copy{ending}") } else { alloc::format!("{stem} copy {n}{ending}") })
        .map(|n| join(parent(path), &n))
        .find(|p| stat(p).is_err())
        .unwrap_or_default()
}

/// What went wrong, in words, to follow the name of what it happened to.
pub fn why(e: Error) -> &'static str {
    e.why()
}
