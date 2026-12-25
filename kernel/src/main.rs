//! VOS — an AI-native operating system. See VISION.md.
//!
//! Phase 1, step 0: bring up the framebuffer the bootloader handed us and play
//! the boot sequence. There is no scheduler, no filesystem and no AI yet — when
//! the sequence finishes the machine idles on the welcome frame.

#![no_std]
#![no_main]

extern crate alloc;

mod ai;
mod art;
mod block;
mod bridge;
mod canvas;
mod desktop;
mod elf;
mod emblem;
mod files;
mod font;
#[cfg(feature = "gallery")]
mod gallery;
mod gdt;
mod glyphs;
mod input;
mod io;
mod limine;
mod marks;
mod mathx;
mod mem;
#[allow(dead_code)] // carries more than the kernel uses
mod models;
mod object;
mod paint;
mod pci;
mod pic;
mod process;
mod raster;
mod sched;
mod serial;
mod sprite;
mod stop;
mod sync;
mod syscall;
mod theme;
mod time;
mod trap;
mod window;

use canvas::{Canvas, View};
use font::Face;
use mathx::{pulse, smoothstep};

/// Layout, as fractions of the composition.
mod layout {
    pub const EMBLEM_W: f32 = 0.46; // of width
    pub const EMBLEM_CY: f32 = 0.300; // of height
    pub const WORD_Y: f32 = 0.500;
    pub const WORD_CAP: f32 = 0.098;
    pub const SUB_Y: f32 = 0.640;
    pub const LOG_Y: f32 = 0.715;
    pub const LOG_STEP: f32 = 0.038;
    pub const RULE_Y: f32 = 0.906;
    pub const COLUMN: f32 = 0.30; // half-width of the instrument column
}

/// The boot log: label, and when the line arrives. The status beside each is
/// what actually happened; parts that do not exist yet say OFFLINE.
const LOG: [(&str, f32); 5] = [
    ("SYSTEM CORE", 5.60),
    ("MEMORY MAP", 6.15),
    ("CAPABILITY MANAGER", 6.70),
    ("CONTEXT ENGINE", 7.25),
    ("INTENT INTERFACE", 7.80),
];

/// When the boot sequence has finished arriving, in seconds.
const SETTLED: f32 = 9.6;

