//! Going from the list into a terminal and back as a phone's pages do (the
//! user, 2026-12-16: "landing page -> pane also has nice right to left
//! transition .. so that the physical mental model is retained"): the
//! terminal comes in from the right over the list, a shade over what it
//! covers; back, it goes out to the right, the list under it. Drawn from a
//! picture of the screen as it was, the new one drawn as usual and slid.

use super::*;

/// How long a page takes to come or go.
const PAGE: Duration = Duration::from_millis(280);

/// A page moving: begun when (its first frame: drawing a terminal the
/// first time takes a while, and the slide should be seen whole), in
/// (true) or out, and the screen before.
pub(crate) struct Trans {
    pub at: Option<Instant>,
    pub into: bool,
    pub before: Vec<u32>,
}

impl Mobile {
    /// The screen as it is, kept, for a page to slide over or off it.
    pub(super) fn page_move(&mut self, into: bool) {
        if self.canvas.pixels.is_empty() {
            return;
        }
        self.trans = Some(Trans { at: None, into, before: self.canvas.pixels.clone() });
        self.dirty = true;
    }

    pub(super) fn page_moving(&self) -> bool {
        self.trans.as_ref().is_some_and(|t| t.at.is_none_or(|a| a.elapsed() < PAGE))
    }

    /// The frame just drawn and the one kept, put together: in, the new
    /// screen from the right over the old (darkened as it is covered); out,
    /// the old going off to the right over the new.
    pub(super) fn page_blend(&mut self) {
        let Some(t) = &mut self.trans else { return };
        let at = *t.at.get_or_insert_with(Instant::now);
        let (w, h) = (self.canvas.width.max(0) as usize, self.canvas.height.max(0) as usize);
        if t.before.len() != w * h || self.canvas.pixels.len() != w * h {
            self.trans = None;
            return;
        }
        let u = (at.elapsed().as_secs_f32() / PAGE.as_secs_f32()).min(1.0);
        if u >= 1.0 {
            self.trans = None;
            return;
        }
        // Quick, then settling (as ease::SNAP's start, without its bounce).
        let eased = 1.0 - (1.0 - u).powi(3);
        let (top, under, off) = if t.into {
            // The new screen (drawn now) on top, coming from the right.
            (None, &t.before, ((1.0 - eased) * w as f32) as usize)
        } else {
            (Some(&t.before), &t.before, (eased * w as f32) as usize)
        };
        let shade = |p: u32, k: u32| {
            let (r, g, b) = ((p >> 16) & 255, (p >> 8) & 255, p & 255);
            ((r * k / 255) << 16) | ((g * k / 255) << 8) | (b * k / 255) | (p & 0xFF00_0000)
        };
        let now = std::mem::take(&mut self.canvas.pixels);
        let mut out = vec![0u32; w * h];
        // The one covered darkens as it goes under: by how far it is covered.
        let cover = if t.into { eased } else { 1.0 - eased };
        let k = (255.0 * (1.0 - 0.35 * cover)) as u32;
        for y in 0..h {
            let row = y * w;
            match top {
                None => {
                    // In: old (shaded) left of the edge, new slid right of it.
                    for x in 0..off.min(w) {
                        out[row + x] = shade(under[row + x], k);
                    }
                    if off < w {
                        out[row + off..row + w].copy_from_slice(&now[row..row + w - off]);
                    }
                }
                Some(old) => {
                    // Out: new (shaded) left of the edge, old slid right of it.
                    for x in 0..off.min(w) {
                        out[row + x] = shade(now[row + x], k);
                    }
                    if off < w {
                        out[row + off..row + w].copy_from_slice(&old[row..row + w - off]);
                    }
                }
            }
        }
        self.canvas.pixels = out;
    }
}

impl Mobile {
    /// What the finger is on, a light over it as a button pressed; let go,
    /// it fades in 160 ms.
    pub(super) fn draw_pressed(&mut self) {
        let Some((r, up)) = self.pressed else { return };
        let k = match up {
            None => 1.0,
            Some(at) => 1.0 - at.elapsed().as_secs_f32() / 0.16,
        };
        if k <= 0.0 {
            self.pressed = None;
            return;
        }
        let c = self.theme.chrome();
        let radius = dp(self.scale, 12.0).min(r.h / 2);
        self.canvas.round_fill(r, radius, c.text, (k * 30.0) as u32);
    }
}
