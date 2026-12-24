//! virtio block device, through the legacy I/O port interface.
//!
//! One request at a time, through a buffer of our own, so the device never sees
//! memory that belongs to anyone else.

use crate::io::{inb, inl, inw, outb, outl, outw};
use crate::mem::{frame, phys_to_virt, PAGE};
use crate::sched::{self, Tid};
use crate::sync::Lock;
use crate::{log, pci, pic, time};
use core::ptr::{read_volatile, write_volatile};
use core::sync::atomic::{fence, AtomicU16, AtomicU8, Ordering};
use vos_fs::{Disk, IoError, BLOCK};

const VENDOR: u16 = 0x1af4;
const LEGACY_BLOCK: u16 = 0x1001;

// Registers, relative to the first BAR.
const DEVICE_FEATURES: u16 = 0;
const DRIVER_FEATURES: u16 = 4;
const QUEUE_ADDRESS: u16 = 8;
const QUEUE_SIZE: u16 = 12;
const QUEUE_SELECT: u16 = 14;
const NOTIFY: u16 = 16;
const STATUS: u16 = 18;
const ISR: u16 = 19;
const CAPACITY: u16 = 20;

const ACKNOWLEDGE: u8 = 1;
const DRIVER: u8 = 2;
const DRIVER_OK: u8 = 4;
/// The device has a cache, and accepts requests to flush it.
const FEATURE_FLUSH: u32 = 1 << 9;

const READ: u32 = 0;
const WRITE: u32 = 1;
const FLUSH: u32 = 4;

const DESC_NEXT: u16 = 1;
const DESC_DEVICE_WRITES: u16 = 2;

const SECTOR: u64 = 512;
/// Far longer than any real request. After this the device is given up on.
const TIMEOUT_US: u64 = 10_000_000;

#[repr(C)]
struct Descriptor {
    address: u64,
    len: u32,
    flags: u16,
    next: u16,
}

pub struct Virtio {
    port: u16,
    blocks: u32,
    flushes: bool,
    /// Physical addresses: the queue, then a page holding the request header
    /// and its status byte, then the data.
    queue: u64,
    header: u64,
    data: u64,
    size: u16,
    /// Requests made so far, which is also the next used index to expect.
    count: u16,
    dead: bool,
}

/// For the interrupt handler.
static IRQ: AtomicU8 = AtomicU8::new(u8::MAX);
static PORT: AtomicU16 = AtomicU16::new(0);
static WAITER: Lock<Option<Tid>> = Lock::new(None);

const STATUS_AT: u64 = 16;

/// Bring up the first virtio disk, if there is one.
pub fn init() -> Option<Virtio> {
    let dev = pci::find(VENDOR, LEGACY_BLOCK)?;
    let bar = dev.read(0x10);
    if bar & 1 == 0 {
        log!("disk: virtio device without I/O ports, ignored");
        return None;
    }
    let port = (bar & 0xfffc) as u16;
    // Allow I/O ports and DMA, and do not suppress its interrupt line.
    dev.write(0x04, (dev.read(0x04) & 0xffff & !(1 << 10)) | 1 << 0 | 1 << 2);

    let (features, size) = unsafe {
        outb(port + STATUS, 0);
        outb(port + STATUS, ACKNOWLEDGE);
        outb(port + STATUS, ACKNOWLEDGE | DRIVER);
        let features = inl(port + DEVICE_FEATURES) & FEATURE_FLUSH;
        outl(port + DRIVER_FEATURES, features);
        outw(port + QUEUE_SELECT, 0);
        (features, inw(port + QUEUE_SIZE))
    };
    if size < 3 {
        log!("disk: no usable queue");
        return None;
    }

    // Descriptors and the available ring, then the used ring on its own page.
    let first = (16 * size as u64 + 6 + 2 * size as u64).next_multiple_of(PAGE);
    let second = (6 + 8 * size as u64).next_multiple_of(PAGE);
    let queue = frame::alloc_run(((first + second) / PAGE) as usize, 1)?;
    let header = frame::alloc_zeroed()?;
    let data = frame::alloc()?;
    unsafe {
        core::ptr::write_bytes(phys_to_virt(queue) as *mut u8, 0, (first + second) as usize);
        outl(port + QUEUE_ADDRESS, (queue / PAGE) as u32);
    }

    let irq = dev.read(0x3c) as u8;
    PORT.store(port, Ordering::Relaxed);
    if (3..16).contains(&irq) {
        IRQ.store(irq, Ordering::Relaxed);
        pic::unmask(irq);
    } // otherwise requests still finish, by polling

    let sectors = unsafe {
        outb(port + STATUS, ACKNOWLEDGE | DRIVER | DRIVER_OK);
        inl(port + CAPACITY) as u64 | (inl(port + CAPACITY + 4) as u64) << 32
    };
    let blocks = u32::try_from(sectors * SECTOR / BLOCK as u64).unwrap_or(u32::MAX);
    let flushes = features != 0;
    log!("disk: {} MiB, irq {}, {}", blocks / 256, irq, if flushes { "with cache" } else { "no cache" });
    Some(Virtio { port, blocks, flushes, queue, header, data, size, count: 0, dead: false })
}

