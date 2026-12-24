//! Host tests, most of them about what survives when things go wrong.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use vos_fs::*;

struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Rng {
        Rng((seed + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15))
    }
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        ((self.0 >> 11) % n as u64) as usize
    }
}

/// A disk with a volatile cache, and power that can fail at any operation.
struct Platter {
    stable: Vec<u8>,
    /// Written but not flushed, in order.
    cache: Vec<(u32, Vec<u8>)>,
    /// Operations left before the power fails.
    power: usize,
    ops: usize,
    /// The next flush fails, and what was cached is lost.
    lose_flush: bool,
    /// The next write fails half way.
    tear_write: bool,
}

#[derive(Clone)]
struct Ram(Rc<RefCell<Platter>>);

impl Ram {
    fn new(blocks: usize) -> Ram {
        Ram(Rc::new(RefCell::new(Platter {
            stable: vec![0; blocks * BLOCK],
            cache: vec![],
            power: usize::MAX,
            ops: 0,
            lose_flush: false,
            tear_write: false,
        })))
    }

    /// What is on the platter after the power fails: any part of the cache may
    /// have made it, and the last sectors of any block may not have.
    fn after_power_cut(&self, rng: &mut Rng) -> Ram {
        let p = self.0.borrow();
        let mut stable = p.stable.clone();
        for (b, data) in &p.cache {
            let sectors = match rng.below(3) {
                0 => 0,
                1 => 8,
                _ => rng.below(9),
            };
            let at = *b as usize * BLOCK;
            stable[at..at + sectors * 512].copy_from_slice(&data[..sectors * 512]);
        }
        let r = Ram::new(0);
        r.0.borrow_mut().stable = stable;
        r
    }

    fn step(&self) -> Result<(), IoError> {
        let mut p = self.0.borrow_mut();
        p.ops += 1;
        if p.power == 0 {
            return Err(IoError);
        }
        p.power -= 1;
        Ok(())
    }
}

impl Disk for Ram {
    fn blocks(&self) -> u32 {
        (self.0.borrow().stable.len() / BLOCK) as u32
    }
    fn read(&mut self, block: u32, out: &mut [u8]) -> Result<(), IoError> {
        self.step()?;
        let p = self.0.borrow();
        let at = block as usize * BLOCK;
        out.copy_from_slice(&p.stable[at..at + BLOCK]);
        if let Some((_, d)) = p.cache.iter().rev().find(|(b, _)| *b == block) {
            out.copy_from_slice(d);
        }
        Ok(())
    }
    fn write(&mut self, block: u32, data: &[u8]) -> Result<(), IoError> {
        assert_eq!(data.len(), BLOCK);
        assert!(block < self.blocks());
        self.step()?;
        let mut p = self.0.borrow_mut();
        let mut data = data.to_vec();
        let torn = std::mem::take(&mut p.tear_write);
        if torn {
            data[64..].fill(0xee);
        }
        p.cache.push((block, data));
        if torn { Err(IoError) } else { Ok(()) }
    }
    fn flush(&mut self) -> Result<(), IoError> {
        self.step()?;
        let mut p = self.0.borrow_mut();
        let cache = std::mem::take(&mut p.cache);
        if std::mem::take(&mut p.lose_flush) {
            return Err(IoError);
        }
        for (b, d) in cache {
            let at = b as usize * BLOCK;
            p.stable[at..at + BLOCK].copy_from_slice(&d);
        }
        Ok(())
    }
}

/// Path to contents. None is a folder.
type Model = BTreeMap<String, Option<Vec<u8>>>;

