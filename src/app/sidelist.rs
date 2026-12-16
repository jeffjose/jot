//! The sidebar with the workspaces as tabs: every terminal, in one view
//! ("my pick" on the Terminals boards of the "jot: not built yet" canvas),
//! so that thirty of them read. A field to find one; those that wait on
//! you; then each workspace a row, in the tabs' order, the one you are in
//! open, another opened by a click, its terminals' marks at its right
//! while folded (an agent's bright, a shell's dim); then those in no
//! window, folded, the same shells told once, the idle ones closed in a
//! click. It took the place of List, Recent and Projects, which were the
//! same rows in three orders.
//!
//! A terminal is named by what it is on: the name given it, else the title
//! its program set ("Plex podcasts NAS mount path") without the machine,
//! the folder and the project in front of it, else the program ("Claude"),
//! else "shell"; two of one name in a workspace are told apart by 1, 2.

use super::sidebar::{SideHit, SideTerm};
use super::*;
use std::path::Path;
use crate::canvas::icons;
use crate::field::{Outcome, TextField};

/// What the list is like now, kept by the window.
#[derive(Default)]
pub(super) struct SideList {
    pub find: TextField,
    /// The keys are the field's.
    pub typing: bool,
    /// Which of those found Enter goes to.
    pick: usize,
    /// Workspaces opened or folded by hand (by id), but for the one you go
    /// into, which opens.
    open: HashMap<u64, bool>,
    /// The workspace last drawn as the one you are in.
    was: u64,
    /// Workspaces a machine's session holds, opened in the list: by the
    /// machine and their first terminal.
    held: std::collections::HashSet<(usize, u64)>,
    /// The roamer's row folded by hand.
    roam_folded: bool,
    /// Those found, as last drawn.
    found: Vec<SideHit>,
}

/// A program that works for you, not a shell or a command: its mark bright.
fn agent(mark: Option<char>) -> Option<&'static str> {
    match mark? {
        icons::PROG_CLAUDE => Some("Claude"),
        icons::PROG_OPENAI => Some("Codex"),
        icons::PROG_GEMINI => Some("Gemini"),
        icons::PROG_AGY => Some("agy"),
        _ => None,
    }
}

/// What a title says beyond where it is: "woodwind > hotshot > merge" is
/// "merge" in hotshot on woodwind. None when it says no more than that.
/// `known`: the machine, the folder, the project, the program.
pub(super) fn own_words(title: &str, known: &[&str]) -> Option<String> {
    let told = |w: &str| w.is_empty() || w.starts_with('~') || w.starts_with('/') || known.iter().any(|k| !k.is_empty() && k.eq_ignore_ascii_case(w));
    let parts: Vec<&str> = title.split(['>', '›']).map(str::trim).skip_while(|w| told(w)).collect();
    let rest = parts.join(" > ");
    // ("jot: claude", as a shell titles it.)
    let rest = match rest.split_once(": ") {
        Some((a, b)) if told(a.trim()) => b.trim().to_string(),
        _ => rest,
    };
    (!told(&rest)).then_some(rest)
}

/// Names told apart where they stand twice: "Claude 1", "Claude 2".
fn number(names: &mut [String]) {
    let was = names.to_vec();
    for (i, n) in names.iter_mut().enumerate() {
        if was.iter().filter(|o| **o == was[i]).count() > 1 {
            let at = was[..i].iter().filter(|o| **o == was[i]).count() + 1;
            *n = format!("{n} {at}");
        }
    }
}

/// Where `typed` is in `text`, whatever its case: from which character, how
/// many.
fn found_in(text: &str, typed: &str) -> Option<(usize, usize)> {
    let low = |s: &str| s.chars().map(|c| c.to_lowercase().next().unwrap_or(c)).collect::<Vec<char>>();
    let (t, q) = (low(text), low(typed));
    if q.is_empty() || q.len() > t.len() {
        return None;
    }
    (0..=t.len() - q.len()).find(|&i| t[i..i + q.len()] == q[..]).map(|i| (i, q.len()))
}

/// A terminal as its row says it.
struct Named {
    t: SideTerm,
    name: String,
    /// Its folder, where it is not its workspace's.
    sub: String,
    waits: bool,
}

impl Named {
    fn hit(&self) -> SideHit {
        self.t.pane.map_or(SideHit::Free(self.t.k, self.t.sid), SideHit::Pane)
    }

    fn icon(&self) -> char {
        self.t.prog.unwrap_or(if self.t.status == 1 { icons::PLAY } else { icons::TERMINAL })
    }
}

/// A workspace a machine's session holds, as its row says it.
struct HeldWs {
    i: usize,
    first: u64,
    name: String,
    color: u32,
    mark: char,
    far: bool,
}

/// A row of the list, from the top.
enum Line {
    Gap(f32),
    Head(String, String),
    /// Another machine, by its place: how many workspaces, terminals.
    Machine { k: usize, ws: usize, n: usize },
    Workspace { wi: usize, open: bool, marks: Vec<(char, bool)> },
    /// One the machine's session holds that no pane here shows: its place
    /// in the listing, its first terminal, its name, color and mark; shown
    /// in another window (the phone, a browser).
    Held { k: usize, first: u64, name: String, color: u32, mark: char, open: bool, far: bool, marks: Vec<(char, bool)> },
    /// A terminal, its workspace's name at its right where it is not under
    /// it.
    Term { at: usize, under: bool, end: String },
    /// A quiet line under a head with nothing under it.
    Empty(&'static str),
    /// The roamer's row: opened or folded, its terminals' marks.
    Roamer { open: bool, marks: Vec<(char, bool)> },
    /// Machine `k`'s Quake, not open here: its quake window's terminals, how
    /// many; a click shows them here.
    Quake { k: usize, i: usize, n: usize },
    /// The same shells, once: the first of them, how many.
    Twins { at: usize, n: usize },
    CloseIdle(usize),
}

impl App {
    /// The folder a terminal is in, by its last name ("~" at home).
    fn side_folder(&self, t: &SideTerm) -> String {
        let cwd = match t.pane.and_then(|p| self.panes.get(&p)) {
            Some(p) => p.pty.cwd().map(|c| crate::persist::shorten(&c)),
            None => self.machines.get(t.k).and_then(|m| m.procs.get(&t.sid)).map(|(_, _, cwd)| crate::persist::shorten(Path::new(cwd))),
        };
        let cwd = cwd.unwrap_or_default();
        cwd.trim_end_matches('/').rsplit('/').next().unwrap_or("").to_string()
    }

