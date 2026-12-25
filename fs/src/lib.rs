//! The VOS filesystem.
//!
//! Nothing that has been committed is ever overwritten in place. Changes go to
//! unused blocks; `commit` then writes a new copy of all metadata, also to
//! unused blocks, and finally one superblock pointing at it. There are two
//! superblock slots, used in turn. Whenever the power fails, the disk holds
//! either the whole of the last commit or the whole of the one before it. The
//! blocks of both are left alone until a newer commit replaces the older one.
//!
//! Metadata is checksummed. File contents are not, so a disk that quietly
//! returns wrong data for them is not noticed.
//!
//! Metadata lives in memory and is rewritten completely each time. That costs
//! more than a journal but has far fewer states to get wrong, and it is small:
//! a few blocks for hundreds of files.
//!
//! The contents of the disk are untrusted. A damaged or hostile image must
//! produce an error, never a panic.

#![no_std]

extern crate alloc;

use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;

pub const BLOCK: usize = 4096;
pub const MAX_NAME: usize = 100;
const MAX_NODES: usize = 4096;
const MAX_DEPTH: usize = 32;
/// 1 GiB. Larger disks are used up to here, which keeps the block list of the
/// metadata within one superblock.
const MAX_BLOCKS: u32 = 262_144;
const MIN_BLOCKS: u32 = 16;

const SUPER_MAGIC: u64 = u64::from_le_bytes(*b"VOSFS\0\0\x01");
const META_MAGIC: u64 = u64::from_le_bytes(*b"VOSMETA\x01");
const SUPER_HEADER: usize = 32;
/// Where `format` puts the metadata of an empty filesystem.
const EMPTY_META: u32 = 2;
const MAX_META: usize = (BLOCK - SUPER_HEADER - 4) / 4;

pub type Id = u64;
pub const ROOT: Id = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IoError;

/// Storage in blocks of `BLOCK` bytes. Buffers are whole blocks.
pub trait Disk {
    fn blocks(&self) -> u32;
    fn read(&mut self, block: u32, out: &mut [u8]) -> Result<(), IoError>;
    /// May be cached and reordered until `flush`.
    fn write(&mut self, block: u32, data: &[u8]) -> Result<(), IoError>;
    /// Returns once everything written so far is safe from power loss.
    fn flush(&mut self) -> Result<(), IoError>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    NotFound,
    Exists,
    NotFolder,
    IsFolder,
    NotEmpty,
    NoSpace,
    BadName,
    /// Past the end of the file. Files have no holes.
    BadOffset,
    /// Too many files, or folders too deep.
    Limit,
    Io,
    /// An earlier failure left the state of the disk unknown. Nothing more is
    /// written until it is mounted again.
    ReadOnly,
}

