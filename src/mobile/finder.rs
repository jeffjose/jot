//! Ctrl K on the phone (Proposal 4 on the "jot: Android" canvas, the
//! user's pick 2026-12-16): the desktop's palette, not only a terminal
//! search. A tap on the app bar's title, or search on the list.
//!
//! Empty, a map: Commands · Workspaces · Output · Run as words under the
//! field (a phone's keyboard keeps > @ # $ a page away), then the agents
//! waiting, the terminals shown last, the workspaces by their marks, the
//! other machines, the folders worked in. Typed, every section at once,
//! the best of each. A scope (picked, or typed as > @ # $ first) narrows
//! it: Commands (this terminal's actions, the switches, places to go),
//! Workspaces, Output (lines any terminal printed), Run (a command, then
//! where it runs). Backspace on an empty field drops the scope.

use super::*;
use crate::canvas::{icons, mix};

/// What the field searches.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) enum Scope {
    #[default]
    All,
    Commands,
    Workspaces,
    Output,
    Run,
    /// Its name being typed, for the terminal shown.
    Rename,
}

impl Scope {
    fn word(self) -> &'static str {
        match self {
            Scope::All => "",
            Scope::Commands => "Commands",
            Scope::Workspaces => "Workspaces",
            Scope::Output => "Output",
            Scope::Run => "Run",
            Scope::Rename => "Rename",
        }
    }

    fn by_char(c: char) -> Option<Scope> {
        match c {
            '>' => Some(Scope::Commands),
            '@' => Some(Scope::Workspaces),
            '#' => Some(Scope::Output),
            '$' => Some(Scope::Run),
            _ => None,
        }
    }
}

/// What a row does, tapped (or the first, on Enter).
#[derive(Clone, PartialEq, Debug)]
pub(crate) enum Pick {
    Term(u64),
    /// A line terminal `0` printed: shown there.
    Line(u64, String),
    Workspace(usize),
    Machine(usize),
    /// A new terminal in this folder.
    Folder(String),
    Act(input::Act),
    Set(settings::SetHit),
    /// Asks first: tapped again, closes the terminal shown.
    Close,
    Rename,
    Machines,
    Scope(Scope),
    /// The command typed, run in the terminal shown, or in a new one here.
    RunHere(String),
    RunNew(String),
    /// A command from the history, put in the field.
    Fill(String),
}

/// How a row starts.
#[derive(Clone, Copy)]
enum Glyph {
    Icon(char),
    /// A workspace's mark, in its color.
    Mark(char, u32),
    /// A machine: its icon in its color (the app's way, the user 2026-12-16).
    Machine(char, u32),
}

struct Row {
    glyph: Glyph,
    line: String,
    under: String,
    /// Its line in the terminal's font: a command, a line of output.
    mono: bool,
    right: String,
    dot: Option<u32>,
    /// Red: Close, asked.
    warn: bool,
    pick: Pick,
}

struct Section {
    head: &'static str,
    rows: Vec<Row>,
    /// Its rows as a line of marks (the workspaces, nothing typed).
    marks: bool,
}

const WAITS: u32 = 0xF0B43C;
const BUSY: u32 = 0x3DDC84;

impl Mobile {
    pub(super) fn open_finder(&mut self) {
        self.query.clear();
        self.over_reset();
        self.scope = Scope::All;
        self.asked_close = false;
        self.finder.go(true);
        self.set_keyboard(true);
        self.dirty = true;
    }

    pub(super) fn close_finder(&mut self) {
        self.finder.go(false);
        self.set_keyboard(false);
        self.dirty = true;
    }

    /// The workspace a terminal is in, by name.
    fn workspace_of(&self, id: u64) -> String {
        self.workspaces.iter().find(|w| w.panes.contains(&id)).map(|w| w.name.clone()).unwrap_or_default()
    }

    /// Every terminal, the drawer's order, those in no workspace last.
    fn all_terms(&self) -> Vec<u64> {
        let mut all: Vec<u64> = self.workspaces.iter().flat_map(|w| w.panes.iter().copied()).filter(|p| self.terms.contains_key(p)).collect();
        let mut loose: Vec<u64> = self.terms.keys().copied().filter(|p| !all.contains(p)).collect();
        loose.sort();
        all.extend(loose);
        all
    }