/// How long it stays before the desktop appears.
const HOLD: f32 = 1.0;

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
    let threads_ok = match sched::self_test() {
        Ok(()) => true,
        Err(e) => {
            log!("threads: self-test FAILED: {}", e);
            false
        }
    };
    log!("threads: self-test {}", if threads_ok { "passed" } else { "FAILED" });

    files::init();
    let user_ok = check_user_mode();
    log!("user: isolation test {}", if user_ok { "passed" } else { "FAILED" });

    #[cfg(feature = "keeper")]
    process::spawn("keeper", b"", all_handles(), None).expect("starting the keeper");

    canvas::clear_display(fb);

    // Use the display whole if it fits, otherwise centre a viewport in it.
    let c = Canvas {
        w: (fb.width as usize).min(canvas::MAX_W),
        h: (fb.height as usize).min(canvas::MAX_H),
    };
    let view = View {
        ox: (fb.width as usize - c.w) / 2,
        oy: (fb.height as usize - c.h) / 2,
    };

    // --- bake everything that never changes ---------------------------------
    let emblem = art::bake_emblem((c.w as f32 * layout::EMBLEM_W) as usize & !1);
    let ecx = c.w as f32 * 0.5;
    let ecy = c.h as f32 * layout::EMBLEM_CY;

    // Three optical sizes of one face. The display cut is set much heavier so
    // the wordmark holds its own against the emblem.
    let word_cap = (c.h as f32 * layout::WORD_CAP) as usize;
    let display = Face::bake(word_cap, word_cap as f32 * 0.165);
    let sub = Face::bake((c.h / 40).max(9), (c.h as f32 / 40.0).max(9.0) * 0.11);
    let small = Face::bake((c.h / 52).max(8), (c.h as f32 / 52.0).max(8.0) * 0.115);

    art::bake_background(&c);
    art::bake_glow(&c, ecx, ecy);

    let scene = Scene {
        emblem,
        ecx,
        ecy,
        display,
        sub,
        small,
        status: [
            if core_ok && threads_ok && ticking && keyboard && mouse { "ONLINE" } else { "FAULT" },
            if mem_ok { "ONLINE" } else { "FAULT" },
            if user_ok { "ONLINE" } else { "FAULT" },
            "OFFLINE",
            "OFFLINE",
        ],
    };

    // The desktop's type and marks, and the screen for when the kernel stops.
    let begin = time::micros();
    let fonts = paint::Type::bake();
    let faces = time::micros() - begin;
    marks::bake();
    stop::prepare(fb, &c, &view, &fonts.faces[3], &fonts.faces[1]);
    let all = time::micros() - begin;
    let (used, size) = raster::arena();
    log!("display: text baked in {} us, marks in {} us, arena {} of {} KB", faces, all - faces, used / 1024, size / 1024);

    let mut t0 = time::now();
    let mut settled = false;
    loop {
        while let Some(event) = input::next() {
            #[cfg(feature = "input-log")]
            log!("event: {:?}", event);
            // Any key skips to the end of the sequence.
            if let input::Event::Key { down: true, .. } = event {
                if !settled {
                    t0 = time::now() - SETTLED;
                }
            }
        }
        let t = time::now() - t0;
        render(&c, t, &scene);
        c.present(fb, &view);
        sched::sleep_ms(4); // let everything else run between frames
        if !settled && t >= SETTLED {
            settled = true;
            log!("boot: sequence complete");
            #[cfg(feature = "stop-fault")]
            unsafe {
                core::ptr::read_volatile(0xffff_ffff_0000_0000 as *const u8);
            }
            #[cfg(feature = "stop-panic")]
            assert!(!settled, "deliberate panic, for the boot tests");
            #[cfg(feature = "gallery")]
            gallery::run(&c, fb, &view, &fonts.faces);
        }
        if t >= SETTLED + HOLD {
            break;
        }
    }
    let begin = time::micros();
    art::ground(&c);
    log!("display: ground baked in {} us", time::micros() - begin);
    bridge::init();
    ai::init();
    desktop::run(fb, &c, &view, &fonts)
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
        let before = (mem::free_or_pooled(), mem::heap::stats().0);
        let second = run("suite");
        let clean = settled() && clean;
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

