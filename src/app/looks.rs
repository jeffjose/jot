//! A workspace's mark and color: given once, as it is made (or as it is
//! first opened by a jot that keeps them), from its name, none the same
//! as another's while there are enough, and then kept with it. They were
//! worked out afresh from the workspaces' order, so moving a tab, or
//! closing one before it, gave the others new ones.

use super::*;
use crate::canvas::icons;

/// The color "default" stands for: the settings' accent.
const DEFAULT: &str = "default";

impl App {
    /// Each workspace without a mark or a color given one, in their order:
    /// the first given a color has the settings' accent while no other has
    /// it, as the first workspace always had.
    pub(super) fn give_looks(&mut self) {
        for wi in 0..self.workspaces.len() {
            if self.workspaces[wi].mark.is_none() {
                let home = self.workspaces[wi].home;
                let used: Vec<u32> = (0..self.workspaces.len()).filter(|&i| i != wi && self.workspaces[i].home == home).filter_map(|i| self.workspaces[i].mark).collect();
                self.workspaces[wi].mark = Some(super::projects::give_mark(&self.workspaces[wi].name, &used));
            }
            if self.workspaces[wi].tint.is_none() && self.workspaces[wi].accent.is_none() {
                let tints: Vec<&str> = self.workspaces.iter().filter_map(|w| w.tint.as_deref()).collect();
                let tint = if tints.contains(&DEFAULT) {
                    let mut used: Vec<u32> = vec![self.accent];
                    used.extend(self.workspaces.iter().filter_map(|w| w.accent.as_deref().or(w.tint.as_deref()).filter(|t| *t != DEFAULT)).map(crate::theme::accent));
                    crate::theme::give_tint(&self.workspaces[wi].name, &used).to_string()
                } else {
                    DEFAULT.to_string()
                };
                self.workspaces[wi].tint = Some(tint);
            }
        }
    }

    /// Workspace `wi`'s mark.
    pub(super) fn ws_mark(&self, wi: usize) -> Option<char> {
        self.workspaces.get(wi).and_then(|w| w.mark).map(|m| icons::WORKSPACE[m as usize % icons::WORKSPACE.len()])
    }

    /// The marks of a machine's workspaces as the bar shows them: each of
    /// this window's its own; one only its session holds, its spec's, else
    /// from its name.
    pub(super) fn set_marks(&self, set: &[(super::foot::FootDot, String, u32)]) -> Vec<char> {
        let names: Vec<&str> = set.iter().map(|(_, n, _)| n.as_str()).collect();
        let by_name = super::projects::workspace_marks(&names);
        set.iter()
            .enumerate()
            .map(|(i, (d, ..))| {
                let kept = match d {
                    super::foot::FootDot::Here(wi) => self.ws_mark(*wi),
                    super::foot::FootDot::There(k, j) => self.listed_spec(*k, *j).and_then(|s| s.mark).map(|m| icons::WORKSPACE[m as usize % icons::WORKSPACE.len()]),
                };
                // Quake's own, built in.
                if self.is_quake_dot(d) {
                    return icons::QUAKE;
                }
                kept.unwrap_or(by_name[i])
            })
            .collect()
    }

    /// The color a tint names.
    pub(super) fn tint_color(&self, tint: &str) -> u32 {
        if tint == DEFAULT {
            self.accent
        } else {
            crate::theme::accent(tint)
        }
    }

    /// Workspace spec `j` of those machine `k`'s session holds.
    fn listed_spec(&self, k: usize, j: usize) -> Option<WorkspaceSpec> {
        self.machines.get(k)?.listing.get(j).and_then(|l| toml::from_str::<WorkspaceSpec>(&l.spec).ok())
    }
}
