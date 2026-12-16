//! Tools' History (HI4 on the "jot: not built yet" canvas; once
//! Outline): the pane's commands, numbered as a shell's history is, #0
//! the newest at the foot. A row: its number, the command, a cross when it
//! failed (no exit code), how long and when. The pointer on it: Go to, Put
//! at the prompt, Run again, Copy. A click opens it under its row: how
//! long, when, and the first and last lines it printed; again, shut; a
//! double click goes to it. An fzf filter on top.

use super::*;

/// A row of the history: a command.
#[derive(Clone)]
pub struct OutlineRow {
    pub text: String,
    pub right: String,
    /// 0 went well, 1 failed, 2 running.
    pub kind: u8,
    /// Where it was typed, and where its output starts and ends.
    pub row: u64,
    pub out: u64,
    pub end: u64,
    /// Its place among the pane's commands (None: the one running).
    pub block: Option<usize>,
    /// Its number: 0 the newest.
    pub n: usize,
}

/// What a row's icons do, by their place.
const ACTS: [(u8, char, &str); 4] = [(0, icons::EYE, "Go to"), (1, icons::ARROW_DOWN, "Put at the prompt"), (2, icons::RESTART, "Run again"), (3, icons::COPY, "Copy")];

impl App {
    /// The history of pane `id`: its commands, the oldest first.
    pub(super) fn outline_rows(&self, id: PaneId) -> Vec<OutlineRow> {
        let Some(p) = self.panes.get(&id) else { return Vec::new() };
        let mut out = Vec::new();
        let first = p.shell.blocks.len().saturating_sub(150);
        for (i, b) in p.shell.blocks.iter().enumerate().skip(first) {
            let cmd = commands::without_cd(&b.command).trim().to_string();
            if cmd.is_empty() {
                continue;
            }
            let took = if b.took.as_millis() < 100 { String::new() } else { format!("{} · ", commands::short_time(b.took)) };
            let ok = b.exit.is_none_or(|e| e == 0);
            out.push(OutlineRow { text: cmd, right: format!("{took}{}", crate::app::histpop::started(b.at.elapsed() + b.took)), kind: if ok { 0 } else { 1 }, row: b.row, out: b.out, end: b.end, block: Some(i), n: 0 });
        }
        if let Some((since, start, cmd)) = p.shell.running.as_ref().filter(|_| !p.shell.at_prompt) {
            let (_, cur) = p.term.cursor_now();
            let cmd = commands::without_cd(cmd).trim().to_string();
            if !cmd.is_empty() {
                out.push(OutlineRow { text: cmd, right: jobrow::clock(since.elapsed()), kind: 2, row: *start, out: p.shell.out_row.max(*start), end: cur, block: None, n: 0 });
            }
        }
        let len = out.len();
        for (i, r) in out.iter_mut().enumerate() {
            r.n = len - 1 - i;
        }
        out
    }

    /// The rows the filter lets through, as fzf matches: each word typed
    /// in order somewhere in the command, any case.
    fn outline_shown(&self, id: PaneId) -> Vec<OutlineRow> {
        let q = self.tools.get(&id).map(|v| v.outline.field.string()).unwrap_or_default();
        self.outline_rows(id).into_iter().filter(|r| fuzzy(&r.text, &q)).collect()
    }

    /// The first and last lines command `r` printed (none: nothing).
    /// Scans forward for the first non-empty line and backward for the last
    /// (typically 2 row lookups instead of up to 20,000).
    fn outline_said(&self, id: PaneId, r: &OutlineRow) -> Vec<String> {
        let from = r.out.max(r.row + 1);
        let to = r.end.min(r.out + 20_000);
        if from > to {
            return Vec::new();
        }
        let Some(p) = self.panes.get(&id) else { return Vec::new() };
        let cols = p.cols;
        let mut cbuf = Vec::with_capacity(cols as usize);
        let row_nonempty = |row_idx: u64, cbuf: &mut Vec<char>| -> Option<String> {
            p.term.screen_row_chars(row_idx, cols, cbuf);
            let mut end = cbuf.len();
            while end > 0 && (cbuf[end - 1] == '\0' || cbuf[end - 1].is_whitespace()) {
                end -= 1;
            }
            if end == 0 {
                return None;
            }
            let s: String = cbuf[..end].iter().map(|&c| if c == '\0' { ' ' } else { c }).collect();
            (!s.trim().is_empty()).then_some(s)
        };
        let mut first = None;
        for i in from..=to {
            if let Some(s) = row_nonempty(i, &mut cbuf) {
                first = Some((i, s));
                break;
            }
        }
        let Some((fi, first_s)) = first else { return Vec::new() };
        for i in (fi + 1..=to).rev() {
            if let Some(last_s) = row_nonempty(i, &mut cbuf) {
                return vec![first_s, last_s];
            }
        }
        vec![first_s]
    }

