//! Small shapes: window controls, step marks, the intent bar's light, round
//! corners, and the mouse pointers. See docs/UI.md.
//!
//! Each is described by a test for whether a point is inside it, sampled 8 x 8
//! times per pixel. Coordinates are in sixteenths of a pixel; `px` converts to
//! them. Masks have odd sizes, so each has a middle pixel to centre it by.

use crate::canvas::Shared;
use crate::raster::{self, Mask};
use core::cell::UnsafeCell;

type P = (i32, i32);

const UNIT: i32 = 16;
const SAMPLES: i32 = 8;

const fn px(v: f32) -> i32 {
    (v * UNIT as f32) as i32
}

const fn at(x: f32, y: f32) -> P {
    (px(x), px(y))
}

fn shape(w: usize, h: usize, inside: impl Fn(P) -> bool) -> Mask {
    let m = raster::blank(w, h);
    let step = UNIT / SAMPLES;
    for (i, out) in m.data().iter_mut().enumerate() {
        let (x, y) = ((i % w) as i32 * UNIT, (i / w) as i32 * UNIT);
        let mut n = 0;
        for s in 0..SAMPLES * SAMPLES {
            let p = (x + s % SAMPLES * step + step / 2, y + s / SAMPLES * step + step / 2);
            n += inside(p) as i32;
        }
        *out = (n * 255 / (SAMPLES * SAMPLES)) as u8;
    }
    m
}

/// Within `r` of the segment from `a` to `b`.
fn near(p: P, a: P, b: P, r: i32) -> bool {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let (qx, qy) = (p.0 - a.0, p.1 - a.1);
    let len2 = dx * dx + dy * dy;
    let along = qx * dx + qy * dy;
    if along <= 0 {
        disc(p, a, r)
    } else if along >= len2 {
        disc(p, b, r)
    } else {
        let across = (qx * dy - qy * dx) as i64;
        across * across <= r as i64 * r as i64 * len2 as i64
    }
}

/// Within `r` of a line through `points`.
fn line(p: P, points: &[P], r: i32) -> bool {
    points.windows(2).any(|s| near(p, s[0], s[1], r))
}

fn disc(p: P, c: P, r: i32) -> bool {
    let (dx, dy) = (p.0 - c.0, p.1 - c.1);
    dx * dx + dy * dy <= r * r
}

/// Inside the box from `a` to `b`.
fn boxed(p: P, a: P, b: P) -> bool {
    p.0 >= a.0 && p.0 < b.0 && p.1 >= a.1 && p.1 < b.1
}

/// Inside a diamond that reaches `r` from its centre.
fn diamond(p: P, c: P, r: i32) -> bool {
    (p.0 - c.0).abs() + (p.1 - c.1).abs() <= r
}

/// Inside a closed outline.
fn within(p: P, points: &[P]) -> bool {
    let mut odd = false;
    for (i, &a) in points.iter().enumerate() {
        let b = points[(i + 1) % points.len()];
        if (a.1 <= p.1) != (b.1 <= p.1) {
            // Compare p.0 with where the edge crosses, without dividing.
            let side = (p.0 - a.0) * (b.1 - a.1) - (b.0 - a.0) * (p.1 - a.1);
            odd ^= (side < 0) == (b.1 > a.1);
        }
    }
    odd
}

// ---------------------------------------------------------------------------
// Marks
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mark {
    // Window controls, 9 px.
    Minimise,
    Maximise,
    Restore,
    Close,
    // The intent bar's states, 14 px. The solid one also marks a step that
    // needs approval.
    Dot,
    DotHollow,
    DotCrossed,
    // Steps of a plan, 10 px. The tick also fits a 14 px checkbox.
    Circle,
    CircleHalf,
    Tick,
    Dash,
    Cross,
}

const MARKS: [Mark; 12] = [
    Mark::Minimise,
    Mark::Maximise,
    Mark::Restore,
    Mark::Close,
    Mark::Dot,
    Mark::DotHollow,
    Mark::DotCrossed,
    Mark::Circle,
    Mark::CircleHalf,
    Mark::Tick,
    Mark::Dash,
    Mark::Cross,
];

