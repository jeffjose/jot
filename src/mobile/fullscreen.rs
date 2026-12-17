//! Full-screen programs on the phone (vim, htop, less: the alternate
//! screen), as the user asked on the "jot: Android" canvas (2026-12-16):
//! "support all": fit first, then pinch to zoom, which pans.
//!
//! Fit: the program's screen drawn whole, never wrapped (wrapping breaks a
//! screen drawn at the desktop's size), its text as large as lets its
//! width fit the phone's. Pinch: two fingers make it larger (up to four
//! times) or back; larger than the phone, one finger pans it, a small map
//! in the corner showing where. A double tap goes back to fit.
//!
//! Shells and Claude Code keep their wrapping; what switches is the
//! alternate screen, which the terminal says it is on.

use super::*;
use crate::canvas::mix;
use crate::vt::{self, RowEvent, ScrollCache};

/// Zoomed past fit by at most this.
const MOST: f32 = 4.0;

/// Two fingers down: where each is, and the zoom and distance they began
/// at.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Pinch {
    pub a: (u64, (f32, f32)),
    pub b: (u64, (f32, f32)),
    pub from_dist: f32,
    pub from_zoom: f32,
    pub from_mid: (f32, f32),
    pub from_pan: (f32, f32),
}

fn dist(p: (f32, f32), q: (f32, f32)) -> f32 {
    ((p.0 - q.0).powi(2) + (p.1 - q.1).powi(2)).sqrt().max(1.0)
}

impl Mobile {
    /// Whether the terminal shown has a full-screen program up.
    /// Claude Code draws on the alternate screen too, but is text to read:
    /// it keeps the wrapping (it crashed the app in this view, 2026-12-16).
    pub(super) fn full_screen(&self) -> bool {
        let Some(id) = self.current.filter(|_| !self.home) else { return false };
        let Some(t) = self.terms.get(&id) else { return false };
        if !t.vt.alt_screen() {
            return false;
        }
        let name = self.name_of(id).to_lowercase();
        let agent = ["claude", "codex", "gemini", "agy", "opus"].iter().any(|a| name.contains(a) || t.fg.to_lowercase().contains(a));
        !agent
    }

    /// A second finger down on a full-screen program: a pinch begins.
    pub(super) fn pinch_start(&mut self, first: (u64, (f32, f32)), second: (u64, (f32, f32))) {
        let mid = ((first.1 .0 + second.1 .0) / 2.0, (first.1 .1 + second.1 .1) / 2.0);
        self.pinch = Some(Pinch { a: first, b: second, from_dist: dist(first.1, second.1), from_zoom: self.zoom, from_mid: mid, from_pan: self.pan });
        self.dirty = true;
    }

    /// A finger of the pinch moved: the zoom by how far apart they are, the
    /// view by where their middle went.
    pub(super) fn pinch_move(&mut self, id: u64, at: (f32, f32)) {
        let Some(mut p) = self.pinch else { return };
        if p.a.0 == id {
            p.a.1 = at;
        } else if p.b.0 == id {
            p.b.1 = at;
        } else {
            return;
        }
        let zoom = (p.from_zoom * dist(p.a.1, p.b.1) / p.from_dist).clamp(1.0, MOST);
        // What was under the fingers' middle stays under it.
        let mid = ((p.a.1 .0 + p.b.1 .0) / 2.0, (p.a.1 .1 + p.b.1 .1) / 2.0);
        let a = self.term_area();
        let k = zoom / p.from_zoom;
        let (ox, oy) = (p.from_mid.0 - a.x as f32 + p.from_pan.0, p.from_mid.1 - a.y as f32 + p.from_pan.1);
        self.pan = (ox * k - (mid.0 - a.x as f32), oy * k - (mid.1 - a.y as f32));
        self.zoom = zoom;
        self.pinch = Some(p);
        self.dirty = true;
    }

    pub(super) fn pinch_end(&mut self) {
        self.pinch = None;
        self.dirty = true;
    }

    /// One finger, zoomed in: the view follows it.
    pub(super) fn pan_by(&mut self, dx: f32, dy: f32) {
        self.pan.0 -= dx;
        self.pan.1 -= dy;
        self.dirty = true;
    }

    /// Back to the whole screen.
    pub(super) fn unzoom(&mut self) {
        self.zoom = 1.0;
        self.pan = (0.0, 0.0);
        self.dirty = true;
    }

