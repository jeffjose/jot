//! Tools: a pane's own panel, DevTools' way (18 on the "jot: not built
//! yet" canvas, PC00–PC11). Docked at the pane's right (or bottom, left,
//! top, from its ⋮), its tabs: Find, Outline, Background, Timers, Notes, To-do,
//! Clipboard. Each pane has its own, open or shut, on its own side; the
//! last tab used is the one it opens at. The pane gives up part of its
//! room for it (lay_out): the panel is a card of its own beside it, its
//! tab strip level with the pane's header.
//!
//! Ctrl Shift I (or J) opens or shuts it; Ctrl F opens it at Find, Ctrl Shift O
//! at Outline; the header's Tools button and the pane's menu too. Esc in
//! it goes back to the pane.

mod background;
mod clip;
mod find;
mod notes;
mod outline;
mod scope;
mod todo;

use super::panel::PANEL;
use super::*;
use crate::canvas::{icons, mix};
use crate::field::{Outcome, TextField};
use winit::event::KeyEvent;
use winit::keyboard::{KeyCode, PhysicalKey};

pub(super) use background::{Run, Timer};
pub(super) use notes::NoteStore;
pub(super) use scope::Kept;
pub(super) use todo::{TodoDrag, TodoStore};
pub(in crate::app) use find::is_error;

/// Where the panel sits in the pane's room.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Dock {
    #[default]
    Right,
    Bottom,
    Left,
    Top,
}

impl Dock {
    pub const ALL: [Dock; 4] = [Dock::Right, Dock::Bottom, Dock::Left, Dock::Top];
    pub fn name(self) -> &'static str {
        match self {
            Dock::Right => "Right",
            Dock::Bottom => "Bottom",
            Dock::Left => "Left",
            Dock::Top => "Top",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
pub enum Tab {
    #[default]
    Find,
    Outline,
    Background,
    Timers,
    Notes,
    Clipboard,
    Todo,
}

impl Tab {
    /// By number, as they are kept (state/tools): a new one last.
    pub const ALL: [Tab; 7] = [Tab::Find, Tab::Outline, Tab::Background, Tab::Timers, Tab::Notes, Tab::Clipboard, Tab::Todo];
    /// As they are shown.
    const SHOWN: [Tab; 7] = [Tab::Find, Tab::Outline, Tab::Background, Tab::Timers, Tab::Notes, Tab::Todo, Tab::Clipboard];
    pub fn name(self) -> &'static str {
        match self {
            Tab::Find => "Find",
            Tab::Outline => "History",
            Tab::Background => "Background",
            Tab::Timers => "Timers",
            Tab::Notes => "Notes",
            Tab::Clipboard => "Clipboard",
            Tab::Todo => "To-do",
        }
    }
    fn index(self) -> usize {
        Tab::ALL.iter().position(|t| *t == self).unwrap_or(0)
    }
}

/// Whose things a list shows: this pane's, its workspace's, all.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Scope {
    #[default]
    Pane,
    Workspace,
    All,
}

/// What can be pressed in a panel.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Hit {
    Tab(Tab),
    Dock,
    /// One of the sides it can dock at, in the row ⋮ opens (by Dock::ALL's place).
    DockTo(u8),
    /// The menu ⋮ opens: anywhere on it, and its Close.
    Menu,
    MenuClose,
    /// × in a text field: cleared.
    Clear,
    /// The Clipboard tab's bar (by place: Copy, Paste, Pin, Save as set,
    /// Delete, Join) and how its list is grouped.
    Bar(u8),
    Group,
    /// », the tabs that do not fit.
    More,
    Close,
    /// A tab's text field.
    Field,
    /// A choice in a tab's row of choices (scope, kind), by its place.
    Choice(u8),
    /// A row of a tab's list, by its place in it.
    Row(usize),
    /// A button on a row (by the row's place and the button's).
    Act(usize, u8),
    /// Anywhere else in it.
    Body,
}

/// A pane's panel: shown or not, where, how big, which tab, and each tab's
/// own state.
#[derive(Default)]
pub struct ToolsView {
    pub open: bool,
    pub dock: Dock,
    pub tab: Tab,
    /// Its width (docked at a side) or height (at the top or bottom) as
    /// dragged; 0: as it comes.
    pub size: i32,
    /// How far each tab's list is scrolled, in rows.
    pub scroll: [usize; 7],
    pub lit: Option<Hit>,
    /// ⋮ pressed: the sides it can dock at shown in a row beside it, since when (they slide out).
    pub docking: Option<std::time::Instant>,
    /// The tabs behind », as last drawn.
    pub hidden: Vec<Tab>,
    pub find: find::FindTab,
    pub bg: background::BgTab,
    pub timers: background::TimerTab,
    pub notes: notes::NotesTab,
    pub outline: outline::OutlineTab,
    pub clip: clip::ClipTab,
    pub todo: todo::TodoTab,
}

impl ToolsView {
    /// The field keys go to in the tab shown, if it has one.
    fn field_mut(&mut self) -> Option<&mut TextField> {
        match self.tab {
            Tab::Find => Some(&mut self.find.field),
            Tab::Background => Some(&mut self.bg.field),
            Tab::Timers => Some(&mut self.timers.field),
            Tab::Notes => Some(&mut self.notes.field),
            Tab::Outline => Some(&mut self.outline.field),
            Tab::Clipboard => None,
            Tab::Todo => Some(self.todo.edit.as_mut().map(|(_, f)| f).unwrap_or(&mut self.todo.field)),
        }
    }
}

/// What a panel draws with: its colors, worked out once a frame.
#[derive(Clone, Copy)]
pub(super) struct Ink {
    pub ground: u32,
    pub body: u32,
    pub strip: u32,
    pub edge: u32,
    pub text: u32,
    pub dim: u32,
    pub faint: u32,
    pub lit_row: u32,
    pub field: u32,
    pub accent: u32,
    pub bgrun: u32,
    pub ok: u32,
    pub bad: u32,
    pub warn: u32,
}

/// The panel's rows: one size for every tab's list, as dense as the
/// terminal's own lines.
pub(super) fn row_h(app: &App) -> i32 {
    app.fonts.cell_h.max(app.fonts.ui.height + app.px(2.0))
}