impl From<IoError> for Error {
    fn from(_: IoError) -> Error {
        Error::Io
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MountError {
    /// Nothing but zeroes, or our own unfinished formatting: safe to format.
    Blank,
    /// Something is there and it is not ours. Must not be formatted silently.
    Unknown,
    /// Ours, but neither copy of the metadata is usable.
    Damaged,
    TooSmall,
    Io,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stat {
    pub id: Id,
    pub folder: bool,
    /// Bytes in a file, entries in a folder.
    pub size: u64,
    /// Seconds since 1970.
    pub changed: u64,
    /// Different after every change, until the disk is mounted again.
    pub version: u64,
}

enum Kind {
    File { size: u64, blocks: Vec<u32> },
    Folder(BTreeMap<String, Id>),
}

struct Node {
    parent: Id,
    name: String,
    changed: u64,
    version: u64,
    kind: Kind,
}

impl Node {
    fn blocks(&self) -> &[u32] {
        match &self.kind {
            Kind::File { blocks, .. } => blocks,
            Kind::Folder(_) => &[],
        }
    }
}

struct Bits(Vec<u64>);

impl Bits {
    fn new(n: u32) -> Bits {
        Bits(alloc::vec![0; (n as usize).div_ceil(64)])
    }
    fn get(&self, i: u32) -> bool {
        self.0[i as usize / 64] >> (i % 64) & 1 != 0
    }
    fn set(&mut self, i: u32, on: bool) {
        let bit = 1 << (i % 64);
        if on {
            self.0[i as usize / 64] |= bit;
        } else {
            self.0[i as usize / 64] &= !bit;
        }
    }
    fn count(&self) -> u32 {
        self.0.iter().map(|w| w.count_ones()).sum()
    }
}

pub struct Fs<D> {
    disk: D,
    nodes: BTreeMap<Id, Node>,
    next_id: Id,
    total: u32,
    /// Blocks that may not be allocated.
    used: Bits,
    /// Allocated since the last commit, so not yet referred to by the disk.
    fresh: Bits,
    free: u32,
    /// No longer wanted, but still part of the last commit.
    released: Vec<u32>,
    /// Part of the commit before the last one only. That one is the fallback if
    /// the last turns out unreadable, so it stays intact until it is replaced.
    held: Vec<u32>,
    hint: u32,
    /// Where the last commit's metadata is.
    meta: Vec<u32>,
    /// Total length of all names, for sizing metadata.
    name_bytes: usize,
    /// The last version given to a file or folder.
    version: u64,
    /// Blocks in files, for the same.
    file_blocks: u32,
    seq: u64,
    slot: u32,
    dirty: bool,
    failed: bool,
    rolled_back: bool,
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_NAME
        && name != "."
        && name != ".."
        && !name.chars().any(|c| c == '/' || c.is_control())
}

/// The names in a path. Empty parts are ignored; `..` is refused, so a path can
/// never lead out of the folder it starts from.
fn parts(path: &str) -> Result<Vec<&str>, Error> {
    let list: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
    if list.iter().all(|p| valid_name(p)) {
        Ok(list)
    } else {
        Err(Error::BadName)
    }
}

impl<D: Disk> Fs<D> {
    /// Write an empty filesystem over whatever is on `disk`.
    pub fn format(mut disk: D) -> Result<Fs<D>, MountError> {
        let total = disk.blocks().min(MAX_BLOCKS);
        if total < MIN_BLOCKS {
            return Err(MountError::TooSmall);
        }
        let [superblock, meta] = empty(total);
        let zero = [0; BLOCK];
        let mut write = || {
            disk.write(0, &zero)?;
            disk.write(1, &zero)?;
            disk.flush()?;
            disk.write(EMPTY_META, &meta)?;
            disk.flush()?;
            disk.write(0, &superblock)
        };
        write().map_err(|_| MountError::Io)?;
        Fs::mount(disk).map_err(|(e, _)| e)
    }

    /// Open the filesystem on `disk`. Gives the disk back if it cannot.
    pub fn mount(mut disk: D) -> Result<Fs<D>, (MountError, D)> {
        if disk.blocks() < MIN_BLOCKS {
            return Err((MountError::TooSmall, disk));
        }
        match Self::load_newest(&mut disk) {
            Ok(Ok(l)) => Ok(Fs {
                disk,
                name_bytes: l.nodes.values().map(|n| n.name.len()).sum(),
                file_blocks: l.nodes.values().map(|n| n.blocks().len() as u32).sum(),
                nodes: l.nodes,
                version: 0,
                next_id: l.next_id,
                total: l.total,
                fresh: Bits::new(l.total),
                free: l.total - l.used.count(),
                used: l.used,
                released: Vec::new(),
                held: l.held,
                hint: 2,
                meta: l.meta,
                seq: l.seq,
                slot: l.slot,
                dirty: false,
                failed: false,
                rolled_back: l.rolled_back,
            }),
            Ok(Err(why)) => Err((why, disk)),
            Err(IoError) => Err((MountError::Io, disk)),
        }
    }

    fn load_newest(disk: &mut D) -> Result<Result<Loaded, MountError>, IoError> {
        // After a reset without a power cut, the disk may show us a superblock
        // that is still only in its cache. Building on it before it is safe
        // could destroy the commit it replaces.
        disk.flush()?;
        let blocks = disk.blocks();
        let mut found: Vec<(Super, u32)> = Vec::new();
        let (mut ours, mut unreadable) = (false, false);
        let mut block = alloc::vec![0; BLOCK];
        for slot in 0..2 {
            disk.read(slot, &mut block)?;
            ours |= block[..8] == SUPER_MAGIC.to_le_bytes();
            match Super::parse(&block, blocks) {
                Some(s) => found.push((s, slot)),
                None => unreadable |= block.iter().any(|&b| b != 0),
            }
        }
        found.sort_by_key(|(s, _)| core::cmp::Reverse(s.seq));
        let newest = found.first().map_or(0, |(s, _)| s.seq);
        let mut best: Option<Loaded> = None;
        for (s, slot) in found {
            let Some((nodes, next_id, used)) = load(disk, &s)? else {
                unreadable = true;
                continue;
            };
            match &mut best {
                None => {
                    best = Some(Loaded {
                        nodes,
                        next_id,
                        total: s.total,
                        used,
                        held: Vec::new(),
                        meta: s.meta,
                        seq: newest,
                        slot,
                        rolled_back: false,
                    });
                }
                // The older commit stays whole until the next one replaces it.
                Some(l) if l.total == s.total => {
                    l.held = (2..s.total).filter(|&b| used.get(b) && !l.used.get(b)).collect();
                    l.held.iter().for_each(|&b| l.used.set(b, true));
                }
                Some(_) => {}
            }
        }
        if let Some(mut l) = best {
            l.rolled_back = unreadable;
            return Ok(Ok(l));
        }
        Ok(Err(if never_used(disk)? {
            MountError::Blank
        } else if ours {
            MountError::Damaged
        } else {
            MountError::Unknown
        }))
    }

    /// Something was wrong with the newest commit, so this is the one before
    /// it. Either the power failed during that commit or the disk is damaged.
    pub fn rolled_back(&self) -> bool {
        self.rolled_back
    }

    /// Goes up by one with every commit, including those made to free space.
    pub fn generation(&self) -> u64 {
        self.seq
    }

    /// How many files and folders there are.
    pub fn count(&self) -> usize {
        self.nodes.len()
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// (free, total) in bytes.
    pub fn space(&self) -> (u64, u64) {
        // What there would be once blocks waiting to be reused have been.
        let next = self.meta_blocks(0);
        let taken = 2 + self.file_blocks + 3 * next + 2;
        let b = BLOCK as u64;
        (self.total.saturating_sub(taken) as u64 * b, self.total as u64 * b)
    }

    pub fn into_disk(self) -> D {
        self.disk
    }

    // --- blocks -------------------------------------------------------------

    /// The most blocks the metadata can take, with `extra` more bytes of it.
    /// Deleting things never makes this larger, and neither does a commit.
    fn meta_blocks(&self, extra: usize) -> u32 {
        let blocks = self.file_blocks as usize;
        let bytes = 64 + self.nodes.len() * 48 + self.name_bytes + blocks * 8 + extra;
        bytes.div_ceil(BLOCK) as u32
    }

    /// Blocks to keep back so that commits are always possible. Without this a
    /// full disk could not even record that a file was deleted.
    ///
    /// Each commit takes `next` blocks and gives back only what the commit two
    /// before it used, so there must be room for the next one, the one after,
    /// and the one after that. From then on, each gives back what it takes.
    fn reserve(&self, extra: usize) -> u32 {
        let next = self.meta_blocks(extra);
        let first = self.held.len() as u32;
        let second = first + self.released.len() as u32 + self.meta.len() as u32;
        next.max((2 * next).saturating_sub(first)).max((3 * next).saturating_sub(second)) + 2
    }

    /// Make sure `need` blocks can be allocated, committing if that would free
    /// enough.
    fn make_room(&mut self, need: usize, extra: usize) -> Result<(), Error> {
        let extra = extra + need * 8;
        let enough = |fs: &Self| fs.free as usize >= need + fs.reserve(extra) as usize;
        // Blocks come back once no commit on the disk uses them: after one
        // commit for those held already, after two for those just released.
        for _ in 0..2 {
            if enough(self) || (self.released.is_empty() && self.held.is_empty()) {
                break;
            }
            self.save()?;
        }
        if enough(self) {
            Ok(())
        } else {
            Err(Error::NoSpace)
        }
    }

    fn allocate(&mut self) -> Result<u32, Error> {
        for i in 0..self.total {
            let b = (self.hint + i) % self.total;
            if !self.used.get(b) {
                self.used.set(b, true);
                self.fresh.set(b, true);
                self.free -= 1;
                self.hint = b + 1;
                return Ok(b);
            }
        }
        Err(Error::NoSpace)
    }

    fn release(&mut self, b: u32) {
        if self.fresh.get(b) {
            self.fresh.set(b, false);
            self.used.set(b, false);
            self.free += 1;
        } else {
            self.released.push(b);
        }
    }

    // --- lookups ------------------------------------------------------------

    fn node(&self, id: Id) -> Result<&Node, Error> {
        self.nodes.get(&id).ok_or(Error::NotFound)
    }

    fn folder(&self, id: Id) -> Result<&BTreeMap<String, Id>, Error> {
        match &self.node(id)?.kind {
            Kind::Folder(c) => Ok(c),
            Kind::File { .. } => Err(Error::NotFolder),
        }
    }

    fn folder_mut(&mut self, id: Id) -> Result<&mut BTreeMap<String, Id>, Error> {
        match &mut self.nodes.get_mut(&id).ok_or(Error::NotFound)?.kind {
            Kind::Folder(c) => Ok(c),
            Kind::File { .. } => Err(Error::NotFolder),
        }
    }

    fn walk(&self, from: Id, names: &[&str]) -> Result<Id, Error> {
        let mut at = from;
        for name in names {
            at = *self.folder(at)?.get(*name).ok_or(Error::NotFound)?;
        }
        self.node(at)?;
        Ok(at)
    }

    /// The folder a path's last part is in, and that last part.
    fn place<'a>(&self, from: Id, path: &'a str) -> Result<(Id, &'a str), Error> {
        let mut names = parts(path)?;
        let last = names.pop().ok_or(Error::BadName)?;
        let folder = self.walk(from, &names)?;
        self.folder(folder)?;
        Ok((folder, last))
    }

    fn depth(&self, mut id: Id) -> usize {
        let mut d = 0;
        while id != ROOT && d <= MAX_DEPTH {
            id = self.nodes[&id].parent;
            d += 1;
        }
        d
    }

    /// How many levels there are at and below `id`.
    fn height(&self, id: Id) -> usize {
        match &self.nodes[&id].kind {
            Kind::File { .. } => 1,
            // Never deeper than MAX_DEPTH, so this cannot recurse far.
            Kind::Folder(c) => 1 + c.values().map(|&i| self.height(i)).max().unwrap_or(0),
        }
    }

    /// Find what `path` names, starting from folder `from`.
    pub fn find(&self, from: Id, path: &str) -> Result<Id, Error> {
        self.walk(from, &parts(path)?)
    }

    pub fn stat(&self, id: Id) -> Result<Stat, Error> {
        let n = self.node(id)?;
        let (folder, size) = match &n.kind {
            Kind::File { size, .. } => (false, *size),
            Kind::Folder(c) => (true, c.len() as u64),
        };
        Ok(Stat { id, folder, size, changed: n.changed, version: n.version })
    }

    /// The first entry of a folder whose name sorts after `after`. Starting
    /// from "" and passing each name back lists everything, whatever changes in
    /// between.
    pub fn next(&self, folder: Id, after: &str) -> Result<Option<(&str, Stat)>, Error> {
        use core::ops::Bound::*;
        let mut rest = self.folder(folder)?.range::<str, _>((Excluded(after), Unbounded));
        match rest.next() {
            Some((name, id)) => Ok(Some((name, self.stat(*id)?))),
            None => Ok(None),
        }
    }

    // --- changes ------------------------------------------------------------

    fn writable(&self) -> Result<(), Error> {
        if self.failed {
            Err(Error::ReadOnly)
        } else {
            Ok(())
        }
    }

    fn touch(&mut self, id: Id, now: u64) {
        self.version += 1;
        if let Some(n) = self.nodes.get_mut(&id) {
            n.changed = now;
            n.version = self.version;
        }
        self.dirty = true;
    }

    /// Create an empty file or folder.
    pub fn create(&mut self, from: Id, path: &str, folder: bool, now: u64) -> Result<Id, Error> {
        self.writable()?;
        let (parent, name) = self.place(from, path)?;
        if self.folder(parent)?.contains_key(name) {
            return Err(Error::Exists);
        }
        if self.nodes.len() >= MAX_NODES || self.depth(parent) + 1 > MAX_DEPTH {
            return Err(Error::Limit);
        }
        self.make_room(0, 48 + name.len())?;
        let id = self.next_id;
        self.next_id += 1;
        let kind = if folder {
            Kind::Folder(BTreeMap::new())
        } else {
            Kind::File { size: 0, blocks: Vec::new() }
        };
        self.version += 1;
        self.nodes.insert(id, Node { parent, name: String::from(name), changed: now, version: self.version, kind });
        self.folder_mut(parent)?.insert(String::from(name), id);
        self.name_bytes += name.len();
        self.touch(parent, now);
        Ok(id)
    }

    /// Read into `out` and return how many bytes there were.
    pub fn read(&mut self, id: Id, offset: u64, out: &mut [u8]) -> Result<usize, Error> {
        let Kind::File { size, blocks } = &self.nodes.get(&id).ok_or(Error::NotFound)?.kind else {
            return Err(Error::IsFolder);
        };
        let left = size.saturating_sub(offset);
        let n = (out.len() as u64).min(left) as usize;
        let mut buf = alloc::vec![0; BLOCK];
        let mut done = 0;
        while done < n {
            let at = offset as usize + done;
            let (i, skip) = (at / BLOCK, at % BLOCK);
            let len = (BLOCK - skip).min(n - done);
            self.disk.read(blocks[i], &mut buf)?;
            out[done..done + len].copy_from_slice(&buf[skip..skip + len]);
            done += len;
        }
        Ok(n)
    }

    /// Write `data` at `offset`, which may be at most the size of the file.
    pub fn write(&mut self, id: Id, offset: u64, data: &[u8], now: u64) -> Result<(), Error> {
        self.writable()?;
        let Kind::File { size, blocks } = &self.node(id)?.kind else {
            return Err(Error::IsFolder);
        };
        let (old_size, have) = (*size, blocks.len());
        if offset > old_size {
            return Err(Error::BadOffset);
        }
        if data.is_empty() {
            return Ok(());
        }
        let end = offset.checked_add(data.len() as u64).ok_or(Error::NoSpace)?;
        if end > self.total as u64 * BLOCK as u64 {
            return Err(Error::NoSpace);
        }
        let (first, last) = (offset as usize / BLOCK, (end as usize - 1) / BLOCK);
        self.make_room(last - first + 1, 0)?;

        let mut buf = alloc::vec![0; BLOCK];
        for i in first..=last {
            let start = i * BLOCK;
            let from = (offset as usize).max(start);
            let to = (end as usize).min(start + BLOCK);
            let old = self.block_of(id, i);
            // What this block held before, unless all of it is replaced.
            if to - from < BLOCK {
                match old {
                    Some(b) => self.disk.read(b, &mut buf)?,
                    None => buf.fill(0),
                }
                // Nothing stale may ever appear past the end of the file.
                let valid = (old_size as usize).saturating_sub(start).min(BLOCK);
                buf[valid..].fill(0);
            }
            buf[from - start..to - start]
                .copy_from_slice(&data[from - offset as usize..to - offset as usize]);

            // Always a new block, so that a write that fails half way cannot
            // hurt what the file already holds.
            let target = self.allocate()?;
            if let Err(e) = self.disk.write(target, &buf) {
                self.release(target);
                return Err(e.into());
            }
            match old {
                Some(b) => self.release(b),
                None => self.file_blocks += 1,
            }
            // Record each block as it is done, so an error later on leaves a
            // file that is short but consistent.
            let Some(Node { kind: Kind::File { size, blocks }, .. }) = self.nodes.get_mut(&id) else {
                return Err(Error::NotFound);
            };
            if i < have {
                blocks[i] = target;
            } else {
                blocks.push(target);
            }
            *size = (*size).max(to as u64);
            self.dirty = true;
        }
        self.touch(id, now);
        Ok(())
    }

    fn block_of(&self, id: Id, i: usize) -> Option<u32> {
        match &self.nodes.get(&id)?.kind {
            Kind::File { blocks, .. } => blocks.get(i).copied(),
            Kind::Folder(_) => None,
        }
    }

    /// Cut a file down to `len` bytes.
    pub fn truncate(&mut self, id: Id, len: u64, now: u64) -> Result<(), Error> {
        self.writable()?;
        let Kind::File { size, blocks } = &mut self.nodes.get_mut(&id).ok_or(Error::NotFound)?.kind
        else {
            return Err(Error::IsFolder);
        };
        if len > *size {
            return Err(Error::BadOffset);
        }
        *size = len;
        let gone = blocks.split_off(len.div_ceil(BLOCK as u64) as usize);
        self.file_blocks -= gone.len() as u32;
        for b in gone {
            self.release(b);
        }
        self.touch(id, now);
        Ok(())
    }

    /// Delete a file or an empty folder.
    pub fn remove(&mut self, from: Id, path: &str, now: u64) -> Result<(), Error> {
        self.writable()?;
        let (parent, name) = self.place(from, path)?;
        let id = *self.folder(parent)?.get(name).ok_or(Error::NotFound)?;
        if let Kind::Folder(c) = &self.node(id)?.kind {
            if !c.is_empty() {
                return Err(Error::NotEmpty);
            }
        }
        self.discard(parent, id);
        self.touch(parent, now);
        Ok(())
    }

    /// Drop a node that has no children.
    fn discard(&mut self, parent: Id, id: Id) {
        if let Some(n) = self.nodes.remove(&id) {
            self.name_bytes -= n.name.len();
            if let Ok(c) = self.folder_mut(parent) {
                c.remove(&n.name);
            }
            if let Kind::File { blocks, .. } = n.kind {
                self.file_blocks -= blocks.len() as u32;
                for b in blocks {
                    self.release(b);
                }
            }
        }
        self.dirty = true;
    }

    /// Move or rename. A file replaces a file already at `to`, in one step:
    /// this is how to save safely.
    pub fn rename(&mut self, from: Id, old: &str, new: &str, now: u64) -> Result<(), Error> {
        self.writable()?;
        let (old_parent, old_name) = self.place(from, old)?;
        let id = *self.folder(old_parent)?.get(old_name).ok_or(Error::NotFound)?;
        let (new_parent, new_name) = self.place(from, new)?;
        // A folder cannot be moved into itself.
        let mut up = new_parent;
        while up != ROOT {
            if up == id {
                return Err(Error::BadName);
            }
            up = self.node(up)?.parent;
        }
        let existing = self.folder(new_parent)?.get(new_name).copied();
        if existing == Some(id) {
            return Ok(());
        }
        if let Some(e) = existing {
            if self.stat(e)?.folder || self.stat(id)?.folder {
                return Err(Error::Exists);
            }
        }
        if self.depth(new_parent) + self.height(id) > MAX_DEPTH {
            return Err(Error::Limit);
        }
        self.make_room(0, new_name.len())?;
        if let Some(e) = existing {
            self.discard(new_parent, e);
        }
        self.folder_mut(old_parent)?.remove(old_name);
        self.folder_mut(new_parent)?.insert(String::from(new_name), id);
        self.name_bytes = self.name_bytes + new_name.len() - old_name.len();
        if let Some(n) = self.nodes.get_mut(&id) {
            n.parent = new_parent;
            n.name = String::from(new_name);
        }
        self.touch(old_parent, now);
        self.touch(new_parent, now);
        Ok(())
    }

    // --- commit -------------------------------------------------------------

    /// Make every change so far permanent, all together.
    pub fn commit(&mut self) -> Result<(), Error> {
        self.writable()?;
        if !self.dirty {
            return Ok(());
        }
        self.save()
    }

    /// Write a commit whether or not anything has changed.
    fn save(&mut self) -> Result<(), Error> {
        self.writable()?;
        let bytes = write_meta(&self.nodes, self.next_id);
        let count = bytes.len().div_ceil(BLOCK);
        if count > MAX_META {
            return Err(Error::Limit);
        }
        let mut meta = Vec::with_capacity(count);
        if let Err(e) = self.write_blocks(&bytes, &mut meta) {
            // Nothing refers to these yet, so the disk still holds the last
            // commit. If only a write failed, trying again later is safe.
            for b in meta {
                self.release(b);
            }
            return Err(e);
        }
        let slot = 1 - self.slot;
        let s = Super {
            seq: self.seq + 1,
            total: self.total,
            len: bytes.len() as u32,
            crc: crc32(&bytes),
            meta,
        };
        if self.disk.write(slot, &s.encode()).and_then(|_| self.disk.flush()).is_err() {
            // It may or may not have reached the disk. Writing anything more
            // could damage whichever commit is now current.
            self.failed = true;
            return Err(Error::Io);
        }
        // The commit whose superblock this replaced is history. The one before
        // this is now the fallback.
        let mut old = core::mem::take(&mut self.released);
        old.append(&mut core::mem::replace(&mut self.meta, s.meta));
        for b in core::mem::replace(&mut self.held, old) {
            self.used.set(b, false);
            self.free += 1;
        }
        self.fresh = Bits::new(self.total);
        self.seq = s.seq;
        self.slot = slot;
        self.dirty = false;
        Ok(())
    }

    fn write_blocks(&mut self, bytes: &[u8], meta: &mut Vec<u32>) -> Result<(), Error> {
        let mut buf = alloc::vec![0; BLOCK];
        for chunk in bytes.chunks(BLOCK) {
            let b = self.allocate()?;
            meta.push(b);
            buf[..chunk.len()].copy_from_slice(chunk);
            buf[chunk.len()..].fill(0);
            self.disk.write(b, &buf)?;
        }
        // Everything the new superblock leads to must be there before it is.
        // If this fails, the disk may have dropped file contents that it had
        // already accepted. Trying again would not bring them back, so no later
        // commit may claim to have saved them.
        if self.disk.flush().is_err() {
            self.failed = true;
            return Err(Error::Io);
        }
        Ok(())
    }

    /// Recompute the block accounting from scratch and compare.
    pub fn check(&self) -> bool {
        let others = self.meta.iter().chain(&self.released).chain(&self.held);
        let Some(used) = blocks_used(&self.nodes, others, self.total) else {
            return false;
        };
        used.0 == self.used.0
            && self.free == self.total - used.count()
            && self.file_blocks as usize == self.nodes.values().map(|n| n.blocks().len()).sum()
            && self.name_bytes == self.nodes.values().map(|n| n.name.len()).sum::<usize>()
    }
}

/// The blocks taken by the superblocks, the files and `others`. None if one is
/// out of range or claimed twice.
fn blocks_used<'a>(
    nodes: &'a BTreeMap<Id, Node>,
    others: impl Iterator<Item = &'a u32>,
    total: u32,
) -> Option<Bits> {
    let mut used = Bits::new(total);
    used.set(0, true);
    used.set(1, true);
    for &b in nodes.values().flat_map(|n| n.blocks()).chain(others) {
        if b >= total || used.get(b) {
            return None;
        }
        used.set(b, true);
    }
    Some(used)
}

/// What `mount` found.
struct Loaded {
    nodes: BTreeMap<Id, Node>,
    next_id: Id,
    total: u32,
    used: Bits,
    held: Vec<u32>,
    meta: Vec<u32>,
    seq: u64,
    slot: u32,
    rolled_back: bool,
}

/// Read and check the commit a superblock describes. None if it is no good.
fn load<D: Disk>(
    disk: &mut D,
    s: &Super,
) -> Result<Option<(BTreeMap<Id, Node>, Id, Bits)>, IoError> {
    let Some(bytes) = read_meta(disk, s)? else { return Ok(None) };
    Ok(parse_meta(&bytes, s.total).and_then(|(nodes, next_id)| {
        let used = blocks_used(&nodes, s.meta.iter(), s.total)?;
        Some((nodes, next_id, used))
    }))
}

/// The superblock and the metadata block of an empty filesystem.
fn empty(total: u32) -> [Vec<u8>; 2] {
    let kind = Kind::Folder(BTreeMap::new());
    let root = Node { parent: 0, name: String::new(), changed: 0, version: 0, kind };
    let mut meta = write_meta(&BTreeMap::from([(ROOT, root)]), ROOT + 1);
    let s = Super {
        seq: 1,
        total,
        len: meta.len() as u32,
        crc: crc32(&meta),
        meta: alloc::vec![EMPTY_META],
    };
    meta.resize(BLOCK, 0);
    [s.encode(), meta]
}

/// Whether the disk holds nothing but zeroes, apart from what `format` leaves
/// when the power fails during it. Every block we could ever write is checked,
/// and the end of a larger disk, where other systems keep things too.
fn never_used<D: Disk>(disk: &mut D) -> Result<bool, IoError> {
    let blocks = disk.blocks();
    let [superblock, meta] = empty(blocks.min(MAX_BLOCKS));
    let mut block = alloc::vec![0; BLOCK];
    for b in (0..blocks.min(MAX_BLOCKS)).chain(MAX_BLOCKS.max(blocks.saturating_sub(256))..blocks) {
        disk.read(b, &mut block)?;
        let ours = match b {
            0 => Some(&superblock),
            EMPTY_META => Some(&meta),
            _ => None,
        };
        for (i, sector) in block.chunks(512).enumerate() {
            let zero = sector.iter().all(|&x| x == 0);
            if !zero && !ours.is_some_and(|o| o[i * 512..(i + 1) * 512] == *sector) {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

// --- on disk ----------------------------------------------------------------

struct Super {
    seq: u64,
    total: u32,
    len: u32,
    crc: u32,
    meta: Vec<u32>,
}

impl Super {
    fn encode(&self) -> Vec<u8> {
        let mut b = Vec::with_capacity(BLOCK);
        b.extend(SUPER_MAGIC.to_le_bytes());
        b.extend(self.seq.to_le_bytes());
        for v in [self.total, self.len, self.crc, self.meta.len() as u32] {
            b.extend(v.to_le_bytes());
        }
        for m in &self.meta {
            b.extend(m.to_le_bytes());
        }
        b.resize(BLOCK - 4, 0);
        let crc = crc32(&b);
        b.extend(crc.to_le_bytes());
        b
    }

    fn parse(b: &[u8], disk_blocks: u32) -> Option<Super> {
        let mut r = Reader(b);
        if r.u64()? != SUPER_MAGIC || crc32(&b[..BLOCK - 4]) != Reader(&b[BLOCK - 4..]).u32()? {
            return None;
        }
        let seq = r.u64()?;
        let (total, len, crc, count) = (r.u32()?, r.u32()?, r.u32()?, r.u32()? as usize);
        let sane = (MIN_BLOCKS..=MAX_BLOCKS.min(disk_blocks)).contains(&total)
            && seq < u64::MAX
            && count <= MAX_META
            && (len as usize).div_ceil(BLOCK) == count;
        if !sane {
            return None;
        }
        let meta: Vec<u32> = (0..count).map(|_| r.u32()).collect::<Option<_>>()?;
        if meta.iter().any(|&m| m < 2 || m >= total) {
            return None;
        }
        Some(Super { seq, total, len, crc, meta })
    }
}

fn read_meta<D: Disk>(disk: &mut D, s: &Super) -> Result<Option<Vec<u8>>, IoError> {
    let mut bytes = alloc::vec![0; s.meta.len() * BLOCK];
    for (chunk, &b) in bytes.chunks_mut(BLOCK).zip(&s.meta) {
        disk.read(b, chunk)?;
    }
    bytes.truncate(s.len as usize);
    Ok((crc32(&bytes) == s.crc).then_some(bytes))
}

fn write_meta(nodes: &BTreeMap<Id, Node>, next_id: Id) -> Vec<u8> {
    let mut b = Vec::new();
    b.extend(META_MAGIC.to_le_bytes());
    b.extend(next_id.to_le_bytes());
    b.extend((nodes.len() as u32).to_le_bytes());
    for (id, n) in nodes {
        for v in [*id, n.parent, n.changed] {
            b.extend(v.to_le_bytes());
        }
        b.push(matches!(n.kind, Kind::Folder(_)) as u8);
        b.extend((n.name.len() as u16).to_le_bytes());
        b.extend(n.name.as_bytes());
        if let Kind::File { size, blocks } = &n.kind {
            b.extend(size.to_le_bytes());
            // Neighbouring blocks are stored as (first, count).
            let mut runs: Vec<(u32, u32)> = Vec::new();
            for &x in blocks {
                match runs.last_mut() {
                    Some((first, count)) if *first + *count == x => *count += 1,
                    _ => runs.push((x, 1)),
                }
            }
            b.extend((runs.len() as u32).to_le_bytes());
            for (first, count) in runs {
                b.extend(first.to_le_bytes());
                b.extend(count.to_le_bytes());
            }
        }
    }
    b
}

/// Decode metadata and check that it describes a proper tree. Which blocks are
/// used is checked separately, by `blocks_used`.
fn parse_meta(b: &[u8], total: u32) -> Option<(BTreeMap<Id, Node>, Id)> {
    let mut r = Reader(b);
    if r.u64()? != META_MAGIC {
        return None;
    }
    let next_id = r.u64()?;
    let count = r.u32()? as usize;
    if count > MAX_NODES || next_id > u64::MAX / 2 {
        return None;
    }
    let mut nodes = BTreeMap::new();
    // Counted over all files, so that a small image claiming the same blocks
    // many times over cannot use up memory.
    let mut left = total;
    for _ in 0..count {
        let (id, parent, changed) = (r.u64()?, r.u64()?, r.u64()?);
        let folder = match r.take(1)?[0] {
            0 => false,
            1 => true,
            _ => return None,
        };
        let len = r.u16()? as usize;
        let name = core::str::from_utf8(r.take(len)?).ok()?;
        if id == 0 || id >= next_id || (id == ROOT) != name.is_empty() {
            return None;
        }
        if id == ROOT && !(folder && parent == 0) || id != ROOT && !valid_name(name) {
            return None;
        }
        let kind = if folder {
            Kind::Folder(BTreeMap::new())
        } else {
            let size = r.u64()?;
            let runs = r.u32()?;
            let mut blocks: Vec<u32> = Vec::new();
            for _ in 0..runs {
                let (first, n) = (r.u32()?, r.u32()?);
                let end = first.checked_add(n)?;
                if n == 0 || end > total {
                    return None;
                }
                left = left.checked_sub(n)?;
                blocks.extend(first..end);
            }
            if size.div_ceil(BLOCK as u64) != blocks.len() as u64 {
                return None;
            }
            Kind::File { size, blocks }
        };
        let node = Node { parent, name: String::from(name), changed, version: 0, kind };
        if nodes.insert(id, node).is_some() {
            return None;
        }
    }
    if !r.0.is_empty() || !nodes.contains_key(&ROOT) {
        return None;
    }

    // Hang everything on its parent. Names within a folder must differ.
    let links: Vec<(Id, Id, String)> = nodes
        .iter()
        .filter(|(id, _)| **id != ROOT)
        .map(|(id, n)| (*id, n.parent, n.name.clone()))
        .collect();
    for (id, parent, name) in links {
        match &mut nodes.get_mut(&parent)?.kind {
            Kind::Folder(c) => {
                if c.insert(name, id).is_some() {
                    return None;
                }
            }
            Kind::File { .. } => return None,
        }
    }
    // Everything must hang from the root: no rings, and not too deep.
    let (mut seen, mut level) = (0, alloc::vec![ROOT]);
    for _ in 0..=MAX_DEPTH {
        seen += level.len();
        let mut below = Vec::new();
        for id in &level {
            if let Kind::Folder(c) = &nodes[id].kind {
                below.extend(c.values().copied());
            }
        }
        level = below;
    }
    (seen == nodes.len()).then_some((nodes, next_id))
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        if n > self.0.len() {
            return None;
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Some(a)
    }
    fn u16(&mut self) -> Option<u16> {
        self.take(2)?.try_into().ok().map(u16::from_le_bytes)
    }
    fn u32(&mut self) -> Option<u32> {
        self.take(4)?.try_into().ok().map(u32::from_le_bytes)
    }
    fn u64(&mut self) -> Option<u64> {
        self.take(8)?.try_into().ok().map(u64::from_le_bytes)
    }
}

const CRC_TABLE: [u32; 256] = {
    let mut t = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 != 0 { 0xedb8_8320 ^ (c >> 1) } else { c >> 1 };
            k += 1;
        }
        t[i] = c;
        i += 1;
    }
    t
};

fn crc32(data: &[u8]) -> u32 {
    !data.iter().fold(!0u32, |c, &b| CRC_TABLE[((c ^ b as u32) & 0xff) as usize] ^ (c >> 8))
}
