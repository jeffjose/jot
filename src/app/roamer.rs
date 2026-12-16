//! The roamer (Alt `): terminals of no workspace, which stay where they are
//! as the workspaces change (the RT boards of the "jot: not built yet"
//! canvas). Docked at a side of the window, the panes making room, with
//! splits of its own; or floaty, over the panes: in from its edge as the
//! sidebar is, away as the pointer leaves, but for while you are in it. Put
//! away, its button in the title bar says how it is (panel.rs); with the
//! desktop's title bar, a slim tab stays in its place. One for every window
//! of the session.

use super::tools::Dock;
use super::*;
use crate::canvas::icons;

/// The roamer where a workspace's place is asked for: none of them.
pub const ROAMER: usize = usize::MAX;

/// How much of the window it takes at each side (Dock::ALL's order).
const SIZES: [f32; 4] = [0.34, 0.38, 0.34, 0.38];

pub struct Roamer {
    /// Its terminals, how they are split, the one you are in: as a
    /// workspace has them, in none of the window's. None until first asked
    /// for, and once its last is closed.
    pub ws: Option<Workspace>,
    /// The keys are its, not the workspace's.
    pub on: bool,
    /// Beside the panes now (docked only).
    up: bool,
    /// Over the panes, in and out by the pointer, not beside them.
    floaty: bool,
    dock: Dock,
    size: [f32; 4],
    /// Over the panes: whether it is to show, how far shown it was when that
    /// was decided, and when (as the sidebar's side_peek).
    slide: Option<(bool, f32, Instant)>,
    /// Put away with something running: its tab stays.
    tab: bool,
    pub dividers: Vec<Divider>,
    /// Its folder, for a first terminal (from a jot that kept only that).
    pub cwd: Option<PathBuf>,
    /// Its name in the session, while it is among the workspaces (roam_in).
    pub id: Option<u64>,
    /// The side it would dock at, its header carried to the window's edge.
    pub aim: Option<Dock>,
    /// When the line at its edge was last pressed, for twice on it.
    edge_click: Option<Instant>,
}

impl Default for Roamer {
    fn default() -> Self {
        Roamer { ws: None, on: false, up: false, floaty: false, dock: Dock::Right, size: SIZES, slide: None, tab: false, dividers: Vec::new(), cwd: None, id: None, aim: None, edge_click: None }
    }
}

fn at(d: Dock) -> usize {
    Dock::ALL.iter().position(|a| *a == d).unwrap_or(0)
}

fn upright(d: Dock) -> bool {
    matches!(d, Dock::Right | Dock::Left)
}

/// `a` cut in two: `n` of it at side `d`, then the rest, `gap` between.
pub(super) fn cut(a: Rect, d: Dock, n: i32, gap: i32) -> (Rect, Rect) {
    let (w, h) = ((a.w - n - gap).max(0), (a.h - n - gap).max(0));
    match d {
        Dock::Right => (Rect { x: a.x + a.w - n, w: n, ..a }, Rect { w, ..a }),
        Dock::Left => (Rect { w: n, ..a }, Rect { x: a.x + n + gap, w, ..a }),
        Dock::Bottom => (Rect { y: a.y + a.h - n, h: n, ..a }, Rect { h, ..a }),
        Dock::Top => (Rect { h: n, ..a }, Rect { y: a.y + n + gap, h, ..a }),
    }
}

/// Its splits turned with it, from a tall side to a wide one or back.
fn turned(node: &mut Node) {
    if let Node::Split { dir, children, .. } = node {
        *dir = if *dir == Dir::Across { Dir::Down } else { Dir::Across };
        children.iter_mut().for_each(turned);
    }
}

/// The panes of a workspace drawn: the one zoomed, else all but the empty
/// space and those shrunk to a row.
pub(super) fn drawn_in(ws: &Workspace) -> Vec<PaneId> {
    if let Some(z) = ws.zoom {
        return vec![z];
    }
    let mut ids = Vec::new();
    ws.root.panes(&mut ids);
    ids.retain(|p| !ws.minimized.contains(p) && !ws.spaces.contains(p));
    ids
}

impl App {
    pub(super) fn roam_holds(&self, id: PaneId) -> bool {
        self.roamer.ws.as_ref().is_some_and(|w| w.root.contains(id))
    }

