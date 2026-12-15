//! A file dropped on a pane at a prompt, still on its way ("jot: remote
//! panes", boards 6 to 8, C1): its path typed at once (as soon as its name
//! where it lands is known), with a ghost chip over it, a thin green ring
//! filling with how far along it is, its name and the number. Drop another
//! while the first comes: each has its own. Enter in that pane waits until
//! all of them are there, then goes (Enter again: now; Esc or Ctrl C: it
//! waits no longer). In a program on the whole screen (vim) nothing is
//! typed until all of it has come, as before.

use super::*;
use std::collections::HashSet;

/// A path typed for a file still coming: where it was typed (its first
/// cell, from the scrollback's top) and as what (quoted as the shell
/// needs).
pub(super) struct Ghost {
    pub transfer: u64,
    pub pane: PaneId,
    pub word: String,
    pub at: (u64, u16),
    /// Failed: shown with the danger mark a moment, then gone.
    pub failed: Option<Instant>,
}

#[derive(Default)]
pub(super) struct Ghosts {
    pub list: Vec<Ghost>,
    /// Panes whose Enter waits for their ghosts.
    pub held: HashSet<PaneId>,
}

impl App {
    /// The path of transfer `t` typed now at pane `on`'s cursor (a space
    /// before it when a word is right there), and its ghost kept.
    pub(super) fn type_ghost(&mut self, transfer: u64, on: PaneId, path: &str) {
        let Some(p) = self.panes.get(&on) else { return };
        let (x, row) = p.term.cursor_now();
        let joined = {
            let mut chars = Vec::new();
            p.term.screen_row_chars(row, p.cols, &mut chars);
            x > 0 && chars.get(x as usize - 1).is_some_and(|c| !c.is_whitespace() && *c != '\0')
        };
        let word = super::transfers::shell_word(path);
        let typed = if joined { format!(" {word}") } else { word.clone() };
        let Some(p) = self.panes.get(&on) else { return };
        p.pty.write(&p.term.encode_paste(&typed));
        // Where it starts: after the space, wrapped at the pane's edge.
        let cols = p.cols.max(1) as u64;
        let start = x as u64 + joined as u64;
        let at = (row + start / cols, (start % cols) as u16);
        self.ghosts.list.push(Ghost { transfer, pane: on, word, at, failed: None });
        if let Some(p) = self.panes.get_mut(&on) {
            p.full = true;
        }
    }

    /// Whether pane `id` has a file still coming in a ghost.
    fn ghost_pending(&self, id: PaneId) -> bool {
        self.ghosts.list.iter().any(|g| g.pane == id && g.failed.is_none())
    }

    /// A key in pane `id`, before its program has it: Enter waits while a
    /// ghost there is still coming (true: taken); Enter again goes now;
    /// Esc or Ctrl C, it waits no longer.
    pub(super) fn ghost_key(&mut self, id: PaneId, code: KeyCode, mods: ModifiersState) -> bool {
        if !self.ghost_pending(id) {
            return false;
        }
        let plain = !mods.control_key() && !mods.alt_key() && !mods.shift_key() && !mods.super_key();
        match code {
            KeyCode::Enter | KeyCode::NumpadEnter if plain => {
                if self.ghosts.held.remove(&id) {
                    // Pressed again: now.
                    return false;
                }
                self.ghosts.held.insert(id);
                self.full = true;
                if let Some(p) = self.panes.get_mut(&id) {
                    p.full = true;
                }
                self.redraw();
                true
            }
            KeyCode::Escape => {
                self.ghosts.held.remove(&id);
                false
            }
            KeyCode::KeyC if mods.control_key() => {
                self.ghosts.held.remove(&id);
                false
            }
            _ => false,
        }
    }

