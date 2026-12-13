//! Whose a note or a to-do is: a pane's, or nobody's, which is global (the
//! "Side panels" boards). There is one list of each; a pane's Tools shows
//! those of its pane, jot's own panel (panel.rs) all of them. A pane here is
//! its terminal, so one shown again after its pane closed has its to-dos
//! still; once the terminal has ended, what was its is global.
//!
//! The lists are files in the state folder every window and browser tab
//! reads: read again when another has written one.

use super::*;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::time::SystemTime;

/// What it belongs to: a terminal, by its machine (empty for this one) and
/// its name in that machine's session; none, and it is global.
#[derive(Clone, Default, PartialEq, Debug, Serialize, Deserialize)]
pub struct Of {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub host: String,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub pane: u64,
    /// Which run of this machine's session named it so (App::era): after a
    /// reboot the names begin again.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub era: u64,
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

fn mtime(path: &std::path::Path) -> Option<SystemTime> {
    std::fs::metadata(path).ok().and_then(|m| m.modified().ok())
}

/// A list kept in a file every window shares.
pub struct Kept<T> {
    pub v: T,
    name: &'static str,
    seen: Option<SystemTime>,
}

impl<T: Default + Serialize + DeserializeOwned> Kept<T> {
    pub fn load(name: &'static str) -> Kept<T> {
        let mut k = Kept { v: T::default(), name, seen: None };
        k.fresh();
        k
    }

    fn path(&self) -> std::path::PathBuf {
        crate::persist::state_dir().join(self.name)
    }

    /// Read again if another window has written it: true when it has.
    pub fn fresh(&mut self) -> bool {
        let at = mtime(&self.path());
        self.take(at)
    }

    fn take(&mut self, at: Option<SystemTime>) -> bool {
        if at.is_none() || at == self.seen {
            return false;
        }
        let path = crate::persist::now(&self.path());
        let Some(text) = std::fs::read_to_string(&path).ok() else { return false };
        self.seen = at;
        // One that does not read is put by, not written over with nothing.
        let Ok(v) = toml::from_str(&text) else {
            let _ = std::fs::write(self.path().with_extension("toml.unread"), text);
            return false;
        };
        self.v = v;
        true
    }

    /// Changed, on what the file has now, and written.
    pub fn edit(&mut self, f: impl FnOnce(&mut T)) {
        let at = mtime(&crate::persist::now(&self.path()));
        self.take(at);
        f(&mut self.v);
        let Ok(text) = toml::to_string(&self.v) else { return };
        let _ = std::fs::create_dir_all(crate::persist::state_dir());
        let tmp = self.path().with_extension(format!("{}.new", std::process::id()));
        if std::fs::write(&tmp, text).is_ok() && std::fs::rename(&tmp, self.path()).is_ok() {
            self.seen = mtime(&self.path());
        }
    }
}

/// Entries whose terminals were brought back under other names after a
/// reboot (`moved`: old, new), given those; not ones of this run already.
pub(super) fn follow<'a>(all: impl Iterator<Item = &'a mut Of>, moved: &[(u64, u64)], era: u64) {
    for of in all.filter(|o| o.host.is_empty() && o.pane != 0 && o.era != era) {
        if let Some((_, new)) = moved.iter().find(|(old, _)| *old == of.pane) {
            (of.pane, of.era) = (*new, era);
        }
    }
}