    /// Every pane in it, seen or not.
    pub(super) fn roam_all(&self) -> Vec<PaneId> {
        let mut ids = Vec::new();
        if let Some(ws) = &self.roamer.ws {
            ws.root.panes(&mut ids);
        }
        ids
    }

    /// Beside the panes, which make room for it.
    pub(super) fn roam_beside(&self) -> bool {
        // Not on a phone: one terminal at a time there (phone.rs).
        self.phone.is_none() && self.roamer.ws.is_some() && self.roamer.up && !self.roamer.floaty
    }

    /// Over the panes, or on its way in or out.
    pub(super) fn roam_over(&self) -> bool {
        self.roamer.ws.is_some() && !self.roam_beside() && self.roamer.slide.is_some()
    }

    /// Its panes on screen, none when it is not.
    pub(super) fn roam_drawn(&self) -> Vec<PaneId> {
        match &self.roamer.ws {
            Some(ws) if self.roam_beside() || self.roam_over() => drawn_in(ws),
            _ => Vec::new(),
        }
    }

    /// The keys are its terminal's.
    pub(super) fn in_roamer(&self) -> bool {
        self.roamer.on && self.roamer.ws.is_some()
    }

    /// What is split, zoomed, sized: the roamer when you are in it, else
    /// the workspace.
    pub(super) fn here(&self) -> &Workspace {
        match &self.roamer.ws {
            Some(ws) if self.roamer.on => ws,
            _ => self.ws(),
        }
    }

    pub(super) fn here_mut(&mut self) -> &mut Workspace {
        if self.in_roamer() {
            return self.roamer.ws.as_mut().unwrap();
        }
        self.ws_mut()
    }

    /// The one of the two on screen pane `id` is in.
    pub(super) fn tree_of(&self, id: PaneId) -> Option<&Workspace> {
        self.roamer.ws.as_ref().filter(|w| w.root.contains(id)).or_else(|| self.workspaces.get(self.current).filter(|w| w.root.contains(id)))
    }

    /// All the room the panes have, the roamer's included.
    pub(super) fn whole_panes_area(&self) -> Rect {
        let a = self.area();
        let g = self.card_gap();
        Rect { x: a.x + g, y: a.y + g, w: (a.w - 2 * g).max(0), h: (a.h - 2 * g).max(0) }
    }

    /// How thick its tab is.
    fn roam_tab_w(&self) -> i32 {
        self.px(26.0)
    }

    /// Where it is, or would be, docked at `d`; and what is left.
    fn roam_cut(&self, d: Dock) -> (Rect, Rect) {
        let a = self.whole_panes_area();
        let long = if upright(d) { a.w } else { a.h };
        let n = (long as f32 * self.roamer.size[at(d)]).round() as i32;
        cut(a, d, n.clamp(self.px(120.0).min(long / 2), (long - self.px(120.0)).max(long / 2)), self.card_gap())
    }

    pub(super) fn roam_rect(&self) -> Rect {
        self.roam_cut(self.roamer.dock).0
    }

    /// The panel it is over the panes on: to the window's edge.
    fn roam_drawer(&self) -> Rect {
        let (r, g) = (self.roam_rect(), self.card_gap());
        Rect { x: r.x - g, y: r.y - g, w: r.w + 2 * g, h: r.h + 2 * g }
    }

    /// Whether a point is on it, over the panes.
    pub(super) fn roam_covers(&self, x: i32, y: i32) -> bool {
        self.roam_drawer().contains(x, y)
    }

    /// Where its tab is, when it has one: without a title bar of jot's own,
    /// whose button says it (panel.rs).
    pub(super) fn roam_tab(&self) -> Option<Rect> {
        (self.phone.is_none() && self.title_h() == 0 && self.roamer.ws.is_some() && self.roamer.tab && !self.roamer.up && !self.roamer.floaty).then(|| cut(self.whole_panes_area(), self.roamer.dock, self.roam_tab_w(), self.card_gap()).0)
    }

    /// What of the panes' room it leaves the workspace.
    pub(super) fn beside_roamer(&self) -> Rect {
        if self.roam_beside() {
            self.roam_cut(self.roamer.dock).1
        } else if self.roam_tab().is_some() {
            cut(self.whole_panes_area(), self.roamer.dock, self.roam_tab_w(), self.card_gap()).1
        } else {
            self.whole_panes_area()
        }
    }