impl App {
    pub(super) fn tools_ink(&self) -> Ink {
        let t = self.cur_theme;
        let c = t.chrome();
        let lift = if t.dark { 0xFFFFFF } else { 0x000000 };
        Ink {
            ground: self.card_ground(),
            body: mix(t.bg, lift, if t.dark { 5 } else { 3 }),
            strip: mix(t.bg, lift, if t.dark { 10 } else { 6 }),
            edge: mix(t.bg, lift, 16),
            text: c.text,
            dim: c.dim,
            faint: c.faint,
            lit_row: mix(t.bg, lift, if t.dark { 24 } else { 14 }),
            field: mix(t.bg, 0x000000, if t.dark { 40 } else { 8 }),
            accent: self.cur_accent,
            bgrun: 0x8B7CF6,
            ok: 0x3DBB7E,
            bad: 0xE5484D,
            warn: 0xF0B43C,
        }
    }

    /// Whether pane `id` has its Tools open.
    pub(super) fn tools_open(&self, id: PaneId) -> bool {
        self.tools.get(&id).is_some_and(|v| v.open)
    }

    /// The pane's room split between it and its Tools: the pane's part and
    /// the panel's, when it is open, one card between them (no gap, a line
    /// where they meet). Docked where it was put, however narrow (the
    /// user's choice is kept); a room too small for both keeps it shut.
    pub(super) fn tools_split(&self, id: PaneId, r: Rect) -> Option<(Rect, Rect)> {
        let v = self.tools.get(&id).filter(|v| v.open)?;
        let dock = v.dock;
        match dock {
            Dock::Right | Dock::Left => {
                let want = if v.size > 0 { v.size } else { (r.w * 34 / 100).clamp(self.px(320.0), self.px(520.0)) };
                let w = want.clamp(self.px(200.0), (r.w - self.px(160.0)).max(self.px(200.0)));
                let pane_w = r.w - w;
                if pane_w < self.px(120.0) {
                    return None;
                }
                Some(if dock == Dock::Right {
                    (Rect { w: pane_w, ..r }, Rect { x: r.x + pane_w, w, ..r })
                } else {
                    (Rect { x: r.x + w, w: pane_w, ..r }, Rect { w, ..r })
                })
            }
            Dock::Bottom | Dock::Top => {
                let want = if v.size > 0 { v.size } else { (r.h * 40 / 100).clamp(self.px(200.0), self.px(420.0)) };
                let h = want.clamp(self.px(120.0), (r.h - self.px(120.0)).max(self.px(120.0)));
                let pane_h = r.h - h;
                if pane_h < self.px(90.0) {
                    return None;
                }
                Some(if dock == Dock::Bottom {
                    (Rect { h: pane_h, ..r }, Rect { y: r.y + pane_h, h, ..r })
                } else {
                    (Rect { y: r.y + h, h: pane_h, ..r }, Rect { h, ..r })
                })
            }
        }
    }

    /// Pane `id` and its Tools as one card: the two together, and the line
    /// where they meet (None without Tools shown).
    pub(in crate::app) fn tools_card(&self, id: PaneId) -> Option<(Rect, Rect)> {
        let panel = *self.tools_rects.get(&id)?;
        if id == PANEL {
            // A card of its own, its left edge the line to drag.
            return Some((panel, Rect { w: 1, ..panel }));
        }
        let pane = self.panes.get(&id)?.rect;
        let x0 = pane.x.min(panel.x);
        let y0 = pane.y.min(panel.y);
        let x1 = (pane.x + pane.w).max(panel.x + panel.w);
        let y1 = (pane.y + pane.h).max(panel.y + panel.h);
        let dock = self.tools.get(&id).map(|v| v.dock).unwrap_or_default();
        let seam = match dock {
            Dock::Right => Rect { x: panel.x, y: panel.y, w: 1, h: panel.h },
            Dock::Left => Rect { x: panel.x + panel.w - 1, y: panel.y, w: 1, h: panel.h },
            Dock::Bottom => Rect { x: panel.x, y: panel.y, w: panel.w, h: 1 },
            Dock::Top => Rect { x: panel.x, y: panel.y + panel.h - 1, w: panel.w, h: 1 },
        };
        Some((Rect { x: x0, y: y0, w: x1 - x0, h: y1 - y0 }, seam))
    }

    /// Opens pane `id`'s Tools at `tab` (the last one used when none), or
    /// shuts it when it is open at that tab already (or `tab` is None).
    /// `typing`: keys go to the tab's field.
    pub(super) fn tools_toggle(&mut self, id: PaneId, tab: Option<Tab>, typing: bool) {
        let last = self.tools_last;
        let v = self.tools.entry(id).or_default();
        let want = tab.unwrap_or(if v.open { v.tab } else { last });
        let shut = v.open && (tab.is_none() || (v.tab == want && !typing));
        if shut {
            v.open = false;
            if self.tools_focus == Some(id) {
                self.tools_focus = None;
            }
        } else {
            v.open = true;
            v.tab = want;
            self.tools_last = want;
            self.tools_news.remove(&id);
            self.tools_focus = (typing && v.field_mut().is_some()).then_some(id);
            if want == Tab::Find {
                self.find_refresh(id);
            }
        }
        self.tools_changed(id);
    }

    /// Opens pane `id`'s Tools at `tab`, whatever it showed; keys to its
    /// field when it has one.
    pub(super) fn tools_show(&mut self, id: PaneId, tab: Tab) {
        let v = self.tools.entry(id).or_default();
        v.open = true;
        v.tab = tab;
        self.tools_last = tab;
        self.tools_news.remove(&id);
        let has_field = v.field_mut().is_some();
        if has_field {
            if let Some(f) = v.field_mut() {
                f.select_all();
            }
        }
        self.tools_focus = has_field.then_some(id);
        if tab == Tab::Find {
            self.find_refresh(id);
        }
        self.tools_changed(id);
    }

    /// The text selected (its first line) looked for in its pane's Tools.
    pub(super) fn find_selection(&mut self) {
        let Some(id) = self.focused() else { return };
        let Some(text) = self.panes.get(&id).and_then(|p| p.term.selection_text()) else { return };
        let line = text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("").to_string();
        self.tools.entry(id).or_default().find.field = TextField::new(&line);
        self.tools_show(id, Tab::Find);
    }

    /// The pane's room changed with its panel: laid out again, all drawn.
    fn tools_changed(&mut self, id: PaneId) {
        self.save_tools();
        if let Some(p) = self.panes.get_mut(&id) {
            p.full = true;
        }
        self.tools_dirty = true;
        self.full = true;
        self.relayout();
    }

    /// Something in pane `id`'s panel changed: drawn again (it alone).
    pub(super) fn tools_touch(&mut self, id: PaneId) {
        if self.tools_rects.contains_key(&id) {
            self.tools_dirty = true;
            self.redraw();
        }
    }

    /// One list changed, that more than one panel may show.
    pub(super) fn tools_touch_all(&mut self) {
        self.tools_dirty = true;
        self.redraw();
    }

