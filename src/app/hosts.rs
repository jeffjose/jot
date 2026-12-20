//! The machine chip's panel ("jot: host switcher" canvas, H2 and H4): two
//! columns, the machines at the left, each with a dot for how it is
//! (green up, amber connecting or trying again, red can't, grey when
//! used) and at its row's right what it holds, or why not in two words;
//! at the right the one under the pointer or the arrows. Up (M3 on the
//! "jot: not built yet" canvas): its workspaces two to a row, a click goes
//! straight to one; its terminals in no window, told as a number until
//! clicked; New terminal. Down: why, its test's steps as they go, and the fix when it is
//! yours to make (a changed key's in red). Trying again: when, Try now,
//! Stop trying. Lost with its panes open: its workspaces greyed, as they
//! were. Add a machine in place: a field, ~/.ssh/config's hosts with
//! where they go, tested before it is added. Past eight machines a field
//! to find one, and those connected when used folded.

use super::*;
use crate::canvas::{icons, mix, on};
use crate::field::{Outcome, TextField};
use crate::palette::Action;
use super::foot::FootDot;
use super::machines::Fix;

/// How many machines before the list gets a field to find one.
const MANY: usize = 8;

#[derive(Clone, Debug, PartialEq)]
pub(super) enum HostHit {
    Machine(usize),
    Do(Action),
    Workspace(FootDot),
    Fix(String),
    Test(String),
    TryNow(usize),
    StopTrying(usize),
    /// Add a machine: opened; a host picked (tested); added; given up.
    AddOpen,
    AddPick(String),
    Add(String),
    AddCancel,
    /// Those connected when used, shown.
    Unfold,
    /// The terminals in no window, shown or folded.
    Loose,
    /// One config.toml names that connects when used: reached now.
    Use(String),
    Settings,
    Panel,
}

/// Adding a machine, in the panel: what is typed, ~/.ssh/config's hosts
/// with where each goes (user@name:port), the one picked.
pub(super) struct Adding {
    pub field: TextField,
    pub known: Vec<(String, String)>,
    pub picked: Option<String>,
}

pub(super) struct HostPanel {
    /// The chip it hangs from.
    pub anchor: Rect,
    /// The machine shown at the right: the one under the pointer last.
    pub lit: usize,
    /// It was picked while it could not be reached: gone to once it is.
    pub go: bool,
    pub hits: Vec<(Rect, HostHit)>,
    /// Machines tested since it opened (a down one is, once lit).
    pub tested: Vec<String>,
    /// The right column's buttons and rows, in order, and the one the
    /// arrows are on (→ goes in, ← back).
    pub right: Vec<HostHit>,
    pub col: Option<usize>,
    pub adding: Option<Adding>,
    /// Past eight machines: what is typed to find one; those connected
    /// when used shown.
    pub find: TextField,
    pub unfolded: bool,
    /// The terminals in no window listed (folded: how many).
    pub loose: bool,
    /// How many of `right` are its workspaces, two to a row.
    pub grid: usize,
}

/// Terminals of one name told once: each name, how many have it, and the
/// first of them.
fn twins(labels: &[String]) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = Vec::new();
    for (i, l) in labels.iter().enumerate() {
        match out.iter_mut().find(|(first, _)| labels[*first] == *l) {
            Some((_, n)) => *n += 1,
            None => out.push((i, 1)),
        }
    }
    out
}

/// Where an arrow goes in the right column: `grid` workspaces two to a row,
/// then a row each. None: back to the machines.
fn step(i: usize, n: usize, grid: usize, code: KeyCode) -> Option<usize> {
    let n = n.max(1);
    match code {
        KeyCode::ArrowRight => Some(if i < grid && i % 2 == 0 && i + 1 < grid { i + 1 } else { i }),
        KeyCode::ArrowLeft => (i < grid && i % 2 == 1).then(|| i - 1),
        KeyCode::ArrowDown if i + 2 < grid => Some(i + 2),
        // (From the last row to what is under it, from either side.)
        KeyCode::ArrowDown if i < grid => Some(if grid < n { grid } else { 0 }),
        KeyCode::ArrowDown => Some((i + 1) % n),
        KeyCode::ArrowUp if i < 2 && grid > 0 => Some(n - 1),
        KeyCode::ArrowUp if i < grid => Some(i - 2),
        KeyCode::ArrowUp => Some((i + n - 1) % n),
        _ => Some(i),
    }
}

/// How a machine is, for its dot.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Health {
    Up,
    Connecting,
    /// Not reached, and jot keeps trying (amber).
    Retrying,
    /// Not reached, and jot has stopped (red).
    Down,
    /// Connected when first used, and not yet.
    Idle,
}

impl Health {
    fn color(self) -> u32 {
        match self {
            Health::Up => 0x3DBB7E,
            Health::Connecting | Health::Retrying => 0xF0B43C,
            Health::Down => 0xE5484D,
            Health::Idle => 0x6B7078,
        }
    }

    /// Its place in the list: reached, then those that need you, then the rest.
    fn rank(self) -> u8 {
        match self {
            Health::Up => 0,
            Health::Down => 1,
            Health::Retrying => 2,
            Health::Connecting => 3,
            Health::Idle => 4,
        }
    }
}

/// "in 20s", "now".
fn when(at: Option<std::time::Instant>) -> String {
    match at.map(|a| a.saturating_duration_since(std::time::Instant::now()).as_secs()) {
        Some(0) | None => "now".into(),
        Some(s) => format!("in {s}s"),
    }
}

impl App {
    pub(super) fn health(&self, k: usize) -> Health {
        if k == 0 {
            return Health::Up;
        }
        let Some(m) = self.machines.get(k) else { return Health::Idle };
        let trying = m.client.trying();
        if m.client.connected() {
            Health::Up
        } else if m.why.is_some() {
            if trying {
                Health::Retrying
            } else {
                Health::Down
            }
        } else if self.spec_of(k).is_some_and(|s| !s.on_start()) && !self.has_panes_on(k) && !trying {
            Health::Idle
        } else {
            Health::Connecting
        }
    }

    fn has_panes_on(&self, k: usize) -> bool {
        self.panes.keys().any(|id| crate::mux::split_id(*id).0 == k)
    }

    /// Whether any machine the chip lists cannot be reached.
    pub(super) fn any_down(&self) -> bool {
        self.foot_machines().into_iter().any(|k| matches!(self.health(k), Health::Down | Health::Retrying))
    }


