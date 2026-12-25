//! Gotham palette. Cold, nocturnal, no warm hues.
//!
//! Colours are plain 0x00RRGGBB; the framebuffer blitter converts to the
//! hardware pixel format at the last moment.

pub type Rgb = u32;

pub const VOID: Rgb = 0x0000_0000; // true black ground
pub const COAL: Rgb = 0x000e_0e0e; // window and panel body
pub const IRON: Rgb = 0x002a_2a2a; // hover, selection out of focus
pub const SLATE: Rgb = 0x0018_1818; // upper sky
pub const STEEL: Rgb = 0x004a_4a4a; // rules, brackets, structure
pub const FOG: Rgb = 0x008c_8c8c; // secondary text
pub const ICE: Rgb = 0x00d2_d2d2; // primary text
pub const SIGNAL: Rgb = 0x00f4_f4f4; // highlight, the arc itself
pub const BEAM: Rgb = 0x00c4_c4c4; // searchlight

#[inline(always)]
pub fn rgb(r: u32, g: u32, b: u32) -> Rgb {
    (r << 16) | (g << 8) | b
}

#[inline(always)]
pub fn parts(c: Rgb) -> (u32, u32, u32) {
    ((c >> 16) & 0xff, (c >> 8) & 0xff, c & 0xff)
}

/// Scale a colour's intensity by `f` (0.0..=1.0+, saturating).
#[inline]
pub fn scale(c: Rgb, f: f32) -> Rgb {
    let (r, g, b) = parts(c);
    let s = |v: u32| -> u32 {
        let x = (v as f32 * f) as i32;
        x.clamp(0, 255) as u32
    };
    rgb(s(r), s(g), s(b))
}

/// Linear interpolation between two colours.
#[inline]
pub fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let t = t.clamp(0.0, 1.0);
    let (ar, ag, ab) = parts(a);
    let (br, bg, bb) = parts(b);
    let l = |x: u32, y: u32| -> u32 { (x as f32 + (y as f32 - x as f32) * t) as u32 };
    rgb(l(ar, br), l(ag, bg), l(ab, bb))
}
