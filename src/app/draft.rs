//! Workspaces saved as they are built, a look around kept apart (option A
//! on the "jot: pane header badge" canvas, Workspaces page). A workspace's
//! saved layout is its terminals and how they are split. What builds it is
//! saved at once: a split, a pane closed, Alt N, a terminal dragged onto a
//! pane. What only looks is not: a terminal clicked into a pane from the
//! sidebar, Alt , and Alt ., Alt ' put it there for a look, the pane a
//! peek, saved as the terminal it showed before. A peek says so with a
//! KEEP tag on its caption, and its workspace with a dot in its sidebar row,
//! Revert and Save. Typed into, its KEEP clicked, or Save (Ctrl Shift S),
//! it is kept: saved as it is. Revert puts the saved layout back, the
//! terminals that left it taken back from the session (they ran on all the
//! while: a pane gone is only a view gone). A peek stays while jot runs
//! (another workspace gone to and back, it is there); after a restart each
//! workspace opens as saved. Each workspace's last layouts saved are kept,
//! for Undo layout change (Ctrl Shift Z). Its name, mark and colors are not
//! part of it: they change at once.

use super::*;
use crate::mux::{app_id, base_id, split_id};

/// How many layouts saved before each workspace keeps for Undo.
const UNDO_KEPT: usize = 20;

/// A layout's shape, as drafts compare them: each terminal by its base
/// id (whatever view shows it), each split by its way; sizes are not part
/// of it, being each window's own.
pub(super) fn node_shape(n: &Node) -> String {
    match n {
        Node::Pane(id) => format!("p{:x}", base_id(*id)),
        Node::Split { dir, children, .. } => format!("{}({})", if matches!(dir, Dir::Across) { "a" } else { "d" }, children.iter().map(node_shape).collect::<Vec<_>>().join(",")),
    }
}

/// Zero-allocation structural shape equality matching `node_shape(a) == node_shape(b)`.
pub(super) fn node_shape_eq(a: &Node, b: &Node) -> bool {
    match (a, b) {
        (Node::Pane(x), Node::Pane(y)) => base_id(*x) == base_id(*y),
        (Node::Split { dir: da, children: ca, .. }, Node::Split { dir: db, children: cb, .. }) => {
            da == db && ca.len() == cb.len() && ca.iter().zip(cb).all(|(x, y)| node_shape_eq(x, y))
        }
        _ => false,
    }
}

/// The layout with each pane as its terminal's base id.
pub(super) fn base_node(n: &Node) -> Node {
    match n {
        Node::Pane(id) => Node::Pane(base_id(*id)),
        Node::Split { dir, children, sizes } => Node::Split { dir: *dir, children: children.iter().map(base_node).collect(), sizes: sizes.clone() },
    }
}

/// A layout as it is saved: each pane by its terminal's base id, a peek by
/// the terminal it stands in for.
pub(super) fn with_peeks(n: &Node, peeks: &HashMap<PaneId, u64>) -> Node {
    match n {
        Node::Pane(id) => Node::Pane(peeks.get(id).copied().unwrap_or_else(|| base_id(*id))),
        Node::Split { dir, children, sizes } => Node::Split { dir: *dir, children: children.iter().map(|c| with_peeks(c, peeks)).collect(), sizes: sizes.clone() },
    }
}

impl App {
    /// Whether workspace `wi` is not as it was saved.
    pub(super) fn is_draft(&self, wi: usize) -> bool {
        let Some(ws) = self.workspaces.get(wi) else { return false };
        ws.saved.as_ref().is_some_and(|s| !node_shape_eq(s, &ws.root))
    }

    /// Workspace `wi` saved as it is now, its peeks kept.
    pub(super) fn save_workspace(&mut self, wi: usize) {
        let Some(ws) = self.workspaces.get(wi) else { return };
        let mut ids = Vec::new();
        ws.root.panes(&mut ids);
        self.peeks.retain(|p, _| !ids.contains(p));
        crate::debuglog::log(format!("workspace {}: saved", ws.name));
        self.autosave();
        self.unsaved = true;
        self.side_dirty = true;
        self.full = true;
        self.redraw();
    }

    /// Workspace `wi`'s layout as it is saved now: as it is, each peek as
    /// the terminal it stands in for.
    fn saved_now(&self, wi: usize) -> Node {
        with_peeks(&self.workspaces[wi].root, &self.peeks)
    }

