//! The handful of float helpers `core` doesn't give us.
//!
//! Deliberately dependency-free and cheap: the splash may well be running under
//! full CPU emulation, where a software `expf` in a per-pixel loop is the
//! difference between 20 fps and 2 fps.

#[inline(always)]
pub fn fabs(x: f32) -> f32 {
    if x < 0.0 {
        -x
    } else {
        x
    }
}

#[inline(always)]
pub fn floor(x: f32) -> f32 {
    let t = x as i32 as f32;
    if x < 0.0 && t != x {
        t - 1.0
    } else {
        t
    }
}

#[inline(always)]
pub fn ceil(x: f32) -> f32 {
    -floor(-x)
}

/// Newton-Raphson square root. Only used while baking, never per frame.
pub fn sqrt(x: f32) -> f32 {
    if x <= 0.0 {
        return 0.0;
    }
    let mut r = x;
    let mut i = 0;
    while i < 20 {
        let n = 0.5 * (r + x / r);
        if fabs(n - r) < 1e-6 {
            return n;
        }
        r = n;
        i += 1;
    }
    r
}

/// `e^-x` for x >= 0, to about 1% — indistinguishable in a glow ramp and ~30x
/// cheaper than a real exp.
#[inline(always)]
pub fn exp_neg(x: f32) -> f32 {
    if x <= 0.0 {
        return 1.0;
    }
    if x > 12.0 {
        return 0.0;
    }
    let d = 1.0 + x + 0.4805 * x * x + 0.2350 * x * x * x + 0.0311 * x * x * x * x;
    1.0 / d
}

/// Hermite ease between two edges. The workhorse of the whole timeline.
#[inline(always)]
pub fn smoothstep(a: f32, b: f32, t: f32) -> f32 {
    if b <= a {
        return if t < a { 0.0 } else { 1.0 };
    }
    let x = ((t - a) / (b - a)).clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// Rises 0 -> 1 -> 0 across `[a, b]`.
#[inline(always)]
pub fn pulse(a: f32, b: f32, t: f32) -> f32 {
    if t < a || t > b {
        return 0.0;
    }
    let mid = (a + b) * 0.5;
    if t < mid {
        smoothstep(a, mid, t)
    } else {
        1.0 - smoothstep(mid, b, t)
    }
}

/// Sine of a whole number of degrees, to within 1e-5.
pub fn sin_deg(degrees: i32) -> f32 {
    // Fold into -90..=90, where the series is accurate.
    let mut d = (degrees + 180).rem_euclid(360) - 180;
    if d > 90 {
        d = 180 - d;
    } else if d < -90 {
        d = -180 - d;
    }
    let x = d as f32 * (core::f32::consts::PI / 180.0);
    let x2 = x * x;
    x * (1.0 - x2 / 6.0 * (1.0 - x2 / 20.0 * (1.0 - x2 / 42.0 * (1.0 - x2 / 72.0))))
}
