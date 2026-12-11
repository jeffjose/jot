//! The history under a pane header's ⌄ (A on the "jot: not built yet"
//! canvas, the mock on the pane header canvas): a filter at the top, the
//! pane's commands newest first, the lit one's actions on a row under it
//! (Copy, Output, Go to, Rerun), the keys at the foot. Typing filters; ↑ ↓
//! move; Enter runs it again; Ctrl C copies it; a click on a command
//! scrolls to it; Esc or a click outside closes.

use super::*;
use crate::canvas::icons;
use crate::field::{Outcome, TextField};
use winit::event::KeyEvent;
use winit::keyboard::{KeyCode, PhysicalKey};

/// How many commands show at once.
const SHOWN: usize = 10;

pub(super) struct HistPop {
    pub pane: PaneId,
    /// The chip it hangs from.
    under: Rect,
    field: TextField,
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
    Copy,
    Output,
    GoTo,
    Rerun,
}

/// A command listed: its line; running (None) or how it ended; how long;
/// how long ago; its place among the pane's blocks.
struct Row {
    cmd: String,
    ok: Option<bool>,
    running: bool,
    right: String,
    block: Option<usize>,
    output: bool,
}

impl App {
    /// The chip clicked: its history, under it. Nothing to list: the job's
    /// menu instead (chip.rs).
    pub(super) fn open_histpop(&mut self, id: PaneId, under: Rect) {
        if self.hist_rows(id, "").is_empty() {
            return self.chip_menu(id, under);
        }
        self.close_card();
        self.histpop = Some(HistPop { pane: id, under, field: TextField::default(), sel: 0, top: 0, rect: Rect::default(), hits: Vec::new(), lit: None });
        self.full = true;
        self.redraw();
    }

    pub(super) fn close_histpop(&mut self) {
        if self.histpop.take().is_some() {
            self.full = true;
            self.redraw();
        }
    }

