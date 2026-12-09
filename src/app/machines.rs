//! The other machines jot connects to, as config.toml's [[machine]] blocks
//! say them ("jot: send to, and machines" canvas, boards 5 to 7): added
//! from the machine chip, Ctrl P's Connect to machine…, /connect, or
//! Settings › Machines; each its host (as ssh knows it), the name jot shows,
//! where files sent to it are saved, and whether it is connected when jot
//! starts or when first used. Written in place, the rest of the file kept.

use super::*;
use crate::persist::MachineSpec;

impl App {
    /// A machine added: kept in config.toml, if it was not already.
    pub(super) fn remember_machine(&mut self, host: &str) {
        if !self.config.machine.iter().any(|s| s.host == host) {
            self.config.machine.push(MachineSpec::new(host));
            persist::save_machines(&self.config.machine);
        }
    }

    /// A machine taken out: no longer in config.toml.
    pub(super) fn forget_machine(&mut self, host: &str) {
        let before = self.config.machine.len();
        self.config.machine.retain(|s| s.host != host);
        if self.config.machine.len() != before {
            persist::save_machines(&self.config.machine);
        }
    }

    /// What config.toml says of machine `k`, if it says anything.
    pub(super) fn spec_of(&self, k: usize) -> Option<&MachineSpec> {
        let host = self.machines.get(k)?.host.as_deref()?;
        self.config.machine.iter().find(|s| s.host == host)
    }

    /// A machine's settings changed (Settings › Machines › Edit…): written,
    /// and the window shown with them.
    pub(super) fn save_machine_spec(&mut self, was_host: &str, spec: MachineSpec) {
        match self.config.machine.iter_mut().find(|s| s.host == was_host) {
            Some(s) => *s = spec,
            None => self.config.machine.push(spec),
        }
        persist::save_machines(&self.config.machine);
        self.full = true;
        self.side_dirty = true;
        self.redraw();
    }

    /// Where files sent to machine `k` are saved (0: this computer).
    pub(super) fn downloads_of(&self, k: usize) -> String {
        if k == 0 {
            return self.config.downloads.clone();
        }
        self.spec_of(k).map(|s| s.downloads().to_string()).unwrap_or_else(|| "~/Downloads".into())
    }
}