    /// Each workspace saved as it is now (see saved_now), when that is not
    /// how it was saved: the layout it had kept for Undo layout change. One
    /// being put back as saved (its terminals on their way) is left be.
    pub(super) fn autosave(&mut self) {
        let mut live = Vec::new();
        for ws in &self.workspaces {
            ws.root.panes(&mut live);
        }
        self.peeks.retain(|p, _| live.contains(p));
        for wi in 0..self.workspaces.len() {
            let ws_id = self.workspaces[wi].id;
            if self.workspaces[wi].saved.is_none() || self.taking.iter().any(|(_, _, p)| *p == terminals::Place::Revert(ws_id)) {
                continue;
            }
            let now = self.saved_now(wi);
            let ws = &mut self.workspaces[wi];
            let was = ws.saved.take().unwrap();
            if node_shape(&was) != node_shape(&now) {
                crate::debuglog::log(format!("workspace {}: saved as {}", ws.name, node_shape(&now)));
                let undo = self.layout_undo.entry(ws_id).or_default();
                undo.push(was);
                if undo.len() > UNDO_KEPT {
                    undo.remove(0);
                }
                self.side_dirty = true;
            }
            ws.saved = Some(now);
        }
    }

    /// Pane `old` is `new` now (stand_in): for a look (`peek`), saved as
    /// what `old` was saved as, unless that is what it shows now; else kept.
    pub(super) fn peeked(&mut self, old: PaneId, new: PaneId, peek: bool) {
        let was = self.peeks.remove(&old).unwrap_or_else(|| base_id(old));
        // The quake window has no looks: its one layout is what you work in,
        // so a terminal clicked into a pane there stays (no KEEP).
        if peek && !crate::quake_mode() && was != base_id(new) {
            self.peeks.insert(new, was);
        }
        self.side_dirty = true;
    }

    /// Whether pane `id` is shown for a look.
    pub(super) fn is_peek(&self, id: PaneId) -> bool {
        self.peeks.contains_key(&id)
    }

    /// Pane `id`, shown for a look, kept: its workspace saved with it.
    pub(super) fn keep_pane(&mut self, id: PaneId) {
        if self.peeks.remove(&id).is_some() {
            crate::debuglog::log(format!("pane {id:x}: kept"));
            if let Some(p) = self.panes.get_mut(&id) {
                p.full = true;
            }
            self.autosave();
            self.unsaved = true;
            self.side_dirty = true;
            self.full = true;
            self.redraw();
        }
    }

    /// Workspace `wi` as another window has it: its panes where the saved
    /// layout has another terminal, the splits the same, taken for peeks
    /// (that window's), so that a change here does not save them.
    pub(super) fn infer_peeks(&mut self, wi: usize) {
        fn walk(n: &Node, s: &Node, out: &mut Vec<(PaneId, u64)>) {
            match (n, s) {
                (Node::Pane(id), Node::Pane(b)) if base_id(*id) != *b => out.push((*id, *b)),
                (Node::Split { dir: d1, children: c1, .. }, Node::Split { dir: d2, children: c2, .. }) if d1 == d2 && c1.len() == c2.len() => {
                    for (a, b) in c1.iter().zip(c2) {
                        walk(a, b, out);
                    }
                }
                _ => {}
            }
        }
        let Some(ws) = self.workspaces.get(wi) else { return };
        let Some(saved) = &ws.saved else { return };
        let mut found = Vec::new();
        walk(&ws.root, saved, &mut found);
        self.peeks.extend(found);
    }

    /// Workspace `wi` back to the layout saved before the last change
    /// saved (Undo layout change).
    pub(super) fn undo_layout(&mut self, wi: usize) {
        let Some(ws_id) = self.workspaces.get(wi).map(|w| w.id) else { return };
        let Some(prev) = self.layout_undo.get_mut(&ws_id).and_then(|u| u.pop()) else {
            return self.toast("Nothing to undo", "No layout change saved in this workspace since jot started", None, None);
        };
        crate::debuglog::log(format!("workspace {}: undo, back to {}", self.workspaces[wi].name, node_shape(&prev)));
        let mut ids = Vec::new();
        self.workspaces[wi].root.panes(&mut ids);
        self.peeks.retain(|p, _| !ids.contains(p));
        self.workspaces[wi].saved = Some(prev);
        self.revert_workspace(wi);
        self.side_dirty = true;
        self.full = true;
        self.redraw();
    }