    /// The machines in the panel's order: this computer, then reached, then
    /// those failing, then the rest; then those config.toml names that
    /// connect when used and are not reached yet (by host). Past eight, as
    /// found, and those connecting when used folded unless shown: how many.
    fn host_list(&self) -> (Vec<usize>, Vec<String>, usize) {
        let mut all = self.foot_machines();
        all.sort_by_key(|&k| (k != 0, self.health(k).rank(), k));
        let made: Vec<String> = self.machines.iter().filter_map(|m| m.host.clone()).collect();
        let mut later: Vec<String> = self.config.machine.iter().map(|s| s.host.clone()).filter(|h| !made.contains(h)).collect();
        let Some(p) = &self.hosts else { return (all, later, 0) };
        if all.len() + later.len() <= MANY {
            return (all, later, 0);
        }
        let q = p.find.string().to_lowercase();
        let q = q.trim();
        if !q.is_empty() {
            let contains_ci = |hay: &str, needle: &str| {
                if hay.is_ascii() && needle.is_ascii() {
                    let nb = needle.as_bytes();
                    hay.as_bytes().windows(nb.len()).any(|w| w.eq_ignore_ascii_case(nb))
                } else {
                    hay.to_lowercase().contains(needle)
                }
            };
            all.retain(|&k| contains_ci(&self.machine_name(k), q));
            later.retain(|h| contains_ci(h, q));
            return (all, later, 0);
        }
        if p.unfolded {
            return (all, later, 0);
        }
        let idle = all.iter().filter(|&&k| self.health(k) == Health::Idle).count() + later.len();
        all.retain(|&k| self.health(k) != Health::Idle);
        (all, Vec::new(), idle)
    }
    /// Past eight machines (those connecting when used too).
    fn many(&self) -> bool {
        let made: Vec<&str> = self.machines.iter().filter_map(|m| m.host.as_deref()).collect();
        self.foot_machines().len() + self.config.machine.iter().filter(|s| !made.contains(&s.host.as_str())).count() > MANY
    }

    /// How many workspaces machine `k` holds.
    fn workspaces_on(&self, k: usize) -> usize {
        self.machine_set(k).len()
    }

    /// The panel opened from the chip at `anchor` (or shut, when open).
    pub(super) fn toggle_hosts(&mut self, anchor: Rect) {
        if self.hosts.take().is_none() {
            self.menu = None;
            let lit = self.foot_machine();
            self.hosts = Some(HostPanel { anchor, lit, go: false, hits: Vec::new(), tested: Vec::new(), right: Vec::new(), col: None, adding: None, find: TextField::default(), unfolded: false, loose: false, grid: 0 });
            self.host_lit(lit);
        }
        self.full = true;
        self.redraw();
    }

    pub(super) fn close_hosts(&mut self) {
        if self.hosts.take().is_some() {
            self.full = true;
            self.redraw();
        }
    }

    /// The machine picked while it could not be reached, reached now, and
    /// its workspaces here: gone to.
    pub(super) fn hosts_go(&mut self) {
        let Some(k) = self.hosts.as_ref().filter(|p| p.go).map(|p| p.lit) else { return };
        if self.machines.get(k).is_some_and(|m| m.client.connected()) && !self.machine_set(k).is_empty() {
            self.close_hosts();
            self.show_machine(k);
        }
    }

    /// Machine `k` shown at the right: one not reached tested, once.
    fn host_lit(&mut self, k: usize) {
        let failing = matches!(self.health(k), Health::Down | Health::Retrying);
        let host = self.machines.get(k).and_then(|m| m.host.clone());
        let Some(p) = &mut self.hosts else { return };
        p.lit = k;
        p.go = false;
        p.adding = None;
        p.col = None;
        if let (true, Some(host)) = (failing, host) {
            if !p.tested.contains(&host) {
                p.tested.push(host.clone());
                self.start_test(host);
            }
        }
    }

    pub(super) fn start_test(&mut self, host: String) {
        let running = self.machine_tests.lock().ok().is_some_and(|t| t.get(&host).is_some_and(|s| s.iter().any(|s| s.ok.is_none())));
        if !running {
            let (tests, wake) = (self.machine_tests.clone(), self.proxy.clone());
            std::thread::spawn(move || super::machines::test_machine(host, tests, wake));
        }
    }

    /// Add a machine opened in the panel: ~/.ssh/config's hosts not added
    /// yet, each with where it goes.
    fn open_adding(&mut self) {
        let added: Vec<String> = self.machines.iter().filter_map(|m| m.host.clone()).collect();
        let known: Vec<(String, String)> = super::machines::ssh_hosts()
            .into_iter()
            .filter(|h| !added.contains(h))
            .take(12)
            .map(|h| {
                let (name, port, user) = super::machines::ssh_where(&h);
                let at = format!("{}{name}{}", user.map(|u| format!("{u}@")).unwrap_or_default(), if port == 22 { String::new() } else { format!(":{port}") });
                (h, at)
            })
            .collect();
        if let Some(p) = &mut self.hosts {
            p.adding = Some(Adding { field: TextField::default(), known, picked: None });
            p.col = None;
        }
    }

    /// The hosts Add a machine offers for what is typed.
    fn add_matches(a: &Adding) -> Vec<(String, String)> {
        let q = a.field.string().to_lowercase();
        let contains_ci = |hay: &str, needle: &str| {
            if hay.is_ascii() && needle.is_ascii() {
                let nb = needle.as_bytes();
                hay.as_bytes().windows(nb.len()).any(|w| w.eq_ignore_ascii_case(nb))
            } else {
                hay.to_lowercase().contains(needle)
            }
        };
        a.known.iter().filter(|(h, at)| q.is_empty() || contains_ci(h, &q) || contains_ci(at, &q)).cloned().collect()
    }

