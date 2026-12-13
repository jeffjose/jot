//! Tools' Notes (PC06): what you write about a pane, output you pinned
//! (with where it was), and lines that are commands ("$ make test"), each
//! with a button that runs it in the background: the runbook is notes
//! whose steps run. One list, each note a pane's or global (scope.rs): a
//! pane's Tools shows its own, jot's panel all of them, the global ones
//! first, then each pane's under its name; a note's chip says whose it is
//! and changes it. Kept in the state folder (notes.toml).

use super::scope::Of;
use super::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Serialize, Deserialize)]
pub struct Note {
    pub text: String,
    /// The pane's terminal, and its workspace when it was written.
    #[serde(flatten)]
    pub of: Of,
    #[serde(default)]
    pub ws: u64,
    /// Pinned output, not words written.
    #[serde(default)]
    pub pin: bool,
    /// When, seconds since 1970.
    #[serde(default)]
    pub at: u64,
}

#[derive(Default, Serialize, Deserialize)]
pub struct NoteStore {
    #[serde(default)]
    pub notes: Vec<Note>,
}

#[derive(Default)]
pub struct NotesTab {
    pub field: TextField,
    /// The one whose words are in the field, to change.
    edit: Option<Note>,
}

/// A note by what it is, as its place in the list may have changed (another
/// window's): its words and when they were written.
fn same(a: &Note, b: &Note) -> bool {
    a.at == b.at && a.text == b.text
}

