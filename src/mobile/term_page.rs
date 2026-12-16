//! This terminal (Proposal 4 on the "jot: Android" canvas, the user's pick
//! 2026-12-16): a page of its own, in from the right (the (i) in the bar,
//! or a swipe from the right edge), its tabs the desktop's header and Tools
//! panel as far as the phone has them.
//!
//! Overview: what runs now (Stop), the header's actions as tiles, what it
//! is. Commands: the ⌄ history, newest first, each with how it ended; a tap
//! lights it with the desktop's actions (At prompt, Copy, Output, Go to,
//! Again); "Run next…" is Ctrl K's Run. Find: lines it printed, a tap goes
//! there. Outline: what ran, each with how much it printed, a tap goes
//! there.
//!
//! Not yet: Background, Notes, Clipboard and Files, whose state is the
//! desktop's files (tools, notes.toml, clipboard.toml, the folder): the
//! session does not send them.
//!
//! Lines of commands and output are in the terminal's font, marks as the
//! desktop's Tools rows have them (▷ running, ✓, ✕); no colored edges.

use super::*;
use crate::canvas::{icons, mix};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) enum Tab {
    #[default]
    Overview,
    Commands,
    Find,
    Outline,
}

const TABS: [(Tab, &str); 4] = [(Tab::Overview, "Overview"), (Tab::Commands, "Commands"), (Tab::Find, "Find"), (Tab::Outline, "Outline")];

/// A lit command's actions.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum CmdAct {
    AtPrompt,
    Copy,
    Output,
    GoTo,
    Again,
}

const CMD_ACTS: [(CmdAct, char, &str); 5] = [
    (CmdAct::AtPrompt, icons::PLAY, "At prompt"),
    (CmdAct::Copy, icons::COPY, "Copy"),
    (CmdAct::Output, icons::CLIPBOARD, "Output"),
    (CmdAct::GoTo, icons::ARROW_DOWN, "Go to"),
    (CmdAct::Again, icons::RESTART, "Again"),
];

const GREEN: u32 = 0x5FD08F;
const RED: u32 = 0xE5787A;
/// Running: violet, as the desktop's background runs.
const RUN: u32 = 0x8E7CF0;

impl Mobile {
    pub(super) fn open_term_page(&mut self) {
        self.lit_cmd = None;
        self.over_reset();
        self.tfind_on = false;
        self.asked_close = false;
        self.right.go(true);
        self.dirty = true;
    }

    pub(super) fn close_term_page(&mut self) {
        self.tfind_on = false;
        self.right.go(false);
        self.set_keyboard(false);
        self.dirty = true;
    }

    /// A command's mark and its color: running, ended well, failed.
    fn cmd_mark(ended: Option<Option<i32>>) -> (char, u32) {
        match ended {
            None => (icons::PLAY, RUN),
            Some(Some(0)) | Some(None) => (icons::CHECK, GREEN),
            Some(Some(_)) => (icons::CLOSE, RED),
        }
    }

    /// The text a command printed: its rows up to the next one's.
    pub(super) fn cmd_output_of(&self, id: u64, i: usize) -> String {
        let Some(t) = self.terms.get(&id) else { return String::new() };
        let Some(c) = t.commands.get(i) else { return String::new() };
        let end = t.commands.get(i + 1).map_or_else(|| t.vt.scrollbar().0, |n| n.row);
        let mut out = String::new();
        let mut row = Vec::new();
        for y in (c.row + 1)..end.min(c.row + 2000) {
            t.vt.screen_row_chars(y, t.cols, &mut row);
            let line: String = row.iter().collect();
            out.push_str(line.trim_end());
            out.push('\n');
        }
        out.trim_end().to_string()
    }