    /// The transfers moved on: a ghost of one done goes (the path stays as
    /// typed), one failed shows it a moment; a pane none of whose ghosts
    /// is coming now has its Enter, if it was waiting.
    pub(super) fn ghosts_tick(&mut self, done: &[u64], failed: &[u64]) {
        let now = Instant::now();
        for g in self.ghosts.list.iter_mut().filter(|g| failed.contains(&g.transfer) && g.failed.is_none()) {
            g.failed = Some(now);
        }
        let panes: Vec<PaneId> = self.ghosts.list.iter().filter(|g| done.contains(&g.transfer) || g.failed.is_some_and(|f| now.duration_since(f) >= Duration::from_secs(4))).map(|g| g.pane).collect();
        self.ghosts.list.retain(|g| !done.contains(&g.transfer) && !g.failed.is_some_and(|f| now.duration_since(f) >= Duration::from_secs(4)));
        for id in panes {
            if let Some(p) = self.panes.get_mut(&id) {
                p.full = true;
            }
        }
        // All there: the Enter that waited goes. (One failed: it waits no
        // longer, and nothing is run on a file that is not there.)
        let held: Vec<PaneId> = self.ghosts.held.iter().copied().collect();
        for id in held {
            let failed_here = self.ghosts.list.iter().any(|g| g.pane == id && g.failed.is_some());
            if failed_here {
                self.ghosts.held.remove(&id);
            } else if !self.ghost_pending(id) {
                self.ghosts.held.remove(&id);
                if let Some(p) = self.panes.get(&id) {
                    p.pty.write(b"\r");
                }
            }
        }
    }

    /// Whether pane `id`'s Enter is waiting (for its header).
    pub(super) fn enter_waits(&self, id: PaneId) -> bool {
        self.ghosts.held.contains(&id)
    }

    /// Where ghost `g`'s path is on its pane's screen now, a span a row:
    /// where it was typed if it is still there, else where it is on the rows
    /// round the cursor (the line edited before it); none when it is gone.
    fn ghost_cells(p: &Pane, g: &Ghost) -> Option<Vec<(u64, u16, u16)>> {
        let word: Vec<char> = g.word.chars().collect();
        if word.is_empty() {
            return None;
        }
        let cols = p.cols.max(1);
        let mut chars = Vec::new();
        let read = |row: u64, chars: &mut Vec<char>| p.term.screen_row_chars(row, cols, chars);
        // The rows round where it was typed and the cursor, as one line.
        let (_, cursor_row) = p.term.cursor_now();
        let first = g.at.0.min(cursor_row).saturating_sub(2);
        let last = g.at.0.max(cursor_row) + 2;
        let mut flat: Vec<(char, u64, u16)> = Vec::new();
        for row in first..=last {
            read(row, &mut chars);
            for x in 0..cols {
                flat.push((chars.get(x as usize).copied().filter(|c| *c != '\0').unwrap_or(' '), row, x));
            }
        }
        let starts: Vec<usize> = (0..flat.len().saturating_sub(word.len() - 1)).filter(|&i| flat[i..i + word.len()].iter().map(|c| c.0).eq(word.iter().copied())).collect();
        // Where it was typed, else the nearest to it.
        let typed_at = flat.iter().position(|c| c.1 == g.at.0 && c.2 == g.at.1);
        let i = match typed_at {
            Some(t) => *starts.iter().min_by_key(|s| (**s as i64 - t as i64).abs())?,
            None => *starts.first()?,
        };
        let mut spans: Vec<(u64, u16, u16)> = Vec::new();
        for &(_, row, x) in &flat[i..i + word.len()] {
            match spans.last_mut() {
                Some(s) if s.0 == row && s.2 + 1 == x => s.2 = x,
                _ => spans.push((row, x, x)),
            }
        }
        Some(spans)
    }

