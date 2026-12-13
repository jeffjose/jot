//! quake.rs's x11, in a browser: there is no display to reach.

use super::Shape;

pub struct X;

impl X {
    pub fn open() -> Option<X> {
        None
    }
    pub fn pointer(&self) -> Option<(i32, i32)> {
        None
    }
    pub fn workarea(&self) -> Option<(i32, i32, i32, i32)> {
        None
    }
    pub fn covered(&self, _: u64) -> bool {
        false
    }
    pub fn before_map(&self, _: u64, _: &Shape) {}
    pub fn wait_mapped(&self, _: u64) {}
    pub fn after_map(&self, _: u64, _: &Shape) {}
}