    /// Alt `: brought up, you in it; up already, you in it; in it, put
    /// away, back in the pane you left.
    pub(super) fn toggle_roam(&mut self) {
        let seen = self.roam_beside() || self.roamer.slide.is_some_and(|(show, ..)| show);
        if self.in_roamer() && seen {
            self.put_roamer_away();
        } else {
            self.bring_roamer();
        }
    }

    /// The title bar's roamer button: shown, it is put away; else brought.
    /// (Not as Alt `, which takes the keys to it first: to be in it, it is
    /// clicked, as any pane is.)
    pub(super) fn roam_button(&mut self) {
        let seen = self.roam_beside() || self.roamer.slide.is_some_and(|(show, ..)| show);
        if seen {
            self.put_roamer_away();
        } else {
            self.bring_roamer();
        }
    }

    pub(super) fn bring_roamer(&mut self) {
        if self.roamer.ws.is_none() {
            let cwd = self.roamer.cwd.clone().or_else(|| self.focused().and_then(|f| self.panes.get(&f)).filter(|p| !p.pty.remote()).and_then(|p| p.pty.cwd())).unwrap_or_else(pty::home);
            self.target = 0;
            let id = self.spawn(Start { cmd: String::new(), cwd, pane: None, host: None, key: None });
            self.roamer.ws = Some(Self::roam_ws(Node::Pane(id), id));
        }
        self.roamer.on = true;
        if self.roamer.floaty {
            self.roam_slide(true);
        } else {
            self.roamer.up = true;
            self.roamer.tab = false;
            self.roamer.slide = None;
        }
        self.changed();
    }

    pub(super) fn put_roamer_away(&mut self) {
        self.roamer.on = false;
        if self.roam_beside() {
            self.roamer.up = false;
            self.roamer.tab = self.roam_all().iter().any(|id| self.panes.get(id).and_then(terminals::pane_running).is_some());
        }
        self.roam_slide(false);
        self.changed();
    }

    /// Its terminals as a workspace, in none of the window's.
    fn roam_ws(root: Node, focus: PaneId) -> Workspace {
        Workspace { id: new_ws_id(), rev: 0, home: 0, name: "Roamer".into(), root, focus, zoom: None, accent: None, theme: None, on_open: None, on_focus: None, broadcast: false, left_out: Vec::new(), minimized: Vec::new(), spaces: Vec::new(), open: true, saved: None, mark: None, tint: None }
    }

    /// Docked at `d`, the panes making room; its splits turn with it.
    pub(super) fn dock_roamer(&mut self, d: Dock) {
        if upright(d) != upright(self.roamer.dock) {
            if let Some(ws) = &mut self.roamer.ws {
                turned(&mut ws.root);
            }
        }
        let r = &mut self.roamer;
        (r.dock, r.floaty, r.up, r.tab, r.slide) = (d, false, true, false, None);
        self.changed();
    }

    /// Over the panes, where it is.
    pub(super) fn float_roamer(&mut self) {
        let r = &mut self.roamer;
        (r.floaty, r.up, r.tab, r.on) = (true, false, false, true);
        r.slide = Some((true, 1.0, Instant::now()));
        self.changed();
    }

    /// Alt Shift `: on to the next side, then floaty, then round again.
    pub(super) fn next_roam_side(&mut self) {
        if self.roamer.ws.is_none() {
            return self.bring_roamer();
        }
        let i = at(self.roamer.dock);
        match (self.roamer.floaty, i + 1 < Dock::ALL.len()) {
            (true, _) => self.dock_roamer(Dock::Right),
            (false, true) => self.dock_roamer(Dock::ALL[i + 1]),
            (false, false) => {
                self.dock_roamer(Dock::Right);
                self.float_roamer();
            }
        }
        self.roamer.on = true;
    }

