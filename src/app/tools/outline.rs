//! Tools' Outline (PC03): the pane's commands, as a document's outline:
//! each how it went, when, how long; nothing of what they printed (Find
//! has that). A click takes the pane there. Newest at the bottom, as the
//! pane has it.

use super::*;

/// A row of the outline: a command, or a line under it.
#[derive(Clone)]
pub struct OutlineRow {
    pub text: String,
    pub right: String,
    /// 0 went well, 1 failed, 2 running.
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
        for (cmd, right, kind, from, _, _) in spans {
            if cmd.is_empty() {
                continue;
            }
            out.push(OutlineRow { text: cmd, right, kind, row: from });
        }
        out
    }

    /// The rows the filter lets through, as fzf matches: each word typed
    /// in order somewhere in the command, any case.
    fn outline_shown(&self, id: PaneId) -> Vec<OutlineRow> {
        let q = self.tools.get(&id).map(|v| v.outline.field.string()).unwrap_or_default();
        self.outline_rows(id).into_iter().filter(|r| fuzzy(&r.text, &q)).collect()
    }

    /// The filter on top; under it the commands, the newest at the foot as
    /// the pane has them, the list held to its foot (the wheel up goes back
    /// in time), a thin bar at the right saying where.
    pub(super) fn draw_outline_tab(&mut self, id: PaneId, r: Rect, ink: Ink, hits: &mut Vec<(Rect, Hit)>) {
        let px = self.pxer();
        let pad = px(6.0);
        let fh = self.fonts.ui.height + px(8.0);
        let field = Rect { x: r.x + pad, y: r.y + pad, w: (r.w - 2 * pad).min(px(260.0)), h: fh };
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
        let fit = ((list.h / rh).max(1) as usize).min(rows.len());
        let n = rows.len();
        // Counted from the foot: 0 is the newest at the bottom.
        let i = Tab::Outline.index();
        let back = self.tools.get(&id).map_or(0, |v| v.scroll[i]).min(n - fit);
        if let Some(v) = self.tools.get_mut(&id) {
            v.scroll[i] = back;
        }
        let end = n - back;
        let start = end - fit;
        let mut y = list.y + list.h - fit as i32 * rh;
        for (k, row) in rows.iter().enumerate().take(end).skip(start) {
            let rr = Rect { x: r.x + px(6.0), y, w: r.w - px(16.0), h: rh };
            self.tools_row_ground(rr, self.tools_lit(id, Hit::Row(k)), ink);
            let iw = px(12.0);
            let mark = Rect { x: rr.x + px(6.0), y: y + (rh - iw) / 2, w: iw, h: iw };
            match row.kind {
                0 => self.canvas.icon_in(icons::CHECK, mark, iw, ink.faint),
                1 => self.canvas.icon_in(icons::CLOSE, mark, iw, ink.dim),
                _ => self.canvas.icon_in(icons::PLAY, mark, iw, ink.dim),
            }
            let rw = self.fonts.ui.width(&row.right);
            self.canvas.text(&mut self.fonts.ui, &row.right, (rr.x + rr.w - px(6.0) - rw) as f32, y + (rh - small) / 2, ink.faint, rr);
            let tx = mark.x + iw + px(8.0);
            self.canvas.text_fit(&mut self.fonts.mono, &row.text, tx, y + (rh - mono) / 2, rr.x + rr.w - px(14.0) - rw - tx, ink.text, rr);
            hits.push((rr, Hit::Row(k)));
            y += rh;
        }
        // More than fit: where these are among them all.
        if n > fit {
            let track = Rect { x: r.x + r.w - px(7.0), y: list.y, w: px(3.0).max(2), h: list.h };
            let th = (track.h as i64 * fit as i64 / n as i64).max(px(16.0) as i64) as i32;
            let ty = track.y + ((track.h - th) as i64 * start as i64 / (n - fit).max(1) as i64) as i32;
            self.canvas.round_fill(Rect { y: ty, h: th, ..track }, track.w / 2, mix(ink.body, ink.text, 40), 255);
        }
    }

    pub(super) fn outline_tab_click(&mut self, id: PaneId, h: Hit) {
        if let Hit::Row(k) = h {
            if let Some(row) = self.outline_shown(id).get(k) {
                let r = row.row;
                self.go_to_row(id, r);
            }
        }
    }

    /// The outline opened at its end: the newest at the bottom, in view.
    pub(in crate::app) fn outline_to_end(&mut self, id: PaneId) {
        if let Some(v) = self.tools.get_mut(&id) {
            v.scroll[Tab::Outline.index()] = 0;
        }
    }
}

/// Outline's own state: its filter.
#[derive(Default)]
pub struct OutlineTab {
    pub field: TextField,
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
