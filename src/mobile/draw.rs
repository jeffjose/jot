//! The mobile client drawn: the terminal under its app bar, the key row,
//! and over them the drawer of terminals (left), this terminal's panel
//! (right), a bottom sheet, the settings page, and a word said a moment.

use super::*;
use crate::canvas::{icons, mix};
use crate::vt::{self, Cell, RowEvent};

const GREEN: u32 = 0x3DDC84;
const AMBER: u32 = 0xF0B43C;
const RED: u32 = 0xE5484D;

impl Mobile {
    pub(super) fn draw(&mut self) {
        self.hits.clear();
        self.flow();
        let (w, h) = (self.canvas.width, self.canvas.height);
        let bg = self.theme.bg;
        // Skip background rendering when an opaque full-screen overlay covers the screen.
        let occluded = !self.page_moving() && (self.page.shown() >= 0.999 || self.right.shown() >= 0.999 || self.finder.shown() >= 0.999);
        if !occluded {
            self.canvas.fill(Rect { x: 0, y: 0, w, h }, bg);
            if self.home {
                self.draw_home();
            } else {
                self.draw_terminal();
                self.see_answers();
                self.draw_app_bar();
                if self.prefs.key_row {
                    self.draw_keys();
                }
                self.draw_answers();
            }
        }
        self.draw_term_page();
        self.draw_sheet();
        self.draw_settings();
        self.draw_finder();
        self.draw_told();
        self.draw_pressed();
        self.page_blend();
    }


    /// The ground of a panel over the terminal: a step lighter.
    pub(super) fn ground(&self) -> u32 {
        mix(self.theme.bg, self.theme.chrome().text, 14)
    }

    /// The dark behind a panel, as far as it is out.
    fn scrim(&mut self, p: f32) {
        let whole = Rect { x: 0, y: 0, w: self.canvas.width, h: self.canvas.height };
        self.canvas.round_fill(whole, 0, 0x000000, (p * 140.0) as u32);
        self.hits.push((whole, Hit::Scrim));
    }

