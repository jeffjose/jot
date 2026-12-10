//! Scroll mode, on Alt P, /scroll and /grep, as less and screen's copy
//! mode: a cursor moved through the pane's scrollback with the keys, the
//! matches of a search lit and stepped through, a selection made and
//! copied, no mouse.
//!
//! j k and the arrows move, h l and 0 $ across; Ctrl U D and Ctrl B F,
//! Space and b, the Page keys by half and whole screens; g and G to the
//! top and the bottom. / types a search (? one that steps the other way),
//! n and N go to the next and the one before. v selects from here, V
//! whole rows; y copies and leaves. Enter copies what is selected and
//! leaves; q or Esc leaves. Any other key is the mode's too: it goes
//! nowhere, and the hint at the bottom of the pane flashes to say how out.

use super::*;
use crate::canvas::{mix, on};

pub struct CopyMode {
    pub pane: PaneId,
    pub x: u16,
    /// The row, counted from the top of the scrollback.
    pub y: u64,
    /// Where the selection started, and whether it takes whole rows.
    pub anchor: Option<(u16, u64)>,
    pub rows: bool,
    /// The find box is the mode's: opened by it, closed with it.
    pub finding: bool,
    /// Keys go to the find box, a search being typed.
    pub typing: bool,
    /// The search was typed after ?: n steps down, N up.
    pub back: bool,
    /// A key the mode has no use for, pressed then: the hint lit.
    pub flash: Option<Instant>,
    /// The cursor to go to the match picked once it is drawn: a search
    /// just made knows where its matches are only then.
    pub seek: bool,
}

/// How long the hint stays lit after a key it has no use for.
const FLASH: Duration = Duration::from_millis(600);

impl App {
    /// Alt P: scroll mode on the pane you are in.
    pub(super) fn open_copy_mode(&mut self) {
        let Some(id) = self.focused() else { return };
        self.open_scroll_mode(id, None);
    }

    /// Scroll mode on pane `id`: with `find`, a search too, its matches
    /// lit and the cursor on the newest; with it empty, the search to be
    /// typed.
    pub(super) fn open_scroll_mode(&mut self, id: PaneId, find: Option<&str>) {
        self.close_copy_mode(false);
        let Some(p) = self.panes.get_mut(&id) else { return };
        let (_, offset, _) = p.term.scrollbar();
        let c = p.term.cursor();
        p.term.clear_selection();
        p.full = true;
        self.copy_mode = Some(CopyMode { pane: id, x: c.x, y: offset + c.y as u64, anchor: None, rows: false, finding: false, typing: false, back: false, flash: None, seek: false });
        match find {
            Some("") => self.scroll_search(false),
            Some(text) => {
                self.find_text(id, text);
                if let Some(c) = &mut self.copy_mode {
                    c.finding = self.find.is_some();
                    c.seek = c.finding;
                }
            }
            None => {}
        }
        self.full = true;
        self.redraw();
    }

    fn close_copy_mode(&mut self, keep: bool) {
        if let Some(c) = self.copy_mode.take() {
            if c.finding {
                self.close_find();
            }
            if let Some(p) = self.panes.get_mut(&c.pane) {
                if !keep {
                    p.term.clear_selection();
                }
                p.term.scroll_to_bottom();
                p.full = true;
            }
        }
        self.full = true;
        self.redraw();
    }

    /// / or ?: the find box, opened or its text selected to type over.
    fn scroll_search(&mut self, back: bool) {
        let Some(id) = self.copy_mode.as_ref().map(|c| c.pane) else { return };
        if self.find.as_ref().is_some_and(|f| f.pane != id) {
            self.close_find();
        }
        if self.focused() == Some(id) {
            self.open_find();
        }
        if let Some(c) = &mut self.copy_mode {
            c.finding = self.find.is_some();
            c.typing = c.finding;
            c.back = back;
        }
    }

    /// The cursor put on the match picked, which the search has scrolled
    /// the view to; if it is not known yet, once the pane is drawn.
    fn scroll_to_match(&mut self) {
        if !self.seek_match() {
            if let Some(c) = &mut self.copy_mode {
                c.seek = c.finding;
            }
        }
        let Some(id) = self.copy_mode.as_ref().map(|c| c.pane) else { return };
        if let Some(p) = self.panes.get_mut(&id) {
            p.full = true;
        }
        self.full = true;
        self.redraw();
    }

    /// The cursor on the match picked, if it is on screen. True when it was.
    fn seek_match(&mut self) -> bool {
        let Some(id) = self.copy_mode.as_ref().map(|c| c.pane) else { return false };
        let Some(p) = self.panes.get(&id) else { return false };
        let (rows, cols) = (p.rows, p.cols);
        let (_, offset, _) = p.term.scrollbar();
        let (_, picked) = self.find_spans(id, rows, cols);
        let Some(s) = picked.first() else { return false };
        let Some(c) = self.copy_mode.as_mut() else { return false };
        c.x = s.x0;
        c.y = offset + s.y as u64;
        c.seek = false;
        true
    }

