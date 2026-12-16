//! Tools' Find (PC02): Ctrl F. Words looked for in the pane's output, by
//! what ran: the last command, all of it, or what ran in the background;
//! or only the errors. Results listed under the command they came from; a
//! click (or Enter) takes the pane there, the line lit.

use super::*;

/// What a line must hold to count as an error.
const ERROR_WORDS: [&str; 6] = ["error", "failed", "panicked", "exception", "fatal", "traceback"];

pub(in crate::app) fn is_error(line: &str) -> bool {
    let b = line.as_bytes();
    ERROR_WORDS.iter().any(|w| super::super::finder::find_ascii_ci(b, w.as_bytes()).is_some())
}

#[derive(Default)]
pub struct FindTab {
    pub field: TextField,
    /// The last command only (else the whole pane), the background runs
    /// as well.
    pub last: bool,
    pub bg: bool,
    pub errors: bool,
    pub results: Vec<FindRow>,
    pub sel: usize,
}

#[derive(Clone)]
pub struct FindRow {
    /// A command's heading (not a result): what ran, when.
    pub head: bool,
    pub text: String,
    /// Where it is: the pane's row, or a background run's line.
    pub row: Option<u64>,
    pub run: Option<(usize, usize)>,
    /// The match, in chars.
    pub hit: Option<(usize, usize)>,
}

/// Where `q` is in `line`, ignoring case, in chars.
/// Fast zero-alloc AVX2 SIMD path for ASCII queries; pre-lowered `ql` for Unicode.
fn find_in_prepared(line: &str, q: &str, q_ascii: bool, ql: &[char]) -> Option<(usize, usize)> {
    if q.is_empty() {
        return None;
    }
    if q_ascii {
        let byte_pos = super::super::finder::find_ascii_ci(line.as_bytes(), q.as_bytes())?;
        let char_pos = if line.is_ascii() { byte_pos } else { line[..byte_pos].chars().count() };
        return Some((char_pos, char_pos + q.len()));
    }
    let lower: Vec<char> = line.to_lowercase().chars().collect();
    (0..=lower.len().saturating_sub(ql.len())).find(|&i| lower[i..].starts_with(ql)).map(|i| (i, i + ql.len()))
}

