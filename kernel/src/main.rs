//! VOS — an AI-native operating system. See VISION.md.
//!
//! This brings the kernel up, checks each part while the splash shows how far it
//! has got, and hands the screen to the desktop.

#![no_std]
#![no_main]

extern crate alloc;

mod ai;
mod art;
mod block;
mod bridge;
mod canvas;
mod clip;
mod desktop;
mod elf;
mod files;
mod font;
mod gdt;
mod input;
mod io;
mod limine;
mod marks;
mod mathx;
mod mem;
mod object;
mod paint;
mod pci;
mod pic;
mod power;
mod process;
mod raster;
mod sched;
mod serial;
mod settings;
mod splash;
mod sprite;
mod stop;
mod sync;
mod syscall;
mod theme;
mod time;
mod trap;
mod window;

use canvas::{Canvas, View};
const KERNEL_STACK: u64 = 128 * 1024;

/// What `kmain` hands to `start` across the stack switch.
struct Boot {
    fb: limine::Framebuffer,
    core_ok: bool,
}

static BOOT: canvas::Shared<Option<Boot>> =
    canvas::Shared(core::cell::UnsafeCell::new(None));

#[no_mangle]
pub extern "C" fn kmain() -> ! {
    unsafe {
        core::arch::asm!("cli", options(nomem, nostack));
        serial::init();
        log!("VOS {} booting", env!("CARGO_PKG_VERSION"));
        gdt::init();
        trap::init();
    }
    let core_ok = trap::self_test();
    log!("cpu: tables loaded, exception test {}", if core_ok { "passed" } else { "FAILED" });

    let fb = match limine::framebuffer() {
        Some(fb) => fb,
        None => {
            log!("display: none provided, halting");
            halt()
        }
    };
    log!("display: {}x{} {}bpp", fb.width, fb.height, fb.bpp);
    if fb.bpp != 32 {
        log!("display: unsupported depth, halting");
        halt(); // 32bpp only for now
    }

    unsafe {
        *BOOT.0.get() = Some(Boot { fb, core_ok });
        power::prepare();
        mem::init(&fb);
        // Leave the bootloader's stack for a guarded one of our own.
        let stack = mem::alloc_stack(KERNEL_STACK);
        core::arch::asm!(
            "mov rsp, {}",
            "xor ebp, ebp",
            "call {}",
            in(reg) stack,
            sym start,
            options(noreturn)
        );
    }
}