fn snapshot(fs: &mut Fs<Ram>) -> Model {
    fn visit(fs: &mut Fs<Ram>, folder: Id, prefix: &str, out: &mut Model) {
        let mut after = String::new();
        loop {
            let Some((name, stat)) = fs.next(folder, &after).unwrap().map(|(n, s)| (n.to_string(), s))
            else {
                return;
            };
            let path = format!("{prefix}/{name}");
            if stat.folder {
                out.insert(path.clone(), None);
                visit(fs, stat.id, &path, out);
            } else {
                let mut data = vec![0; stat.size as usize + 10];
                let n = fs.read(stat.id, 0, &mut data).unwrap();
                assert_eq!(n as u64, stat.size);
                data.truncate(n);
                out.insert(path, Some(data));
            }
            after = name;
        }
    }
    let mut m = Model::new();
    visit(fs, ROOT, "", &mut m);
    m
}

fn mount(d: Ram) -> Fs<Ram> {
    match Fs::mount(d) {
        Ok(fs) => fs,
        Err((e, _)) => panic!("mount failed: {e:?}"),
    }
}

/// Looks at the platter directly: a normal read would use up power, or fail.
fn newest_slot(d: &Ram) -> usize {
    let p = d.0.borrow();
    let seq = |slot: usize| u64::from_le_bytes(p.stable[slot * BLOCK + 8..][..8].try_into().unwrap());
    (seq(1) > seq(0)) as usize
}

/// One random operation, applied to the filesystem and, if that worked, to a
/// simple model of what it should mean.
fn step(fs: &mut Fs<Ram>, model: &mut Model, rng: &mut Rng) -> Result<(), Error> {
    const NAMES: [&str; 5] = ["a", "b", "notes.txt", "Projects", "e"];
    let mut path = String::new();
    for _ in 0..=rng.below(3) {
        path = format!("{path}/{}", NAMES[rng.below(5)]);
    }
    let parent = |p: &str| p.rsplit_once('/').unwrap().0.to_string();
    let is_folder = |m: &Model, p: &str| p.is_empty() || m.get(p) == Some(&None);
    match rng.below(10) {
        0 | 1 => {
            let folder = rng.below(3) == 0;
            let r = fs.create(ROOT, &path, folder, 1);
            let ok = is_folder(model, &parent(&path)) && !model.contains_key(&path);
            match r {
                Ok(_) => {
                    assert!(ok);
                    model.insert(path, (!folder).then(Vec::new));
                }
                Err(Error::Io | Error::ReadOnly | Error::NoSpace) => return r.map(drop),
                Err(_) => assert!(!ok),
            }
        }
        2..=5 => {
            let Ok(id) = fs.find(ROOT, &path) else {
                assert!(!model.contains_key(&path));
                return Ok(());
            };
            let Some(Some(old)) = model.get(&path).cloned() else {
                assert_eq!(fs.write(id, 0, b"x", 1), Err(Error::IsFolder));
                return Ok(());
            };
            let at = if rng.below(2) == 0 { old.len() } else { rng.below(old.len() + 1) };
            let data: Vec<u8> = (0..rng.below(3) * rng.below(9000) + rng.below(50))
                .map(|_| rng.below(256) as u8)
                .collect();
            let r = fs.write(id, at as u64, &data, 1);
            if r.is_ok() {
                let mut new = old;
                new.resize(new.len().max(at + data.len()), 0);
                new[at..at + data.len()].copy_from_slice(&data);
                model.insert(path, Some(new));
            }
            return r;
        }
        6 => {
            let Ok(id) = fs.find(ROOT, &path) else { return Ok(()) };
            if let Some(Some(data)) = model.get_mut(&path) {
                let len = rng.below(data.len() + 1);
                fs.truncate(id, len as u64, 1)?;
                data.truncate(len);
            }
        }
        7 => match fs.remove(ROOT, &path, 1) {
            Ok(()) => {
                model.remove(&path).unwrap();
                let below = format!("{path}/");
                assert!(!model.keys().any(|k| k.starts_with(&below)));
            }
            Err(Error::Io) => return Err(Error::Io),
            Err(Error::ReadOnly) => return Err(Error::ReadOnly),
            Err(_) => {}
        },
        _ => {
            let to = format!("/{}", NAMES[rng.below(5)]);
            match fs.rename(ROOT, &path, &to, 1) {
                Ok(()) if to != path => {
                    let below = format!("{path}/");
                    let moved: Vec<String> = model
                        .keys()
                        .filter(|k| **k == path || k.starts_with(&below))
                        .cloned()
                        .collect();
                    assert!(!moved.is_empty());
                    for k in moved {
                        let v = model.remove(&k).unwrap();
                        model.insert(format!("{to}{}", &k[path.len()..]), v);
                    }
                }
                Ok(()) => {}
                Err(e @ (Error::Io | Error::ReadOnly | Error::NoSpace)) => return Err(e),
                Err(_) => {}
            }
        }
    }
    Ok(())
}

