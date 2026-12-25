//! STAND-IN until the real shapes are merged.
use crate::raster::{self, Mask};
use crate::canvas::Shared;
use core::cell::UnsafeCell;

#[allow(dead_code)]
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mark { Minimise, Maximise, Restore, Close, Diamond, DiamondHollow, DiamondCrossed, Circle, CircleHalf, Tick, Dash, Cross }
#[allow(dead_code)]
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Cursor { Arrow, Beam, SizeWide, SizeTall, SizeFalling, SizeRising, Busy }

static ALL: Shared<[Mask; 3]> = Shared(UnsafeCell::new([Mask::EMPTY; 3]));

pub fn bake() {
    let all = unsafe { &mut *ALL.0.get() };
    all[0] = raster::bake_strokes(&[&[(1.5, 1.5), (9.5, 9.5)], &[(9.5, 1.5), (1.5, 9.5)]], 1.3, 11, 11);
    all[1] = raster::bake(&[&[(0.05, 0.05), (0.95, 0.65), (0.05, 0.95)]], 12, 19);
}
pub fn get(_: Mark) -> Mask { unsafe { (*ALL.0.get())[0] } }
pub fn cursor(_: Cursor) -> (Mask, Mask, (i32, i32)) { unsafe { ((*ALL.0.get())[1], Mask::EMPTY, (0, 0)) } }