    /// After a frame: a match that was not on screen yet, gone to now
    /// (once, so a search with none does not draw on and on).
    fn seek_after_draw(&mut self) {
        let Some(id) = self.copy_mode.as_ref().filter(|c| c.seek).map(|c| c.pane) else { return };
        if let Some(c) = &mut self.copy_mode {
            c.seek = false;
        }
        if !self.seek_match() {
            return;
        }
        if let Some(p) = self.panes.get_mut(&id) {
            p.full = true;
        }
        self.full = true;
        self.redraw();
    }

    pub(super) fn copy_mode_key(&mut self, event: &winit::event::KeyEvent) {
        let PhysicalKey::Code(code) = event.physical_key else { return };
        let ctrl = self.mods.control_key();
        let text = event.text.as_deref().unwrap_or("");
        // A search being typed: the keys are the find box's, but Enter
        // and Esc, which come back to moving.
        if self.copy_mode.as_ref().is_some_and(|c| c.typing) {
            match code {
                KeyCode::Enter | KeyCode::NumpadEnter | KeyCode::Escape => {
                    let empty = self.find.as_ref().is_none_or(|f| f.field.text.is_empty());
                    if let Some(c) = &mut self.copy_mode {
                        c.typing = false;
                    }
                    if empty {
                        self.close_find();
                        if let Some(c) = &mut self.copy_mode {
                            c.finding = false;
                        }
                    }
                    self.full = true;
                    return self.redraw();
                }
                _ => {
                    self.find_key(event);
                    return self.scroll_to_match();
                }
            }
        }
        if let ("n" | "N", Some(back)) = (text, self.copy_mode.as_ref().filter(|c| c.finding).map(|c| c.back)) {
            // n: on the way the search went, older for /, newer for ?.
            self.find_step(back == (text == "N"));
            return self.scroll_to_match();
        }
        match (code, text) {
            (_, "/") => return self.scroll_search(false),
            (_, "?") => return self.scroll_search(true),
            _ => {}
        }
        let Some(mut c) = self.copy_mode.take() else { return };
        let Some(p) = self.panes.get_mut(&c.pane) else { return };
        let (total, _, len) = p.term.scrollbar();
        let last = total.saturating_sub(1);
        let cols = p.cols.saturating_sub(1);
        let half = (len / 2).max(1);
        let row_end = |p: &Pane, c: &CopyMode| -> u16 {
            // The last character of the row, if it is on screen.
            let (_, offset, _) = p.term.scrollbar();
            let vy = c.y.checked_sub(offset).map(|v| v as usize);
            vy.and_then(|v| p.lines.get(v)).and_then(|l| l.iter().rposition(|ch| !ch.is_whitespace())).map_or(cols, |i| i as u16)
        };
        match (code, text) {
            (KeyCode::Escape, _) | (_, "q") => {
                self.copy_mode = Some(c);
                return self.close_copy_mode(false);
            }
            // Enter copies only a selection; y copies, and leaves, either way.
            (KeyCode::Enter | KeyCode::NumpadEnter, _) | (_, "y") => {
                let selected = c.anchor.is_some();
                self.copy_mode = Some(c);
                if selected || text == "y" {
                    self.copy(false);
                    self.copy(true);
                }
                return self.close_copy_mode(false);
            }
            (KeyCode::KeyU, _) if ctrl => c.y = c.y.saturating_sub(half),
            (KeyCode::KeyD, _) if ctrl => c.y = (c.y + half).min(last),
            (KeyCode::KeyB, _) if ctrl => c.y = c.y.saturating_sub(len),
            (KeyCode::KeyF, _) if ctrl => c.y = (c.y + len).min(last),
            (KeyCode::PageUp, _) | (_, "b") => c.y = c.y.saturating_sub(len),
            (KeyCode::PageDown, _) | (_, " ") => c.y = (c.y + len).min(last),
            (KeyCode::ArrowLeft, _) | (_, "h") => c.x = c.x.saturating_sub(1),
            (KeyCode::ArrowRight, _) | (_, "l") => c.x = (c.x + 1).min(cols),
            (KeyCode::ArrowUp, _) | (_, "k") => c.y = c.y.saturating_sub(1),
            (KeyCode::ArrowDown, _) | (_, "j") => c.y = (c.y + 1).min(last),
            (KeyCode::Home, _) | (_, "0") => c.x = 0,
            (KeyCode::End, _) | (_, "$") => c.x = row_end(p, &c),
            (_, "g") => c.y = 0,
            (_, "G") => c.y = last,
            (_, "v") => {
                c.anchor = if c.anchor.is_some() && !c.rows { None } else { Some((c.x, c.y)) };
                c.rows = false;
            }
            (_, "V") => {
                c.anchor = if c.anchor.is_some() && c.rows { None } else { Some((c.x, c.y)) };
                c.rows = true;
            }
            // Shift, Ctrl and the like alone: nothing yet.
            (KeyCode::ShiftLeft | KeyCode::ShiftRight | KeyCode::ControlLeft | KeyCode::ControlRight | KeyCode::AltLeft | KeyCode::AltRight | KeyCode::SuperLeft | KeyCode::SuperRight, _) => {
                self.copy_mode = Some(c);
                return;
            }
            // Anything else stays here, and the hint says how out.
            _ => {
                c.flash = Some(Instant::now());
                self.copy_mode = Some(c);
                return self.redraw();
            }
        }
        // The view follows the cursor.
        let (_, offset, len) = p.term.scrollbar();
        if c.y < offset {
            p.term.scroll(-((offset - c.y) as isize));
        } else if c.y >= offset + len {
            p.term.scroll((c.y - (offset + len) + 1) as isize);
        }
        match c.anchor {
            Some((_, ay)) if c.rows => {
                let (top, bottom) = (ay.min(c.y), ay.max(c.y));
                p.term.select_rows((0, top), (cols, bottom));
            }
            Some(a) => p.term.select_rows(a, (c.x, c.y)),
            None => p.term.clear_selection(),
        }
        p.full = true;
        self.copy_mode = Some(c);
        self.full = true;
        self.redraw();
    }