    /// The pin's menu, under it: the sides it can be at, the one it is at
    /// ticked; over the panes; away.
    pub(super) fn open_roam_menu(&mut self) {
        use crate::palette::{Action, Item};
        let Some(r) = self.multi_tags.iter().find(|(.., k)| *k == watch::Tag::Pin).map(|(r, ..)| *r) else { return };
        let tick = |on: bool| if on { "✓" } else { "" };
        let row = |label: &str, hint: &str, action| Some(Item { label: label.into(), hint: hint.into(), action });
        let mut items: Vec<Option<Item>> = [Dock::Left, Dock::Right, Dock::Top, Dock::Bottom].iter().map(|d| row(d.name(), tick(!self.roamer.floaty && *d == self.roamer.dock), Action::RoamDock(at(*d) as u8))).collect();
        items.extend([row("Float", tick(self.roamer.floaty), Action::RoamFloat), None, row("Next side", "Alt Shift `", Action::RoamNext), row("Put away", "Alt `", Action::Roam)]);
        self.open_items_menu_at(items, (r.x, r.y + r.h + self.px(2.0)));
    }

    /// Pane `id` the one you are in, wherever it is: the roamer brought up
    /// for one of its own.
    pub(super) fn go_roam(&mut self, id: PaneId) {
        if let Some(ws) = self.roamer.ws.as_mut().filter(|w| w.root.contains(id)) {
            ws.focus = id;
            if ws.zoom.is_some_and(|z| z != id) {
                ws.zoom = None;
            }
            self.bring_roamer();
        }
    }

    /// A pane of it closed (its program ended, Alt X): its room to the
    /// others, the last taking the roamer with it.
    pub(super) fn close_in_roamer(&mut self, id: PaneId) {
        let heir = self.split_from.remove(&id);
        self.leave_roamer(id, heir);
        self.changed();
    }

    /// Pane `id` out of it, its terminal left as it is.
    fn leave_roamer(&mut self, id: PaneId, heir: Option<PaneId>) {
        let Some(ws) = &mut self.roamer.ws else { return };
        let beside = ws.root.place_of(id).map(|p| p.0);
        let heir = heir.filter(|h| *h != id && ws.root.contains(*h));
        if ws.zoom == Some(id) {
            ws.zoom = None;
        }
        if !ws.root.remove_to(id, heir) {
            let r = &mut self.roamer;
            (r.ws, r.on, r.up, r.tab, r.slide) = (None, false, false, false, None);
            r.dividers.clear();
        } else if ws.focus == id {
            ws.focus = heir.or(beside).filter(|b| ws.root.contains(*b)).unwrap_or_else(|| ws.root.last_pane());
        }
        self.full = true;
    }

    /// Pane `id` from the roamer into the workspace or back, beside
    /// `target` there.
    pub(super) fn move_across(&mut self, id: PaneId, target: PaneId, dir: Dir, before: bool) {
        if self.roam_holds(id) {
            self.leave_roamer(id, None);
            let ws = self.ws_mut();
            ws.zoom = None;
            ws.root.split_beside(target, id, dir, before);
            ws.focus = id;
            self.roamer.on = false;
        } else {
            self.leave_workspace(id);
            if let Some(roam) = &mut self.roamer.ws {
                roam.zoom = None;
                roam.root.split_beside(target, id, dir, before);
                roam.focus = id;
            }
            self.roamer.on = true;
        }
        self.split_from.remove(&id);
    }

    /// Pane `id` out of the workspace, its terminal left as it is; its only
    /// one, and a new shell in its folder stands in its place.
    fn leave_workspace(&mut self, id: PaneId) {
        if matches!(self.ws().root, Node::Pane(only) if only == id) {
            let cwd = self.panes.get(&id).and_then(|p| p.pty.cwd()).unwrap_or_else(pty::home);
            self.target = self.machine_of(id);
            let new = self.spawn(Start { cmd: String::new(), cwd, pane: None, host: None, key: None });
            self.ws_mut().root.split_beside(id, new, Dir::Across, false);
        }
        let heir = self.split_from.remove(&id);
        let ws = self.ws_mut();
        let beside = ws.root.place_of(id).map(|p| p.0);
        let heir = heir.filter(|h| *h != id && ws.root.contains(*h));
        ws.root.remove_to(id, heir);
        ws.zoom = None;
        ws.minimized.retain(|m| *m != id);
        ws.left_out.retain(|m| *m != id);
        if ws.focus == id {
            ws.focus = heir.or(beside).filter(|b| ws.root.contains(*b)).unwrap_or_else(|| ws.root.last_pane());
        }
    }

    /// What that does now, for a menu.
    pub(super) fn promote_label(&self) -> String {
        if self.in_roamer() { format!("Move to {}", self.ws().name) } else { "Move to roamer".into() }
    }

