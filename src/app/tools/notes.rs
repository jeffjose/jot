//! Tools' Notes (PC06): what you write about a pane, output you pinned
//! (with where it was), and lines that are commands ("$ make test"), each
//! with a button that runs it in the background: the runbook is notes
//! whose steps run. Each note belongs to the pane it was written in and
//! that pane's workspace; the list shows this pane's, the workspace's, or
//! all. Kept in the state folder (notes.toml).

use super::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Serialize, Deserialize)]
pub struct Note {
    pub text: String,
    /// The pane's terminal and its workspace, when it was written.
    #[serde(default)]
    pub pane: u64,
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

impl NoteStore {
    fn path() -> std::path::PathBuf {
        crate::persist::state_dir().join("notes.toml")
    }
    pub fn load() -> NoteStore {
        std::fs::read_to_string(Self::path()).ok().and_then(|t| toml::from_str(&t).ok()).unwrap_or_default()
    }
    fn save(&self) {
        let _ = std::fs::create_dir_all(crate::persist::state_dir());
        if let Ok(t) = toml::to_string(self) {
            let _ = std::fs::write(Self::path(), t);
        }
    }
}

#[derive(Default)]
pub struct NotesTab {
    pub field: TextField,
    pub scope: Scope,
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

    /// The notes pane `id`'s tab shows, with their places in the store.
    fn notes_shown(&self, id: PaneId) -> Vec<(usize, Note)> {
        let scope = self.tools.get(&id).map(|v| v.notes.scope).unwrap_or_default();
        let (pane, ws) = (crate::mux::base_id(id), self.ws_of(id));
        self.pane_notes
            .notes
            .iter()
            .enumerate()
            .filter(|(_, n)| match scope {
                Scope::Pane => n.pane == pane,
                Scope::Workspace => n.ws == ws || n.pane == pane,
                Scope::All => true,
            })
            .map(|(i, n)| (i, n.clone()))
            .collect()
    }

    /// How many notes pane `id` has of its own.
    pub(super) fn note_count(&self, id: PaneId) -> usize {
        let pane = crate::mux::base_id(id);
        self.pane_notes.notes.iter().filter(|n| n.pane == pane).count()
    }