    /// Every terminal's mark, its name as the sidebar says it ("Claude 2"),
    /// and its workspace's, by its base id: for the heads and the chips of
    /// Notes and To-do (tools/scope.rs).
    pub(super) fn names_fresh(&mut self) {
        let of = |n: &Named| {
            let ws = n.t.ws.and_then(|wi| self.workspaces.get(wi)).map(|w| w.name.clone());
            ws.unwrap_or_else(|| if n.t.pane.is_some() { "Roamer".into() } else { String::new() })
        };
        self.owner_names = self.side_named().iter().map(|n| (crate::mux::app_id(n.t.k, n.t.sid), (n.icon(), n.name.clone(), of(n)))).collect();
    }

    /// Every terminal, named by what it is on.
    fn side_named(&self) -> Vec<Named> {
        let waiting: Vec<PaneId> = self.activity().iter().filter(|d| d.state == 3).map(|d| d.id).collect();
        let host = crate::mux::this_machine();
        let mut out: Vec<Named> = self
            .side_terminals()
            .into_iter()
            .map(|t| {
                let folder = self.side_folder(&t);
                let project = t.project.as_ref().map(|p| p.name.clone()).unwrap_or_default();
                let machine = self.machines.get(t.k).and_then(|m| m.host.clone()).unwrap_or_else(|| host.clone());
                let runs = t.cmd.as_deref().map(super::commands::without_cd).unwrap_or("").to_string();
                let first = runs.split_whitespace().next().map(|w| w.rsplit('/').next().unwrap_or(w).to_string()).unwrap_or_default();
                let kind = agent(t.prog);
                let known = [machine.as_str(), folder.as_str(), project.as_str(), first.as_str(), kind.unwrap_or("")];
                let given = self.given_name(t.k, t.sid);
                let name = match (&given, kind) {
                    (Some(g), _) => own_words(g, &known).unwrap_or_else(|| g.trim().to_string()),
                    (None, Some(kind)) => own_words(&t.label, &known).unwrap_or_else(|| kind.to_string()),
                    (None, None) if t.status == 1 => {
                        let word = runs.split_whitespace().nth(1).filter(|w| !w.starts_with('-') && !first.is_empty());
                        match word {
                            Some(w) => format!("{first} {w}"),
                            None if !first.is_empty() => first.clone(),
                            None => t.label.clone(),
                        }
                    }
                    _ => "shell".to_string(),
                };
                let place = if project.is_empty() { folder } else { project };
                let sub = match t.ws.and_then(|wi| self.workspaces.get(wi)) {
                    Some(ws) if ws.name.eq_ignore_ascii_case(&place) => String::new(),
                    _ => place,
                };
                let waits = t.pane.is_some_and(|p| waiting.contains(&p));
                Named { t, name, sub, waits }
            })
            .collect();
        // Told apart within a workspace (or among those in none).
        let mut by: HashMap<Option<usize>, Vec<usize>> = HashMap::new();
        for (i, n) in out.iter().enumerate() {
            if n.t.ws.is_some() {
                by.entry(n.t.ws).or_default().push(i);
            }
        }
        for at in by.values() {
            let mut names: Vec<String> = at.iter().map(|&i| format!("{}\0{}", out[i].name, out[i].sub)).collect();
            let was = names.clone();
            number(&mut names);
            for (j, &i) in at.iter().enumerate() {
                out[i].name.push_str(&names[j][was[j].len()..]);
            }
        }
        out
    }

    /// Every terminal's name and folder, as the sidebar says them.
    pub(super) fn said_names(&self) -> HashMap<(usize, u64), (String, String)> {
        self.side_named().into_iter().map(|n| ((n.t.k, n.t.sid), (n.name, n.sub))).collect()
    }