/// Handle an interrupt if it belongs to the disk.
pub fn interrupt(irq: u8) {
    if irq != IRQ.load(Ordering::Relaxed) {
        return;
    }
    // Reading this is what makes the device release the line.
    unsafe { inb(PORT.load(Ordering::Relaxed) + ISR) };
    if let Some(t) = WAITER.lock().take() {
        sched::unpark_soon(t);
    }
}

impl Virtio {
    /// Carry out one request, with the data already in, or left in, `self.data`.
    fn request(&mut self, kind: u32, block: u32) -> Result<(), IoError> {
        if self.dead {
            return Err(IoError);
        }
        let n = self.size as u64;
        let header = phys_to_virt(self.header);
        let status = (header + STATUS_AT) as *mut u8;
        let queue = phys_to_virt(self.queue);
        let available = queue + 16 * n;
        let used = phys_to_virt(self.queue + (16 * n + 6 + 2 * n).next_multiple_of(PAGE));

        let into_memory = if kind == READ { DESC_DEVICE_WRITES } else { 0 };
        let last = Descriptor {
            address: self.header + STATUS_AT,
            len: 1,
            flags: DESC_DEVICE_WRITES,
            next: 0,
        };
        let chain = [
            Descriptor { address: self.header, len: 16, flags: DESC_NEXT, next: if kind == FLUSH { 2 } else { 1 } },
            Descriptor { address: self.data, len: BLOCK as u32, flags: DESC_NEXT | into_memory, next: 2 },
            last,
        ];
        unsafe {
            write_volatile(header as *mut [u32; 2], [kind, 0]);
            let sector = if kind == FLUSH { 0 } else { block as u64 * (BLOCK as u64 / SECTOR) };
            write_volatile((header + 8) as *mut u64, sector);
            write_volatile(status, 0xff);
            for (i, d) in chain.into_iter().enumerate() {
                write_volatile((queue as *mut Descriptor).add(i), d);
            }
            // Every request starts at descriptor 0, so the ring entries, which
            // begin as zero, never change.
            fence(Ordering::SeqCst);
            self.count = self.count.wrapping_add(1);
            write_volatile((available + 2) as *mut u16, self.count);
            fence(Ordering::SeqCst);
            outw(self.port + NOTIFY, 0);
        }

        let give_up = time::micros() + TIMEOUT_US;
        loop {
            *WAITER.lock() = Some(sched::current());
            if unsafe { read_volatile((used + 2) as *const u16) } == self.count {
                break;
            }
            let now = time::micros();
            if now >= give_up {
                // It might still write to our buffer some day, so the buffer is
                // never used for anything else, and neither is the device.
                self.dead = true;
                log!("disk: no answer, giving up on it");
                return Err(IoError);
            }
            // The interrupt wakes us. The deadline covers a lost one.
            sched::park_until(now + 20_000);
        }
        fence(Ordering::SeqCst);
        match unsafe { read_volatile(status) } {
            0 => Ok(()),
            s => {
                log!("disk: request {} for block {} failed with status {}", kind, block, s);
                Err(IoError)
            }
        }
    }

    fn buffer(&mut self) -> &mut [u8] {
        unsafe { core::slice::from_raw_parts_mut(phys_to_virt(self.data) as *mut u8, BLOCK) }
    }
}

impl Disk for Virtio {
    fn blocks(&self) -> u32 {
        self.blocks
    }

    fn read(&mut self, block: u32, out: &mut [u8]) -> Result<(), IoError> {
        if block >= self.blocks {
            return Err(IoError);
        }
        self.request(READ, block)?;
        out.copy_from_slice(self.buffer());
        Ok(())
    }

    fn write(&mut self, block: u32, data: &[u8]) -> Result<(), IoError> {
        if self.dead || block >= self.blocks {
            return Err(IoError);
        }
        self.buffer().copy_from_slice(data);
        self.request(WRITE, block)
    }

    fn flush(&mut self) -> Result<(), IoError> {
        if self.flushes {
            self.request(FLUSH, 0)
        } else {
            Ok(())
        }
    }
}