    /// The full-screen program shown, drawn whole at the zoom.
    pub(super) fn draw_full(&mut self, a: Rect, id: u64) {
        let theme = self.theme;
        let scale = self.scale;
        let base = 12.5 + self.prefs.text_step as f32;
        let (cols, rows) = self.terms.get(&id).map_or((80.0, 24.0), |t| (t.cols.max(1) as f32, t.rows.max(1) as f32));
        // The size whose cells let its width fit, by the size shown now.
        let per_dp = self.tfont.cell_w.max(1) as f32 / base;
        let fit = (a.w as f32 / cols / per_dp).clamp(3.0, 24.0);
        let size = (fit * self.zoom).clamp(3.0, 40.0);
        let key = (size * 4.0).round() as i32;
        if self.zfont.as_ref().is_none_or(|z| z.0 != key) {
            self.zfont = Some((key, Self::font_at(&self.config, scale, key as f32 / 4.0)));
        }
        let Mobile { terms, canvas, zfont, pan, .. } = self;
        let Some((_, font)) = zfont.as_mut() else { return };
        let Some(t) = terms.get_mut(&id) else { return };
        let (cw, ch) = (font.cell_w.max(1), font.cell_h.max(1));
        let (gw, gh) = (cols as i32 * cw, rows as i32 * ch);
        // The view kept on the screen it shows.
        pan.0 = pan.0.clamp(0.0, (gw - a.w).max(0) as f32);
        pan.1 = pan.1.clamp(0.0, (gh - a.h).max(0) as f32);
        let (px, py) = (pan.0 as i32, pan.1 as i32);
        let dirty = t.vt.update();
        let cursor = t.vt.cursor();
        let mut cache = ScrollCache::default();
        let mut row = Vec::new();
        let font_gen = font.cache_gen;
        let dbg = theme.bg;
        t.vt.rows_smart(true, false, dirty, &[], &mut cache, &mut row, |ev, _| {
            let RowEvent::Row { y, cells, .. } = ev else { return };
            let top = a.y + y as i32 * ch - py;
            if top + ch < a.y || top > a.y + a.h {
                return;
            }
            let mut row_uniform_bg = true;
            let mut run_bg = dbg;
            let mut run_x0 = 0i32;
            let mut run_w = 0i32;
            for (x, cell) in cells.iter().enumerate() {
                let left = a.x + x as i32 * cw - px;
                if left + cw < a.x || left > a.x + a.w {
                    if run_w > 0 {
                        canvas.fill(Rect { x: run_x0, y: top, w: run_w, h: ch }, run_bg);
                        run_w = 0;
                    }
                    continue;
                }
                let bg = if cell.flags & vt::INVERSE != 0 {
                    cell.fg.unwrap_or(theme.fg)
                } else {
                    cell.bg.unwrap_or(dbg)
                };
                if bg != dbg {
                    row_uniform_bg = false;
                    if bg == run_bg && run_w > 0 && left == run_x0 + run_w {
                        run_w += cw;
                    } else {
                        if run_w > 0 {
                            canvas.fill(Rect { x: run_x0, y: top, w: run_w, h: ch }, run_bg);
                        }
                        run_bg = bg;
                        run_x0 = left;
                        run_w = cw;
                    }
                } else if run_w > 0 {
                    canvas.fill(Rect { x: run_x0, y: top, w: run_w, h: ch }, run_bg);
                    run_w = 0;
                }
            }
            if run_w > 0 {
                canvas.fill(Rect { x: run_x0, y: top, w: run_w, h: ch }, run_bg);
            }
            let mut prev_right = i32::MIN;
            for (x, cell) in cells.iter().enumerate() {
                let left = a.x + x as i32 * cw - px;
                if left + cw < a.x || left > a.x + a.w {
                    continue;
                }
                let on_cursor = cursor.visible && cursor.y == y && cursor.x as usize == x;
                let has_glyph = cell.ch != '\0' && cell.ch != ' ' && cell.flags & vt::INVISIBLE == 0;
                if !has_glyph && !on_cursor {
                    continue;
                }
                let (mut fg, mut bg) = (cell.fg.unwrap_or(theme.fg), cell.bg.unwrap_or(dbg));
                if cell.flags & vt::INVERSE != 0 {
                    std::mem::swap(&mut fg, &mut bg);
                }
                if on_cursor {
                    canvas.fill(Rect { x: left, y: top, w: cw, h: ch }, cursor.color.unwrap_or(theme.cursor));
                    fg = bg;
                    prev_right = prev_right.max(left + cw);
                }
                if has_glyph {
                    let style = (cell.flags & vt::BOLD != 0) as u8 | (((cell.flags & vt::ITALIC != 0) as u8) << 1);
                    let g = font.glyph(cell.ch, style);
                    let gx = left + g.left;
                    let fits_vert = g.top >= 0 && g.top + g.height as i32 <= ch;
                    let bg_clean = row_uniform_bg || (g.left >= 0 && g.left + g.width as i32 <= cw);
                    if !on_cursor && fits_vert && bg_clean && gx >= prev_right && g.color.is_none() {
                        canvas.glyph_solid(g, left, top, fg, bg, font_gen, a);
                    } else {
                        canvas.glyph(g, left, top, fg, a);
                    }
                    if g.width > 0 {
                        prev_right = prev_right.max(gx + g.width as i32);
                    }
                }
            }
        });
        // Taps in it pick nothing: its lines are not wrapped for reading.
        self.wrapped = Wrapped::default();
        // Larger than the phone: where the view is, in a small map.
        if gw > a.w + 1 || gh > a.h + 1 {
            let c = self.theme.chrome();
            // Its shape the screen's, no larger than 72 by 96.
            let (most_w, most_h) = (dp(scale, 72.0) as f32, dp(scale, 96.0) as f32);
            let k = (most_w / gw as f32).min(most_h / gh as f32);
            // At least 16 dp a side: a screen far wider than tall (or taller
            // than wide) left a side of 2 px, and clamp(4, 2) aborted the app.
            let least = dp(scale, 16.0);
            let (mw, mh) = (((gw as f32 * k).round() as i32).max(least), ((gh as f32 * k).round() as i32).max(least));
            let map = Rect { x: a.x + a.w - mw - dp(scale, 6.0), y: a.y + a.h - mh - dp(scale, 6.0), w: mw, h: mh };
            self.canvas.round_fill(map, dp(scale, 6.0), 0x000000, 150);
            self.canvas.ring(map, dp(scale, 6.0), 1, mix(self.theme.bg, c.text, 80));
            let vx = map.x + (px as f32 / gw as f32 * mw as f32) as i32;
            let vy = map.y + (py as f32 / gh as f32 * map.h as f32) as i32;
            let vw = ((a.w as f32 / gw as f32 * mw as f32) as i32).clamp(2, mw);
            let vh = ((a.h as f32 / gh as f32 * map.h as f32) as i32).clamp(2, map.h);
            self.canvas.ring(Rect { x: vx, y: vy, w: vw, h: vh }, dp(scale, 2.0), dp(scale, 1.5), c.text);
        }
    }
}
