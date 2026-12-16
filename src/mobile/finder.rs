//! The switcher, the phone's Ctrl K: a tap on the app bar's title. A page
//! up from the bottom, a field with the keyboard up, the terminals shown
//! last first; typed, every terminal whose name, folder or workspace has
//! it, the closest first. A tap, or Enter, goes there.

use super::*;
use crate::canvas::{icons, mix};

impl Mobile {
    pub(super) fn open_finder(&mut self) {
        self.query.clear();
        self.finder.go(true);
        self.drawer.go(false);
        self.set_keyboard(true);
        self.dirty = true;
    }

    pub(super) fn close_finder(&mut self) {
        self.finder.go(false);
        self.set_keyboard(false);
        self.dirty = true;
    }

    /// The terminal picked in it: gone to.
    pub(super) fn found(&mut self, id: u64) {
        self.show(id);
        self.close_finder();
    }

    /// The workspace a terminal is in, by name.
    fn workspace_of(&self, id: u64) -> String {
        self.workspaces.iter().find(|w| w.panes.contains(&id)).map(|w| w.name.clone()).unwrap_or_default()
    }

    /// What it lists: with nothing typed, the ones shown last, then the
    /// rest in the drawer's order; typed, those that have it, the best
    /// first (the name before the folder, whole words before letters in
    /// order).
    pub(super) fn finder_list(&self) -> Vec<u64> {
        let mut all: Vec<u64> = self.workspaces.iter().flat_map(|w| w.panes.iter().copied()).filter(|p| self.terms.contains_key(p)).collect();
        let mut loose: Vec<u64> = self.terms.keys().copied().filter(|p| !all.contains(p)).collect();
        loose.sort();
        all.extend(loose);
        let q = self.query.trim().to_lowercase();
        if q.is_empty() {
            let mut out: Vec<u64> = self.prefs.recent.iter().copied().filter(|r| self.terms.contains_key(r)).collect();
            out.extend(all.into_iter().filter(|p| !self.prefs.recent.contains(p)));
            return out;
        }
        let mut scored: Vec<(i32, usize, u64)> = all
            .into_iter()
            .enumerate()
            .filter_map(|(i, id)| {
                let name = self.name_of(id).to_lowercase();
                let rest = format!("{} {}", self.folder_of(id), self.workspace_of(id)).to_lowercase();
                let score = if name.starts_with(&q) {
                    0
                } else if name.contains(&q) {
                    1
                } else if rest.contains(&q) {
                    2
                } else if in_order(&q, &format!("{name} {rest}")) {
                    3
                } else {
                    return None;
                };
                Some((score, i, id))
            })
            .collect();
        scored.sort();
        scored.into_iter().map(|s| s.2).collect()
    }

    /// A key while it is up: the field's, or Enter to go, Esc to leave.
    pub(super) fn finder_key(&mut self, named: Option<&winit::keyboard::NamedKey>, text: &str) {
        use winit::keyboard::NamedKey;
        match named {
            Some(NamedKey::Backspace) => {
                self.query.pop();
            }
            Some(NamedKey::Enter) => {
                if let Some(id) = self.finder_list().first().copied() {
                    self.found(id);
                }
            }
            Some(NamedKey::Escape) => self.close_finder(),
            _ => {
                if !text.is_empty() && !text.chars().any(|c| c.is_control()) {
                    self.query.push_str(text);
                }
            }
        }
        self.dirty = true;
    }