    /// A key while it is open: all keys are its.
    pub(super) fn hosts_key(&mut self, event: &winit::event::KeyEvent, event_loop: &ActiveEventLoop) {
        let PhysicalKey::Code(code) = event.physical_key else { return };
        let mods = self.mods;
        // Adding: the field has the keys, but for the arrows, Enter and Esc.
        if self.hosts.as_ref().is_some_and(|p| p.adding.is_some()) {
            match code {
                KeyCode::Escape => self.host_do(HostHit::AddCancel, event_loop),
                KeyCode::ArrowUp | KeyCode::ArrowDown => {
                    if let Some(a) = self.hosts.as_mut().and_then(|p| p.adding.as_mut()) {
                        let m = Self::add_matches(a);
                        if !m.is_empty() {
                            let at = a.picked.as_ref().and_then(|p| m.iter().position(|(h, _)| h == p));
                            let n = m.len();
                            let to = match (at, code) {
                                (None, KeyCode::ArrowUp) => n - 1,
                                (None, _) => 0,
                                (Some(i), KeyCode::ArrowUp) => (i + n - 1) % n,
                                (Some(i), _) => (i + 1) % n,
                            };
                            let h = m[to].0.clone();
                            self.host_do(HostHit::AddPick(h), event_loop);
                        }
                    }
                }
                KeyCode::Enter | KeyCode::NumpadEnter => {
                    let pick = self.hosts.as_ref().and_then(|p| p.adding.as_ref()).and_then(|a| a.picked.clone().or_else(|| Some(a.field.string().trim().to_string()).filter(|s| !s.is_empty())));
                    let tested = pick.as_ref().is_some_and(|h| self.machine_tests.lock().ok().is_some_and(|t| t.contains_key(h)));
                    match pick {
                        // Tested: added. Not yet: tested first.
                        Some(h) if tested => self.host_do(HostHit::Add(h), event_loop),
                        Some(h) => self.host_do(HostHit::AddPick(h), event_loop),
                        None => {}
                    }
                }
                _ => {
                    let pasted = if mods.control_key() && code == KeyCode::KeyV { self.clip_get(false) } else { None };
                    if let Some(a) = self.hosts.as_mut().and_then(|p| p.adding.as_mut()) {
                        if a.field.key(code, mods, event.text.as_deref(), &mut || pasted.clone(), &mut |_| {}) == Outcome::Changed {
                            a.picked = None;
                        }
                    }
                    self.full = true;
                    self.redraw();
                }
            }
            return;
        }
        let (list, _, _) = self.host_list();
        let Some((lit, col, n_right)) = self.hosts.as_ref().map(|p| (p.lit, p.col, p.right.len())) else { return };
        let at = list.iter().position(|&k| k == lit).unwrap_or(0);
        match code {
            KeyCode::Escape => self.close_hosts(),
            KeyCode::ArrowRight if n_right > 0 && col.is_none() => {
                if let Some(p) = &mut self.hosts {
                    p.col = Some(0);
                }
            }
            KeyCode::ArrowLeft | KeyCode::ArrowRight => {
                if let Some(p) = &mut self.hosts {
                    p.col = p.col.and_then(|i| step(i, n_right, p.grid, code));
                }
            }
            KeyCode::ArrowUp | KeyCode::ArrowDown => match col {
                Some(i) => {
                    if let Some(p) = &mut self.hosts {
                        p.col = step(i, n_right, p.grid, code);
                    }
                }
                None if !list.is_empty() => {
                    let n = list.len();
                    let to = if code == KeyCode::ArrowUp { (at + n - 1) % n } else { (at + 1) % n };
                    self.host_lit(list[to]);
                }
                None => {}
            },
            KeyCode::Enter | KeyCode::NumpadEnter => {
                let hit = match col {
                    Some(i) => self.hosts.as_ref().and_then(|p| p.right.get(i).cloned()),
                    None => Some(HostHit::Machine(lit)),
                };
                if let Some(h) = hit {
                    return self.host_do(h, event_loop);
                }
            }
            // Past eight machines, typing finds one.
            _ if self.many() && col.is_none() => {
                let pasted = if mods.control_key() && code == KeyCode::KeyV { self.clip_get(false) } else { None };
                let changed = self.hosts.as_mut().is_some_and(|p| p.find.key(code, mods, event.text.as_deref(), &mut || pasted.clone(), &mut |_| {}) == Outcome::Changed);
                if changed {
                    let (list, _, _) = self.host_list();
                    if let Some(&k) = list.first() {
                        self.host_lit(k);
                    }
                }
            }
            _ => {}
        }
        self.full = true;
        self.redraw();
    }

    fn host_do(&mut self, hit: HostHit, event_loop: &ActiveEventLoop) {
        match hit {
            HostHit::Machine(k) => {
                // Up: its workspaces in the bar. Else tried at once, lit
                // meanwhile with its test at the right, and gone to then.
                if self.health(k) == Health::Up {
                    self.close_hosts();
                    self.show_machine(k);
                } else {
                    if let Some(m) = self.machines.get(k) {
                        m.client.try_now();
                    }
                    self.host_lit(k);
                    if let Some(p) = &mut self.hosts {
                        p.go = true;
                    }
                }
            }
            HostHit::Workspace(d) => {
                self.close_hosts();
                self.go_dot(d);
            }
            HostHit::Do(a) => {
                self.close_hosts();
                self.run(a, event_loop);
            }
            HostHit::Fix(cmd) => {
                if let Some(host) = self.hosts.as_ref().and_then(|p| self.machines.get(p.lit)).and_then(|m| m.host.clone()) {
                    if let Ok(mut t) = self.machine_tests.lock() {
                        t.remove(&host);
                    }
                }
                self.close_hosts();
                self.split_with(Dir::Across, Start { cmd: String::new(), cwd: pty::home(), pane: None, host: None, key: None });
                if let Some(p) = self.focused().and_then(|id| self.panes.get_mut(&id)) {
                    p.pty.write(format!("{cmd}\r").as_bytes());
                }
            }
            HostHit::Test(host) => self.start_test(host),
            HostHit::TryNow(k) => {
                if let Some(m) = self.machines.get_mut(k) {
                    m.client.try_now();
                }
            }
            HostHit::StopTrying(k) => {
                if let Some(m) = self.machines.get(k) {
                    m.client.give_up();
                }
            }
            HostHit::AddOpen => self.open_adding(),
            HostHit::AddPick(h) => {
                if let Some(a) = self.hosts.as_mut().and_then(|p| p.adding.as_mut()) {
                    a.picked = Some(h.clone());
                }
                if let Ok(mut t) = self.machine_tests.lock() {
                    t.remove(&h);
                }
                self.start_test(h);
            }
            HostHit::Add(h) => {
                self.add_machine(&h);
                let k = self.machines.iter().position(|m| m.host.as_deref() == Some(h.as_str()));
                if let Some(p) = &mut self.hosts {
                    p.adding = None;
                }
                if let Some(k) = k {
                    self.host_lit(k);
                }
            }
            HostHit::AddCancel => {
                if let Some(p) = &mut self.hosts {
                    p.adding = None;
                }
            }
            HostHit::Use(h) => {
                let k = self.machine(&h);
                self.machines[k].added = true;
                self.host_lit(k);
            }
            HostHit::Unfold => {
                if let Some(p) = &mut self.hosts {
                    p.unfolded = true;
                }
            }
            HostHit::Loose => {
                if let Some(p) = &mut self.hosts {
                    p.loose = !p.loose;
                }
            }
            HostHit::Settings => {
                self.close_hosts();
                self.open_settings();
                if let Some(s) = &mut self.settings {
                    s.section = super::settings::MACHINES;
                }
            }
            HostHit::Panel => {}
        }
        self.full = true;
        self.redraw();
    }

