//! The machine chip's panel ("jot: host switcher" canvas, H2): two
//! columns, the machines at the left, each with a dot for how it is
//! (green up, amber connecting, red can't, grey when used), and at the
//! right the one under the pointer. Up: its workspaces, a click goes
//! straight to one, and its terminals no pane shows. Down: why, its test's
//! steps as they go, and the fix when it is yours to make. A red dot on the
//! chip while any machine cannot be reached.

use super::*;
use crate::canvas::{icons, mix, on};
use crate::palette::Action;
use super::foot::FootDot;
use super::machines::Fix;

#[derive(Clone, Debug, PartialEq)]
pub(super) enum HostHit {
    Machine(usize),
    Do(Action),
    Workspace(FootDot),
    Fix(String),
    Test(String),
    Panel,
}

pub(super) struct HostPanel {
    /// The chip it hangs from.
    pub anchor: Rect,
    /// The machine shown at the right: the one under the pointer last.
    pub lit: usize,
    pub hits: Vec<(Rect, HostHit)>,
    /// Machines tested since it opened (a down one is, once lit).
    pub tested: Vec<String>,
}

/// How a machine is, for its dot.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Health {
    Up,
    Connecting,
    Down,
    /// Connected when first used, and not yet.
    Idle,
}

impl Health {
    fn color(self) -> u32 {
        match self {
            Health::Up => 0x3DBB7E,
            Health::Connecting => 0xF0B43C,
            Health::Down => 0xE5484D,
            Health::Idle => 0x6B7078,
        }
    }
}

impl App {
    pub(super) fn health(&self, k: usize) -> Health {
        if k == 0 {
            return Health::Up;
        }
        let Some(m) = self.machines.get(k) else { return Health::Idle };
        if m.client.connected() {
            Health::Up
        } else if m.why.is_some() {
            Health::Down
        } else if self.spec_of(k).is_some_and(|s| !s.on_start()) && !self.panes.keys().any(|id| crate::mux::split_id(*id).0 == k) {
            Health::Idle
        } else {
            Health::Connecting
        }
    }

    /// Whether any machine the chip lists cannot be reached.
    pub(super) fn any_down(&self) -> bool {
        self.foot_machines().into_iter().any(|k| self.health(k) == Health::Down)
    }