    /// The filter on top; under it the commands, the newest at the foot,
    /// the list held to its foot (the wheel up goes back in time), a thin
    /// bar at the right saying where.
    pub(super) fn draw_outline_tab(&mut self, id: PaneId, r: Rect, ink: Ink, hits: &mut Vec<(Rect, Hit)>) {
        let px = self.pxer();
        let pad = px(6.0);
        let fh = self.fonts.ui.height + px(8.0);
        let field = Rect { x: r.x + pad, y: r.y + pad, w: r.w - 2 * pad, h: fh };
        self.tools_field(id, field, "Filter", ink, hits);
        let rows = self.outline_shown(id);
        let list = Rect { x: r.x, y: field.y + fh + px(6.0), w: r.w, h: r.y + r.h - px(6.0) - (field.y + fh + px(6.0)) };
        let (mono, small) = (self.fonts.mono.height, self.fonts.ui.height);
        if rows.is_empty() {
            let typed = self.tools.get(&id).is_some_and(|v| !v.outline.field.string().is_empty());
            let msg = if typed { "No matches" } else { "No commands" };
            self.canvas.text(&mut self.fonts.ui, msg, (r.x + px(14.0)) as f32, list.y + list.h - small - px(4.0), ink.faint, list);
            return;
        }
        let rh = super::row_h(self);
        let open = self.tools.get(&id).and_then(|v| v.outline.open);
        let said: Vec<String> = rows.iter().find(|row| Some(row.row) == open).map(|row| self.outline_said(id, row)).unwrap_or_default();
        // An open row's own height: its line of how long and when, and what
        // it printed.
        let open_h = rh + said.len().max(1) as i32 * (mono + px(3.0)) + px(10.0);
        let height = |row: &OutlineRow| if Some(row.row) == open { rh + open_h } else { rh };
        let n = rows.len();
        // Counted from the foot: 0 is the newest at the bottom.
        let i = Tab::Outline.index();
        let back = self.tools.get(&id).map_or(0, |v| v.scroll[i]).min(n - 1);
        let end = n - back;
        let mut start = end;
        let mut used = 0;
        while start > 0 && used + height(&rows[start - 1]) <= list.h {
            used += height(&rows[start - 1]);
            start -= 1;
        }
        if let Some(v) = self.tools.get_mut(&id) {
            v.scroll[i] = back;
        }
        let numw = self.fonts.mono.width("#000");
        let mut y = list.y + list.h - used;
        for (k, row) in rows.iter().enumerate().take(end).skip(start) {
            let rr = Rect { x: r.x + px(6.0), y, w: r.w - px(16.0), h: rh };
            let lit = self.tools_lit(id, Hit::Row(k)) || ACTS.iter().any(|(a, _, _)| self.tools_lit(id, Hit::Act(k, *a)));
            self.tools_row_ground(rr, lit || Some(row.row) == open, ink);
            // Its number, the command.
            let num = format!("#{}", row.n);
            let nw = self.fonts.mono.width(&num);
            self.canvas.text(&mut self.fonts.mono, &num, (rr.x + px(6.0) + numw - nw) as f32, y + (rh - mono) / 2, ink.faint, rr);
            let tx = rr.x + px(6.0) + numw + px(10.0);
            let mut right = rr.x + rr.w - px(6.0);
            if lit {
                // The pointer on it: what can be done, as the history
                // popover has them.
                let bw = px(24.0);
                for (a, icon, _) in ACTS.iter().rev() {
                    let b = Rect { x: right - bw, y: y + (rh - px(20.0)) / 2, w: bw, h: px(20.0) };
                    let on = self.tools_lit(id, Hit::Act(k, *a));
                    if on {
                        self.canvas.round_fill(b, px(4.0), mix(ink.lit_row, ink.text, 30), 255);
                    }
                    self.canvas.icon_in(*icon, b, px(13.0), if on { ink.text } else { ink.dim });
                    hits.push((b, Hit::Act(k, *a)));
                    right = b.x;
                }
                right -= px(6.0);
            } else {
                let rw = self.fonts.ui.width(&row.right);
                self.canvas.text(&mut self.fonts.ui, &row.right, (right - rw) as f32, y + (rh - small) / 2, ink.faint, rr);
                right -= rw + px(8.0);
                match row.kind {
                    1 => {
                        let iw = px(11.0);
                        self.canvas.icon_in(icons::CLOSE, Rect { x: right - iw, y: y + (rh - iw) / 2, w: iw, h: iw }, iw, ink.dim);
                        right -= iw + px(8.0);
                    }
                    2 => {
                        let iw = px(11.0);
                        self.canvas.icon_in(icons::PLAY, Rect { x: right - iw, y: y + (rh - iw) / 2, w: iw, h: iw }, iw, ink.dim);
                        right -= iw + px(8.0);
                    }
                    _ => {}
                }
            }
            self.canvas.text_fit(&mut self.fonts.mono, &row.text, tx, y + (rh - mono) / 2, right - tx, ink.text, rr);
            hits.insert(0, (Rect { h: height(row), ..rr }, Hit::Row(k)));
            y += rh;
            // Open: how long and when, then the first and last lines it
            // printed, under a line at its left.
            if Some(row.row) == open {
                let dx = tx;
                let bar = Rect { x: dx - px(8.0), y: y + px(2.0), w: px(2.0).max(2), h: open_h - px(6.0) };
                self.canvas.fill(bar, mix(ink.body, ink.text, 30));
                let meta = match row.kind {
                    1 => format!("failed · {}", row.right),
                    2 => format!("running · {}", row.right),
                    _ => row.right.clone(),
                };
                let mut ly = y + (rh - small) / 2;
                self.canvas.text(&mut self.fonts.ui, &meta, dx as f32, ly, ink.faint, list);
                ly = y + rh;
                let lines = if said.is_empty() { vec!["(nothing printed)".to_string()] } else { said.clone() };
                for l in &lines {
                    let clip = Rect { x: dx, y: ly, w: rr.x + rr.w - dx - px(6.0), h: mono + px(3.0) };
                    self.canvas.text_fit(&mut self.fonts.mono, l.trim_end(), dx, ly, clip.w, ink.dim, clip);
                    ly += mono + px(3.0);
                }
                y += open_h;
            }
        }
        // More than fit: where these are among them all.
        let fit = end - start;
        if n > fit {
            let track = Rect { x: r.x + r.w - px(7.0), y: list.y, w: px(3.0).max(2), h: list.h };
            let th = (track.h as i64 * fit as i64 / n as i64).max(px(16.0) as i64) as i32;
            let ty = track.y + ((track.h - th) as i64 * start as i64 / (n - fit).max(1) as i64) as i32;
            self.canvas.round_fill(Rect { y: ty, h: th, ..track }, track.w / 2, mix(ink.body, ink.text, 40), 255);
        }
    }