    /// The rows, top to bottom, of `terms`.
    fn side_lines(&mut self, terms: &[Named]) -> Vec<Line> {
        let name_of = |app: &App, n: &Named| n.t.ws.and_then(|wi| app.workspaces.get(wi)).map(|w| w.name.clone()).unwrap_or_default();
        let typed = self.side_list.find.string().trim().to_string();
        let mut out = Vec::new();
        if !typed.is_empty() {
            let hits: Vec<usize> = (0..terms.len()).filter(|&i| [&terms[i].name, &terms[i].sub, &name_of(self, &terms[i])].iter().any(|s| found_in(s, &typed).is_some())).collect();
            out.push(Line::Head(if hits.is_empty() { "None found".into() } else { format!("{} found", hits.len()) }, String::new()));
            out.extend(hits.into_iter().map(|at| {
                let ws = name_of(self, &terms[at]);
                Line::Term { at, under: false, end: if ws.is_empty() { terms[at].sub.clone() } else { ws } }
            }));
            return out;
        }
        // Gone into, a workspace opens, and the one left folds, whatever was
        // done to either by hand.
        let cur = self.ws().id;
        if self.side_list.was != cur {
            let was = std::mem::replace(&mut self.side_list.was, cur);
            self.side_list.open.remove(&was);
            self.side_list.open.remove(&cur);
        }
        let waits: Vec<usize> = (0..terms.len()).filter(|&i| terms[i].waits).collect();
        if !waits.is_empty() {
            out.push(Line::Head("Needs you".into(), waits.len().to_string()));
            out.extend(waits.into_iter().map(|at| Line::Term { at, under: false, end: name_of(self, &terms[at]) }));
            out.push(Line::Gap(10.0));
        }
        // The roamer's: of no workspace, over them all.
        let roams: Vec<usize> = (0..terms.len()).filter(|&i| terms[i].t.ws.is_none() && terms[i].t.pane.is_some_and(|p| self.roam_holds(p))).collect();
        // A row of its own as Quake's, the pin its mark (as on its first
        // pane's header), in no section: it is over every workspace and
        // machine ("Sidebar · Roamer" on the "jot: left panel" canvas).
        if !roams.is_empty() {
            let open = !self.side_list.roam_folded;
            let marks = roams.iter().map(|&i| (terms[i].icon(), agent(terms[i].t.prog).is_some())).collect();
            out.push(Line::Roamer { open, marks });
            if open {
                out.extend(roams.into_iter().map(|at| Line::Term { at, under: true, end: String::new() }));
            }
            out.push(Line::Gap(10.0));
        }
        // One shape on every machine (the "jot: left panel" canvas, the
        // user's pick 2026-12-16): the machine the tabs show, its
        // workspaces, then its terminals in none (Unsorted); the other
        // machines a row each at the foot.
        let shown = self.foot_machine();
        let mut mine: Vec<usize> = (0..self.workspaces.len()).filter(|wi| self.ws_machine(*wi) == shown).collect();
        // Quake first: this window's view of it, else the session's.
        mine.sort_by_key(|wi| !self.is_quake_dot(&super::foot::FootDot::Here(*wi)));
        let quake = self.machine_set(shown).into_iter().find_map(|(d, ..)| match d {
            super::foot::FootDot::There(m, i) if self.is_quake_dot(&d) => Some((m, i)),
            _ => None,
        });
        let held = self.held_workspaces(shown);
        out.push(Line::Head("Workspaces".into(), (mine.len() + held.len() + usize::from(quake.is_some())).to_string()));
        if let Some((m, i)) = quake {
            let n = self.machines.get(m).and_then(|x| x.listing.get(i)).map_or(0, |l| l.panes.len());
            out.push(Line::Quake { k: m, i, n });
        }
        for wi in mine {
            let id = self.workspaces[wi].id;
            let open = self.side_list.open.get(&id).copied().unwrap_or(wi == self.current);
            let own: Vec<usize> = (0..terms.len()).filter(|&i| terms[i].t.ws == Some(wi)).collect();
            let marks = own.iter().map(|&i| (terms[i].icon(), agent(terms[i].t.prog).is_some())).collect();
            out.push(Line::Workspace { wi, open, marks });
            if open {
                out.extend(own.into_iter().map(|at| Line::Term { at, under: true, end: String::new() }));
            }
        }
        // Those its session holds that no pane here shows, as their tabs.
        for h in held {
            let panes = self.machines[shown].listing.get(h.i).map(|l| l.panes.clone()).unwrap_or_default();
            let own: Vec<usize> = panes.iter().filter_map(|s| (0..terms.len()).find(|&i| terms[i].t.pane.is_none() && (terms[i].t.k, terms[i].t.sid) == (shown, *s))).collect();
            let open = self.side_list.held.contains(&(shown, h.first));
            let marks = own.iter().map(|&i| (terms[i].icon(), agent(terms[i].t.prog).is_some())).collect();
            out.push(Line::Held { k: shown, first: h.first, name: h.name, color: h.color, mark: h.mark, open, far: h.far, marks });
            if open {
                out.extend(own.into_iter().map(|at| Line::Term { at, under: true, end: String::new() }));
            }
        }
        // Its terminals in no workspace at all.
        let loose = self.unsorted(shown);
        let own: Vec<usize> = (0..terms.len()).filter(|&i| terms[i].t.pane.is_none() && loose.contains(&(terms[i].t.k, terms[i].t.sid))).collect();
        out.push(Line::Gap(10.0));
        out.push(Line::Head("Unsorted".into(), own.len().to_string()));
        if own.is_empty() {
            out.push(Line::Empty("None"));
        }
        let idle = |i: usize| terms[i].t.status != 1 && terms[i].name == "shell";
        let mut told: Vec<usize> = Vec::new();
        for &at in &own {
            if told.contains(&at) {
                continue;
            }
            let same: Vec<usize> = own.iter().copied().filter(|&o| idle(at) && idle(o) && terms[o].sub == terms[at].sub).collect();
            if same.len() > 1 {
                out.push(Line::Twins { at, n: same.len() });
                told.extend(same);
            } else {
                out.push(Line::Term { at, under: true, end: String::new() });
            }
        }
        let n = own.iter().filter(|&&i| idle(i)).count();
        if n > 1 {
            out.push(Line::CloseIdle(n));
        }
        // The other machines: a row each, a click goes there.
        let others: Vec<usize> = self.foot_machines().into_iter().filter(|&k| k != shown).collect();
        if !others.is_empty() {
            out.push(Line::Gap(10.0));
            out.push(Line::Head("Other machines".into(), String::new()));
            for k in others {
                let ws = self.machine_set(k).len();
                let n = terms.iter().filter(|t| t.t.k == k).count();
                out.push(Line::Machine { k, ws, n });
            }
        }
        out
    }

