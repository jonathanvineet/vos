//! What shows while the system starts: the desktop's own ground, coming up out of
//! the dark, and a thin bar that follows what has really been done. The desktop
//! then appears on top of the same picture, so nothing jumps.
//!
//! It runs on its own thread, so that it keeps moving while the rest is checked.

use crate::canvas::{self, Canvas, Shared, View, MAX_H, MAX_W};
use crate::limine::Framebuffer;
use crate::paint::{rect, Painter, Rect};
use crate::sync::Lock;
use crate::{art, log, sched, sprite, theme, time};
use alloc::string::String;
use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use vos_abi::ui::*;

/// Four ticks of the clock, so that every frame lasts equally long.
pub const FRAME_US: u64 = 16_000;
const RISE_US: u64 = 900_000;
/// Points of light that come together as the emblem.
const SPARKS: usize = 420;
/// How long a line about something that failed stays.
const TROUBLE_US: u64 = 4_000_000;

static SCREEN: Shared<Option<(Framebuffer, Canvas, View)>> = Shared(UnsafeCell::new(None));
/// How much has been done, of 256.
static DONE: AtomicU32 = AtomicU32::new(0);
static OVER: AtomicBool = AtomicBool::new(false);
static TROUBLE: Lock<Option<String>> = Lock::new(None);

/// Draw the ground, and begin. Call once.
pub fn begin(fb: &Framebuffer, c: &Canvas, view: &View) {
    let from = time::micros();
    art::ground(c);
    log!("display: ground drawn in {} us", time::micros() - from);
    unsafe { *SCREEN.0.get() = Some((*fb, *c, *view)) };
    sched::spawn(sched::HIGH, play, 0);
}

pub fn progress(done: u32) {
    DONE.store(done, Relaxed);
}

/// Everything has been done, apart from what `trouble` says.
pub fn finish(trouble: Option<String>) {
    *TROUBLE.lock() = trouble;
    DONE.store(256, Relaxed);
}

pub fn over() -> bool {
    OVER.load(Relaxed)
}

/// `1 - (1 - t)^3`, for `gone` of `time`, of 256.
pub fn ease(gone: u64, time: u64) -> u32 {
    let left = 256 - (gone.min(time) * 256 / time) as u32;
    256 - (left * left / 256 * left / 256)
}

/// Sleep until the next frame is due, and say how long this one took.
pub fn next_frame(due: &mut u64) -> u64 {
    let now = time::micros();
    let took = now - (*due).min(now);
    *due = (*due + FRAME_US).max(now);
    sched::sleep_us(*due - now);
    took
}

fn bar(c: &Canvas) -> Rect {
    let y = c.h * art::EMBLEM_Y / 80 + sprite::emblem().h / 2 + 72;
    rect(c.w as i32 / 2 - 90, y as i32, 180, 4)
}

/// Where a point begins and where it ends, in 1/16 of a pixel.
#[derive(Clone, Copy, Default)]
struct Spark {
    from: (i32, i32),
    to: (i32, i32),
}

const NONE: u16 = u16::MAX;

/// Points from all round that end up along the emblem.
fn sparks(c: &Canvas) -> [Spark; SPARKS] {
    let e = sprite::emblem();
    let (left, top) = art::emblem_at(c);
    let mut seed = 0x9e37_79b9u32;
    let mut random = |below: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        (seed >> 4) as usize % below
    };
    let middle = (c.w as i32 / 2, (c.h * art::EMBLEM_Y / 80) as i32);
    let mut all = [Spark::default(); SPARKS];
    for s in all.iter_mut() {
        for _ in 0..64 {
            let (x, y) = (random(e.w), random(e.h));
            // Mostly where the metal catches the light.
            if e.alpha[y * e.w + x] == 255 && e.grey[y * e.w + x] as usize > random(90) {
                s.to = (left as i32 + x as i32, top as i32 + y as i32);
                break;
            }
        }
        if s.to == (0, 0) {
            s.to = middle;
        }
        let far = 2 + random(3) as i32;
        let part = |to: i32, middle: i32, off: i32| (middle + (to - middle) * far + off) * 16;
        s.from = (part(s.to.0, middle.0, random(240) as i32 - 120), part(s.to.1, middle.1, random(240) as i32 - 120));
        s.to = (s.to.0 * 16, s.to.1 * 16);
    }
    all
}

