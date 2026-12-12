//! The history under a pane header's ⌄ (H1 on the "jot: not built yet"
//! canvas, 17): a filter at the top (fzf's way: the words in any order,
//! the letters in order with others between), the pane's commands oldest
//! to newest as at the prompt, the newest at the bottom and lit, each with
//! how long it took and when it started; at most SHOWN rows, then it
//! scrolls. The lit row trades those for icons a tooltip names: put at the
//! prompt, edit, copy, output, go to, run again. ↑ goes back in time;
//! Enter runs it again; Tab puts it at the prompt; Ctrl Shift E edits it;
//! Ctrl C copies it; a click on a command scrolls to it; Esc or a click
//! outside closes.

use super::*;
use crate::canvas::{icons, mix};
use crate::field::{Outcome, TextField};
use winit::event::KeyEvent;
use winit::keyboard::{KeyCode, PhysicalKey};

/// How many commands show at once.
const SHOWN: usize = 11;

const GREEN: u32 = 0x3DBB7E;
const RED: u32 = 0xE5484D;

pub(super) struct HistPop {
    pub pane: PaneId,
    /// The chip it hangs from.
    under: Rect,
    field: TextField,
    /// The lit row and the first shown, among the rows as listed (oldest
    /// first); usize::MAX: the newest.
    sel: usize,
    top: usize,
    rect: Rect,
    hits: Vec<(Rect, Hit)>,
    lit: Option<Hit>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Hit {
    Row(usize),
    Act(usize, Act),
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Act {
    Keep,
    Insert,
    Edit,
    Copy,
    Output,
    GoTo,
    Rerun,
}

/// A command listed: its line; running (None) or how it ended; how long
/// it took (or runs); when it started; its place among the pane's blocks.
struct Row {
    cmd: String,
    ok: Option<bool>,
    running: bool,
    took: String,
    when: String,
    block: Option<usize>,
    output: bool,
}

/// When a command started, as a clock: today "13:31", before "Mon 13:31".
pub(in crate::app) fn started(ago: Duration) -> String {
    let at = std::time::SystemTime::now().checked_sub(ago).unwrap_or(std::time::UNIX_EPOCH);
    let secs = at.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as libc::time_t).unwrap_or(0);
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&secs, &mut tm) };
    let hm = format!("{:02}:{:02}", tm.tm_hour, tm.tm_min);
    if ago < Duration::from_secs(12 * 3600) {
        return hm;
    }
    let day = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"].get(tm.tm_wday as usize).copied().unwrap_or("");
    format!("{day} {hm}")
}

impl App {
    /// The chip clicked: its history, under it. Nothing to list: the job's
    /// menu instead (chip.rs).
    pub(super) fn open_histpop(&mut self, id: PaneId, under: Rect) {
        if self.hist_rows(id, "").is_empty() {
            return self.chip_menu(id, under);
        }
        self.close_card();
        self.close_job_card();
        self.histpop = Some(HistPop { pane: id, under, field: TextField::default(), sel: usize::MAX, top: usize::MAX, rect: Rect::default(), hits: Vec::new(), lit: None });
        self.full = true;
        self.redraw();
    }

    pub(super) fn close_histpop(&mut self) {
        if self.histpop.take().is_some() {
            self.full = true;
            self.redraw();
        }
    }

    /// The pane's commands, oldest first, those `filter` matches.
    fn hist_rows(&self, id: PaneId, filter: &str) -> Vec<Row> {
        let Some(p) = self.panes.get(&id) else { return Vec::new() };
        let short = |c: &str| commands::without_cd(c).trim().to_string();
        let keep = |c: &str| filter.trim().is_empty() || crate::palette::score(c, filter, true).is_some();
        let mut rows = Vec::new();
        for (i, b) in p.shell.blocks.iter().enumerate() {
            let cmd = short(&b.command);
            if cmd.is_empty() || !keep(&cmd) {
                continue;
            }
            let took = if b.took.as_millis() < 100 { String::new() } else { commands::short_time(b.took) };
            rows.push(Row { cmd, ok: Some(b.exit.is_none_or(|e| e == 0)), running: false, took, when: started(b.at.elapsed() + b.took), block: Some(i), output: b.end > b.row });
        }
        // A shell without marks: the lines typed at its prompt, each once.
        if p.shell.blocks.is_empty() {
            let mut seen: Vec<String> = Vec::new();
            for cmd in p.shell.history.iter().rev() {
                let cmd = short(cmd);
                if !cmd.is_empty() && keep(&cmd) && !seen.contains(&cmd) {
                    seen.push(cmd);
                }
            }
            rows.extend(seen.into_iter().rev().map(|cmd| Row { cmd, ok: None, running: false, took: String::new(), when: "≈".into(), block: None, output: false }));
        }
        // What runs now, last.
        if let Some((since, _, cmd)) = p.shell.running.as_ref().filter(|_| !p.shell.at_prompt) {
            let cmd = short(cmd);
            if keep(&cmd) {
                rows.push(Row { cmd, ok: None, running: true, took: jobrow::clock(since.elapsed()), when: "now".into(), block: None, output: true });
            }
        }
        rows
    }