    /// Alt Shift R: the pane you are in moved into the roamer, beside what
    /// is there (A on the "Promote a pane" boards), which comes up with it;
    /// in the roamer, back into the workspace, beside the pane you left.
    pub(super) fn promote(&mut self) {
        let Some(id) = self.focused().filter(|id| self.popout_of(*id).is_none()) else { return };
        if self.roam_holds(id) {
            let target = self.ws().focus;
            let dir = self.split_way(target);
            self.move_across(id, target, dir, false);
            return self.changed();
        }
        match self.roamer.ws.as_ref().map(|w| w.focus) {
            // Along its length, as its splits go.
            Some(at) => self.move_across(id, at, if upright(self.roamer.dock) { Dir::Down } else { Dir::Across }, false),
            None => {
                self.leave_workspace(id);
                self.roamer.ws = Some(Self::roam_ws(Node::Pane(id), id));
            }
        }
        self.bring_roamer();
    }

    /// Two panes, one of the roamer's and one of the workspace's, each in
    /// the other's place.
    pub(super) fn swap_across(&mut self, a: PaneId, b: PaneId) {
        let (mine, theirs) = if self.roam_holds(a) { (a, b) } else { (b, a) };
        let Some(roam) = &mut self.roamer.ws else { return };
        roam.root.replace(mine, theirs);
        roam.zoom = None;
        if roam.focus == mine {
            roam.focus = theirs;
        }
        let ws = self.ws_mut();
        ws.root.replace(theirs, mine);
        ws.zoom = None;
        if ws.focus == theirs {
            ws.focus = mine;
        }
    }

    /// How far in it is over the panes, 0 to 1.
    fn roam_through(&self) -> f32 {
        match self.roamer.slide {
            Some((show, from, at)) => {
                let step = super::ease::through(at.elapsed());
                if show { (from + step).min(1.0) } else { (from - step).max(0.0) }
            }
            None => 0.0,
        }
    }

    /// In over the panes, or out, from where it is.
    pub(super) fn roam_slide(&mut self, show: bool) {
        if self.roam_beside() || self.roamer.slide.is_some_and(|(s, ..)| s == show) || (!show && self.roamer.slide.is_none()) {
            return;
        }
        let from = self.roam_through();
        self.roamer.slide = Some((show, from, Instant::now()));
        self.relayout();
    }

    /// The pointer moved: at its edge (floaty) or on its tab, it comes in
    /// over the panes; gone from it, away, unless you are in it.
    pub(super) fn roam_track(&mut self, x: i32, y: i32) {
        if self.roamer.ws.is_none() || self.roam_beside() || self.drag.is_some() || self.menu.is_some() || self.palette.is_some() || self.settings.is_some() || self.split_pop.is_some() {
            return;
        }
        let a = self.area();
        let e = self.px(4.0);
        let at_edge = self.roamer.floaty && cut(a, self.roamer.dock, e, 0).0.contains(x, y);
        if at_edge || self.roam_tab().is_some_and(|r| r.contains(x, y)) {
            return self.roam_slide(true);
        }
        let (d, m) = (self.roam_drawer(), self.px(16.0));
        let over = Rect { x: d.x - m, y: d.y - m, w: d.w + 2 * m, h: d.h + 2 * m }.contains(x, y);
        if !over && !self.roamer.on {
            self.roam_slide(false);
        }
    }

    /// The pointer gone from the window. At a screen's edge that is where
    /// it is brought in from: it goes only if you are not in it.
    pub(super) fn roam_leave(&mut self) {
        if !self.roamer.on && self.menu.is_none() && self.drag.is_none() {
            self.roam_slide(false);
        }
    }

    /// A press on its tab: up, beside the panes.
    pub(super) fn roam_press(&mut self) -> bool {
        let (x, y) = self.pointer;
        if self.roam_over() && self.roam_drawer().contains(x, y) {
            return false;
        }
        if self.roam_tab().is_some_and(|r| r.contains(x, y)) {
            self.bring_roamer();
            return true;
        }
        false
    }