    /// The terminal's header (R7 on the "jot: Android" canvas, polished as
    /// P1; the user's pick 2026-12-16): a bar of what it is, back, its
    /// workspace's mark, workspace / terminal ⌄, (i) and ⋮, the terminal's
    /// name the brightest; then a strip of where it is, the folder against
    /// the left edge (its parents dim, its last part bright) and the machine
    /// against the right (its icon in its color, its name dim), a hairline
    /// under it.
    fn draw_app_bar(&mut self) {
        let c = self.theme.chrome();
        let s = self.scale;
        let w = self.canvas.width;
        let top = self.top_inset();
        let h = dp(s, BAR);
        let strip_h = self.strip_h();
        let bar = Rect { x: 0, y: top, w, h };
        self.canvas.fill(Rect { x: 0, y: 0, w, h: top + h + strip_h }, self.theme.bg);
        let quiet = mix(self.theme.bg, c.text, 150);
        let b = dp(s, 44.0);
        let back = Rect { x: dp(s, 4.0), y: top + (h - b) / 2, w: b, h: b };
        self.canvas.icon_in(icons::CHEVRON_LEFT, back, dp(s, 22.0), c.text);
        self.hits.push((back, Hit::Back));
        let more = Rect { x: w - dp(s, 4.0) - b, y: top + (h - b) / 2, w: b, h: b };
        self.canvas.icon_in(icons::MORE, more, dp(s, 20.0), quiet);
        self.hits.push((more, Hit::More));
        let info = Rect { x: more.x - b, ..more };
        if self.current.is_some() {
            self.canvas.icon_in(icons::INFO, info, dp(s, 20.0), quiet);
            self.hits.push((info, Hit::Info));
        }
        let mut x = back.x + back.w + dp(s, 2.0);
        let room_end = info.x - dp(s, 6.0);
        let (bh, sh) = (self.ty.body.height, self.ty.sub.height);
        let ty = top + (h - bh) / 2;
        // Not reached: what is going on, in place of the crumbs.
        let id = match (&self.link, self.current) {
            (Link::Up, Some(id)) => id,
            (link, _) => {
                let (words, tone) = match link {
                    Link::Reaching => (format!("Connecting to {}…", self.machine()), c.dim),
                    Link::Down(why) => (why.clone(), RED),
                    Link::Up => (self.machine(), c.dim),
                };
                self.canvas.text_fit(&mut self.ty.body, &words, x, ty, room_end - x, tone, bar);
                return;
            }
        };
        // workspace / terminal ⌄: the workspace a tap to change it, the
        // terminal a tap for Ctrl K.
        let ws = self.workspaces.iter().find(|w| w.panes.contains(&id)).map(|w| (w.mark, w.tint, w.name.clone()));
        // What it is and where slide with the terminal on a swipe (the user:
        // the header cannot stay the same); back, (i) and ⋮ stay put.
        let off = self.term_offset();
        x += off;
        let room_end = room_end + off;
        let bar = Rect { x: back.x + back.w, y: top, w: (info.x - back.x - back.w).max(0), h };
        if let Some((m, tint, name)) = ws {
            let ms = dp(s, 16.0);
            self.glass(m, tint, Rect { x, y: top + (h - ms) / 2, w: ms, h: ms }, ms);
            let wx = x;
            x += ms + dp(s, 7.0);
            x = self.canvas.text_fit(&mut self.ty.body, &name, x, ty, (room_end - x) / 2, quiet, bar);
            self.hits.push((Rect { x: wx - dp(s, 4.0), y: top, w: x - wx + dp(s, 8.0), h }, Hit::MoreWs));
            x += dp(s, 7.0);
            self.canvas.text(&mut self.ty.body, "/", x as f32, ty, mix(self.theme.bg, c.text, 70), bar);
            x += self.ty.body.width("/") + dp(s, 7.0);
        }
        let name = self.name_of(id);
        let nx = x;
        let chev = dp(s, 16.0);
        let end = self.canvas.text_fit(&mut self.ty.body, &name, x, ty, room_end - x - chev, c.text, bar);
        // A step brighter than the workspace: drawn twice, a hair apart, it
        // reads as the heavier weight the interface font has not loaded.
        self.canvas.text_fit(&mut self.ty.body, &name, x + 1, ty, room_end - x - chev, c.text, bar);
        let cb = Rect { x: end + dp(s, 3.0), y: top, w: chev, h };
        self.canvas.icon_in(icons::CHEVRON_DOWN, cb, dp(s, 13.0), mix(self.theme.bg, c.text, 110));
        if self.client.is_some() {
            self.hits.push((Rect { x: nx - dp(s, 4.0), y: top, w: cb.x + cb.w - nx + dp(s, 8.0), h }, Hit::Title));
        }
        // Sliding, the words pass under the buttons, not over them.
        if off != 0 {
            let bg = self.theme.bg;
            self.canvas.fill(Rect { x: 0, y: top, w: back.x + back.w, h }, bg);
            self.canvas.icon_in(icons::CHEVRON_LEFT, back, dp(s, 22.0), c.text);
            self.canvas.fill(Rect { x: info.x, y: top, w: w - info.x, h }, bg);
            self.canvas.icon_in(icons::INFO, info, dp(s, 20.0), quiet);
            self.canvas.icon_in(icons::MORE, more, dp(s, 20.0), quiet);
        }
        // The strip: where it is.
        let sy = top + h;
        let strip = Rect { x: 0, y: sy, w, h: strip_h };
        let pad = dp(s, 16.0);
        // A band a shade off the bar (P3, the user's pick 2026-12-16): no line.
        self.canvas.fill(strip, mix(self.theme.bg, c.text, 10));
        let my = sy + (strip_h - sh) / 2;
        // Where this terminal is among its workspace's: a dot each, its own
        // lit, at the strip's middle (they do not slide).
        let (n, at) = match self.workspaces.iter().find(|w| w.panes.contains(&id)) {
            Some(ws) => {
                let live: Vec<u64> = ws.panes.iter().copied().filter(|p| self.terms.contains_key(p)).collect();
                (live.len(), live.iter().position(|p| *p == id).unwrap_or(0))
            }
            None => (0, 0),
        };
        if (2..=12).contains(&n) {
            let (d, gap) = (dp(s, 5.0), dp(s, 5.0));
            let total = n as i32 * d + (n as i32 - 1) * gap;
            let x0 = (w - total) / 2;
            for k in 0..n {
                let r = Rect { x: x0 + k as i32 * (d + gap), y: sy + (strip_h - d) / 2, w: d, h: d };
                self.canvas.round_fill(r, d / 2, if k == at { c.text } else { mix(self.theme.bg, c.text, 70) }, 255);
            }
        }
        let pad_fixed = pad;
        let pad = pad + off;
        // The machine, against the right edge: its icon in its color, its name.
        let host = self.machine();
        let hw = self.ty.sub.width(&host);
        let ms = dp(s, 13.0);
        let hx = w - pad_fixed - hw + off;
        self.canvas.text(&mut self.ty.sub, &host, hx as f32, my, c.dim, strip);
        let (mark, tint) = (self.machine_mark(&host), self.machine_color(&host));
        let mx = hx - dp(s, 6.0) - ms;
        self.canvas.icon_in(mark, Rect { x: mx, y: my + (sh - ms) / 2, w: ms, h: ms }, ms, tint);
        self.hits.push((Rect { x: mx - dp(s, 8.0), y: sy, w: w - mx + dp(s, 8.0), h: strip_h }, Hit::Machines));
        // The folder, against the left edge: its parents dim, its last part
        // bright; shortened from the left when it does not fit.
        let folder = self.folder_of(id);
        // A folder icon at its start, to balance the machine's (P3).
        let fi = dp(s, 12.0);
        let dim = mix(self.theme.bg, c.text, 105);
        self.canvas.icon_in(icons::FOLDER, Rect { x: pad, y: sy + (strip_h - fi) / 2, w: fi, h: fi }, fi, dim);
        let room = mx - dp(s, 16.0) - pad - fi - dp(s, 6.0);
        // A tap on it, or a hold: its menu.
        self.hits.push((Rect { x: 0, y: sy, w: mx - dp(s, 8.0), h: strip_h }, Hit::Folder));
        let mh = self.ty.mono_s.height;
        let fy = sy + (strip_h - mh) / 2;
        let (parent, last) = match folder.rfind('/') {
            Some(i) if i + 1 < folder.len() => (&folder[..=i], &folder[i + 1..]),
            _ => ("", folder.as_str()),
        };
        let lw = self.ty.mono_s.width(last);
        let tx = pad + fi + dp(s, 6.0);
        let px = if parent.is_empty() {
            tx
        } else if self.ty.mono_s.width(parent) + lw <= room {
            self.canvas.text(&mut self.ty.mono_s, parent, tx as f32, fy, mix(self.theme.bg, c.text, 105), strip)
        } else {
            // Right-to-left suffix fit behind "…" with zero intermediate String allocations.
            let ew = self.ty.mono_s.width("…");
            let avail = room - lw - ew;
            let mut acc = 0i32;
            let mut keep_byte = parent.len();
            if avail > 0 {
                for (bi, ch) in parent.char_indices().rev() {
                    let cw = self.ty.mono_s.glyph(ch).metrics.advance_width.round() as i32;
                    if acc + cw > avail {
                        break;
                    }
                    acc += cw;
                    keep_byte = bi;
                }
            }
            if keep_byte < parent.len() {
                let x1 = self.canvas.text(&mut self.ty.mono_s, "…", tx as f32, fy, mix(self.theme.bg, c.text, 105), strip);
                self.canvas.text(&mut self.ty.mono_s, &parent[keep_byte..], x1 as f32, fy, mix(self.theme.bg, c.text, 105), strip)
            } else {
                tx
            }
        };
        let lx = px;
        self.canvas.text_fit(&mut self.ty.mono_s, last, lx, fy, (tx + room - lx).max(0), c.text, strip);
    }


