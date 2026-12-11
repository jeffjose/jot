//! Tools' Outline (PC03): the pane's output as a document's outline.
//! Each command a heading (how it went, when, how long); under it what
//! stands out in what it printed: errors, warnings, failed tests, the
//! summary line, a URL. A click takes the pane there. Newest at the bottom,
//! as the pane has it.

use super::*;

/// Lines worth a row under their command, and in what color.
fn notable(line: &str) -> Option<u8> {
    let l = line.to_lowercase();
    if find::is_error(line) {
        return Some(0);
    }
    if l.contains("warning") || l.starts_with("warn") {
        return Some(1);
    }
    if l.contains("test result") || l.contains(" passed") || l.starts_with("finished") || l.contains("http://") || l.contains("https://") {
        return Some(2);
    }
    None
}

/// A row of the outline: a command, or a line under it.
#[derive(Clone)]
pub struct OutlineRow {
    pub head: bool,
    pub text: String,
    pub right: String,
    /// 0 went well, 1 failed, 2 running (heads); 0 error, 1 warning, 2 other
    /// (lines).
    pub kind: u8,
    pub row: u64,
}

impl App {
    /// The outline of pane `id`: its commands, each with what stands out in
    /// its output (four lines at most, the first of each kind).
    pub(super) fn outline_rows(&self, id: PaneId) -> Vec<OutlineRow> {
        let Some(p) = self.panes.get(&id) else { return Vec::new() };
        let mut out = Vec::new();
        let mut spans: Vec<(String, String, u8, u64, u64, u64)> = p
            .shell
            .blocks
            .iter()
            .rev()
            .take(150)
            .rev()
            .map(|b| {
                let took = if b.took.as_millis() < 100 { String::new() } else { format!(" · {}", commands::short_time(b.took)) };
                let ok = b.exit.is_none_or(|e| e == 0);
                (commands::without_cd(&b.command).trim().to_string(), format!("{}{took}", crate::app::histpop::started(b.at.elapsed() + b.took)), if ok { 0 } else { 1 }, b.row, b.out, b.end)
            })
            .collect();
        if let Some((since, start, cmd)) = p.shell.running.as_ref().filter(|_| !p.shell.at_prompt) {
            let (_, cur) = p.term.cursor_now();
            spans.push((commands::without_cd(cmd).trim().to_string(), jobrow::clock(since.elapsed()), 2, *start, p.shell.out_row.max(*start), cur));
        }
        for (cmd, right, kind, from, out_at, to) in spans {
            if cmd.is_empty() {
                continue;
            }
            out.push(OutlineRow { head: true, text: cmd, right, kind, row: from });
            let mut seen = [false; 3];
            let mut n = 0;
            for r in out_at.max(from + 1)..=to.min(out_at + 4000) {
                if n >= 4 {
                    break;
                }
                let line = self.row_text(id, r);
                if let Some(k) = notable(&line) {
                    if seen[k as usize] && k != 0 {
                        continue;
                    }
                    seen[k as usize] = true;
                    n += 1;
                    out.push(OutlineRow { head: false, text: line.trim().to_string(), right: String::new(), kind: k, row: r });
                }
            }
        }
        out
    }

    pub(super) fn draw_outline_tab(&mut self, id: PaneId, r: Rect, ink: Ink, hits: &mut Vec<(Rect, Hit)>) {
        let px = self.pxer();
        let rows = self.outline_rows(id);
        let list = Rect { x: r.x, y: r.y + px(6.0), w: r.w, h: r.h - px(6.0) };
        if rows.is_empty() {
            let small = self.fonts.small.height;
            self.canvas.text(&mut self.fonts.small, "No commands yet.", (r.x + px(14.0)) as f32, list.y + px(8.0), ink.faint, list);
            let _ = small;
            return;
        }
        let (top, end, rh) = self.tools_window(id, list, rows.len());
        let mut y = list.y;
        let (mono, small) = (self.fonts.mono.height, self.fonts.small.height);
        // The one the pane shows: the last command whose start is above
        // the bottom of its view.
        for (k, row) in rows.iter().enumerate().take(end).skip(top) {
            let rr = Rect { x: r.x + px(6.0), y, w: r.w - px(12.0), h: rh };
            self.tools_row_ground(rr, self.tools_lit(id, Hit::Row(k)), ink);
            let iw = px(12.0);
            if row.head {
                let mark = Rect { x: rr.x + px(8.0), y: y + (rh - iw) / 2, w: iw, h: iw };
                match row.kind {
                    0 => self.canvas.icon_in(icons::CHECK, mark, iw, mix(ink.dim, ink.ok, 210)),
                    1 => self.canvas.icon_in(icons::CLOSE, mark, iw, mix(ink.dim, ink.bad, 220)),
                    _ => self.canvas.icon_in(icons::PLAY, mark, iw, ink.text),
                }
                let rw = self.fonts.small.width(&row.right);
                self.canvas.text(&mut self.fonts.small, &row.right, (rr.x + rr.w - px(8.0) - rw) as f32, y + (rh - small) / 2, ink.faint, rr);
                let tx = mark.x + iw + px(10.0);
                self.canvas.text_fit(&mut self.fonts.mono, &row.text, tx, y + (rh - mono) / 2, rr.x + rr.w - px(16.0) - rw - tx, ink.text, rr);
            } else {
                let tx = rr.x + px(30.0);
                let color = match row.kind {
                    0 => mix(ink.dim, ink.bad, 200),
                    1 => mix(ink.dim, ink.warn, 200),
                    _ => ink.dim,
                };
                if row.kind < 2 {
                    self.canvas.icon_in(icons::DANGER, Rect { x: tx, y: y + (rh - iw) / 2, w: iw, h: iw }, iw, color);
                }
                let lx = tx + if row.kind < 2 { iw + px(8.0) } else { 0 };
                self.canvas.text_fit(&mut self.fonts.small, &row.text, lx, y + (rh - small) / 2, rr.x + rr.w - px(8.0) - lx, color, rr);
            }
            hits.push((rr, Hit::Row(k)));
            y += rh;
        }
    }

    pub(super) fn outline_tab_click(&mut self, id: PaneId, h: Hit) {
        if let Hit::Row(k) = h {
            if let Some(row) = self.outline_rows(id).get(k) {
                let r = row.row;
                self.go_to_row(id, r);
            }
        }
    }

    /// The outline opened at its end: the newest at the bottom, in view.
    pub(in crate::app) fn outline_to_end(&mut self, id: PaneId) {
        if let Some(v) = self.tools.get_mut(&id) {
            v.scroll[Tab::Outline.index()] = usize::MAX;
        }
    }
}