struct Scene {
    emblem: raster::Mask,
    ecx: f32,
    ecy: f32,
    display: Face,
    sub: Face,
    small: Face,
    status: [&'static str; 5],
}

fn render(c: &Canvas, t: f32, s: &Scene) {
    // Ground and light, in one pass.
    let mut beam = smoothstep(0.60, 2.60, t) * 0.88;
    beam *= 1.0 - 0.50 * pulse(1.05, 1.16, t);
    beam *= 1.0 - 0.34 * pulse(1.44, 1.54, t);
    if t > SETTLED {
        // Settle into a slow breath once the sequence is done.
        let phase = ((t - SETTLED) * 0.5) % 2.0;
        let b = if phase < 1.0 { phase } else { 2.0 - phase };
        beam *= 0.93 + 0.07 * b;
    }
    art::compose_base(c, beam, smoothstep(0.30, 1.60, t));

    // --- emblem -------------------------------------------------------------
    let ex = (s.ecx - s.emblem.w as f32 * 0.5) as i32;
    let ey = (s.ecy - s.emblem.h as f32 * 0.5) as i32;
    let e_in = smoothstep(1.30, 3.00, t);
    if e_in > 0.0 {
        // The reveal opens outward from the centre line.
        let reach = smoothstep(1.30, 3.20, t);
        let sweep = smoothstep(3.05, 4.20, t);
        let sweep_amt = 1.0 - smoothstep(3.95, 4.45, t);

        c.mask_shaded(&s.emblem, ex, ey, e_in, |u, _v| {
            let from_centre = mathx::fabs(u - 0.5) * 2.0;
            if from_centre > reach {
                return theme::VOID;
            }
            // A silhouette in front of the light: near-black, except where the
            // sweep catches an edge on its way past.
            let band = 1.0 - (mathx::fabs(u - sweep) * 4.5).min(1.0);
            let base = theme::mix(theme::VOID, theme::STEEL, 0.16);
            theme::mix(base, theme::SIGNAL, band * band * 0.80 * sweep_amt)
        });
    }

    // --- wordmark -----------------------------------------------------------
    let w_in = smoothstep(3.40, 4.30, t);
    if w_in > 0.0 {
        let track = (s.display.cap as f32 * 0.16) as i32;
        s.display.draw_centered(
            c,
            "VOS",
            (c.w / 2) as i32,
            (c.h as f32 * layout::WORD_Y) as i32,
            track,
            theme::SIGNAL,
            w_in,
        );
    }

    // --- subtitle -----------------------------------------------------------
    let s_in = smoothstep(4.20, 5.10, t);
    if s_in > 0.0 {
        // Tracking closes as it resolves.
        let track = (s.sub.cap as f32 * (0.62 - 0.34 * s_in)) as i32;
        s.sub.draw_centered(
            c,
            "AI-NATIVE OPERATING SYSTEM",
            (c.w / 2) as i32,
            (c.h as f32 * layout::SUB_Y) as i32,
            track,
            theme::FOG,
            s_in * 0.95,
        );
    }

    // --- instrument column --------------------------------------------------
    let col = (c.w as f32 * layout::COLUMN) as i32;
    let left = (c.w / 2) as i32 - col;
    let right = (c.w / 2) as i32 + col;

    for (i, ((label, start), status)) in LOG.iter().zip(s.status).enumerate() {
        let a = smoothstep(*start, *start + 0.45, t);
        if a <= 0.0 {
            continue;
        }
        let y = (c.h as f32 * (layout::LOG_Y + i as f32 * layout::LOG_STEP)) as i32;
        s.small.draw(c, label, left, y, 1, theme::FOG, a * 0.95);
        // The status cools from bright to settled over the half-second after
        // it lands, so the eye is drawn to whichever line just changed.
        let heat = 1.0 - smoothstep(*start + 0.15, *start + 0.90, t);
        s.small.draw_right(
            c,
            status,
            right,
            y,
            1,
            theme::mix(theme::ICE, theme::SIGNAL, heat),
            a,
        );
    }

    // A hairline that fills as the sequence completes, rather than a bar.
    let p = smoothstep(5.40, 8.60, t);
    if p > 0.0 {
        let y = (c.h as f32 * layout::RULE_Y) as i32;
        c.rect(left, y, (right - left) as i32, 1, theme::STEEL, 0.55);
        c.rect(left, y, ((right - left) as f32 * p) as i32, 1, theme::ICE, 0.95);
    }

    // --- welcome ------------------------------------------------------------
    let hello = smoothstep(8.70, 9.60, t);
    if hello > 0.0 {
        s.sub.draw_centered(
            c,
            "SPEAK YOUR INTENT",
            (c.w / 2) as i32,
            (c.h as f32 * (layout::RULE_Y + 0.024)) as i32,
            (s.sub.cap as f32 * 0.30) as i32,
            theme::ICE,
            hello,
        );
    }

    // Build stamps, held quiet in the corners.
    let stamp = smoothstep(1.00, 2.00, t) * 0.75;
    if stamp > 0.0 {
        let m = (c.w as f32 * 0.035) as i32;
        let y = (c.h as f32 * 0.955) as i32;
        s.small.draw(c, "VOS 0.1.0", m, y, 1, theme::STEEL, stamp);
        s.small
            .draw_right(c, "PHASE 1 / BOOT", c.w as i32 - m, y, 1, theme::STEEL, stamp);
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