    /// The panel the point is on, if any.
    pub(super) fn tools_at(&self, x: i32, y: i32) -> Option<PaneId> {
        self.tools_rects.iter().find(|(_, r)| r.contains(x, y)).map(|(id, _)| *id)
    }

    /// Drawn on a whole frame, or when one changed: every panel shown.
    pub(super) fn draw_tools(&mut self, full: bool) {
        if !(full || self.tools_dirty) || self.tools_rects.is_empty() {
            self.tools_dirty = false;
            return;
        }
        self.tools_dirty = false;
        self.tools_hits.clear();
        if self.tools_rects.keys().any(|id| self.tools.get(id).is_some_and(|v| matches!(v.tab, Tab::Notes | Tab::Todo))) {
            self.names_fresh();
        }
        let shown: Vec<(PaneId, Rect)> = self.tools_rects.iter().map(|(id, r)| (*id, *r)).collect();
        let ink = self.tools_ink();
        for (id, r) in shown {
            self.draw_tools_panel(id, r, ink);
        }
    }

    fn draw_tools_panel(&mut self, id: PaneId, r: Rect, ink: Ink) {
        let Some(v) = self.tools.get(&id) else { return };
        let (tab, lit) = (v.tab, v.lit);
        let px = |app: &App, v: f32| app.px(v);
        // Its part of the pane's card: square here, the card's corners and
        // edge drawn round the two at the end.
        self.canvas.fill(r, ink.body);
        let radius = self.card_radius();
        // The tab strip, as tall as a pane's header, level with it.
        let strip_h = self.caption_h().max(self.px(32.0));
        let strip = Rect { h: strip_h, ..r };
        self.canvas.fill(strip, ink.strip);
        self.canvas.fill(Rect { x: r.x, y: r.y + strip_h, w: r.w, h: 1 }, ink.edge);
        let mut hits: Vec<(Rect, Hit)> = Vec::new();
        // At its right: ⋮ (its menu: where it docks) and ×.
        let b = strip_h - px(self, 8.0);
        let mut right = r.x + r.w - px(self, 4.0);
        let mut dots = Rect::default();
        let docking = self.tools.get(&id).is_some_and(|v| v.docking.is_some());
        // (jot's own has no sides to choose from.)
        let buttons = [(Hit::Close, icons::CLOSE), (Hit::Dock, '\u{0}')];
        for (hit, glyph) in buttons.into_iter().take(if id == PANEL { 1 } else { 2 }) {
            let br = Rect { x: right - b, y: r.y + (strip_h - b) / 2, w: b, h: b };
            let on = lit == Some(hit) || (hit == Hit::Dock && docking);
            if on {
                self.canvas.round_fill(br, px(self, 5.0), ink.lit_row, 255);
            }
            let color = if on { ink.text } else { ink.dim };
            if glyph == '\u{0}' {
                // ⋮, three dots down.
                dots = br;
                let d = px(self, 2.5).max(2);
                for i in -1..=1 {
                    let cy = br.y + br.h / 2 + i * px(self, 5.0) - d / 2;
                    self.canvas.round_fill(Rect { x: br.x + (br.w - d) / 2, y: cy, w: d, h: d }, d / 2, color, 255);
                }
            } else {
                let s = px(self, 14.0);
                self.canvas.icon_in(glyph, br, s, color);
            }
            hits.push((br, hit));
            right = br.x - px(self, 2.0);
        }
        let uh = self.fonts.ui.height;
        if id == PANEL {
            // Its mark and its name: one thing, no tabs.
            let icon = match tab {
                Tab::Notes => icons::NOTES,
                Tab::Clipboard => icons::CLIPBOARD,
                _ => icons::TODO,
            };
            let s = px(self, 14.0);
            self.canvas.icon_in(icon, Rect { x: r.x + px(self, 11.0), y: r.y, w: s, h: strip_h }, s, ink.dim);
            let x = (r.x + px(self, 33.0)) as f32;
            self.canvas.text(&mut self.fonts.ui, tab.name(), x, r.y + (strip_h - uh) / 2, ink.text, strip);
        } else {
        // The tabs, by name as DevTools' are (no icons); those that do not
        // fit behind », the one shown always in sight (in the last place
        // when it would be behind it).
        let counts = self.tools_counts(id);
        let uh = self.fonts.ui.height;
        let pad = px(self, 10.0);
        let (c5, mut widths) = (px(self, 5.0), [0i32; 7]);
        for t in Tab::SHOWN {
            let count_w = counts[t.index()].as_ref().map_or(0, |n| c5 + self.fonts.small.width(n) + px(self, 12.0));
            widths[t.index()] = self.fonts.ui.width(t.name()) + count_w + 2 * pad;
        }
        let width = |t: Tab| widths[t.index()];
        let start = r.x + px(self, 4.0);
        let all: i32 = Tab::SHOWN.iter().map(|t| width(*t)).sum();
        let more_w = b;
        let room = right - start - if all > right - start { more_w + px(self, 2.0) } else { 0 };
        let mut shown: Vec<Tab> = Vec::new();
        let mut used = 0;
        for t in Tab::SHOWN {
            let w = width(t);
            if used + w > room {
                break;
            }
            shown.push(t);
            used += w;
        }
        if !shown.contains(&tab) {
            while !shown.is_empty() && used + width(tab) > room {
                if let Some(t) = shown.pop() {
                    used -= width(t);
                }
            }
            shown.push(tab);
        }
        let hidden: Vec<Tab> = Tab::SHOWN.iter().copied().filter(|t| !shown.contains(t)).collect();
        if let Some(v) = self.tools.get_mut(&id) {
            v.hidden = hidden.clone();
        }
        let mut x = start;
        for t in shown.iter().copied() {
            let count = counts[t.index()].clone();
            let w = width(t);
            let tr = Rect { x, y: r.y, w, h: strip_h };
            let on = t == tab;
            let hover = lit == Some(Hit::Tab(t));
            if hover && !on {
                self.canvas.fill(Rect { y: tr.y + 1, h: tr.h - 2, ..tr }, mix(ink.strip, ink.text, 10));
            }
            let color = if on || hover { ink.text } else { ink.dim };
            let clip = Rect { w: (right - x).min(w), ..tr };
            let end = self.canvas.text(&mut self.fonts.ui, t.name(), (x + pad) as f32, r.y + (strip_h - uh) / 2, color, clip);
            // Its count, a small badge after the name (what runs, the timers set).
            if let Some(n) = &count {
                let sh = self.fonts.small.height;
                let bw = self.fonts.small.width(n) + px(self, 12.0);
                let badge = Rect { x: end + c5, y: r.y + (strip_h - sh - px(self, 4.0)) / 2, w: bw.max(sh + px(self, 4.0)), h: sh + px(self, 4.0) };
                self.canvas.round_fill(badge, badge.h / 2, mix(ink.strip, ink.text, 30), 255);
                let tw = self.fonts.small.width(n);
                let by = badge.y + px(self, 2.0);
                self.canvas.text(&mut self.fonts.small, n, (badge.x + (badge.w - tw) / 2) as f32, by, ink.text, clip);
            }
            if on {
                let u = px(self, 2.0).max(2);
                self.canvas.fill(Rect { x: x + px(self, 4.0), y: r.y + strip_h - u, w: w - px(self, 8.0), h: u }, ink.text);
            }
            hits.push((tr, Hit::Tab(t)));
            x += w;
        }
        // », the rest in a menu.
        if !hidden.is_empty() {
            let mr = Rect { x: x + px(self, 2.0), y: r.y + (strip_h - b) / 2, w: more_w, h: b };
            let on = lit == Some(Hit::More);
            if on {
                self.canvas.round_fill(mr, px(self, 5.0), ink.lit_row, 255);
            }
            self.canvas.icon_in(icons::CHEVRON_RIGHT, mr, px(self, 12.0), if on { ink.text } else { ink.dim });
            hits.push((mr, Hit::More));
        }
        }
        // The tab's body.
        let body = Rect { x: r.x, y: r.y + strip_h + 1, w: r.w, h: r.h - strip_h - 1 };
        let mut body_hits = Vec::new();
        match tab {
            Tab::Find => self.draw_find_tab(id, body, ink, &mut body_hits),
            Tab::Outline => self.draw_outline_tab(id, body, ink, &mut body_hits),
            Tab::Background => self.draw_bg_tab(id, body, ink, &mut body_hits),
            Tab::Timers => self.draw_timers_tab(id, body, ink, &mut body_hits),
            Tab::Notes => self.draw_notes_tab(id, body, ink, &mut body_hits),
            Tab::Clipboard => {
                self.draw_clip_tab(id, body, ink, &mut body_hits);
                // The one last clicked in or typed to is the one the keys and
                // its menus are of, whichever was drawn last.
                self.clip_use(self.clips_used);
                self.clip_panel_ensure();
            }
            Tab::Todo => self.draw_todo_tab(id, body, ink, &mut body_hits),
        }
        // ⋮'s menu, under the strip at its right, as DevTools' is (never
        // over the strip): "Dock side" with the four sides as icons in a
        // row, the one it is on lit; Close below.
        let mut menu_hits: Vec<(Rect, Hit)> = Vec::new();
        if let Some(since) = self.tools.get(&id).and_then(|v| v.docking) {
            let now = self.tools.get(&id).map(|v| v.dock).unwrap_or_default();
            let t = (since.elapsed().as_secs_f32() / super::ease::QUICK.as_secs_f32()).min(1.0);
            if t < 1.0 {
                self.redraw();
                self.tools_dirty = true;
            }
            let drop = ((1.0 - super::ease::SNAP.at(t)) * px(self, 6.0) as f32).round() as i32;
            let (rowh, mpad, gap) = (row_h(self) + px(self, 4.0), px(self, 12.0), px(self, 2.0));
            let ib = px(self, 28.0);
            let label = "Dock side";
            let w = (mpad + self.fonts.ui.width(label) + px(self, 24.0) + 4 * ib + 3 * gap + px(self, 8.0)).max(px(self, 220.0)).min(r.w - px(self, 8.0));
            let sep = px(self, 9.0);
            let h = 2 * rowh + sep + px(self, 8.0);
            let mr = Rect { x: (dots.x + dots.w - w).max(r.x + px(self, 4.0)), y: r.y + strip_h + px(self, 4.0) - drop, w, h };
            let clip_was = self.canvas.clip.replace(Rect { y: r.y + strip_h + 1, h: r.h - strip_h - 1, ..r });
            self.canvas.panel(mr, px(self, 8.0), mix(ink.body, ink.text, 8), mix(ink.body, ink.text, 28));
            // Dock side, its icons at the right.
            let y0 = mr.y + px(self, 4.0);
            self.canvas.text(&mut self.fonts.ui, label, (mr.x + mpad) as f32, y0 + (rowh - uh) / 2, ink.text, mr);
            let order = [Dock::Left, Dock::Bottom, Dock::Top, Dock::Right];
            let mut ix = mr.x + mr.w - px(self, 8.0) - (4 * ib + 3 * gap);
            for d in order {
                let k = Dock::ALL.iter().position(|a| *a == d).unwrap_or(0) as u8;
                let br = Rect { x: ix, y: y0 + (rowh - ib) / 2, w: ib, h: ib };
                let on = lit == Some(Hit::DockTo(k));
                let here = d == now;
                if on {
                    self.canvas.round_fill(br, px(self, 5.0), mix(ink.body, ink.text, 22), 255);
                }
                self.draw_dock_glyph(d, br, if here || on { ink.text } else { ink.dim }, here);
                menu_hits.push((br, Hit::DockTo(k)));
                ix += ib + gap;
            }
            let sy = y0 + rowh + sep / 2;
            self.canvas.fill(Rect { x: mr.x + 1, y: sy, w: mr.w - 2, h: 1 }, mix(ink.body, ink.text, 20));
            // Close, its keys at the right.
            let cr = Rect { x: mr.x + px(self, 4.0), y: y0 + rowh + sep, w: mr.w - px(self, 8.0), h: rowh };
            if lit == Some(Hit::MenuClose) {
                self.canvas.round_fill(cr, px(self, 5.0), mix(ink.body, ink.text, 18), 255);
            }
            self.canvas.text(&mut self.fonts.ui, "Close", (mr.x + mpad) as f32, cr.y + (rowh - uh) / 2, ink.text, cr);
            let keys = "Ctrl Shift I";
            let kw = self.fonts.ui.width(keys) + px(self, 12.0);
            self.canvas.text(&mut self.fonts.ui, keys, (mr.x + mr.w - kw) as f32, cr.y + (rowh - uh) / 2, ink.faint, cr);
            menu_hits.push((cr, Hit::MenuClose));
            // The menu itself takes the pointer (nothing under it lit).
            menu_hits.insert(0, (mr, Hit::Menu));
            self.canvas.clip = clip_was;
        }
        // One card round the pane and its Tools, a line where they meet.
        let focused = if id == PANEL { self.tools_focus == Some(PANEL) } else { self.focused() == Some(id) };
        let t = self.cur_theme;
        let lift = if t.dark { 0xFFFFFF } else { 0x000000 };
        let edge = mix(t.bg, lift, if focused { 36 } else { 16 });
        let (card, seam) = self.tools_card(id).unwrap_or((r, Rect::default()));
        self.canvas.card(card, radius, ink.ground, edge);
        if id != PANEL {
            self.canvas.fill(seam, mix(t.bg, lift, 16));
        }
        self.damage.push(card);
        // Later pushes win (the body's buttons over its rows, the menu over all).
        self.tools_hits.push((body, id, Hit::Body));
        for (hr, h) in hits.into_iter().chain(body_hits).chain(menu_hits) {
            self.tools_hits.push((hr, id, h));
        }
    }