impl App {
    /// The results looked for again (the words, the scope or the output
    /// changed).
    pub(in crate::app) fn find_refresh(&mut self, id: PaneId) {
        let Some(v) = self.tools.get(&id) else { return };
        let (q, last, bg, errors) = (v.find.field.string(), v.find.last, v.find.bg, v.find.errors);
        let q = q.trim().to_string();
        let q_ascii = q.is_ascii();
        let ql: Vec<char> = if q_ascii || q.is_empty() { Vec::new() } else { q.to_lowercase().chars().collect() };
        let mut rows: Vec<FindRow> = Vec::new();
        let push_match = |rows: &mut Vec<FindRow>, any: &mut bool, head: &str, line: String, row: Option<u64>, run: Option<(usize, usize)>| -> bool {
            if rows.len() > 600 {
                return false;
            }
            if errors && !is_error(&line) {
                return true;
            }
            let hit = find_in_prepared(&line, &q, q_ascii, &ql);
            let wanted = if errors { q.is_empty() || hit.is_some() } else { hit.is_some() };
            if !wanted {
                return true;
            }
            if !*any && !head.is_empty() {
                rows.push(FindRow { head: true, text: head.to_string(), row: None, run: None, hit: None });
            }
            *any = true;
            rows.push(FindRow { head: false, text: line, row, run, hit });
            true
        };
        if let Some(p) = self.panes.get(&id) {
            // By command: its rows from where it was typed to where the next
            // one was. Every one, or the last only.
            let mut spans: Vec<(String, u64, u64)> = p.shell.blocks.iter().map(|b| (format!("{} · {}", commands::without_cd(&b.command).trim(), crate::app::histpop::started(b.at.elapsed() + b.took)), b.out, b.end)).collect();
            if let Some((since, start, cmd)) = p.shell.running.as_ref().filter(|_| !p.shell.at_prompt) {
                let (_, cur) = p.term.cursor_now();
                spans.push((format!("{} · {}", commands::without_cd(cmd).trim(), crate::app::histpop::started(since.elapsed())), p.shell.out_row.max(*start), cur));
            }
            if spans.is_empty() {
                // A shell without marks: the whole of it, as one, no heading.
                let (total, _, _) = p.term.scrollbar();
                spans.push((String::new(), 0, total.saturating_sub(1)));
            }
            let spans: Vec<(String, u64, u64)> = if last { spans.into_iter().last().into_iter().collect() } else { spans };
            let cols = p.cols;
            let mut cbuf = Vec::with_capacity(cols as usize);
            let mut line_buf = String::with_capacity(cols as usize);
            'outer: for (head, from, to) in spans {
                let to = to.min(from + 20_000);
                let mut any = false;
                for r in from..=to {
                    if rows.len() > 600 {
                        break 'outer;
                    }
                    p.term.screen_row_chars(r, cols, &mut cbuf);
                    let mut end = cbuf.len();
                    while end > 0 && (cbuf[end - 1] == '\0' || cbuf[end - 1].is_whitespace()) {
                        end -= 1;
                    }
                    if end == 0 {
                        continue;
                    }
                    line_buf.clear();
                    for &c in &cbuf[..end] {
                        line_buf.push(if c == '\0' { ' ' } else { c });
                    }
                    if line_buf.trim().is_empty() {
                        continue;
                    }
                    if errors && !is_error(&line_buf) {
                        continue;
                    }
                    let hit = find_in_prepared(&line_buf, &q, q_ascii, &ql);
                    let wanted = if errors { q.is_empty() || hit.is_some() } else { hit.is_some() };
                    if !wanted {
                        continue;
                    }
                    if !any && !head.is_empty() {
                        rows.push(FindRow { head: true, text: head.clone(), row: None, run: None, hit: None });
                    }
                    any = true;
                    rows.push(FindRow { head: false, text: line_buf.clone(), row: Some(r), run: None, hit });
                }
            }
        }
        if bg && rows.len() <= 600 {
            let runs: Vec<(String, Vec<String>)> = self.bg_runs.get(&id).map(|rs| rs.iter().map(|r| (r.cmd.clone(), r.lines())).collect()).unwrap_or_default();
            for (k, (cmd, lines)) in runs.into_iter().enumerate() {
                if rows.len() > 600 {
                    break;
                }
                let head = format!("{cmd} · background");
                let mut any = false;
                for (i, l) in lines.into_iter().enumerate() {
                    if !push_match(&mut rows, &mut any, &head, l, None, Some((k, i))) {
                        break;
                    }
                }
            }
        }
        if let Some(v) = self.tools.get_mut(&id) {
            v.find.results = rows;
            v.find.sel = v.find.results.iter().position(|r| !r.head).unwrap_or(0);
            v.scroll[Tab::Find.index()] = 0;
        }
    }

    pub(super) fn draw_find_tab(&mut self, id: PaneId, r: Rect, ink: Ink, hits: &mut Vec<(Rect, Hit)>) {
        let px = self.pxer();
        let pad = px(6.0);
        let fh = self.fonts.ui.height + px(8.0);
        // The field the panel's width; its filters inside it at the right,
        // as VS Code's find box has its own: the last command only, the
        // background runs too, the errors only (each lit when on, named on
        // hover). The whole pane when none is.
        let (last, bg, errors) = self.tools.get(&id).map_or((false, false, false), |v| (v.find.last, v.find.bg, v.find.errors));
        let tb = fh - px(6.0);
        let toggles = [(1u8, icons::TERMINAL, last), (2u8, icons::LAYERS, bg), (3u8, icons::DANGER, errors)];
        let reserve = toggles.len() as i32 * (tb + px(2.0)) + px(4.0);
        let field = Rect { x: r.x + pad, y: r.y + pad, w: r.w - 2 * pad, h: fh };
        let typed = self.tools.get(&id).is_some_and(|v| !v.find.field.string().trim().is_empty());
        // The count, before the × (room kept for it in the field).
        let count = self.tools.get(&id).map(|v| v.find.results.iter().filter(|r| !r.head).count()).unwrap_or(0).to_string();
        let cw = if typed || errors { self.fonts.ui.width(&count) + px(8.0) } else { 0 };
        self.tools_field_in(id, field, "Find", reserve + cw, ink, hits);
        if cw > 0 {
            let small = self.fonts.ui.height;
            let cx = field.x + field.w - reserve - cw;
            self.canvas.text(&mut self.fonts.ui, &count, cx as f32, field.y + (field.h - small) / 2, ink.faint, field);
        }
        let mut tx = field.x + field.w - reserve + px(2.0);
        for (k, icon, on) in toggles {
            let b = Rect { x: tx, y: field.y + (fh - tb) / 2, w: tb, h: tb };
            let lit = self.tools_lit(id, Hit::Choice(k));
            if on {
                self.canvas.round_fill(b, px(4.0), mix(ink.field, ink.text, 40), 255);
            } else if lit {
                self.canvas.round_fill(b, px(4.0), mix(ink.field, ink.text, 18), 255);
            }
            self.canvas.icon_in(icon, b, px(13.0), if on || lit { ink.text } else { ink.dim });
            hits.push((b, Hit::Choice(k)));
            tx += tb + px(2.0);
        }
        let Some(v) = self.tools.get(&id) else { return };
        let sel = v.find.sel;
        let total_rows = v.find.results.len();
        let list = Rect { x: r.x, y: field.y + fh + px(6.0), w: r.w, h: r.y + r.h - (field.y + fh + px(6.0)) };
        if !typed && !errors {
            return;
        }
        if total_rows == 0 {
            self.canvas.text(&mut self.fonts.ui, "No matches", (field.x + px(2.0)) as f32, list.y + px(6.0), ink.faint, list);
            return;
        }
        let (top, end_i, rh) = self.tools_window(id, list, total_rows);
        let rows: Vec<FindRow> = self.tools.get(&id).map(|v| v.find.results[top..end_i].to_vec()).unwrap_or_default();
        let mut y = list.y;
        let mono = self.fonts.mono.height;
        for (off, row) in rows.iter().enumerate() {
            let k = top + off;
            let rr = Rect { x: r.x + px(6.0), y, w: r.w - px(12.0), h: rh };
            if row.head {
                let uh = self.fonts.ui.height;
                self.canvas.text_fit(&mut self.fonts.ui, &row.text, rr.x + px(6.0), y + rh - uh - px(3.0), rr.w - px(12.0), ink.faint, rr);
            } else {
                let on = k == sel || self.tools_lit(id, Hit::Row(k));
                self.tools_row_ground(rr, on, ink);
                let tx = rr.x + px(8.0);
                let room = rr.w - px(16.0);
                let ty = y + (rh - mono) / 2;
                // The match lit under its letters.
                let text: String = row.text.trim_start().to_string();
                let lead = row.text.chars().count() - text.chars().count();
                if let Some((a, b)) = row.hit {
                    let (a, b) = (a.saturating_sub(lead), b.saturating_sub(lead));
                    let before: String = text.chars().take(a).collect();
                    let mid: String = text.chars().skip(a).take(b - a).collect();
                    let x0 = tx + self.fonts.mono.width(&before);
                    let w = self.fonts.mono.width(&mid);
                    if x0 < tx + room {
                        self.canvas.round_fill(Rect { x: x0 - 1, y: ty - 1, w: (w + 2).min(tx + room - x0), h: mono + 2 }, px(3.0), mix(ink.body, ink.warn, 90), 255);
                    }
                }
                let color = ink.text;
                self.canvas.text_fit(&mut self.fonts.mono, &text, tx, ty, room, color, rr);
                hits.push((rr, Hit::Row(k)));
            }
            y += rh;
        }
    }

    pub(super) fn find_tab_click(&mut self, id: PaneId, h: Hit) {
        match h {
            Hit::Choice(i) => {
                if let Some(v) = self.tools.get_mut(&id) {
                    match i {
                        0 => v.find.last = false,
                        1 => v.find.last = !v.find.last,
                        2 => v.find.bg = !v.find.bg,
                        _ => v.find.errors = !v.find.errors,
                    }
                }
                self.find_refresh(id);
            }
            Hit::Row(k) => {
                if let Some(v) = self.tools.get_mut(&id) {
                    v.find.sel = k;
                }
                self.find_go(id);
            }
            _ => {}
        }
    }

    /// Result `k` picked (from its menu) and shown where it is.
    pub(in crate::app) fn find_pick(&mut self, id: PaneId, k: usize) {
        if let Some(v) = self.tools.get_mut(&id) {
            v.find.sel = k;
        }
        self.find_go(id);
        self.tools_touch(id);
    }

    /// A result right clicked: its menu.
    pub(super) fn find_row_menu(&mut self, id: PaneId, k: usize) {
        use crate::palette::{Action, Item};
        let Some(v) = self.tools.get(&id) else { return };
        let Some(row) = v.find.results.get(k).filter(|r| !r.head) else { return };
        let line = row.text.trim().to_string();
        let all = v.find.results.iter().filter(|r| !r.head).map(|r| r.text.trim_end()).collect::<Vec<_>>().join("\n");
        let item = |label: &str, action: Action| Some(Item { label: label.into(), hint: String::new(), action });
        self.open_items_menu(vec![
            item("Copy", Action::CopyText(line.clone())),
            item("Copy all results", Action::CopyText(all)),
            None,
            item("Go to", Action::FindGo(id, k)),
            item("Pin to Notes", Action::NoteLine(id, line)),
        ]);
        if let Some(m) = &mut self.menu {
            let dim = self.cur_theme.chrome().dim;
            m.icons = vec![Some((icons::COPY, dim)), Some((icons::COPY, dim)), None, Some((icons::EYE, dim)), Some((icons::PENCIL, dim))];
        }
    }

    /// The picked result shown where it is.
    fn find_go(&mut self, id: PaneId) {
        let Some(row) = self.tools.get(&id).and_then(|v| v.find.results.get(v.find.sel).cloned()) else { return };
        if let Some(r) = row.row {
            self.go_to_row(id, r);
        } else if let Some((k, _)) = row.run {
            // A background run's line: that run, in its tab.
            if let Some(v) = self.tools.get_mut(&id) {
                v.bg.sel = Some(k);
                v.tab = Tab::Background;
            }
            self.tools_focus = None;
        }
    }

    pub(super) fn find_tab_key(&mut self, id: PaneId, code: KeyCode) -> bool {
        let Some(v) = self.tools.get_mut(&id) else { return false };
        let rows = &v.find.results;
        let step = |from: usize, down: bool| -> usize {
            let mut i = from;
            loop {
                let next = if down { i + 1 } else { i.checked_sub(1).unwrap_or(usize::MAX) };
                if next >= rows.len() {
                    return from;
                }
                i = next;
                if !rows[i].head {
                    return i;
                }
            }
        };
        match code {
            KeyCode::ArrowDown => v.find.sel = step(v.find.sel, true),
            KeyCode::ArrowUp => v.find.sel = step(v.find.sel, false),
            KeyCode::Enter | KeyCode::NumpadEnter => {
                self.find_go(id);
                return true;
            }
            _ => return false,
        }
        // The picked one kept in view.
        let sel = v.find.sel;
        let i = Tab::Find.index();
        if sel < v.scroll[i] {
            v.scroll[i] = sel;
        } else if sel >= v.scroll[i] + 8 {
            v.scroll[i] = sel - 7;
        }
        true
    }
}
