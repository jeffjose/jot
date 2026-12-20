//! Settings › Workspaces, its agents: the projects always open (a `[[workspace]]` with its `agents`, keep.rs),
//! a row each, with its agents, each on or off; under them the agents running on this machine,
//! each a click from being one of them; and an open workspace's own. Written to
//! config.toml as changed. The session opens what is
//! added there, by this or by hand.

use super::settings::*;
use super::*;
use crate::keep::{self, Keep};
use std::path::Path;

/// How long what runs is taken as it was last looked at.
const LOOK: Duration = Duration::from_secs(if cfg!(target_arch = "wasm32") { 10 } else { 2 });

/// How long one just started is taken to be on its way.
const STARTING: Duration = Duration::from_secs(15);

impl App {
    /// What runs, looked at again when it was a while ago.
    pub(super) fn keep_look(&self, st: &mut Settings) {
        if st.live_at.is_none_or(|t| t.elapsed() > LOOK) {
            st.live = keep::live();
            st.live_at = Some(Instant::now());
            st.started.retain(|(l, at)| at.elapsed() < STARTING && keep::running(&l.dir, &l.program, &st.live).is_none());
            st.live.extend(st.started.iter().map(|(l, _)| l.clone()));
        }
    }

    /// Workspace `i`'s agents written to config.toml: the session opens what
    /// is new in it (Server::keep).
    fn keep_save(&mut self, i: usize) {
        let Some(k) = self.config.keep_open.get(i).cloned() else { return };
        persist::save_agents(&k.folder, &k.title(), Some(&k.agents));
    }

    /// An agent on its way: said to run until it is seen to.
    fn keep_started(&mut self, dir: &Path, agent: &str) {
        if let Some(s) = &mut self.settings {
            if keep::running(dir, agent, &s.live).is_none() {
                s.started.push((keep::Live { program: keep::name_of(agent).into(), dir: dir.to_path_buf(), name: String::new(), in_jot: true }, Instant::now()));
                s.live_at = None;
            }
        }
    }

    /// The folders offered: those agents run in, then every project's.
    fn keep_folders(&self) -> Vec<String> {
        let roots: Vec<_> = self.config.projects.iter().map(|r| persist::expand(r)).collect();
        let live = self.settings.as_ref().map(|s| s.live.iter().map(|l| l.dir.clone()).collect::<Vec<_>>()).unwrap_or_default();
        let mut out: Vec<String> = Vec::new();
        for d in live.into_iter().chain(crate::palette::projects(&roots)) {
            let d = persist::shorten(&d);
            if !out.contains(&d) && !self.config.keep_open.iter().any(|k| k.folder == d) {
                out.push(d);
            }
        }
        out
    }

    /// A folder made one of them with `agent`, or given it when it is one
    /// already; the session starts it.
    pub(super) fn keep_add(&mut self, typed: &str, agent: &str) {
        let keep = Keep::new(typed, agent);
        if typed.trim().is_empty() {
            return;
        }
        if !keep.dir().is_absolute() || matches!(crate::fsprobe::meta(&keep.dir()), crate::fsprobe::Meta::Missing | crate::fsprobe::Meta::File) {
            return self.toast("Folder not found", typed.trim(), None, None);
        }
        let i = match self.config.keep_open.iter().position(|k| k.dir() == keep.dir()) {
            Some(i) if self.config.keep_open[i].agents.iter().any(|a| keep::name_of(a) == keep::name_of(agent)) => return,
            Some(i) => {
                self.config.keep_open[i].agents.push(agent.to_string());
                i
            }
            None => {
                self.config.keep_open.push(keep.clone());
                self.config.keep_open.len() - 1
            }
        };
        self.keep_save(i);
        self.keep_started(&keep.dir(), agent);
    }

