//! A hostile image must not cost more memory than the kernel can spare. In a
//! file of its own, because it counts every allocation in the program.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use vos_fs::*;

struct Count;
static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Count {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        PEAK.fetch_max(LIVE.fetch_add(l.size(), Relaxed) + l.size(), Relaxed);
        System.alloc(l)
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        LIVE.fetch_sub(l.size(), Relaxed);
        System.dealloc(p, l)
    }
}

#[global_allocator]
static COUNT: Count = Count;

struct Image(Vec<Vec<u8>>, u32);

impl Disk for Image {
    fn blocks(&self) -> u32 {
        self.1
    }
    fn read(&mut self, block: u32, out: &mut [u8]) -> Result<(), IoError> {
        match self.0.get(block as usize) {
            Some(b) => out.copy_from_slice(b),
            None => out.fill(0),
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

fn crc(d: &[u8]) -> u32 {
    !d.iter().fold(!0u32, |mut c, &b| {
        c ^= b as u32;
        (0..8).for_each(|_| c = if c & 1 != 0 { 0xedb8_8320 ^ (c >> 1) } else { c >> 1 });
        c
    })
}

/// `files` files that each claim the same `each` blocks.
fn image(files: u32, each: u32, total: u32) -> Image {
    let mut m = b"VOSMETA\x01".to_vec();
    m.extend((files as u64 + 2).to_le_bytes());
    m.extend((files + 1).to_le_bytes());
    let mut node = |id: u64, parent: u64, folder: u8, name: &str| {
        for v in [id, parent, 0] {
            m.extend(v.to_le_bytes());
        }
        m.push(folder);
        m.extend((name.len() as u16).to_le_bytes());
        m.extend(name.as_bytes());
        if folder == 0 {
            m.extend((each as u64 * 4096).to_le_bytes());
            for v in [1, 1000, each] {
                m.extend(v.to_le_bytes());
            }
        }
    };
    node(1, 0, 1, "");
    for i in 0..files {
        node(i as u64 + 2, 1, 0, &format!("{i}"));
    }
    let count = m.len().div_ceil(BLOCK) as u32;
    let mut s = b"VOSFS\0\0\x01".to_vec();
    s.extend(1u64.to_le_bytes());
    for v in [total, m.len() as u32, crc(&m), count] {
        s.extend(v.to_le_bytes());
    }
    (0..count).for_each(|i| s.extend((i + 2).to_le_bytes()));
    s.resize(BLOCK - 4, 0);
    let c = crc(&s);
    s.extend(c.to_le_bytes());
    let mut blocks = vec![s, vec![0; BLOCK]];
    for c in m.chunks(BLOCK) {
        let mut b = c.to_vec();
        b.resize(BLOCK, 0);
        blocks.push(b);
    }
    Image(blocks, total)
}

#[test]
fn hostile_images_are_cheap() {
    // The same image with one honest file is accepted, so this tests the limit
    // and not some mistake in the image.
    assert!(Fs::mount(image(1, 5000, 262_144)).is_ok());
    for (files, each) in [(4095, 250_000), (100, 250_000), (4095, 100), (2, 200_000)] {
        let i = image(files, each, 262_144);
        let base = LIVE.load(Relaxed);
        PEAK.store(base, Relaxed);
        let r = Fs::mount(i).map(drop).map_err(|e| e.0);
        assert_eq!(r, Err(MountError::Damaged));
        let peak = (PEAK.load(Relaxed) - base) >> 20;
        assert!(peak <= 8, "{files} files of {each} blocks took {peak} MiB");
    }
}
