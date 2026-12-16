//! The other machines jot connects to, as config.toml's [[machine]] blocks
//! say them ("jot: send to, and machines" canvas, boards 5 to 7): added
//! from the machine chip, Ctrl P's Connect to machine…, /connect, or
//! Settings › Machines; each its host (as ssh knows it), the name jot shows,
//! where files sent to it are saved, and whether it is connected when jot
//! starts or when first used. Written in place, the rest of the file kept.

use super::*;
use crate::persist::MachineSpec;

/// The icons Settings › Machines › Icon offers first, by Solar's names:
/// what a machine is likely to be. More… has the rest of Solar's bold set.
pub(super) const COMMON_ICONS: [&str; 10] = ["server", "monitor", "laptop", "cpu", "cloud", "home", "database", "global", "box", "rocket"];

/// A row of the popover of every icon (Settings › Machines › Icon ›
/// More…): a group's name, or up to ICONS_A_ROW icons (by place in
/// crate::solar_set::ICONS).
pub(super) enum IconRow {
    Head(&'static str),
    Cells(Vec<usize>),
}

pub(super) const ICONS_A_ROW: usize = 10;

/// The popover's rows: Solar's icons by its groups (those in none last),
/// those whose name or group has what is typed.
pub(super) fn icon_rows(typed: &str) -> Vec<IconRow> {
    use crate::solar_set::{GROUPS, ICONS};
    let q = typed.trim().to_lowercase();
    let mut out = Vec::new();
    for g in (0..GROUPS.len()).map(|g| g as u8).chain([255]) {
        let group = GROUPS.get(g as usize).copied().unwrap_or("Other");
        let in_group = q.is_empty() || group.to_lowercase().contains(&q);
        let own: Vec<usize> = (0..ICONS.len()).filter(|&i| ICONS[i].2 == g && (in_group || ICONS[i].0.contains(&q))).collect();
        if own.is_empty() {
            continue;
        }
        out.push(IconRow::Head(group));
        out.extend(own.chunks(ICONS_A_ROW).map(|c| IconRow::Cells(c.to_vec())));
    }
    out
}

/// One of Solar's bold set by its name ("cloud"), as jot's icon font has
/// it (crate::solar_set).
pub(crate) fn solar_icon(name: &str) -> Option<char> {
    use std::collections::HashMap;
    use std::sync::OnceLock;
    static BY_NAME: OnceLock<HashMap<&'static str, char>> = OnceLock::new();
    let name = name.trim();
    BY_NAME.get_or_init(|| crate::solar_set::ICONS.iter().map(|(n, c, _)| (*n, *c)).collect()).get(name.strip_suffix("-bold").unwrap_or(name)).copied()
}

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
            format!("{}, {}", plural(w, "workspace"), plural(t, "terminal"))
        };
        let mut rows = vec![MachineRow { host: String::new(), name: self.machine_name(0), state: "This computer".into(), why: None, counts: counts(0), k: Some(0), downloads: self.config.downloads.clone(), drop_folder: self.config.drop_folder.clone(), color: 0, mark: crate::canvas::icons::MONITOR }];
        for spec in &self.config.machine {
            let k = self.machines.iter().position(|m| m.host.as_deref() == Some(spec.host.as_str()));
            let m = k.and_then(|k| self.machines.get(k));
            let (state, why) = match m {
                Some(m) if m.client.connected() => ("Connected".to_string(), None),
                Some(m) if m.why.is_some() => ("Can't connect".to_string(), m.why.clone()),
                Some(_) => ("Connecting…".to_string(), None),
                None => ("Not connected".to_string(), None),
            };
            rows.push(MachineRow { host: spec.host.clone(), name: spec.shown().to_string(), state, why, counts: k.map(counts).unwrap_or_default(), k, downloads: spec.downloads().to_string(), drop_folder: spec.drop_folder().to_string(), color: self.host_color(&spec.host), mark: self.host_mark(&spec.host) });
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
    pub drop_folder: String,
    /// Its badge's color, as panes show it (the one being picked, while it
    /// is open).
    pub color: u32,
    /// Its badge's mark, as panes show it.
    pub mark: char,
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
        self.open_in_editor(&path, line);
    }

    /// A file of jot's in your editor, in a pane to the right, at `line`.
    pub(super) fn open_in_editor(&mut self, path: &std::path::Path, line: Option<usize>) {
        let editor = std::env::var("VISUAL").or_else(|_| std::env::var("EDITOR")).ok().filter(|e| !e.is_empty()).unwrap_or_else(|| "vi".into());
        let at = line.map(|n| format!(" +{n}")).unwrap_or_default();
        let quoted = format!("'{}'", path.display().to_string().replace('\'', "'\\''"));
        let cwd = path.parent().map(|p| p.to_path_buf()).unwrap_or_else(pty::home);
        self.split_with(Dir::Across, Start { cmd: format!("{editor}{at} {quoted}"), cwd, pane: None, host: None, key: None });
    }

    /// Machine `k`'s mark and color where it is listed (the machine panel,
    /// the sidebar): another one's own icon in its own color; this one's,
    /// the monitor, with no color (None: the list's own ink).
    pub(super) fn machine_mark(&self, k: usize) -> (char, Option<u32>) {
        match self.machines.get(k).filter(|_| k > 0).and_then(|m| m.host.as_deref()) {
            Some(host) => (self.host_mark(host), Some(self.host_color(host))),
            None => (crate::canvas::icons::MONITOR, None),
        }
    }

    /// The spec config.toml has for `host` (by host or by the name shown),
    /// and that host bare of its user; the one being edited in Settings ›
    /// Machines, when it is that one.
    fn host_spec(&self, host: &str) -> (Option<&MachineSpec>, Option<&settings::MachineEdit>) {
        let bare = host.rsplit('@').next().unwrap_or(host);
        let spec = self.config.machine.iter().find(|s| s.host == host || s.host == bare || s.shown() == bare);
        let edit = self.settings.as_ref().and_then(|s| s.medit.as_ref()).filter(|e| !e.was.is_empty() && (e.was == host || e.was == bare));
        (spec, edit)
    }

    /// A machine's badge color, by its host as ssh is given it: the one
    /// Settings › Machines gives it, else one picked by its name, the same
    /// every day (theme::machine_tint). Only theme::MACHINE_COLORS: one
    /// written otherwise (red, amber) is drawn as Auto, the file left alone.
    pub(super) fn host_color(&self, host: &str) -> u32 {
        let bare = host.rsplit('@').next().unwrap_or(host);
        let (spec, edit) = self.host_spec(host);
        // Being picked in Settings › Machines: shown at once, everywhere.
        let given = match edit {
            Some(e) => e.color.clone(),
            None => spec.and_then(|s| s.color.clone()),
        };
        match given.filter(|c| crate::theme::MACHINE_COLORS.iter().any(|m| m.eq_ignore_ascii_case(c.trim()))) {
            Some(c) => crate::theme::accent(&c),
            None => crate::theme::machine_tint(bare),
        }
    }

    /// A machine's mark, by its host: the icon Settings › Machines gives it
    /// (any of Solar's bold set), else Solar's server.
    pub(super) fn host_mark(&self, host: &str) -> char {
        let (spec, edit) = self.host_spec(host);
        let given = match edit {
            Some(e) => e.icon.clone(),
            None => spec.and_then(|s| s.icon.clone()),
        };
        given.and_then(|n| solar_icon(&n)).unwrap_or(crate::canvas::icons::PROJECT[2])
    }

    /// Machine `k` as a badge, where it names what is shown (the title
    /// bar's chip, the quake bar): its pane headers' badge, its mark on a
    /// deep shade of its color and its name on the color; this machine's
    /// the same in gray with the monitor. Where it ends.
    pub(super) fn draw_machine_badge(&mut self, k: usize, x: i32, mid: i32, clip: Rect) -> i32 {
        let c = self.cur_theme.chrome();
        let name = self.machine_name(k);
        let (white, black) = (0xFFFFFF, 0x000000);
        let (mark, look) = match self.machines.get(k).filter(|_| k > 0).and_then(|m| m.host.clone()) {
            Some(host) => {
                let tint = self.host_color(&host);
                let ink = if crate::theme::luma(tint) > 0.45 { mix(tint, black, 215) } else { mix(tint, white, 230) };
                (self.host_mark(&host), (tint, mix(tint, black, 97), mix(tint, white, 140), ink))
            }
            None => (crate::canvas::icons::MONITOR, (mix(c.side, c.text, 40), mix(c.side, c.text, 22), c.text, c.text)),
        };
        let (fill, deep, mark_ink, ink) = look;
        let uh = self.fonts.ui.height;
        let (h, r, ih, blk) = (uh - self.px(1.0), self.px(4.0), self.px(12.0), self.px(18.0));
        let (p6, p7) = (self.px(6.0), self.px(7.0));
        let w = blk + p6 + self.fonts.ui.width(&name) + p7;
        let all = Rect { x, y: mid - h / 2, w, h };
        self.canvas.round_fill(all, r, fill, 255);
        let block = Rect { x, y: all.y, w: blk, h };
        self.canvas.round_fill(block, r, deep, 255);
        self.canvas.fill(Rect { x: block.x + blk - r, w: r, ..block }, deep);
        self.canvas.icon_in(mark, Rect { x: x + (blk - ih) / 2, y: mid - ih / 2, w: ih, h: ih }, ih, mark_ink);
        self.canvas.text(&mut self.fonts.ui, &name, (x + blk + p6) as f32, mid - uh / 2, ink, clip);
        x + w
    }

    /// Machine `k`'s settings: Settings › Machines, its row opened.
    pub(super) fn machine_settings(&mut self, k: usize) {
        self.open_settings();
        if let Some(s) = &mut self.settings {
            s.section = settings::MACHINES;
        }
        let host = self.machines.get(k).and_then(|m| m.host.clone()).unwrap_or_default();
        if let Some(i) = self.machine_rows().iter().position(|r| !r.host.is_empty() && r.host == host) {
            self.machine_hit(settings::Hit::MachineEdit(i));
        }
        self.full = true;
        self.redraw();
    }

    /// How wide machine `k`'s badge is.
    pub(super) fn machine_badge_w(&mut self, k: usize) -> i32 {
        self.px(18.0) + self.px(6.0) + { let n = self.machine_name(k); self.fonts.ui.width(&n) } + self.px(7.0)
    }

    /// Where files sent to machine `k` are saved (0: this computer).
    pub(super) fn downloads_of(&self, k: usize) -> String {
        if k == 0 {
            return self.config.downloads.clone();
        }
        self.spec_of(k).map(|s| s.downloads().to_string()).unwrap_or_else(|| "~/Downloads".into())
    }

    /// Where a file dropped on a pane of machine `k` is put there (a folder
    /// of jot's own, not the Downloads folder: Settings › Machines).
    pub(super) fn drop_folder_of(&self, k: usize) -> String {
        if k == 0 {
            return self.config.drop_folder.clone();
        }
        self.spec_of(k).map(|s| s.drop_folder().to_string()).unwrap_or_else(|| persist::DROP_FOLDER.into())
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
                // Open already: clicked again, closed, as it was (an accordion).
                if !row.host.is_empty() && self.settings.as_ref().and_then(|s| s.medit.as_ref()).is_some_and(|e| e.was == row.host) {
                    if let Some(s) = &mut self.settings {
                        s.medit = None;
                    }
                    for p in self.panes.values_mut() {
                        p.full = true;
                    }
                    self.full = true;
                    self.redraw();
                    return;
                }
                let spec = self.config.machine.iter().find(|s| s.host == row.host).cloned();
                let edit = settings::MachineEdit {
                    was: row.host.clone(),
                    name: TextField::new(&spec.as_ref().map(|s| s.shown().to_string()).unwrap_or_else(|| row.name.clone())),
                    host: TextField::new(&row.host),
                    downloads: TextField::new(&row.downloads),
                    drop_folder: TextField::new(&row.drop_folder),
                    // (One outside the eight kept as written, drawn as
                    // Auto: saving the rest does not change it.)
                    color: spec.as_ref().and_then(|s| s.color.clone()),
                    icon: spec.as_ref().and_then(|s| s.icon.clone()).filter(|n| solar_icon(n).is_some()),
                    icons: None,
                    icons_at: 0,
                    focus: if row.host.is_empty() { 3 } else { 1 },
                    start: spec.as_ref().is_none_or(|s| s.on_start()),
                };
                if let Some(s) = &mut self.settings {
                    s.medit = Some(edit);
                    s.madd = None;
                }
            }
            Hit::MachineReconnect(k) => {
                if let Some(m) = self.machines.get(k) {
                    m.client.try_again();
                }
            }
            Hit::MachineTest(i) => {
                let Some(host) = self.machine_rows().get(i).map(|r| r.host.clone()).filter(|h| !h.is_empty()) else { return };
                let running = self.machine_tests.lock().ok().is_some_and(|t| t.get(&host).is_some_and(|s| s.iter().any(|s| s.ok.is_none())));
                if !running {
                    let (tests, wake) = (self.machine_tests.clone(), self.proxy.clone());
                    std::thread::spawn(move || test_machine(host, tests, wake));
                }
            }
            Hit::MachineFix(i) => {
                let Some(host) = self.machine_rows().get(i).map(|r| r.host.clone()) else { return };
                let fix = self.machine_tests.lock().ok().and_then(|t| t.get(&host).and_then(|s| s.iter().find_map(|s| s.fix.clone())));
                if let Some(Fix::Run(_, cmd)) = fix {
                    // Its answer is yours: in a pane beside, typed there.
                    if let Ok(mut t) = self.machine_tests.lock() {
                        t.remove(&host);
                    }
                    self.close_settings();
                    let cwd = pty::home();
                    self.split_with(Dir::Across, Start { cmd: String::new(), cwd, pane: None, host: None, key: None });
                    if let Some(p) = self.focused().and_then(|id| self.panes.get_mut(&id)) {
                        p.pty.write(format!("{cmd}\r").as_bytes());
                    }
                }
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
                    e.focus = if e.was.is_empty() && f < 3 { e.focus } else { f };
                }
            }
            Hit::MachineColor(i) => {
                // (usize::MAX: Auto.)
                if let Some(e) = self.settings.as_mut().and_then(|s| s.medit.as_mut()) {
                    e.color = crate::theme::MACHINE_COLORS.get(i).map(|n| n.to_string());
                }
                // Its badge in every pane's header, in the color picked now.
                for p in self.panes.values_mut() {
                    p.full = true;
                }
            }
            Hit::MachineIcon(i) => {
                // One of the first ten, or of the popover: Solar's set past them.
                let name = match COMMON_ICONS.get(i) {
                    Some(n) => Some(n.to_string()),
                    None => crate::solar_set::ICONS.get(i - COMMON_ICONS.len()).map(|(n, ..)| n.to_string()),
                };
                if let Some(e) = self.settings.as_mut().and_then(|s| s.medit.as_mut()) {
                    // The server is what none says.
                    e.icon = name.filter(|n| n != "server");
                    e.icons = None;
                }
                for p in self.panes.values_mut() {
                    p.full = true;
                }
            }
            Hit::MachineIcons => {
                if let Some(e) = self.settings.as_mut().and_then(|s| s.medit.as_mut()) {
                    e.icons = if e.icons.is_some() { None } else { Some(TextField::default()) };
                    e.icons_at = 0;
                }
            }
            Hit::EditStart(start) => {
                if let Some(e) = self.settings.as_mut().and_then(|s| s.medit.as_mut()) {
                    e.start = start;
                }
            }
            Hit::EditCancel => {
                if let Some(s) = &mut self.settings {
                    s.medit = None;
                }
            }
            Hit::EditSave => {
                let Some(e) = self.settings.as_mut().and_then(|s| s.medit.take()) else { return };
                let downloads = e.downloads.string().trim().to_string();
                let drop_folder = e.drop_folder.string().trim().to_string();
                if e.was.is_empty() {
                    let d = if downloads.is_empty() { "~/Downloads".to_string() } else { downloads };
                    persist::set_config_value("downloads", &format!("\"{}\"", d.replace('\\', "\\\\").replace('"', "\\\"")));
                    self.config.downloads = d;
                    let d = if drop_folder.is_empty() { persist::DROP_FOLDER.to_string() } else { drop_folder };
                    persist::set_config_value("drop-folder", &format!("\"{}\"", d.replace('\\', "\\\\").replace('"', "\\\"")));
                    self.config.drop_folder = d;
                } else {
                    let host = e.host.string().trim().to_string();
                    let host = if host.is_empty() { e.was.clone() } else { host };
                    let name = e.name.string().trim().to_string();
                    let spec = MachineSpec {
                        name: (!name.is_empty() && name != host).then_some(name),
                        downloads: (!downloads.is_empty() && downloads != "~/Downloads").then_some(downloads),
                        drop_folder: (!drop_folder.is_empty() && drop_folder != persist::DROP_FOLDER).then_some(drop_folder),
                        color: e.color.clone(),
                        icon: e.icon.clone(),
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
        // (A badge's color picked, kept or put back: every header again.)
        for p in self.panes.values_mut() {
            p.full = true;
        }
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
        // The popover of every icon open: the keys are its. Enter picks
        // the first found, Escape closes it, the rest type.
        let typed = self.settings.as_ref().and_then(|s| s.medit.as_ref()).and_then(|e| e.icons.as_ref()).map(|f| f.string());
        if let Some(typed) = typed {
            match code {
                KeyCode::Escape => {
                    if let Some(e) = self.settings.as_mut().and_then(|s| s.medit.as_mut()) {
                        e.icons = None;
                    }
                }
                KeyCode::Enter | KeyCode::NumpadEnter => {
                    let first = icon_rows(&typed).into_iter().find_map(|r| match r {
                        IconRow::Cells(c) => c.first().copied(),
                        IconRow::Head(_) => None,
                    });
                    if let Some(i) = first {
                        self.machine_hit(settings::Hit::MachineIcon(COMMON_ICONS.len() + i));
                    }
                }
                _ => {
                    self.settings_field(code, text, |s| s.medit.as_mut().and_then(|e| e.icons.as_mut()));
                    if let Some(e) = self.settings.as_mut().and_then(|s| s.medit.as_mut()) {
                        e.icons_at = 0;
                    }
                }
            }
            self.full = true;
            self.redraw();
            return true;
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
                    e.focus = if e.was.is_empty() { if e.focus == 3 { 4 } else { 3 } } else { e.focus % 4 + 1 };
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
                    4 => Some(&mut e.drop_folder),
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

/// What can be done about a machine that cannot be reached: a command
/// run in a pane beside, for you to answer (ssh's own question about a
/// host key, a password for ssh-copy-id).
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Fix {
    Run(&'static str, String),
}

/// One step of a machine's test: its name, how it went (None: not yet),
/// what it found or why it failed, and what to do about it.
#[derive(Clone, Debug)]
pub(super) struct Step {
    pub name: &'static str,
    pub ok: Option<bool>,
    pub said: String,
    pub fix: Option<Fix>,
}

/// The tests run from Settings › Machines, by host, as they go.
pub(super) type Tests = Arc<std::sync::Mutex<HashMap<String, Vec<Step>>>>;

/// What ssh said when it failed, in words, with what to do: the first
/// line the gist, the rest how to fix it. `host` as typed, `name` the
/// machine ssh goes to (its HostName).
pub(super) fn explain(said: &str, host: &str, name: &str, port: u16) -> (String, Option<Fix>) {
    let s = said.to_lowercase();
    let first = said.lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with("@@@") && !l.starts_with("Warning: Permanently")).unwrap_or("").to_string();
    if s.contains("remote host identification has changed") || s.contains("has changed and you have requested strict checking") {
        // ssh says which key it was sent, which it has, and how to take
        // the old one out: all of it shown, the choice yours.
        let lines: Vec<&str> = said.lines().map(str::trim).collect();
        let now = lines.iter().position(|l| l.starts_with("The fingerprint for the")).and_then(|i| lines.get(i + 1)).map(|f| f.trim_end_matches('.').to_string());
        let kind = lines.iter().find_map(|l| l.strip_prefix("The fingerprint for the ").and_then(|r| r.split_whitespace().next())).unwrap_or("its");
        let offending = lines.iter().find_map(|l| l.strip_prefix("Offending ")).map(|r| r.to_string());
        // The command ssh gives (its known_hosts file and the name as it
        // keeps it, [name]:port for another port), else made so.
        let remove = lines.iter().find(|l| l.starts_with("ssh-keygen ") && l.contains(" -R ")).map(|l| l.to_string()).unwrap_or_else(|| {
            let kept = if port == 22 { name.to_string() } else { format!("[{name}]:{port}") };
            format!("ssh-keygen -R '{kept}'")
        });
        let mut why = format!("{name}'s host key has changed since you trusted it.\nIf {name} was reinstalled or its ssh keys made again, this is expected: replace the old key. If not, someone may be in the way: do not connect.");
        if let Some(fp) = &now {
            why += &format!("\nIt sends {kind} key {fp}: on {name}, ssh-keygen -lf /etc/ssh/ssh_host_{}_key.pub should say the same.", kind.to_lowercase());
        }
        if let Some(o) = offending {
            why += &format!("\nThe old one: {o}.");
        }
        return (why, Some(Fix::Run("Replace the old key in a pane", format!("{remove} && ssh {host} true"))));
    }
    if s.contains("host key verification failed") || s.contains("no ed25519 host key is known") || s.contains("host key is known") {
        return (format!("{name}'s host key is not trusted yet.\nssh asks once whether to trust it, and jot cannot answer: connect once with ssh {host}, check the key and say yes."), Some(Fix::Run("Check the key in a pane", format!("ssh {host} true"))));
    }
    if s.contains("could not resolve hostname") || s.contains("name or service not known") || s.contains("temporary failure in name resolution") {
        return (format!("This computer does not know the name {name}.\nNot in DNS or /etc/hosts: use its IP address, or give it a HostName in ~/.ssh/config."), None);
    }
    if s.contains("permission denied") || s.contains("too many authentication failures") {
        return (format!("{host} turned down the keys offered.\njot logs in with keys only, it cannot type a password: put your key there with ssh-copy-id {host}, or add it to ssh-agent."), Some(Fix::Run("Copy your key there", format!("ssh-copy-id {host}"))));
    }
    if s.contains("connection refused") {
        return (format!("{name} answers, but nothing listens for ssh.\nIs sshd running on it, and on the port ~/.ssh/config says?"), None);
    }
    if s.contains("timed out") || s.contains("timeout") {
        return (format!("No answer from {name}.\nIt may be off or asleep, on another network, or behind a firewall."), None);
    }
    if s.contains("no route to host") || s.contains("network is unreachable") {
        return (format!("{name} cannot be reached from this network.\nIs this computer on the same network, or the VPN up?"), None);
    }
    if s.contains("jot: command not found") || s.contains("jot: not found") || s.contains("exec: jot") || s.contains("no such file or directory") && s.contains("jot") {
        return (format!("jot is not installed on {host}.\nInstall it there (on its PATH, ~/.local/bin, mise or ~/.cargo/bin)."), None);
    }
    if s.contains("another version of jot") {
        return (format!("{host} runs another version of jot.\nUpdate jot there (or here), so both are the same."), None);
    }
    (if first.is_empty() { "ssh failed, and said nothing".to_string() } else { first }, None)
}

/// What ~/.ssh/config makes of `host`: the machine's name, its port.
pub(super) fn ssh_target(host: &str) -> (String, u16) {
    let out = std::process::Command::new("ssh").args(["-G", host]).stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null()).output();
    let text = out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    let get = |k: &str| text.lines().find_map(|l| l.strip_prefix(k).map(|v| v.trim().to_string()));
    let bare = host.rsplit('@').next().unwrap_or(host).to_string();
    (get("hostname ").unwrap_or(bare), get("port ").and_then(|p| p.parse().ok()).unwrap_or(22))
}

/// A machine tested step by step, each kept in `tests` as it ends:
/// its name found, its ssh port answering, logged in, jot there.
pub(super) fn test_machine(host: String, tests: Tests, wake: winit::event_loop::EventLoopProxy<()>) {
    use std::net::{TcpStream, ToSocketAddrs};
    let set = |steps: &Vec<Step>| {
        if let Ok(mut t) = tests.lock() {
            t.insert(host.clone(), steps.clone());
        }
        let _ = wake.send_event(());
    };
    let names = ["Name", "Port", "Login", "jot"];
    let mut steps: Vec<Step> = names.iter().map(|n| Step { name: n, ok: None, said: String::new(), fix: None }).collect();
    set(&steps);
    let fail = |steps: &mut Vec<Step>, i: usize, said: String, fix: Option<Fix>| {
        steps[i] = Step { name: names[i], ok: Some(false), said, fix };
        steps.truncate(i + 1);
    };
    // Its name: as ssh's config has it, then as this computer finds it.
    let (name, port) = ssh_target(&host);
    let addrs: Vec<std::net::SocketAddr> = (name.as_str(), port).to_socket_addrs().map(|a| a.collect()).unwrap_or_default();
    let Some(addr) = addrs.iter().find(|a| a.is_ipv4()).or(addrs.first()).copied() else {
        let (why, fix) = explain("could not resolve hostname", &host, &name, port);
        fail(&mut steps, 0, why, fix);
        return set(&steps);
    };
    let via = if name != host.rsplit('@').next().unwrap_or(&host) { format!("{name} · ") } else { String::new() };
    steps[0] = Step { name: names[0], ok: Some(true), said: format!("{via}{}", addr.ip()), fix: None };
    set(&steps);
    // Its port.
    match TcpStream::connect_timeout(&addr, Duration::from_secs(5)) {
        Ok(_) => steps[1] = Step { name: names[1], ok: Some(true), said: format!("{port} answers"), fix: None },
        Err(e) => {
            let (why, fix) = explain(&e.to_string(), &host, &name, port);
            fail(&mut steps, 1, why, fix);
            return set(&steps);
        }
    }
    set(&steps);
    // Logged in, as jot does it: keys only, no questions.
    let ssh = |remote: &str| {
        std::process::Command::new("ssh")
            .args(["-T", "-o", "BatchMode=yes", "-o", "ConnectTimeout=10", &host, remote])
            .stdin(std::process::Stdio::null())
            .output()
    };
    match ssh("true") {
        Ok(o) if o.status.success() => steps[2] = Step { name: names[2], ok: Some(true), said: "with your keys".into(), fix: None },
        Ok(o) => {
            let (why, fix) = explain(&String::from_utf8_lossy(&o.stderr), &host, &name, port);
            fail(&mut steps, 2, why, fix);
            return set(&steps);
        }
        Err(e) => {
            fail(&mut steps, 2, format!("ssh could not be run: {e}"), None);
            return set(&steps);
        }
    }
    set(&steps);
    // jot there, where jot looks for it.
    let remote = "exec env PATH=\"$HOME/.local/bin:$HOME/.local/share/mise/shims:$HOME/.cargo/bin:$PATH\" sh -c 'command -v jot >/dev/null || { echo \"jot: command not found\" >&2; exit 127; }; jot --version'";
    match ssh(remote) {
        Ok(o) if o.status.success() => {
            let there = String::from_utf8_lossy(&o.stdout).trim().to_string();
            let here = crate::version();
            let said = if there == here { format!("{there}, as here") } else { format!("{there} (here: {here})") };
            steps[3] = Step { name: names[3], ok: Some(true), said, fix: None };
        }
        Ok(o) => {
            let (why, fix) = explain(&String::from_utf8_lossy(&o.stderr), &host, &name, port);
            fail(&mut steps, 3, why, fix);
        }
        Err(e) => fail(&mut steps, 3, e.to_string(), None),
    }
    set(&steps);
}

#[cfg(test)]
mod explain_tests {
    use super::*;

    #[test]
    fn what_ssh_says_is_said_in_words() {
        let (why, fix) = explain("Host key verification failed.\r\n", "skyfall", "skyfall.x", 22);
        assert!(why.starts_with("skyfall.x's host key is not trusted yet"));
        assert_eq!(fix, Some(Fix::Run("Check the key in a pane", "ssh skyfall true".into())));
        // A key changed: the fingerprint sent, the old one, and ssh's own
        // command to take it out, before the question asked again.
        let changed = "@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@\n@    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!     @\n@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@\nIT IS POSSIBLE THAT SOMEONE IS DOING SOMETHING NASTY!\nSomeone could be eavesdropping on you right now (man-in-the-middle attack)!\nIt is also possible that a host key has just been changed.\nThe fingerprint for the ED25519 key sent by the remote host is\nSHA256:HikhDAfHzOF+cjQoP8cV+OMvW+iKCdlS3+J+MZs+mk8.\nPlease contact your system administrator.\nAdd correct host key in /home/u/.ssh/known_hosts to get rid of this message.\nOffending ED25519 key in /home/u/.ssh/known_hosts:25\n  remove with:\n  ssh-keygen -f \"/home/u/.ssh/known_hosts\" -R \"skyfall.x\"\nHost key for skyfall.x has changed and you have requested strict checking.\nHost key verification failed.\n";
        let (why, fix) = explain(changed, "skyfall", "skyfall.x", 22);
        assert!(why.starts_with("skyfall.x's host key has changed"), "{why}");
        assert!(why.contains("ED25519 key SHA256:HikhDAfHzOF+cjQoP8cV+OMvW+iKCdlS3+J+MZs+mk8:"), "{why}");
        assert!(why.contains("ssh_host_ed25519_key.pub"), "{why}");
        assert!(why.contains("The old one: ED25519 key in /home/u/.ssh/known_hosts:25."), "{why}");
        assert_eq!(fix, Some(Fix::Run("Replace the old key in a pane", "ssh-keygen -f \"/home/u/.ssh/known_hosts\" -R \"skyfall.x\" && ssh skyfall true".into())));
        // Without ssh's command: made, as known_hosts keeps another port.
        let (_, fix) = explain("WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!", "box", "box.lan", 2222);
        assert_eq!(fix, Some(Fix::Run("Replace the old key in a pane", "ssh-keygen -R '[box.lan]:2222' && ssh box true".into())));
        let (why, fix) = explain("jj@skyfall: Permission denied (publickey).", "skyfall", "skyfall", 22);
        assert!(why.contains("turned down the keys"));
        assert_eq!(fix, Some(Fix::Run("Copy your key there", "ssh-copy-id skyfall".into())));
        assert!(explain("ssh: Could not resolve hostname nope: Name or service not known", "nope", "nope", 22).0.contains("does not know the name"));
        assert!(explain("ssh: connect to host 10.0.0.9 port 22: Connection timed out", "x", "10.0.0.9", 22).0.starts_with("No answer"));
        assert!(explain("Connection refused (os error 111)", "x", "x", 22).0.contains("nothing listens"));
        assert!(explain("sh: 1: exec: jot: not found", "x", "x", 22).0.contains("not installed"));
        assert_eq!(explain("something odd\nmore", "x", "x", 22).0, "something odd");
    }
}

/// Why a machine can't be reached, in two words, for its row in the
/// machine chip's panel: from what explain() made of ssh's words.
pub(super) fn short_why(why: &str) -> &'static str {
    let s = why.to_lowercase();
    if s.contains("has changed since") {
        "key changed"
    } else if s.contains("not trusted yet") {
        "key not trusted"
    } else if s.contains("does not know the name") {
        "name not known"
    } else if s.contains("turned down the keys") {
        "keys refused"
    } else if s.contains("nothing listens") {
        "no ssh there"
    } else if s.starts_with("no answer") {
        "no answer"
    } else if s.contains("cannot be reached from this network") {
        "no route"
    } else if s.contains("jot is not installed") {
        "jot missing"
    } else if s.contains("another version of jot") {
        "other jot"
    } else {
        "can't connect"
    }
}

#[cfg(test)]
mod short_tests {
    use super::*;

    #[test]
    fn each_reason_in_two_words() {
        let cases = [
            ("Host key verification failed.", "key not trusted"),
            ("WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!", "key changed"),
            ("ssh: Could not resolve hostname x: Name or service not known", "name not known"),
            ("x: Permission denied (publickey).", "keys refused"),
            ("Connection refused", "no ssh there"),
            ("Connection timed out", "no answer"),
            ("No route to host", "no route"),
            ("exec: jot: not found", "jot missing"),
            ("x runs another version of jot", "other jot"),
            ("something odd", "can't connect"),
        ];
        for (said, short) in cases {
            assert_eq!(short_why(&explain(said, "x", "x", 22).0), short, "{said}");
        }
    }
}

/// Where `host` goes, as ~/.ssh/config makes it: the machine's name, its
/// port, and the user, when one is set.
pub(super) fn ssh_where(host: &str) -> (String, u16, Option<String>) {
    let out = std::process::Command::new("ssh").args(["-G", host]).stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null()).output();
    let text = out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    let get = |k: &str| text.lines().find_map(|l| l.strip_prefix(k).map(|v| v.trim().to_string()));
    let me = std::env::var("USER").unwrap_or_default();
    let user = get("user ").filter(|u| *u != me);
    (get("hostname ").unwrap_or_else(|| host.to_string()), get("port ").and_then(|p| p.parse().ok()).unwrap_or(22), user)
}

impl App {
    /// Row `i`'s machine in config.toml, in your editor.
    pub(super) fn machine_config(&mut self, i: usize) {
        let host = self.machine_rows().get(i).map(|r| r.host.clone()).unwrap_or_default();
        self.close_settings();
        self.open_config_at(Some(host.as_str()).filter(|h| !h.is_empty()));
    }

    /// Row `i`'s machine taken out.
    pub(super) fn machine_remove(&mut self, i: usize) {
        let Some(host) = self.machine_rows().get(i).map(|r| r.host.clone()).filter(|h| !h.is_empty()) else { return };
        if let Some(k) = self.machines.iter().position(|m| m.host.as_deref() == Some(host.as_str())) {
            self.machines[k].added = false;
        }
        self.forget_machine(&host);
        if let Some(s) = &mut self.settings {
            s.medit = None;
        }
        self.side_dirty = true;
    }
}

/// Why a machine cannot be reached, as its row in Settings has it; in full
/// under the pointer. From what explain() made of ssh's words.
pub(super) fn reason(why: &str) -> &'static str {
    match short_why(why) {
        "key changed" => "Host key changed",
        "key not trusted" => "Host key not trusted",
        "name not known" => "Unknown host",
        "keys refused" => "Permission denied",
        "no ssh there" => "Connection refused",
        "no answer" => "Connection timed out",
        "no route" => "Network unreachable",
        "jot missing" => "jot not installed",
        "other jot" => "Different version of jot",
        _ => "Cannot connect",
    }
}