    /// Machine `k`'s workspaces its session holds that no pane here shows,
    /// in the tabs' order, those other windows show (the phone, a browser)
    /// after them; not Quake, which has its own row.
    fn held_workspaces(&self, k: usize) -> Vec<HeldWs> {
        use super::foot::FootDot;
        let Some(m) = self.machines.get(k) else { return Vec::new() };
        let here: std::collections::HashSet<(usize, u64)> = self.panes.keys().map(|id| crate::mux::split_id(*id)).collect();
        let shown = |i: usize| m.listing.get(i).is_some_and(|l| !l.panes.is_empty() && l.panes.iter().all(|s| here.contains(&(k, *s))));
        let mut set = self.machine_set(k);
        // Those in another window: the tabs leave them out.
        let far: Vec<usize> = m.listing.iter().zip(&m.listing_meta).enumerate().filter(|(_, (l, meta))| meta.valid && l.label.is_empty() && l.elsewhere && !meta.is_quake).map(|(i, _)| i).collect();
        if !far.is_empty() {
            let mut named: Vec<(&str, Option<&str>)> = self.workspaces.iter().map(|w| (w.name.as_str(), w.accent.as_deref())).collect();
            let from = named.len();
            named.extend(far.iter().map(|&i| (m.listing_meta[i].name.as_str(), m.listing_meta[i].accent.as_deref())));
            let colors = crate::theme::workspace_accents(&named, self.accent, self.config.workspace_colors);
            for (j, &i) in far.iter().enumerate() {
                let name = if m.listing_meta[i].name.is_empty() { "workspace".to_string() } else { m.listing_meta[i].name.clone() };
                set.push((FootDot::There(k, i), name, colors.get(from + j).map_or(self.accent, |c| c.0)));
            }
        }
        let marks = self.set_marks(&set);
        set.iter()
            .enumerate()
            .filter_map(|(j, (d, name, color))| match d {
                FootDot::There(_, i) if !self.is_quake_dot(d) && !shown(*i) => {
                    let l = m.listing.get(*i)?;
                    Some(HeldWs { i: *i, first: *l.panes.first()?, name: name.clone(), color: *color, mark: marks.get(j).copied().unwrap_or(icons::TERMINAL), far: l.elsewhere })
                }
                _ => None,
            })
            .collect()
    }

    /// Machine `k`'s terminals in no workspace: in none this window has nor
    /// any its session holds (Quake's are in one).
    fn unsorted(&self, k: usize) -> std::collections::HashSet<(usize, u64)> {
        let Some(m) = self.machines.get(k) else { return Default::default() };
        let in_one: std::collections::HashSet<u64> = m.listing.iter().filter(|l| l.label.is_empty()).flat_map(|l| l.panes.iter().copied()).collect();
        self.free_terminals().into_iter().filter(|f| f.k == k && !in_one.contains(&f.sid)).map(|f| (f.k, f.sid)).collect()
    }

    /// The workspace machine `k`'s session holds with terminal `sid` in it,
    /// by its place in the listing: not Quake's.
    fn held_with(&self, k: usize, sid: u64) -> Option<usize> {
        let m = self.machines.get(k)?;
        m.listing.iter().zip(&m.listing_meta).position(|(l, meta)| meta.valid && l.label.is_empty() && !l.elsewhere && !meta.is_quake && l.panes.contains(&sid))
    }