    /// The counts after the tabs' names, only where they matter: what runs
    /// in the background now, the timers set.
    fn tools_counts(&self, id: PaneId) -> [Option<String>; 7] {
        let running = self.bg_runs.get(&id).map_or(0, |r| r.iter().filter(|r| r.running()).count());
        let timers = self.timers.iter().filter(|t| t.pane == id).count();
        let n = |v: usize| (v > 0).then(|| v.to_string());
        let todo = self.todos.v.todos.iter().filter(|t| t.done == 0 && self.owner(&t.of) == Some(crate::mux::base_id(id))).count();
        [None, None, n(running), n(timers), None, None, n(todo)]
    }

    /// A side to dock at, as DevTools draws it: a small pane, a line where
    /// the panel begins; the side it is on filled.
    fn draw_dock_glyph(&mut self, d: Dock, button: Rect, color: u32, here: bool) {
        let line = self.px(1.25).max(1);
        let s = self.px(16.0);
        let q = Rect { x: button.x + (button.w - s) / 2, y: button.y + (button.h - s) / 2, w: s, h: s };
        self.canvas.ring(q, self.px(2.5), line, color);
        let k = s * 4 / 10;
        let (side, cut) = match d {
            Dock::Left => (Rect { w: k, ..q }, Rect { x: q.x + k, w: line, ..q }),
            Dock::Right => (Rect { x: q.x + s - k, w: k, ..q }, Rect { x: q.x + s - k - line, w: line, ..q }),
            Dock::Top => (Rect { h: k, ..q }, Rect { y: q.y + k, h: line, ..q }),
            Dock::Bottom => (Rect { y: q.y + s - k, h: k, ..q }, Rect { y: q.y + s - k - line, h: line, ..q }),
        };
        self.canvas.fill(cut, color);
        if here {
            self.canvas.round_fill(side, self.px(2.5), color, 200);
        }
    }