    pub(super) fn hosts_click(&mut self, event_loop: &ActiveEventLoop) {
        let (x, y) = self.pointer;
        let hit = self.hosts.as_ref().and_then(|p| p.hits.iter().rev().find(|(r, _)| r.contains(x, y)).map(|(_, h)| h.clone()));
        match hit {
            Some(h) => self.host_do(h, event_loop),
            None => self.close_hosts(),
        }
    }

    pub(super) fn hosts_hover(&mut self, x: i32, y: i32) {
        let hit = self.hosts.as_ref().and_then(|p| p.hits.iter().rev().find(|(r, _)| r.contains(x, y)).map(|(_, h)| h.clone()));
        if let Some(HostHit::Machine(k)) = hit {
            if self.hosts.as_ref().is_some_and(|p| p.lit != k && p.adding.is_none()) {
                self.host_lit(k);
            }
        }
        // Buttons light under the pointer: drawn again as it moves.
        self.full = true;
        self.redraw();
    }

    /// The panel drawn, down from its chip.
    pub(super) fn draw_hosts(&mut self) {
        let Some(p) = self.hosts.as_ref() else { return };
        let (anchor, lit, col) = (p.anchor, p.lit, p.col);
        let adding = p.adding.as_ref().map(|a| (a.field.clone(), Self::add_matches(a), a.picked.clone()));
        let find = p.find.clone();
        let c = self.cur_theme.chrome();
        let scale = self.scale;
        let px = move |v: f32| (v * scale).round() as i32;
        let (uh, sh) = (self.fonts.ui.height, self.fonts.small.height);
        let row_h = px(34.0);
        let head_h = px(30.0);
        let (machines, later, folded) = self.host_list();
        let many = self.many();
        let lw = px(200.0);
        let rw = px(400.0);
        let w = (lw + rw).min(self.canvas.width - anchor.x - px(8.0));
        let mut hits: Vec<(Rect, HostHit)> = Vec::new();
        let mut right_hits: Vec<(Rect, HostHit)> = Vec::new();

        // The right column's state, and its height worked out first: the
        // panel is the taller of the two.
        let health = self.health(lit);
        let host = self.machines.get(lit).and_then(|m| m.host.clone());
        let name = self.machine_name(lit);
        let steps = host.as_ref().and_then(|h| self.machine_tests.lock().ok().and_then(|t| t.get(h).cloned()));
        let dropped = health != Health::Up && self.has_panes_on(lit);
        let set = if health == Health::Up || dropped { self.machine_set(lit) } else { Vec::new() };
        let marks = self.set_marks(&set);
        let free: Vec<terminals::Free> = if health == Health::Up { self.free_terminals().into_iter().filter(|f| f.k == lit && !f.elsewhere).collect() } else { Vec::new() };
        // Those in no window: how many, and, unfolded, each name once.
        let names = twins(&free.iter().map(|f| f.label.clone()).collect::<Vec<_>>());
        let loose = self.hosts.as_ref().is_some_and(|p| p.loose);
        let gh = px(32.0);
        let card = adding.is_some() || health != Health::Up;
        let rows = |n: usize| n.div_ceil(2) as i32 * gh;
        let up_h = px(6.0) + rows(set.len()).max(gh) + px(13.0) + if free.is_empty() { 0 } else { gh + if loose { rows(names.len()) } else { 0 } } + gh + px(6.0);
        let why = self.machines.get(lit).and_then(|m| m.why.clone());
        let next = self.machines.get(lit).and_then(|m| m.client.next_try());
        let add_test = adding.as_ref().and_then(|(f, _, picked)| picked.clone().or_else(|| Some(f.string().trim().to_string()).filter(|s| !s.is_empty()))).and_then(|h| self.machine_tests.lock().ok().and_then(|t| t.get(&h).cloned()));
        let fix_lines = steps.as_ref().and_then(|s| s.iter().find(|st| st.ok == Some(false))).map_or(0, |st| st.said.lines().count().saturating_sub(1) * 3);
        let right_rows = match (&adding, health) {
            (Some((_, m, _)), _) => 4 + m.len().min(6) + 2,
            (None, _) if dropped => 4 + set.len(),
            _ => 3 + steps.as_ref().map_or(3, |s| s.len() + 2) + fix_lines,
        };
        let left_rows = machines.len() + later.len() + usize::from(folded > 0) + 2 + usize::from(many);
        // (Its rows, the line, Add a machine; the field, past eight.)
        let left_h = px(6.0) + (left_rows as i32 - 1) * row_h + px(16.0) + if many { px(2.0) } else { 0 };
        let right_h = if card { head_h + right_rows as i32 * row_h * 3 / 4 + px(110.0) } else { up_h };
        let h = left_h.max(right_h).min(self.canvas.height - anchor.y - anchor.h - px(12.0));
        let r = Rect { x: anchor.x, y: anchor.y + anchor.h + px(4.0), w, h };
        let s = px(20.0);
        let area = Rect { x: r.x - s, y: r.y - s, w: r.w + 2 * s, h: r.h + 2 * s };
        self.float_save(area);
        self.canvas.panel(r, px(10.0), c.panel, c.edge);
        hits.push((r, HostHit::Panel));
        // Nothing of it past its own edge, however much it holds.
        let clip_was = self.canvas.clip.replace(Rect { x: r.x + 1, y: r.y + 1, w: r.w - 2, h: r.h - 2 });
        let grp = |app: &mut App, text: &str, x: i32, y: i32, clip: Rect| {
            app.canvas.text(&mut app.fonts.small, text, x as f32, y + head_h - sh - px(6.0), c.dim, clip);
        };
        let dot = |app: &mut App, x: i32, y: i32, color: u32| {
            let d = px(7.0);
            app.canvas.round_fill(Rect { x, y: y + (row_h - d) / 2, w: d, h: d }, d / 2, color, 255);
        };
        let lift = |app: &mut App, row: Rect| {
            if row.contains(app.pointer.0, app.pointer.1) {
                app.canvas.round_fill(row, px(6.0), mix(c.panel, c.text, 16), 255);
            }
        };

        // The machines.
        let left = Rect { x: r.x, y: r.y, w: lw, h: r.h };
        self.canvas.fill(Rect { x: r.x + lw, y: r.y + 1, w: 1, h: r.h - 2 }, c.edge);
        let mut y = left.y;
        if many {
            // A field to find one, past eight.
            let f = Rect { x: left.x + px(8.0), y: y + px(8.0), w: left.w - px(16.0), h: row_h - px(4.0) };
            self.canvas.round_fill(f, px(6.0), mix(c.panel, 0x000000, 60), 255);
            self.canvas.ring(f, px(6.0), 1, c.edge);
            let ib = px(16.0);
            self.canvas.icon_in(icons::SEARCH, Rect { x: f.x + px(8.0), y: f.y + (f.h - ib) / 2, w: ib, h: ib }, ib, c.faint);
            let tx = f.x + px(30.0);
            if find.text.is_empty() {
                self.canvas.text(&mut self.fonts.small, "Find a machine", tx as f32, f.y + (f.h - sh) / 2, c.faint, f);
            } else {
                find.draw(&mut self.canvas, &mut self.fonts.ui, tx, f.y + (f.h - uh) / 2, c.text, mix(c.panel, c.text, 60), true, f);
            }
            y += row_h + px(8.0);
        } else {
            y += px(6.0);
        }
        for &k in &machines {
            let row = Rect { x: left.x + px(4.0), y, w: left.w - px(8.0), h: row_h };
            if k == lit && adding.is_none() {
                self.canvas.round_fill(row, px(6.0), mix(c.panel, c.text, if col.is_none() { 26 } else { 16 }), 255);
            }
            let hl = self.health(k);
            // One mark for a machine, this one or another; how another is,
            // a dot at its right (M3 on the "jot: not built yet" canvas).
            let tx = row.x + px(30.0);
            let ib = px(16.0);
            // In its own color, as its panes' badges.
            let (mark, tint) = self.machine_mark(k);
            self.canvas.icon_in(mark, Rect { x: row.x + px(7.0), y: y + (row_h - ib) / 2, w: ib, h: ib }, ib, tint.unwrap_or(c.dim));
            if k > 0 && !row.contains(self.pointer.0, self.pointer.1) {
                dot(self, row.x + row.w - px(16.0), y, hl.color());
            }
            let n = self.machine_name(k);
            let shown = k == self.foot_machine();
            // Under the pointer: its cog (M4 on the "jot: not built yet"
            // canvas), its settings; how it is, the dot and the card say.
            let on_row = row.contains(self.pointer.0, self.pointer.1);
            let cog_w = if on_row { px(26.0) } else { 0 };
            if on_row {
                let cr = Rect { x: row.x + row.w - px(4.0) - cog_w, y: y + (row_h - cog_w) / 2, w: cog_w, h: cog_w };
                let on_cog = cr.contains(self.pointer.0, self.pointer.1);
                if on_cog {
                    self.canvas.round_fill(cr, px(6.0), mix(c.panel, c.text, 50), 255);
                }
                let ib = px(16.0);
                self.canvas.icon_in(icons::SETTINGS, Rect { x: cr.x + (cr.w - ib) / 2, y: cr.y + (cr.h - ib) / 2, w: ib, h: ib }, ib, if on_cog { c.text } else { c.dim });
                hits.push((row, HostHit::Machine(k)));
                hits.push((cr, HostHit::Settings));
            } else {
                hits.push((row, HostHit::Machine(k)));
            }
            self.canvas.text_fit(&mut self.fonts.ui, &n, tx, y + (row_h - uh) / 2, (row.x + row.w - px(22.0) - cog_w - tx).max(0), if shown || k == lit { c.text } else { c.dim }, row);
            y += row_h;
        }
        // Those that connect when used, not reached yet: a click reaches it.
        for h in &later {
            let row = Rect { x: left.x + px(4.0), y, w: left.w - px(8.0), h: row_h };
            lift(self, row);
            dot(self, row.x + row.w - px(16.0), y, Health::Idle.color());
            let tx = row.x + px(30.0);
            let ib = px(16.0);
            self.canvas.icon_in(icons::PROJECT[2], Rect { x: row.x + px(7.0), y: y + (row_h - ib) / 2, w: ib, h: ib }, ib, mix(c.panel, self.host_color(h), 150));
            self.canvas.text_fit(&mut self.fonts.ui, h, tx, y + (row_h - uh) / 2, (row.x + row.w - px(22.0) - tx).max(0), c.dim, row);
            hits.push((row, HostHit::Use(h.clone())));
            y += row_h;
        }
        if folded > 0 {
            let row = Rect { x: left.x + px(4.0), y, w: left.w - px(8.0), h: row_h };
            lift(self, row);
            self.canvas.text(&mut self.fonts.small, &format!("{folded} more, when used"), (row.x + px(30.0)) as f32, y + (row_h - sh) / 2, c.dim, row);
            hits.push((row, HostHit::Unfold));
            y += row_h;
        }
        self.canvas.fill(Rect { x: left.x + px(10.0), y: y + px(4.0), w: left.w - px(20.0), h: 1 }, c.edge);
        y += px(10.0);
        let add = Rect { x: left.x + px(4.0), y, w: left.w - px(8.0), h: row_h };
        if adding.is_some() {
            self.canvas.round_fill(add, px(6.0), mix(c.panel, c.text, 26), 255);
        } else {
            lift(self, add);
        }
        let pi = px(14.0);
        self.canvas.icon_in(icons::PLUS, Rect { x: add.x + px(8.0), y: y + (row_h - pi) / 2, w: pi, h: pi }, pi, c.dim);
        self.canvas.text(&mut self.fonts.ui, "Add a machine", (add.x + px(30.0)) as f32, y + (row_h - uh) / 2, c.dim, add);
        hits.push((add, HostHit::AddOpen));

        // The right column.
        let right = Rect { x: r.x + lw + 1, y: r.y, w: r.w - lw - 1, h: r.h };
        let x0 = right.x + px(12.0);
        let button = |app: &mut App, hits: &mut Vec<(Rect, HostHit)>, x: i32, y: i32, label: &str, hit: HostHit, fill: Option<u32>| -> i32 {
            let bw = app.fonts.small.width(label) + px(18.0);
            let b = Rect { x, y, w: bw, h: sh + px(10.0) };
            let lit_b = b.contains(app.pointer.0, app.pointer.1);
            let ground = fill.unwrap_or(if lit_b { mix(c.panel, c.text, 34) } else { mix(c.panel, c.text, 18) });
            app.canvas.round_fill(b, px(6.0), ground, 255);
            app.canvas.text(&mut app.fonts.small, label, (b.x + px(9.0)) as f32, b.y + px(5.0), if fill.is_some() { on(ground) } else { c.text }, b);
            hits.push((b, hit));
            x + bw + px(8.0)
        };
        // A step of a test: ✓ or ✗ (… while it runs), its name, what it found.
        let step_line = |app: &mut App, st: &super::machines::Step, y: i32| {
            let ty = y + (row_h - sh) / 2;
            let s = px(12.0);
            match st.ok {
                Some(ok) => app.canvas.icon_in(if ok { icons::CHECK } else { icons::DANGER }, Rect { x: x0, y: y + (row_h - s) / 2, w: s, h: s }, s, if ok { 0x30A66D } else { 0xE5484D }),
                None => {
                    app.canvas.text(&mut app.fonts.small, "…", x0 as f32, ty, c.dim, right);
                }
            }
            app.canvas.text(&mut app.fonts.small, st.name, (x0 + px(18.0)) as f32, ty, c.text, right);
            let first = st.said.lines().next().unwrap_or("");
            let shown = if st.ok.is_none() { "testing…" } else { first };
            let vx = x0 + px(70.0);
            app.canvas.text_fit(&mut app.fonts.small, shown, vx, ty, right.x + right.w - px(12.0) - vx, if st.ok == Some(false) { c.text } else { c.faint }, right);
        };
        // Words wrapped to the column, from `x`.
        let say = |app: &mut App, text: &str, x: i32, mut y: i32, tone: u32| -> i32 {
            let room = right.x + right.w - px(14.0) - x;
            for para in text.lines() {
                let mut cur = String::new();
                for wd in para.split(' ') {
                    let t = if cur.is_empty() { wd.to_string() } else { format!("{cur} {wd}") };
                    if app.fonts.small.width(&t) > room && !cur.is_empty() {
                        app.canvas.text(&mut app.fonts.small, &cur, x as f32, y, tone, right);
                        y += sh + px(5.0);
                        cur = wd.to_string();
                    } else {
                        cur = t;
                    }
                }
                app.canvas.text(&mut app.fonts.small, &cur, x as f32, y, tone, right);
                y += sh + px(9.0);
            }
            y
        };
        let mut y = right.y;
        let mut grid = 0;
        if adding.is_none() && !card {
            // Its workspaces, two to a row: the mark, the name, how many
            // terminals when more than one; the one you are in lit.
            let gw = (right.w - px(12.0)) / 2;
            let cell = |i: usize, y: i32| Rect { x: right.x + px(6.0) + (i as i32 % 2) * gw, y: y + i as i32 / 2 * gh, w: gw, h: gh };
            let ti = px(14.0);
            // A row: its mark drawn before it, its name, a count at its right.
            let said = |app: &mut App, row: Rect, name: &str, count: &str, ink: u32| {
                let cw = if count.is_empty() { 0 } else { app.fonts.small.width(count) };
                app.canvas.text_fit(&mut app.fonts.ui, name, row.x + px(30.0), row.y + (gh - uh) / 2, (row.w - px(30.0) - px(12.0) - cw - if cw > 0 { px(8.0) } else { 0 }).max(0), ink, row);
                app.canvas.text(&mut app.fonts.small, count, (row.x + row.w - px(10.0) - cw) as f32, row.y + (gh - sh) / 2, c.dim, row);
            };
            let mark_at = |row: Rect| Rect { x: row.x + px(8.0), y: row.y + (gh - ti) / 2, w: ti, h: ti };
            y += px(6.0);
            for (i, ((d, wname, color), mark)) in set.iter().zip(marks.iter()).enumerate() {
                let row = cell(i, y);
                let (count, here, open) = match d {
                    FootDot::Here(wi) => {
                        let mut ids = Vec::new();
                        self.workspaces[*wi].root.panes(&mut ids);
                        (ids.len(), *wi == self.current, true)
                    }
                    FootDot::There(..) => (0, false, false),
                };
                if here {
                    self.canvas.round_fill(row, px(6.0), mix(c.panel, c.text, 18), 255);
                }
                lift(self, row);
                self.glass_tile(mark_at(row), *color, Some(*mark));
                let count = if count > 1 { count.to_string() } else { String::new() };
                said(self, row, wname, &count, if open { c.text } else { c.dim });
                right_hits.push((row, HostHit::Workspace(*d)));
            }
            grid = set.len();
            if set.is_empty() {
                self.canvas.text(&mut self.fonts.small, "No workspaces there yet", x0 as f32, y + (gh - sh) / 2, c.dim, right);
            }
            y += rows(set.len()).max(gh) + px(6.0);
            self.canvas.fill(Rect { x: right.x + px(10.0), y, w: right.w - px(20.0), h: 1 }, c.edge);
            y += px(7.0);
            let wide = |y: i32| Rect { x: right.x + px(6.0), y, w: gw * 2, h: gh };
            if !free.is_empty() {
                // Those in no window: how many; a click lists them, each
                // name once, a click on one beside the pane you are in.
                let row = wide(y);
                lift(self, row);
                self.canvas.icon_in(if loose { icons::CHEVRON_DOWN } else { icons::CHEVRON_RIGHT }, mark_at(row), px(12.0), c.dim);
                said(self, row, "Not in a window", &free.len().to_string(), c.text);
                right_hits.push((row, HostHit::Loose));
                y += gh;
                if loose {
                    for (i, (first, n)) in names.iter().enumerate() {
                        let f = &free[*first];
                        let row = cell(i, y);
                        lift(self, row);
                        self.canvas.icon_in(icons::program_mark(&f.label).unwrap_or(icons::TERMINAL), mark_at(row), ti, c.dim);
                        let count = if *n > 1 { n.to_string() } else { String::new() };
                        said(self, row, &f.label, &count, c.dim);
                        right_hits.push((row, HostHit::Do(Action::SplitTerminal(f.k, f.sid))));
                    }
                    y += rows(names.len());
                }
            }
            let row = wide(y);
            lift(self, row);
            self.canvas.icon_in(icons::PLUS, mark_at(row), ti, c.dim);
            said(self, row, "New terminal", "", c.dim);
            right_hits.push((row, HostHit::Do(Action::NewTerminalOn(lit))));
        } else if let Some((field, matches, picked)) = &adding {
            // Add a machine: typed, or one of ~/.ssh/config's; tested
            // before it is added.
            grp(self, "Add a machine", x0, y, right);
            y += head_h;
            let f = Rect { x: x0, y, w: right.w - px(24.0), h: row_h };
            self.canvas.round_fill(f, px(7.0), mix(c.panel, 0x000000, 60), 255);
            self.canvas.ring(f, px(7.0), 1, mix(c.panel, c.text, 110));
            if field.text.is_empty() {
                self.canvas.text(&mut self.fonts.ui, "A name, user@host or an address", (f.x + px(10.0)) as f32, f.y + (f.h - uh) / 2, c.faint, f);
            }
            field.draw(&mut self.canvas, &mut self.fonts.ui, f.x + px(10.0), f.y + (f.h - uh) / 2, c.text, mix(c.panel, c.text, 60), true, f);
            y += row_h + px(6.0);
            if !matches.is_empty() {
                grp(self, "In ~/.ssh/config", x0, y - px(6.0), right);
                y += head_h - px(6.0);
                for (h, at) in matches.iter().take(6) {
                    let row = Rect { x: right.x + px(4.0), y, w: right.w - px(8.0), h: row_h };
                    if picked.as_deref() == Some(h.as_str()) {
                        self.canvas.round_fill(row, px(6.0), mix(c.panel, c.text, 26), 255);
                    } else {
                        lift(self, row);
                    }
                    let after = self.canvas.text(&mut self.fonts.ui, h, (row.x + px(8.0)) as f32, y + (row_h - uh) / 2, c.text, row);
                    let mh = self.fonts.mono.height;
                    self.canvas.text_fit(&mut self.fonts.mono, at, after + px(10.0), y + (row_h - mh) / 2, (row.x + row.w - px(8.0) - after - px(10.0)).max(0), c.faint, row);
                    hits.push((row, HostHit::AddPick(h.clone())));
                    y += row_h;
                }
            }
            if let Some(steps) = &add_test {
                y += px(4.0);
                for st in steps {
                    step_line(self, st, y);
                    y += row_h * 3 / 4;
                }
            }
            let chosen = picked.clone().or_else(|| Some(field.string().trim().to_string()).filter(|s| !s.is_empty()));
            let by = (right.y + right.h - px(12.0) - sh - px(10.0)).max(y + px(8.0));
            let mut bx = right.x + right.w - px(12.0);
            if let Some(h) = &chosen {
                let label = format!("Add {h}");
                let bw = self.fonts.small.width(&label) + px(18.0);
                bx -= bw;
                button(self, &mut right_hits, bx, by, &label, HostHit::Add(h.clone()), Some(self.cur_accent));
            }
            let cw = self.fonts.small.width("Cancel") + px(18.0);
            button(self, &mut right_hits, bx - px(8.0) - cw, by, "Cancel", HostHit::AddCancel, None);
        } else {
            // The machine's card (M4): its name, how it is in words under it.
            let count = self.workspaces_on(lit);
            let spaces = match count {
                0 => "nothing open yet".to_string(),
                1 => "1 workspace".to_string(),
                n => format!("{n} workspaces"),
            };
            let (state, tone) = match health {
                // (Up: its workspaces, above.)
                Health::Up => (spaces, c.dim),
                _ if dropped => (format!("Reconnecting… {}", when(next)), 0xE5C07B),
                Health::Down if why.as_deref().is_some_and(|w| w.contains("has changed since")) => ("Its key changed".into(), 0xFF8B8F),
                Health::Down => (format!("Can't connect: {}", super::machines::short_why(why.as_deref().unwrap_or(""))), 0xFF8B8F),
                Health::Retrying => ("Trying again".into(), 0xE5C07B),
                Health::Connecting => ("Connecting…".into(), 0xE5C07B),
                Health::Idle => ("Connects when used".into(), c.dim),
            };
            let hh = self.fonts.heading.height;
            self.canvas.text_fit(&mut self.fonts.heading, &name, x0, y + px(12.0), right.x + right.w - px(12.0) - x0, c.text, right);
            self.canvas.text_fit(&mut self.fonts.small, &state, x0, y + px(12.0) + hh + px(3.0), right.x + right.w - px(12.0) - x0, tone, right);
            y += px(12.0) + hh + px(3.0) + sh + px(12.0);
            self.canvas.fill(Rect { x: right.x, y, w: right.w - 1, h: 1 }, c.edge);
            y += px(6.0);
            if dropped {
                // Its workspaces, greyed as they were.
                for ((d, wname, color), mark) in set.iter().zip(marks.iter()) {
                    let row = Rect { x: right.x + px(4.0), y, w: right.w - px(8.0), h: row_h };
                    lift(self, row);
                    let t = px(12.0);
                    self.glass_tile(Rect { x: row.x + px(8.0), y: y + (row_h - t) / 2, w: t, h: t }, if dropped { mix(*color, c.panel, 140) } else { *color }, Some(*mark));
                    let after = self.canvas.text(&mut self.fonts.ui, wname, (row.x + px(28.0)) as f32, y + (row_h - uh) / 2, if dropped { c.dim } else { c.text }, row);
                    let what = match d {
                        FootDot::Here(wi) => {
                            let mut ids = Vec::new();
                            self.workspaces[*wi].root.panes(&mut ids);
                            let here = if *wi == self.current { " · here" } else { "" };
                            format!("{} terminal{}{here}", ids.len(), if ids.len() == 1 { "" } else { "s" })
                        }
                        FootDot::There(..) => "not open here".to_string(),
                    };
                    let _ = after;
                    let ww = self.fonts.small.width(&what);
                    let wx = if dropped { row.x + row.w - px(8.0) - self.fonts.small.width("as it was") - px(10.0) } else { row.x + row.w - px(8.0) };
                    self.canvas.text(&mut self.fonts.small, &what, (wx - ww) as f32, y + (row_h - sh) / 2, c.dim, row);
                    if dropped {
                        let aw = self.fonts.small.width("as it was");
                        self.canvas.text(&mut self.fonts.small, "as it was", (row.x + row.w - px(8.0) - aw) as f32, y + (row_h - sh) / 2, c.faint, row);
                    }
                    right_hits.push((row, HostHit::Workspace(*d)));
                    y += row_h;
                }
                    y = say(self, "Its terminals run on there; their panes show their last screen and come back as they were.", x0, y + px(6.0), c.dim);
                    let bx = button(self, &mut right_hits, x0, y, "Try now", HostHit::TryNow(lit), Some(self.cur_accent));
                    if let Some(h) = &host {
                        button(self, &mut right_hits, bx, y, "Test", HostHit::Test(h.clone()), None);
                    }
            } else {
                // Why, as the test finds it, step by step; until it has, what
                // the connection last said. The fix when it is yours, a
                // changed key's in red (the one that can hurt).
                let vx = x0 + px(70.0);
                match &steps {
                    Some(steps) => {
                        for st in steps {
                            step_line(self, st, y);
                            y += row_h;
                            if st.ok == Some(false) {
                                let rest: Vec<&str> = st.said.lines().skip(1).collect();
                                y = say(self, &rest.join("\n"), vx, y, c.dim);
                                let mut bx = vx;
                                if let Some(Fix::Run(label, cmd)) = &st.fix {
                                    let tone = if label.starts_with("Replace") { 0xB3363B } else { self.cur_accent };
                                    bx = button(self, &mut right_hits, bx, y, label, HostHit::Fix(cmd.clone()), Some(tone));
                                }
                                if let Some(h) = &host {
                                    button(self, &mut right_hits, bx, y, "Test again", HostHit::Test(h.clone()), None);
                                }
                                y += sh + px(18.0);
                            }
                        }
                    }
                    None => {
                        let said = why.as_deref().unwrap_or(match health {
                            Health::Idle => "jot connects to it the first time you use it.",
                            _ => "Reaching it…",
                        });
                        y = say(self, said, x0, y + px(6.0), c.dim);
                        if let Some(h) = &host {
                            let bx = button(self, &mut right_hits, x0, y, "Test", HostHit::Test(h.clone()), None);
                            if health == Health::Idle {
                                button(self, &mut right_hits, bx, y, "Connect now", HostHit::TryNow(lit), Some(self.cur_accent));
                            }
                        }
                        y += sh + px(18.0);
                    }
                }
                // Trying again: when, and the say over it.
                if health == Health::Retrying {
                    let line = format!("Trying again {}, longer each time.", when(next));
                    y = say(self, &line, x0, y + px(4.0), c.dim);
                    let bx = button(self, &mut right_hits, x0, y, "Try now", HostHit::TryNow(lit), Some(self.cur_accent));
                    button(self, &mut right_hits, bx, y, "Stop trying", HostHit::StopTrying(lit), None);
                } else if health == Health::Down && host.is_some() && steps.is_some() {
                    let _ = y;
                }
            }
        }
        // The one the arrows are on, in the right column: ringed.
        if let Some(i) = col {
            if let Some((rr, _)) = right_hits.get(i) {
                let o = px(2.0);
                self.canvas.ring(Rect { x: rr.x - o, y: rr.y - o, w: rr.w + 2 * o, h: rr.h + 2 * o }, px(8.0), px(1.5).max(1), c.text);
            }
        }
        self.canvas.clip = clip_was;
        let right_list: Vec<HostHit> = right_hits.iter().map(|(_, h)| h.clone()).collect();
        hits.extend(right_hits);
        // (Only what is in sight: a short window cuts the last rows.)
        for (h, _) in &mut hits {
            h.h = h.h.min(r.y + r.h - h.y).max(0);
        }
        if let Some(p) = &mut self.hosts {
            p.hits = hits;
            p.right = right_list;
            p.grid = grid;
            if p.col.is_some_and(|i| i >= p.right.len()) {
                p.col = None;
            }
        }
        self.damage.push(area);
        self.appear_float("hosts", area, 0, -8);
    }
}