    fn term_row(&self, id: u64) -> Row {
        let name = self.name_of(id);
        let ws = self.workspace_of(id);
        let under = if ws.is_empty() { self.folder_of(id) } else { format!("{ws} · {}", self.folder_of(id)) };
        let icon = if name.contains("claude") || name.contains("opus") { icons::PROG_CLAUDE } else { icons::TERMINAL };
        let dot = self.terms.get(&id).and_then(|t| if t.waits.is_some() { Some(WAITS) } else { t.busy.then_some(BUSY) });
        Row { glyph: Glyph::Icon(icon), line: name, under, mono: false, right: String::new(), dot, warn: false, pick: Pick::Term(id) }
    }

    fn workspace_row(&self, i: usize) -> Row {
        let w = &self.workspaces[i];
        let n = w.panes.iter().filter(|p| self.terms.contains_key(p)).count();
        let under = if n == 1 { "1 terminal".to_string() } else { format!("{n} terminals") };
        Row { glyph: Glyph::Mark(w.mark, w.tint), line: w.name.clone(), under, mono: false, right: String::new(), dot: None, warn: false, pick: Pick::Workspace(i) }
    }

    /// The folders the terminals are in, the one shown last first.
    fn folders(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let order: Vec<u64> = self.prefs.recent.iter().copied().chain(self.all_terms()).collect();
        for id in order {
            let f = self.folder_of(id);
            if !f.is_empty() && !out.contains(&f) {
                out.push(f);
            }
        }
        out
    }

    /// Commands scope: this terminal's actions, the switches, places.
    fn command_rows(&self) -> Vec<(&'static str, Row)> {
        let r = |icon: char, line: &str, right: String, pick: Pick| Row { glyph: Glyph::Icon(icon), line: line.to_string(), under: String::new(), mono: false, right, dot: None, warn: false, pick };
        let on = |b: bool| if b { "On".to_string() } else { "Off".to_string() };
        let mut out = Vec::new();
        if let Some(id) = self.current {
            let here = "THIS TERMINAL";
            out.push((here, r(icons::PENCIL, "Name this terminal…", String::new(), Pick::Rename)));
            out.push((here, r(icons::COPY, "Copy screen", String::new(), Pick::Act(input::Act::CopyScreen))));
            out.push((here, r(icons::CLIPBOARD, "Paste", String::new(), Pick::Act(input::Act::Paste))));
            out.push((here, r(icons::STOP, "Stop (Ctrl C)", String::new(), Pick::Act(input::Act::CtrlC))));
            out.push((here, r(icons::PLUS, "Larger text", String::new(), Pick::Act(input::Act::Larger))));
            out.push((here, r(icons::MINUS, "Smaller text", String::new(), Pick::Act(input::Act::Smaller))));
            out.push((here, r(icons::PLUS, "New terminal here", String::new(), Pick::Act(input::Act::NewTerminal))));
            let mut close = r(icons::CLOSE, "Close terminal", String::new(), Pick::Close);
            if self.asked_close {
                close.line = format!("Close {}? Tap again", self.name_of(id));
                close.warn = true;
            }
            out.push((here, close));
        }
        let sw = "SWITCHES";
        out.push((sw, r(icons::KEYBOARD, "Key row", on(self.prefs.key_row), Pick::Set(settings::SetHit::KeyRow))));
        out.push((sw, r(icons::KEYBOARD, "Key row in two rows", on(self.prefs.two_rows), Pick::Set(settings::SetHit::TwoRows))));
        out.push((sw, r(icons::KEYBOARD, "Keyboard on a tap", on(self.prefs.keyboard_on_tap), Pick::Set(settings::SetHit::KeyboardOnTap))));
        let go = "GO";
        out.push((go, r(icons::MONITOR, "Machines", self.machine(), Pick::Machines)));
        out.push((go, r(icons::SETTINGS, "Settings", String::new(), Pick::Act(input::Act::Settings))));
        out
    }

