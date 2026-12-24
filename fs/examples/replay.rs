//! Power cuts on what the real driver really sent. Reads a log made by QEMU's
//! `blklogwrites`, of a disk that began blank with the `keeper` program saving
//! to it. Rebuilds the disk as it could be after a cut at many points, where
//! anything not yet flushed may be lost or torn, and checks the file on it.
//!
//!   replay LOG CONFIRMED
//!
//! CONFIRMED is the last number the program was told was safe.

use std::collections::HashMap;
use std::rc::Rc;
use vos_fs::*;

const SECTOR: usize = 512;
const FLUSH: u64 = 1;
const SIZE: usize = 20_000;

type Sectors = HashMap<u64, Rc<[u8]>>;

/// What the power cut left, by sector.
struct Left(Sectors);

impl Disk for Left {
    fn blocks(&self) -> u32 {
        (64 << 20) / BLOCK as u32
    }
    fn read(&mut self, block: u32, out: &mut [u8]) -> Result<(), IoError> {
        for (i, o) in out.chunks_mut(SECTOR).enumerate() {
            match self.0.get(&(block as u64 * 8 + i as u64)) {
                Some(s) => o.copy_from_slice(s),
                None => o.fill(0),
            }
        }
        Ok(())
    }
    fn write(&mut self, _: u32, _: &[u8]) -> Result<(), IoError> {
        Err(IoError)
    }
    fn flush(&mut self) -> Result<(), IoError> {
        Ok(())
    }
}

/// The same as in user/src/bin/keeper.rs.
fn contents(n: u32) -> Vec<u8> {
    let mut x = n | 1 << 31;
    let mut v = Vec::from(n.to_le_bytes());
    while v.len() < SIZE {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        v.push(x as u8);
    }
    v
}

/// The number of the save that is on the disk, 0 for none.
fn found(sectors: Sectors, at: &str) -> u32 {
    let mut fs = match Fs::mount(Left(sectors)) {
        Ok(fs) => fs,
        Err((MountError::Blank, _)) => return 0,
        Err((e, _)) => panic!("{at}: {e:?}"),
    };
    let Ok(id) = fs.find(ROOT, "keeper") else { return 0 };
    let mut v = vec![0; SIZE + 1];
    let got = fs.read(id, 0, &mut v).unwrap();
    let n = u32::from_le_bytes(v[..4].try_into().unwrap());
    assert!(got == SIZE && v[..SIZE] == contents(n), "{at}: the file is damaged");
    n
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let log = std::fs::read(&args[1]).unwrap();
    let confirmed: u32 = args[2].parse().unwrap();
    let word = |at: usize| u64::from_le_bytes(log[at..at + 8].try_into().unwrap());
    assert_eq!(word(0), 0x6a73_6677_7368_72, "not a write log");
    assert_eq!(word(24) as u32 as usize, SECTOR);

    let mut x = 0x9e37_79b9_7f4a_7c15u64;
    let mut below = |n: u64| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        (x >> 11) % n
    };
    let (mut stable, mut cache) = (Sectors::new(), Vec::<(u64, Rc<[u8]>)>::new());
    let (mut writes, mut flushes, mut cuts, mut safe) = (0, 0u32, 0, 0);
    let mut at = SECTOR;
    // The emulator was killed, so the last entry may be incomplete.
    while at + SECTOR <= log.len() {
        let (first, count, flags) = (word(at), word(at + 8) as usize, word(at + 16));
        let data = at + SECTOR;
        if data + count * SECTOR > log.len() || (count == 0 && flags == 0) {
            break;
        }
        at = data + count * SECTOR;
        if flags & FLUSH != 0 {
            stable.extend(cache.drain(..));
            flushes += 1;
            let n = found(stable.clone(), &format!("flush {flushes}"));
            assert!(n >= safe, "flush {flushes}: went back from {safe} to {n}");
            safe = n;
        }
        for i in 0..count {
            cache.push((first + i as u64, log[data + i * SECTOR..][..SECTOR].into()));
        }
        writes += 1;
        for _ in 0..3 {
            let mut left = stable.clone();
            let keep = below(5);
            left.extend(cache.iter().filter(|_| below(4) < keep).cloned());
            let n = found(left, &format!("write {writes}"));
            assert!(n == safe || n == safe + 1, "write {writes}: found {n}, {safe} was safe");
            cuts += 1;
        }
    }
    println!("{writes} writes, {flushes} flushes, {cuts} cuts; {safe} safe, {confirmed} confirmed");
    // The point of it all: with everything unflushed gone, what the program was
    // told is safe is there.
    assert!(safe >= confirmed, "FAILED: confirmed saves were never flushed");
    assert!(confirmed >= 20 && flushes >= 2 * confirmed);
}
