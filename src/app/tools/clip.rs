//! Tools' Clipboard (PC07): what was copied in this pane, in its
//! workspace, or everywhere (the clipboard history, clips.rs). A click
//! puts it at the prompt; the pin keeps it. Ctrl Shift H's history stays
//! as the quick way.

use super::*;

#[derive(Default)]
pub struct ClipTab {
    pub scope: Scope,
}

/// What kind of thing a clip is, by its look: a link, a path, words.
fn mark_of(text: &str) -> char {
    let t = text.trim();
    if t.contains("://") {
        icons::OPEN
    } else if t.starts_with('/') || t.starts_with("~/") {
        icons::FOLDER
    } else {
        icons::COPY
    }
}

fn ago(at: u64) -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let s = now.saturating_sub(at);
    match s {
        0..=59 => "now".into(),
        60..=3599 => format!("{}m", s / 60),
        3600..=86_399 => format!("{}h", s / 3600),
        _ => format!("{}d", s / 86_400),
    }
}

impl App {
    /// The clips pane `id`'s tab shows: (place in the history, text, when,
    /// kept).
    fn clips_shown(&mut self, id: PaneId) -> Vec<(usize, String, u64, bool)> {
        let scope = self.tools.get(&id).map(|v| v.clip.scope).unwrap_or_default();
        let pane = crate::mux::base_id(id);
        let ws = self.workspaces.iter().find(|w| w.root.contains(id)).map_or(0, |w| w.id);
        let store = self.clips.get_or_insert_with(super::super::clips::Store::load);
        store
            .clips
            .iter()
            .enumerate()
            .filter(|(_, c)| match scope {
                Scope::Pane => c.pane == pane,
                Scope::Workspace => c.ws == ws || c.pane == pane,
                Scope::All => true,
            })
            .take(200)
            .map(|(i, c)| (i, c.text.clone(), c.at, c.pinned))
            .collect()
    }

    pub(super) fn draw_clip_tab(&mut self, id: PaneId, r: Rect, ink: Ink, hits: &mut Vec<(Rect, Hit)>) {
        let px = self.pxer();
        let pad = px(10.0);
        let scope = self.tools.get(&id).map(|v| v.clip.scope).unwrap_or_default();
        let chosen = match scope {
            Scope::Pane => 0,
            Scope::Workspace => 1,
            Scope::All => 2,
        };
        let small = self.fonts.small.height;
        self.tools_choices(r.x + pad, r.y + pad, &["This pane", "Workspace", "All"], chosen, ink, hits);
        let clips = self.clips_shown(id);
        let list = Rect { x: r.x, y: r.y + pad + small + px(20.0), w: r.w, h: r.h - (pad + small + px(20.0)) };
        if clips.is_empty() {
            let words = match scope {
                Scope::Pane => "Nothing copied in this pane yet.",
                Scope::Workspace => "Nothing copied in this workspace yet.",
                Scope::All => "Nothing copied yet.",
            };
            self.canvas.text(&mut self.fonts.small, words, (r.x + pad + px(2.0)) as f32, list.y + px(4.0), ink.faint, r);
            return;
        }
        let (top, end, rh) = self.tools_window(id, list, clips.len());
        let mono = self.fonts.mono.height;
        let iw = px(13.0);
        let mut y = list.y;
        for (k, (_, text, at, kept)) in clips.iter().enumerate().take(end).skip(top) {
            let rr = Rect { x: r.x + px(6.0), y, w: r.w - px(12.0), h: rh };
            let lit = self.tools_lit(id, Hit::Row(k)) || self.tools_lit(id, Hit::Act(k, 0)) || self.tools_lit(id, Hit::Act(k, 1));
            self.tools_row_ground(rr, lit, ink);
            self.canvas.icon_in(mark_of(text), Rect { x: rr.x + px(8.0), y: y + (rh - iw) / 2, w: iw, h: iw }, iw, ink.dim);
            // At its right: when; under the pointer, put at the prompt and
            // keep.
            let mut right = rr.x + rr.w - px(4.0);
            if lit || *kept {
                for (a, icon) in [(1u8, icons::PIN), (0u8, icons::ARROW_DOWN)] {
                    if a == 0 && !lit {
                        continue;
                    }
                    let b = Rect { x: right - px(24.0), y: y + (rh - px(24.0)) / 2, w: px(24.0), h: px(24.0) };
                    if self.tools_lit(id, Hit::Act(k, a)) {
                        self.canvas.round_fill(b, px(5.0), mix(ink.lit_row, ink.text, 30), 255);
                    }
                    let color = if a == 1 && *kept { ink.text } else { ink.dim };
                    self.canvas.icon_in(icon, b, px(13.0), color);
                    hits.push((b, Hit::Act(k, a)));
                    right = b.x;
                }
            }
            let when = ago(*at);
            let ww = self.fonts.small.width(&when);
            self.canvas.text(&mut self.fonts.small, &when, (right - px(6.0) - ww) as f32, y + (rh - small) / 2, ink.faint, rr);
            let first = text.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim();
            let tx = rr.x + px(8.0) + iw + px(10.0);
            self.canvas.text_fit(&mut self.fonts.mono, first, tx, y + (rh - mono) / 2, right - px(14.0) - ww - tx, ink.text, rr);
            hits.insert(0, (rr, Hit::Row(k)));
            y += rh;
        }
    }

    pub(super) fn clip_tab_click(&mut self, id: PaneId, h: Hit) {
        let clips = self.clips_shown(id);
        match h {
            Hit::Choice(i) => {
                if let Some(v) = self.tools.get_mut(&id) {
                    v.clip.scope = [Scope::Pane, Scope::Workspace, Scope::All][(i as usize).min(2)];
                    v.scroll[Tab::Clipboard.index()] = 0;
                }
            }
            Hit::Row(k) | Hit::Act(k, 0) => {
                // At the prompt, as if pasted.
                if let Some((_, text, _, _)) = clips.get(k) {
                    if let Some(p) = self.panes.get(&id) {
                        p.pty.write(&p.term.encode_paste(text));
                    }
                    self.tools_focus = None;
                }
            }
            Hit::Act(k, 1) => {
                if let Some((i, ..)) = clips.get(k) {
                    if let Some(store) = self.clips.as_mut() {
                        if let Some(c) = store.clips.get_mut(*i) {
                            c.pinned = !c.pinned;
                        }
                        store.save();
                    }
                }
            }
            _ => {}
        }
    }
}