    /// A clock: a ring, its hands.
    pub(super) fn draw_clock(&mut self, r: Rect, color: u32) {
        let line = self.px(1.4).max(1);
        let s = r.w.min(r.h) - self.px(2.0);
        let q = Rect { x: r.x + (r.w - s) / 2, y: r.y + (r.h - s) / 2, w: s, h: s };
        self.canvas.ring(q, s / 2, line, color);
        let c = (q.x + s / 2, q.y + s / 2);
        self.canvas.fill(Rect { x: c.0 - line / 2, y: q.y + s / 4, w: line, h: s / 4 + line / 2 }, color);
        self.canvas.fill(Rect { x: c.0, y: c.1 - line / 2, w: s / 5, h: line }, color);
    }

    /// The pointer over a panel: what it is on lit. True when it is on one.
    pub(super) fn tools_hover(&mut self, x: i32, y: i32) -> bool {
        let on = self.tools_hits.iter().rev().find(|(r, _, _)| r.contains(x, y)).map(|(_, id, h)| (*id, *h));
        let mut changed = false;
        for (id, v) in self.tools.iter_mut() {
            let want = on.filter(|(i, _)| i == id).map(|(_, h)| h).filter(|h| *h != Hit::Body);
            if v.lit != want {
                v.lit = want;
                changed = true;
            }
        }
        if changed {
            self.tools_dirty = true;
            self.redraw();
        }
        if on.is_some() {
            if let Some(w) = &self.window {
                // The text cursor over a field, as a browser's.
                w.set_cursor(if matches!(on, Some((_, Hit::Field))) { CursorIcon::Text } else { CursorIcon::Default });
            }
        }
        on.is_some()
    }

    /// A press on a panel: what it is on done. True when it was on one.
    pub(super) fn tools_click(&mut self, x: i32, y: i32, right: bool) -> bool {
        // The sides' row, open, goes with a press anywhere else.
        let hit_now = self.tools_hits.iter().rev().find(|(r, _, _)| r.contains(x, y)).map(|(_, i, h)| (*i, *h));
        let mut closed = false;
        for (pid, v) in self.tools.iter_mut() {
            let keep = matches!(hit_now, Some((i, Hit::Dock | Hit::DockTo(_) | Hit::Menu)) if i == *pid);
            if v.docking.is_some() && !keep {
                v.docking = None;
                closed = true;
            }
        }
        if closed {
            self.tools_dirty = true;
            self.redraw();
        }
        let Some(id) = self.tools_at(x, y) else { return false };
        // The pane is the one you are in from here on.
        if id != PANEL && self.focused() != Some(id) {
            self.set_focus(id);
        }
        let hit = self.tools_hits.iter().rev().find(|(r, i, _)| *i == id && r.contains(x, y)).map(|(r, _, h)| (*r, *h));
        let Some((hr, hit)) = hit else { return true };
        if right {
            // A Find result: its menu (copy, go to, pin).
            let tab = self.tools.get(&id).map(|v| v.tab).unwrap_or_default();
            if let (Tab::Todo, Hit::Row(k) | Hit::Act(k, _)) = (tab, hit) {
                self.todo_row_menu(id, k);
            }
            if let (Tab::Find, Hit::Row(k)) = (tab, hit) {
                self.find_row_menu(id, k);
            }
            return true;
        }
        // One being changed: its words kept, but for a press in them.
        if hit != Hit::Field {
            self.todo_edit_end(id);
        }
        match hit {
            Hit::Tab(t) => {
                if let Some(v) = self.tools.get_mut(&id) {
                    v.tab = t;
                }
                self.tools_last = t;
                self.save_tools();
                let typing = self.tools.get_mut(&id).is_some_and(|v| v.field_mut().is_some());
                self.tools_focus = typing.then_some(id);
                if t == Tab::Find {
                    self.find_refresh(id);
                }
            }
            Hit::Close => {
                if id == PANEL {
                    self.panel_away();
                } else {
                    self.tools_toggle(id, None, false);
                }
                return true;
            }
            Hit::Dock => {
                if let Some(v) = self.tools.get_mut(&id) {
                    v.docking = if v.docking.is_some() { None } else { Some(std::time::Instant::now()) };
                }
            }
            Hit::DockTo(k) => {
                if let Some(v) = self.tools.get_mut(&id) {
                    v.docking = None;
                }
                self.tools_dock(id, k);
                return true;
            }
            Hit::Menu => {}
            Hit::MenuClose => {
                if let Some(v) = self.tools.get_mut(&id) {
                    v.docking = None;
                }
                if id == PANEL {
                    self.panel_away();
                } else {
                    self.tools_toggle(id, None, false);
                }
                return true;
            }
            Hit::More => {
                // The tabs that do not fit, in a menu under ».
                let hidden = self.tools.get(&id).map(|v| v.hidden.clone()).unwrap_or_default();
                let items = hidden.iter().map(|t| Some(crate::palette::Item { label: t.name().to_string(), hint: String::new(), action: crate::palette::Action::ToolsTab(id, t.index() as u8) })).collect();
                self.open_items_menu(items);
            }
            Hit::Field | Hit::Clear if self.tools.get(&id).is_some_and(|v| v.tab == Tab::Clipboard) => self.clip_tab_click(id, hit),
            Hit::Field => self.tools_field_press(id, hr, x),
            Hit::Clear => self.tools_field_clear(id),
            Hit::Body => self.tools_focus = None,
            h => {
                let tab = self.tools.get(&id).map(|v| v.tab).unwrap_or_default();
                match tab {
                    Tab::Find => self.find_tab_click(id, h),
                    Tab::Outline => self.outline_tab_click(id, h),
                    Tab::Background => self.bg_tab_click(id, h),
                    Tab::Timers => self.timers_tab_click(id, h),
                    Tab::Notes => self.notes_tab_click(id, h),
                    Tab::Clipboard => self.clip_tab_click(id, h),
                    Tab::Todo => self.todo_tab_click(id, h),
                }
            }
        }
        self.tools_dirty = true;
        self.redraw();
        true
    }