    /// The folder of a workspace's agents: that of the pane it is in, on
    /// this machine.
    pub(super) fn ws_dir(&self, wi: usize) -> Option<std::path::PathBuf> {
        let id = self.workspaces.get(wi)?.focus;
        (self.machine_of(id) == 0 && self.mux.host.is_none()).then(|| self.panes.get(&id)?.pty.cwd()).flatten()
    }

    /// One closed since, started again: an agent in its folder, unless it runs there: beside what
    /// the folder has open, else in a workspace of its own. The one you are
    /// in stays in front.
    fn keep_start(&mut self, dir: &Path, agent: &str) {
        if crate::quake_mode() || keep::running(dir, agent, &keep::live()).is_some() {
            return;
        }
        let name = folder_name(dir);
        let there = self.workspaces.iter().position(|w| w.name == name).and_then(|wi| {
            let mut ids = Vec::new();
            self.workspaces[wi].root.panes(&mut ids);
            ids.into_iter().rev().find(|id| self.machine_of(*id) == 0 && self.panes.get(id).and_then(|p| p.pty.cwd()).is_some_and(|c| c == dir)).map(|id| (wi, id))
        });
        self.run_once = Some(keep::start(agent));
        match there {
            Some((wi, id)) => {
                let (was, focus) = (self.current, self.workspaces[wi].focus);
                let roaming = std::mem::take(&mut self.roamer.on);
                self.current = wi;
                self.workspaces[wi].focus = id;
                self.split_with(Dir::Across, Start { cmd: String::new(), cwd: dir.to_path_buf(), pane: None, host: None, key: None });
                self.workspaces[wi].focus = focus;
                self.current = was;
                self.roamer.on = roaming;
            }
            None => self.add_workspace(&WorkspaceSpec { name, cwd: Some(persist::shorten(dir)), ..Default::default() }),
        }
        self.run_once = None;
        self.keep_started(dir, agent);
        self.side_dirty = true;
        self.changed();
    }

    pub(super) fn keep_hit(&mut self, hit: Hit, anchor: Rect) {
        match hit {
            Hit::KeepAdd => {
                let items = self.keep_folders();
                self.open_list(Key::KeepAdd, 0, items, None, false, anchor);
            }
            // As its row in the list, which it has once one is on.
            Hit::WsAgent(wi, n) => {
                let Some(dir) = self.ws_dir(wi) else { return };
                match self.config.keep_open.iter().position(|k| k.dir() == dir) {
                    Some(i) => {
                        self.keep_hit(Hit::KeepAgent(i, n), anchor);
                        if self.config.keep_open[i].agents.is_empty() {
                            self.keep_hit(Hit::KeepRemove(i), anchor);
                        }
                    }
                    None => {
                        if let Some(p) = keep::PROGRAMS.get(n) {
                            self.keep_add(&persist::shorten(&dir), p);
                        }
                    }
                }
            }
            Hit::KeepAgent(i, n) => {
                let Some(k) = self.config.keep_open.get_mut(i) else { return };
                let Some((name, on)) = k.choices().into_iter().nth(n) else { return };
                let dir = k.dir();
                match &on {
                    Some(command) => k.agents.retain(|a| a != command),
                    None => k.agents.push(name.clone()),
                }
                self.keep_save(i);
                if on.is_none() {
                    self.keep_started(&dir, &name);
                }
            }
            Hit::KeepRemove(i) if i < self.config.keep_open.len() => {
                let k = self.config.keep_open.remove(i);
                persist::save_agents(&k.folder, &k.title(), None);
            }
            Hit::KeepOpen(i) => {
                if let Some(k) = self.config.keep_open.get(i).cloned() {
                    for a in &k.agents {
                        self.keep_start(&k.dir(), a);
                    }
                }
            }
            Hit::KeepLive(i) => {
                let live = self.settings.as_ref().and_then(|s| s.live.get(i).cloned());
                if let Some(l) = live {
                    self.keep_add(&persist::shorten(&l.dir), &l.program);
                }
            }
            _ => {}
        }
    }
}
