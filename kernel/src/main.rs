//! VOS — an AI-native operating system. See VISION.md.
//!
//! Phase 1, step 0: bring up the framebuffer the bootloader handed us and play
//! the Gotham boot sequence. There is no scheduler, no filesystem and no AI
//! yet — when the sequence finishes the machine idles on the welcome frame.

#![no_std]
#![no_main]

mod art;
mod canvas;
mod font;
mod limine;
mod mathx;
mod raster;
mod theme;
mod time;

use canvas::{Canvas, View};
use mathx::{pulse, smoothstep};
use theme::Rgb;

/// Layout constants, all as fractions of the composition.
mod layout {
    pub const EMBLEM_W: f32 = 0.44; // of width
    pub const EMBLEM_CY: f32 = 0.325; // of height
    pub const WORD_TOP: f32 = 0.545;
    pub const WORD_H: f32 = 0.105;
    pub const SUBTITLE_Y: f32 = 0.688;
    pub const LOG_TOP: f32 = 0.728;
    pub const LOG_STEP: f32 = 0.0285;
    pub const BAR_Y: f32 = 0.884;
}

/// The boot log: text, and the time each line starts typing.
const LOG: [(&str, f32); 5] = [
    ("GOTHAM CORE .............. ONLINE", 6.40),
    ("MEMORY MAP ............... MAPPED", 7.05),
    ("CAPABILITY MANAGER ....... READY", 7.70),
    ("CONTEXT ENGINE ........... STANDBY", 8.35),
    ("INTENT INTERFACE ......... ARMED", 9.00),
];

const TYPE_RATE: f32 = 0.018; // seconds per character

#[no_mangle]
pub extern "C" fn kmain() -> ! {
    // No IDT exists, so nothing may interrupt us.
    unsafe { core::arch::asm!("cli", options(nomem, nostack)) };

    let fb = match limine::FRAMEBUFFER.first() {
        Some(fb) => fb,
        None => halt(),
    };
    if fb.bpp != 32 {
        halt(); // 32bpp only for now
    }

    time::init();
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
    let emblem_w = (c.w as f32 * layout::EMBLEM_W) as usize & !1;
    let emblem = art::bake_emblem(emblem_w);
    let ecx = c.w as f32 * 0.5;
    let ecy = c.h as f32 * layout::EMBLEM_CY;

    let lh = (c.h as f32 * layout::WORD_H) as usize;
    let lw = (lh as f32 * 0.76) as usize;
    let word = art::bake_wordmark(lw, lh);
    let gap = (lw as f32 * 0.34) as i32;
    let word_total = 3 * lw as i32 + 2 * gap;
    let word_x0 = (c.w as i32 - word_total) / 2;
    let word_y = (c.h as f32 * layout::WORD_TOP) as i32;

    art::bake_background(&c);
    art::bake_glow(&c, ecx, ecy);

    // --- the sequence -------------------------------------------------------
    let t0 = time::now();
    loop {
        let t = time::now() - t0;
        render(&c, t, &emblem, ecx, ecy, &word, word_x0, word_y, lw, gap, lh);
        c.present(fb, &view);
    }
}

