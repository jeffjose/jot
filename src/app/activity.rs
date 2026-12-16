//! Activity ("P4" and "P5a" on the "jot: refresh, with Rex" canvas): what
//! the programs in the panes say of themselves, gathered in one place. A
//! program asks to be looked at by the bell or a desktop notice (OSC 9, OSC
//! 777: Claude Code's notices when it waits on you), and says what it is
//! doing by Rex's program status (OSC 7501): working, done, waiting on you,
//! failed. The sidebar lists those that wait on you, Ctrl K has them first,
//! a workspace's tab is ringed while one of its panes waits, and the roamer's
//! button has a dot (panel.rs). Being in the pane puts away what it said,
//! but for working.

use super::roamer::ROAMER;
use super::*;

/// A pane's program and what it said.
pub(super) struct Doing {
    pub id: PaneId,
    pub wi: usize,
    /// 1 working, 2 done, 3 waiting on you, 4 failed.
    pub state: u8,
    pub what: String,
}

impl App {
    /// Every pane's say, a pane once though it shows in two workspaces.
    pub(super) fn activity(&self) -> Vec<Doing> {
        let mut out: Vec<Doing> = Vec::new();
        for (wi, ws) in self.workspaces.iter().enumerate().chain(self.roamer.ws.as_ref().map(|ws| (ROAMER, ws))) {
            let mut ids = Vec::new();
            ws.root.panes(&mut ids);
            for id in ids {
                if out.iter().any(|d| crate::mux::base_id(d.id) == crate::mux::base_id(id)) {
                    continue;
                }
                let Some(p) = self.panes.get(&id) else { continue };
                let Some((state, what, _)) = &p.shell.need else { continue };
                out.push(Doing { id, wi, state: *state, what: what.clone() });
            }
        }
        out
    }

    /// Workspace `wi` has a pane waiting on you (zero-allocation direct walk,
    /// preserving `activity()`'s first-workspace deduplication by `base_id`).
    pub(super) fn ws_waiting(&self, wi: usize) -> bool {
        fn node_has_base(n: &Node, target: u64) -> bool {
            match n {
                Node::Pane(id) => crate::mux::base_id(*id) == target,
                Node::Split { children, .. } => children.iter().any(|c| node_has_base(c, target)),
            }
        }
        fn walk(app: &App, n: &Node, wi: usize) -> bool {
            match n {
                Node::Pane(id) => {
                    if !app.panes.get(id).is_some_and(|p| p.shell.need.as_ref().is_some_and(|n| n.0 == 3)) {
                        return false;
                    }
                    let bid = crate::mux::base_id(*id);
                    !(0..wi).any(|prev| node_has_base(&app.workspaces[prev].root, bid))
                }
                Node::Split { children, .. } => children.iter().any(|c| walk(app, c, wi)),
            }
        }
        self.workspaces.get(wi).is_some_and(|ws| walk(self, &ws.root, wi))
    }

    /// The pane you are in, the window in front: what it said that wanted
    /// you put away (done, waiting, failed). True when something went.
    pub(super) fn activity_seen(&mut self) -> bool {
        if !self.focused_window {
            return false;
        }
        let Some(f) = self.focused() else { return false };
        let Some(p) = self.panes.get_mut(&f) else { return false };
        if p.shell.need.as_ref().is_some_and(|n| n.0 >= 2) {
            p.shell.need = None;
            return true;
        }
        false
    }

    /// To pane `id`, in its workspace, or in the roamer.
    pub(super) fn go_pane(&mut self, id: PaneId) {
        if self.roam_holds(id) {
            return self.go_roam(id);
        }
        if let Some(wi) = self.workspaces.iter().position(|w| w.root.contains(id)) {
            self.go_to(wi);
            self.set_focus(id);
            self.full = true;
            self.redraw();
        }
    }
}