fn bake_mark(mark: Mark) -> Mask {
    let big = at(8.5, 8.5);
    let mid = at(6.5, 6.5);
    let ring = |p| disc(p, big, px(5.5)) && !disc(p, big, px(4.0));
    match mark {
        // Drawn dark on the 12 px discs of a title bar.
        Mark::Minimise => shape(11, 11, |p| near(p, at(2.8, 5.5), at(8.2, 5.5), px(0.75))),
        Mark::Maximise => shape(11, 11, |p| {
            near(p, at(2.8, 5.5), at(8.2, 5.5), px(0.75)) || near(p, at(5.5, 2.8), at(5.5, 8.2), px(0.75))
        }),
        Mark::Restore => shape(11, 11, |p| {
            line(p, &[at(2.6, 6.2), at(4.8, 6.2), at(4.8, 8.4)], px(0.7))
                || line(p, &[at(6.2, 2.6), at(6.2, 4.8), at(8.4, 4.8)], px(0.7))
        }),
        Mark::Close => shape(11, 11, |p| {
            near(p, at(3.4, 3.4), at(7.6, 7.6), px(0.75)) || near(p, at(7.6, 3.4), at(3.4, 7.6), px(0.75))
        }),
        Mark::Dot => shape(17, 17, |p| disc(p, big, px(5.0))),
        Mark::DotHollow => shape(17, 17, ring),
        Mark::DotCrossed => shape(17, 17, |p| ring(p) || near(p, at(3.0, 14.0), at(14.0, 3.0), px(0.75))),
        Mark::Circle => shape(13, 13, |p| disc(p, mid, px(5.0)) && !disc(p, mid, px(3.6))),
        Mark::CircleHalf => shape(13, 13, |p| {
            disc(p, mid, px(5.0)) && (p.0 < mid.0 || !disc(p, mid, px(3.6)))
        }),
        Mark::Tick => shape(13, 13, |p| line(p, &[at(2.4, 6.9), at(5.2, 9.7), at(10.6, 3.4)], px(0.85))),
        Mark::Dash => shape(13, 13, |p| boxed(p, at(2.0, 6.0), at(11.0, 7.5))),
        Mark::Cross => shape(13, 13, |p| {
            near(p, at(2.5, 2.5), at(10.5, 10.5), px(0.95))
                || near(p, at(10.5, 2.5), at(2.5, 10.5), px(0.95))
        }),
    }
}

// ---------------------------------------------------------------------------
// Pointers
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Cursor {
    Arrow,
    Beam,
    SizeWide,
    SizeTall,
    /// Along the diagonal from the top left to the bottom right.
    SizeFalling,
    SizeRising,
    Busy,
}

const CURSORS: [Cursor; 7] = [
    Cursor::Arrow,
    Cursor::Beam,
    Cursor::SizeWide,
    Cursor::SizeTall,
    Cursor::SizeFalling,
    Cursor::SizeRising,
    Cursor::Busy,
];

type Baked = (Mask, Mask, (i32, i32));

/// Bake a pointer from a test for being within some distance of its fill.
fn pointer(w: usize, h: usize, hot: (i32, i32), inside: impl Fn(P, i32) -> bool) -> Baked {
    (shape(w, h, |p| inside(p, 0)), shape(w, h, |p| inside(p, UNIT)), hot)
}

/// In a filled outline, or within `grow` of it.
fn grown(p: P, points: &[P], grow: i32) -> bool {
    within(p, points)
        || (grow > 0 && (line(p, points, grow) || near(p, points[points.len() - 1], points[0], grow)))
}

/// The arrow, one pixel in from the corner.
const ARROW: [P; 7] = [
    at(1.0, 1.0),
    at(1.0, 16.2),
    at(4.7, 12.7),
    at(7.2, 18.4),
    at(9.5, 17.4),
    at(7.0, 11.8),
    at(12.0, 11.8),
];

/// A double arrow, 17 long, given the distance `along` its axis and `across` it.
fn double_arrow(along: i32, across: i32, grow: i32) -> bool {
    let p = (along.abs(), across.abs());
    let head = [at(4.0, 0.0), at(4.0, 4.5), at(8.5, 0.0)];
    let shaft = p.0 <= px(4.0) && p.1 <= px(0.9) + grow;
    // The first edge lies along the axis and is not a real one.
    shaft || within(p, &head) || (grow > 0 && line(p, &head, grow))
}