#[test]
fn behaves_like_the_model() {
    for seed in 0..60 {
        let mut rng = Rng::new(seed);
        let disk = Ram::new(400);
        let mut fs = Fs::format(disk.clone()).ok().unwrap();
        let mut model = Model::new();
        for i in 0..300 {
            step(&mut fs, &mut model, &mut rng).unwrap();
            assert!(fs.check(), "seed {seed} step {i}");
            if rng.below(12) == 0 {
                fs.commit().unwrap();
                assert!(fs.check());
            }
            if rng.below(40) == 0 {
                fs.commit().unwrap();
                fs = mount(disk.clone());
                assert!(fs.check() && !fs.rolled_back());
            }
        }
        assert_eq!(snapshot(&mut fs), model, "seed {seed}");
    }
}

/// The heart of it. Cut the power at a random operation, keep a random part of
/// the unflushed cache, and mount what is left.
#[test]
fn survives_power_cuts() {
    let (mut during_commit, mut kept_new, mut early, mut fallbacks) = (0, 0, 0, 0);
    for seed in 0..12_000 {
        let mut rng = Rng::new(seed);
        // Small, so blocks are reused as soon as they possibly can be.
        let disk = Ram::new(24 + rng.below(80));
        let mut fs = Fs::format(disk.clone()).ok().unwrap();
        disk.0.borrow_mut().power = rng.below(250);

        let mut model = Model::new();
        let mut committed = model.clone();
        let mut previous = None;
        let mut attempt = None;
        loop {
            let (before, generation) = (model.clone(), fs.generation());
            let r = step(&mut fs, &mut model, &mut rng);
            // An operation short of space commits what came before it, and only
            // that, however the operation itself then turns out.
            match fs.generation() - generation {
                0 => {}
                1 => previous = Some(std::mem::replace(&mut committed, before)),
                2 => {
                    previous = Some(before.clone());
                    committed = before;
                }
                n => panic!("{n} commits"),
            }
            early += (fs.generation() - generation) as usize;
            match r {
                Err(Error::NoSpace) => {}
                Err(_) => {
                    attempt = Some(model.clone());
                    break;
                }
                Ok(()) => {}
            }
            if rng.below(6) == 0 {
                attempt = Some(model.clone());
                let generation = fs.generation();
                match fs.commit() {
                    Ok(()) => {
                        let new = attempt.take().unwrap();
                        if fs.generation() != generation {
                            previous = Some(std::mem::replace(&mut committed, new));
                        }
                    }
                    Err(Error::Io) => {
                        during_commit += 1;
                        break;
                    }
                    Err(e) => panic!("{e:?}"),
                }
            }
            // At any moment, losing the newest superblock must give exactly the
            // commit before it, and say so.
            if let (0, Some(previous)) = (rng.below(20), &previous) {
                let copy = disk.after_power_cut(&mut rng);
                copy.0.borrow_mut().stable[newest_slot(&disk) * BLOCK + 100] ^= 1;
                let mut old = mount(copy);
                assert!(old.rolled_back() && old.check());
                assert_eq!(old.generation() + 1, fs.generation());
                assert_eq!(&snapshot(&mut old), previous, "seed {seed}: fallback changed");
                fallbacks += 1;
            }
            if disk.0.borrow().ops > 5000 {
                break;
            }
        }

        let after = disk.after_power_cut(&mut rng);
        let mut fs = mount(after.clone());
        assert!(fs.check(), "seed {seed}");
        let found = snapshot(&mut fs);
        let new = attempt.is_some_and(|a| a == found);
        assert!(found == committed || new, "seed {seed}: neither the old state nor the new");
        kept_new += new as usize;

        // And it is a working filesystem, not just a readable one.
        let mut model = found;
        for _ in 0..10 {
            let r = step(&mut fs, &mut model, &mut rng);
            assert!(matches!(r, Ok(()) | Err(Error::NoSpace)), "{r:?}");
        }
        fs.commit().unwrap();
        assert_eq!(snapshot(&mut mount(after)), model);
    }
    println!("{during_commit} cuts during a commit, {kept_new} kept the new state, {early} early commits, {fallbacks} fallbacks");
    assert!(during_commit > 500 && kept_new > 100 && early > 10 && fallbacks > 1000);
}