/// The rest of the kernel, on its own stack and page tables.
extern "C" fn start() -> ! {
    let Boot { fb, core_ok } = unsafe { (*BOOT.0.get()).take() }.expect("no boot info");
    let fb = &fb;
    process::install(limine::modules());
    unsafe {
        mem::reclaim_bootloader();
        mem::paging::prepare_user_mode();
        syscall::init();
    }

    let mem_ok = match mem::self_test() {
        Ok(()) => true,
        Err(e) => {
            log!("memory: self-test FAILED: {}", e);
            false
        }
    };
    let (free, total) = mem::frame::stats();
    let (heap_used, heap_mapped) = mem::heap::stats();
    log!(
        "memory: {} of {} MiB free, heap {} of {} KiB, self-test {}",
        free / 256,
        total / 256,
        heap_used / 1024,
        heap_mapped / 1024,
        if mem_ok { "passed" } else { "FAILED" }
    );

    #[cfg(feature = "fault")]
    trap::provoke();

    let (keyboard, mouse) = unsafe {
        pic::init();
        time::init();
        input::init()
    };
    let ticking = time::start();
    log!("time: tick test {}", if ticking { "passed" } else { "FAILED" });

    sched::init(sched::HIGH);
    // Use the display whole if it fits, otherwise centre a viewport in it.
    let c = Canvas {
        w: (fb.width as usize).min(canvas::MAX_W),
        h: (fb.height as usize).min(canvas::MAX_H),
    };
    let view = View {
        ox: (fb.width as usize - c.w) / 2,
        oy: (fb.height as usize - c.h) / 2,
    };
    canvas::clear_display(fb);
    theme::init();
    marks::bake();
    stop::prepare(fb, &c, &view);
    splash::begin(fb, &c, &view);
    splash::progress(40);
    let threads_ok = match sched::self_test() {
        Ok(()) => true,
        Err(e) => {
            log!("threads: self-test FAILED: {}", e);
            false
        }
    };
    log!("threads: self-test {}", if threads_ok { "passed" } else { "FAILED" });

    splash::progress(110);
    files::init();
    settings::load();
    splash::progress(180);
    let user_ok = check_user_mode();
    log!("user: isolation test {}", if user_ok { "passed" } else { "FAILED" });

    #[cfg(feature = "keeper")]
    process::spawn("keeper", b"", all_handles(), None).expect("starting the keeper");

    let parts = [
        ("processor", core_ok),
        ("memory", mem_ok),
        ("clock", ticking),
        ("scheduler", threads_ok),
        ("keyboard", keyboard),
        ("mouse", mouse),
        ("program isolation", user_ok),
    ];
    let failed: alloc::vec::Vec<&str> = parts.iter().filter(|(_, ok)| !ok).map(|(name, _)| *name).collect();
    splash::finish((!failed.is_empty()).then(|| alloc::format!("Did not pass its check: {}", failed.join(", "))));
    while !splash::over() {
        drain();
        sched::sleep_ms(8);
    }
    drain();
    log!("boot: sequence complete");
    #[cfg(feature = "stop-fault")]
    unsafe {
        core::ptr::read_volatile(0xffff_ffff_0000_0000 as *const u8);
    }
    #[cfg(feature = "stop-panic")]
    assert!(!splash::over(), "deliberate panic, for the boot tests");
    bridge::init();
    ai::init();
    desktop::run(fb, &c, &view)
}

/// Nothing is listening yet, so what was typed does not count.
fn drain() {
    while let Some(_event) = input::next() {
        #[cfg(feature = "input-log")]
        log!("event: {:?}", _event);
    }
}

/// Everything there is to give: for programs the kernel starts itself.
fn all_handles() -> alloc::vec::Vec<object::Handle> {
    use object::Object::*;
    [Console, Spawner, Folder(vos_fs::ROOT), Desktop, System].map(object::Handle::new).into()
}

/// However greedy other programs are, using files must not take long. This thread
/// is HIGH, as the desktop will be.
#[cfg(feature = "user-suite")]
fn files_stay_prompt() -> Result<(), &'static str> {
    const MIB: usize = 1 << 20;
    let mut data = alloc::vec![7u8; 16 * 1024];
    let id = files::with(|fs| {
        let id = fs.create(vos_fs::ROOT, "big", false, 0)?;
        for i in 0..MIB / data.len() {
            fs.write(id, (i * data.len()) as u64, &data, 0)?;
        }
        Ok(id)
    })
    .map_err(|_| "write")?;
    let start = |arg: &[u8]| process::spawn("helper", arg, all_handles(), None).map_err(|_| "spawn");

    // A NORMAL thread reads 1 MiB beside a busy loop.
    static TOOK: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
    extern "C" fn reader(id: usize) {
        let mut data = alloc::vec![0u8; 16 * 1024];
        let begin = time::micros();
        for i in 0..MIB / data.len() {
            let _ = files::with(|fs| fs.read(id as u64, (i * data.len()) as u64, &mut data));
        }
        TOOK.store(time::micros() - begin, core::sync::atomic::Ordering::Relaxed);
    }
    let busy = start(b"spin")?;
    sched::join(sched::spawn(sched::NORMAL, reader, id as usize));
    let took = TOOK.load(core::sync::atomic::Ordering::Relaxed) / 1000;

    // Then three programs that do nothing but read join it.
    let greedy = [start(b"read")?, start(b"read")?, start(b"read")?];
    sched::sleep_ms(300);
    let (mut worst, mut n) = (0, 0);
    let end = time::micros() + 3_000_000;
    while time::micros() < end {
        let begin = time::micros();
        files::with(|fs| fs.read(id, 0, &mut data[..100])).map_err(|_| "read")?;
        worst = worst.max(time::micros() - begin);
        n += 1;
        sched::sleep_ms(16);
    }
    log!("suite: 1 MiB beside a busy loop {} ms; {} reads beside greedy programs, slowest {} ms", took, n, worst / 1000);
    for p in greedy.iter().chain([&busy]) {
        p.kill();
        p.wait(time::micros() + 5_000_000).map_err(|_| "could not be killed")?;
    }
    files::with(|fs| fs.remove(vos_fs::ROOT, "big", 0)).map_err(|_| "remove")?;
    match (took, worst) {
        (1000.., _) => Err("slow beside a busy loop"),
        (_, 250_000..) => Err("kept waiting by greedy programs"),
        _ => Ok(()),
    }
}

