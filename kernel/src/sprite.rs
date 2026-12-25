//! STAND-IN until the real renderer is merged.
use alloc::{sync::Arc, vec::Vec};
pub struct Sprite { pub w: usize, pub h: usize, pub grey: Vec<u8>, pub alpha: Vec<u8> }
#[allow(dead_code)]
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Icon { Emblem, Cowl, Batarang, Signal, Grapple, Car, Gargoyle, Tower, Console, Capsule }
impl Icon {
    pub fn from_index(i: u8) -> Option<Icon> {
        use Icon::*;
        [Emblem, Cowl, Batarang, Signal, Grapple, Car, Gargoyle, Tower, Console, Capsule].get(i as usize).copied()
    }
}
pub fn bake(_: Icon, size: usize, _: Option<usize>) -> Sprite {
    Sprite { w: size, h: size, grey: alloc::vec![0x60; size * size], alpha: alloc::vec![255; size * size] }
}
pub fn get(i: Icon, size: usize) -> Arc<Sprite> { Arc::new(bake(i, size, None)) }
