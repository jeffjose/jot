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

    /// Settings › Machines' rows: this computer, then each machine
    /// config.toml names, with whether it is connected, why not, and what
    /// it holds.
    pub(super) fn machine_rows(&self) -> Vec<MachineRow> {
        let terms = self.side_terminals();
        let counts = |k: usize| -> String {
            let t = terms.iter().filter(|t| t.k == k).count();
            let mut w = self.workspaces.iter().filter(|ws| {
                let mut ids = Vec::new();
                ws.root.panes(&mut ids);
                ids.iter().any(|id| crate::mux::split_id(*id).0 == k)
            }).count();
            w += self.machines.get(k).map_or(0, |m| m.listing.len());
            let plural = |n: usize, one: &str| if n == 1 { format!("1 {one}") } else { format!("{n} {one}s") };
            format!("{} · {}", plural(w, "workspace"), plural(t, "terminal"))
        };
        let mut rows = vec![MachineRow { host: String::new(), name: self.machine_name(0), state: "This computer".into(), why: None, counts: counts(0), k: Some(0), downloads: self.config.downloads.clone() }];
        for spec in &self.config.machine {
            let k = self.machines.iter().position(|m| m.host.as_deref() == Some(spec.host.as_str()));
            let m = k.and_then(|k| self.machines.get(k));
            let (state, why) = match m {
                Some(m) if m.client.connected() => ("Connected".to_string(), None),
                Some(m) if m.why.is_some() => ("Can't connect".to_string(), m.why.clone()),
                Some(_) => ("Connecting…".to_string(), None),
                None => ("Not connected".to_string(), None),
            };
            rows.push(MachineRow { host: spec.host.clone(), name: spec.shown().to_string(), state, why, counts: k.map(counts).unwrap_or_default(), k, downloads: spec.downloads().to_string() });
        }
        rows
    }
}

/// A row of Settings › Machines.
pub(super) struct MachineRow {
    /// As ssh knows it; empty for this computer.
    pub host: String,
    pub name: String,
    pub state: String,
    /// Why it could not be connected to.
    pub why: Option<String>,
    pub counts: String,
    /// Its place among the window's machines, once it has one.
    pub k: Option<usize>,
    pub downloads: String,
}

/// The hosts ~/.ssh/config names (no patterns), for Add a machine.
pub(super) fn ssh_hosts() -> Vec<String> {
    let text = std::fs::read_to_string(pty::home().join(".ssh/config")).unwrap_or_default();
    ssh_hosts_in(&text)
}