/// The command a note's line is, if it is one: "$ make test".
fn command_of(line: &str) -> Option<&str> {
    let t = line.trim();
    t.strip_prefix("$ ").or_else(|| t.strip_prefix("> ")).map(str::trim).filter(|c| !c.is_empty())
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

impl App {
    /// The workspace pane `id` is in (its id), 0 for none.
    fn ws_of(&self, id: PaneId) -> u64 {
        self.workspaces.iter().find(|w| w.root.contains(id)).map_or(0, |w| w.id)
    }

    /// The notes view `id` shows, a head before the first of each pane's in
    /// jot's panel.
    fn notes_shown(&self, id: PaneId) -> Vec<(Option<PaneId>, Note)> {
        let view = (id != PANEL).then(|| crate::mux::base_id(id));
        let mut groups: Vec<(Option<PaneId>, Vec<&Note>)> = vec![(view, Vec::new())];
        for n in &self.pane_notes.v.notes {
            let o = self.owner(&n.of);
            match groups.iter_mut().find(|(g, _)| *g == o) {
                Some((_, v)) => v.push(n),
                None if view.is_none() => groups.push((o, vec![n])),
                None => {}
            }
        }
        groups.into_iter().flat_map(|(g, v)| v.into_iter().enumerate().map(move |(i, n)| (g.filter(|_| i == 0 && view.is_none()), n.clone()))).collect()
    }

    /// Words, or pinned output, kept for pane `id` (jot's panel: global).
    pub(in crate::app) fn add_note(&mut self, id: PaneId, text: &str, pin: bool) {
        let text = text.trim_end().to_string();
        if text.trim().is_empty() {
            return;
        }
        let note = Note { text, of: self.of_view(id), ws: self.ws_of(id), pin, at: now() };
        self.pane_notes.edit(|s| s.notes.push(note));
        self.tools_touch_all();
    }

    /// From its chip's menu: the `k`-th view `view` shows pane `p`'s from
    /// now on (0: global).
    pub(in crate::app) fn note_scope(&mut self, view: PaneId, k: usize, p: PaneId) {
        let Some((_, n)) = self.notes_shown(view).get(k).cloned() else { return };
        let of = self.of_view(p);
        self.pane_notes.edit(|s| s.notes.iter_mut().filter(|x| same(x, &n)).for_each(|x| x.of = of.clone()));
        self.tools_touch_all();
    }

    /// The selection pinned to the pane's notes, the Notes tab shown.
    pub(in crate::app) fn pin_selection(&mut self) {
        let Some(id) = self.focused() else { return };
        let Some(text) = self.panes.get(&id).and_then(|p| p.term.selection_text()) else { return };
        self.add_note(id, &text, true);
        self.tools_show(id, Tab::Notes);
        self.tools_focus = None;
    }

    /// Words in lines no wider than `room`, in the small font.
    fn wrap_small(&mut self, text: &str, room: i32, max: usize) -> Vec<String> {
        let mut lines = Vec::new();
        for para in text.lines() {
            let mut cur = String::new();
            for word in para.split_whitespace() {
                let next = if cur.is_empty() { word.to_string() } else { format!("{cur} {word}") };
                if !cur.is_empty() && self.fonts.ui.width(&next) > room {
                    lines.push(std::mem::replace(&mut cur, word.to_string()));
                } else {
                    cur = next;
                }
            }
            lines.push(cur);
            if lines.len() >= max {
                break;
            }
        }
        lines.truncate(max);
        lines
    }

    pub(super) fn draw_notes_tab(&mut self, id: PaneId, r: Rect, ink: Ink, hits: &mut Vec<(Rect, Hit)>) {
        let px = self.pxer();
        let pad = px(6.0);
        let small = self.fonts.ui.height;
        let fh = self.fonts.ui.height + px(10.0);
        // The field: a note, or "$ a command".
        let field = Rect { x: r.x + pad, y: r.y + pad, w: r.w - 2 * pad, h: fh };
        self.tools_field(id, field, "Write a note, or $ a command…", ink, hits);
        let notes = self.notes_shown(id);
        let mut y = field.y + fh + px(8.0);
        let bottom = r.y + r.h - px(4.0);
        if notes.is_empty() {
            self.canvas.text(&mut self.fonts.ui, "No notes", (r.x + pad + px(6.0)) as f32, y + px(4.0), ink.faint, r);
            return;
        }
        let (uh, mono) = (self.fonts.ui.height, self.fonts.mono.height);
        let room = r.w - 2 * pad - px(40.0);
        let clip_was = self.canvas.clip.replace(Rect { y, h: (bottom - y).max(0), ..r });
        let skip = self.tools.get(&id).map_or(0, |v| v.scroll[Tab::Notes.index()]).min(notes.len().saturating_sub(1));
        for (k, (_, n)) in notes.iter().enumerate().skip(skip) {
            if y >= bottom {
                break;
            }
            // The pane these are, in jot's panel.
            if let Some(p) = notes[k].0 {
                let hh = row_h(self) + px(2.0);
                let hr = Rect { x: r.x, y, w: r.w, h: hh };
                let on = self.tools_lit(id, Hit::Act(k, 4));
                self.tools_head(p, hr, on, ink);
                hits.push((hr, Hit::Act(k, 4)));
                y += hh + px(2.0);
                if y >= bottom {
                    break;
                }
            }
            let lit = self.tools_lit(id, Hit::Row(k)) || (0..4).any(|a| self.tools_lit(id, Hit::Act(k, a)));
            let x0 = r.x + pad;
            let h;
            if n.pin {
                // Pinned output: in a box, its lines in mono.
                let lines: Vec<&str> = n.text.lines().take(6).collect();
                let lh = mono + px(3.0);
                let bh = lines.len() as i32 * lh + px(12.0);
                let bx = Rect { x: x0, y: y + small + px(4.0), w: r.w - 2 * pad, h: bh };
                let when = format!("Pinned · {}", crate::app::histpop::started(std::time::Duration::from_secs(now().saturating_sub(n.at))));
                self.canvas.text(&mut self.fonts.ui, &when, x0 as f32, y, ink.faint, r);
                self.canvas.round_fill(bx, px(6.0), ink.field, 255);
                let mut ly = bx.y + px(6.0);
                for l in &lines {
                    self.canvas.text_fit(&mut self.fonts.mono, l, bx.x + px(8.0), ly, bx.w - px(16.0), ink.text, bx);
                    ly += lh;
                }
                // Where it was · remove.
                let bh2 = small + px(10.0);
                let by = bx.y + bx.h + px(6.0);
                let mut bxx = x0;
                for (a, label) in [(1u8, "Go to"), (2u8, "Remove")] {
                    let bw = self.fonts.ui.width(label) + px(18.0);
                    let b = Rect { x: bxx, y: by, w: bw, h: bh2 };
                    let on = self.tools_lit(id, Hit::Act(k, a));
                    self.canvas.round_fill(b, px(6.0), if on { ink.lit_row } else { ink.field }, 255);
                    self.canvas.text(&mut self.fonts.ui, label, (b.x + px(9.0)) as f32, b.y + (bh2 - small) / 2, ink.dim, b);
                    hits.push((b, Hit::Act(k, a)));
                    bxx += bw + px(6.0);
                }
                h = by + bh2 - y + px(10.0);
            } else if let Some(cmd) = command_of(&n.text) {
                // A step that runs: ▶, the command, how it last went.
                let rh = row_h(self);
                let rr = Rect { x: r.x + px(6.0), y, w: r.w - px(12.0), h: rh };
                self.tools_row_ground(rr, lit, ink);
                hits.push((rr, Hit::Row(k)));
                let b = Rect { x: rr.x + px(4.0), y: y + (rh - px(24.0)) / 2, w: px(24.0), h: px(24.0) };
                if self.tools_lit(id, Hit::Act(k, 0)) {
                    self.canvas.round_fill(b, px(5.0), mix(ink.body, ink.bgrun, 60), 255);
                }
                self.canvas.icon_in(icons::PLAY, b, px(12.0), ink.bgrun);
                hits.push((b, Hit::Act(k, 0)));
                let last = self.bg_runs.get(&id).and_then(|rs| rs.iter().rev().find(|r| r.cmd == cmd).map(|r| (r.ok(), r.running(), r.started.elapsed())));
                let mut right_w = 0;
                if let Some((ok, running, ago)) = last {
                    let words = if running { "running".to_string() } else { crate::app::histpop::started(ago) };
                    let ww = self.fonts.ui.width(&words);
                    let rx = rr.x + rr.w - px(8.0) - ww;
                    self.canvas.text(&mut self.fonts.ui, &words, rx as f32, y + (rh - small) / 2, ink.faint, rr);
                    let iw = px(11.0);
                    match ok {
                        Some(true) => self.canvas.icon_in(icons::CHECK, Rect { x: rx - iw - px(4.0), y: y + (rh - iw) / 2, w: iw, h: iw }, iw, mix(ink.dim, ink.ok, 210)),
                        Some(false) => self.canvas.icon_in(icons::CLOSE, Rect { x: rx - iw - px(4.0), y: y + (rh - iw) / 2, w: iw, h: iw }, iw, mix(ink.dim, ink.bad, 220)),
                        None => {}
                    }
                    right_w = ww + iw + px(12.0);
                }
                let tx = b.x + b.w + px(6.0);
                self.canvas.text_fit(&mut self.fonts.mono, cmd, tx, y + (rh - mono) / 2, rr.x + rr.w - px(12.0) - right_w - tx, ink.text, rr);
                h = rh;
            } else {
                let lines = self.wrap_small(&n.text, room, 4);
                let lh = uh + px(4.0);
                let bh = lines.len() as i32 * lh + px(8.0);
                let rr = Rect { x: r.x + px(6.0), y, w: r.w - px(12.0), h: bh };
                self.tools_row_ground(rr, lit, ink);
                let mut ly = y + px(4.0);
                for l in &lines {
                    self.canvas.text(&mut self.fonts.ui, l, (x0 + px(6.0)) as f32, ly, ink.text, rr);
                    ly += lh;
                }
                hits.push((rr, Hit::Row(k)));
                h = bh;
            }
            // Whose it is and its × at the right, under the pointer, over
            // the end of a long one (pins have Remove).
            if lit {
                let rh = row_h(self);
                let top = Rect { x: r.x + px(6.0), y, w: r.w - px(12.0), h: if n.pin { small + px(2.0) } else if command_of(&n.text).is_some() { rh } else { uh + px(12.0) } };
                let mut right = top.x + top.w - px(4.0);
                let whose = self.todo_whose(id, &n.of);
                let cover = self.fonts.ui.width(&whose).min(top.w * 2 / 5) + px(36.0) + if n.pin { 0 } else { px(22.0) };
                self.canvas.fill(Rect { x: right - cover, y: top.y + 1, w: cover, h: top.h - 2 }, if n.pin { ink.body } else { ink.lit_row });
                if !n.pin {
                    let xr = Rect { x: right - px(20.0), y: top.y, w: px(20.0), h: top.h };
                    self.canvas.icon_in(icons::CLOSE, xr, px(12.0), if self.tools_lit(id, Hit::Act(k, 2)) { ink.text } else { ink.dim });
                    hits.push((xr, Hit::Act(k, 2)));
                    right = xr.x - px(2.0);
                }
                let on = self.tools_lit(id, Hit::Act(k, 3));
                self.tools_chip(right, top, &whose, None, true, on, Hit::Act(k, 3), ink, hits);
            }
            y += h + px(4.0);
        }
        self.canvas.clip = clip_was;
    }

    pub(super) fn notes_tab_click(&mut self, id: PaneId, h: Hit) {
        let shown = self.notes_shown(id);
        let (Hit::Act(k, _) | Hit::Row(k)) = h else { return };
        let Some((head, n)) = shown.get(k).cloned() else { return };
        // The pane it is about: its own, or, global, the one you are in.
        let pane = if id != PANEL { Some(id) } else { self.owner(&n.of).and_then(|p| self.views(p).into_iter().next()).or_else(|| self.focused()) };
        match h {
            Hit::Act(_, 0) => {
                if let (Some(p), Some(cmd)) = (pane, command_of(&n.text)) {
                    self.bg_start(p, cmd);
                }
            }
            Hit::Act(_, 1) => {
                // Where it was: its first line looked for in the pane, from
                // the end.
                let (Some(p), Some(first)) = (pane, n.text.lines().map(str::trim).find(|l| !l.is_empty())) else { return };
                let total = self.panes.get(&p).map_or(0, |p| p.term.scrollbar().0);
                let found = (0..total).rev().take(50_000).find(|r| self.row_text(p, *r).contains(first));
                match found {
                    Some(row) => {
                        self.go_pane(p);
                        self.go_to_row(p, row);
                    }
                    None => self.toast("Gone from output", "", None, None),
                }
            }
            Hit::Act(_, 2) => self.pane_notes.edit(|s| s.notes.retain(|x| !same(x, &n))),
            Hit::Act(_, 3) => {
                let (now, used) = (self.owner(&n.of), self.pane_notes.v.notes.iter().filter_map(|n| self.owner(&n.of)).collect());
                self.scope_menu(id, now, used, &|p| crate::palette::Action::NoteScope(id, k, p));
            }
            Hit::Act(_, 4) => head.into_iter().for_each(|p| self.go_owner(p)),
            // Its words in the field, to change; Enter puts them in its place.
            Hit::Row(_) if !n.pin => {
                if let Some(v) = self.tools.get_mut(&id) {
                    v.notes.field = TextField::new(&n.text);
                    v.notes.edit = Some(n);
                }
                self.tools_focus = Some(id);
            }
            _ => {}
        }
    }

    pub(super) fn notes_tab_key(&mut self, id: PaneId, code: KeyCode) -> bool {
        if !matches!(code, KeyCode::Enter | KeyCode::NumpadEnter) {
            return false;
        }
        let Some(v) = self.tools.get_mut(&id) else { return false };
        let text = v.notes.field.string();
        v.notes.field = TextField::default();
        match v.notes.edit.take() {
            Some(n) => self.pane_notes.edit(|s| {
                if text.trim().is_empty() {
                    s.notes.retain(|x| !same(x, &n));
                } else {
                    s.notes.iter_mut().filter(|x| same(x, &n)).for_each(|x| x.text = text.trim_end().to_string());
                }
            }),
            None => self.add_note(id, &text, false),
        }
        true
    }

    /// Esc: the one being changed left as it was. True when one was.
    pub(super) fn note_edit_off(&mut self, id: PaneId) -> bool {
        let Some(v) = self.tools.get_mut(&id) else { return false };
        let was = v.notes.edit.take().is_some();
        if was {
            v.notes.field = TextField::default();
        }
        was
    }
}
