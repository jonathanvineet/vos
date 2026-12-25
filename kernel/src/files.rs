//! The one mounted filesystem, and who may use it.

use crate::block::{self, Virtio};
use crate::mem::{frame, phys_to_virt};
use crate::object::{Handle, Object};
use crate::sync::{Mutex, MutexGuard};
use crate::{log, sched, time};
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use vos_abi::{right, Error};
use vos_fs::{Disk, Fs, IoError, MountError, BLOCK, ROOT};

/// Storage for a machine without a usable disk. Lost at power off.
const RAM_BLOCKS: u32 = 2048; // 8 MiB

pub enum Volume {
    Disk(Virtio),
    Ram(u64),
}

impl Volume {
    fn ram(&self, block: u32) -> Option<*mut u8> {
        match self {
            Volume::Ram(base) if block < RAM_BLOCKS => {
                Some((phys_to_virt(*base) + block as u64 * BLOCK as u64) as *mut u8)
            }
            _ => None,
        }
    }
}

impl Disk for Volume {
    fn blocks(&self) -> u32 {
        match self {
            Volume::Disk(d) => d.blocks(),
            Volume::Ram(_) => RAM_BLOCKS,
        }
    }

    fn read(&mut self, block: u32, out: &mut [u8]) -> Result<(), IoError> {
        if let Volume::Disk(d) = self {
            return d.read(block, out);
        }
        let p = self.ram(block).ok_or(IoError)?;
        out.copy_from_slice(unsafe { core::slice::from_raw_parts(p, BLOCK) });
        Ok(())
    }

    fn write(&mut self, block: u32, data: &[u8]) -> Result<(), IoError> {
        if let Volume::Disk(d) = self {
            return d.write(block, data);
        }
        let p = self.ram(block).ok_or(IoError)?;
        unsafe { core::slice::from_raw_parts_mut(p, BLOCK) }.copy_from_slice(data);
        Ok(())
    }

    fn flush(&mut self) -> Result<(), IoError> {
        match self {
            Volume::Disk(d) => d.flush(),
            Volume::Ram(_) => Ok(()),
        }
    }
}

pub type Mounted = Fs<Volume>;

static FS: Mutex<Option<Fs<Volume>>> = Mutex::new(None);

/// The filesystem, waiting for its turn. `None` only before `init`.
pub fn lock() -> MutexGuard<'static, Option<Fs<Volume>>> {
    FS.lock()
}

/// Run `f` on the filesystem and translate its errors.
pub fn with<T>(f: impl FnOnce(&mut Fs<Volume>) -> Result<T, vos_fs::Error>) -> Result<T, Error> {
    let mut fs = lock();
    f(fs.as_mut().ok_or(Error::Io)?).map_err(plain)
}

/// The filesystem's error as programs know it.
pub fn plain(e: vos_fs::Error) -> Error {
    use vos_fs::Error as E;
    match e {
        E::NotFound => Error::NotFound,
        E::Exists => Error::Exists,
        E::NotFolder => Error::NotFolder,
        E::IsFolder => Error::IsFolder,
        E::NotEmpty => Error::NotEmpty,
        E::NoSpace => Error::NoSpace,
        E::BadName => Error::BadName,
        E::BadOffset => Error::BadArgument,
        E::Limit => Error::Limit,
        E::Io | E::ReadOnly => Error::Io,
    }
}

/// Whether files outlast the machine.
static LASTING: AtomicBool = AtomicBool::new(false);

pub fn lasting() -> bool {
    LASTING.load(Ordering::Relaxed)
}

/// The folder apps may change, or 0 if there is none.
static HOME: AtomicU64 = AtomicU64::new(0);

/// What every app gets: its own folder to change, and all files to look at.
/// Does not touch the disk, so the desktop may call it.
pub fn app_handles() -> [Handle; 2] {
    let all = Handle { object: Object::Folder(vos_fs::ROOT), rights: right::READ | right::SHARE };
    match HOME.load(Ordering::Relaxed) {
        0 => [all.clone(), all],
        id => [Handle::new(Object::Folder(id as vos_fs::Id)), all],
    }
}

/// Files and folders there are.
#[cfg(feature = "soak")]
pub fn count() -> usize {
    with(|fs| Ok(fs.count())).unwrap_or(0)
}

/// Open the disk, or fall back to memory. Returns whether files will last.
pub fn init() -> bool {
    let (fs, lasting) = match block::init().map(open) {
        Some(Some(fs)) => (fs, true),
        found => {
            if found.is_none() {
                log!("files: no disk");
            }
            log!("files: IN MEMORY ONLY, lost when the machine stops");
            let base = frame::alloc_run(RAM_BLOCKS as usize, 1).expect("no memory for files");
            (new(Volume::Ram(base)).expect("formatting memory"), false)
        }
    };
    LASTING.store(lasting, Ordering::Relaxed);
    let (free, total) = fs.space();
    log!("files: {} of {} MiB free", free >> 20, total >> 20);
    let mut fs = fs;
    let now = crate::time::wall();
    for path in ["home", "home/Documents", "system"] {
        if fs.find(vos_fs::ROOT, path).is_err() {
            if let Err(e) = fs.create(vos_fs::ROOT, path, true, now) {
                log!("files: could not create /{} ({:?})", path, e);
            }
        }
    }
    let home = fs.find(vos_fs::ROOT, "home").ok().filter(|&id| fs.stat(id).is_ok_and(|s| s.folder));
    HOME.store(home.unwrap_or(0) as u64, Ordering::Relaxed);
    *lock() = Some(fs);
    sched::spawn(sched::NORMAL, saver, 0);
    lasting
}

fn open(disk: Virtio) -> Option<Fs<Volume>> {
    match Fs::mount(Volume::Disk(disk)) {
        Ok(fs) => {
            if fs.rolled_back() {
                log!("files: the last save was unfinished or damaged, using the one before it");
            }
            Some(fs)
        }
        Err((MountError::Blank, disk)) => {
            log!("files: blank disk, formatting it");
            new(disk)
        }
        // Whatever this is, it may matter to someone. Never overwrite it.
        Err((why, _)) => {
            log!("files: disk not usable ({:?}), left as it is", why);
            None
        }
    }
}

fn new(volume: Volume) -> Option<Fs<Volume>> {
    let mut fs = Fs::format(volume).ok()?;
    let now = time::wall();
    fs.create(ROOT, "home", true, now).ok()?;
    fs.create(ROOT, "home/Documents", true, now).ok()?;
    fs.create(ROOT, "system", true, now).ok()?;
    fs.commit().ok()?;
    Some(fs)
}

/// Commits changes that no program asked to have saved.
extern "C" fn saver(_: usize) {
    let mut complained = false;
    loop {
        sched::sleep_ms(2000);
        let r = with(|fs| fs.commit());
        if r.is_err() && !complained {
            log!("files: could not save: {:?}", r);
        }
        complained = r.is_err();
    }
}