#[allow(clippy::too_many_arguments)]
fn render(
    c: &Canvas,
    t: f32,
    emblem: &raster::Mask,
    ecx: f32,
    ecy: f32,
    word: &art::Wordmark,
    word_x0: i32,
    word_y: i32,
    lw: usize,
    gap: i32,
    lh: usize,
) {
    // Everything below the emblem — sky, city, searchlight — is one pass.
    let bg_in = smoothstep(0.55, 2.10, t);

    // The searchlight igniting: a couple of stutters before it holds.
    let mut beam = smoothstep(1.90, 3.30, t) * 0.9;
    beam *= 1.0 - 0.55 * pulse(2.18, 2.30, t);
    beam *= 1.0 - 0.40 * pulse(2.62, 2.72, t);
    // Slow breathing once the sequence has settled.
    if t > 10.5 {
        let phase = ((t - 10.5) * 0.55) % 2.0;
        let b = if phase < 1.0 { phase } else { 2.0 - phase };
        beam *= 0.90 + 0.10 * b;
    }
    art::compose_base(c, beam, bg_in);

    // Corner brackets — the frame around the whole composition.
    brackets(c, smoothstep(0.9, 1.9, t));

    // Distant lightning over the rooftops.
    let flash = pulse(1.02, 1.14, t) * 0.55 + pulse(1.26, 1.33, t) * 0.30 + pulse(2.00, 2.16, t) * 0.7;
    if flash > 0.0 {
        c.flash(theme::mix(theme::BEAM, theme::SIGNAL, 0.6), flash * 0.5);
    }

    // A soft scrim under the instrument block. The searchlight is bright
    // enough here to swallow small text, so the panel darkens back toward the
    // night before anything is written on it.
    scrim(
        c,
        (c.h as f32 * (layout::SUBTITLE_Y - 0.028)) as i32,
        (c.h as f32 * (layout::BAR_Y + 0.075)) as i32,
        smoothstep(5.15, 6.10, t) * 0.66,
    );

    // --- emblem -------------------------------------------------------------
    let ex = (ecx - emblem.w as f32 * 0.5) as i32;
    let ey = (ecy - emblem.h as f32 * 0.5) as i32;
    let e_in = smoothstep(2.40, 4.00, t);
    if e_in > 0.0 {
        // Reveal wipes outward from the centre line as it fades in.
        let reach = smoothstep(2.40, 4.10, t);
        let sweep = smoothstep(4.05, 5.10, t); // highlight band position
        // ...and must fade out, or the band parks on the right wing forever.
        let sweep_amt = 1.0 - smoothstep(4.85, 5.35, t);

        // Cold rim of light escaping around the top edge, drawn behind.
        let rim = smoothstep(2.6, 4.4, t) * (0.55 + 0.45 * pulse(10.2, 12.0, t));
        c.mask(emblem, ex, ey - 3, theme::BEAM, rim * e_in * 0.55);

        // The emblem itself is a silhouette: it sits *in front of* the signal,
        // so it stays near-black except where the sweep catches an edge.
        c.mask_shaded(emblem, ex, ey, e_in, |u, _v| {
            let from_centre = mathx::fabs(u - 0.5) * 2.0;
            if from_centre > reach {
                return theme::VOID;
            }
            let band = 1.0 - (mathx::fabs(u - sweep) * 4.2).min(1.0);
            let base = theme::mix(theme::VOID, theme::STEEL, 0.30 - 0.12 * from_centre);
            theme::mix(base, theme::SIGNAL, band * band * 0.85 * sweep_amt)
        });
    }

    // --- wordmark -----------------------------------------------------------
    for (i, m) in word.letters.iter().enumerate() {
        let start = 4.60 + i as f32 * 0.28;
        let a = smoothstep(start, start + 0.55, t);
        if a <= 0.0 {
            continue;
        }
        let x = word_x0 + i as i32 * (lw as i32 + gap);
        // Each letter drops the last few pixels into place.
        let rise = (1.0 - smoothstep(start, start + 0.55, t)) * (lh as f32 * 0.22);
        let y = word_y + rise as i32;
        let bloom = pulse(start, start + 0.7, t);
        c.mask(m, x, y, theme::mix(theme::SIGNAL, theme::ICE, 0.15 * (1.0 - bloom)), a);
        if bloom > 0.0 {
            c.mask(m, x, y, theme::BEAM, bloom * 0.5);
        }
    }

    // --- subtitle -----------------------------------------------------------
    let sub = smoothstep(5.60, 6.50, t);
    if sub > 0.0 {
        // Tracking tightens as it resolves.
        let track = (10.0 - 6.0 * sub) as usize;
        let scale = (c.h / 320).max(2);
        font::draw_centered(
            c,
            "AI-NATIVE OPERATING SYSTEM",
            (c.w / 2) as i32,
            (c.h as f32 * layout::SUBTITLE_Y) as i32,
            scale,
            track,
            theme::mix(theme::ICE, theme::SIGNAL, 0.35),
            sub * 0.95,
        );
    }

    // --- boot log -----------------------------------------------------------
    let log_scale = (c.h / 400).max(1);
    let log_x = (c.w / 2) as i32 - font::width(LOG[3].0, log_scale, 2) as i32 / 2;
    for (i, (line, start)) in LOG.iter().enumerate() {
        if t < *start {
            continue;
        }
        let shown = (((t - start) / TYPE_RATE) as usize).min(line.len());
        let y = (c.h as f32 * (layout::LOG_TOP + i as f32 * layout::LOG_STEP)) as i32;
        let text = &line[..shown];
        // Completed lines cool down from bright to fog.
        let done = shown == line.len();
        let col = if done {
            theme::mix(theme::SIGNAL, theme::FOG, smoothstep(*start + 0.6, *start + 1.4, t))
        } else {
            theme::ICE
        };
        font::draw(c, text, log_x, y, log_scale, 2, col, 0.95);
        if !done {
            // Blinking cursor at the typing head.
            font::draw(
                c,
                "_",
                log_x + font::width(text, log_scale, 2) as i32 + 2,
                y,
                log_scale,
                2,
                theme::SIGNAL,
                1.0,
            );
        }
    }

    // --- progress bar -------------------------------------------------------
    let p = smoothstep(6.30, 9.90, t);
    if p > 0.0 {
        bar(c, p, (c.h as f32 * layout::BAR_Y) as i32);
    }

    // --- welcome ------------------------------------------------------------
    let w_in = smoothstep(10.10, 11.00, t);
    if w_in > 0.0 {
        let scale = (c.h / 320).max(2);
        font::draw_centered(
            c,
            "SPEAK YOUR INTENT",
            (c.w / 2) as i32,
            (c.h as f32 * (layout::BAR_Y + 0.042)) as i32,
            scale,
            5,
            theme::mix(theme::ICE, theme::SIGNAL, pulse(10.1, 12.5, t)),
            w_in,
        );
    }

    // Persistent build stamp, bottom left.
    let s = (c.h / 400).max(1);
    font::draw(
        c,
        "VOS 0.1.0",
        (c.w as f32 * 0.035) as i32,
        (c.h as f32 * 0.955) as i32,
        s,
        2,
        theme::mix(theme::STEEL, theme::FOG, 0.5),
        smoothstep(1.2, 2.2, t),
    );
    let stamp = "PHASE 1 / BOOT";
    font::draw(
        c,
        stamp,
        c.w as i32 - (c.w as f32 * 0.035) as i32 - font::width(stamp, s, 2) as i32,
        (c.h as f32 * 0.955) as i32,
        s,
        2,
        theme::mix(theme::STEEL, theme::FOG, 0.5),
        smoothstep(1.2, 2.2, t),
    );
}

