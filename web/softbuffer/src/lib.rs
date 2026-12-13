//! softbuffer, for jot in a browser: a window's pixels, put on the page's
//! canvas. The page copies them from this memory, in its byte order.

use std::convert::Infallible;
use std::marker::PhantomData;
use std::num::NonZeroU32;

use jot_web_winit::window::Window;

pub struct Context<D>(PhantomData<D>);
impl<D> Context<D> {
    pub fn new(_: D) -> Result<Context<D>, Infallible> {
        Ok(Context(PhantomData))
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub width: NonZeroU32,
    pub height: NonZeroU32,
}

pub struct Surface<D, W> {
    /// As jot draws them: 0x00RRGGBB.
    pixels: Vec<u32>,
    /// As the page takes them: R, G, B, A in turn.
    shown: &'static mut [u32],
    /// The ones before a change of size: the page may still be copying.
    old: Option<*mut [u32]>,
    width: usize,
    age: u8,
    window: W,
    of: PhantomData<D>,
}

impl<D, W: AsRef<Window>> Surface<D, W> {
    pub fn new(_: &Context<D>, window: W) -> Result<Surface<D, W>, Infallible> {
        Ok(Surface { pixels: Vec::new(), shown: &mut [], old: None, width: 0, age: 0, window, of: PhantomData })
    }
    pub fn resize(&mut self, w: NonZeroU32, h: NonZeroU32) -> Result<(), Infallible> {
        let n = w.get() as usize * h.get() as usize;
        if self.width != w.get() as usize || self.pixels.len() != n {
            self.width = w.get() as usize;
            self.pixels = vec![0; n];
            let was = std::mem::replace(&mut self.shown, Box::leak(vec![0xff00_0000u32; n].into_boxed_slice()));
            let older = self.old.replace(was as *mut [u32]);
            if let Some(o) = older.filter(|o| !o.is_empty()) {
                drop(unsafe { Box::from_raw(o) });
            }
            self.age = 0;
        }
        Ok(())
    }
    pub fn buffer_mut(&mut self) -> Result<Buffer<'_, D, W>, Infallible> {
        Ok(Buffer(self))
    }
}

pub struct Buffer<'a, D, W>(&'a mut Surface<D, W>);

impl<D, W> std::ops::Deref for Buffer<'_, D, W> {
    type Target = [u32];
    fn deref(&self) -> &[u32] {
        &self.0.pixels
    }
}
impl<D, W> std::ops::DerefMut for Buffer<'_, D, W> {
    fn deref_mut(&mut self) -> &mut [u32] {
        &mut self.0.pixels
    }
}

impl<D, W: AsRef<Window>> Buffer<'_, D, W> {
    pub fn age(&self) -> u8 {
        self.0.age
    }
    pub fn present(self) -> Result<(), Infallible> {
        let (w, n) = (self.0.width as u32, self.0.pixels.len() as u32);
        let (Some(width), Some(height)) = (NonZeroU32::new(w), NonZeroU32::new(n.checked_div(w).unwrap_or(0))) else { return Ok(()) };
        self.present_with_damage(&[Rect { x: 0, y: 0, width, height }])
    }
    pub fn present_with_damage(self, parts: &[Rect]) -> Result<(), Infallible> {
        let s = self.0;
        for r in parts {
            for y in r.y as usize..(r.y + r.height.get()) as usize {
                let (a, b) = (y * s.width + r.x as usize, y * s.width + (r.x + r.width.get()) as usize);
                for (to, p) in s.shown[a..b].iter_mut().zip(&s.pixels[a..b]) {
                    *to = 0xff00_0000 | (p & 0xff) << 16 | p & 0xff00 | (p >> 16) & 0xff;
                }
            }
        }
        let id = s.window.as_ref().id();
        jot_web_winit::event_loop::presented(id);
        // Safe: kept until two changes of size later.
        let shown: &'static [u32] = unsafe { std::slice::from_raw_parts(s.shown.as_ptr(), s.shown.len()) };
        for (i, r) in parts.iter().enumerate() {
            jot_web_std::link::frame(u64::from(id) as u32, shown, s.width as u32, r.x, r.y, r.width.get(), r.height.get(), i + 1 == parts.len());
        }
        s.age = 1;
        Ok(())
    }
}