    /// The line at its inner edge, within reach: dragged to size it.
    pub(super) fn roam_edge(&self, x: i32, y: i32) -> Option<Dir> {
        if !self.roam_beside() && !self.roamer.slide.is_some_and(|(s, ..)| s) || self.roamer.ws.is_none() {
            return None;
        }
        let (r, g, reach) = (self.roam_rect(), self.card_gap(), self.px(2.0));
        let t = g + 2 * reach;
        let line = match self.roamer.dock {
            Dock::Right => Rect { x: r.x - g - reach, w: t, ..r },
            Dock::Left => Rect { x: r.x + r.w - reach, w: t, ..r },
            Dock::Bottom => Rect { y: r.y - g - reach, h: t, ..r },
            Dock::Top => Rect { y: r.y + r.h - reach, h: t, ..r },
        };
        line.contains(x, y).then_some(if upright(self.roamer.dock) { Dir::Across } else { Dir::Down })
    }

    /// That line pressed: held to drag; twice, its usual size again.
    pub(super) fn roam_edge_press(&mut self) -> bool {
        let (x, y) = self.pointer;
        if self.roam_edge(x, y).is_none() {
            return false;
        }
        if self.roamer.edge_click.take().is_some_and(|t| t.elapsed() < Duration::from_millis(400)) {
            let i = at(self.roamer.dock);
            self.roamer.size[i] = SIZES[i];
            self.changed();
            return true;
        }
        self.roamer.edge_click = Some(Instant::now());
        self.drag = Some(Drag::Roam);
        true
    }

    pub(super) fn roam_edge_drag(&mut self, x: i32, y: i32) {
        let a = self.whole_panes_area();
        let (n, long) = match self.roamer.dock {
            Dock::Right => (a.x + a.w - x, a.w),
            Dock::Left => (x - a.x, a.w),
            Dock::Bottom => (a.y + a.h - y, a.h),
            Dock::Top => (y - a.y, a.h),
        };
        self.roamer.edge_click = None;
        self.roamer.size[at(self.roamer.dock)] = (n as f32 / long.max(1) as f32).clamp(0.1, 0.85);
        self.changed();
    }

    /// One of its headers carried to the window's edge: the side it would
    /// dock at.
    pub(super) fn roam_aim(&self, pane: PaneId, x: i32, y: i32) -> Option<Dock> {
        if !self.roam_holds(pane) {
            return None;
        }
        let a = self.area();
        Dock::ALL.into_iter().find(|d| cut(a, *d, self.px(24.0), 0).0.contains(x, y))
    }

    /// Where it would be at side `d`.
    pub(super) fn roam_would(&self, d: Dock) -> Rect {
        self.roam_cut(d).0
    }

    /// Its tab, on the ground: a quiet card, its terminals' marks, one that
    /// waits on you amber, one that is done ticked.
    pub(super) fn draw_roam_tab(&mut self) {
        let Some(r) = self.roam_tab() else { return };
        let t = self.cur_theme;
        let lift = if t.dark { 0xFFFFFF } else { 0x000000 };
        let on = r.contains(self.pointer.0, self.pointer.1);
        self.canvas.fill(r, mix(t.bg, lift, if on { 14 } else { 6 }));
        self.canvas.card(r, self.card_radius(), self.card_ground(), mix(t.bg, lift, 16));
        let (dim, fg) = (mix(t.bg, lift, 120), mix(t.bg, lift, 200));
        let b = self.px(14.0);
        let waiting: Vec<PaneId> = self.activity().iter().filter(|d| d.state == 3).map(|d| d.id).collect();
        let mut marks = vec![(icons::PIN, dim)];
        for id in self.roam_all() {
            let Some(p) = self.panes.get(&id) else { continue };
            let running = terminals::pane_running(p);
            let mark = match &running {
                Some(cmd) => icons::program_mark(cmd).unwrap_or(icons::PLAY),
                None if p.shell.blocks.last().is_some_and(|b| b.exit == Some(0)) => icons::CHECK,
                None if p.shell.blocks.last().is_some_and(|b| b.exit.is_some()) => icons::CLOSE,
                None => icons::TERMINAL,
            };
            marks.push((mark, if waiting.contains(&id) { ACTIVITY } else if running.is_some() { fg } else { dim }));
        }
        let step = b + self.px(10.0);
        for (i, (mark, ink)) in marks.into_iter().enumerate() {
            let n = self.px(10.0) + i as i32 * step;
            let at = if upright(self.roamer.dock) { Rect { x: r.x + (r.w - b) / 2, y: r.y + n, w: b, h: b } } else { Rect { x: r.x + n, y: r.y + (r.h - b) / 2, w: b, h: b } };
            if at.x + b < r.x + r.w && at.y + b < r.y + r.h {
                self.canvas.icon_in(mark, at, b, ink);
            }
        }
        self.damage.push(r);
    }

