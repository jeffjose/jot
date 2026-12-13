//! The window behind Ctrl K goes to what is picked as the arrows go over
//! it (D on the "Ctrl K now" boards of the "jot: not built yet" canvas):
//! the pane lit in its workspace, scrolled to the line or the command
//! found. Only a look: no hook is run, no terminal resized, nothing saved,
//! and it is all put back as Ctrl K closes, what is typed changes or a row
//! with no place is picked. Enter goes there as it always did.

use super::*;
use crate::palette::{Action, Mode};

/// What was there before the look, to be put back.
pub struct Behind {
    /// The workspace you were in, and whether the roaming terminal was up.
    home: (usize, u64),
    roam: bool,
    /// The workspace looked at: what it had zoomed and which pane was lit.
    seen: Option<((usize, u64), Option<PaneId>, PaneId)>,
    /// The pane scrolled, and where it was (none: at its end).
    scrolled: Option<(PaneId, Option<u64>)>,
    /// The search lit in it is the look's own.
    found: bool,
}

/// Where a pick is: its workspace, its pane. None for what has no place.
fn place(action: &Action, of: impl Fn(PaneId) -> Option<usize>) -> Option<(usize, Option<PaneId>)> {
    match action {
        Action::Pane(wi, id) | Action::RanAt(wi, id, _) => Some((*wi, Some(*id))),
        Action::GoTo(wi) => Some((*wi, None)),
        Action::OutputAt(id, ..) => of(*id).map(|wi| (wi, Some(*id))),
        _ => None,
    }
}

impl App {
    /// The pick moved with the arrows: the window behind shows it.
    pub(super) fn look_behind(&mut self) {
        let Some(p) = self.palette.as_ref().filter(|p| p.mode == Mode::Find && p.step.is_none()) else { return self.look_back() };
        let Some(action) = p.matches.get(p.selected).map(|i| i.action.clone()) else { return self.look_back() };
        let to = place(&action, |id| self.workspaces.iter().position(|w| w.root.contains(id)));
        let Some((wi, id)) = to.filter(|(wi, _)| *wi < self.workspaces.len()) else { return self.look_back() };
        let mut b = match self.behind.take() {
            Some(mut b) => {
                self.unlook(&mut b);
                b
            }
            None => Behind { home: (self.current, self.ws().id), roam: self.roam_shown, seen: None, scrolled: None, found: false },
        };
        self.current = wi;
        self.roam_shown = false;
        let ws = &mut self.workspaces[wi];
        b.seen = Some(((wi, ws.id), ws.zoom, ws.focus));
        if let Some(id) = id.filter(|id| ws.root.contains(*id)) {
            if ws.zoom.is_some_and(|z| z != id) {
                ws.zoom = None;
            }
            ws.focus = id;
        }
        self.behind = Some(b);
        self.relayout();
        self.scroll_behind(&action);
    }

    /// The pane looked at, scrolled to what was found in it.
    fn scroll_behind(&mut self, action: &Action) {
        let id = match action {
            Action::RanAt(_, id, _) | Action::OutputAt(id, ..) => *id,
            _ => return,
        };
        let Some(p) = self.panes.get(&id) else { return };
        let was = (!p.term.at_bottom()).then(|| p.term.scrollbar().1);
        let mut found = false;
        match action {
            Action::RanAt(_, _, block) => {
                let Some(p) = self.panes.get_mut(&id) else { return };
                if let Some(row) = p.shell.blocks.get(*block).map(|b| b.row) {
                    p.term.scroll_to(row);
                    p.full = true;
                }
            }
            // A search of your own open stays as it is.
            Action::OutputAt(_, q, nth) if self.find.is_none() => {
                self.find_text(id, q);
                if let Some(f) = &mut self.find {
                    for _ in 0..*nth {
                        f.search.step(true);
                    }
                    found = true;
                }
            }
            _ => {}
        }
        if let Some(b) = &mut self.behind {
            b.scrolled = Some((id, was));
            b.found = found;
        }
    }

    /// Where a workspace noted by its place and its name in the session is
    /// now: the same place, if it is (one not shared yet has no name).
    fn still_at(&self, (at, id): (usize, u64)) -> Option<usize> {
        if self.workspaces.get(at).is_some_and(|w| w.id == id) {
            return Some(at);
        }
        self.workspaces.iter().position(|w| w.id == id && id != 0)
    }

    /// What the last look changed, put back, but for where you were.
    fn unlook(&mut self, b: &mut Behind) {
        if std::mem::take(&mut b.found) {
            self.close_find();
        }
        if let Some((id, at)) = b.scrolled.take() {
            if let Some(p) = self.panes.get_mut(&id) {
                match at {
                    Some(row) => p.term.scroll_to(row),
                    None => p.term.scroll_to_bottom(),
                }
                p.full = true;
            }
        }
        if let Some((ws, zoom, focus)) = b.seen.take() {
            if let Some(ws) = self.still_at(ws).map(|wi| &mut self.workspaces[wi]) {
                // One of them may have closed meanwhile.
                if ws.root.contains(focus) {
                    ws.focus = focus;
                }
                ws.zoom = zoom.filter(|z| ws.root.contains(*z));
            }
        }
    }

    /// The look over: the window as it was.
    pub(super) fn look_back(&mut self) {
        let Some(mut b) = self.behind.take() else { return };
        self.unlook(&mut b);
        if let Some(wi) = self.still_at(b.home) {
            self.current = wi;
        }
        self.roam_shown = b.roam && self.roam.is_some();
        self.relayout();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_is_somewhere_is_looked_at() {
        let of = |id: PaneId| (id == 7).then_some(2);
        assert_eq!(place(&Action::Pane(1, 4), of), Some((1, Some(4))));
        assert_eq!(place(&Action::GoTo(3), of), Some((3, None)));
        assert_eq!(place(&Action::RanAt(1, 4, 9), of), Some((1, Some(4))));
        assert_eq!(place(&Action::OutputAt(7, "x".into(), 0), of), Some((2, Some(7))));
        // In no window here, or no place at all: the window stays.
        assert_eq!(place(&Action::OutputAt(8, "x".into(), 0), of), None);
        assert_eq!(place(&Action::PopOut, of), None);
    }
}