    /// A workspace's saved layout as a spec says it, for machine `k`'s
    /// session: each terminal on the machine its host names (`k`'s when
    /// none). None when it has no terminal.
    pub(super) fn saved_from_spec(&mut self, spec: &persist::Spec, k: usize) -> Option<Node> {
        match spec {
            persist::Spec::Pane { id: Some(sid), host, empty: false, .. } => {
                let m = match host {
                    None => k,
                    Some(h) => self.machine_for(h),
                };
                Some(Node::Pane(app_id(m, *sid)))
            }
            persist::Spec::Across { v: kids, .. } | persist::Spec::Down { h: kids, .. } => {
                let dir = if matches!(spec, persist::Spec::Across { .. }) { Dir::Across } else { Dir::Down };
                let mut children: Vec<Node> = kids.iter().filter_map(|s| self.saved_from_spec(s, k)).collect();
                match children.len() {
                    0 => None,
                    1 => children.pop(),
                    n => Some(Node::Split { dir, children, sizes: vec![1.0 / n as f32; n] }),
                }
            }
            _ => None,
        }
    }

    /// Workspace `wi` put back as it was saved. The terminals that left it
    /// and that no pane here shows are taken back from their sessions
    /// first (it is put back once they come); one ended since, left out.
    pub(super) fn revert_workspace(&mut self, wi: usize) {
        if !self.is_draft(wi) {
            return;
        }
        let ws_id = self.workspaces[wi].id;
        let Some(saved) = self.workspaces[wi].saved.clone() else { return };
        let mut ids = Vec::new();
        saved.panes(&mut ids);
        let free = self.free_terminals();
        let mut want: std::collections::BTreeMap<usize, Vec<u64>> = Default::default();
        for id in ids {
            let base = base_id(id);
            if !self.views(base).is_empty() || self.held.contains_key(&base) {
                continue;
            }
            let (m, sid) = split_id(base);
            let asked = self.taking.iter().any(|(tm, s, _)| *tm == m && s.layout.as_ref().is_some_and(|l| persist::ids_in_order(l).contains(&sid)));
            let there = free.iter().any(|f| f.k == m && f.sid == sid && !f.elsewhere);
            let reached = self.machines.get(m).is_some_and(|x| x.client.connected());
            if there && reached && !asked {
                want.entry(m).or_default().push(sid);
            }
        }
        if !want.is_empty() {
            crate::debuglog::log(format!("workspace {}: reverting, taking back {want:?}", self.workspaces[wi].name));
            for (m, sids) in want {
                let pane = |sid: u64| persist::Spec::Pane { cmd: String::new(), cwd: None, empty: false, id: Some(sid), host: None, key: None };
                let layout = persist::Spec::Across { v: sids.iter().map(|s| pane(*s)).collect(), sizes: Vec::new() };
                self.taking.push((m, WorkspaceSpec { layout: Some(layout), ..Default::default() }, terminals::Place::Revert(ws_id)));
                self.machines[m].client.take(sids);
            }
            return;
        }
        self.put_back_saved(wi);
    }

    /// The terminals a revert waited for come (see revert_workspace): the
    /// workspace put back now, if it is still a draft.
    pub(super) fn revert_taken(&mut self, ws_id: u64) {
        if let Some(wi) = self.workspaces.iter().position(|w| w.id == ws_id) {
            if self.taking.iter().any(|(_, _, p)| *p == terminals::Place::Revert(ws_id)) {
                return;
            }
            self.put_back_saved(wi);
        }
    }

    /// Workspace `wi`'s panes made again as saved: each terminal shown by a
    /// pane it has now, else by a new view of it (one the session gave);
    /// one neither, left out. The panes it shows no more, let go.
    fn put_back_saved(&mut self, wi: usize) {
        let Some(saved) = self.workspaces[wi].saved.clone() else { return };
        let mut was = Vec::new();
        self.workspaces[wi].root.panes(&mut was);
        // As saved, nothing in it is a peek.
        self.peeks.retain(|p, _| !was.contains(p));
        let mut used = self.shown_ids();
        used.retain(|id| !was.contains(id));
        let Some(root) = self.node_from_saved(&saved, &mut used) else {
            crate::debuglog::log(format!("workspace {}: nothing of it as saved is left", self.workspaces[wi].name));
            return;
        };
        let mut now = Vec::new();
        root.panes(&mut now);
        crate::debuglog::log(format!("workspace {}: put back as saved, {} panes", self.workspaces[wi].name, now.len()));
        let ws = &mut self.workspaces[wi];
        ws.root = root;
        // As saved it is; a terminal that ended is left out of that too.
        ws.saved = Some(base_node(&ws.root));
        if !now.contains(&ws.focus) {
            ws.focus = now[0];
        }
        if ws.zoom.is_some_and(|z| !now.contains(&z)) {
            ws.zoom = None;
        }
        ws.spaces.retain(|s| now.contains(s));
        ws.minimized.retain(|m| now.contains(m));
        ws.left_out.retain(|m| now.contains(m));
        for id in was.into_iter().filter(|id| !now.contains(id)) {
            if !self.shown_ids().contains(&id) {
                self.let_go(id);
            }
        }
        self.replay_held();
        self.full = true;
        self.changed();
    }