    /// The list drawn, from `top` down to `bottom`: the field, then the rows,
    /// which scroll by the pixel.
    #[allow(clippy::too_many_lines)]
    pub(super) fn draw_side_list(&mut self, top: i32, bottom: i32, w: i32, clip: Rect, focus_fill: u32, hover: u32) {
        let c = self.cur_theme.chrome();
        let scale = self.scale;
        let px = |v: f32| (v * scale).round() as i32;
        let (nh, dh) = (self.fonts.side.height, self.fonts.side_small.height);
        let pad = px(8.0);
        let inner_w = w - 2 * pad;
        // The field.
        let typing = self.side_list.typing;
        let find = self.side_list.find.clone();
        let f = Rect { x: pad, y: top, w: inner_w, h: px(30.0) };
        self.canvas.round_fill(f, px(6.0), mix(c.side, c.text, if typing || self.side_lit == Some(SideHit::Find) { 12 } else { 8 }), 255);
        if typing {
            self.canvas.ring(f, px(6.0), 1, mix(c.side, c.text, 60));
        }
        let ib = px(14.0);
        self.canvas.icon_in(icons::SEARCH, Rect { x: f.x + px(8.0), y: f.y, w: ib, h: f.h }, ib, c.dim);
        let fx = f.x + px(8.0) + ib + px(8.0);
        let fy = f.y + (f.h - nh) / 2;
        if find.text.is_empty() && !typing {
            self.canvas.text(&mut self.fonts.side, "Find a terminal", fx as f32, fy, c.dim, f);
        } else {
            find.draw(&mut self.canvas, &mut self.fonts.side, fx, fy, c.text, mix(c.side, c.text, 60), typing, f);
        }
        self.side_hits.push((f, SideHit::Find));

        let terms = self.side_named();
        let lines = self.side_lines(&terms);
        let typed = find.string().trim().to_string();
        // Each workspace's color and mark, as its tab has them.
        let mut look: HashMap<usize, (u32, Option<char>)> = HashMap::new();
        for k in 0..self.machines.len() {
            let set = self.machine_set(k);
            let marks = self.set_marks(&set);
            for (i, (d, _, color)) in set.iter().enumerate() {
                if let super::foot::FootDot::Here(wi) = d {
                    look.insert(*wi, (*color, marks.get(i).copied()));
                }
            }
        }
        let focus = self.focused().map(crate::mux::base_id);
        let list_top = top + f.h + px(8.0);
        let row_h = nh + px(10.0);
        let room = Rect { x: 0, y: list_top, w: w - 1, h: (bottom - list_top).max(0) };
        let clip_rows = self.side_clip_begin(room);
        let mut y = list_top - self.side_scroll;
        let lit = self.side_lit;
        let (quiet, warn) = (mix(c.side, c.dim, 150), 0xF0B43C);
        let mut found = Vec::new();
        let picked = self.side_list.pick;
        let mut nth = 0;
        for line in &lines {
            let h = match line {
                Line::Gap(v) => {
                    y += px(*v);
                    continue;
                }
                _ => row_h,
            };
            let row = Rect { x: pad, y, w: inner_w, h };
            let seen = y + h > list_top && y < bottom;
            y += h;
            if let Line::Term { at, .. } = line {
                if !typed.is_empty() {
                    found.push(terms[*at].hit());
                    nth += 1;
                }
            }
            if !seen {
                continue;
            }
            let (ty, sy) = (row.y + (h - nh) / 2, row.y + (h - dh) / 2);
            // A fold's row: its chevron, its mark; where its name goes.
            let chevron = |app: &mut App, open: bool| {
                let s = px(10.0);
                app.canvas.icon_in(if open { icons::CHEVRON_DOWN } else { icons::CHEVRON_RIGHT }, Rect { x: row.x + px(2.0), y: row.y, w: s, h }, s, quiet);
            };
            let mark_at = |x: i32, s: i32| Rect { x, y: row.y + (h - s) / 2, w: s, h: s };
            match line {
                Line::Gap(_) => {}
                Line::Head(words, n) => {
                    self.canvas.text(&mut self.fonts.side_small, words, (row.x + px(8.0)) as f32, sy, c.dim, clip);
                    let nw = self.fonts.side_small.width(n);
                    self.canvas.text(&mut self.fonts.side_small, n, (row.x + row.w - px(8.0) - nw) as f32, sy, c.dim, clip);
                }
                Line::Machine { k, ws, n } => {
                    let hit = SideHit::GoMachine(*k);
                    let cog_hit = SideHit::MachineCog(*k);
                    let near = lit == Some(hit) || lit == Some(cog_hit);
                    if near {
                        self.canvas.round_fill(row, px(6.0), hover, 255);
                    }
                    self.side_hits.push((row, hit));
                    // Its icon in its color, its name in the list's ink: no
                    // chip in a list ("jot: left panel" canvas, Place-4).
                    let s = px(14.0);
                    let (mark, tint) = self.machine_mark(*k);
                    self.canvas.icon_in(mark, mark_at(row.x + px(16.0), s), s, tint.unwrap_or(c.dim));
                    let name = self.machine_name(*k);
                    let mut right = row.x + row.w - px(8.0);
                    if near {
                        // Under the pointer: its settings, where the dot was.
                        let b = Rect { x: row.x + row.w - px(26.0), y: row.y + (h - px(22.0)) / 2, w: px(24.0), h: px(22.0) };
                        let on = lit == Some(cog_hit);
                        if on {
                            self.canvas.round_fill(b, px(5.0), mix(c.side, c.text, 24), 255);
                        }
                        self.canvas.icon_in(icons::SETTINGS, b, px(14.0), if on { c.text } else { c.dim });
                        self.side_hits.push((b, cog_hit));
                        right = b.x - px(4.0);
                    } else if *k > 0 {
                        let d = px(7.0);
                        right -= d;
                        let up = self.machines[*k].client.connected();
                        self.canvas.round_fill(mark_at(right, d), d / 2, if up { 0x3DBB7E } else { 0xF0B43C }, 255);
                        right -= px(8.0);
                    }
                    let what = format!("{ws} · {n}");
                    let ww = self.fonts.side_small.width(&what);
                    right -= ww;
                    self.canvas.text(&mut self.fonts.side_small, &what, right as f32, sy, c.dim, clip);
                    let x = row.x + px(38.0);
                    self.canvas.text_fit(&mut self.fonts.side, &name, x, ty, (right - px(8.0) - x).max(0), mix(c.dim, c.text, 150), clip);
                }
                Line::Empty(words) => {
                    self.canvas.text_fit(&mut self.fonts.side_small, words, row.x + px(38.0), sy, row.w - px(46.0), quiet, clip);
                }
                Line::Held { k, first, name, color, mark, open, far, marks } => {
                    let hit = SideHit::FoldHeld(*k, *first);
                    if lit == Some(hit) {
                        self.canvas.round_fill(row, px(6.0), hover, 255);
                    }
                    self.side_hits.push((row, hit));
                    chevron(self, *open);
                    self.glass_tile(mark_at(row.x + px(16.0), px(14.0)), *color, Some(*mark));
                    let mut right = row.x + row.w - px(8.0);
                    let s = px(12.0);
                    if !*open {
                        let more = marks.len().saturating_sub(6);
                        if more > 0 {
                            let words = format!("+{more}");
                            right -= self.fonts.side_small.width(&words);
                            self.canvas.text(&mut self.fonts.side_small, &words, right as f32, sy, c.dim, clip);
                            right -= px(4.0);
                        }
                        for (icon, bright) in marks.iter().take(6).rev() {
                            right -= s;
                            self.canvas.icon_in(*icon, mark_at(right, s), s, if *bright { c.dim } else { mix(c.side, c.dim, 110) });
                            right -= px(4.0);
                        }
                    }
                    // Shown in another window: a mark for it, the rest as
                    // any other.
                    if *far {
                        right -= s + px(2.0);
                        self.canvas.icon_in(icons::EYE, mark_at(right, s), s, c.dim);
                        right -= px(4.0);
                    }
                    let x = row.x + px(38.0);
                    self.canvas.text_fit(&mut self.fonts.side, name, x, ty, (right - px(4.0) - x).max(0), mix(c.dim, c.text, 150), clip);
                }
                Line::Workspace { wi, open, marks } => {
                    let Some((id, name)) = self.workspaces.get(*wi).map(|w| (w.id, w.name.clone())) else { continue };
                    let hit = SideHit::FoldWs(id);
                    let k = self.ws_machine(*wi);
                    let here = *wi == self.current;
                    let near = lit == Some(hit) || (here && lit == Some(SideHit::NewTerminal(k)));
                    if near {
                        self.canvas.round_fill(row, px(6.0), hover, 255);
                    }
                    self.side_hits.push((row, hit));
                    chevron(self, *open);
                    let (color, mark) = look.get(wi).copied().unwrap_or((self.cur_accent, None));
                    let quake = self.is_quake_dot(&super::foot::FootDot::Here(*wi));
                    if quake {
                        self.canvas.icon_in(icons::QUAKE, mark_at(row.x + px(16.0), px(14.0)), px(14.0), if here { c.text } else { c.dim });
                    } else {
                        self.glass_tile(mark_at(row.x + px(16.0), px(14.0)), color, mark);
                    }
                    let name = if quake { "Quake".to_string() } else { name };
                    let mut right = row.x + row.w - px(8.0);
                    if here && near {
                        // A new terminal in the one you are in.
                        let b = Rect { x: row.x + row.w - px(26.0), y: row.y + (h - px(22.0)) / 2, w: px(24.0), h: px(22.0) };
                        let on = lit == Some(SideHit::NewTerminal(k));
                        if on {
                            self.canvas.round_fill(b, px(5.0), mix(c.side, c.text, 24), 255);
                        }
                        self.canvas.icon_in(icons::PLUS, b, px(14.0), if on { c.text } else { c.dim });
                        self.side_hits.push((b, SideHit::NewTerminal(k)));
                        right = b.x - px(4.0);
                    } else if !*open {
                        // Its terminals, a mark each; past six, how many more.
                        let s = px(12.0);
                        let more = marks.len().saturating_sub(6);
                        if more > 0 {
                            let words = format!("+{more}");
                            right -= self.fonts.side_small.width(&words);
                            self.canvas.text(&mut self.fonts.side_small, &words, right as f32, sy, c.dim, clip);
                            right -= px(4.0);
                        }
                        for (icon, bright) in marks.iter().take(6).rev() {
                            right -= s;
                            self.canvas.icon_in(*icon, mark_at(right, s), s, if *bright { c.dim } else { mix(c.side, c.dim, 110) });
                            right -= px(4.0);
                        }
                    }
                    let x = row.x + px(38.0);
                    if self.draw_inline(super::inline::Target::Workspace(id), x, ty, (right - x).max(0), true, clip).is_none() {
                        self.canvas.text_fit(&mut self.fonts.side, &name, x, ty, (right - px(4.0) - x).max(0), if here { c.text } else { mix(c.dim, c.text, 150) }, clip);
                    }
                }
                Line::Term { at, under, end } => {
                    let n = &terms[*at];
                    let hit = n.hit();
                    let kill = SideHit::Kill(n.t.k, n.t.sid);
                    let chosen = !typed.is_empty() && nth - 1 == picked;
                    if n.t.here && n.t.pane.map(crate::mux::base_id) == focus && focus.is_some() && typed.is_empty() && *under {
                        self.canvas.round_fill(row, px(6.0), focus_fill, 255);
                    } else if lit == Some(hit) || lit == Some(kill) || chosen {
                        self.canvas.round_fill(row, px(6.0), if chosen { focus_fill } else { hover }, 255);
                    }
                    self.side_hits.push((row, hit));
                    let focused = n.t.here && n.t.pane.map(crate::mux::base_id) == focus;
                    let s = px(14.0);
                    let x0 = row.x + px(if *under { 30.0 } else { 8.0 });
                    let tone = if n.waits { warn } else if focused { c.text } else if agent(n.t.prog).is_some() { c.dim } else { quiet };
                    self.canvas.icon_in(n.icon(), mark_at(x0, s), s, tone);
                    let mut right = row.x + row.w - px(8.0);
                    // Under the pointer: × ends it (asked first when it runs
                    // a command).
                    if lit == Some(hit) || lit == Some(kill) {
                        let b = Rect { x: row.x + row.w - px(26.0), y: row.y + (h - px(20.0)) / 2, w: px(22.0), h: px(20.0) };
                        let on = lit == Some(kill);
                        if on {
                            self.canvas.round_fill(b, px(4.0), mix(c.side, c.text, 30), 255);
                        }
                        self.canvas.icon_in(icons::CLOSE, b, px(12.0), if on { c.text } else { c.dim });
                        self.side_hits.push((b, kill));
                        right = b.x - px(4.0);
                    }
                    let x = x0 + s + px(8.0);
                    if *under && self.draw_inline(super::inline::Target::Terminal(n.t.k, n.t.sid), x, ty, (right - x).max(0), true, clip).is_some() {
                        continue;
                    }
                    // Where it is, at the right, up to two fifths of the row.
                    if !end.is_empty() {
                        let ew = self.fonts.side_small.width(end).min((right - x) * 2 / 5);
                        let ex = right - ew;
                        self.mark_found(end, &typed, ex, row, ew, true);
                        self.canvas.text_fit(&mut self.fonts.side_small, end, ex, sy, ew, c.dim, clip);
                        right = ex - px(8.0);
                    }
                    let ink = if focused { c.text } else if n.t.pane.is_some() { mix(c.dim, c.text, 150) } else { c.dim };
                    self.mark_found(&n.name, &typed, x, row, right - x, false);
                    let after = self.canvas.text_fit(&mut self.fonts.side, &n.name, x, ty, (right - x).max(0), ink, clip) + px(8.0);
                    if *under && !n.sub.is_empty() && right > after + px(16.0) {
                        self.canvas.text_fit(&mut self.fonts.side_small, &n.sub, after, sy, right - after, quiet, clip);
                    }
                }
                Line::Roamer { open, marks } => {
                    let hit = SideHit::FoldRoamer;
                    if lit == Some(hit) {
                        self.canvas.round_fill(row, px(6.0), hover, 255);
                    }
                    self.side_hits.push((row, hit));
                    chevron(self, *open);
                    self.canvas.icon_in(icons::PIN, mark_at(row.x + px(16.0), px(14.0)), px(14.0), c.dim);
                    let mut right = row.x + row.w - px(8.0);
                    if !*open {
                        // Its terminals, a mark each; past six, how many more.
                        let s = px(12.0);
                        let more = marks.len().saturating_sub(6);
                        if more > 0 {
                            let words = format!("+{more}");
                            right -= self.fonts.side_small.width(&words);
                            self.canvas.text(&mut self.fonts.side_small, &words, right as f32, sy, c.dim, clip);
                            right -= px(4.0);
                        }
                        for (icon, bright) in marks.iter().take(6).rev() {
                            right -= s;
                            self.canvas.icon_in(*icon, mark_at(right, s), s, if *bright { c.dim } else { mix(c.side, c.dim, 110) });
                            right -= px(4.0);
                        }
                    }
                    let x = row.x + px(38.0);
                    self.canvas.text_fit(&mut self.fonts.side, "Roamer", x, ty, (right - px(4.0) - x).max(0), mix(c.dim, c.text, 150), clip);
                }
                Line::Quake { k, i, n } => {
                    let hit = SideHit::Workspace(super::foot::FootDot::There(*k, *i));
                    if lit == Some(hit) {
                        self.canvas.round_fill(row, px(6.0), hover, 255);
                    }
                    self.side_hits.push((row, hit));
                    chevron(self, false);
                    self.canvas.icon_in(icons::QUAKE, mark_at(row.x + px(16.0), px(14.0)), px(14.0), c.dim);
                    self.canvas.text(&mut self.fonts.side, "Quake", (row.x + px(38.0)) as f32, ty, mix(c.dim, c.text, 150), clip);
                    let n = n.to_string();
                    let nw = self.fonts.side_small.width(&n);
                    self.canvas.text(&mut self.fonts.side_small, &n, (row.x + row.w - px(8.0) - nw) as f32, sy, c.dim, clip);
                }
                Line::Twins { at, n } => {
                    let t = &terms[*at];
                    let hit = t.hit();
                    if lit == Some(hit) {
                        self.canvas.round_fill(row, px(6.0), hover, 255);
                    }
                    self.side_hits.push((row, hit));
                    let s = px(14.0);
                    self.canvas.icon_in(icons::TERMINAL, mark_at(row.x + px(30.0), s), s, quiet);
                    let x = self.canvas.text(&mut self.fonts.side, &format!("{n} shells"), (row.x + px(52.0)) as f32, ty, c.dim, clip) + px(8.0);
                    self.canvas.text_fit(&mut self.fonts.side_small, &t.sub, x, sy, (row.x + row.w - px(8.0) - x).max(0), quiet, clip);
                }
                Line::CloseIdle(n) => {
                    let hit = SideHit::CloseIdle;
                    let on = lit == Some(hit);
                    if on {
                        self.canvas.round_fill(row, px(6.0), hover, 255);
                    }
                    self.side_hits.push((row, hit));
                    let s = px(13.0);
                    let ink = if on { c.text } else { c.dim };
                    self.canvas.icon_in(icons::TRASH, mark_at(row.x + px(30.0), s), s, ink);
                    self.canvas.text(&mut self.fonts.side, &format!("Close {n} idle shells"), (row.x + px(52.0)) as f32, ty, ink, clip);
                }
            }
        }
        self.side_list.found = found;
        self.side_clip_end(clip_rows);
        self.side_scrolled_to(y, bottom);
        self.side_scrollbar(false, list_top, bottom - list_top, w);
    }