    /// Pane `id`'s ghosts, over its text: a chip on the path's cells, a thin
    /// green ring filling as it comes, the file's name and how far, the
    /// danger mark for one that failed. (Its fonts are the pane's here.)
    pub(super) fn draw_ghosts(&mut self, id: PaneId) {
        let Some(p) = self.panes.get(&id) else { return };
        if p.term.alt_screen() {
            return;
        }
        let (cw, ch) = (self.fonts.cell_w, self.fonts.cell_h);
        let (_, offset, len) = p.term.scrollbar();
        let content = p.content;
        let progress: Vec<(u64, u8, String)> = self.transfers.list.lock().map(|l| l.iter().map(|t| (t.id, t.pct.unwrap_or(0), t.name.clone())).collect()).unwrap_or_default();
        let mut boxes: Vec<(Vec<Rect>, u8, String, bool)> = Vec::new();
        for g in self.ghosts.list.iter().filter(|g| g.pane == id) {
            let Some(spans) = Self::ghost_cells(p, g) else { continue };
            let rects: Vec<Rect> = spans
                .iter()
                .filter(|(row, ..)| *row >= offset && *row < offset + len)
                .map(|&(row, x0, x1)| Rect { x: content.x + x0 as i32 * cw, y: content.y + (row - offset) as i32 * ch, w: (x1 - x0 + 1) as i32 * cw, h: ch })
                .collect();
            if rects.is_empty() {
                continue;
            }
            let (pct, name) = progress.iter().find(|t| t.0 == g.transfer).map(|t| (t.1, t.2.clone())).unwrap_or((0, String::new()));
            boxes.push((rects, pct, name, g.failed.is_some()));
        }
        let c = self.cur_theme.chrome();
        let green = 0x3DDC84;
        let (pad, r) = (self.px(2.0), self.px(4.0));
        for (rects, pct, name, failed) in boxes {
            for rr in &rects {
                let b = Rect { x: rr.x - pad, y: rr.y + 1, w: rr.w + 2 * pad, h: rr.h - 2 };
                self.canvas.round_fill(b, r, mix(c.panel, c.text, 44), 255);
                self.canvas.ring(b, r, 1, mix(c.panel, c.text, 90));
            }
            // In the first row's room: the ring, the name, the number.
            let b = rects[0];
            let d = (ch - self.px(6.0)).max(self.px(8.0)) as f32;
            let (cx, cy) = (b.x as f32 + self.px(2.0) as f32 + d / 2.0, (b.y + ch / 2) as f32);
            if failed {
                let s = d as i32;
                self.canvas.icon_in(crate::canvas::icons::DANGER, Rect { x: b.x + self.px(2.0), y: b.y + (ch - s) / 2, w: s, h: s }, s, 0xE5484D);
            } else {
                // A thin ring: its track, then the part done, as dots round it.
                let (rad, dot) = (d / 2.0 - 0.8, (self.scale * 0.9).max(0.8));
                let steps = 72;
                for i in 0..steps {
                    let a = i as f32 / steps as f32;
                    let ang = a * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
                    let color = if a * 100.0 < pct as f32 { green } else { mix(c.panel, c.text, 120) };
                    self.canvas.disc(cx + rad * ang.cos(), cy + rad * ang.sin(), dot, color);
                }
            }
            let words_x = b.x + self.px(2.0) + d as i32 + self.px(6.0);
            let num = if failed { String::new() } else { format!("{pct}%") };
            let num_w = self.fonts.mono.width(&num);
            let room = b.x + b.w - words_x - num_w - self.px(8.0);
            let ty = b.y + (ch - self.fonts.mono.height) / 2;
            if room > cw * 3 {
                self.canvas.text_fit(&mut self.fonts.mono, &name, words_x, ty, room, c.text, b);
            }
            let nx = b.x + b.w - num_w - self.px(2.0);
            if nx > words_x {
                self.canvas.text(&mut self.fonts.mono, &num, nx as f32, ty, green, b);
            }
            for rr in rects {
                self.damage.push(Rect { x: rr.x - pad, y: rr.y, w: rr.w + 2 * pad, h: rr.h });
            }
        }
    }
}