    /// A saved layout's panes: each terminal by a view here not `used`
    /// already, else a new view of one the session gave (held).
    fn node_from_saved(&mut self, node: &Node, used: &mut Vec<PaneId>) -> Option<Node> {
        match node {
            Node::Pane(base) => {
                if let Some(v) = self.views(*base).into_iter().find(|v| !used.contains(v)) {
                    used.push(v);
                    return Some(Node::Pane(v));
                }
                if self.held.contains_key(base) {
                    let (m, sid) = split_id(*base);
                    self.target = m;
                    let v = self.spawn(Start { cmd: String::new(), cwd: pty::home(), pane: Some(sid), host: None, key: None });
                    used.push(v);
                    return Some(Node::Pane(v));
                }
                None
            }
            Node::Split { dir, children, sizes } => {
                let mut kids = Vec::new();
                let mut shares = Vec::new();
                for (i, c) in children.iter().enumerate() {
                    if let Some(n) = self.node_from_saved(c, used) {
                        kids.push(n);
                        shares.push(sizes.get(i).copied().filter(|s| *s > 0.0).unwrap_or(1.0));
                    }
                }
                match kids.len() {
                    0 => None,
                    1 => kids.pop(),
                    _ => {
                        let total: f32 = shares.iter().sum();
                        Some(Node::Split { dir: *dir, children: kids, sizes: shares.iter().map(|s| s / total).collect() })
                    }
                }
            }
        }
    }

    /// A new workspace with workspace `wi`'s terminals, laid out as it is
    /// now (`as_is`: Save as new workspace, after which `wi` goes back to
    /// as it was saved) or as it was saved (Duplicate). The terminals are
    /// shown in both: second views, which the session gives.
    pub(super) fn copy_workspace(&mut self, wi: usize, as_is: bool) {
        let k = self.ws_machine(wi);
        let spec = self.ws_spec(wi, k);
        let layout = if as_is { spec.layout.clone() } else { spec.saved.clone().or(spec.layout.clone()) };
        let Some(layout) = layout else { return };
        let name = format!("{}-{}", self.workspaces[wi].name, if as_is { "new" } else { "copy" });
        let mine: Vec<u64> = persist::panes_in_order(&layout).into_iter().filter(|(h, _)| h.is_none()).map(|(_, s)| s).collect();
        if mine.is_empty() || !self.machines.get(k).is_some_and(|m| m.client.connected()) {
            return;
        }
        let host = (k > 0).then(|| self.machines[k].host.clone()).flatten();
        let new = WorkspaceSpec { name, host, layout: Some(layout), accent: spec.accent.clone(), theme: spec.theme.clone(), ..Default::default() };
        crate::debuglog::log(format!("workspace {}: {}", self.workspaces[wi].name, if as_is { "saved as new" } else { "duplicated" }));
        self.taking.push((k, new, terminals::Place::Workspace));
        self.machines[k].client.take(mine);
    }

    /// Workspace `wi` moved one place up (-1) or down (1) among its
    /// machine's.
    pub(super) fn move_workspace(&mut self, wi: usize, by: i32) {
        let k = self.ws_machine(wi);
        let same: Vec<usize> = (0..self.workspaces.len()).filter(|&i| self.ws_machine(i) == k).collect();
        let Some(at) = same.iter().position(|&i| i == wi) else { return };
        let to = at as i32 + by;
        if to < 0 || to as usize >= same.len() {
            return;
        }
        let other = same[to as usize];
        let showing = self.workspaces.get(self.current).map(|w| w.id);
        self.workspaces.swap(wi, other);
        if let Some(c) = showing.and_then(|id| self.workspaces.iter().position(|w| w.id == id)) {
            self.current = c;
        }
        self.side_dirty = true;
        self.changed();
    }