impl App {
    /// This run of the session: when the one before it was put by, as this
    /// one began.
    fn era_now() -> u64 {
        mtime(&crate::persist::last_session_path()).and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs())
    }

    /// What is written in view `id` belongs to: its pane, or, in jot's own
    /// panel, nobody.
    pub(in crate::app) fn of_view(&self, id: PaneId) -> Of {
        if id == PANEL || id == 0 {
            return Of::default();
        }
        let (k, sid) = crate::mux::split_id(id);
        let host = self.machines.get(k).and_then(|m| m.host.clone()).unwrap_or_default();
        Of { host, pane: sid, era: if k == 0 { self.era } else { 0 } }
    }

    /// The terminal it belongs to, as a window names it (its base id),
    /// while it runs; none: global.
    pub(in crate::app) fn owner(&self, of: &Of) -> Option<PaneId> {
        if of.pane == 0 {
            return None;
        }
        let k = self.machines.iter().position(|m| m.host.as_deref().unwrap_or("") == of.host)?;
        if k == 0 && of.era != 0 && of.era != self.era {
            return None;
        }
        let id = crate::mux::app_id(k, of.pane);
        let m = &self.machines[k];
        let runs = !self.views(id).is_empty() || !m.client.connected() || m.listing.iter().any(|l| l.panes.contains(&of.pane));
        runs.then_some(id)
    }

    /// Its name, and its workspace's, for a head over what is its.
    pub(in crate::app) fn owner_named(&self, id: PaneId) -> (char, String, String) {
        // (None: on a machine not reached.)
        self.owner_names.get(&id).cloned().unwrap_or_else(|| (icons::TERMINAL, self.machine_name(crate::mux::split_id(id).0), String::new()))
    }

    /// Gone to: its pane, or, shown in none, brought back beside you.
    pub(in crate::app) fn go_owner(&mut self, id: PaneId) {
        match self.views(id).into_iter().next() {
            Some(v) => self.go_pane(v),
            None => {
                let (k, sid) = crate::mux::split_id(id);
                self.take_terminal(k, sid, crate::app::terminals::Place::Beside);
            }
        }
    }

    /// Once a second: what other windows have written taken up, the panes
    /// brought back after a reboot followed, the to-dos started looked at.
    pub(in crate::app) fn shared_lists_tick(&mut self) {
        if self.lists_at.elapsed() < std::time::Duration::from_secs(1) {
            return;
        }
        self.lists_at = std::time::Instant::now();
        self.era = Self::era_now();
        if !self.brought_back.is_empty() {
            let (moved, era) = (std::mem::take(&mut self.brought_back), self.era);
            self.todos.edit(|s| follow(s.todos.iter_mut().flat_map(|t| std::iter::once(&mut t.of).chain(t.run.as_mut())), &moved, era));
            self.pane_notes.edit(|s| follow(s.notes.iter_mut().map(|n| &mut n.of), &moved, era));
        }
        let mut new = self.todos.fresh() | self.pane_notes.fresh() | self.clips_fresh();
        // How those started are getting on, said in their rows.
        let runs = self.todo_runs_said();
        if runs != self.todo_said {
            self.todo_said = runs;
            new = true;
        }
        if new && !self.tools_rects.is_empty() {
            self.tools_dirty = true;
            self.redraw();
        }
        self.panel_fresh();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pane_s_own_follow_it_through_a_reboot() {
        let of = |pane, era| Of { host: String::new(), pane, era };
        // 3 came back as 5, 5 as 2; each once, whatever the order.
        let mut all = vec![of(3, 10), of(5, 10), of(0, 0), of(5, 20), Of { host: "m".into(), pane: 3, era: 0 }];
        follow(all.iter_mut(), &[(3, 5), (5, 2)], 20);
        assert_eq!(all, vec![of(5, 20), of(2, 20), of(0, 0), of(5, 20), Of { host: "m".into(), pane: 3, era: 0 }]);
        // Told again by another window: they are of this run, left be.
        follow(all.iter_mut(), &[(5, 9)], 20);
        assert_eq!(all[0], of(5, 20));
    }

    #[test]
    fn a_global_one_says_nothing_of_a_pane() {
        #[derive(Serialize, Deserialize, Default, Debug, PartialEq)]
        struct One {
            text: String,
            #[serde(flatten)]
            of: Of,
        }
        let t = toml::to_string(&One { text: "x".into(), of: Of::default() }).unwrap();
        assert_eq!(t, "text = \"x\"\n");
        // A note as it was kept before this: its pane read.
        let one: One = toml::from_str("text = \"y\"\npane = 7\n").unwrap();
        assert_eq!(one.of, Of { pane: 7, ..Of::default() });
    }
}
