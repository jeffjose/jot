//! Things coming into view, as Claude Code's and shadcn's do (12 on the
//! "jot: not built yet" canvas): a fade and a few pixels of travel, on
//! ease.rs's curves, over ease::QUICK. Each floating thing (menus, the
//! palette, the history popover, panels, the link card, toasts, tooltips)
//! is drawn as ever over what it saved under it; for its first moments that
//! drawing is taken up and laid back, shifted and faded, over what was
//! under. Only its own rectangle is drawn again a frame.

use super::ease;
use super::*;

impl App {
    /// Called by a floating thing just drawn over `area`, with what was
    /// under it (`under`, as saved before it was drawn): while it is new
    /// (since it was first drawn, `key` naming it), laid back that far
    /// along, from `dx`, `dy` pixels away and faded in.
    pub(super) fn appear(&mut self, key: &str, area: Rect, under: Option<&(Rect, Vec<u32>)>, dx: i32, dy: i32) {
        self.appear_seen.push(key.to_string());
        let since = *self.appear_at.entry(key.to_string()).or_insert_with(Instant::now);
        let t = ease::through(since.elapsed());
        if t >= 1.0 {
            return;
        }
        let Some(under) = under else { return };
        let (pixels, w, h) = self.canvas.snapshot(area, area.w);
        self.canvas.restore(under);
        let left = 1.0 - ease::SNAP.at(t).min(1.0);
        let (ox, oy) = ((dx as f32 * left * self.scale).round() as i32, (dy as f32 * left * self.scale).round() as i32);
        let alpha = (ease::FADE.at(t) * 255.0).round().clamp(0.0, 255.0) as u32;
        self.canvas.blit(&pixels, w, h, area.x + ox, area.y + oy, alpha);
        self.damage.push(Rect { x: area.x - ox.abs(), y: area.y - oy.abs(), w: area.w + 2 * ox.abs(), h: area.h + 2 * oy.abs() });
        self.redraw();
    }

    /// The same, for a floating thing saved with float_save just before it
    /// was drawn: what is under it is the last saved.
    pub(super) fn appear_float(&mut self, key: &str, area: Rect, dx: i32, dy: i32) {
        // (Only while new: the copy of what was under is not made after.)
        let fresh = self.appear_at.get(key).is_none_or(|at| at.elapsed() < ease::QUICK);
        if !fresh {
            self.appear_seen.push(key.to_string());
            return;
        }
        let under = self.floats_under.last().filter(|u| u.0 == area).map(|u| {
            // Temporarily borrow via split fields below (zero multi-MB pixel clone).
            u as *const (Rect, Vec<u32>)
        });
        // SAFETY: `self.appear` only mutates `self.appear_seen`, `self.appear_at`, `self.canvas`,
        // `self.damage`, and `self.window` — it never touches `self.floats_under`.
        let under_ref = under.map(|p| unsafe { &*p });
        self.appear(key, area, under_ref, dx, dy);
    }

    /// At the end of a frame: what was not drawn this frame has gone, and
    /// comes in again the next time it shows.
    pub(super) fn appear_frame_end(&mut self) {
        let seen = std::mem::take(&mut self.appear_seen);
        // (A menu is drawn only on whole frames: kept while it is open.)
        let menu = self.menu.is_some();
        self.appear_at.retain(|k, _| seen.iter().any(|s| s == k) || (menu && k == "menu"));
    }
}