    /// Whether it is over the panes, to be drawn again every frame.
    pub(super) fn draw_roam_over(&mut self) {
        if !self.roam_over() {
            return;
        }
        let p = self.roam_through();
        let shown = self.roamer.slide.is_some_and(|(s, ..)| s);
        if p <= 0.0 && !shown {
            // Put away: what was under it is back (floats_off), once more.
            self.roamer.slide = None;
            return self.relayout();
        }
        let d = self.roam_drawer();
        let shadow = self.px(14.0);
        let dock = self.roamer.dock;
        let area = match dock {
            Dock::Right => Rect { x: d.x - shadow, w: d.w + shadow, ..d },
            Dock::Left => Rect { w: d.w + shadow, ..d },
            Dock::Bottom => Rect { y: d.y - shadow, h: d.h + shadow, ..d },
            Dock::Top => Rect { h: d.h + shadow, ..d },
        };
        self.float_save(area);
        // What can be clicked under it cannot be.
        let holds: Vec<PaneId> = self.roam_all();
        self.multi_tags.retain(|(r, id, _)| holds.contains(id) || !(r.x < d.x + d.w && d.x < r.x + r.w && r.y < d.y + d.h && d.y < r.y + r.h));
        let ground = self.card_ground();
        self.canvas.fill(d, ground);
        for i in 0..shadow {
            let a = (60 * (shadow - i) * (shadow - i) / (shadow * shadow)) as u32;
            let line = match dock {
                Dock::Right => Rect { x: d.x - 1 - i, w: 1, ..d },
                Dock::Left => Rect { x: d.x + d.w + i, w: 1, ..d },
                Dock::Bottom => Rect { y: d.y - 1 - i, h: 1, ..d },
                Dock::Top => Rect { y: d.y + d.h + i, h: 1, ..d },
            };
            self.canvas.round_fill(line, 0, 0x000000, a);
        }
        let focus = self.focused();
        for id in self.roam_drawn() {
            let n = self.term_number(id).unwrap_or(1);
            self.draw_pane(id, n, true, focus == Some(id));
            self.card_edge(id, focus == Some(id));
        }
        if p < 1.0 {
            // Between: as drawn, put back over what was under it, that far
            // along, as the sidebar is.
            let (pixels, pw, ph) = self.canvas.snapshot(area, area.w);
            if let Some(under) = self.floats_under.last().cloned() {
                self.canvas.restore(&under);
            }
            let left = 1.0 - super::ease::SNAP.at(p);
            let by = |long: i32| (left * 0.2 * long as f32).round().max(0.0) as i32;
            let (dx, dy) = match dock {
                Dock::Right => (by(d.w), 0),
                Dock::Left => (-by(d.w), 0),
                Dock::Bottom => (0, by(d.h)),
                Dock::Top => (0, -by(d.h)),
            };
            let alpha = (super::ease::FADE.at(p) * 255.0).round().clamp(0.0, 255.0) as u32;
            self.canvas.blit(&pixels, pw, ph, area.x + dx, area.y + dy, alpha);
            self.redraw();
        }
        self.damage.push(area);
    }

    /// Where it is, as the session has it for every window.
    pub(super) fn roam_place(&self) -> persist::RoamPlace {
        let r = &self.roamer;
        persist::RoamPlace { dock: at(r.dock) as u8, floaty: r.floaty, up: r.up, tab: r.tab, size: r.size.iter().map(|s| (s * 1000.0).round() as u32).collect() }
    }

    /// Put there, as another window has it. The keys, and how far in it is
    /// over the panes, are this window's.
    pub(super) fn take_roam_place(&mut self, p: &persist::RoamPlace) {
        let r = &mut self.roamer;
        r.dock = Dock::ALL.get(p.dock as usize).copied().unwrap_or_default();
        (r.floaty, r.up, r.tab) = (p.floaty, p.up, p.tab);
        for (to, from) in r.size.iter_mut().zip(&p.size) {
            *to = (*from as f32 / 1000.0).clamp(0.1, 0.85);
        }
        if r.up {
            r.slide = None;
        } else if !r.floaty && r.slide.is_none() {
            // Put away there: you are not left in what is not seen.
            r.on = false;
        }
    }