/// A full disk refuses new data but can always be cleaned up.
#[test]
fn full_disk_recovers() {
    for blocks in [16, 20, 64, 300] {
        let disk = Ram::new(blocks);
        let mut fs = Fs::format(disk.clone()).ok().unwrap();
        for round in 0..5 {
            let mut n = 0;
            loop {
                let id = match fs.create(ROOT, &format!("f{n}"), false, 0) {
                    Ok(id) => id,
                    Err(e) => {
                        assert_eq!(e, Error::NoSpace);
                        break;
                    }
                };
                n += 1;
                if let Err(e) = fs.write(id, 0, &[round; 5000], 0) {
                    assert_eq!(e, Error::NoSpace);
                    assert_eq!(fs.stat(id).unwrap().size, 0);
                    break;
                }
            }
            assert!(n > 1, "{blocks} blocks held only {n} files");
            fs.commit().unwrap();
            for i in 0..n {
                fs.remove(ROOT, &format!("f{i}"), 0).unwrap();
            }
            fs.commit().unwrap();
            assert!(fs.check());
        }
    }
}

/// Damage of any kind gives an error, the last commit or the one before it, and
/// never a panic. Damage to the contents of files is not detected, so here only
/// the rest is damaged.
#[test]
fn damaged_disks_do_not_panic() {
    let mut rng = Rng::new(7);
    let disk = Ram::new(200);
    let mut fs = Fs::format(disk.clone()).ok().unwrap();
    let mut model = Model::new();
    let mut commits = vec![];
    for _ in 0..2 {
        for _ in 0..200 {
            step(&mut fs, &mut model, &mut rng).unwrap();
        }
        fs.commit().unwrap();
        commits.push(model.clone());
    }
    let good = disk.0.borrow().stable.clone();
    let word = |at: usize| u32::from_le_bytes(good[at..at + 4].try_into().unwrap()) as usize;
    let mut places = vec![0, 1];
    for slot in 0..2 {
        let count = word(slot * BLOCK + 28);
        places.extend((0..count).map(|i| word(slot * BLOCK + 32 + i * 4)));
    }
    let mut results = [0; 3];
    for _ in 0..20_000 {
        let r = Ram::new(0);
        let mut bytes = good.clone();
        for _ in 0..=rng.below(4) {
            let within = if rng.below(2) == 0 { 200 } else { BLOCK };
            let i = places[rng.below(places.len())] * BLOCK + rng.below(within);
            bytes[i] = rng.below(256) as u8;
        }
        r.0.borrow_mut().stable = bytes;
        match Fs::mount(r) {
            Ok(mut fs) => {
                assert!(fs.check());
                let found = snapshot(&mut fs);
                let old = found != commits[1];
                assert!(!old || (found == commits[0] && fs.rolled_back()));
                results[old as usize] += 1;
            }
            Err((e, _)) => {
                // Unknown if both signatures are gone. Never blank.
                assert!(matches!(e, MountError::Damaged | MountError::Unknown));
                results[2] += 1;
            }
        }
    }
    println!("damaged disks: newest, older, refused: {results:?}");
    assert!(results.iter().all(|&n| n > 100));
}