fn bake_cursor(cursor: Cursor) -> Baked {
    // Distances from the middle of a 19 px mask, and the same turned by 45
    // degrees; 181/256 is the square root of a half.
    let from = |p: P| (p.0 - px(9.5), p.1 - px(9.5));
    let turned = |p: P| {
        let (x, y) = from(p);
        ((x + y) * 181 / 256, (y - x) * 181 / 256)
    };
    match cursor {
        Cursor::Arrow => pointer(15, 21, (1, 1), |p, g| grown(p, &ARROW, g)),
        Cursor::Beam => pointer(9, 19, (4, 9), |p, g| {
            let bar = |a: P, b: P| boxed(p, (a.0 - g, a.1 - g), (b.0 + g, b.1 + g));
            bar(at(4.0, 1.0), at(5.0, 18.0))
                || bar(at(1.0, 1.0), at(8.0, 2.0))
                || bar(at(1.0, 17.0), at(8.0, 18.0))
        }),
        Cursor::SizeWide => pointer(19, 19, (9, 9), |p, g| {
            let (x, y) = from(p);
            double_arrow(x, y, g)
        }),
        Cursor::SizeTall => pointer(19, 19, (9, 9), |p, g| {
            let (x, y) = from(p);
            double_arrow(y, x, g)
        }),
        Cursor::SizeFalling => pointer(19, 19, (9, 9), |p, g| {
            let (a, b) = turned(p);
            double_arrow(a, b, g)
        }),
        Cursor::SizeRising => pointer(19, 19, (9, 9), |p, g| {
            let (a, b) = turned(p);
            double_arrow(b, a, g)
        }),
        Cursor::Busy => pointer(29, 21, (1, 1), |p, g| {
            let c = at(20.5, 7.5);
            // A diamond's edge moves out by the square root of two.
            let g2 = g * 362 / 256;
            grown(p, &ARROW, g) || (diamond(p, c, px(6.0) + g2) && !diamond(p, c, px(3.6) - g2))
        }),
    }
}

// ---------------------------------------------------------------------------

const RADII: usize = vos_abi::ui::MAX_RADIUS as usize + 1;

/// The top left quarter of a disc of radius `r`.
fn bake_corner(r: usize) -> Mask {
    let c = r as i32 * UNIT;
    shape(r, r, |p| disc(p, (c, c), c))
}

struct Set {
    marks: [Mask; MARKS.len()],
    corners: [Mask; RADII],
    cursors: [Baked; CURSORS.len()],
}

static SET: Shared<Set> = Shared(UnsafeCell::new(Set {
    marks: [Mask::EMPTY; MARKS.len()],
    corners: [Mask::EMPTY; RADII],
    cursors: [(Mask::EMPTY, Mask::EMPTY, (0, 0)); CURSORS.len()],
}));

/// Bake everything here. Call once, during boot, before any `get`: the raster
/// arena is never freed, and nothing guards the set while it is written.
pub fn bake() {
    let set = Set { marks: MARKS.map(bake_mark), corners: core::array::from_fn(bake_corner), cursors: CURSORS.map(bake_cursor) };
    unsafe { *SET.0.get() = set };
}

/// A mark's coverage. Its middle pixel is at (`w / 2`, `h / 2`).
pub fn get(mark: Mark) -> Mask {
    unsafe { (*SET.0.get()).marks[mark as usize] }
}

/// Coverage of a round top left corner, `r` by `r` pixels. The others are the same
/// turned round.
pub fn corner(r: usize) -> &'static [u8] {
    unsafe { (*SET.0.get()).corners[r.min(RADII - 1)].data() }
}

/// A pointer's fill, its outline, and the pixel of them that points. Draw both at
/// the same corner: the outline, then the fill.
pub fn cursor(c: Cursor) -> (Mask, Mask, (i32, i32)) {
    unsafe { (*SET.0.get()).cursors[c as usize] }
}