    /// The panel opened from the chip at `anchor` (or shut, when open).
    pub(super) fn toggle_hosts(&mut self, anchor: Rect) {
        if self.hosts.take().is_none() {
            self.menu = None;
            let lit = self.foot_machine();
            self.hosts = Some(HostPanel { anchor, lit, hits: Vec::new(), tested: Vec::new() });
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

    /// Machine `k` shown at the right: a down one tested, once.
    fn host_lit(&mut self, k: usize) {
        let down = self.health(k) == Health::Down;
        let host = self.machines.get(k).and_then(|m| m.host.clone());
        let Some(p) = &mut self.hosts else { return };
        p.lit = k;
        if let (true, Some(host)) = (down, host) {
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

    /// A key while it is open: all keys are its.
    pub(super) fn hosts_key(&mut self, code: KeyCode, event_loop: &ActiveEventLoop) {
        let list = self.foot_machines();
        let Some(lit) = self.hosts.as_ref().map(|p| p.lit) else { return };
        let at = list.iter().position(|&k| k == lit).unwrap_or(0);
        match code {
            KeyCode::Escape => self.close_hosts(),
            KeyCode::ArrowUp | KeyCode::ArrowDown => {
                let n = list.len().max(1);
                let to = if code == KeyCode::ArrowUp { (at + n - 1) % n } else { (at + 1) % n };
                self.host_lit(list[to]);
                self.full = true;
                self.redraw();
            }
            KeyCode::Enter | KeyCode::NumpadEnter => self.host_do(HostHit::Machine(lit), event_loop),
            _ => {}
        }
    }

    fn host_do(&mut self, hit: HostHit, event_loop: &ActiveEventLoop) {
        match hit {
            HostHit::Machine(k) => {
                // Up: its workspaces in the bar. Else it stays lit, its
                // test at the right.
                if self.health(k) == Health::Up {
                    self.close_hosts();
                    self.show_machine(k);
                } else {
                    self.host_lit(k);
                    self.full = true;
                    self.redraw();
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
            HostHit::Test(host) => {
                self.start_test(host);
                self.full = true;
                self.redraw();
            }
            HostHit::Panel => {}
        }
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
            if self.hosts.as_ref().is_some_and(|p| p.lit != k) {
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
        let (anchor, lit) = (p.anchor, p.lit);
        let c = self.cur_theme.chrome();
        let scale = self.scale;
        let px = move |v: f32| (v * scale).round() as i32;
        let (uh, sh) = (self.fonts.ui.height, self.fonts.small.height);
        let row_h = px(32.0);
        let head_h = px(30.0);
        let machines = self.foot_machines();
        let lw = px(230.0);
        let rw = px(380.0);
        let w = (lw + rw).min(self.canvas.width - anchor.x - px(8.0));
        let pt = self.pointer;
        let mut hits: Vec<(Rect, HostHit)> = Vec::new();

        // The right column's rows, worked out first: its height is the
        // taller of the two.
        let health = self.health(lit);
        let host = self.machines.get(lit).and_then(|m| m.host.clone());
        let name = self.machine_name(lit);
        let steps = host.as_ref().and_then(|h| self.machine_tests.lock().ok().and_then(|t| t.get(h).cloned()));
        let set = if health == Health::Up { self.machine_set(lit) } else { Vec::new() };
        let marks = self.set_marks(&set);
        let free: Vec<terminals::Free> = if health == Health::Up { self.free_terminals().into_iter().filter(|f| f.k == lit && !f.elsewhere).take(6).collect() } else { Vec::new() };
        let why = self.machines.get(lit).and_then(|m| m.why.clone());
        let right_rows = match health {
            Health::Up => 1 + set.len().max(1) + if free.is_empty() { 0 } else { 1 + free.len() },
            _ => 1 + steps.as_ref().map_or(3, |s| s.len() + 3),
        };
        let left_h = head_h + machines.len() as i32 * row_h + px(10.0) + row_h + px(6.0);
        let right_h = right_rows as i32 * row_h + px(56.0);
        let h = left_h.max(right_h).min(self.canvas.height - anchor.y - anchor.h - px(12.0));
        let r = Rect { x: anchor.x, y: anchor.y + anchor.h + px(4.0), w, h };
        let s = px(20.0);
        let area = Rect { x: r.x - s, y: r.y - s, w: r.w + 2 * s, h: r.h + 2 * s };
        self.float_save(area);
        self.canvas.panel(r, px(10.0), c.panel, c.edge);
        hits.push((r, HostHit::Panel));
        let grp = |app: &mut App, text: &str, x: i32, y: i32, clip: Rect| {
            app.canvas.text(&mut app.fonts.small, &text.to_uppercase(), x as f32, y + head_h - sh - px(6.0), c.faint, clip);
        };
        let dot = |app: &mut App, x: i32, y: i32, color: u32| {
            let d = px(7.0);
            app.canvas.round_fill(Rect { x, y: y + (row_h - d) / 2, w: d, h: d }, d / 2, color, 255);
        };

        // The machines.
        let left = Rect { x: r.x, y: r.y, w: lw, h: r.h };
        self.canvas.fill(Rect { x: r.x + lw, y: r.y + 1, w: 1, h: r.h - 2 }, c.edge);
        grp(self, "Machines", left.x + px(12.0), left.y, left);
        let mut y = left.y + head_h;
        let terms = self.side_terminals();
        for &k in &machines {
            let row = Rect { x: left.x + px(4.0), y, w: left.w - px(8.0), h: row_h };
            if k == lit {
                self.canvas.round_fill(row, px(6.0), mix(c.panel, c.text, 22), 255);
            }
            let hl = self.health(k);
            dot(self, row.x + px(8.0), y, hl.color());
            let n = self.machine_name(k);
            let shown = k == self.foot_machine();
            let tx = row.x + px(24.0);
            let right = if k == 0 {
                "here".to_string()
            } else {
                match hl {
                    Health::Up => terms.iter().filter(|t| t.k == k).count().to_string(),
                    Health::Down => "can't connect".into(),
                    Health::Connecting => "connecting…".into(),
                    Health::Idle => "when used".into(),
                }
            };
            let rw2 = self.fonts.small.width(&right);
            let tone = if hl == Health::Down { mix(c.faint, 0xE5484D, 160) } else { c.faint };
            self.canvas.text(&mut self.fonts.small, &right, (row.x + row.w - px(8.0) - rw2) as f32, y + (row_h - sh) / 2, tone, row);
            self.canvas.text_fit(&mut self.fonts.ui, &n, tx, y + (row_h - uh) / 2, (row.x + row.w - px(16.0) - rw2 - tx).max(0), if shown || k == lit { c.text } else { c.dim }, row);
            hits.push((row, HostHit::Machine(k)));
            y += row_h;
        }
        self.canvas.fill(Rect { x: left.x + px(10.0), y: y + px(4.0), w: left.w - px(20.0), h: 1 }, c.edge);
        y += px(10.0);
        let add = Rect { x: left.x + px(4.0), y, w: left.w - px(8.0), h: row_h };
        if add.contains(pt.0, pt.1) {
            self.canvas.round_fill(add, px(6.0), mix(c.panel, c.text, 16), 255);
        }
        let pi = px(12.0);
        self.canvas.icon_in(icons::PLUS, Rect { x: add.x + px(6.0), y: y + (row_h - pi) / 2, w: pi, h: pi }, pi, c.dim);
        self.canvas.text(&mut self.fonts.ui, "Add a machine", (add.x + px(24.0)) as f32, y + (row_h - uh) / 2, c.dim, add);
        hits.push((add, HostHit::Do(Action::AddMachinePrompt)));

        // The one lit.
        let right = Rect { x: r.x + lw + 1, y: r.y, w: r.w - lw - 1, h: r.h };
        let x0 = right.x + px(12.0);
        let state = match health {
            Health::Up if set.is_empty() && free.is_empty() => "nothing open yet",
            Health::Up => "workspaces",
            Health::Down => "can't connect",
            Health::Connecting => "connecting…",
            Health::Idle => "connects when used",
        };
        grp(self, &format!("{name} · {state}"), x0, right.y, right);
        let mut y = right.y + head_h;
        let button = |app: &mut App, hits: &mut Vec<(Rect, HostHit)>, x: i32, y: i32, label: &str, hit: HostHit, filled: bool| -> i32 {
            let bw = app.fonts.small.width(label) + px(18.0);
            let b = Rect { x, y, w: bw, h: sh + px(10.0) };
            let lit_b = b.contains(app.pointer.0, app.pointer.1);
            let fill = if filled { app.cur_accent } else if lit_b { mix(c.panel, c.text, 34) } else { mix(c.panel, c.text, 18) };
            app.canvas.round_fill(b, px(6.0), fill, 255);
            app.canvas.text(&mut app.fonts.small, label, (b.x + px(9.0)) as f32, b.y + px(5.0), if filled { on(app.cur_accent) } else { c.text }, b);
            hits.push((b, hit));
            x + bw + px(8.0)
        };
        match health {
            Health::Up => {
                for ((d, wname, color), mark) in set.iter().zip(marks.iter()) {
                    let row = Rect { x: right.x + px(4.0), y, w: right.w - px(8.0), h: row_h };
                    if row.contains(pt.0, pt.1) {
                        self.canvas.round_fill(row, px(6.0), mix(c.panel, c.text, 16), 255);
                    }
                    let t = px(12.0);
                    self.glass_tile(Rect { x: row.x + px(8.0), y: y + (row_h - t) / 2, w: t, h: t }, *color, Some(*mark));
                    let after = self.canvas.text(&mut self.fonts.ui, wname, (row.x + px(28.0)) as f32, y + (row_h - uh) / 2, c.text, row);
                    let what = match d {
                        FootDot::Here(wi) => {
                            let mut ids = Vec::new();
                            self.workspaces[*wi].root.panes(&mut ids);
                            let here = if *wi == self.current { " · here" } else { "" };
                            format!("{} terminal{}{here}", ids.len(), if ids.len() == 1 { "" } else { "s" })
                        }
                        FootDot::There(..) => "not open here".to_string(),
                    };
                    self.canvas.text(&mut self.fonts.small, &what, (after + px(8.0)) as f32, y + (row_h - sh) / 2, c.faint, row);
                    hits.push((row, HostHit::Workspace(*d)));
                    y += row_h;
                }
                if set.is_empty() {
                    self.canvas.text(&mut self.fonts.small, "No workspaces there yet.", (x0) as f32, y + (row_h - sh) / 2, c.faint, right);
                    y += row_h;
                }
                if !free.is_empty() {
                    grp(self, "Not shown", x0, y, right);
                    y += head_h;
                    for f in &free {
                        let row = Rect { x: right.x + px(4.0), y, w: right.w - px(8.0), h: row_h };
                        if row.contains(pt.0, pt.1) {
                            self.canvas.round_fill(row, px(6.0), mix(c.panel, c.text, 16), 255);
                        }
                        let ti = px(12.0);
                        self.canvas.icon_in(icons::program_mark(&f.label).unwrap_or(icons::SERVER), Rect { x: row.x + px(8.0), y: y + (row_h - ti) / 2, w: ti, h: ti }, ti, c.dim);
                        self.canvas.text(&mut self.fonts.ui, &f.label, (row.x + px(28.0)) as f32, y + (row_h - uh) / 2, c.dim, row);
                        hits.push((row, HostHit::Do(Action::SplitTerminal(f.k, f.sid))));
                        y += row_h;
                    }
                }
                let by = (right.y + right.h - px(12.0) - sh - px(10.0)).max(y + px(8.0));
                let label = format!("+ Terminal on {name}");
                let bx = button(self, &mut hits, x0, by, &label, HostHit::Do(Action::NewTerminalOn(lit)), false);
                let _ = bx;
            }
            _ => {
                // Why, as the test finds it, step by step; until it has, what
                // the connection last said.
                let vx = x0 + px(70.0);
                match &steps {
                    Some(steps) => {
                        for st in steps {
                            let (mark, tone) = match st.ok {
                                Some(true) => ("✓", 0x30A66D),
                                Some(false) => ("✗", 0xE5484D),
                                None => ("…", c.dim),
                            };
                            let ty = y + (row_h - sh) / 2;
                            self.canvas.text(&mut self.fonts.small, mark, x0 as f32, ty, tone, right);
                            self.canvas.text(&mut self.fonts.small, st.name, (x0 + px(18.0)) as f32, ty, c.text, right);
                            let first = st.said.lines().next().unwrap_or("");
                            let shown = if st.ok.is_none() { "testing…" } else { first };
                            self.canvas.text_fit(&mut self.fonts.small, shown, vx, ty, right.x + right.w - px(12.0) - vx, if st.ok == Some(false) { c.text } else { c.faint }, right);
                            y += row_h;
                            if st.ok == Some(false) {
                                // How to fix it, a line or two.
                                for line in st.said.lines().skip(1).take(1) {
                                    let words: Vec<&str> = line.split(' ').collect();
                                    let mut cur = String::new();
                                    let room = right.x + right.w - px(14.0) - vx;
                                    for wd in words {
                                        let t = if cur.is_empty() { wd.to_string() } else { format!("{cur} {wd}") };
                                        if self.fonts.small.width(&t) > room && !cur.is_empty() {
                                            self.canvas.text(&mut self.fonts.small, &cur, vx as f32, y, c.dim, right);
                                            y += sh + px(5.0);
                                            cur = wd.to_string();
                                        } else {
                                            cur = t;
                                        }
                                    }
                                    self.canvas.text(&mut self.fonts.small, &cur, vx as f32, y, c.dim, right);
                                    y += sh + px(10.0);
                                }
                                let mut bx = vx;
                                if let Some(Fix::Run(label, cmd)) = &st.fix {
                                    bx = button(self, &mut hits, bx, y, label, HostHit::Fix(cmd.clone()), true);
                                }
                                if let Some(h) = &host {
                                    button(self, &mut hits, bx, y, "Test again", HostHit::Test(h.clone()), false);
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
                        self.canvas.text_fit(&mut self.fonts.small, said.lines().next().unwrap_or(""), x0, y + (row_h - sh) / 2, right.w - px(24.0), c.dim, right);
                        y += row_h;
                        if let Some(h) = &host {
                            let bx = button(self, &mut hits, x0, y, "Test", HostHit::Test(h.clone()), false);
                            if health == Health::Idle {
                                button(self, &mut hits, bx, y, "Connect now", HostHit::Do(Action::Reconnect(lit)), true);
                            }
                        }
                    }
                }
            }
        }
        if let Some(p) = &mut self.hosts {
            p.hits = hits;
        }
        self.damage.push(area);
    }
}
