//! The desktop's ground: nearly black, one soft light, a grid of fine points, and
//! the emblem within its instrument ring.

use crate::canvas::{bg, blend, Canvas};
use crate::mathx::exp_neg;
use crate::sprite;
use crate::theme;

/// The darkest the ground gets, at the bottom corners, and what the light adds.
const FLOOR: i64 = 5;
const LIGHT: f32 = 32.0;
/// Pixels between the points of the grid.
const GRID: i64 = 32;
/// How far down the screen the emblem's middle is, and the light's, in 80ths.
pub const EMBLEM_Y: usize = 33;
const LIGHT_Y: i64 = 25;

/// Draw it into `bg()`. Takes a while, so once, before anything moves.
pub fn ground(c: &Canvas) {
    let (w, h) = (c.w as i64, c.h as i64);
    if w == 0 || h == 0 {
        return;
    }
    // The light at squared distances of 0..=8 from its centre, 64 steps to 1,
    // with 8 fraction bits.
    const STEPS: usize = 64;
    let mut light = [0i64; 8 * STEPS + 2];
    for (i, v) in light.iter_mut().enumerate() {
        *v = (exp_neg(i as f32 / STEPS as f32) * LIGHT * 256.0) as i64;
    }
    // Distances are squared with 16 fraction bits.
    let (rx, ry) = ((w * 46 / 100).max(1), (h * 56 / 100).max(1));
    let (light_x, light_y) = ((1i64 << 32) / (rx * rx), (1i64 << 32) / (ry * ry));
    let (ly, ey) = (h * LIGHT_Y / 80, h * EMBLEM_Y as i64 / 80);

    let buf = bg();
    let mut seed = 0x1337_c0de_u32;
    for y in 0..h {
        let dy = (y - ly) * (y - ly) * light_y;
        let row = &mut buf[(y * w) as usize..((y + 1) * w) as usize];
        for (x, out) in row.iter_mut().enumerate() {
            let dx = x as i64 - w / 2;
            let d = (((dx * dx * light_x + dy) >> 16) as usize) * STEPS;
            let lit = match light.get(d >> 16..(d >> 16) + 2) {
                Some(l) => l[0] + (((l[1] - l[0]) * (d & 0xffff) as i64) >> 16),
                None => 0,
            };
            // Close behind the emblem the light has the theme's colour.
            let near = ((dx * dx * light_x + (y - ey) * (y - ey) * light_y) >> 16) * 4 * STEPS as i64;
            let near = light.get((near >> 16) as usize..).map_or(0, |l| match l {
                [a, b, ..] => a + ((b - a) * (near & 0xffff) >> 16),
                _ => 0,
            });
            let (lit, accent) = (lit + near * 5 / 4, near * 190 / (LIGHT as i64 * 256));
            // A random fraction of a level, so that it does not show as rings.
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let point = (dx % GRID == 0 && (y - h * EMBLEM_Y as i64 / 80) % GRID == 0) as i64;
            let lit = lit + point * (3 * 256 + lit * 3 / 4);
            *out = theme::pixel(((FLOOR * 256 + lit + (seed >> 24) as i64) >> 8) as u32, accent as u32);
        }
    }

    let (n, _, ring) = sprite::ring();
    let (n, cx, cy) = (n as i64, w / 2, h * EMBLEM_Y as i64 / 80);
    for y in (cy - n).max(0)..(cy + n).min(h) {
        for x in (cx - n).max(0)..(cx + n).min(w) {
            // The first pixel on either side of the middle is number 0.
            let from = |d: i64| if d < 0 { -d - 1 } else { d };
            let add = ring[(from(y - cy) * n + from(x - cx)) as usize] as u32;
            let p = &mut buf[(y * w + x) as usize];
            let heat = (*p >> 16) + add * 4;
            *p = theme::pixel(((*p & 0xff) + add).min(255), heat.min(255));
        }
    }

    let e = sprite::emblem();
    let (left, top) = emblem_at(c);
    for (i, (&g, &a)) in e.grey.iter().zip(e.alpha).enumerate() {
        let (x, y) = (left + (i % e.w) as i64, top + (i / e.w) as i64);
        if a != 0 && (0..w).contains(&x) && (0..h).contains(&y) {
            blend(&mut buf[(y * w + x) as usize], theme::pixel(g as u32, e.heat(g)), a as u32 + (a >> 7) as u32);
        }
    }
}

/// The emblem's top left corner.
pub fn emblem_at(c: &Canvas) -> (i64, i64) {
    let e = sprite::emblem();
    ((c.w as i64 - e.w as i64) / 2, (c.h * EMBLEM_Y / 80) as i64 - e.h as i64 / 2)
}