    pub(super) fn draw_finder(&mut self) {
        let p = self.finder.shown();
        if p <= 0.001 {
            return;
        }
        let c = self.theme.chrome();
        let (w, h) = (self.canvas.width, self.canvas.height);
        let s = self.scale;
        let y0 = ((1.0 - p) * h as f32).round() as i32;
        let page = Rect { x: 0, y: y0, w, h };
        let ground = mix(self.theme.bg, c.text, 10);
        self.canvas.round_fill(page, dp(s, 24.0), ground, 255);
        self.hits.push((page, Hit::Panel));
        // The field, and Cancel.
        let top = y0 + self.top_inset() + dp(s, 14.0);
        let cancel_w = self.ty.body.width("Cancel") + dp(s, 24.0);
        let field = Rect { x: dp(s, 16.0), y: top, w: w - dp(s, 32.0) - cancel_w, h: dp(s, 48.0) };
        self.canvas.round_fill(field, dp(s, 24.0), mix(ground, c.text, 24), 255);
        let ib = Rect { x: field.x + dp(s, 12.0), y: field.y, w: dp(s, 24.0), h: field.h };
        self.canvas.icon_in(icons::SEARCH, ib, dp(s, 18.0), c.dim);
        let tx = ib.x + ib.w + dp(s, 8.0);
        let ty = field.y + (field.h - self.ty.body.height) / 2;
        let room = field.x + field.w - tx - dp(s, 12.0);
        let typed = self.query.clone();
        if typed.is_empty() {
            self.canvas.text_fit(&mut self.ty.body, "Go to a terminal", tx, ty, room, c.dim, field);
            self.canvas.fill(Rect { x: tx, y: ty, w: dp(s, 2.0), h: self.ty.body.height }, c.text);
        } else {
            let used = self.canvas.text_fit(&mut self.ty.body, &typed, tx, ty, room, c.text, field);
            self.canvas.fill(Rect { x: used + dp(s, 1.0), y: ty, w: dp(s, 2.0), h: self.ty.body.height }, c.text);
        }
        self.hits.push((field, Hit::Search));
        let cancel = Rect { x: field.x + field.w, y: field.y, w: cancel_w + dp(s, 16.0), h: field.h };
        let cty = cancel.y + (cancel.h - self.ty.body.height) / 2;
        self.canvas.text(&mut self.ty.body, "Cancel", (cancel.x + dp(s, 14.0)) as f32, cty, c.text, cancel);
        self.hits.push((cancel, Hit::Scrim));
        // What it finds.
        let mut y = field.y + field.h + dp(s, 18.0);
        let label = if typed.is_empty() { "RECENT" } else { "TERMINALS" };
        self.canvas.text(&mut self.ty.label, label, (dp(s, 26.0)) as f32, y, c.dim, page);
        y += self.ty.label.height + dp(s, 8.0);
        let list = Rect { x: 0, y, w, h: h - y };
        let found = self.finder_list();
        if found.is_empty() {
            self.canvas.text(&mut self.ty.body, "No terminal has that", dp(s, 26.0) as f32, y + dp(s, 12.0), c.dim, list);
        }
        let row_h = dp(s, 64.0);
        for (i, id) in found.into_iter().enumerate() {
            let r = Rect { x: dp(s, 10.0), y: y + i as i32 * row_h, w: w - dp(s, 20.0), h: row_h - dp(s, 4.0) };
            if r.y + r.h > h {
                break;
            }
            let name = self.name_of(id);
            let ws = self.workspace_of(id);
            let under = if ws.is_empty() { self.folder_of(id) } else { format!("{} · {ws}", self.folder_of(id)) };
            let icon = if name.contains("claude") || name.contains("opus") { icons::PROG_CLAUDE } else { icons::TERMINAL };
            let dot = self.terms.get(&id).and_then(|t| if t.waits.is_some() { Some(0xF0B43C) } else { t.busy.then_some(0x3DDC84) });
            // The first is where Enter goes.
            let first = i == 0 && !typed.is_empty();
            self.panel_row(r, list, icon, &name, &under, first || Some(id) == self.current && typed.is_empty(), dot);
            self.hits.push((r, Hit::Found(id)));
        }
    }
}

/// Whether `q`'s letters are in `s`, in order.
fn in_order(q: &str, s: &str) -> bool {
    let mut it = s.chars();
    q.chars().filter(|c| !c.is_whitespace()).all(|c| it.any(|x| x == c))
}