    /// Lines any terminal printed that have `q`, the terminal shown first,
    /// kept while `q` stays: the whole scrollback is read once per query.
    fn output_hits(&mut self, q: &str, max: usize) -> Vec<(u64, String)> {
        if self.out_cache.0 != q {
            let mut order: Vec<u64> = self.current.into_iter().collect();
            order.extend(self.all_terms().into_iter().filter(|p| Some(*p) != self.current));
            let mut hits = Vec::new();
            'all: for id in order {
                let Some(t) = self.terms.get(&id) else { continue };
                for line in t.vt.plain_lines().into_iter().rev() {
                    if line.to_lowercase().contains(q) {
                        hits.push((id, line.trim().to_string()));
                        if hits.len() >= 40 {
                            break 'all;
                        }
                    }
                }
            }
            self.out_cache = (q.to_string(), hits);
        }
        self.out_cache.1.iter().take(max).cloned().collect()
    }

    fn output_row(&self, id: u64, line: String) -> Row {
        Row { glyph: Glyph::Icon(icons::TERMINAL), under: self.name_of(id), line: line.clone(), mono: true, right: String::new(), dot: None, warn: false, pick: Pick::Line(id, line) }
    }

    /// What it lists now.
    fn sections(&mut self) -> Vec<Section> {
        let q = self.query.trim().to_lowercase();
        let mut out = Vec::new();
        let sec = |head: &'static str, rows: Vec<Row>| Section { head, rows, marks: false };
        match self.scope {
            Scope::All if q.is_empty() => {
                let all = self.all_terms();
                let waiting: Vec<u64> = all.iter().copied().filter(|p| self.terms.get(p).is_some_and(|t| t.waits.is_some())).collect();
                out.push(sec("WAITING", waiting.iter().map(|id| self.term_row(*id)).collect()));
                let recent: Vec<u64> = self.prefs.recent.iter().copied().filter(|r| self.terms.contains_key(r) && !waiting.contains(r)).take(5).collect();
                out.push(sec("RECENT", recent.into_iter().map(|id| self.term_row(id)).collect()));
                out.push(Section { head: "WORKSPACES", rows: (0..self.workspaces.len()).map(|i| self.workspace_row(i)).collect(), marks: true });
                let here = self.machine();
                let machines: Vec<Row> = self
                    .prefs
                    .machines
                    .iter()
                    .enumerate()
                    .filter(|(_, m)| m.0 != here)
                    .map(|(i, m)| Row { glyph: Glyph::Machine(self.machine_mark(&m.0), self.machine_color(&m.0)), line: m.0.clone(), under: String::new(), mono: false, right: String::new(), dot: None, warn: false, pick: Pick::Machine(i) })
                    .collect();
                out.push(sec("MACHINES", machines));
                let folders = self.folders().into_iter().take(4).map(|f| Row { glyph: Glyph::Icon(icons::FOLDER), line: f.clone(), under: "New terminal here".into(), mono: false, right: String::new(), dot: None, warn: false, pick: Pick::Folder(f) }).collect();
                out.push(sec("FOLDERS", folders));
            }
            Scope::All => {
                let terms = self.term_matches(&q);
                out.push(sec("TERMINALS", terms.into_iter().take(6).map(|id| self.term_row(id)).collect()));
                let ws = (0..self.workspaces.len()).filter(|i| self.workspaces[*i].name.to_lowercase().contains(&q)).map(|i| self.workspace_row(i)).collect();
                out.push(sec("WORKSPACES", ws));
                let cmds = self.command_rows().into_iter().filter(|(_, r)| r.line.to_lowercase().contains(&q)).map(|(_, r)| r).take(4).collect();
                out.push(sec("COMMANDS", cmds));
                let folders = self.folders().into_iter().filter(|f| f.to_lowercase().contains(&q)).take(3).map(|f| Row { glyph: Glyph::Icon(icons::FOLDER), line: f.clone(), under: "New terminal here".into(), mono: false, right: String::new(), dot: None, warn: false, pick: Pick::Folder(f) }).collect();
                out.push(sec("FOLDERS", folders));
                if q.len() >= 2 {
                    let lines = self.output_hits(&q, 3).into_iter().map(|(id, l)| self.output_row(id, l)).collect();
                    out.push(sec("OUTPUT", lines));
                }
            }
            Scope::Commands => {
                let mut last = "";
                for (head, row) in self.command_rows() {
                    if !q.is_empty() && !row.line.to_lowercase().contains(&q) {
                        continue;
                    }
                    if head != last {
                        out.push(sec(head, Vec::new()));
                        last = head;
                    }
                    if let Some(s) = out.last_mut() {
                        s.rows.push(row);
                    }
                }
            }
            Scope::Workspaces => {
                let ws = (0..self.workspaces.len()).filter(|i| q.is_empty() || self.workspaces[*i].name.to_lowercase().contains(&q)).map(|i| self.workspace_row(i)).collect();
                out.push(sec("WORKSPACES", ws));
            }
            Scope::Output => {
                if q.is_empty() {
                    out.push(sec("TYPE TO SEARCH WHAT THE TERMINALS PRINTED", Vec::new()));
                } else {
                    let lines = self.output_hits(&q, 40).into_iter().map(|(id, l)| self.output_row(id, l)).collect();
                    out.push(sec("OUTPUT", lines));
                }
            }
            Scope::Run => {
                let typed = self.query.trim().to_string();
                if !typed.is_empty() {
                    let mut wh = Vec::new();
                    if let Some(id) = self.current {
                        let busy = self.terms.get(&id).is_some_and(|t| t.busy);
                        let under = if busy { "busy: typed in now".to_string() } else { self.folder_of(id) };
                        wh.push(Row { glyph: Glyph::Icon(icons::TERMINAL), line: format!("In {}", self.name_of(id)), under, mono: false, right: String::new(), dot: None, warn: false, pick: Pick::RunHere(typed.clone()) });
                    }
                    let cwd = self.current.map(|c| self.folder_of(c)).unwrap_or_else(|| "~".into());
                    wh.push(Row { glyph: Glyph::Icon(icons::PLUS), line: "New terminal here".into(), under: cwd, mono: false, right: String::new(), dot: None, warn: false, pick: Pick::RunNew(typed.clone()) });
                    out.push(sec("WHERE", wh));
                }
                // The commands run before, the latest first, without twins.
                let mut seen: Vec<String> = Vec::new();
                let mut order: Vec<u64> = self.current.into_iter().collect();
                order.extend(self.all_terms().into_iter().filter(|p| Some(*p) != self.current));
                for id in order {
                    let Some(t) = self.terms.get(&id) else { continue };
                    for c in t.commands.iter().rev() {
                        let line = c.line.trim();
                        if !line.is_empty() && !seen.iter().any(|s| s == line) && (q.is_empty() || line.to_lowercase().contains(&q)) && line != self.query.trim() {
                            seen.push(line.to_string());
                        }
                    }
                }
                let hist = seen.into_iter().take(8).map(|l| Row { glyph: Glyph::Icon(icons::RESTART), line: l.clone(), under: String::new(), mono: true, right: String::new(), dot: None, warn: false, pick: Pick::Fill(l) }).collect();
                out.push(sec("FROM YOUR HISTORY", hist));
            }
            Scope::Rename => {
                let name = self.query.trim().to_string();
                let rows = if name.is_empty() {
                    Vec::new()
                } else {
                    vec![Row { glyph: Glyph::Icon(icons::PENCIL), line: format!("Name it \u{201c}{name}\u{201d}"), under: String::new(), mono: false, right: String::new(), dot: None, warn: false, pick: Pick::Rename }]
                };
                out.push(sec("NAME THIS TERMINAL", rows));
            }
        }
        out.retain(|s| !s.rows.is_empty() || s.head.starts_with("TYPE") || s.head.starts_with("NAME"));
        out
    }

    /// The terminals that have `q`, the best first: the name before the
    /// folder, whole words before letters in order.
    fn term_matches(&self, q: &str) -> Vec<u64> {
        let mut scored: Vec<(i32, usize, u64)> = self
            .all_terms()
            .into_iter()
            .enumerate()
            .filter_map(|(i, id)| {
                let name = self.name_of(id).to_lowercase();
                let rest = format!("{} {}", self.folder_of(id), self.workspace_of(id)).to_lowercase();
                let score = if name.starts_with(q) {
                    0
                } else if name.contains(q) {
                    1
                } else if rest.contains(q) {
                    2
                } else if in_order(q, &format!("{name} {rest}")) {
                    3
                } else {
                    return None;
                };
                Some((score, i, id))
            })
            .collect();
        scored.sort();
        scored.into_iter().map(|s| s.2).collect()
    }

    /// A row of it picked.
    pub(super) fn pick(&mut self, p: Pick) {
        if p != Pick::Close {
            self.asked_close = false;
        }
        match p {
            Pick::Term(id) => {
                self.show(id);
                self.close_finder();
            }
            Pick::Line(id, line) => {
                self.show(id);
                self.close_finder();
                // The line in view: the latest place it is printed.
                if let Some(t) = self.terms.get_mut(&id) {
                    let lines = t.vt.plain_lines();
                    if let Some(i) = lines.iter().rposition(|l| l.trim() == line) {
                        let below = lines.len().saturating_sub(i + 1);
                        t.vt.scroll(-(below as isize) + 3);
                    }
                }
            }
            Pick::Workspace(i) => {
                let Some(w) = self.workspaces.get(i) else { return };
                // Its terminal shown last, else its first.
                let id = self.prefs.recent.iter().copied().find(|r| w.panes.contains(r)).or_else(|| w.panes.iter().copied().find(|p| self.terms.contains_key(p)));
                if let Some(id) = id {
                    self.show(id);
                }
                self.close_finder();
            }
            Pick::Machine(i) => {
                self.close_finder();
                self.switch_machine(i);
            }
            Pick::Folder(f) => {
                self.close_finder();
                self.start("", &f);
            }
            Pick::Act(a) => {
                self.close_finder();
                self.act(a);
            }
            Pick::Set(h) => self.set_do(h),
            Pick::Close => {
                if self.asked_close {
                    self.asked_close = false;
                    if let (Some(id), Some(c)) = (self.current, &self.client) {
                        c.close(id);
                    }
                    self.close_finder();
                    self.go_home();
                } else {
                    self.asked_close = true;
                }
            }
            Pick::Rename => {
                if self.scope == Scope::Rename {
                    let name = self.query.trim().to_string();
                    if let (Some(id), Some(c), false) = (self.current, &self.client, name.is_empty()) {
                        c.name(id, &name);
                        self.say(&format!("Named it {name}"));
                    }
                    self.close_finder();
                } else {
                    self.scope = Scope::Rename;
                    self.query = self.current.map(|id| self.name_of(id)).unwrap_or_default();
                }
            }
            Pick::Machines => {
                self.close_finder();
                self.sheet_of = SheetOf::Machines;
                self.sheet.go(true);
            }
            Pick::Scope(s) => {
                self.over_reset();
                self.scope = s;
                self.query.clear();
            }
            Pick::RunHere(cmd) => {
                self.close_finder();
                self.send(format!("{cmd}\r").as_bytes());
            }
            Pick::RunNew(cmd) => {
                self.close_finder();
                let cwd = self.current.and_then(|c| self.terms.get(&c)).map(|t| t.cwd.clone()).unwrap_or_default();
                self.start(&cmd, &cwd);
            }
            Pick::Fill(cmd) => self.query = cmd,
        }
        self.dirty = true;
    }

    /// A key while it is up: the field's, or Enter for the first row, Esc
    /// to leave; > @ # $ first pick a scope, Backspace on nothing drops it.
    pub(super) fn finder_key(&mut self, named: Option<&winit::keyboard::NamedKey>, text: &str) {
        use winit::keyboard::NamedKey;
        // A new query, a new list: from its top.
        self.over_reset();
        match named {
            Some(NamedKey::Backspace) => {
                if self.query.is_empty() {
                    self.scope = Scope::All;
                } else {
                    self.query.pop();
                }
            }
            Some(NamedKey::Enter) => {
                let first = self.sections().into_iter().flat_map(|s| s.rows).next().map(|r| r.pick);
                if let Some(p) = first {
                    self.pick(p);
                }
            }
            Some(NamedKey::Escape) => self.close_finder(),
            _ => {
                if !text.is_empty() && !text.chars().any(|c| c.is_control()) {
                    let scoped = self.query.is_empty() && self.scope == Scope::All;
                    match text.chars().next().and_then(Scope::by_char).filter(|_| scoped) {
                        Some(s) => {
                            self.scope = s;
                            self.query.push_str(text[1..].trim_start());
                        }
                        None => self.query.push_str(text),
                    }
                }
            }
        }
        self.asked_close = false;
        self.dirty = true;
    }

    pub(super) fn draw_finder(&mut self) {
        let p = self.finder.shown();
        if p <= 0.001 {
            return;
        }
        self.picks.clear();
        let (sub_h, body_h) = (self.ty.sub.height, self.ty.body.height);
        let c = self.theme.chrome();
        let (w, h) = (self.canvas.width, self.canvas.height);
        let s = self.scale;
        let y0 = ((1.0 - p) * h as f32).round() as i32;
        let page = Rect { x: 0, y: y0, w, h };
        let ground = mix(self.theme.bg, c.text, 10);
        self.canvas.round_fill(page, dp(s, 24.0), ground, 255);
        self.hits.push((page, Hit::Panel));
        // The field (its scope a chip at its start), and Cancel.
        let top = y0 + self.top_inset() + dp(s, 14.0);
        let cancel_w = self.ty.body.width("Cancel") + dp(s, 24.0);
        let field = Rect { x: dp(s, 16.0), y: top, w: w - dp(s, 32.0) - cancel_w, h: dp(s, 48.0) };
        self.canvas.round_fill(field, dp(s, 24.0), mix(ground, c.text, 24), 255);
        let ib = Rect { x: field.x + dp(s, 12.0), y: field.y, w: dp(s, 24.0), h: field.h };
        self.canvas.icon_in(icons::SEARCH, ib, dp(s, 18.0), c.dim);
        let mut tx = ib.x + ib.w + dp(s, 8.0);
        if self.scope != Scope::All {
            let word = self.scope.word();
            let cw = self.ty.sub.width(word) + dp(s, 16.0);
            let chip = Rect { x: tx, y: field.y + (field.h - dp(s, 28.0)) / 2, w: cw, h: dp(s, 28.0) };
            self.canvas.round_fill(chip, dp(s, 8.0), mix(ground, c.text, 50), 255);
            self.canvas.text(&mut self.ty.sub, word, (chip.x + dp(s, 8.0)) as f32, chip.y + (chip.h - sub_h) / 2, c.text, chip);
            tx = chip.x + chip.w + dp(s, 8.0);
        }
        let mono_field = self.scope == Scope::Run;
        let fh = if mono_field { self.ty.mono.height } else { self.ty.body.height };
        let ty = field.y + (field.h - fh) / 2;
        let room = field.x + field.w - tx - dp(s, 12.0);
        let typed = self.query.clone();
        if typed.is_empty() {
            let hint = match self.scope {
                Scope::All => "Go to, or do",
                Scope::Commands => "Do…",
                Scope::Workspaces => "A workspace",
                Scope::Output => "Text a terminal printed",
                Scope::Run => "A command",
                Scope::Rename => "Its name",
            };
            self.canvas.text_fit(&mut self.ty.body, hint, tx + dp(s, 5.0), field.y + (field.h - body_h) / 2, room, c.dim, field);
            self.canvas.fill(Rect { x: tx, y: ty, w: dp(s, 2.0), h: fh }, c.text);
        } else {
            let font = if mono_field { &mut self.ty.mono } else { &mut self.ty.body };
            let used = self.canvas.text_fit(font, &typed, tx, ty, room, c.text, field);
            self.canvas.fill(Rect { x: used + dp(s, 1.0), y: ty, w: dp(s, 2.0), h: fh }, c.text);
        }
        self.hits.push((field, Hit::Search));
        let cancel = Rect { x: field.x + field.w, y: field.y, w: cancel_w + dp(s, 16.0), h: field.h };
        let cty = cancel.y + (cancel.h - self.ty.body.height) / 2;
        self.canvas.text(&mut self.ty.body, "Cancel", (cancel.x + dp(s, 14.0)) as f32, cty, c.text, cancel);
        self.hits.push((cancel, Hit::Scrim));
        let mut y = field.y + field.h + dp(s, 12.0);
        // The scopes, as words, while nothing is typed.
        if self.scope == Scope::All && typed.is_empty() {
            let mut x = dp(s, 16.0);
            for (sc, word) in [(Scope::Commands, "> Commands"), (Scope::Workspaces, "@ Workspaces"), (Scope::Output, "# Output"), (Scope::Run, "$ Run")] {
                let cw = self.ty.sub.width(word) + dp(s, 20.0);
                if x + cw > w - dp(s, 12.0) {
                    break;
                }
                let chip = Rect { x, y, w: cw, h: dp(s, 32.0) };
                self.canvas.round_fill(chip, dp(s, 16.0), mix(ground, c.text, 24), 255);
                self.canvas.text(&mut self.ty.sub, word, (chip.x + dp(s, 10.0)) as f32, chip.y + (chip.h - sub_h) / 2, c.text, chip);
                self.picks.push(Pick::Scope(sc));
                self.hits.push((chip, Hit::Pick(self.picks.len() - 1)));
                x += cw + dp(s, 6.0);
            }
            y += dp(s, 32.0) + dp(s, 8.0);
        }
        let sections = self.sections();
        let list = Rect { x: 0, y, w, h: h - y };
        if sections.iter().all(|s| s.rows.is_empty()) {
            let none = match self.scope {
                Scope::Output if !typed.is_empty() => "No terminal printed that",
                Scope::Output | Scope::Rename => "",
                Scope::Run if typed.is_empty() => "Type a command",
                _ => "Nothing has that",
            };
            for sec in &sections {
                self.canvas.text(&mut self.ty.label, sec.head, dp(s, 26.0) as f32, y + dp(s, 8.0), c.dim, list);
                y += self.ty.label.height + dp(s, 16.0);
            }
            self.canvas.text(&mut self.ty.body, none, dp(s, 26.0) as f32, y + dp(s, 8.0), c.dim, list);
            return;
        }
        let row_h = dp(s, 60.0);
        let mut first = true;
        // The list scrolls under the field (over_y); what is above its top
        // or below the screen is passed over, not drawn.
        let list_top = y;
        let room = h - self.bottom_inset() - list_top;
        y -= self.over_y as i32;
        let start = y;
        let shows = |y: i32, hh: i32| y >= list_top && y + hh <= h;
        for sec in sections {
            y += dp(s, 6.0);
            if shows(y, self.ty.label.height) {
                self.canvas.text(&mut self.ty.label, sec.head, dp(s, 26.0) as f32, y, c.dim, list);
            }
            y += self.ty.label.height + dp(s, 6.0);
            if sec.marks {
                // The workspaces as their marks in a line, a tap each.
                let t = dp(s, 40.0);
                let mut x = dp(s, 18.0);
                for row in sec.rows {
                    if x + t > w - dp(s, 12.0) {
                        break;
                    }
                    let r = Rect { x, y, w: t, h: t };
                    if shows(y, t) {
                        self.canvas.round_fill(r, dp(s, 12.0), mix(ground, c.text, 24), 255);
                        if let Glyph::Mark(m, color) = row.glyph {
                            self.glass(m, color, r, dp(s, 20.0));
                        }
                        self.picks.push(row.pick);
                        self.hits.push((r, Hit::Pick(self.picks.len() - 1)));
                    }
                    x += t + dp(s, 8.0);
                }
                y += t + dp(s, 6.0);
                continue;
            }
            for row in sec.rows {
                let r = Rect { x: dp(s, 10.0), y, w: w - dp(s, 20.0), h: row_h - dp(s, 4.0) };
                // The first is where Enter goes.
                let lit = first && !typed.is_empty();
                first = false;
                if shows(y, row_h - dp(s, 4.0)) {
                    self.finder_row(r, list, &row, lit);
                    self.picks.push(row.pick);
                    self.hits.push((r, Hit::Pick(self.picks.len() - 1)));
                }
                y += row_h;
            }
        }
        self.over_fit(y - start + dp(s, 16.0), room);
    }

    /// A workspace's mark as the desktop's tabs draw it ("Glass"): its
    /// glyph in its color, lighter at the top, darker at the foot.
    pub(super) fn glass(&mut self, mark: char, color: u32, r: Rect, size: i32) {
        let (top, bottom) = (mix(color, 0xFFFFFF, 115), mix(color, 0x000000, 77));
        let at = Rect { x: r.x + (r.w - size) / 2, y: r.y + (r.h - size) / 2, w: size, h: size };
        self.canvas.icon_gradient(mark, size, at.x, at.y, top, bottom, true, r);
    }

    fn finder_row(&mut self, r: Rect, clip: Rect, row: &Row, lit: bool) {
        let sub_h = self.ty.sub.height;
        let c = self.theme.chrome();
        let s = self.scale;
        let ground = mix(self.theme.bg, c.text, 10);
        if lit {
            self.canvas.round_fill(r, dp(s, 14.0), mix(ground, c.text, 30), 255);
        }
        let t = dp(s, 36.0);
        let ib = Rect { x: r.x + dp(s, 8.0), y: r.y + (r.h - t) / 2, w: t, h: t };
        self.canvas.round_fill(ib, dp(s, 10.0), mix(ground, c.text, if lit { 46 } else { 24 }), 255);
        match row.glyph {
            Glyph::Icon(icon) => self.canvas.icon_in(icon, ib, dp(s, 18.0), if row.warn { 0xE5787A } else { c.text }),
            Glyph::Mark(m, color) => self.glass(m, color, ib, dp(s, 20.0)),
            Glyph::Machine(m, color) => self.canvas.icon_in(m, ib, dp(s, 18.0), color),
        }
        let tx = ib.x + ib.w + dp(s, 14.0);
        let rw = if row.right.is_empty() { 0 } else { self.ty.sub.width(&row.right) + dp(s, 12.0) };
        let room = r.x + r.w - tx - dp(s, 28.0) - rw;
        let lh = if row.mono { self.ty.mono.height } else { self.ty.body.height };
        let sh = if row.under.is_empty() { 0 } else { self.ty.sub.height };
        let ty = r.y + (r.h - lh - sh) / 2;
        let clip = Rect { x: r.x, y: r.y.max(clip.y), w: r.w, h: ((r.y + r.h).min(clip.y + clip.h) - r.y.max(clip.y)).max(0) };
        let ink = if row.warn { 0xE5787A } else { c.text };
        let font = if row.mono { &mut self.ty.mono } else { &mut self.ty.body };
        self.canvas.text_fit(font, &row.line, tx, ty, room, ink, clip);
        if !row.under.is_empty() {
            self.canvas.text_fit(&mut self.ty.sub, &row.under, tx, ty + lh, room, c.dim, clip);
        }
        if !row.right.is_empty() {
            let x = r.x + r.w - dp(s, 14.0) - self.ty.sub.width(&row.right);
            self.canvas.text(&mut self.ty.sub, &row.right, x as f32, r.y + (r.h - sub_h) / 2, c.dim, clip);
        }
        if let Some(color) = row.dot {
            let br = dp(s, 8.0);
            self.canvas.round_fill(Rect { x: r.x + r.w - dp(s, 18.0), y: r.y + (r.h - br) / 2, w: br, h: br }, br / 2, color, 255);
        }
    }
}

/// Whether `q`'s letters are in `s`, in order.
fn in_order(q: &str, s: &str) -> bool {
    let mut it = s.chars();
    q.chars().filter(|c| !c.is_whitespace()).all(|c| it.any(|x| x == c))
}