/// Checksums stop accidents. This gets past them, as a hostile image would.
#[test]
fn hostile_metadata_does_not_panic() {
    fn crc(d: &[u8]) -> u32 {
        !d.iter().fold(!0u32, |mut c, &b| {
            c ^= b as u32;
            (0..8).for_each(|_| c = if c & 1 != 0 { 0xedb8_8320 ^ (c >> 1) } else { c >> 1 });
            c
        })
    }
    let mut rng = Rng::new(9);
    let disk = Ram::new(64);
    let mut fs = Fs::format(disk.clone()).ok().unwrap();
    for p in ["d", "d/e", "d/e/f"] {
        fs.create(ROOT, p, true, 0).unwrap();
    }
    for p in ["x", "d/y", "d/e/z"] {
        let id = fs.create(ROOT, p, false, 0).unwrap();
        fs.write(id, 0, &[1; 9000], 0).unwrap();
    }
    fs.commit().unwrap();
    let good = disk.0.borrow().stable.clone();
    let word = |b: &[u8], at: usize| u32::from_le_bytes(b[at..at + 4].try_into().unwrap()) as usize;
    let slot = (0..2).max_by_key(|s| word(&good, s * BLOCK + 8)).unwrap() * BLOCK;
    let (len, meta) = (word(&good, slot + 20), word(&good, slot + 32) * BLOCK);
    let mut accepted = 0;
    for _ in 0..100_000 {
        let mut b = good.clone();
        b[(BLOCK - slot)..(2 * BLOCK - slot)].fill(0); // no older state to fall back on
        for _ in 0..=rng.below(3) {
            b[meta + rng.below(len)] = [0, 1, 2, 3, 255, rng.below(256) as u8][rng.below(6)];
        }
        let c = crc(&b[meta..meta + len]);
        b[slot + 24..slot + 28].copy_from_slice(&c.to_le_bytes());
        let c = crc(&b[slot..slot + BLOCK - 4]);
        b[slot + BLOCK - 4..slot + BLOCK].copy_from_slice(&c.to_le_bytes());
        let r = Ram::new(0);
        r.0.borrow_mut().stable = b;
        if let Ok(mut fs) = Fs::mount(r) {
            accepted += 1;
            assert!(fs.check());
            snapshot(&mut fs);
            let _ = fs.create(ROOT, "new", false, 0).map(|id| fs.write(id, 0, &[2; 5000], 0));
            let _ = fs.commit();
        }
    }
    println!("{accepted} altered images were still valid");
    assert!(accepted > 100);
}

#[test]
fn other_disks_are_left_alone() {
    let blank = Ram::new(64);
    assert!(matches!(Fs::mount(blank), Err((MountError::Blank, _))));
    let other = Ram::new(64);
    other.0.borrow_mut().stable[510..512].copy_from_slice(&[0x55, 0xaa]); // a boot sector
    assert!(matches!(Fs::mount(other), Err((MountError::Unknown, _))));
    let ours = Ram::new(64);
    Fs::format(ours.clone()).ok().unwrap();
    ours.0.borrow_mut().stable[8..BLOCK].fill(9);
    ours.0.borrow_mut().stable[BLOCK + 8..2 * BLOCK].fill(9);
    assert!(matches!(Fs::mount(ours), Err((MountError::Damaged, _))));
}