    /// Workspace `wi` gone: its panes closed (their terminals run on), as
    /// Close workspace does.
    pub(super) fn delete_workspace(&mut self, wi: usize, event_loop: &ActiveEventLoop) {
        if wi >= self.workspaces.len() {
            return;
        }
        // Kept for Ctrl Shift T, as it is now: its terminals run on. A new
        // name in the session when it comes back, as a copy is given.
        let k = self.ws_machine(wi);
        let mut spec = self.ws_spec(wi, k);
        (spec.id, spec.rev) = (None, None);
        self.closed_ws.push((k, spec, wi));
        if self.closed_ws.len() > 20 {
            self.closed_ws.remove(0);
        }
        if wi != self.current {
            self.go_to(wi);
        }
        // Gone from the list now, not put back as saved on the way out.
        self.ws_mut().saved = None;
        let mut ids = Vec::new();
        self.ws().root.panes(&mut ids);
        for id in ids {
            self.close(id, event_loop);
        }
    }

    /// The workspace closed last back, as Ctrl Shift T brings back a tab:
    /// its terminals, still running, taken back into its layout (as a
    /// machine's listed workspace is opened, foot.rs).
    pub(super) fn reopen_workspace(&mut self) {
        if crate::quake_mode() {
            return;
        }
        let Some((k, spec, at)) = self.closed_ws.pop() else {
            return self.toast("No closed workspace to reopen", "", None, None);
        };
        if !self.machines.get(k).is_some_and(|m| m.client.connected()) {
            let name = self.machine_name(k);
            return self.toast(&format!("{name} can't be reached"), "Its terminals are there still", None, None);
        }
        // This machine's (another's, shown here, are taken from there no
        // more than a copy takes them); one ended since is not given.
        let mine: Vec<u64> = spec.layout.as_ref().map(persist::panes_in_order).unwrap_or_default().into_iter().filter(|(h, _)| h.is_none()).map(|(_, s)| s).collect();
        if mine.is_empty() {
            return self.toast(&format!("{}'s terminals have ended", spec.name), "", None, None);
        }
        crate::debuglog::log(format!("workspace {}: reopened", spec.name));
        // As it was when closed, not as last saved; saved so, as a copy is.
        let mut spec = WorkspaceSpec { saved: None, ..spec };
        // A new name in the session, and the place it had among the tabs
        // to go back to when it comes (as Chrome brings a tab back).
        let id = super::new_ws_id();
        spec.id = Some(id);
        self.reopen_at = Some((id, at));
        spec.host = (k > 0).then(|| self.machines[k].host.clone()).flatten();
        self.taking.push((k, spec, terminals::Place::Workspace));
        self.machines[k].client.take(mine);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn split(dir: Dir, children: Vec<Node>) -> Node {
        let n = children.len();
        Node::Split { dir, children, sizes: vec![1.0 / n as f32; n] }
    }

    #[test]
    fn a_layout_s_shape_is_its_terminals_and_splits_not_its_sizes_nor_views() {
        let a = split(Dir::Across, vec![Node::Pane(1), Node::Pane(2)]);
        let mut b = split(Dir::Across, vec![Node::Pane(1), Node::Pane((3 << 56) | 2)]);
        if let Node::Split { sizes, .. } = &mut b {
            *sizes = vec![0.8, 0.2];
        }
        assert_eq!(node_shape(&a), node_shape(&b));
        let c = split(Dir::Down, vec![Node::Pane(1), Node::Pane(2)]);
        assert_ne!(node_shape(&a), node_shape(&c));
        let d = split(Dir::Across, vec![Node::Pane(1), Node::Pane(4)]);
        assert_ne!(node_shape(&a), node_shape(&d));
    }

    #[test]
    fn a_saved_layout_is_kept_by_terminal_not_by_view() {
        let n = split(Dir::Across, vec![Node::Pane((2 << 56) | 7), Node::Pane(9)]);
        assert_eq!(node_shape(&base_node(&n)), "a(p7,p9)");
    }

    #[test]
    fn a_split_is_saved_and_a_peek_is_saved_as_what_it_stands_in_for() {
        // Pane 1 split, the new pane (3) a second view of terminal 5 put
        // there for a look in place of terminal 2.
        let peek = (1 << 56) | 5;
        let n = split(Dir::Across, vec![Node::Pane(1), Node::Pane(peek)]);
        let mut peeks = HashMap::new();
        assert_eq!(node_shape(&with_peeks(&n, &peeks)), "a(p1,p5)");
        peeks.insert(peek, 2);
        assert_eq!(node_shape(&with_peeks(&n, &peeks)), "a(p1,p2)");
    }
}