    /// What a row's action does.
    fn hist_do(&mut self, row: usize, act: Act) {
        let Some(h) = self.histpop.as_ref() else { return };
        let id = h.pane;
        let rows = self.hist_rows(id, &h.field.string());
        let Some(r) = rows.get(row) else { return };
        let (cmd, block, running) = (r.cmd.clone(), r.block, r.running);
        self.close_histpop();
        match act {
            Act::Keep => {
                self.qbar_keep(id, &cmd, true);
                self.toast("Kept on the quick bar", &cmd, None, None);
            }
            Act::Insert => {
                // What is typed there replaced by it, not run: to change, then
                // Enter.
                if self.pane_waiting(id) {
                    if let Some(p) = self.panes.get(&id) {
                        let mut bytes = vec![0x15];
                        bytes.extend(p.term.encode_paste(&cmd));
                        p.pty.write(&bytes);
                    }
                    self.set_focus(id);
                }
            }
            Act::Edit => {
                let busy = !self.pane_waiting(id);
                self.open_editor_with(id, &cmd, busy);
            }
            Act::Copy => {
                self.clip_set(cmd, false);
                self.toast("Copied", "", None, None);
            }
            Act::Output if running => self.copy_job_output(id),
            Act::Output => {
                if let Some(i) = block {
                    self.copy_block_output(id, i);
                }
            }
            Act::GoTo => {
                if let Some(i) = block {
                    self.go_to_block(id, i);
                }
            }
            Act::Rerun => self.run_or_queue(id, cmd),
        }
    }

    pub(super) fn histpop_key(&mut self, event: &KeyEvent) {
        let PhysicalKey::Code(code) = event.physical_key else { return };
        let (ctrl, shift) = (self.mods.control_key(), self.mods.shift_key());
        let Some(h) = self.histpop.as_ref() else { return };
        let n = {
            let (id, f) = (h.pane, h.field.string());
            self.hist_rows(id, &f).len()
        };
        let h = self.histpop.as_mut().unwrap();
        let sel = h.sel.min(n.saturating_sub(1));
        match code {
            KeyCode::Escape => return self.close_histpop(),
            KeyCode::ArrowDown => h.sel = (sel + 1).min(n.saturating_sub(1)),
            KeyCode::ArrowUp => h.sel = sel.saturating_sub(1),
            KeyCode::PageUp => h.sel = sel.saturating_sub(SHOWN),
            KeyCode::PageDown => h.sel = (sel + SHOWN).min(n.saturating_sub(1)),
            KeyCode::Enter | KeyCode::NumpadEnter => return self.hist_do(sel, Act::Rerun),
            KeyCode::Tab => return self.hist_do(sel, Act::Insert),
            KeyCode::KeyE if ctrl && shift => return self.hist_do(sel, Act::Edit),
            KeyCode::KeyC if ctrl && h.field.anchor.is_none() => return self.hist_do(sel, Act::Copy),
            _ => {
                let pasted = if ctrl && code == KeyCode::KeyV { self.clip_get(false) } else { None };
                let h = self.histpop.as_mut().unwrap();
                if h.field.key(code, self.mods, event.text.as_deref(), &mut || pasted.clone(), &mut |_| {}) == Outcome::Changed {
                    // Narrowed: the newest that is left, lit.
                    h.sel = usize::MAX;
                    h.top = usize::MAX;
                }
            }
        }
        self.full = true;
        self.redraw();
    }

