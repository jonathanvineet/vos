//! Float helpers `core` does not have. For things drawn once: the kernel has no
//! hardware floats, so this never belongs in a loop that runs every frame.

/// `e^-x` for x >= 0, to about 1%, which nobody can see in a glow.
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