    pub(super) fn outline_tab_click(&mut self, id: PaneId, h: Hit) {
        let rows = self.outline_shown(id);
        match h {
            Hit::Row(k) => {
                let Some(row) = rows.get(k) else { return };
                let twice = self.tools.get(&id).and_then(|v| v.outline.last_click).is_some_and(|(at, r)| r == row.row && at.elapsed() < Duration::from_millis(450));
                if let Some(v) = self.tools.get_mut(&id) {
                    v.outline.last_click = Some((Instant::now(), row.row));
                }
                if twice {
                    // Twice: gone to (it stays open).
                    if let Some(v) = self.tools.get_mut(&id) {
                        v.outline.open = Some(row.row);
                    }
                    self.go_to_row(id, row.row);
                } else if let Some(v) = self.tools.get_mut(&id) {
                    v.outline.open = if v.outline.open == Some(row.row) { None } else { Some(row.row) };
                }
            }
            Hit::Act(k, a) => {
                let Some(row) = rows.get(k).cloned() else { return };
                match a {
                    0 => match row.block {
                        Some(b) => self.go_to_block(id, b),
                        None => self.go_to_row(id, row.row),
                    },
                    1 => {
                        // In place of what is typed at its prompt, not run.
                        if self.pane_waiting(id) {
                            if let Some(p) = self.panes.get(&id) {
                                let mut bytes = vec![0x15];
                                bytes.extend(p.term.encode_paste(&row.text));
                                p.pty.write(&bytes);
                            }
                            self.set_focus(id);
                            self.tools_focus = None;
                        }
                    }
                    2 => {
                        self.run_or_queue(id, row.text.clone());
                        self.tools_focus = None;
                    }
                    _ => {
                        self.clip_set(row.text.clone(), false);
                        self.toast("Copied", "", None, None);
                    }
                }
            }
            _ => {}
        }
    }

    /// History opened at its end: the newest at the bottom, in view.
    pub(in crate::app) fn outline_to_end(&mut self, id: PaneId) {
        if let Some(v) = self.tools.get_mut(&id) {
            v.scroll[Tab::Outline.index()] = 0;
        }
    }

    /// What a History row's icon does, for its tooltip.
    pub(super) fn outline_tip(a: u8) -> Option<&'static str> {
        ACTS.iter().find(|(x, _, _)| *x == a).map(|(_, _, w)| *w)
    }
}

/// History's own state: its filter, the row open (by where it was typed),
/// and the last click on a row (a double click goes to it).
#[derive(Default)]
pub struct OutlineTab {
    pub field: TextField,
    pub open: Option<u64>,
    pub last_click: Option<(Instant, u64)>,
}

/// Whether `text` holds every word of `q` as fzf does: its letters in
/// order, anywhere, any case.
fn fuzzy(text: &str, q: &str) -> bool {
    let t = text.to_lowercase();
    q.to_lowercase().split_whitespace().all(|w| {
        let mut chars = t.chars();
        w.chars().all(|c| chars.any(|x| x == c))
    })
}

#[cfg(test)]
mod tests {
    use super::fuzzy;

    #[test]
    fn a_filter_matches_as_fzf() {
        assert!(fuzzy("cargo build --release", "cbr"));
        assert!(fuzzy("cargo build --release", "build rel"));
        assert!(!fuzzy("cargo build", "bc"));
        assert!(fuzzy("git status", ""));
    }
}