    /// The pane's commands, newest first, those with `filter` in them.
    fn hist_rows(&self, id: PaneId, filter: &str) -> Vec<Row> {
        let Some(p) = self.panes.get(&id) else { return Vec::new() };
        let short = |c: &str| commands::without_cd(c).trim().to_string();
        let want = filter.to_lowercase();
        let keep = |c: &str| want.is_empty() || c.to_lowercase().contains(&want);
        let mut rows = Vec::new();
        if let Some((since, _, cmd)) = p.shell.running.as_ref().filter(|_| !p.shell.at_prompt) {
            let cmd = short(cmd);
            if keep(&cmd) {
                rows.push(Row { cmd, ok: None, running: true, right: jobrow::clock(since.elapsed()), block: None, output: true });
            }
        }
        for (i, b) in p.shell.blocks.iter().enumerate().rev() {
            let cmd = short(&b.command);
            if cmd.is_empty() || !keep(&cmd) {
                continue;
            }
            let took = if b.took.as_millis() < 100 { String::new() } else { format!("{} · ", commands::short_time(b.took)) };
            rows.push(Row { cmd, ok: Some(b.exit.is_none_or(|e| e == 0)), running: false, right: format!("{took}{}", super::chip::ago(b.at.elapsed())), block: Some(i), output: b.end > b.row });
        }
        // A shell without marks: the lines typed at its prompt.
        if p.shell.blocks.is_empty() {
            for cmd in p.shell.history.iter().rev() {
                let cmd = short(cmd);
                if !cmd.is_empty() && keep(&cmd) && !rows.iter().any(|r| r.cmd == cmd) {
                    rows.push(Row { cmd, ok: None, running: false, right: "≈".into(), block: None, output: false });
                }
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
        let ctrl = self.mods.control_key();
        let Some(h) = self.histpop.as_mut() else { return };
        let n = {
            let (id, f) = (h.pane, h.field.string());
            self.hist_rows(id, &f).len()
        };
        let h = self.histpop.as_mut().unwrap();
        match code {
            KeyCode::Escape => return self.close_histpop(),
            KeyCode::ArrowDown => h.sel = (h.sel + 1).min(n.saturating_sub(1)),
            KeyCode::ArrowUp => h.sel = h.sel.saturating_sub(1),
            KeyCode::Enter | KeyCode::NumpadEnter => {
                let s = h.sel;
                return self.hist_do(s, Act::Rerun);
            }
            KeyCode::KeyC if ctrl && h.field.anchor.is_none() => {
                let s = h.sel;
                return self.hist_do(s, Act::Copy);
            }
            _ => {
                let pasted = if ctrl && code == KeyCode::KeyV { self.clip_get(false) } else { None };
                let h = self.histpop.as_mut().unwrap();
                if h.field.key(code, self.mods, event.text.as_deref(), &mut || pasted.clone(), &mut |_| {}) == Outcome::Changed {
                    h.sel = 0;
                    h.top = 0;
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
            // The pointer on a command makes it the lit one, its actions under it.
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
        h.top = (h.top as isize + lines.signum()).clamp(0, n.saturating_sub(SHOWN) as isize) as usize;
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
        let (row_h, act_h, head_h, foot_h) = (px(34.0), px(34.0), px(40.0), px(30.0));
        // Keep the lit one in view.
        let h = self.histpop.as_mut().unwrap();
        h.sel = h.sel.min(rows.len().saturating_sub(1));
        if h.sel < h.top {
            h.top = h.sel;
        }
        if h.sel >= h.top + SHOWN {
            h.top = h.sel + 1 - SHOWN;
        }
        let (sel, top) = (h.sel, h.top);
        let lit = h.lit;
        let shown = rows.len().saturating_sub(top).min(SHOWN);
        let w = px(400.0).min(self.canvas.width - px(16.0));
        let body = shown as i32 * row_h + if shown > 0 { act_h } else { row_h };
        let rh = head_h + body + foot_h + px(8.0);
        let x = (under.x + under.w - w).clamp(px(8.0), (self.canvas.width - w - px(8.0)).max(px(8.0)));
        let y = (under.y + under.h + px(4.0)).min((self.canvas.height - rh - px(8.0)).max(0));
        let r = Rect { x, y, w, h: rh };
        let s = px(18.0);
        self.float_save(Rect { x: r.x - s, y: r.y - s, w: r.w + 2 * s, h: r.h + 2 * s });
        self.canvas.panel(r, px(10.0), c.panel, c.edge);
        let mut hits = Vec::new();
        // The filter.
        let pad = px(12.0);
        let ih = px(16.0);
        self.canvas.icon_in(icons::SEARCH, Rect { x: r.x + pad, y: r.y + (head_h - ih) / 2, w: ih, h: ih }, ih, c.dim);
        let fx = r.x + pad + ih + px(8.0);
        let fy = r.y + (head_h - uh) / 2;
        let count = format!("{}", rows.len());
        let cw = self.fonts.small.width(&count);
        self.canvas.text(&mut self.fonts.small, &count, (r.x + r.w - pad - cw) as f32, r.y + (head_h - sh) / 2, c.faint, r);
        let field_clip = Rect { x: fx, y: r.y, w: (r.x + r.w - pad - cw - px(8.0) - fx).max(0), h: head_h };
        if filter.is_empty() {
            self.canvas.text(&mut self.fonts.ui, "Filter", fx as f32, fy, c.faint, field_clip);
        }
        if let Some(h) = self.histpop.as_ref() {
            h.field.draw(&mut self.canvas, &mut self.fonts.ui, fx, fy, c.text, mix(self.cur_accent, c.panel, 140), true, field_clip);
        }
        self.canvas.fill(Rect { x: r.x + px(1.0), y: r.y + head_h, w: r.w - px(2.0), h: 1 }, c.edge);
        // The commands, the lit one's actions under it.
        let mut ty = r.y + head_h + px(4.0);
        if rows.is_empty() {
            self.canvas.text(&mut self.fonts.ui, "No command has that", (r.x + pad) as f32, ty + (row_h - uh) / 2, c.faint, r);
        }
        for (n, row) in rows.iter().enumerate().skip(top).take(SHOWN) {
            let rr = Rect { x: r.x + px(6.0), y: ty, w: r.w - px(12.0), h: row_h };
            if n == sel {
                self.canvas.round_fill(rr, px(7.0), mix(c.panel, c.text, 30), 255);
            }
            let mw = px(14.0);
            let mark = Rect { x: rr.x + px(8.0), y: rr.y + (row_h - mw) / 2, w: mw, h: mw };
            match (row.running, row.ok) {
                (true, _) => self.canvas.round_fill(Rect { x: mark.x + px(3.0), y: mark.y + px(3.0), w: px(8.0), h: px(8.0) }, px(4.0), c.text, 255),
                (_, Some(true)) => self.canvas.icon_in(icons::CHECK, mark, px(12.0), c.dim),
                (_, Some(false)) => self.canvas.icon_in(icons::CLOSE, mark, px(12.0), mix(c.dim, c.text, 140)),
                _ => {}
            }
            let rw = self.fonts.small.width(&row.right);
            self.canvas.text(&mut self.fonts.small, &row.right, (rr.x + rr.w - px(8.0) - rw) as f32, rr.y + (row_h - sh) / 2, c.faint, rr);
            let tx = mark.x + mw + px(10.0);
            self.canvas.text_fit(&mut self.fonts.mono, &row.cmd, tx, rr.y + (row_h - mh) / 2, (rr.x + rr.w - px(16.0) - rw - tx).max(0), c.text, rr);
            hits.push((rr, Hit::Row(n)));
            ty += row_h;
            if n == sel {
                // Its actions: only what it has (a line typed has no output
                // or place; what runs has no place yet).
                let mut ax = tx;
                let acts: Vec<(Act, &str)> = [(Act::Copy, "Copy"), (Act::Output, "Output"), (Act::GoTo, "Go to"), (Act::Rerun, "Rerun")]
                    .into_iter()
                    .filter(|(a, _)| match a {
                        Act::Output => row.output,
                        Act::GoTo => row.block.is_some(),
                        Act::Rerun => !row.running,
                        Act::Copy => true,
                    })
                    .collect();
                for (a, label) in acts {
                    let bw = self.fonts.small.width(label) + px(18.0);
                    let br = Rect { x: ax, y: ty + px(4.0), w: bw, h: act_h - px(10.0) };
                    let on = lit == Some(Hit::Act(n, a));
                    self.canvas.round_fill(br, px(6.0), mix(c.panel, c.text, if on { 46 } else { 26 }), 255);
                    self.canvas.text(&mut self.fonts.small, label, (br.x + px(9.0)) as f32, br.y + (br.h - sh) / 2, if on { c.text } else { mix(c.dim, c.text, 120) }, br);
                    hits.push((br, Hit::Act(n, a)));
                    ax += bw + px(6.0);
                }
                ty += act_h;
            }
        }
        // The keys.
        let fy = r.y + r.h - foot_h;
        self.canvas.fill(Rect { x: r.x + px(1.0), y: fy, w: r.w - px(2.0), h: 1 }, c.edge);
        self.canvas.text(&mut self.fonts.small, "Click go to · Enter rerun · Ctrl C copy", (r.x + pad) as f32, fy + (foot_h - sh) / 2, c.faint, r);
        if let Some(h) = self.histpop.as_mut() {
            h.rect = r;
            h.hits = hits;
        }
        self.damage.push(Rect { x: r.x - s, y: r.y - s, w: r.w + 2 * s, h: r.h + 2 * s });
        // In from 6 px above, fading (appear.rs).
        self.appear_float("histpop", Rect { x: r.x - s, y: r.y - s, w: r.w + 2 * s, h: r.h + 2 * s }, 0, -6);
    }
}