    /// Among the window's workspaces while the session's list is taken in
    /// (shared.rs), as one of them; but for one the session has another of
    /// (`its`): that one's it is added to, given back to be.
    pub(super) fn roam_in(&mut self, its: Option<u64>) -> Option<Workspace> {
        let ws = self.roamer.ws.take()?;
        if its.is_some_and(|id| id != ws.id) {
            return Some(ws);
        }
        self.workspaces.push(ws);
        None
    }

    /// And out again: workspace `id`, gone if it was closed elsewhere.
    pub(super) fn roam_out(&mut self, id: u64, apart: Option<Workspace>) {
        if let Some(wi) = self.workspaces.iter().position(|w| w.id == id) {
            let mut ws = self.workspaces.remove(wi);
            (ws.saved, ws.mark, ws.tint) = (None, None, None);
            self.roamer.ws = Some(ws);
        }
        if let Some(apart) = apart {
            let mut ids = Vec::new();
            apart.root.panes(&mut ids);
            match &mut self.roamer.ws {
                Some(ws) => {
                    for id in ids {
                        let last = ws.root.last_pane();
                        ws.root.split_beside(last, id, if upright(self.roamer.dock) { Dir::Down } else { Dir::Across }, false);
                    }
                }
                None => self.roamer.ws = Some(apart),
            }
        }
        if self.roamer.ws.is_none() {
            let r = &mut self.roamer;
            (r.on, r.up, r.tab, r.slide) = (false, false, false, None);
            r.dividers.clear();
        }
    }

    /// Back as it was kept: its terminals taken up where they still run.
    pub(super) fn open_roamer(&mut self, spec: &WorkspaceSpec) {
        let Some(layout) = &spec.layout else { return };
        self.roamer.on = false;
        self.take_roam_place(spec.roamer.as_ref().unwrap_or(&Default::default()));
        let made = WorkspaceSpec { layout: Some(layout.clone()), ..Default::default() };
        let mut ids = Vec::new();
        let root = made.build(&mut |start| {
            self.target = start.host.clone().map_or(0, |h| self.machine_for(&h));
            let id = self.spawn(start);
            ids.push(id);
            id
        });
        let saved = persist::ids_in_order(layout);
        let focus = spec.focus.and_then(|sid| saved.iter().position(|s| *s == sid)).filter(|_| saved.len() == ids.len()).map(|i| ids[i]);
        let mut ws = Self::roam_ws(root, focus.unwrap_or(ids[0]));
        ws.id = spec.id.unwrap_or(ws.id);
        ws.rev = spec.rev.unwrap_or(0);
        self.roamer.ws = Some(ws);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_side_takes_its_own_and_leaves_the_rest() {
        let a = Rect { x: 10, y: 20, w: 1000, h: 600 };
        for d in Dock::ALL {
            let (mine, rest) = cut(a, d, 200, 8);
            let (n, left) = if upright(d) { (mine.w, rest.w) } else { (mine.h, rest.h) };
            assert_eq!((n, left), (200, if upright(d) { 792 } else { 392 }), "{d:?}");
            // Neither out of the whole, nor over the other.
            for r in [mine, rest] {
                assert!(r.x >= a.x && r.y >= a.y && r.x + r.w <= a.x + a.w && r.y + r.h <= a.y + a.h, "{d:?} {r:?}");
            }
            let apart = if upright(d) { mine.x >= rest.x + rest.w + 8 || rest.x >= mine.x + mine.w + 8 } else { mine.y >= rest.y + rest.h + 8 || rest.y >= mine.y + mine.h + 8 };
            assert!(apart, "{d:?}");
        }
    }

    #[test]
    fn its_splits_turn_with_it_and_back() {
        let mut n = Node::Pane(1);
        n.split(1, 2, Dir::Down);
        n.split(2, 3, Dir::Across);
        let was = n.clone();
        turned(&mut n);
        assert!(matches!(&n, Node::Split { dir: Dir::Across, children, .. } if matches!(&children[1], Node::Split { dir: Dir::Down, .. })));
        turned(&mut n);
        assert_eq!(format!("{n:?}"), format!("{was:?}"));
    }
}