    /// The copy cursor's cell in pane `id`'s view, if it is in copy mode.
    pub(super) fn copy_cursor(&self, id: PaneId) -> Option<(u16, u16)> {
        let c = self.copy_mode.as_ref().filter(|c| c.pane == id)?;
        let (_, offset, len) = self.panes.get(&id)?.term.scrollbar();
        (c.y >= offset && c.y < offset + len).then(|| (c.x, (c.y - offset) as u16))
    }

    /// When the lit hint is to go dark: the window woken then.
    pub(super) fn scroll_tick(&mut self) -> Option<Instant> {
        let at = self.copy_mode.as_ref()?.flash? + FLASH;
        if at <= Instant::now() {
            if let Some(c) = &mut self.copy_mode {
                c.flash = None;
            }
            self.redraw();
            return None;
        }
        Some(at)
    }

    /// The mode's hint, at the bottom right of its pane: what it is, the
    /// keys, and how out. Lit in the accent for a moment after a key it
    /// has no use for.
    pub(super) fn draw_scroll_hint(&mut self) {
        self.seek_after_draw();
        let Some(c) = &self.copy_mode else { return };
        let Some(rect) = self.panes.get(&c.pane).map(|p| p.rect) else { return };
        let lit = c.flash.is_some_and(|at| at.elapsed() < FLASH);
        let (mode, keys) = if c.typing {
            ("FIND", "type, Enter to step through · Esc".to_string())
        } else if c.finding {
            let count = self.find.as_ref().map(|f| (f.search.total(), f.search.picked())).map(|(total, picked)| match (total, picked) {
                (0, _) => "no matches".to_string(),
                (t, Some(i)) => format!("{} of {t}", t - i),
                (t, None) => format!("{t}"),
            });
            ("FIND", format!("{} · n N next · / again · v select · q leave", count.unwrap_or_default()))
        } else {
            ("SCROLL", "j k move · / find · v select · y copy · q leave".to_string())
        };
        let ch = self.cur_theme.chrome();
        let accent = self.cur_accent;
        let scale = self.scale;
        let px = |v: f32| (v * scale).round() as i32;
        let font = &mut self.fonts.small;
        let (mw, kw, h) = (font.width(mode), font.width(&keys), font.height + px(10.0));
        let w = (px(10.0) + mw + px(10.0) + kw + px(10.0)).min(rect.w - px(16.0));
        let r = Rect { x: rect.x + rect.w - w - px(12.0), y: rect.y + rect.h - h - px(10.0), w, h };
        let area = Rect { x: r.x - px(20.0), y: r.y - px(20.0), w: r.w + px(40.0), h: r.h + px(40.0) };
        self.float_save(area);
        let (fill, text, dim) = if lit { (accent, on(accent), mix(accent, on(accent), 190)) } else { (ch.panel, ch.text, ch.dim) };
        self.canvas.panel(r, px(6.0), fill, ch.edge);
        let ty = r.y + (h - self.fonts.small.height) / 2;
        let mx = r.x + px(10.0);
        self.canvas.text(&mut self.fonts.small, mode, mx as f32, ty, if lit { text } else { accent }, r);
        let kx = mx + mw + px(10.0);
        self.canvas.text_fit(&mut self.fonts.small, &keys, kx, ty, (r.x + r.w - px(10.0) - kx).max(0), dim, r);
        self.damage.push(area);
    }
}