    pub(super) fn draw_terminal(&mut self) {
        // Sideways with a swipe to the next terminal (term_offset).
        let a0 = self.term_area();
        let a = Rect { x: a0.x + self.term_offset(), ..a0 };
        let c = self.theme.chrome();
        let Some(id) = self.current.filter(|id| self.terms.contains_key(id)) else {
            let says = match &self.link {
                Link::Reaching => "Connecting…",
                Link::Down(_) => "Not connected",
                Link::Up if self.terms.is_empty() => "No terminals yet",
                Link::Up => "Open the menu to pick a terminal",
            };
            let tw = self.ty.body.width(says);
            self.canvas.text(&mut self.ty.body, says, (a.x + (a.w - tw) / 2) as f32, a.y + a.h / 3, c.dim, a);
            return;
        };
        // A full-screen program: drawn whole, never wrapped (fullscreen.rs).
        if self.full_screen() {
            return self.draw_full(a, id);
        }
        let theme = self.theme;
        let Mobile { terms, canvas, tfont, wrapped, term_cache, .. } = self;
        let Some(t) = terms.get_mut(&id) else { return };
        let dirty = t.vt.update();
        let (cw, ch) = (tfont.cell_w.max(1), tfont.cell_h.max(1));
        // The phone's own grid: the terminal keeps the session's size (the
        // window that sized it), and its lines are wrapped again to this.
        let pcols = (a.w / cw).max(10) as usize;
        let prows = (a.h / ch).max(1) as usize;
        let cursor = t.vt.cursor();
        let at_bottom = t.vt.at_bottom();
        let sb = t.vt.scrollbar();
        let cur_key = (cursor.visible, cursor.x, cursor.y);
        let cache_hit = dirty == 0
            && term_cache.valid
            && term_cache.id == id
            && term_cache.pcols == pcols
            && term_cache.prows == prows
            && term_cache.at_bottom == at_bottom
            && term_cache.cursor == cur_key
            && term_cache.scrollbar == sb;
        if !cache_hit {
            // Its screen's lines: rows it wrapped joined again.
            term_cache.lines.clear();
            let mut at: Option<(usize, usize)> = None;
            let lines_ref = &mut term_cache.lines;
            t.vt.rows_smart(true, false, dirty, &[], &mut term_cache.scroll_cache, &mut term_cache.row_scratch, |ev, _| {
                let RowEvent::Row { y, cells, wraps } = ev else { return };
                if !wraps.1 || lines_ref.is_empty() {
                    lines_ref.push(Vec::with_capacity(cells.len()));
                }
                let li = lines_ref.len() - 1;
                let line = lines_ref.last_mut().unwrap();
                if at_bottom && cursor.visible && cursor.y == y {
                    at = Some((li, line.len() + cursor.x as usize));
                }
                line.extend_from_slice(cells);
            });
            // Blank ends off (up to the cursor), and the empty rows under the last.
            let blank = |c: &Cell| (c.ch == ' ' || c.ch == '\0') && c.bg.is_none() && c.flags & vt::INVERSE == 0;
            for (i, line) in term_cache.lines.iter_mut().enumerate() {
                let keep = at.filter(|(l, _)| *l == i).map_or(0, |(_, o)| o + 1);
                while line.len() > keep && line.last().is_some_and(blank) {
                    line.pop();
                }
            }
            let last = term_cache.lines.iter().rposition(|l| !l.is_empty()).max(at.map(|(l, _)| l)).unwrap_or(0);
            term_cache.lines.truncate(last + 1);
            // A line wider than the phone made to fit where it only stretches.
            for (i, line) in term_cache.lines.iter_mut().enumerate() {
                if line.len() > pcols {
                    let removed = fit_stretch(line, pcols);
                    if let Some((_, o)) = at.as_mut().filter(|(l, _)| *l == i) {
                        *o -= removed.iter().filter(|(p, _)| *p < *o).map(|(_, n)| n).sum::<usize>().min(*o);
                    }
                }
            }
            // The phone's rows: each line in pieces of its width.
            term_cache.rows.clear();
            for (i, line) in term_cache.lines.iter().enumerate() {
                let mut start = 0;
                loop {
                    term_cache.rows.push((i, start));
                    let mut end = start + pcols;
                    if end >= line.len() {
                        break;
                    }
                    let mid_word = |i: usize| line[i].ch != ' ' && line[i].ch != '\0' && line[i - 1].ch != ' ';
                    if mid_word(end) {
                        if let Some(sp) = (start + pcols * 2 / 3..end).rev().find(|&i| line[i].ch == ' ') {
                            end = sp + 1;
                        }
                    }
                    if line.get(end).is_some_and(|c| c.ch == '\0') && end > start + 1 {
                        end -= 1;
                    }
                    start = end;
                }
            }
            let first = term_cache.rows.len().saturating_sub(prows);
            wrapped.lines.resize(term_cache.lines.len(), Vec::new());
            for (dst, src) in wrapped.lines.iter_mut().zip(term_cache.lines.iter()) {
                dst.clear();
                dst.extend(src.iter().map(|c| if c.ch == '\0' { ' ' } else { c.ch }));
            }
            wrapped.rows.clear();
            wrapped.rows.extend_from_slice(&term_cache.rows);
            wrapped.first = first;
            term_cache.valid = true;
            term_cache.id = id;
            term_cache.pcols = pcols;
            term_cache.prows = prows;
            term_cache.at_bottom = at_bottom;
            term_cache.cursor = cur_key;
            term_cache.scrollbar = sb;
            term_cache.at = at;
        }
        let lines = &term_cache.lines;
        let rows = &term_cache.rows;
        let at = term_cache.at;
        let first = rows.len().saturating_sub(prows);
        let end_of = |k: usize| rows.get(k + 1).filter(|n| n.0 == rows[k].0).map_or(usize::MAX, |n| n.1);
        let font_gen = tfont.cache_gen;
        let dbg = theme.bg;
        for (k, &(li, start)) in rows.iter().enumerate().skip(first) {
            let top = a.y + (k - first) as i32 * ch;
            let line = &lines[li];
            let end = end_of(k).min(line.len());
            let slice = &line[start.min(end)..end];
            // Coalesce contiguous non-default background runs into a single fill per run.
            let mut row_uniform_bg = true;
            let mut run_bg = dbg;
            let mut run_x0 = 0i32;
            let mut run_w = 0i32;
            for (x, cell) in slice.iter().enumerate() {
                let bg = if cell.flags & vt::INVERSE != 0 {
                    cell.fg.unwrap_or(theme.fg)
                } else {
                    cell.bg.unwrap_or(dbg)
                };
                if bg != dbg {
                    row_uniform_bg = false;
                    let left = a.x + x as i32 * cw;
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
            // Draw glyphs using fast solid-bg glyph cache whenever safe.
            let mut prev_right = i32::MIN;
            for (x, cell) in slice.iter().enumerate() {
                let left = a.x + x as i32 * cw;
                let on_cursor = at == Some((li, start + x));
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
                    let g = tfont.glyph(cell.ch, style);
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
            // The cursor past the line's end (at the prompt, after a space).
            if let Some((cl, co)) = at {
                if cl == li && co >= end && co < start + pcols && (end_of(k) == usize::MAX || co < end_of(k)) {
                    let r = Rect { x: a.x + (co - start) as i32 * cw, y: top, w: cw, h: ch };
                    canvas.fill(r, cursor.color.unwrap_or(theme.cursor));
                }
            }
        }
        // Scrolled back: a way to the end.
        if !at_bottom {
            let label = "Jump to the end";
            let tw = self.ty.sub.width(label);
            let (pw, ph) = (tw + dp(self.scale, 40.0), dp(self.scale, 36.0));
            let pill = Rect { x: a.x + (a.w - pw) / 2, y: a.y + a.h - ph - dp(self.scale, 10.0), w: pw, h: ph };
            self.canvas.round_fill(pill, ph / 2, mix(self.theme.bg, c.text, 40), 255);
            let ib = Rect { x: pill.x + dp(self.scale, 10.0), y: pill.y, w: dp(self.scale, 18.0), h: ph };
            self.canvas.icon_in(icons::ARROW_DOWN, ib, dp(self.scale, 15.0), c.text);
            let ty = pill.y + (ph - self.ty.sub.height) / 2;
            self.canvas.text(&mut self.ty.sub, label, (ib.x + ib.w + dp(self.scale, 4.0)) as f32, ty, c.text, pill);
            self.hits.push((pill, Hit::Act(input::Act::ToEnd)));
        }
    }

    fn draw_keys(&mut self) {
        let c = self.theme.chrome();
        let (w, h) = (self.canvas.width, self.canvas.height);
        let kh = self.keys_h();
        let y = h - self.bottom_inset() - kh;
        self.canvas.fill(Rect { x: 0, y, w, h: kh + self.bottom_inset() }, self.theme.bg);
        let pad = dp(self.scale, 6.0);
        let rows: Vec<&[input::Key]> = if self.prefs.two_rows { input::KEYS2.iter().map(|r| &r[..]).collect() } else { vec![&input::KEYS[..]] };
        let row_h = (kh - pad) / rows.len() as i32;
        for (j, keys) in rows.iter().enumerate() {
            let each = (w - pad) / keys.len() as i32;
            for (i, k) in keys.iter().enumerate() {
                let r = Rect { x: pad + i as i32 * each, y: y + pad + j as i32 * row_h, w: each - pad, h: row_h - pad };
                let lit = (*k == input::Key::Ctrl && self.ctrl) || (*k == input::Key::Alt && self.alt) || (*k == input::Key::Keyboard && self.keyboard);
                // Enter a step brighter, as the key most pressed.
                let ground = if lit {
                    c.text
                } else if *k == input::Key::Enter {
                    mix(self.theme.bg, c.text, 60)
                } else {
                    mix(self.theme.bg, c.text, 34)
                };
                self.canvas.round_fill(r, dp(self.scale, 10.0), ground, 255);
                let ink = if lit { self.theme.bg } else { c.text };
                match k.icon() {
                    Some(icon) => self.canvas.icon_in(icon, r, dp(self.scale, 18.0), ink),
                    None => {
                        let word = k.word();
                        let tw = self.ty.sub.width(word);
                        let ty = r.y + (r.h - self.ty.sub.height) / 2;
                        self.canvas.text(&mut self.ty.sub, word, (r.x + (r.w - tw) / 2) as f32, ty, ink, r);
                    }
                }
                self.hits.push((r, Hit::Key(*k)));
            }
        }
    }

    /// The side panels' width: most of the screen, as Android's are.
    pub(super) fn drawer_w(&self) -> i32 {
        (self.canvas.width as f32 * 0.86).min(dp(self.scale, 380.0) as f32) as i32
    }

    /// A row of a panel: an icon in its tile, a line and a dim one under it,
    /// lit when it is the one in use; `dot` at its end.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn panel_row(&mut self, r: Rect, clip: Rect, icon: char, line: &str, under: &str, lit: bool, dot: Option<u32>) {
        let c = self.theme.chrome();
        let ground = self.ground();
        if lit {
            self.canvas.round_fill(r, dp(self.scale, 14.0), mix(ground, c.text, 34), 255);
        }
        let s = dp(self.scale, 36.0);
        let ib = Rect { x: r.x + dp(self.scale, 8.0), y: r.y + (r.h - s) / 2, w: s, h: s };
        self.canvas.round_fill(ib, dp(self.scale, 10.0), mix(ground, c.text, if lit { 50 } else { 26 }), 255);
        self.canvas.icon_in(icon, ib, dp(self.scale, 18.0), c.text);
        let tx = ib.x + ib.w + dp(self.scale, 14.0);
        let room = r.x + r.w - tx - dp(self.scale, 28.0);
        let (bh, sh) = (self.ty.body.height, if under.is_empty() { 0 } else { self.ty.sub.height });
        let ty = r.y + (r.h - bh - sh) / 2;
        let clip = Rect { x: r.x, y: r.y.max(clip.y), w: r.w, h: (r.y + r.h).min(clip.y + clip.h) - r.y.max(clip.y) };
        self.canvas.text_fit(&mut self.ty.body, line, tx, ty, room, c.text, clip);
        if !under.is_empty() {
            self.canvas.text_fit(&mut self.ty.sub, under, tx, ty + bh, room, c.dim, clip);
        }
        if let Some(color) = dot {
            let br = dp(self.scale, 8.0);
            self.canvas.round_fill(Rect { x: r.x + r.w - dp(self.scale, 18.0), y: r.y + (r.h - br) / 2, w: br, h: br }, br / 2, color, 255);
        }
    }

    /// Home: what the app opens on, as Tailscale's list. At the top the
    /// machine (a tap: the others), the switcher's search, the settings;
    /// then the terminals shown last, the session's by workspace in their
    /// colors (agents waiting for you first), those in none; at the foot a
    /// new terminal.
    pub(super) fn draw_home(&mut self) {
        let c = self.theme.chrome();
        let s = self.scale;
        let (w, h) = (self.canvas.width, self.canvas.height);
        let top = self.top_inset();
        let bar_h = dp(s, BAR);
        let px = dp(s, 20.0);
        let chips_h = self.home_chips_h();
        // The list.
        // No foot: a new terminal is the + in the bar (the user: not made often).
        // The foot: a field that narrows the list as it is typed in.
        let foot_h = dp(s, 68.0) + self.bottom_inset();
        let mut list_top = top + bar_h + dp(s, 4.0) + chips_h;
        // Not reaching the machine: how to, on the landing page itself (the
        // user: not in Settings, not a red line at the top), above the
        // terminals it still shows, else in the middle (drawn after the
        // top, which is painted again over rows slid under it).
        let card = self.reach_card_h().map(|card_h| Rect { x: dp(s, 12.0), y: list_top + dp(s, 4.0), w: w - dp(s, 24.0), h: card_h });
        let card_room = (list_top, h - foot_h);
        if let Some(c) = card {
            list_top += c.h + dp(s, 12.0);
        }
        let list = Rect { x: 0, y: list_top, w, h: h - list_top - foot_h };
        // A group: its head, its tint (0: none), its mark, its terminals.
        let mut groups: Vec<(String, u32, Option<char>, Vec<u64>)> = Vec::new();
        if let Some(wi) = self.ws_filter.filter(|i| *i < self.workspaces.len()) {
            let ws = &self.workspaces[wi];
            groups.push((ws.name.clone(), ws.tint, Some(ws.mark), ws.panes.iter().copied().filter(|p| self.terms.contains_key(p)).collect()));
        } else {
            let waiting: Vec<u64> = self.terms.iter().filter(|(_, t)| t.waits.is_some()).map(|(id, _)| *id).collect();
            if !waiting.is_empty() {
                groups.push(("Waiting for you".into(), AMBER, None, waiting));
            }
            let recent: Vec<u64> = self.prefs.recent.iter().copied().filter(|r| self.terms.contains_key(r)).take(3).collect();
            if !recent.is_empty() {
                groups.push(("Recent".into(), 0, None, recent));
            }
            groups.extend(self.workspaces.iter().map(|ws| (ws.name.clone(), ws.tint, Some(ws.mark), ws.panes.iter().copied().filter(|p| self.terms.contains_key(p)).collect())));
            let listed: Vec<u64> = self.workspaces.iter().flat_map(|w| w.panes.iter().copied()).collect();
            let mut loose: Vec<u64> = self.terms.keys().copied().filter(|p| !listed.contains(p)).collect();
            loose.sort();
            if !loose.is_empty() {
                groups.push(("Other terminals".into(), 0x8A8F98, None, loose));
            }
        }
        // What the field has: the terminals whose name, folder or workspace has it.
        let q = self.home_q.trim();
        if !q.is_empty() {
            for g in groups.iter_mut() {
                if crate::app::finder::find_in(&g.0, q).is_some() {
                    continue;
                }
                g.3.retain(|&id| {
                    crate::app::finder::find_in(&self.name_of(id), q).is_some()
                        || crate::app::finder::find_in(&self.folder_of(id), q).is_some()
                });
            }
        }
        groups.retain(|g| !g.3.is_empty());
        if groups.is_empty() && self.reach_card_h().is_none() {
            let says = match &self.link {
                Link::Reaching => "Connecting…",
                Link::Down(_) => "Not connected",
                Link::Up => "No terminals yet",
            };
            let tw = self.ty.body.width(says);
            self.canvas.text(&mut self.ty.body, says, ((w - tw) / 2) as f32, list.y + list.h / 3, c.dim, list);
        }
        let row_h = dp(s, 64.0);
        let head_h = dp(s, 44.0);
        let total: i32 = groups.iter().map(|g| head_h + g.3.len() as i32 * row_h).sum::<i32>() + dp(s, 16.0);
        let most = (total - list.h).max(0) as f32;
        self.list_most = most;
        self.list_y = self.list_y.clamp(0.0, most);
        let mut y = list.y - self.list_y as i32;
        for (name, tint, mark, panes) in groups {
            if y + head_h > list.y && y < list.y + list.h {
                let ly = y + head_h - self.ty.label.height - dp(s, 10.0);
                let mut lx = px;
                if let (Some(m), true) = (mark, ly >= list.y) {
                    // The workspace's own mark, as on the desktop's tabs.
                    let ms = dp(s, 16.0);
                    self.glass(m, tint, Rect { x: px - dp(s, 2.0), y: ly + (self.ty.label.height - ms) / 2, w: ms, h: ms }, ms);
                    lx += ms + dp(s, 8.0);
                } else if tint != 0 && ly >= list.y {
                    let tr = dp(s, 8.0);
                    self.canvas.round_fill(Rect { x: px, y: ly + (self.ty.label.height - tr) / 2, w: tr, h: tr }, tr / 2, tint, 255);
                    lx += tr + dp(s, 10.0);
                }
                self.canvas.text_fit(&mut self.ty.label, &name.to_uppercase(), lx, ly, w - lx - px, c.dim, list);
            }
            y += head_h;
            for id in panes {
                if y + row_h > list.y && y < list.y + list.h {
                    let r = Rect { x: dp(s, 10.0), y, w: w - dp(s, 20.0), h: row_h - dp(s, 4.0) };
                    let name = self.name_of(id);
                    let (busy, waits) = self.terms.get(&id).map_or((false, None), |t| (t.busy, t.waits.clone()));
                    let icon = if name.contains("claude") || name.contains("opus") { icons::PROG_CLAUDE } else { icons::TERMINAL };
                    let dot = if waits.is_some() { Some(AMBER) } else { busy.then_some(GREEN) };
                    let under = waits.unwrap_or_else(|| self.folder_of(id));
                    self.panel_row(r, list, icon, &name, &under, false, dot);
                    let tap = Rect { y: r.y.max(list.y), h: (r.y + r.h).min(list.y + list.h) - r.y.max(list.y), ..r };
                    if tap.h > 0 {
                        self.hits.push((tap, Hit::Row(id)));
                    }
                }
                y += row_h;
            }
        }
        // The top again over rows that slid up under it.
        self.canvas.fill(Rect { x: 0, y: 0, w, h: list.y }, self.theme.bg);
        self.draw_home_top();
        if let Some(mut r) = card {
            if self.terms.is_empty() {
                r.y = card_room.0 + (card_room.1 - card_room.0 - r.h) * 2 / 5;
            }
            self.draw_reach_card(r);
        }
        // The field, by the thumb.
        let fy = h - foot_h;
        self.canvas.fill(Rect { x: 0, y: fy, w, h: foot_h }, self.theme.bg);
        let field = Rect { x: dp(s, 16.0), y: fy + dp(s, 10.0), w: w - dp(s, 32.0), h: dp(s, 46.0) };
        self.canvas.round_fill(field, field.h / 2, mix(self.theme.bg, c.text, 22), 255);
        let ib = Rect { x: field.x + dp(s, 14.0), y: field.y, w: dp(s, 20.0), h: field.h };
        self.canvas.icon_in(icons::SEARCH, ib, dp(s, 17.0), c.dim);
        let tx = ib.x + ib.w + dp(s, 10.0);
        let body_h = self.ty.body.height;
        let ty = field.y + (field.h - body_h) / 2;
        let q = self.home_q.clone();
        if q.is_empty() {
            self.canvas.text(&mut self.ty.body, "Filter terminals", (tx + dp(s, 4.0)) as f32, ty, c.dim, field);
            if self.home_q_on {
                self.canvas.fill(Rect { x: tx, y: ty, w: dp(s, 2.0), h: body_h }, c.text);
            }
        } else {
            let used = self.canvas.text_fit(&mut self.ty.body, &q, tx, ty, field.x + field.w - tx - dp(s, 48.0), c.text, field);
            self.canvas.fill(Rect { x: used + dp(s, 1.0), y: ty, w: dp(s, 2.0), h: body_h }, c.text);
            // × clears it.
            let xb = Rect { x: field.x + field.w - dp(s, 44.0), y: field.y, w: dp(s, 40.0), h: field.h };
            self.canvas.icon_in(icons::CLOSE, xb, dp(s, 16.0), c.dim);
            self.hits.push((field, Hit::HomeFilter));
            self.hits.push((xb, Hit::HomeClear));
            return;
        }
        self.hits.push((field, Hit::HomeFilter));
    }

    fn draw_sheet(&mut self) {
        let p = self.sheet.shown();
        if p <= 0.001 {
            return;
        }
        let c = self.theme.chrome();
        let (w, h) = (self.canvas.width, self.canvas.height);
        // A word picked: a bubble by the finger, the terminal left in view.
        if let SheetOf::Pick(pick) = &self.sheet_of {
            let pick = pick.clone();
            let whole = Rect { x: 0, y: 0, w, h };
            self.hits.push((whole, Hit::Scrim));
            return self.draw_bubble(p, &pick);
        }
        self.scrim(p);
        if self.sheet_of == SheetOf::Machines {
            return self.draw_machines(p);
        }
        if self.sheet_of == SheetOf::Workspaces {
            return self.draw_ws_sheet(p);
        }
        if matches!(self.sheet_of, SheetOf::Menu(_)) {
            return self.draw_menu(p);
        }
        self.draw_actions(p, c);
    }

    /// The ⋮ sheet, H2 (the user's pick 2026-12-16): four tiles for what is
    /// done most (Claude's answers when it asks), then rounded groups with
    /// short heads, the text size a stepper in its row, › where a page
    /// follows.
    fn draw_actions(&mut self, p: f32, c: crate::theme::Chrome) {
        let s = self.scale;
        let (w, h) = (self.canvas.width, self.canvas.height);
        let asked = self.current.and_then(|id| self.terms.get(&id)).is_some_and(|t| t.waits.is_some());
        let tiles = if asked { input::TILES_ASKED } else { input::TILES };
        let groups: [(&str, &[input::Act]); 2] = [("THIS TERMINAL", &input::THIS_TERMINAL), ("ELSEWHERE", &input::ELSEWHERE)];
        let (tile_h, row_h, head_h) = (dp(s, 72.0), dp(s, 50.0), self.ty.label.height + dp(s, 18.0));
        let rows: i32 = groups.iter().map(|g| g.1.len() as i32).sum();
        let sh = dp(s, 26.0) + tile_h + dp(s, 8.0) + groups.len() as i32 * head_h + rows * row_h + dp(s, 20.0) + self.bottom_inset();
        let y = h - (p * sh as f32).round() as i32;
        let ground = self.ground();
        let panel = Rect { x: 0, y, w, h: sh + dp(s, 24.0) };
        self.canvas.round_fill(panel, dp(s, 24.0), ground, 255);
        self.hits.push((panel, Hit::Panel));
        let grab = Rect { x: (w - dp(s, 36.0)) / 2, y: y + dp(s, 10.0), w: dp(s, 36.0), h: dp(s, 4.0) };
        self.canvas.round_fill(grab, dp(s, 2.0), mix(ground, c.text, 70), 255);
        // The tiles.
        let pad = dp(s, 14.0);
        let gap = dp(s, 8.0);
        let tw = (w - 2 * pad - 3 * gap) / 4;
        let ty0 = y + dp(s, 26.0);
        let sub_h = self.ty.sub.height;
        for (i, a) in tiles.iter().enumerate() {
            let r = Rect { x: pad + i as i32 * (tw + gap), y: ty0, w: tw, h: tile_h };
            self.canvas.round_fill(r, dp(s, 16.0), mix(ground, c.text, 26), 255);
            let ib = Rect { x: r.x, y: r.y + dp(s, 12.0), w: r.w, h: dp(s, 24.0) };
            self.canvas.icon_in(a.icon(), ib, dp(s, 20.0), c.text);
            let word = a.short();
            let ww = self.ty.sub.width(word);
            self.canvas.text(&mut self.ty.sub, word, (r.x + (r.w - ww) / 2) as f32, r.y + r.h - dp(s, 12.0) - sub_h, c.text, r);
            self.hits.push((r, Hit::Act(*a)));
        }
        let mut gy = ty0 + tile_h + dp(s, 8.0);
        for (head, acts) in groups {
            gy += dp(s, 10.0);
            self.canvas.text(&mut self.ty.label, head, (pad + dp(s, 8.0)) as f32, gy, c.dim, panel);
            gy += self.ty.label.height + dp(s, 8.0);
            let card = Rect { x: pad, y: gy, w: w - 2 * pad, h: acts.len() as i32 * row_h };
            self.canvas.round_fill(card, dp(s, 16.0), mix(ground, c.text, 16), 255);
            for (i, a) in acts.iter().enumerate() {
                let r = Rect { x: card.x, y: card.y + i as i32 * row_h, w: card.w, h: row_h };
                self.action_row(r, *a, c);
            }
            gy += card.h;
        }
    }

    /// A row of a group: its icon, its word, at its end a stepper (the
    /// text size), › (a page follows) or what it is set to.
    fn action_row(&mut self, r: Rect, a: input::Act, c: crate::theme::Chrome) {
        let s = self.scale;
        let ib = Rect { x: r.x + dp(s, 14.0), y: r.y + (r.h - dp(s, 22.0)) / 2, w: dp(s, 22.0), h: dp(s, 22.0) };
        let body_h = self.ty.body.height;
        let sub_h = self.ty.sub.height;
        let (icon, word) = match a {
            input::Act::Larger => (crate::canvas::icons::TEXT_SIZE, "Text size"),
            other => (other.icon(), other.word()),
        };
        self.canvas.icon_in(icon, ib, dp(s, 18.0), c.dim);
        let tx = ib.x + ib.w + dp(s, 14.0);
        self.canvas.text(&mut self.ty.body, word, tx as f32, r.y + (r.h - body_h) / 2, c.text, r);
        match a {
            input::Act::Larger => {
                // A− the step A+, each its own target.
                let bw = dp(s, 40.0);
                let bh = dp(s, 32.0);
                let step = format!("{:+}", self.prefs.text_step).replace("+0", "0");
                let sw = self.ty.sub.width(&step) + dp(s, 16.0);
                let total = bw * 2 + sw;
                let box_ = Rect { x: r.x + r.w - dp(s, 12.0) - total, y: r.y + (r.h - bh) / 2, w: total, h: bh };
                self.canvas.round_fill(box_, dp(s, 10.0), mix(self.ground(), c.text, 34), 255);
                let minus = Rect { x: box_.x, y: box_.y, w: bw, h: bh };
                let plus = Rect { x: box_.x + bw + sw, y: box_.y, w: bw, h: bh };
                for (rr, word) in [(minus, "A−"), (plus, "A+")] {
                    let ww = self.ty.sub.width(word);
                    self.canvas.text(&mut self.ty.sub, word, (rr.x + (rr.w - ww) / 2) as f32, rr.y + (bh - sub_h) / 2, c.text, rr);
                }
                self.canvas.text(&mut self.ty.sub, &step, (box_.x + bw + dp(s, 8.0)) as f32, box_.y + (bh - sub_h) / 2, c.dim, box_);
                self.hits.push((minus, Hit::Act(input::Act::Smaller)));
                self.hits.push((plus, Hit::Act(input::Act::Larger)));
            }
            input::Act::Find | input::Act::Machines | input::Act::Settings => {
                if a == input::Act::Machines {
                    let m = self.machine();
                    let mw = self.ty.sub.width(&m);
                    self.canvas.text(&mut self.ty.sub, &m, (r.x + r.w - dp(s, 40.0) - mw) as f32, r.y + (r.h - sub_h) / 2, c.dim, r);
                }
                let cb = Rect { x: r.x + r.w - dp(s, 34.0), y: r.y, w: dp(s, 22.0), h: r.h };
                self.canvas.icon_in(crate::canvas::icons::CHEVRON_RIGHT, cb, dp(s, 14.0), c.dim);
                self.hits.push((r, Hit::Act(a)));
            }
            _ => self.hits.push((r, Hit::Act(a))),
        }
    }

    /// A word, path or link picked in the terminal: a dark bubble by the
    /// finger (P1 on the canvas, dark as the rest, the user's note), Copy,
    /// Type and, for a link, Open; above the finger, else below it.
    fn draw_bubble(&mut self, p: f32, pick: &Pick) {
        let c = self.theme.chrome();
        let s = self.scale;
        let w = self.canvas.width;
        let mut acts = vec![input::Act::Copy, input::Act::Insert];
        if pick.kind == PickKind::Link {
            acts.push(input::Act::Open);
        }
        let sub_h = self.ty.sub.height;
        let bh = dp(s, 44.0);
        let widths: Vec<i32> = acts.iter().map(|a| self.ty.sub.width(a.short()) + dp(s, 28.0) + if *a == input::Act::Copy { dp(s, 22.0) } else { 0 }).collect();
        let bw: i32 = widths.iter().sum::<i32>() + dp(s, 4.0);
        let (fx, fy) = pick.at;
        let x = (fx - bw / 2).clamp(dp(s, 8.0), (w - bw - dp(s, 8.0)).max(dp(s, 8.0)));
        let above = fy - dp(s, 28.0) - bh;
        let y = if above > self.top_inset() + dp(s, BAR) { above } else { fy + dp(s, 28.0) };
        let alpha = (p.clamp(0.0, 1.0) * 255.0) as u32;
        let ground = mix(self.theme.bg, c.text, 30);
        let bubble = Rect { x, y, w: bw, h: bh };
        // A shadow under it, then its edge and ground.
        let shadow = Rect { x: x - dp(s, 2.0), y: y + dp(s, 3.0), w: bw + dp(s, 4.0), h: bh + dp(s, 4.0) };
        self.canvas.round_fill(shadow, dp(s, 14.0), 0x000000, alpha * 90 / 255);
        self.canvas.round_fill(bubble, dp(s, 12.0), mix(ground, c.text, 30), alpha);
        let inner = Rect { x: x + 1, y: y + 1, w: bw - 2, h: bh - 2 };
        self.canvas.round_fill(inner, dp(s, 11.0), ground, alpha);
        let mut bx = x + dp(s, 2.0);
        for (i, a) in acts.iter().enumerate() {
            let r = Rect { x: bx, y, w: widths[i], h: bh };
            if i > 0 {
                self.canvas.fill(Rect { x: bx, y: y + dp(s, 10.0), w: 1.max(dp(s, 1.0)), h: bh - dp(s, 20.0) }, mix(ground, c.text, 40));
            }
            let mut tx = r.x + dp(s, 14.0);
            if *a == input::Act::Copy {
                let ib = Rect { x: tx, y: r.y, w: dp(s, 16.0), h: r.h };
                self.canvas.icon_in(a.icon(), ib, dp(s, 15.0), c.text);
                tx += dp(s, 22.0);
            }
            self.canvas.text(&mut self.ty.sub, a.short(), tx as f32, r.y + (bh - sub_h) / 2, c.text, r);
            self.hits.push((r, Hit::Act(*a)));
            bx += widths[i];
        }
    }


    /// A word said for a moment ("Copied"), over the bottom.
    fn draw_told(&mut self) {
        let Some((word, at)) = self.told.clone() else { return };
        let age = at.elapsed().as_secs_f32();
        if age > 1.6 {
            self.told = None;
            return;
        }
        let fade = if age > 1.3 { ((1.6 - age) / 0.3).clamp(0.0, 1.0) } else { 1.0 };
        let c = self.theme.chrome();
        let tw = self.ty.body.width(&word);
        let (pw, ph) = (tw + dp(self.scale, 40.0), dp(self.scale, 44.0));
        let y = self.canvas.height - self.bottom_inset() - dp(self.scale, 120.0);
        let pill = Rect { x: (self.canvas.width - pw) / 2, y, w: pw, h: ph };
        self.canvas.round_fill(pill, ph / 2, c.text, (fade * 255.0) as u32);
        let ty = pill.y + (ph - self.ty.body.height) / 2;
        let ink = mix(c.text, self.theme.bg, (fade * 255.0) as u32);
        self.canvas.text(&mut self.ty.body, &word, (pill.x + dp(self.scale, 20.0)) as f32, ty, ink, pill);
    }
}

impl Mobile {
}

/// Shortens `line` toward `width` where it only stretches: runs of three
/// or more spaces inside it (not its indent), and runs of four or more of
/// one rule character, the longest first, each kept at least one long.
/// Where cells went (their place, how many), to move the cursor with them.
pub(super) fn fit_stretch(line: &mut Vec<Cell>, width: usize) -> Vec<(usize, usize)> {
    #[inline(always)]
    fn is_rule(ch: char) -> bool {
        (ch as u32) >= 0xB7 && matches!(ch, '─' | '━' | '═' | '╌' | '┄' | '┈' | '╍' | '┅' | '—' | '·')
    }
    let blank = |c: &Cell| c.ch == ' ' && c.bg.is_none();
    let len = line.len();
    let mut runs: Vec<(usize, usize)> = Vec::new();
    let first_text = line.iter().position(|c| !blank(c)).unwrap_or(len);
    let mut i = first_text;
    while i < len {
        let c = line[i];
        if blank(&c) {
            let mut j = i + 1;
            while j < len && blank(&line[j]) {
                j += 1;
            }
            let n = j - i;
            if n >= 3 && j < len {
                runs.push((i, n));
            }
            i = j;
        } else if is_rule(c.ch) {
            let mut j = i + 1;
            while j < len && line[j].ch == c.ch && line[j].fg == c.fg {
                j += 1;
            }
            let n = j - i;
            if n >= 4 {
                runs.push((i, n));
            }
            i = j;
        } else {
            i += 1;
        }
    }
    if runs.is_empty() {
        return Vec::new();
    }
    let mut excess = len.saturating_sub(width);
    let mut cuts: Vec<(usize, usize)> = Vec::with_capacity(runs.len());
    runs.sort_by(|a, b| b.1.cmp(&a.1));
    for (start, n) in runs {
        if excess == 0 {
            break;
        }
        let k = excess.min(n - 1);
        if k > 0 {
            cuts.push((start + n - k, k));
            excess -= k;
        }
    }
    if cuts.is_empty() {
        return cuts;
    }
    // Single-pass O(N) compaction instead of repeated O(N²) `line.drain(...)`.
    cuts.sort_by_key(|c| c.0);
    let mut write = cuts[0].0;
    let mut read = cuts[0].0 + cuts[0].1;
    for &(at, k) in &cuts[1..] {
        let keep = at - read;
        if keep > 0 {
            line.copy_within(read..at, write);
            write += keep;
        }
        read = at + k;
    }
    if read < len {
        line.copy_within(read..len, write);
        write += len - read;
    }
    line.truncate(write);
    cuts
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cells(s: &str) -> Vec<Cell> {
        s.chars().map(|ch| Cell { ch, ..Default::default() }).collect()
    }

    fn text(l: &[Cell]) -> String {
        l.iter().map(|c| c.ch).collect()
    }

    #[test]
    fn a_rule_is_cut_to_fit() {
        let mut l = cells(&format!("{} woodwind > jot {}", "─".repeat(60), "─".repeat(3)));
        fit_stretch(&mut l, 30);
        assert_eq!(l.len(), 30);
        assert!(text(&l).contains(" woodwind > jot "));
    }

    #[test]
    fn a_box_keeps_its_border_and_text() {
        let mut l = cells(&format!("│ > hello{}│", " ".repeat(80)));
        fit_stretch(&mut l, 20);
        assert_eq!(text(&l).chars().count(), 20);
        assert!(text(&l).starts_with("│ > hello") && text(&l).ends_with('│'));
    }

    #[test]
    fn what_sits_at_the_right_edge_comes_to_the_end() {
        let mut l = cells(&format!("  ~/scripts/jot{}main 3s", " ".repeat(70)));
        fit_stretch(&mut l, 30);
        assert_eq!(text(&l), format!("  ~/scripts/jot{}main 3s", " ".repeat(30 - 15 - 7)));
    }

    #[test]
    fn prose_is_left_to_wrap() {
        let s = "The landing page is working, showing the machine selector and Recent.";
        let mut l = cells(s);
        fit_stretch(&mut l, 30);
        assert_eq!(text(&l), s);
    }
}

impl Mobile {
    /// The landing page's top: the machine, +, search, settings, the
    /// workspace chips; their height. Drawn again over the list after it,
    /// so rows sliding up under it do not show through.
    fn draw_home_top(&mut self) -> i32 {
        let c = self.theme.chrome();
        let s = self.scale;
        let w = self.canvas.width;
        let top = self.top_inset();
        let bar_h = dp(s, BAR);
        let px = dp(s, 20.0);
        // The machine, as a button: its name, ⌄, and how it is.
        let name = self.machine();
        let ty = top + (bar_h - self.ty.title.height) / 2;
        // As the desktop's sidebar has a machine (the user: the badge only
        // where it is meant, most times the icon): its icon in its color,
        // then its name.
        let ms = dp(s, 22.0);
        let (mark, tint) = (self.machine_mark(&name), self.machine_color(&name));
        self.canvas.icon_in(mark, Rect { x: px, y: top + (bar_h - ms) / 2, w: ms, h: ms }, ms, tint);
        let end = self.canvas.text(&mut self.ty.title, &name, (px + ms + dp(s, 10.0)) as f32, ty, c.text, Rect { x: 0, y: top, w, h: bar_h });
        let chev = Rect { x: end + dp(s, 4.0), y: ty, w: dp(s, 20.0), h: self.ty.title.height };
        self.canvas.icon_in(icons::CHEVRON_DOWN, chev, dp(s, 16.0), c.dim);
        let (dot, _) = match &self.link {
            Link::Up => (GREEN, ""),
            Link::Reaching => (AMBER, ""),
            Link::Down(_) => (RED, ""),
        };
        let dr = dp(s, 8.0);
        self.canvas.round_fill(Rect { x: chev.x + chev.w + dp(s, 6.0), y: ty + (self.ty.title.height - dr) / 2, w: dr, h: dr }, dr / 2, dot, 255);
        self.hits.push((Rect { x: 0, y: top, w: chev.x + chev.w + dp(s, 24.0), h: bar_h }, Hit::Machines));
        let b = dp(s, 48.0);
        let set = Rect { x: w - dp(s, 6.0) - b, y: top + (bar_h - b) / 2, w: b, h: b };
        self.canvas.icon_in(icons::SETTINGS, set, dp(s, 22.0), c.text);
        self.hits.push((set, Hit::Act(input::Act::Settings)));
        let find = Rect { x: set.x - b, ..set };
        self.canvas.icon_in(icons::SEARCH, find, dp(s, 22.0), c.text);
        self.hits.push((find, Hit::Title));
        let new = Rect { x: find.x - b, ..find };
        self.canvas.icon_in(icons::PLUS, new, dp(s, 22.0), c.text);
        self.hits.push((new, Hit::Act(input::Act::NewTerminal)));
        // Why it is not connected: in the card on the page (draw_reach_card),
        // not a red line here.
        // The workspaces as chips, by last use, two rows at most.
        self.draw_chips(top + bar_h + dp(s, 2.0))
    }
}