extern "C" fn play(_: usize) {
    let Some((fb, c, view)) = (unsafe { &*SCREEN.0.get() }) else { return };
    let rows = |y: usize| y * c.w..(y + 1) * c.w;
    let put = |r: Rect| {
        for y in r.y as usize..r.bottom() as usize {
            let row = &canvas::back()[rows(y)][r.x as usize..r.right() as usize];
            canvas::put(fb, view.ox + r.x as usize, view.oy + y, row);
        }
    };

    let sparks = sparks(c);
    let since = time::micros();
    let (mut due, mut frames, mut slowest) = (since, 0u64, 0);
    let (mut first, mut next) = ([NONE; MAX_H], [NONE; SPARKS]);
    let mut line = [theme::BLACK; MAX_W];
    let line = &mut line[..c.w];
    loop {
        theme::step();
        let gone = time::micros() - since;
        // The points arrive first, and the metal comes up where they are.
        let a = ease(gone.saturating_sub(RISE_US / 4), RISE_US * 3 / 4);
        let near = ease(gone, RISE_US * 3 / 4) as i32;
        let lit = (gone * 1024 / RISE_US).min(200).min(1024 - (gone * 1024 / RISE_US).min(1024)) as u32 * 230 / 200;
        // The rows each point is on, so that no row looks at all of them.
        first.fill(NONE);
        for (i, s) in sparks.iter().enumerate() {
            let y = s.from.1 + (s.to.1 - s.from.1) * near / 256;
            next[i] = NONE;
            if (0..c.h as i32).contains(&(y >> 4)) {
                next[i] = core::mem::replace(&mut first[(y >> 4) as usize], i as u16);
            }
        }
        for y in 0..c.h {
            canvas::dim_row(line, &canvas::bg()[rows(y)], a);
            let mut i = first[y];
            while i != NONE {
                let s = &sparks[i as usize];
                let x = s.from.0 + (s.to.0 - s.from.0) * near / 256;
                // Shared by the two pixels it lies across.
                let (at, part) = (x >> 4, (x & 15) as u32);
                for (at, part) in [(at, 16 - part), (at + 1, part)] {
                    if let Some(p) = line.get_mut(at as usize) {
                        canvas::blend(p, theme::GLOW, lit * part / 16);
                    }
                }
                i = next[i as usize];
            }
            canvas::put(fb, view.ox, view.oy + y, line);
        }
        frames += 1;
        let took = next_frame(&mut due);
        slowest = slowest.max(took);
        if gone >= RISE_US && !theme::moving() {
            break;
        }
    }
    let took = time::micros() - since;
    log!("splash: {} frames in {} ms, slowest {} us", frames, took / 1000, slowest);
    canvas::back()[..c.w * c.h].copy_from_slice(&canvas::bg()[..c.w * c.h]);

    let r = bar(c);
    let p = Painter::new(c.w as i32, r);
    let (mut shown, mut drawn) = (0, u32::MAX);
    // In 1/256ths of a step, so that it moves evenly.
    while shown < 256 * 256 {
        let goal = DONE.load(Relaxed) * 256;
        shown = (shown + goal.saturating_sub(shown) / 8 + 96).min(goal);
        if shown / 64 != drawn {
            drawn = shown / 64;
            p.ground();
            p.glass(r, 2, SIGNAL, 40);
            p.round(rect(r.x, r.y, (r.w * shown as i32 / 65536).max(4), r.h), 2, ACCENT);
            put(r);
        }
        if theme::step() {
            put(rect(0, 0, c.w as i32, c.h as i32));
        }
        next_frame(&mut due);
    }
    if let Some(t) = TROUBLE.lock().take() {
        let line = rect(0, r.y + 24, c.w as i32, 24);
        Painter::new(c.w as i32, line).label(BODY, t.as_bytes(), line, CENTRE, ICE);
        put(line);
        sched::sleep_us(TROUBLE_US);
    }
    OVER.store(true, Relaxed);
}