    /// A light ground under what was typed, where `text` has it.
    fn mark_found(&mut self, text: &str, typed: &str, x: i32, row: Rect, room: i32, small: bool) {
        let Some((at, n)) = found_in(text, typed) else { return };
        let c = self.cur_theme.chrome();
        let font = if small { &mut self.fonts.side_small } else { &mut self.fonts.side };
        let (a, b): (String, String) = (text.chars().take(at).collect(), text.chars().skip(at).take(n).collect());
        let (ax, bw, fh) = (font.width(&a), font.width(&b), font.height);
        if ax >= room {
            return;
        }
        let r = Rect { x: x + ax, y: row.y + (row.h - fh) / 2 - 1, w: bw.min(room - ax), h: fh + 2 };
        self.canvas.round_fill(r, self.px(2.0), mix(c.side, c.text, 50), 255);
    }

    /// A key while the field has them: all are its, until Esc.
    pub(super) fn side_find_key(&mut self, event: &winit::event::KeyEvent) {
        let PhysicalKey::Code(code) = event.physical_key else { return };
        let mods = self.mods;
        match code {
            KeyCode::Escape => self.side_find_off(),
            KeyCode::Enter | KeyCode::NumpadEnter => {
                let hit = self.side_list.found.get(self.side_list.pick).copied();
                if let Some(hit) = hit {
                    self.side_find_off();
                    self.side_list_go(hit);
                }
            }
            KeyCode::ArrowUp | KeyCode::ArrowDown => {
                let n = self.side_list.found.len().max(1);
                let p = &mut self.side_list.pick;
                *p = if code == KeyCode::ArrowUp { (*p + n - 1) % n } else { (*p + 1) % n };
            }
            _ => {
                let pasted = if mods.control_key() && code == KeyCode::KeyV { self.clip_get(false) } else { None };
                let mut cut = None;
                if self.side_list.find.key(code, mods, event.text.as_deref(), &mut || pasted.clone(), &mut |s| cut = Some(s)) == Outcome::Changed {
                    self.side_list.pick = 0;
                    self.side_scroll = 0;
                }
                if let Some(s) = cut {
                    self.clip_set(s, false);
                }
            }
        }
        self.side_dirty = true;
        self.redraw();
    }