    /// Words, or pinned output, kept for pane `id`.
    pub(in crate::app) fn add_note(&mut self, id: PaneId, text: &str, pin: bool) {
        let text = text.trim_end().to_string();
        if text.trim().is_empty() {
            return;
        }
        let (pane, ws) = (crate::mux::base_id(id), self.ws_of(id));
        self.pane_notes.notes.push(Note { text, pane, ws, pin, at: now() });
        self.pane_notes.save();
        self.tools_touch(id);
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
        let pad = px(10.0);
        let scope = self.tools.get(&id).map(|v| v.notes.scope).unwrap_or_default();
        let chosen = match scope {
            Scope::Pane => 0,
            Scope::Workspace => 1,
            Scope::All => 2,
        };
        let cy = r.y + pad;
        self.tools_choices(r.x + pad, cy, &["This pane", "Workspace", "All"], chosen, ink, hits);
        let small = self.fonts.small.height;
        let fh = self.fonts.ui.height + px(14.0);
        // The field at the foot: a note, or "$ a command".
        let field = Rect { x: r.x + pad, y: r.y + r.h - pad - fh, w: r.w - 2 * pad, h: fh };
        self.tools_field(id, field, "A note, or $ a command", ink, hits);
        let notes = self.notes_shown(id);
        let mut y = cy + small + px(10.0) + px(10.0);
        let bottom = field.y - px(8.0);
        if notes.is_empty() {
            self.canvas.text(&mut self.fonts.small, "Notes for this pane: words, pinned output, $ commands that run.", (r.x + pad + px(2.0)) as f32, y + px(4.0), ink.faint, r);
            return;
        }
        let (uh, mono) = (self.fonts.ui.height, self.fonts.mono.height);
        let room = r.w - 2 * pad - px(40.0);
        let skip = self.tools.get(&id).map_or(0, |v| v.scroll[Tab::Notes.index()]).min(notes.len().saturating_sub(1));
        for (k, (_, n)) in notes.iter().enumerate().skip(skip) {
            if y >= bottom {
                break;
            }
            let lit = self.tools_lit(id, Hit::Row(k)) || (0..3).any(|a| self.tools_lit(id, Hit::Act(k, a)));
            let x0 = r.x + pad;
            let h;
            if n.pin {
                // Pinned output: in a box, its lines in mono.
                let lines: Vec<&str> = n.text.lines().take(6).collect();
                let lh = mono + px(3.0);
                let bh = lines.len() as i32 * lh + px(12.0);
                let bx = Rect { x: x0, y: y + small + px(4.0), w: r.w - 2 * pad, h: bh };
                let when = format!("Pinned · {}", crate::app::histpop::started(std::time::Duration::from_secs(now().saturating_sub(n.at))));
                self.canvas.text(&mut self.fonts.small, &when, x0 as f32, y, ink.faint, r);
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
                for (a, label) in [(1u8, "Where it was"), (2u8, "Remove")] {
                    let bw = self.fonts.small.width(label) + px(18.0);
                    let b = Rect { x: bxx, y: by, w: bw, h: bh2 };
                    let on = self.tools_lit(id, Hit::Act(k, a));
                    self.canvas.round_fill(b, px(6.0), if on { ink.lit_row } else { ink.field }, 255);
                    self.canvas.text(&mut self.fonts.small, label, (b.x + px(9.0)) as f32, b.y + (bh2 - small) / 2, ink.dim, b);
                    hits.push((b, Hit::Act(k, a)));
                    bxx += bw + px(6.0);
                }
                h = by + bh2 - y + px(10.0);
            } else if let Some(cmd) = command_of(&n.text) {
                // A step that runs: ▶, the command, how it last went.
                let rh = row_h(self);
                let rr = Rect { x: r.x + px(6.0), y, w: r.w - px(12.0), h: rh };
                self.tools_row_ground(rr, lit, ink);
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
                    let ww = self.fonts.small.width(&words);
                    let rx = rr.x + rr.w - px(8.0) - ww;
                    self.canvas.text(&mut self.fonts.small, &words, rx as f32, y + (rh - small) / 2, ink.faint, rr);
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
                hits.push((rr, Hit::Row(k)));
                h = rh;
            } else {
                let lines = self.wrap_small(&n.text, room, 4);
                let lh = uh + px(4.0);
                let bh = lines.len() as i32 * lh + px(8.0);
                let rr = Rect { x: r.x + px(6.0), y, w: r.w - px(12.0), h: bh };
                self.tools_row_ground(rr, lit, ink);
                let mut ly = y + px(4.0);
                for l in &lines {
                    self.canvas.text(&mut self.fonts.ui, l, (x0 + px(2.0)) as f32, ly, ink.text, rr);
                    ly += lh;
                }
                hits.push((rr, Hit::Row(k)));
                h = bh;
            }
            // Its × at the right, under the pointer (pins have Remove).
            if lit && !n.pin {
                let xr = Rect { x: r.x + r.w - pad - px(24.0), y: y + px(4.0), w: px(24.0), h: px(24.0) };
                self.canvas.icon_in(icons::CLOSE, xr, px(12.0), if self.tools_lit(id, Hit::Act(k, 2)) { ink.text } else { ink.dim });
                hits.push((xr, Hit::Act(k, 2)));
            }
            y += h + px(4.0);
        }
    }

    pub(super) fn notes_tab_click(&mut self, id: PaneId, h: Hit) {
        let shown = self.notes_shown(id);
        match h {
            Hit::Choice(i) => {
                if let Some(v) = self.tools.get_mut(&id) {
                    v.notes.scope = [Scope::Pane, Scope::Workspace, Scope::All][(i as usize).min(2)];
                    v.scroll[Tab::Notes.index()] = 0;
                }
            }
            Hit::Act(k, 0) => {
                if let Some(cmd) = shown.get(k).and_then(|(_, n)| command_of(&n.text).map(str::to_string)) {
                    self.bg_start(id, &cmd);
                }
            }
            Hit::Act(k, 1) => {
                // Where it was: its first line looked for in the pane, from
                // the end.
                let Some(first) = shown.get(k).and_then(|(_, n)| n.text.lines().find(|l| !l.trim().is_empty()).map(|l| l.trim().to_string())) else { return };
                let total = self.panes.get(&id).map_or(0, |p| p.term.scrollbar().0);
                let found = (0..total).rev().take(50_000).find(|r| self.row_text(id, *r).contains(&first));
                match found {
                    Some(row) => self.go_to_row(id, row),
                    None => self.toast("Not in this pane's output any more", "", None, None),
                }
            }
            Hit::Act(k, 2) => {
                if let Some((i, _)) = shown.get(k) {
                    self.pane_notes.notes.remove(*i);
                    self.pane_notes.save();
                }
            }
            Hit::Row(k) => {
                // A note clicked: back into the field to change.
                if let Some((i, n)) = shown.get(k).cloned() {
                    if !n.pin {
                        self.pane_notes.notes.remove(i);
                        self.pane_notes.save();
                        if let Some(v) = self.tools.get_mut(&id) {
                            v.notes.field = TextField::new(&n.text);
                        }
                        self.tools_focus = Some(id);
                    }
                }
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
        self.add_note(id, &text, false);
        true
    }
}