    /// A press while it is up: its row or action done; outside, it closes.
    pub(super) fn histpop_click(&mut self) {
        let (x, y) = self.pointer;
        let Some(h) = self.histpop.as_ref() else { return };
        if !h.rect.contains(x, y) {
            return self.close_histpop();
        }
        match h.hits.iter().find(|(r, _)| r.contains(x, y)).map(|(_, hit)| *hit) {
            Some(Hit::Row(i)) => self.hist_do(i, Act::GoTo),
            Some(Hit::Act(i, a)) => self.hist_do(i, a),
            None => {}
        }
    }

    pub(super) fn histpop_hover(&mut self, x: i32, y: i32) {
        let Some(h) = self.histpop.as_mut() else { return };
        let lit = h.hits.iter().find(|(r, _)| r.contains(x, y)).map(|(_, hit)| *hit);
        if lit != h.lit {
            h.lit = lit;
            // The pointer on a command makes it the lit one, its icons on it.
            if let Some(Hit::Row(i)) = lit {
                h.sel = i;
            }
            self.full = true;
            self.redraw();
        }
    }

    pub(super) fn histpop_wheel(&mut self, lines: isize) {
        let Some(h) = self.histpop.as_ref() else { return };
        let n = self.hist_rows(h.pane, &h.field.string()).len();
        let h = self.histpop.as_mut().unwrap();
        let top = h.top.min(n.saturating_sub(SHOWN));
        h.top = (top as isize + lines.signum()).clamp(0, n.saturating_sub(SHOWN) as isize) as usize;
        // The lit one kept in view as it scrolls.
        let sel = h.sel.min(n.saturating_sub(1));
        h.sel = sel.clamp(h.top, (h.top + SHOWN).min(n).saturating_sub(1));
        self.full = true;
        self.redraw();
    }