    /// The field left, and emptied.
    pub(super) fn side_find_off(&mut self) {
        if self.side_list.typing || !self.side_list.find.text.is_empty() {
            self.side_list.typing = false;
            self.side_list.find = TextField::default();
            self.side_list.pick = 0;
            self.side_dirty = true;
            self.redraw();
        }
    }

    /// A click on the list's own: the field, a fold, the idle shells.
    pub(super) fn side_list_click(&mut self, hit: SideHit) {
        match hit {
            SideHit::Find => self.side_list.typing = true,
            SideHit::FoldWs(id) => {
                // Its name clicked twice: renamed there.
                if self.inline_click(super::inline::Target::Workspace(id)) {
                    return;
                }
                let now = self.side_list.open.get(&id).copied().unwrap_or(self.ws().id == id);
                self.side_list.open.insert(id, !now);
            }
            SideHit::FoldRoamer => self.side_list.roam_folded = !self.side_list.roam_folded,
            SideHit::FoldHeld(k, first) => {
                if !self.side_list.held.remove(&(k, first)) {
                    self.side_list.held.insert((k, first));
                }
            }
            SideHit::CloseIdle => {
                use crate::palette::{Action, Item};
                let n = self.idle_loose().len();
                self.open_items_menu(vec![Some(Item { label: format!("Close {n} idle shells"), hint: String::new(), action: Action::CloseIdle })]);
            }
            _ => {}
        }
        self.side_dirty = true;
        self.redraw();
    }