fn ssh_hosts_in(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in text.lines() {
        let l = line.trim();
        let Some(rest) = l.strip_prefix("Host ").or_else(|| l.strip_prefix("host ")).or_else(|| l.strip_prefix("Host\t")) else { continue };
        for h in rest.split_whitespace() {
            if !h.contains(['*', '?', '!']) && !out.iter().any(|o| o == h) {
                out.push(h.to_string());
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn ssh_config_hosts_without_patterns() {
        let text = "Host *\n  ServerAliveInterval 30\nHost skyfall sky\n  User jj\nhost devbox\nHost *.corp !bad gpu-01\nMatch host x\n";
        assert_eq!(super::ssh_hosts_in(text), vec!["skyfall", "sky", "devbox", "gpu-01"]);
    }
}

impl App {
    /// config.toml in your editor, in a pane to the right: at machine
    /// `host`'s [[machine]] block when there is one.
    pub(super) fn open_config_at(&mut self, host: Option<&str>) {
        let path = persist::config_path();
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        let lines: Vec<&str> = text.lines().collect();
        let line = host.and_then(|h| {
            let want = format!("host = \"{}\"", h);
            let at = lines.iter().position(|l| l.trim() == want)?;
            Some(lines[..at].iter().rposition(|l| l.trim() == "[[machine]]").unwrap_or(at) + 1)
        });
        let editor = std::env::var("VISUAL").or_else(|_| std::env::var("EDITOR")).ok().filter(|e| !e.is_empty()).unwrap_or_else(|| "vi".into());
        let at = line.map(|n| format!(" +{n}")).unwrap_or_default();
        let quoted = format!("'{}'", path.display().to_string().replace('\'', "'\\''"));
        let cwd = path.parent().map(|p| p.to_path_buf()).unwrap_or_else(pty::home);
        self.split_with(Dir::Across, Start { cmd: format!("{editor}{at} {quoted}"), cwd, pane: None, host: None, key: None });
    }

    /// Where files sent to machine `k` are saved (0: this computer).
    pub(super) fn downloads_of(&self, k: usize) -> String {
        if k == 0 {
            return self.config.downloads.clone();
        }
        self.spec_of(k).map(|s| s.downloads().to_string()).unwrap_or_else(|| "~/Downloads".into())
    }
}

impl App {
    /// A click on Settings › Machines, or a key that does what one does.
    pub(super) fn machine_hit(&mut self, hit: settings::Hit) {
        use crate::field::TextField;
        use settings::Hit;
        match hit {
            Hit::MachineEdit(i) => {
                let rows = self.machine_rows();
                let Some(row) = rows.get(i) else { return };
                let spec = self.config.machine.iter().find(|s| s.host == row.host).cloned();
                let edit = settings::MachineEdit {
                    was: row.host.clone(),
                    name: TextField::new(&spec.as_ref().map(|s| s.shown().to_string()).unwrap_or_else(|| row.name.clone())),
                    host: TextField::new(&row.host),
                    downloads: TextField::new(&row.downloads),
                    focus: 0,
                    start: spec.as_ref().is_none_or(|s| s.on_start()),
                };
                if let Some(s) = &mut self.settings {
                    s.medit = Some(edit);
                    s.madd = None;
                    s.scroll = 0;
                }
            }
            Hit::MachineReconnect(k) => {
                if let Some(m) = self.machines.get(k) {
                    m.client.try_again();
                }
            }
            Hit::MachineConfig => {
                self.close_settings();
                self.open_config_at(None);
            }
            Hit::MachineAddField => {
                if let Some(s) = &mut self.settings {
                    if s.madd.is_none() {
                        s.madd = Some(TextField::default());
                    }
                }
            }
            Hit::MachineSuggest(i) => {
                let free: Vec<String> = ssh_hosts().into_iter().filter(|h| !self.config.machine.iter().any(|s| s.host == *h)).collect();
                if let Some(h) = free.get(i).cloned() {
                    self.add_machine(&h);
                }
            }
            Hit::MachineAdd => {
                let typed = self.settings.as_mut().and_then(|s| s.madd.take()).map(|f| f.string()).unwrap_or_default();
                let host = typed.trim();
                if !host.is_empty() {
                    self.add_machine(host);
                }
            }
            Hit::EditField(f) => {
                if let Some(e) = self.settings.as_mut().and_then(|s| s.medit.as_mut()) {
                    // This computer's name and host are not jot's to change.
                    e.focus = if e.was.is_empty() && f != 3 { e.focus } else { f };
                }
            }
            Hit::EditStart(start) => {
                if let Some(e) = self.settings.as_mut().and_then(|s| s.medit.as_mut()) {
                    e.start = start;
                }
            }
            Hit::EditRemove => {
                let Some(e) = self.settings.as_mut().and_then(|s| s.medit.take()) else { return };
                if let Some(k) = self.machines.iter().position(|m| m.host.as_deref() == Some(e.was.as_str())) {
                    self.machines[k].added = false;
                }
                self.forget_machine(&e.was);
            }
            Hit::EditConfig => {
                let was = self.settings.as_ref().and_then(|s| s.medit.as_ref()).map(|e| e.was.clone()).unwrap_or_default();
                self.close_settings();
                self.open_config_at(Some(&was).filter(|h| !h.is_empty()).map(String::as_str));
            }
            Hit::EditCancel => {
                if let Some(s) = &mut self.settings {
                    s.medit = None;
                }
            }
            Hit::EditSave => {
                let Some(e) = self.settings.as_mut().and_then(|s| s.medit.take()) else { return };
                let downloads = e.downloads.string().trim().to_string();
                if e.was.is_empty() {
                    let d = if downloads.is_empty() { "~/Downloads".to_string() } else { downloads };
                    persist::set_config_value("downloads", &format!("\"{}\"", d.replace('\\', "\\\\").replace('"', "\\\"")));
                    self.config.downloads = d;
                } else {
                    let host = e.host.string().trim().to_string();
                    let host = if host.is_empty() { e.was.clone() } else { host };
                    let name = e.name.string().trim().to_string();
                    let spec = MachineSpec {
                        name: (!name.is_empty() && name != host).then_some(name),
                        downloads: (!downloads.is_empty() && downloads != "~/Downloads").then_some(downloads),
                        connect: (!e.start).then(|| "use".to_string()),
                        host: host.clone(),
                    };
                    self.save_machine_spec(&e.was, spec);
                    // Another host: the old one let go, the new one connected.
                    if host != e.was {
                        if let Some(k) = self.machines.iter().position(|m| m.host.as_deref() == Some(e.was.as_str())) {
                            self.machines[k].added = false;
                        }
                        let k = self.machine(&host);
                        self.machines[k].added = true;
                    } else if e.start {
                        let k = self.machine(&host);
                        self.machines[k].added = true;
                    }
                }
            }
            _ => {}
        }
        self.full = true;
        self.side_dirty = true;
        self.redraw();
    }

    /// The keys, while a machine's field or the Add field has them. True
    /// when they were taken.
    pub(super) fn machine_key(&mut self, code: winit::keyboard::KeyCode, text: Option<&str>) -> bool {
        use winit::keyboard::KeyCode;
        let editing = self.settings.as_ref().and_then(|s| s.medit.as_ref()).is_some();
        let adding = self.settings.as_ref().is_some_and(|s| s.madd.is_some());
        if !editing && !adding {
            return false;
        }
        match code {
            KeyCode::Enter | KeyCode::NumpadEnter => {
                self.machine_hit(if editing { settings::Hit::EditSave } else { settings::Hit::MachineAdd });
                return true;
            }
            KeyCode::Escape => {
                if let Some(s) = &mut self.settings {
                    if editing {
                        s.medit = None;
                    } else {
                        s.madd = None;
                    }
                }
                self.full = true;
                self.redraw();
                return true;
            }
            KeyCode::Tab if editing => {
                if let Some(e) = self.settings.as_mut().and_then(|s| s.medit.as_mut()) {
                    e.focus = if e.was.is_empty() { 3 } else { e.focus % 3 + 1 };
                }
                self.full = true;
                self.redraw();
                return true;
            }
            _ => {}
        }
        let pasted = if self.mods.control_key() && code == KeyCode::KeyV { self.clip_get(false) } else { None };
        let mods = self.mods;
        if let Some(s) = &mut self.settings {
            let field = match (&mut s.medit, &mut s.madd) {
                (Some(e), _) => match e.focus {
                    1 => Some(&mut e.name),
                    2 => Some(&mut e.host),
                    3 => Some(&mut e.downloads),
                    _ => None,
                },
                (None, Some(f)) => Some(f),
                _ => None,
            };
            let Some(field) = field else { return editing };
            field.key(code, mods, text, &mut || pasted.clone(), &mut |_| {});
        }
        self.full = true;
        self.redraw();
        true
    }
}