    /// The wheel over a panel: its list scrolled. True when it was on one.
    pub(super) fn tools_wheel(&mut self, x: i32, y: i32, lines: isize) -> bool {
        let Some(id) = self.tools_at(x, y) else { return false };
        if let Some(v) = self.tools.get_mut(&id) {
            let i = v.tab.index();
            // Outline counts from its foot (newest at the bottom): up goes back.
            let by = if v.tab == Tab::Outline { -lines.signum() * 2 } else { lines.signum() * 2 };
            v.scroll[i] = (v.scroll[i] as isize + by).max(0) as usize;
        }
        self.tools_dirty = true;
        self.redraw();
        true
    }

    /// The panel moved to another side of its pane.
    pub(super) fn tools_dock(&mut self, id: PaneId, dock: u8) {
        if let Some(v) = self.tools.get_mut(&id) {
            v.dock = Dock::ALL.get(dock as usize).copied().unwrap_or_default();
            v.size = 0;
        }
        self.tools_changed(id);
    }

    /// A key while a panel's field has the keys: typed into it, or the
    /// tab's own keys (↑ ↓ Enter), Esc back to the pane. True when taken.
    pub(super) fn tools_key(&mut self, event: &KeyEvent) -> bool {
        let Some(id) = self.tools_focus else { return false };
        if !self.tools_open(id) {
            self.tools_focus = None;
            return false;
        }
        let PhysicalKey::Code(code) = event.physical_key else { return false };
        let ctrl = self.mods.control_key();
        // The window's own keys (Ctrl Shift J, Ctrl K…) are not the field's.
        if ctrl && self.mods.shift_key() && !matches!(code, KeyCode::KeyV | KeyCode::KeyC) {
            return false;
        }
        if ctrl && matches!(code, KeyCode::KeyK | KeyCode::KeyP | KeyCode::KeyT | KeyCode::KeyW | KeyCode::KeyN | KeyCode::Comma | KeyCode::Tab | KeyCode::Equal | KeyCode::Minus | KeyCode::Digit0) {
            return false;
        }
        // Ctrl F again, in Find: its words chosen, to type over.
        if ctrl && code == KeyCode::KeyF {
            if let Some(v) = self.tools.get_mut(&id) {
                v.tab = Tab::Find;
                v.find.field.select_all();
            }
            self.tools_touch(id);
            return true;
        }
        // Clipboard: the history's own keys (its search, ↑ ↓, Enter copies,
        // Shift Enter pastes, Del, Ctrl Z, Ctrl A, Ctrl S, Tab groups); Esc
        // it has no more use for comes here.
        if self.tools.get(&id).is_some_and(|v| v.tab == Tab::Clipboard) && { self.clip_use(id); self.clips_used = id; self.clips_key(event) } {
            self.tools_touch(id);
            return true;
        }
        if code == KeyCode::Escape {
            // One being changed, left as it was; again, back to the pane.
            if self.tools.get_mut(&id).is_some_and(|v| v.todo.edit.take().is_some()) || self.note_edit_off(id) {
                self.tools_touch(id);
                return true;
            }
            self.tools_focus = None;
            self.tools_touch(id);
            return true;
        }
        let tab = self.tools.get(&id).map(|v| v.tab).unwrap_or_default();
        let taken = match tab {
            Tab::Find => self.find_tab_key(id, code),
            Tab::Background => self.bg_tab_key(id, code),
            Tab::Timers => self.timers_tab_key(id, code),
            Tab::Notes => self.notes_tab_key(id, code),
            Tab::Todo => self.todo_tab_key(id, code),
            _ => false,
        };
        if taken {
            self.tools_touch(id);
            return true;
        }
        let pasted = if ctrl && code == KeyCode::KeyV { self.clip_get(false) } else { None };
        let mods = self.mods;
        let Some(v) = self.tools.get_mut(&id) else { return false };
        let Some(field) = v.field_mut() else { return false };
        let out = field.key(code, mods, event.text.as_deref(), &mut || pasted.clone(), &mut |_| {});
        if out == Outcome::Changed && tab == Tab::Find {
            self.find_refresh(id);
        }
        // Outline's filter changed: back to its newest.
        if out == Outcome::Changed && tab == Tab::Outline {
            if let Some(v) = self.tools.get_mut(&id) {
                v.scroll[Tab::Outline.index()] = 0;
            }
        }
        self.tools_touch(id);
        out != Outcome::Ignored || event.text.is_some()
    }