impl App {
    /// The cog on a machine's row: whose settings, for its tooltip.
    pub(super) fn hosts_tip(&self) -> Option<(Rect, String)> {
        let p = self.hosts.as_ref()?;
        let (x, y) = self.pointer;
        let (r, _) = p.hits.iter().rev().find(|(r, h)| *h == HostHit::Settings && r.contains(x, y))?;
        let k = p.hits.iter().find_map(|(row, h)| match h {
            HostHit::Machine(k) if row.contains(x, y) => Some(*k),
            _ => None,
        })?;
        Some((*r, format!("{} settings", self.machine_name(k))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminals_of_one_name_are_told_once() {
        let l: Vec<String> = ["comfyx", "claude", "comfyx", "comfyx"].iter().map(|s| s.to_string()).collect();
        assert_eq!(twins(&l), [(0, 3), (1, 1)]);
    }

    #[test]
    fn the_arrows_go_by_two_among_the_workspaces() {
        use KeyCode::*;
        // Five workspaces (three rows), then two rows: seven in all.
        let go = |i, code| step(i, 7, 5, code);
        assert_eq!((go(0, ArrowRight), go(1, ArrowRight), go(4, ArrowRight)), (Some(1), Some(1), Some(4)));
        assert_eq!((go(3, ArrowLeft), go(2, ArrowLeft), go(5, ArrowLeft)), (Some(2), None, None));
        assert_eq!((go(0, ArrowDown), go(2, ArrowDown), go(3, ArrowDown), go(4, ArrowDown), go(6, ArrowDown)), (Some(2), Some(4), Some(5), Some(5), Some(0)));
        assert_eq!((go(5, ArrowUp), go(4, ArrowUp), go(1, ArrowUp)), (Some(4), Some(2), Some(6)));
        // A machine with none: its rows alone.
        assert_eq!((step(0, 2, 0, ArrowDown), step(0, 2, 0, ArrowUp)), (Some(1), Some(1)));
    }

    #[test]
    fn reached_first_then_those_that_need_you() {
        let mut v = [Health::Idle, Health::Connecting, Health::Down, Health::Up, Health::Retrying];
        v.sort_by_key(|h| h.rank());
        assert_eq!(v, [Health::Up, Health::Down, Health::Retrying, Health::Connecting, Health::Idle]);
    }
}