#[test]
fn names_and_limits() {
    let mut fs = Fs::format(Ram::new(4000)).ok().unwrap();
    for bad in ["", "/", "a/../b", "..", ".", "a\nb", &"n".repeat(101)] {
        assert_eq!(fs.create(ROOT, bad, false, 0), Err(Error::BadName), "{bad:?}");
    }
    fs.create(ROOT, "d", true, 0).unwrap();
    fs.create(ROOT, "d/e", true, 0).unwrap();
    assert_eq!(fs.rename(ROOT, "d", "d/e/f", 0), Err(Error::BadName));
    assert_eq!(fs.rename(ROOT, "d", "d", 0), Ok(()));
    assert_eq!(fs.remove(ROOT, "d", 0), Err(Error::NotEmpty));
    let f = fs.create(ROOT, "f", false, 0).unwrap();
    assert_eq!(fs.write(f, 1, b"x", 0), Err(Error::BadOffset));
    assert_eq!(fs.write(f, 0, &vec![0; 20 << 20], 0), Err(Error::NoSpace));
    assert_eq!(fs.create(ROOT, "f/g", false, 0), Err(Error::NotFolder));
    // Bytes cut off do not come back when the file grows again.
    fs.write(f, 0, b"secret", 0).unwrap();
    fs.truncate(f, 1, 0).unwrap();
    fs.write(f, 1, b"-", 0).unwrap();
    let mut b = [0; 10];
    assert_eq!(fs.read(f, 0, &mut b), Ok(2));
    assert_eq!(&b[..2], b"s-");

    let mut path = String::from("d");
    let deepest = loop {
        path += "/x";
        if let Err(e) = fs.create(ROOT, &path, true, 0) {
            break e;
        }
    };
    assert_eq!(deepest, Error::Limit);
    let mut n = 0;
    let most = loop {
        match fs.create(ROOT, &format!("many{n}"), false, 0) {
            Ok(_) => n += 1,
            Err(e) => break e,
        }
    };
    assert_eq!(most, Error::Limit);
    fs.commit().unwrap();
    let mut fs = mount(fs.into_disk());
    assert!(fs.check());
    assert!(snapshot(&mut fs).len() > 4000);
}

/// Faults that pass, unlike a power cut: writes that fail half way, flushes that
/// lose data, and resets that leave the disk's cache alive. Between them come
/// real power cuts, all on the same disk.
#[test]
fn survives_passing_faults() {
    let mut seen = [0; 4];
    for seed in 0..4000 {
        let mut rng = Rng::new(seed ^ 0xfa17);
        let mut disk = Ram::new(24 + rng.below(80));
        let mut fs = Fs::format(disk.clone()).ok().unwrap();
        let mut model = Model::new();
        let mut committed = model.clone();
        for round in 0..200 {
            let fault = rng.below(30);
            match fault {
                0 => disk.0.borrow_mut().tear_write = true,
                1 => disk.0.borrow_mut().lose_flush = true,
                _ => {}
            }
            let (before, generation) = (model.clone(), fs.generation());
            let r = step(&mut fs, &mut model, &mut rng);
            if fs.generation() != generation {
                committed = before;
            }
            let mut attempt = None;
            match r {
                Ok(()) | Err(Error::NoSpace) => {}
                Err(Error::Io) => {
                    // A write may have been done in part. Take what the
                    // filesystem now says as the truth, but only for the one
                    // file: nothing else may have changed.
                    let now = snapshot(&mut fs);
                    let differ = model.keys().filter(|k| now.get(*k) != model.get(*k)).count();
                    assert!(now.len() == model.len() && differ <= 1, "seed {seed} round {round}");
                    model = now;
                }
                Err(Error::ReadOnly) => {}
                Err(e) => panic!("{e:?}"),
            }
            assert!(fs.check());
            if rng.below(5) == 0 {
                let generation = fs.generation();
                match fs.commit() {
                    Ok(()) => committed = model.clone(),
                    Err(Error::Io | Error::ReadOnly) => attempt = Some(model.clone()),
                    Err(e) => panic!("{e:?}"),
                }
                assert!(fs.generation() <= generation + 1);
            }
            {
                let mut p = disk.0.borrow_mut();
                p.tear_write = false;
                p.lose_flush = false;
            }
            let restart = rng.below(25);
            if restart < 2 || fs.commit() == Err(Error::ReadOnly) {
                // 0: the power goes. Otherwise a reset, and the cache survives.
                if restart == 0 {
                    disk = disk.after_power_cut(&mut rng);
                }
                fs = mount(disk.clone());
                let found = snapshot(&mut fs);
                assert!(
                    found == committed || found == model || Some(&found) == attempt.as_ref(),
                    "seed {seed} round {round}: neither the old state nor the new"
                );
                // Mounting made it safe, whatever it was.
                committed = found.clone();
                model = found;
                seen[2 + (restart == 0) as usize] += 1;
            } else {
                committed = model.clone();
            }
            if fault < 2 {
                seen[fault] += 1;
            }
        }
    }
    println!("torn writes, lost flushes, resets, power cuts: {seen:?}");
    assert!(seen.iter().all(|&n| n > 1000));
}