    /// Text of row `row` of pane `id`'s terminal (counted from the top of
    /// its scrollback), its blanks trimmed off the end.
    pub(super) fn row_text(&self, id: PaneId, row: u64) -> String {
        let Some(p) = self.panes.get(&id) else { return String::new() };
        let mut cells = Vec::new();
        p.term.screen_row(row, p.cols, &mut cells);
        let s: String = cells.iter().map(|c| if c.ch == '\0' { ' ' } else { c.ch }).collect();
        s.trim_end().to_string()
    }

    /// Pane `id` scrolled to show row `row`, the row selected (lit) until
    /// the next click.
    pub(super) fn go_to_row(&mut self, id: PaneId, row: u64) {
        let Some(p) = self.panes.get_mut(&id) else { return };
        p.term.scroll_to(row.saturating_sub(3));
        let cols = p.cols.saturating_sub(1);
        p.term.select_rows((0, row), (cols, row));
        p.full = true;
        self.redraw();
    }

    /// A list's rows drawn in `area` from its scroll: which rows show, and
    /// the row height; the scroll kept within the list.
    pub(super) fn tools_window(&mut self, id: PaneId, area: Rect, n: usize) -> (usize, usize, i32) {
        // (To-dos are read one by one, not as output is: more air.)
        let airy = self.tools.get(&id).is_some_and(|v| v.tab == Tab::Todo);
        let rh = row_h(self) + if airy { self.px(5.0) } else { 0 };
        let fit = (area.h / rh).max(1) as usize;
        let Some(v) = self.tools.get_mut(&id) else { return (0, 0, rh) };
        let i = v.tab.index();
        v.scroll[i] = v.scroll[i].min(n.saturating_sub(fit));
        let top = v.scroll[i];
        (top, (top + fit).min(n), rh)
    }

    /// A tab's text field: its box, its words or what it is for, lit while
    /// keys go to it; with words in it, × at its right to clear them.
    pub(super) fn tools_field(&mut self, id: PaneId, r: Rect, hint: &str, ink: Ink, hits: &mut Vec<(Rect, Hit)>) {
        self.tools_field_in(id, r, hint, 0, ink, hits);
    }

    /// A field with `reserve` pixels kept at its right for controls of its
    /// own (its filters, as VS Code's find box has them), its × before them.
    pub(super) fn tools_field_in(&mut self, id: PaneId, r: Rect, hint: &str, reserve: i32, ink: Ink, hits: &mut Vec<(Rect, Hit)>) {
        let typing = self.tools_focus == Some(id);
        self.canvas.round_fill(r, self.px(6.0), ink.field, 255);
        self.canvas.ring(r, self.px(6.0), 1, if typing { ink.faint } else { ink.edge });
        let uh = self.fonts.ui.height;
        let tx = r.x + self.px(10.0);
        let ty = r.y + (r.h - uh) / 2;
        let xs = self.px(20.0);
        let clear = Rect { x: r.x + r.w - reserve - self.px(5.0) - xs, y: r.y + (r.h - xs) / 2, w: xs, h: xs };
        let clip = Rect { x: tx, y: r.y, w: clear.x - tx - self.px(4.0), h: r.h };
        let lit = self.tools.get(&id).and_then(|v| v.lit);
        let Some(v) = self.tools.get_mut(&id) else { return };
        let Some(field) = v.field_mut() else { return };
        let empty = field.string().is_empty();
        let field = field.clone();
        if empty {
            self.canvas.text(&mut self.fonts.ui, hint, tx as f32, ty, ink.faint, clip);
        }
        if !empty || typing {
            field.draw(&mut self.canvas, &mut self.fonts.ui, tx, ty, ink.text, mix(ink.accent, ink.body, 140), typing, clip);
        }
        hits.push((r, Hit::Field));
        if !empty {
            let on = lit == Some(Hit::Clear);
            if on {
                self.canvas.round_fill(clear, self.px(4.0), ink.lit_row, 255);
            }
            self.canvas.icon_in(icons::CLOSE, clear, self.px(12.0), if on { ink.text } else { ink.dim });
            hits.push((clear, Hit::Clear));
        }
    }

    /// A press in a tab's field: the caret put there (Shift: the selection
    /// taken to there); twice, all of it chosen, as a browser's find box.
    fn tools_field_press(&mut self, id: PaneId, field_rect: Rect, x: i32) {
        let n = match self.tools_clicks {
            Some((at, n)) if at.elapsed() < std::time::Duration::from_millis(450) => n + 1,
            _ => 1,
        };
        self.tools_clicks = Some((std::time::Instant::now(), n));
        let dx = x - (field_rect.x + self.px(10.0));
        let shift = self.mods.shift_key();
        let Some(v) = self.tools.get_mut(&id) else { return };
        let Some(field) = v.field_mut() else { return };
        let at = field.index_at(&mut self.fonts.ui, dx);
        if n >= 2 {
            field.select_all();
        } else {
            field.place(at, shift);
        }
        self.tools_focus = Some(id);
    }

    /// × in a field: its words gone, and what they found.
    fn tools_field_clear(&mut self, id: PaneId) {
        let Some(v) = self.tools.get_mut(&id) else { return };
        let tab = v.tab;
        if let Some(field) = v.field_mut() {
            *field = TextField::new("");
        }
        self.tools_focus = Some(id);
        if tab == Tab::Find {
            self.find_refresh(id);
        }
    }

    /// A row lit under the pointer, or picked.
    pub(super) fn tools_row_ground(&mut self, r: Rect, on: bool, ink: Ink) {
        if on {
            self.canvas.round_fill(r, self.px(6.0), ink.lit_row, 255);
        }
    }

    /// Whether the pointer is on hit `h` of pane `id`'s panel.
    pub(super) fn tools_lit(&self, id: PaneId, h: Hit) -> bool {
        self.tools.get(&id).is_some_and(|v| v.lit == Some(h))
    }