    /// The shells Unsorted lists, on the machine shown, with nothing
    /// running and no name given (never one in a workspace).
    fn idle_loose(&self) -> Vec<(usize, u64)> {
        let loose = self.unsorted(self.foot_machine());
        self.free_terminals().into_iter().filter(|f| loose.contains(&(f.k, f.sid)) && !f.elsewhere && !f.running && self.given_name(f.k, f.sid).is_none()).map(|f| (f.k, f.sid)).collect()
    }

    /// Those ended.
    pub(super) fn close_idle(&mut self) {
        for (k, sid) in self.idle_loose() {
            self.kill_free(k, sid);
        }
    }

    /// A terminal's row clicked: gone to where it is, its workspace and all
    /// (it was shown in the pane you were in, over what was there); one in
    /// no window, beside the pane you are in. Ctrl: beside it, either.
    pub(super) fn side_list_go(&mut self, hit: SideHit) {
        let ctrl = self.mods.control_key();
        match hit {
            SideHit::Pane(id) if !ctrl => {
                let (k, sid) = crate::mux::split_id(id);
                if self.inline_click(super::inline::Target::Terminal(k, sid)) {
                    return;
                }
                self.go_pane(id);
            }
            // One of a workspace its machine holds: that workspace opened
            // here, as its tab does.
            SideHit::Free(k, sid) if !ctrl && self.held_with(k, sid).is_some() => {
                if let Some(i) = self.held_with(k, sid) {
                    self.open_listed(k, i);
                }
            }
            SideHit::Free(k, sid) => match self.focused() {
                Some(at) => self.take_terminal(k, sid, terminals::Place::Split(at, Dir::Across, false)),
                None => self.take_terminal(k, sid, terminals::Place::Beside),
            },
            hit => self.side_row_click(hit),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A title without what its row says already: real ones.
    #[test]
    fn a_title_says_what_it_is_on() {
        let at = |t: &str, folder: &str| own_words(t, &["woodwind", folder, folder, "claude", "Claude"]);
        assert_eq!(at("woodwind > hotshot > merge", "hotshot").as_deref(), Some("merge"));
        assert_eq!(at("jot  > displaybug", "jot").as_deref(), Some("displaybug"));
        assert_eq!(at("Plex podcasts NAS mount path", "stratechery").as_deref(), Some("Plex podcasts NAS mount path"));
        assert_eq!(at("Fix: the bell", "jot").as_deref(), Some("Fix: the bell"));
        for (t, f) in [("woodwind > gnubby", "gnubby"), ("jot: claude", "jot"), ("claude", "jot"), ("~/scripts/jot", "jot"), ("", "jot")] {
            assert_eq!(at(t, f), None, "{t}");
        }
    }

    #[test]
    fn two_of_one_name_are_numbered() {
        let mut v: Vec<String> = ["Claude", "merge", "Claude", "shell"].iter().map(|s| s.to_string()).collect();
        number(&mut v);
        assert_eq!(v, ["Claude 1", "merge", "Claude 2", "shell"]);
    }

    #[test]
    fn what_is_typed_is_found_whatever_its_case() {
        assert_eq!(found_in("Stratechery updates", "strat"), Some((0, 5)));
        assert_eq!(found_in("NVIDIA boot hang", "BOOT"), Some((7, 4)));
        assert_eq!(found_in("jot", "jots"), None);
        assert_eq!(found_in("jot", ""), None);
    }
}