/// A vertical dark gradient band, fading in at both edges so it never shows a
/// hard seam against the sky.
fn scrim(c: &Canvas, y0: i32, y1: i32, a: f32) {
    if a <= 0.0 {
        return;
    }
    let h = (y1 - y0).max(1) as f32;
    let feather = h * 0.28;
    for y in y0..y1 {
        // Smoothstep, not a linear ramp: a linear feather leaves a visible
        // kink in the sky where it saturates.
        let d = (y - y0) as f32;
        let e = (d / feather).min(((y1 - y) as f32) / feather).clamp(0.0, 1.0);
        let edge = e * e * (3.0 - 2.0 * e);
        c.rect(0, y, c.w as i32, 1, theme::VOID, a * edge);
    }
}

/// Thin art-deco corner brackets framing the composition.
fn brackets(c: &Canvas, a: f32) {
    if a <= 0.0 {
        return;
    }
    let m = (c.w as f32 * 0.028) as i32; // margin
    let l = (c.w as f32 * 0.045) as i32; // arm length
    let col: Rgb = theme::STEEL;
    let (w, h) = (c.w as i32, c.h as i32);
    for &(cx, cy, sx, sy) in &[
        (m, m, 1i32, 1i32),
        (w - m, m, -1, 1),
        (m, h - m, 1, -1),
        (w - m, h - m, -1, -1),
    ] {
        for i in 0..l {
            let fade = 1.0 - i as f32 / l as f32;
            c.blend(cx + sx * i, cy, col, a * fade);
            c.blend(cx, cy + sy * i, col, a * fade);
        }
    }
}

/// The progress bar: hairline frame, filling body, bright head.
fn bar(c: &Canvas, p: f32, y: i32) {
    let w = (c.w as f32 * 0.34) as i32;
    let x = (c.w as i32 - w) / 2;
    let h = ((c.h / 260).max(2)) as i32;

    // Rail
    c.rect(x, y, w, h, theme::STEEL, 0.35);
    // Fill, warming from steel to ice along its length
    let fw = (w as f32 * p) as i32;
    for i in 0..fw {
        let u = i as f32 / w as f32;
        c.rect(x + i, y, 1, h, theme::mix(theme::EMBER, theme::ICE, u), 0.95);
    }
    // Leading head
    if p < 1.0 && fw > 0 {
        c.rect(x + fw - 1, y - 1, 2, h + 2, theme::SIGNAL, 0.9);
    }
    // End ticks
    c.rect(x - 3, y - 2, 1, h + 4, theme::STEEL, 0.7);
    c.rect(x + w + 2, y - 2, 1, h + 4, theme::STEEL, 0.7);
}

fn halt() -> ! {
    loop {
        unsafe { core::arch::asm!("hlt", options(nomem, nostack)) };
    }
}

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo) -> ! {
    halt()
}