    pub(super) fn cmd_act(&mut self, a: CmdAct) {
        let (Some(id), Some(i)) = (self.current, self.lit_cmd) else { return };
        let Some(line) = self.terms.get(&id).and_then(|t| t.commands.get(i)).map(|c| (c.line.clone(), c.row)) else { return };
        match a {
            CmdAct::AtPrompt => {
                self.close_term_page();
                self.send(line.0.as_bytes());
            }
            CmdAct::Copy => {
                let ok = platform::copy(&line.0);
                self.say(if ok { "Copied" } else { "Could not copy" });
            }
            CmdAct::Output => {
                let text = self.cmd_output_of(id, i);
                let ok = !text.is_empty() && platform::copy(&text);
                self.say(if ok { "Copied its output" } else { "Nothing to copy" });
            }
            CmdAct::GoTo => {
                self.close_term_page();
                if let Some(t) = self.terms.get_mut(&id) {
                    t.vt.scroll_to(line.1);
                    t.fling = 0.0;
                }
            }
            CmdAct::Again => {
                self.close_term_page();
                self.send(format!("{}\r", line.0).as_bytes());
            }
        }
        self.dirty = true;
    }

    /// A key while Find's field is up.
    pub(super) fn tfind_key(&mut self, named: Option<&winit::keyboard::NamedKey>, text: &str) {
        use winit::keyboard::NamedKey;
        match named {
            Some(NamedKey::Backspace) => {
                self.tfind.pop();
            }
            Some(NamedKey::Enter) => {
                if let Some(line) = self.tfind_hits().first().cloned() {
                    self.go_line(line);
                }
            }
            Some(NamedKey::Escape) => {
                self.tfind_on = false;
                self.set_keyboard(false);
            }
            _ => {
                if !text.is_empty() && !text.chars().any(|c| c.is_control()) {
                    self.tfind.push_str(text);
                }
            }
        }
        self.dirty = true;
    }

    /// The lines of the terminal shown that have what Find has, the latest
    /// first: read once per query.
    fn tfind_hits(&mut self) -> Vec<String> {
        let q = self.tfind.trim().to_lowercase();
        let Some(id) = self.current else { return Vec::new() };
        if q.is_empty() {
            return Vec::new();
        }
        let key = format!("{id}\u{0}{q}");
        if self.tfind_cache.0 != key {
            let hits = self.terms.get(&id).map(|t| t.vt.plain_lines().into_iter().rev().filter(|l| l.to_lowercase().contains(&q)).take(60).map(|l| l.trim().to_string()).collect()).unwrap_or_default();
            self.tfind_cache = (key, hits);
        }
        self.tfind_cache.1.clone()
    }

    /// The terminal shown at its latest line that is `line`.
    pub(super) fn go_line(&mut self, line: String) {
        let Some(id) = self.current else { return };
        self.close_term_page();
        if let Some(t) = self.terms.get_mut(&id) {
            let lines = t.vt.plain_lines();
            if let Some(i) = lines.iter().rposition(|l| l.trim() == line) {
                let below = lines.len().saturating_sub(i + 1);
                t.vt.scroll_to_bottom();
                t.vt.scroll(-(below as isize) + 3);
                t.fling = 0.0;
            }
        }
    }

