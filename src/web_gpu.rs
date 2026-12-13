//! gpu.rs, in a browser: none. Frames go to the page, which draws them.

use crate::canvas::Canvas;
use crate::layout::Rect;
use winit::window::Window;

#[derive(Clone, Copy, Debug)]
pub struct ScrollCopy {
    pub rect: Rect,
    pub dy: i32,
}

pub struct Gpu {
    pub name: String,
}
pub struct GpuReady;

pub fn init_async(_: winit::event_loop::OwnedDisplayHandle, done: impl FnOnce(Option<GpuReady>) + Send + 'static) {
    done(None);
}

impl Gpu {
    /// # Safety
    /// As gpu.rs's.
    pub unsafe fn from_ready(_: GpuReady, _: &Window, _: u32, _: u32) -> Option<Gpu> {
        None
    }
    pub fn resize(&mut self, _: u32, _: u32) {}
    pub fn present(&mut self, _: &Canvas, _: &[Rect], _: &[ScrollCopy]) -> bool {
        false
    }
}