    pub(super) fn draw_histpop(&mut self) {
        let Some(h) = self.histpop.as_ref() else { return };
        let (id, filter, under) = (h.pane, h.field.string(), h.under);
        let rows = self.hist_rows(id, &filter);
        let c = self.cur_theme.chrome();
        let scale = self.scale;
        let px = move |v: f32| (v * scale).round() as i32;
        let (uh, sh, mh) = (self.fonts.ui.height, self.fonts.small.height, self.fonts.mono.height);
        let (row_h, head_h, foot_h) = (px(26.0), px(38.0), px(30.0));
        let n = rows.len();
        // The lit one: the newest at first; kept in view.
        let h = self.histpop.as_mut().unwrap();
        h.sel = h.sel.min(n.saturating_sub(1));
        let max_top = n.saturating_sub(SHOWN);
        h.top = h.top.min(max_top);
        if h.sel < h.top {
            h.top = h.sel;
        }
        if h.sel >= h.top + SHOWN {
            h.top = h.sel + 1 - SHOWN;
        }
        let (sel, top, lit) = (h.sel, h.top, h.lit);
        let shown = n.saturating_sub(top).min(SHOWN);
        let waiting = self.pane_waiting(id);
        let w = px(520.0).min(self.canvas.width - px(16.0));
        let list_h = shown.max(1) as i32 * row_h + px(8.0);
        let rh = head_h + list_h + foot_h;
        let x = (under.x + under.w - w).clamp(px(8.0), (self.canvas.width - w - px(8.0)).max(px(8.0)));
        let y = (under.y + under.h + px(4.0)).min((self.canvas.height - rh - px(8.0)).max(0));
        let r = Rect { x, y, w, h: rh };
        let s = px(18.0);
        self.float_save(Rect { x: r.x - s, y: r.y - s, w: r.w + 2 * s, h: r.h + 2 * s });
        self.canvas.panel(r, px(10.0), c.panel, c.edge);
        let mut hits = Vec::new();
        // The filter, and how many it keeps.
        let pad = px(12.0);
        let ih = px(16.0);
        self.canvas.icon_in(icons::SEARCH, Rect { x: r.x + pad, y: r.y + (head_h - ih) / 2, w: ih, h: ih }, ih, c.dim);
        let fx = r.x + pad + ih + px(8.0);
        let fy = r.y + (head_h - uh) / 2;
        let count = if n == 1 { "1 command".to_string() } else { format!("{n} commands") };
        let cw = self.fonts.small.width(&count);
        self.canvas.text(&mut self.fonts.small, &count, (r.x + r.w - pad - cw) as f32, r.y + (head_h - sh) / 2, c.dim, r);
        let field_clip = Rect { x: fx, y: r.y, w: (r.x + r.w - pad - cw - px(8.0) - fx).max(0), h: head_h };
        if filter.is_empty() {
            self.canvas.text(&mut self.fonts.ui, "Filter", fx as f32, fy, c.faint, field_clip);
        }
        if let Some(h) = self.histpop.as_ref() {
            h.field.draw(&mut self.canvas, &mut self.fonts.ui, fx, fy, c.text, mix(self.cur_accent, c.panel, 140), true, field_clip);
        }
        self.canvas.fill(Rect { x: r.x + px(1.0), y: r.y + head_h, w: r.w - px(2.0), h: 1 }, c.edge);
        // The commands, oldest to newest.
        let list = Rect { x: r.x, y: r.y + head_h + 1, w: r.w, h: list_h - 1 };
        let mut ty = list.y + px(4.0);
        if rows.is_empty() {
            self.canvas.text(&mut self.fonts.ui, "No command has that", (r.x + pad) as f32, ty + (row_h - uh) / 2, c.faint, r);
        }
        let took_w = px(58.0);
        let when_w = self.fonts.small.width("Mon 00:00").max(px(40.0));
        let scroll_w = if n > SHOWN { px(8.0) } else { 0 };
        for (k, row) in rows.iter().enumerate().skip(top).take(SHOWN) {
            let rr = Rect { x: r.x + px(6.0), y: ty, w: r.w - px(12.0) - scroll_w, h: row_h };
            if k == sel {
                self.canvas.round_fill(rr, px(6.0), mix(c.panel, c.text, 30), 255);
            }
            // How it went: running, ✓ green, ✗ red.
            let mw = px(12.0);
            let mark = Rect { x: rr.x + px(8.0), y: rr.y + (row_h - mw) / 2, w: mw, h: mw };
            match (row.running, row.ok) {
                (true, _) => self.canvas.round_fill(Rect { x: mark.x + px(2.0), y: mark.y + px(2.0), w: px(8.0), h: px(8.0) }, px(4.0), c.text, 255),
                (_, Some(true)) => self.canvas.icon_in(icons::CHECK, mark, mw, mix(c.dim, GREEN, 210)),
                (_, Some(false)) => self.canvas.icon_in(icons::CLOSE, mark, mw, mix(c.dim, RED, 220)),
                _ => {}
            }
            let tx = mark.x + mw + px(10.0);
            // The lit one: its actions where its columns were (only what it
            // has: a line typed has no output or place, what runs has no
            // place yet and is not to run again or put at a prompt).
            let edge = if k == sel {
                let acts: Vec<Act> = [Act::Keep, Act::Insert, Act::Edit, Act::Copy, Act::Output, Act::GoTo, Act::Rerun]
                    .into_iter()
                    .filter(|a| match a {
                        Act::Insert => waiting && !row.running,
                        Act::Output => row.output,
                        Act::GoTo => row.block.is_some(),
                        Act::Rerun => !row.running,
                        Act::Edit | Act::Copy | Act::Keep => true,
                    })
                    .collect();
                let (bw, iw) = (px(24.0), px(16.0));
                let mut ax = rr.x + rr.w - px(2.0) - bw * acts.len() as i32;
                let edge = ax;
                for a in acts {
                    let br = Rect { x: ax, y: rr.y + (row_h - px(22.0)) / 2, w: bw, h: px(22.0) };
                    let on = lit == Some(Hit::Act(k, a));
                    if on {
                        self.canvas.round_fill(br, px(5.0), mix(c.panel, c.text, 60), 255);
                    }
                    let icon = match a {
                        Act::Keep => icons::PIN,
                        Act::Insert => icons::ARROW_DOWN,
                        Act::Edit => icons::PENCIL,
                        Act::Copy => icons::COPY,
                        Act::Output => icons::FILE,
                        Act::GoTo => icons::EYE,
                        Act::Rerun => icons::RESTART,
                    };
                    self.canvas.icon_in(icon, Rect { x: br.x + (bw - iw) / 2, y: br.y + (br.h - iw) / 2, w: iw, h: iw }, iw, if on { c.text } else { mix(c.dim, c.text, 120) });
                    hits.push((br, Hit::Act(k, a)));
                    ax += bw;
                }
                edge
            } else {
                // How long, then when.
                let wx = rr.x + rr.w - px(8.0);
                let ww = self.fonts.small.width(&row.when);
                self.canvas.text(&mut self.fonts.small, &row.when, (wx - ww) as f32, rr.y + (row_h - sh) / 2, c.faint, rr);
                let tw = self.fonts.small.width(&row.took);
                let tink = if row.running { c.text } else { c.dim };
                self.canvas.text(&mut self.fonts.small, &row.took, (wx - when_w - px(10.0) - tw) as f32, rr.y + (row_h - sh) / 2, tink, rr);
                wx - when_w - px(10.0) - took_w
            };
            self.canvas.text_fit(&mut self.fonts.mono, &row.cmd, tx, rr.y + (row_h - mh) / 2, (edge - px(8.0) - tx).max(0), c.text, rr);
            hits.push((rr, Hit::Row(k)));
            ty += row_h;
        }
        // More than it shows: a thin bar at the right.
        if n > SHOWN {
            let track = Rect { x: r.x + r.w - px(7.0), y: list.y + px(4.0), w: px(4.0), h: list.h - px(8.0) };
            self.canvas.round_fill(track, px(2.0), mix(c.panel, c.text, 18), 255);
            let th = (track.h as f32 * SHOWN as f32 / n as f32).round().max(px(16.0) as f32) as i32;
            let ty = track.y + ((track.h - th) as f32 * top as f32 / max_top.max(1) as f32).round() as i32;
            self.canvas.round_fill(Rect { x: track.x, y: ty, w: track.w, h: th }, px(2.0), mix(c.panel, c.text, 70), 255);
        }
        // The keys.
        let fy = r.y + r.h - foot_h;
        self.canvas.fill(Rect { x: r.x + px(1.0), y: fy, w: r.w - px(2.0), h: 1 }, c.edge);
        let keys = if waiting { "Enter run · Tab to prompt · Ctrl Shift E edit · Ctrl Shift O all, in Tools" } else { "Enter queue · Ctrl Shift E edit · Ctrl Shift O all, in Tools" };
        self.canvas.text(&mut self.fonts.small, keys, (r.x + pad) as f32, fy + (foot_h - sh) / 2, c.faint, r);
        if let Some(h) = self.histpop.as_mut() {
            h.rect = r;
            h.hits = hits;
        }
        self.damage.push(Rect { x: r.x - s, y: r.y - s, w: r.w + 2 * s, h: r.h + 2 * s });
        // In from 6 px above, fading (appear.rs).
        self.appear_float("histpop", Rect { x: r.x - s, y: r.y - s, w: r.w + 2 * s, h: r.h + 2 * s }, 0, -6);
    }
}

impl App {
    /// What an action under the pointer does, for its tooltip.
    pub(super) fn histpop_tip(&self) -> Option<(Rect, String)> {
        let h = self.histpop.as_ref()?;
        let (x, y) = self.pointer;
        let (r, a) = h.hits.iter().find_map(|(r, hit)| match hit {
            Hit::Act(_, a) if r.contains(x, y) => Some((*r, *a)),
            _ => None,
        })?;
        let words = match a {
            Act::Keep => "Keep on the quick bar",
            Act::Insert => "Put at the prompt  ·  Tab",
            Act::Edit => "Edit  ·  Ctrl Shift E",
            Act::Copy => "Copy the command  ·  Ctrl C",
            Act::Output => "Copy its output",
            Act::GoTo => "Scroll to it",
            Act::Rerun => "Run it again  ·  Enter",
        };
        Some((r, words.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::started;
    use std::time::Duration;

    /// Today a clock; longer ago, its day too.
    #[test]
    fn when_a_command_started() {
        assert_eq!(started(Duration::from_secs(60)).len(), 5);
        assert!(started(Duration::from_secs(3 * 86_400)).contains(' '));
    }
}