    pub(super) fn draw_term_page(&mut self) {
        let p = self.right.shown();
        if p <= 0.001 {
            return;
        }
        let Some(id) = self.current else { return };
        let c = self.theme.chrome();
        let s = self.scale;
        let (w, h) = (self.canvas.width, self.canvas.height);
        let x = ((1.0 - p) * w as f32).round() as i32;
        let page = Rect { x, y: 0, w, h };
        let ground = self.theme.bg;
        self.canvas.round_fill(page, 0, ground, 255);
        self.hits.push((page, Hit::Panel));
        let (body_h, sub_h, label_h, mono_h) = (self.ty.body.height, self.ty.sub.height, self.ty.label.height, self.ty.mono.height);
        // The bar: back, its workspace's mark, its name, where it is.
        let top = self.top_inset();
        let bar_h = dp(s, BAR);
        let b = dp(s, 44.0);
        let back = Rect { x: x + dp(s, 4.0), y: top + (bar_h - b) / 2, w: b, h: b };
        self.canvas.icon_in(icons::CHEVRON_LEFT, back, dp(s, 20.0), c.text);
        self.hits.push((back, Hit::Back));
        let mut tx = back.x + back.w;
        if let Some(ws) = self.workspaces.iter().find(|ws| ws.panes.contains(&id)) {
            let (m, tint) = (ws.mark, ws.tint);
            let ms = dp(s, 16.0);
            self.glass(m, tint, Rect { x: tx, y: top + (bar_h - ms) / 2, w: ms, h: ms }, ms);
            tx += ms + dp(s, 8.0);
        }
        let name = self.name_of(id);
        let ty = top + (bar_h - body_h) / 2;
        let end = self.canvas.text_fit(&mut self.ty.body, &name, tx, ty, w / 3, c.text, page);
        let where_ = format!("{} · {}", self.machine(), self.folder_of(id));
        self.canvas.text_fit(&mut self.ty.sub, &where_, end + dp(s, 8.0), top + (bar_h - sub_h) / 2, x + w - end - dp(s, 20.0), c.dim, page);
        // The tabs.
        let mut y = top + bar_h + dp(s, 2.0);
        let mut cx = x + dp(s, 14.0);
        for (tab, word) in TABS {
            let cw = self.ty.sub.width(word) + dp(s, 24.0);
            let r = Rect { x: cx, y, w: cw, h: dp(s, 34.0) };
            let lit = self.tab == tab;
            self.canvas.round_fill(r, r.h / 2, mix(ground, c.text, if lit { 52 } else { 18 }), 255);
            self.canvas.text(&mut self.ty.sub, word, (r.x + dp(s, 12.0)) as f32, r.y + (r.h - sub_h) / 2, c.text, r);
            self.hits.push((r, Hit::Tab(tab)));
            cx += cw + dp(s, 6.0);
        }
        y += dp(s, 34.0) + dp(s, 12.0);
        let area = Rect { x, y, w, h: h - y - self.bottom_inset() };
        let px = x + dp(s, 14.0);
        let card = mix(ground, c.text, 14);
        match self.tab {
            Tab::Overview => {
                // It fits: no scroll.
                self.over_fit(0, 1);
                // What runs now.
                let running = self.terms.get(&id).and_then(|t| t.commands.last().filter(|c| c.ended.is_none() && t.busy).map(|c| c.line.clone()));
                if let Some(cmd) = running {
                    let r = Rect { x: px, y, w: w - 2 * dp(s, 14.0), h: dp(s, 56.0) };
                    self.canvas.round_fill(r, dp(s, 14.0), card, 255);
                    let ib = Rect { x: r.x + dp(s, 12.0), y: r.y, w: dp(s, 16.0), h: r.h };
                    self.canvas.icon_in(icons::PLAY, ib, dp(s, 14.0), RUN);
                    let sw = self.ty.sub.width("Stop") + dp(s, 24.0);
                    let stop = Rect { x: r.x + r.w - dp(s, 10.0) - sw, y: r.y + (r.h - dp(s, 32.0)) / 2, w: sw, h: dp(s, 32.0) };
                    self.canvas.text_fit(&mut self.ty.mono, &cmd, ib.x + ib.w + dp(s, 10.0), r.y + (r.h - mono_h) / 2, stop.x - ib.x - ib.w - dp(s, 20.0), c.text, r);
                    self.canvas.round_fill(stop, dp(s, 16.0), mix(card, c.text, 30), 255);
                    self.canvas.text(&mut self.ty.sub, "Stop", (stop.x + dp(s, 12.0)) as f32, stop.y + (stop.h - sub_h) / 2, c.text, stop);
                    self.hits.push((stop, Hit::Act(input::Act::CtrlC)));
                    y += r.h + dp(s, 12.0);
                }
                // The header's actions, as tiles.
                let tiles = [input::Act::CopyScreen, input::Act::Paste, input::Act::Rename, input::Act::NewTerminal, input::Act::Larger, input::Act::Smaller, input::Act::Find, input::Act::ToEnd];
                let gap = dp(s, 8.0);
                let tw = (w - 2 * dp(s, 14.0) - 3 * gap) / 4;
                let th = dp(s, 70.0);
                for (i, a) in tiles.iter().enumerate() {
                    let r = Rect { x: px + (i as i32 % 4) * (tw + gap), y: y + (i as i32 / 4) * (th + gap), w: tw, h: th };
                    self.canvas.round_fill(r, dp(s, 14.0), card, 255);
                    let ib = Rect { x: r.x, y: r.y + dp(s, 12.0), w: r.w, h: dp(s, 24.0) };
                    self.canvas.icon_in(a.icon(), ib, dp(s, 19.0), c.text);
                    let word = match a {
                        input::Act::Larger => "Text +",
                        input::Act::Smaller => "Text −",
                        input::Act::Find => "Find",
                        input::Act::ToEnd => "To end",
                        other => other.short(),
                    };
                    let ww = self.ty.label.width(word);
                    self.canvas.text(&mut self.ty.label, word, (r.x + (r.w - ww) / 2) as f32, r.y + r.h - dp(s, 10.0) - label_h, c.text, r);
                    self.hits.push((r, Hit::Act(*a)));
                }
                y += 2 * (th + gap) + dp(s, 10.0);
                // What it is.
                self.canvas.text(&mut self.ty.label, "ABOUT", (px + dp(s, 6.0)) as f32, y, c.dim, area);
                y += label_h + dp(s, 8.0);
                let t = self.terms.get(&id);
                let program = t.map(|t| t.fg.clone()).filter(|f| !f.is_empty()).unwrap_or_else(|| "shell".into());
                let (cols, rows) = t.map_or((0, 0), |t| (t.cols, t.rows));
                let ws = self.workspace_name(id);
                let facts = [("Program", program), ("Workspace", ws), ("Folder", self.folder_of(id)), ("Machine", self.machine()), ("Size", format!("{cols} × {rows}, the session's"))];
                let row_h = dp(s, 40.0);
                let r = Rect { x: px, y, w: w - 2 * dp(s, 14.0), h: facts.len() as i32 * row_h };
                self.canvas.round_fill(r, dp(s, 14.0), card, 255);
                for (i, (k, v)) in facts.iter().enumerate() {
                    let rr = Rect { x: r.x, y: r.y + i as i32 * row_h, w: r.w, h: row_h };
                    let vy = rr.y + (row_h - sub_h) / 2;
                    self.canvas.text(&mut self.ty.sub, k, (rr.x + dp(s, 14.0)) as f32, vy, c.dim, rr);
                    let vw = self.ty.sub.width(v).min(rr.w / 2 + dp(s, 30.0));
                    let vx = rr.x + rr.w - dp(s, 14.0) - vw;
                    self.canvas.text_fit(&mut self.ty.sub, v, vx, vy, vw, c.text, rr);
                    // The machine as everywhere: its icon in its color before its name.
                    if *k == "Machine" {
                        let ms = dp(s, 15.0);
                        let (m, tint) = (self.machine_mark(v), self.machine_color(v));
                        self.canvas.icon_in(m, Rect { x: vx - ms - dp(s, 6.0), y: rr.y + (row_h - ms) / 2, w: ms, h: ms }, ms, tint);
                    }
                }
            }
            Tab::Commands | Tab::Outline => {
                let outline = self.tab == Tab::Outline;
                let cmds: Vec<(String, u64, Option<Option<i32>>)> = self.terms.get(&id).map(|t| t.commands.iter().map(|c| (c.line.clone(), c.row, c.ended)).collect()).unwrap_or_default();
                let total = self.terms.get(&id).map_or(0, |t| t.vt.scrollbar().0);
                let n = cmds.len();
                let foot = if outline { 0 } else { dp(s, 60.0) };
                let list = Rect { x, y, w, h: area.y + area.h - y - foot };
                if n == 0 {
                    self.canvas.text(&mut self.ty.sub, "None marked by its shell yet", (px + dp(s, 6.0)) as f32, y + dp(s, 8.0), c.dim, list);
                }
                let row_h = if outline { dp(s, 56.0) } else { dp(s, 46.0) };
                let acts_h = dp(s, 52.0);
                let ltop = y;
                y -= self.over_y as i32;
                let start = y;
                for k in 0..n {
                    let i = n - 1 - k;
                    let lit = !outline && self.lit_cmd == Some(i);
                    let rh = row_h + if lit { acts_h } else { 0 };
                    // Scrolled (over_y): rows off its top or foot are passed over.
                    if y < ltop || y + rh > list.y + list.h {
                        y += rh + dp(s, 2.0);
                        continue;
                    }
                    let r = Rect { x: x + dp(s, 8.0), y, w: w - dp(s, 16.0), h: rh };
                    if lit {
                        self.canvas.round_fill(r, dp(s, 12.0), card, 255);
                    }
                    let (line, row, ended) = &cmds[i];
                    let (mark, tone) = Self::cmd_mark(*ended);
                    let ib = Rect { x: r.x + dp(s, 8.0), y: r.y, w: dp(s, 16.0), h: row_h };
                    self.canvas.icon_in(mark, ib, dp(s, 14.0), tone);
                    let tx = ib.x + ib.w + dp(s, 12.0);
                    if outline {
                        let next = cmds.get(i + 1).map_or(total, |c| c.1);
                        let printed = next.saturating_sub(row + 1);
                        // Commands from before the phone came share a row
                        // (replayed): how much they printed is not known.
                        let under = match printed {
                            0 => String::new(),
                            1 => "1 line".to_string(),
                            n => format!("{n} lines"),
                        };
                        let ty = r.y + (row_h - mono_h - sub_h) / 2;
                        self.canvas.text_fit(&mut self.ty.mono, line, tx, ty, r.x + r.w - tx - dp(s, 10.0), c.text, r);
                        self.canvas.text(&mut self.ty.sub, &under, tx as f32, ty + mono_h, c.dim, r);
                        self.hits.push((Rect { h: row_h, ..r }, Hit::TCmd(i)));
                    } else {
                        self.canvas.text_fit(&mut self.ty.mono, line, tx, r.y + (row_h - mono_h) / 2, r.x + r.w - tx - dp(s, 10.0), c.text, r);
                        self.hits.push((Rect { h: row_h, ..r }, Hit::TCmd(i)));
                        if lit {
                            // The desktop's six actions, less Edit: five across.
                            let aw = r.w / CMD_ACTS.len() as i32;
                            for (j, (a, icon, word)) in CMD_ACTS.iter().enumerate() {
                                let ar = Rect { x: r.x + j as i32 * aw, y: r.y + row_h, w: aw, h: acts_h };
                                let ai = Rect { x: ar.x, y: ar.y + dp(s, 4.0), w: ar.w, h: dp(s, 22.0) };
                                self.canvas.icon_in(*icon, ai, dp(s, 17.0), c.text);
                                let ww = self.ty.label.width(word);
                                self.canvas.text(&mut self.ty.label, word, (ar.x + (ar.w - ww) / 2) as f32, ar.y + dp(s, 28.0), c.dim, ar);
                                self.hits.push((ar, Hit::TCmdAct(*a)));
                            }
                        }
                    }
                    y += rh + dp(s, 2.0);
                }
                self.over_fit(y - start, list.h);
                if !outline {
                    // Run next…: Ctrl K's Run, at the foot.
                    let r = Rect { x: px, y: area.y + area.h - dp(s, 52.0), w: w - 2 * dp(s, 14.0), h: dp(s, 44.0) };
                    self.canvas.round_fill(r, r.h / 2, mix(ground, c.text, 22), 255);
                    let ib = Rect { x: r.x + dp(s, 14.0), y: r.y, w: dp(s, 16.0), h: r.h };
                    self.canvas.icon_in(icons::PLAY, ib, dp(s, 14.0), c.dim);
                    self.canvas.text(&mut self.ty.body, "Run next…", (ib.x + ib.w + dp(s, 10.0)) as f32, r.y + (r.h - body_h) / 2, c.dim, r);
                    self.hits.push((r, Hit::RunNext));
                }
            }
            Tab::Find => {
                let field = Rect { x: px, y, w: w - 2 * dp(s, 14.0), h: dp(s, 44.0) };
                self.canvas.round_fill(field, field.h / 2, mix(ground, c.text, 22), 255);
                let ib = Rect { x: field.x + dp(s, 12.0), y: field.y, w: dp(s, 20.0), h: field.h };
                self.canvas.icon_in(icons::SEARCH, ib, dp(s, 16.0), c.dim);
                let ftx = ib.x + ib.w + dp(s, 8.0);
                let fy = field.y + (field.h - mono_h) / 2;
                let q = self.tfind.clone();
                let hits = self.tfind_hits();
                if q.is_empty() {
                    self.canvas.text(&mut self.ty.body, "Text it printed", (ftx + dp(s, 4.0)) as f32, field.y + (field.h - body_h) / 2, c.dim, field);
                    if self.tfind_on {
                        self.canvas.fill(Rect { x: ftx, y: fy, w: dp(s, 2.0), h: mono_h }, c.text);
                    }
                } else {
                    let count = format!("{}{}", hits.len(), if hits.len() >= 60 { "+" } else { "" });
                    let cw = self.ty.sub.width(&count);
                    let used = self.canvas.text_fit(&mut self.ty.mono, &q, ftx, fy, field.w - (ftx - field.x) - cw - dp(s, 28.0), c.text, field);
                    self.canvas.fill(Rect { x: used + dp(s, 1.0), y: fy, w: dp(s, 2.0), h: mono_h }, c.text);
                    self.canvas.text(&mut self.ty.sub, &count, (field.x + field.w - dp(s, 16.0) - cw) as f32, field.y + (field.h - sub_h) / 2, c.dim, field);
                }
                self.hits.push((field, Hit::TFind));
                y += field.h + dp(s, 10.0);
                let row_h = dp(s, 40.0);
                let ltop = y;
                y -= self.over_y as i32;
                let start = y;
                for (i, line) in hits.iter().enumerate() {
                    if y < ltop || y + row_h > area.y + area.h {
                        y += row_h;
                        continue;
                    }
                    let r = Rect { x: x + dp(s, 8.0), y, w: w - dp(s, 16.0), h: row_h };
                    self.canvas.text_fit(&mut self.ty.mono, line, r.x + dp(s, 12.0), r.y + (row_h - mono_h) / 2, r.w - dp(s, 24.0), c.text, r);
                    self.hits.push((r, Hit::TLine(i)));
                    y += row_h;
                }
                self.over_fit(y - start, area.y + area.h - ltop);
                if !q.is_empty() && hits.is_empty() {
                    self.canvas.text(&mut self.ty.sub, "It never printed that", (px + dp(s, 6.0)) as f32, y, c.dim, area);
                }
            }
        }
    }

    /// The name of the workspace terminal `id` is in.
    fn workspace_name(&self, id: u64) -> String {
        self.workspaces.iter().find(|w| w.panes.contains(&id)).map(|w| w.name.clone()).unwrap_or_else(|| "none".into())
    }

    /// A line of Find's, tapped.
    pub(super) fn tfind_pick(&mut self, i: usize) {
        if let Some(line) = self.tfind_cache.1.get(i).cloned() {
            self.go_line(line);
        }
    }
}