fn put(fs: &mut Fs<Ram>, path: &str, data: &[u8]) -> Id {
    let id = fs.create(ROOT, path, false, 0).unwrap();
    fs.write(id, 0, data, 0).unwrap();
    id
}

#[test]
fn a_failed_flush_is_never_papered_over() {
    let disk = Ram::new(64);
    let mut fs = Fs::format(disk.clone()).ok().unwrap();
    put(&mut fs, "letter", b"important");
    disk.0.borrow_mut().lose_flush = true;
    assert_eq!(fs.commit(), Err(Error::Io));
    assert_eq!(fs.commit(), Err(Error::ReadOnly));
    assert!(snapshot(&mut mount(disk)).is_empty());
}

#[test]
fn a_failed_write_leaves_earlier_bytes_alone() {
    let disk = Ram::new(64);
    let mut fs = Fs::format(disk.clone()).ok().unwrap();
    let log = put(&mut fs, "log", &[b'A'; 100]);
    disk.0.borrow_mut().tear_write = true;
    assert_eq!(fs.write(log, 100, b"more", 0), Err(Error::Io));
    fs.commit().unwrap();
    assert_eq!(snapshot(&mut mount(disk))["/log"], Some(vec![b'A'; 100]));
}

/// After a restart too, the older of the two commits must stay whole for as long
/// as it is the fallback.
#[test]
fn the_fallback_survives_a_restart() {
    let mut checked = 0;
    for seed in 0..3000 {
        let mut rng = Rng::new(seed ^ 0xba7);
        let disk = Ram::new(24 + rng.below(40));
        let mut fs = Fs::format(disk.clone()).ok().unwrap();
        let mut model = Model::new();
        let mut commits = vec![];
        for _ in 0..3 {
            for _ in 0..15 {
                let _ = step(&mut fs, &mut model, &mut rng);
            }
            // Something must change, or there is no commit.
            let _ = fs.create(ROOT, &format!("n{}", commits.len()), true, 0).map(|_| {
                model.insert(format!("/n{}", commits.len()), None);
            });
            let generation = fs.generation();
            fs.commit().unwrap();
            if fs.generation() == generation + 1 {
                commits.push(model.clone());
            }
        }
        let mut fs = mount(disk.clone());
        let generation = fs.generation();
        if commits.len() < 3 {
            continue;
        }
        for _ in 0..30 {
            let _ = step(&mut fs, &mut model, &mut rng);
            if fs.generation() != generation {
                break;
            }
            let copy = Ram::new(0);
            {
                let (from, mut to) = (disk.0.borrow(), copy.0.borrow_mut());
                to.stable = from.stable.clone();
                for (b, d) in &from.cache {
                    to.stable[*b as usize * BLOCK..][..BLOCK].copy_from_slice(d);
                }
            }
            let slot = newest_slot(&copy);
            copy.0.borrow_mut().stable[slot * BLOCK + 100] ^= 1;
            assert_eq!(snapshot(&mut mount(copy)), commits[1], "seed {seed}");
            checked += 1;
        }
    }
    println!("{checked} fallbacks after a restart");
    assert!(checked > 1000);
}