/// Run the first program and see that it, and the isolation it checks, work.
fn check_user_mode() -> bool {
    let run = |name: &str| {
        let p = process::spawn(name, b"", all_handles(), None)?;
        p.wait(time::micros() + 180_000_000)
    };

    #[cfg(feature = "user-suite")]
    {
        // Everything a program started ends with it, though not instantly.
        let settled = || {
            let give_up = time::micros() + 5_000_000;
            while process::live() > 0 && time::micros() < give_up {
                sched::sleep_ms(5);
            }
            sched::sleep_ms(20); // let the last ones get off their stacks
            sched::tidy();
            // Blocks freed before a commit stay listed until the one after it. How
            // many that is depends on when the saver last ran, so make two
            // commits that free nothing but their own.
            for _ in 0..2 {
                let _ = files::with(|fs| {
                    fs.create(vos_fs::ROOT, "settle", false, 0)?;
                    fs.remove(vos_fs::ROOT, "settle", 0)?;
                    fs.commit()
                });
            }
            process::live() == 0 && object::channels() == 0 && window::count() == 0
        };
        // The line of threads waiting for the files keeps its size once it has
        // grown. Make it longer than the suite does, or it would grow in either
        // run depending on timing.
        extern "C" fn wait_in_line(_: usize) {
            let _ = files::with(|fs| Ok(fs.space()));
        }
        let mut line = alloc::vec::Vec::new();
        let _ = files::with(|_| {
            line.extend((0..12).map(|i| sched::spawn(sched::NORMAL, wait_in_line, i)));
            sched::sleep_ms(50);
            Ok(())
        });
        line.into_iter().for_each(sched::join);
        // Twice: whatever the second run uses beyond the first has leaked.
        let start = mem::free_or_pooled();
        let first = run("suite");
        let clean = settled();
        desktop::forget_notices();
        let before = (mem::free_or_pooled(), mem::heap::stats().0);
        let second = run("suite");
        let clean = settled() && clean;
        desktop::forget_notices();
        let after = (mem::free_or_pooled(), mem::heap::stats().0);
        log!("suite: {:?} then {:?}", first, second);
        log!("suite: free frames and heap bytes {:?} then {:?}", before, after);
        // The heap keeps what it grew by, but that must stay modest.
        let kept = (start - after.0) / 256;
        log!("suite: all processes, channels and windows gone: {}, heap kept {} MiB", clean, kept);
        let ok = first == Ok(0) && second == Ok(0) && before == after && clean && kept < 16;
        let prompt = files_stay_prompt();
        log!("suite: files under load: {:?}", prompt);
        let ok = ok && prompt.is_ok() && settled();
        log!("suite: {}", if ok { "passed" } else { "FAILED" });
    }

    match run("init") {
        Ok(0) => true,
        other => {
            log!("user: init ended with {:?}", other);
            false
        }
    }
}

pub fn halt() -> ! {
    loop {
        unsafe { core::arch::asm!("cli", "hlt", options(nomem, nostack)) };
    }
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    log!("KERNEL PANIC: {}", info);
    let reason = info.message();
    let at = info.location().map_or(("?", 0), |l| (l.file(), l.line()));
    let reason = format_args!("{} ({}:{})", reason, at.0, at.1);
    stop::show(&stop::Report { reason: Some(reason), ..Default::default() });
    log!("SYSTEM HALTED");
    halt()
}
