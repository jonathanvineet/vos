//! Every sprite, mark, pointer and text style over the desktop's ground, for
//! checking how they look. Only in builds with the `gallery` feature.
//!
//! Each page stays for a few seconds after `gallery: page N` is logged.

use crate::canvas::{back, bg, Canvas, View};
use crate::font::Face;
use crate::limine::Framebuffer;
use crate::marks::{self, Cursor, Mark};
use crate::models::MODELS;
use crate::sprite::{self, Icon, Sprite, TURN};
use crate::{art, log, mem, raster, sched, theme, time};

/// Label, body, input, head and figure, as in docs/UI.md.
pub type Faces = [Face; 5];

pub fn run(c: &Canvas, fb: &Framebuffer, view: &View, text: &Faces) {
    let begin = time::micros();
    art::ground(c);
    log!("gallery: ground in {} us", time::micros() - begin);

    let pages: [fn(&Canvas, &Faces); 5] = [plain, icons, small, turns, words];
    loop {
        for (i, page) in pages.iter().enumerate() {
            back()[..c.w * c.h].copy_from_slice(&bg()[..c.w * c.h]);
            page(c, text);
            c.present(fb, view);
            let (used, mapped) = mem::heap::stats();
            let (arena, all) = raster::arena();
            log!("gallery: heap {} KB of {} KB, arena {} of {}", used / 1024, mapped / 1024, arena, all);
            log!("gallery: page {}", i + 1);
            sched::sleep_ms(3000);
        }
    }
}

fn title(icon: Icon) -> &'static str {
    MODELS[icon as usize].title
}

fn place(c: &Canvas, s: &Sprite, x: i32, y: i32) {
    for (i, (&g, &a)) in s.grey.iter().zip(&s.alpha).enumerate() {
        let (px, py) = ((i % s.w) as i32, (i / s.w) as i32);
        c.blend8(x + px, y + py, theme::rgb(g as u32, g as u32, g as u32), sprite::level(a));
    }
}

fn plain(_: &Canvas, _: &Faces) {}

/// Every model at the two largest sizes.
fn icons(c: &Canvas, text: &Faces) {
    for (i, icon) in Icon::ALL.into_iter().enumerate() {
        let (x, y) = (40 + (i as i32 % 5) * 244, 40 + (i as i32 / 5) * 380);
        c.rect(x, y, 224, 340, theme::COAL, 1.0);
        place(c, &sprite::get(icon, 160), x + 32, y + 16);
        place(c, &sprite::get(icon, 96), x + 64, y + 190);
        text[1].draw_centered(c, title(icon), x + 112, y + 308, 1, theme::ICE, 1.0);
    }
}

/// The small sizes, marks, pointers and colours.
fn small(c: &Canvas, _: &Faces) {
    let mut y = 30;
    for size in [64, 48, 36] {
        for (i, icon) in Icon::ALL.into_iter().enumerate() {
            let (x, s) = (40 + i as i32 * 84, size as i32 + 8);
            c.rect(x, y, s, s, theme::COAL, 1.0);
            place(c, &sprite::get(icon, size), x + 4, y + 4);
        }
        y += size as i32 + 20;
    }
    c.rect(0, y, 1280, 28, theme::VOID, 1.0);
    place(c, &sprite::get(Icon::Emblem, 24), 13, y + 2);
    y += 50;

    const ALL: [Mark; 12] = [
        Mark::Minimise, Mark::Maximise, Mark::Restore, Mark::Close, Mark::Diamond, Mark::DiamondHollow,
        Mark::DiamondCrossed, Mark::Circle, Mark::CircleHalf, Mark::Tick, Mark::Dash, Mark::Cross,
    ];
    for (row, (ground, ink)) in [(theme::SLATE, theme::ICE), (theme::IRON, theme::SIGNAL), (theme::ICE, theme::VOID)]
        .into_iter()
        .enumerate()
    {
        for (i, mark) in ALL.into_iter().enumerate() {
            let (x, y) = (40 + i as i32 * 44, y + row as i32 * 36);
            c.rect(x, y, 28, 28, ground, 1.0);
            let m = marks::get(mark);
            c.mask(&m, x + 14 - m.w as i32 / 2, y + 14 - m.h as i32 / 2, ink, 1.0);
        }
    }
    y += 130;

    const POINTERS: [Cursor; 7] = [
        Cursor::Arrow, Cursor::Beam, Cursor::SizeWide, Cursor::SizeTall, Cursor::SizeFalling, Cursor::SizeRising,
        Cursor::Busy,
    ];
    for (row, ground) in [theme::VOID, theme::FOG, theme::SIGNAL].into_iter().enumerate() {
        let y = y + row as i32 * 48;
        c.rect(40, y, 560, 40, ground, 1.0);
        for (i, p) in POINTERS.into_iter().enumerate() {
            let (fill, outline, hot) = marks::cursor(p);
            let (x, y) = (70 + i as i32 * 78 - hot.0, y + 20 - hot.1);
            c.mask(&outline, x, y, theme::VOID, 1.0);
            c.mask(&fill, x, y, theme::SIGNAL, 1.0);
        }
    }

    for (i, grey) in [
        theme::VOID, theme::COAL, theme::SLATE, theme::IRON, theme::STEEL, theme::FOG, theme::ICE, theme::SIGNAL,
    ]
    .into_iter()
    .enumerate()
    {
        c.rect(700 + i as i32 * 64, y, 64, 136, grey, 1.0);
    }
}

/// A whole launcher turn of each model at a third of the frames, and one in full.
fn turns(c: &Canvas, _: &Faces) {
    for icon in Icon::ALL {
        let begin = time::micros();
        let first = sprite::bake(icon, 96, Some(0));
        let once = time::micros() - begin;
        let begin = time::micros();
        for frame in 1..TURN {
            sprite::bake(icon, 96, Some(frame));
        }
        let each = (time::micros() - begin) / (TURN as u64 - 1);
        log!("gallery: turning {}: first {} us, then {} us each", title(icon), once, each);
        let i = icon as i32;
        place(c, &first, i * 128 + 16, 8);
        for k in 1..6 {
            place(c, &sprite::bake(icon, 96, Some(k * 4)), i * 128 + 16, 8 + k as i32 * 98);
        }
    }
    for frame in 0..12 {
        place(c, &sprite::bake(Icon::Cowl, 96, Some(frame * 2)), 16 + frame as i32 * 104, 640);
    }
}

fn words(c: &Canvas, text: &Faces) {
    c.rect(40, 40, 1200, 720, theme::COAL, 1.0);
    let mut y = 64;
    for (face, (track, name)) in text.iter().zip([(1, "Label"), (1, "Body"), (1, "Input"), (1, "Head"), (2, "Figure")]) {
        for (line, grey) in [
            (name, theme::FOG),
            ("Find notes older than 30 days, then delete 3 files.", theme::ICE),
            ("ABCDEFGHIJKLMNOPQRSTUVWXYZ abcdefghijklmnopqrstuvwxyz", theme::SIGNAL),
            ("0123456789 Il1| O0 !\"#$%&'()*+,-./:;<=>?@[\\]^_`{}~", theme::ICE),
        ] {
            face.draw(c, line, 64, y, track, grey, 1.0);
            y += face.line as i32;
        }
        y += 22;
    }
}