/// The reset comes when a superblock is written but not yet safe.
#[test]
fn a_reset_does_not_trust_the_cache() {
    let disk = Ram::new(24);
    let mut fs = Fs::format(disk.clone()).ok().unwrap();
    put(&mut fs, "alice", &[1; 9000]);
    fs.commit().unwrap();
    fs.remove(ROOT, "alice", 0).unwrap();
    let old = disk.0.borrow().stable.clone();
    fs.commit().unwrap();
    {
        let mut p = disk.0.borrow_mut();
        for b in 0..2 {
            let r = b * BLOCK..(b + 1) * BLOCK;
            let new = p.stable[r.clone()].to_vec();
            if new != old[r.clone()] {
                p.stable[r.clone()].copy_from_slice(&old[r]);
                p.cache.push((b as u32, new));
            }
        }
        assert_eq!(p.cache.len(), 1);
    }
    let mut fs = mount(disk.clone());
    let written = disk.0.borrow().cache.len();
    for i in 0..3 {
        put(&mut fs, &format!("b{i}"), &[2; 5000]);
    }
    // Then the power goes, and only the later writes had reached the platter.
    disk.0.borrow_mut().cache.drain(..written);
    disk.flush_all();
    mount(disk);
}

impl Ram {
    fn flush_all(&self) {
        Disk::flush(&mut self.clone()).unwrap();
    }
}

/// However full the disk and however fast its metadata grew, deleting works.
#[test]
fn a_full_disk_can_always_save_a_deletion() {
    for (blocks, big) in [(2048, 1880), (2048, 1500), (2048, 600), (700, 500), (300, 250)] {
        for sync_between in [false, true] {
            let disk = Ram::new(blocks);
            let mut fs = Fs::format(disk.clone()).ok().unwrap();
            let id = fs.create(ROOT, "big", false, 0).unwrap();
            let mut n = 0u64;
            while n < big && fs.write(id, n * 4096, &[1; 4096], 0).is_ok() {
                n += 1;
            }
            fs.commit().unwrap();
            let mut files = 0;
            while fs.create(ROOT, &format!("{files:0100}"), false, 0).is_ok() {
                files += 1;
                if sync_between && files % 700 == 0 {
                    fs.commit().unwrap();
                }
            }
            for i in 0..files.min(20) {
                fs.commit().unwrap();
                fs.remove(ROOT, &format!("{i:0100}"), 0).unwrap();
            }
            fs.commit().unwrap();
            fs.remove(ROOT, "big", 0).unwrap();
            fs.commit().unwrap();
            assert!(fs.check());
            // And the space really is there again, as promised.
            let (free, _) = fs.space();
            let id = fs.create(ROOT, "again", false, 0).unwrap();
            fs.write(id, 0, &vec![2; free as usize * 9 / 10], 0).unwrap();
            fs.commit().unwrap();
        }
    }
}

#[test]
fn only_empty_disks_are_formatted() {
    let kind = |d: Ram| Fs::mount(d).map(drop).map_err(|e| e.0);
    // btrfs, ISO 9660, ext4, and something at the very end.
    for at in [0x10040, 0x8001, 0x438, 300 * BLOCK - 1] {
        let d = Ram::new(300);
        d.0.borrow_mut().stable[at] = 1;
        assert_eq!(kind(d), Err(MountError::Unknown), "{at:#x}");
    }
    // A power cut at any point of formatting leaves a disk that is still blank
    // or already formatted, never one that is lost.
    for power in 0..12 {
        for seed in 0..200 {
            let d = Ram::new(64);
            d.0.borrow_mut().power = power;
            let _ = Fs::format(d.clone());
            let r = kind(d.after_power_cut(&mut Rng::new(seed)));
            assert!(matches!(r, Ok(()) | Err(MountError::Blank)), "{power}: {r:?}");
        }
    }
    // But a real filesystem that lost its superblocks is not blank.
    let d = Ram::new(64);
    let mut fs = Fs::format(d.clone()).ok().unwrap();
    put(&mut fs, "x", b"precious");
    fs.commit().unwrap();
    d.0.borrow_mut().stable[..2 * BLOCK].fill(0);
    assert_eq!(kind(d), Err(MountError::Unknown));
}