    /// What the pointer is on in a panel, for its tooltip.
    pub(super) fn tools_tip(&self) -> Option<(Rect, String)> {
        let (x, y) = self.pointer;
        let (r, id, h) = self.tools_hits.iter().rev().find(|(r, _, _)| r.contains(x, y))?;
        let tab = self.tools.get(id)?.tab;
        let words = match h {
            Hit::DockTo(k) => format!("Dock {}", Dock::ALL.get(*k as usize).copied().unwrap_or_default().name().to_lowercase()),
            Hit::Choice(0) if tab == Tab::Todo => "Whose it is  ·  Tab".to_string(),
            Hit::Choice(1) if tab == Tab::Find => "Last command only".to_string(),
            Hit::Choice(2) if tab == Tab::Find => "Background runs too".to_string(),
            Hit::Choice(3) if tab == Tab::Find => "Errors only".to_string(),
            Hit::Bar(2) => "Pin".to_string(),
            Hit::Bar(3) => "Save as set  ·  Ctrl S".to_string(),
            Hit::Bar(4) => "Delete  ·  Del".to_string(),
            Hit::Close if *id == PANEL => "Put away".to_string(),
            Hit::Close => "Close Tools  ·  Ctrl Shift I".to_string(),
            Hit::Act(_, a) => match (tab, a) {
                (Tab::Background, 0) => "Open in pane".into(),
                (Tab::Background, 1) => "Stop".into(),
                (Tab::Background, _) => "Rerun".into(),
                (Tab::Notes, 0) => "Run in background".into(),
                (Tab::Notes, 3) => "Change whose it is".into(),
                (Tab::Todo, 0) => return None,
                (Tab::Todo, 1) => "Change whose it is".into(),
                (Tab::Todo, 2) => "Start with Claude".into(),
                (Tab::Todo, 3) => "Go to its Claude".into(),
                (Tab::Todo, _) => "Claude is done: tick it".into(),
                (Tab::Notes, 1) => "Go to".into(),
                (Tab::Notes, _) => "Remove".into(),
                (Tab::Clipboard, 0) => "Insert".into(),
                (Tab::Clipboard, _) => "Keep".into(),
                (Tab::Timers, _) => "Remove".into(),
                (Tab::Outline, a) => return Self::outline_tip(*a).map(|w| (*r, w.to_string())),
                _ => return None,
            },
            _ => return None,
        };
        Some((*r, words))
    }
}

impl App {
    /// Logical pixels to the screen's, without holding the app (for use in
    /// the middle of drawing calls).
    pub(super) fn pxer(&self) -> impl Fn(f32) -> i32 {
        let s = self.scale;
        move |v: f32| (v * s).round() as i32
    }
}

impl App {
    /// Each pane's Tools kept between windows (state/tools): a line a pane,
    /// "terminal\topen\tdock\ttab\tsize"; and the tab used last.
    pub(in crate::app) fn save_tools(&self) {
        let mut text = format!("last\t{}\n", self.tools_last.index());
        for (id, v) in self.tools.iter().filter(|(id, _)| **id != PANEL) {
            text.push_str(&format!("{}\t{}\t{}\t{}\t{}\n", crate::mux::base_id(*id), v.open as u8, v.dock as u8, v.tab.index(), v.size));
        }
        let _ = std::fs::create_dir_all(crate::persist::state_dir());
        let _ = std::fs::write(crate::persist::state_dir().join("tools"), text);
    }

    /// The panes' Tools as this window (or the last) left them.
    pub(in crate::app) fn load_tools(&mut self) {
        let Ok(text) = std::fs::read_to_string(crate::persist::state_dir().join("tools")) else { return };
        let mut any = false;
        for line in text.lines() {
            let f: Vec<&str> = line.split('\t').collect();
            if f.first() == Some(&"last") {
                if let Some(t) = f.get(1).and_then(|s| s.parse::<usize>().ok()).and_then(|i| Tab::ALL.get(i)) {
                    self.tools_last = *t;
                }
                continue;
            }
            let [pane, open, dock, tab, size] = f[..] else { continue };
            let Ok(base) = pane.parse::<u64>() else { continue };
            let Some(id) = self.panes.keys().copied().find(|p| crate::mux::base_id(*p) == base) else { continue };
            let v = self.tools.entry(id).or_default();
            v.open = open == "1";
            v.dock = dock.parse::<usize>().ok().and_then(|i| Dock::ALL.get(i)).copied().unwrap_or_default();
            v.tab = tab.parse::<usize>().ok().and_then(|i| Tab::ALL.get(i)).copied().unwrap_or_default();
            v.size = size.parse().unwrap_or(0);
            any |= v.open;
        }
        if any {
            self.full = true;
            self.relayout();
        }
    }
}

impl App {
    /// The line between a pane and its Tools under the point (a few pixels
    /// either side of it), and which way it moves.
    fn tools_seam_at(&self, x: i32, y: i32) -> Option<(PaneId, bool)> {
        let grab = self.px(4.0);
        self.tools_rects.keys().find_map(|id| {
            let (_, seam) = self.tools_card(*id)?;
            let across = seam.w == 1;
            let zone = if across { Rect { x: seam.x - grab, w: 2 * grab + 1, ..seam } } else { Rect { y: seam.y - grab, h: 2 * grab + 1, ..seam } };
            zone.contains(x, y).then_some((*id, across))
        })
    }

    /// A press on that line: it is held, to be dragged (as DevTools' is).
    pub(super) fn tools_drag_start(&mut self, x: i32, y: i32) -> bool {
        let Some((id, _)) = self.tools_seam_at(x, y) else { return false };
        self.tools_drag = Some(id);
        true
    }

    /// The pointer moved: the held line follows it, the panel as wide (or
    /// tall) as that leaves it; not held, the resize pointer over the line.
    /// True when the move was the line's.
    pub(super) fn tools_drag_move(&mut self, x: i32, y: i32) -> bool {
        if self.todo_drag_move(x, y) {
            return true;
        }
        if self.tools_drag == Some(PANEL) {
            self.panel_drag(x);
            return true;
        }
        let Some(id) = self.tools_drag else {
            let on = self.tools_seam_at(x, y);
            if let (Some((_, across)), Some(w)) = (on, &self.window) {
                w.set_cursor(if across { CursorIcon::ColResize } else { CursorIcon::RowResize });
            }
            return on.is_some();
        };
        let Some((card, _)) = self.tools_card(id) else {
            self.tools_drag = None;
            return false;
        };
        let dock = self.tools.get(&id).map(|v| v.dock).unwrap_or_default();
        let size = match dock {
            Dock::Right => card.x + card.w - x,
            Dock::Left => x - card.x,
            Dock::Bottom => card.y + card.h - y,
            Dock::Top => y - card.y,
        };
        let least = self.px(120.0);
        if let Some(v) = self.tools.get_mut(&id) {
            if v.size == size {
                return true;
            }
            v.size = size.max(least);
        }
        if let Some(p) = self.panes.get_mut(&id) {
            p.full = true;
        }
        self.tools_dirty = true;
        self.full = true;
        self.relayout();
        true
    }

    /// The line let go: the size kept.
    pub(super) fn tools_drag_end(&mut self) -> bool {
        if self.todo_drag_end() {
            return true;
        }
        if self.tools_drag == Some(PANEL) {
            self.tools_drag = None;
            self.panel_drag_end();
            return true;
        }
        if self.tools_drag.take().is_none() {
            return false;
        }
        self.save_tools();
        true
    }
}
