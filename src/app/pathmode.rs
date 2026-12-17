//! Path mode: a small vim on a path at the shell's prompt (the user's pick,
//! "F · Path mode (vim)" on the "Backspace on a path" prototype,
//! 2026-12-17). Backspace right after a path stops there (a speed bump: the
//! path ringed, nothing deleted); Esc goes back to typing as usual, and the
//! next Backspace then deletes as it always did. A second Backspace, or b
//! or any vim key, steps into the path: a block cursor on it, vim's keys
//! (h l w b e 0 $, f t F T, x d dd D, c cw cc C s r, a A i, u), j k the
//! next name in its folder, - up a folder. Typing (INSERT) shows a thin
//! cursor; Esc, or path-escape typed quickly (jk), leaves it. Esc in path
//! mode goes back to the line.
//!
//! jot keeps the path and its cursor; each change is put on the line as
//! the popover does it: the path rubbed out from its end (where the shell's
//! cursor stays) and typed again, quoted for the shell.

use super::promptchips::{quote_for, PromptLine};
use super::*;
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Stage {
    /// Stopped at the path: the next key says what happens.
    Bump,
    Normal,
    Insert,
}

#[derive(Clone, Debug)]
pub struct PathMode {
    pub pane: PaneId,
    /// Where the path starts on the line, and how long it is there now.
    pub start: usize,
    pub raw_len: usize,
    /// The path as jot edits it, unquoted, and the cursor in it.
    pub text: Vec<char>,
    pub vc: usize,
    pub stage: Stage,
    /// d or c waiting for a motion, f t F T r waiting for a letter.
    pub pend: String,
    pub undo: Vec<(Vec<char>, usize)>,
    /// Letters typed in INSERT lately, for path-escape (jk).
    pub typed: Vec<(char, Instant)>,
    /// Its folder on this machine, for j k and Tab; none on another.
    pub cwd: Option<PathBuf>,
}

/// What a letter is to w b e: a word's, punctuation, or a space.
fn class(c: char) -> u8 {
    if c == ' ' {
        0
    } else if c.is_alphanumeric() || c == '_' {
        1
    } else {
        2
    }
}

fn next_word(t: &[char], mut i: usize) -> usize {
    if i >= t.len() {
        return t.len();
    }
    let k = class(t[i]);
    while i < t.len() && class(t[i]) == k {
        i += 1;
    }
    while i < t.len() && t[i] == ' ' {
        i += 1;
    }
    i
}

fn word_end(t: &[char], i: usize) -> usize {
    let mut i = i + 1;
    while i < t.len() && t[i] == ' ' {
        i += 1;
    }
    if i >= t.len() {
        return t.len().saturating_sub(1);
    }
    let k = class(t[i]);
    while i + 1 < t.len() && class(t[i + 1]) == k {
        i += 1;
    }
    i
}

fn word_back(t: &[char], i: usize) -> usize {
    if i == 0 {
        return 0;
    }
    let mut i = i - 1;
    while i > 0 && t[i] == ' ' {
        i -= 1;
    }
    let k = class(t[i]);
    while i > 0 && class(t[i - 1]) == k {
        i -= 1;
    }
    i
}

/// Where a motion takes the cursor from `i`, and the range an operator
/// takes with it; None when it goes nowhere (no such letter that way).
pub fn motion(m: char, t: &[char], i: usize, arg: Option<char>) -> Option<(usize, (usize, usize))> {
    let last = t.len().saturating_sub(1);
    let find = |from: usize, fwd: bool| -> Option<usize> {
        let a = arg?;
        if fwd {
            (from + 1..t.len()).find(|&j| t[j] == a)
        } else {
            (0..from).rev().find(|&j| t[j] == a)
        }
    };
    Some(match m {
        'h' => (i.saturating_sub(1), (i.saturating_sub(1), i)),
        'l' => ((i + 1).min(last), (i, (i + 1).min(t.len()))),
        '0' | '^' => (0, (0, i)),
        '$' => (last, (i, t.len())),
        'w' => {
            let j = next_word(t, i);
            (j.min(last), (i, j))
        }
        'e' => {
            let j = word_end(t, i);
            (j, (i, (j + 1).min(t.len())))
        }
        'b' => {
            let j = word_back(t, i);
            (j, (j, i))
        }
        'f' => {
            let j = find(i, true)?;
            (j, (i, j + 1))
        }
        't' => {
            let j = find(i, true)?;
            (j.saturating_sub(1).max(i), (i, j))
        }
        'F' => {
            let j = find(i, false)?;
            (j, (j, i))
        }
        'T' => {
            let j = find(i, false)?;
            (j + 1, (j + 1, i))
        }
        _ => return None,
    })
}

/// The parts of a path between its slashes: where each starts and ends.
fn parts(t: &[char]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut a = 0;
    for (i, &c) in t.iter().enumerate().chain(std::iter::once((t.len(), &'/'))) {
        if c == '/' {
            if i > a {
                out.push((a, i));
            }
            a = i + 1;
        }
    }
    out
}

/// The names in a folder, as `ls` sorts them (folders without their slash).
fn names_in(dir: &std::path::Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir).map(|rd| rd.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| !n.starts_with('.')).collect()).unwrap_or_default();
    v.sort_by_key(|n| n.to_lowercase());
    v
}

impl App {
    /// Whether path mode holds the keys (past its speed bump too).
    pub(super) fn path_open(&self) -> bool {
        self.pchips.path.is_some()
    }

    /// Backspace right after a chip: stopped there, unless that path was
    /// passed (Esc at its bump) and is as it was.
    pub(super) fn path_bump(&mut self, id: PaneId, line: &PromptLine) -> bool {
        let Some(chip) = line.chips.iter().find(|c| c.end == line.cursor).cloned() else { return false };
        let raw: String = line.text[chip.start..chip.end].iter().collect();
        if self.pchips.passed.as_ref().is_some_and(|(p, s, r)| *p == id && *s == chip.start && *r == raw) {
            return false;
        }
        let remote = self.away(id);
        let cwd = self.panes.get(&id).and_then(|p| p.pty.cwd()).filter(|_| !remote);
        let text: Vec<char> = chip.value.chars().collect();
        let vc = text.len().saturating_sub(1);
        self.pchips.path = Some(PathMode { pane: id, start: chip.start, raw_len: chip.end - chip.start, text, vc, stage: Stage::Bump, pend: String::new(), undo: Vec::new(), typed: Vec::new(), cwd });
        self.path_redraw(id);
        true
    }

    fn path_redraw(&mut self, id: PaneId) {
        if let Some(p) = self.panes.get_mut(&id) {
            p.full = true;
        }
        self.full = true;
        self.redraw();
    }

    /// Path mode left: the shell's cursor where it was, at the path's end.
    fn path_leave(&mut self) {
        if let Some(m) = self.pchips.path.take() {
            self.path_redraw(m.pane);
        }
    }

    /// The path as jot has it put on the line: rubbed out from its end,
    /// typed again, quoted for the shell. Emptied, it is gone, and so is
    /// path mode.
    fn path_put(&mut self) {
        let Some(m) = self.pchips.path.as_ref() else { return };
        let (id, n) = (m.pane, m.raw_len);
        let value: String = m.text.iter().collect();
        let shell = self.panes.get(&id).and_then(|p| p.pty.foreground()).unwrap_or_default();
        let typed = if value.is_empty() { String::new() } else { quote_for(&shell, &value) };
        self.send_key_times(id, KeyCode::Backspace, n);
        if !typed.is_empty() {
            self.send_text(id, &typed);
        }
        if value.is_empty() {
            self.pchips.path = None;
        } else if let Some(m) = self.pchips.path.as_mut() {
            m.raw_len = typed.chars().count();
            m.vc = m.vc.min(m.text.len().saturating_sub(1));
        }
        self.path_redraw(id);
    }

    fn path_snap(&mut self) {
        if let Some(m) = self.pchips.path.as_mut() {
            m.undo.push((m.text.clone(), m.vc));
        }
    }

    /// A key while path mode is on. False: not its, the shell has it
    /// (path mode let go of first).
    pub(super) fn path_key(&mut self, event: &winit::event::KeyEvent) -> bool {
        let PhysicalKey::Code(code) = event.physical_key else { return false };
        let Some(m) = self.pchips.path.clone() else { return false };
        // Its prompt gone (the command ran, a program took the screen).
        if self.prompt_read(m.pane).is_none() || self.focused() != Some(m.pane) {
            self.path_leave();
            return false;
        }
        let ctrl = self.mods.control_key() || self.mods.alt_key() || self.mods.super_key();
        let ch = event.text.as_deref().and_then(|t| t.chars().next()).filter(|c| !c.is_control());
        match m.stage {
            Stage::Bump => self.path_bump_key(&m, code, ch, ctrl),
            Stage::Insert => self.path_insert_key(m, code, ch, ctrl),
            Stage::Normal => self.path_normal_key(m, code, ch, ctrl),
        }
    }

    fn path_bump_key(&mut self, m: &PathMode, code: KeyCode, ch: Option<char>, ctrl: bool) -> bool {
        const VIM: &str = "hlwbe0$^fFtTxdcDCsraAijku-";
        let into = (code == KeyCode::Backspace && !ctrl) || ch.is_some_and(|c| VIM.contains(c) && !ctrl) || matches!(code, KeyCode::ArrowLeft | KeyCode::ArrowUp | KeyCode::ArrowDown);
        if into {
            if let Some(m) = self.pchips.path.as_mut() {
                m.stage = Stage::Normal;
            }
            if code != KeyCode::Backspace {
                let m = self.pchips.path.clone().unwrap_or_else(|| m.clone());
                self.path_normal_key(m, code, ch, ctrl);
            }
            self.path_redraw(m.pane);
            return true;
        }
        // Not into it: passed (⌫ deletes as usual now), the key the shell's.
        let raw_end = m.start + m.raw_len;
        let raw: String = self.prompt_read(m.pane).map(|l| l.text[m.start..raw_end.min(l.text.len())].iter().collect()).unwrap_or_default();
        self.pchips.passed = Some((m.pane, m.start, raw));
        self.path_leave();
        // (Esc is taken here: it was for the bump, not the shell.)
        code == KeyCode::Escape
    }

    fn path_insert_key(&mut self, m: PathMode, code: KeyCode, ch: Option<char>, ctrl: bool) -> bool {
        let id = m.pane;
        let leave_insert = |app: &mut App| {
            if let Some(m) = app.pchips.path.as_mut() {
                m.stage = Stage::Normal;
                m.vc = m.vc.saturating_sub(1).min(m.text.len().saturating_sub(1));
                m.typed.clear();
            }
            app.path_redraw(id);
        };
        match code {
            KeyCode::Escape | KeyCode::Enter | KeyCode::NumpadEnter => leave_insert(self),
            KeyCode::ArrowLeft => {
                if let Some(m) = self.pchips.path.as_mut() {
                    m.vc = m.vc.saturating_sub(1);
                }
                self.path_redraw(id);
            }
            KeyCode::ArrowRight => {
                if let Some(m) = self.pchips.path.as_mut() {
                    m.vc = (m.vc + 1).min(m.text.len());
                }
                self.path_redraw(id);
            }
            KeyCode::Backspace => {
                if m.vc > 0 {
                    if let Some(m) = self.pchips.path.as_mut() {
                        m.vc -= 1;
                        let at = m.vc;
                        m.text.remove(at);
                    }
                    self.path_put_insert();
                }
            }
            KeyCode::Tab => self.path_complete(),
            _ => {
                let Some(c) = ch.filter(|_| !ctrl) else { return true };
                if c == ' ' {
                    // A space ends the path: back to the line, the space typed.
                    leave_insert(self);
                    self.path_leave();
                    self.send_text(id, " ");
                    return true;
                }
                // path-escape (jk): its last letter after the others, quickly.
                let seq: Vec<char> = self.config.path_escape.trim().chars().collect();
                let now = Instant::now();
                let recent: String = m.typed.iter().filter(|(_, t)| now.duration_since(*t) < Duration::from_secs(1)).map(|(c, _)| *c).collect();
                if seq.len() > 1 && Some(&c) == seq.last() {
                    let before: String = seq[..seq.len() - 1].iter().collect();
                    let typed_before: String = m.text[m.vc.saturating_sub(before.chars().count())..m.vc].iter().collect();
                    if recent.ends_with(&before) && typed_before == before {
                        if let Some(m) = self.pchips.path.as_mut() {
                            for _ in 0..before.chars().count() {
                                m.vc -= 1;
                                let at = m.vc;
                                m.text.remove(at);
                            }
                        }
                        self.path_put_insert();
                        leave_insert(self);
                        return true;
                    }
                }
                if let Some(m) = self.pchips.path.as_mut() {
                    let at = m.vc.min(m.text.len());
                    m.text.insert(at, c);
                    m.vc = at + 1;
                    m.typed.push((c, now));
                    m.typed.retain(|(_, t)| now.duration_since(*t) < Duration::from_secs(1));
                }
                self.path_put_insert();
            }
        }
        true
    }

    /// path_put, the cursor kept where it is typed (it may sit past the
    /// last letter in INSERT).
    fn path_put_insert(&mut self) {
        let vc = self.pchips.path.as_ref().map_or(0, |m| m.vc);
        self.path_put();
        if let Some(m) = self.pchips.path.as_mut() {
            m.vc = vc.min(m.text.len());
        }
    }

    /// Tab in INSERT: the name the cursor is in completed from its folder.
    fn path_complete(&mut self) {
        let Some(m) = self.pchips.path.clone() else { return };
        let Some(cwd) = m.cwd.clone() else { return };
        let Some(&(a, b)) = parts(&m.text).iter().find(|(a, b)| m.vc >= *a && m.vc <= *b) else { return };
        let pre: String = m.text[a..m.vc].iter().collect();
        let dir: String = m.text[..a].iter().collect();
        let folder = super::promptchips::expand(if dir.is_empty() { "." } else { &dir }, &cwd);
        let Some(hit) = names_in(&folder).into_iter().find(|n| n.starts_with(&pre)) else { return };
        if let Some(m) = self.pchips.path.as_mut() {
            m.text.splice(a..b, hit.chars());
            m.vc = a + hit.chars().count();
        }
        self.path_put_insert();
    }

    fn path_normal_key(&mut self, m: PathMode, code: KeyCode, ch: Option<char>, ctrl: bool) -> bool {
        let id = m.pane;
        let t = m.text.clone();
        let i = m.vc.min(t.len().saturating_sub(1));
        let set = |app: &mut App, f: &dyn Fn(&mut PathMode)| {
            if let Some(m) = app.pchips.path.as_mut() {
                f(m);
            }
            app.path_redraw(id);
        };
        let pend = self.pchips.path.as_mut().map(|m| std::mem::take(&mut m.pend)).unwrap_or_default();
        if code == KeyCode::Escape {
            if pend.is_empty() {
                self.path_leave();
            } else {
                self.path_redraw(id);
            }
            return true;
        }
        if matches!(code, KeyCode::Enter | KeyCode::NumpadEnter) {
            self.path_leave();
            return true;
        }
        // The arrows as h j k l, Backspace and Delete as h and x.
        let key = match code {
            KeyCode::ArrowLeft => Some('h'),
            KeyCode::ArrowRight => Some('l'),
            KeyCode::ArrowDown => Some('j'),
            KeyCode::ArrowUp => Some('k'),
            KeyCode::Home => Some('0'),
            KeyCode::End => Some('$'),
            KeyCode::Backspace => Some('h'),
            KeyCode::Delete => Some('x'),
            _ => ch.filter(|_| !ctrl),
        };
        let Some(k) = key else { return true };
        // A letter for f t F T r, after d or c, or alone.
        if pend == "r" {
            self.path_snap();
            set(self, &|m| {
                if i < m.text.len() {
                    m.text[i] = k;
                }
            });
            self.path_put();
            return true;
        }
        if pend.len() == 2 || (pend.len() == 1 && "ftFT".contains(pend.as_str())) {
            let (op, mv) = if pend.len() == 2 { (pend.chars().next(), pend.chars().nth(1).unwrap_or('f')) } else { (None, pend.chars().next().unwrap_or('f')) };
            let Some((to, (a, b))) = motion(mv, &t, i, Some(k)) else { return true };
            match op {
                None => set(self, &|m| m.vc = to),
                Some(op) => self.path_cut(a, b, op == 'c'),
            }
            return true;
        }
        if pend == "d" || pend == "c" {
            let op = pend.chars().next().unwrap_or('d');
            if k == op {
                if op == 'd' {
                    // dd: the whole path.
                    self.path_snap();
                    set(self, &|m| m.text.clear());
                    self.path_put();
                } else {
                    self.path_snap();
                    set(self, &|m| {
                        m.text.clear();
                        m.vc = 0;
                        m.stage = Stage::Insert;
                    });
                    self.path_put_insert();
                }
                return true;
            }
            if "ftFT".contains(k) {
                set(self, &|m| m.pend = format!("{op}{k}"));
                return true;
            }
            // cw changes to the word's end, as vim's.
            let mv = if op == 'c' && k == 'w' { 'e' } else { k };
            if let Some((_, (a, b))) = motion(mv, &t, i, None) {
                self.path_cut(a, b, op == 'c');
            }
            return true;
        }
        if "ftFTrdc".contains(k) {
            set(self, &|m| m.pend = k.to_string());
            return true;
        }
        if let Some((to, _)) = motion(k, &t, i, None) {
            set(self, &|m| m.vc = to);
            return true;
        }
        match k {
            'x' => self.path_cut(i, (i + 1).min(t.len()), false),
            'D' => self.path_cut(i, t.len(), false),
            'C' => self.path_cut(i, t.len(), true),
            's' => self.path_cut(i, (i + 1).min(t.len()), true),
            'a' => set(self, &|m| {
                m.vc = (i + 1).min(m.text.len());
                m.stage = Stage::Insert;
            }),
            'A' => set(self, &|m| {
                m.vc = m.text.len();
                m.stage = Stage::Insert;
            }),
            'i' => set(self, &|m| m.stage = Stage::Insert),
            'u' => {
                let back = self.pchips.path.as_mut().and_then(|m| m.undo.pop());
                if let Some((text, vc)) = back {
                    set(self, &|m| {
                        m.text = text.clone();
                        m.vc = vc;
                    });
                    self.path_put();
                }
            }
            'j' | 'k' => self.path_next_name(k == 'j'),
            '-' => {
                let ps = parts(&t);
                if ps.len() >= 2 {
                    let keep = ps[ps.len() - 1].0;
                    self.path_snap();
                    let to = ps[ps.len() - 2].0;
                    set(self, &|m| {
                        m.text.truncate(keep);
                        m.vc = to;
                    });
                    self.path_put();
                }
            }
            _ => {}
        }
        true
    }

    /// The text from `a` to `b` taken out; with `change`, typing there.
    fn path_cut(&mut self, a: usize, b: usize, change: bool) {
        self.path_snap();
        let Some(m) = self.pchips.path.as_mut() else { return };
        let b = b.min(m.text.len());
        if a < b {
            m.text.drain(a..b);
        }
        m.vc = a;
        if change {
            m.stage = Stage::Insert;
            self.path_put_insert();
        } else {
            self.path_put();
        }
    }

    /// j or k: the name the cursor is on, swapped for the next (or the one
    /// before) in its folder, as ls sorts them.
    fn path_next_name(&mut self, down: bool) {
        let Some(m) = self.pchips.path.clone() else { return };
        let Some(cwd) = m.cwd.clone() else { return };
        let ps = parts(&m.text);
        let Some(&(a, b)) = ps.iter().find(|(a, b)| m.vc >= *a && m.vc < *b).or(ps.last()) else { return };
        let name: String = m.text[a..b].iter().collect();
        let dir: String = m.text[..a].iter().collect();
        let folder = super::promptchips::expand(if dir.is_empty() { "." } else { &dir }, &cwd);
        let names = names_in(&folder);
        let Some(at) = names.iter().position(|n| *n == name) else { return };
        let n = &names[if down { (at + 1) % names.len() } else { (at + names.len() - 1) % names.len() }];
        self.path_snap();
        if let Some(m) = self.pchips.path.as_mut() {
            m.text.splice(a..b, n.chars());
            m.vc = a;
        }
        self.path_put();
    }

    /// Where path mode's cursor is drawn in pane `id`: its row in view and
    /// column, and whether it is the thin one (INSERT). None at its speed
    /// bump, or off the screen.
    pub(super) fn path_cursor(&mut self, id: PaneId) -> Option<(i32, u16, bool)> {
        let ((row, x), beam) = self.path_cell(id)?;
        let (_, offset, len) = self.panes.get(&id)?.term.scrollbar();
        (row >= offset && row < offset + len).then_some(((row - offset) as i32, x, beam))
    }

    fn path_cell(&mut self, id: PaneId) -> Option<((u64, u16), bool)> {
        let m = self.pchips.path.clone().filter(|m| m.pane == id && m.stage != Stage::Bump)?;
        let line = self.prompt_read(id)?;
        let value: String = m.text.iter().collect();
        let shell = self.panes.get(&id).and_then(|p| p.pty.foreground()).unwrap_or_default();
        let raw = quote_for(&shell, &value);
        // Its letter on the line: past a quote the shell needs.
        let shift = if raw == value {
            0
        } else if raw.starts_with("~/'") {
            usize::from(m.vc >= 2)
        } else {
            usize::from(raw.starts_with('\''))
        };
        let at = m.start + m.vc + shift;
        let cell = match line.cells.get(at) {
            Some(&c) => c,
            None => {
                let &(r, x) = line.cells.last()?;
                (r, x + 1)
            }
        };
        Some((cell, m.stage == Stage::Insert))
    }

    /// Whether path mode keeps the shell's own cursor out of pane `id`.
    pub(super) fn path_hides_cursor(&self, id: PaneId) -> bool {
        self.pchips.path.as_ref().is_some_and(|m| m.pane == id && m.stage != Stage::Bump)
    }

    /// Whether pane `id`'s chip starting at `start` is path mode's: ringed.
    pub(super) fn path_rings(&self, id: PaneId, start: usize) -> bool {
        self.pchips.path.as_ref().is_some_and(|m| m.pane == id && m.start == start)
    }

    /// Path mode's word under its path: "⌫ edit · Esc type" at the speed
    /// bump, PATH (d… with an operator waiting), INSERT.
    pub(super) fn draw_path_tag(&mut self) {
        let Some(m) = self.pchips.path.clone() else { return };
        let id = m.pane;
        let Some(line) = self.prompt_read(id) else {
            self.pchips.path = None;
            return;
        };
        let Some(p) = self.panes.get(&id) else { return };
        let (cw, ch) = self.cell_for(p);
        let (_, offset, _) = p.term.scrollbar();
        let content = p.content;
        let Some(&(row, col)) = line.cells.get(m.start) else { return };
        let last_row = line.cells.last().map_or(row, |c| c.0);
        let words = match m.stage {
            Stage::Bump => "⌫ edit · Esc type".to_string(),
            Stage::Insert => "INSERT".to_string(),
            Stage::Normal if !m.pend.is_empty() => format!("PATH {}…", m.pend),
            Stage::Normal => "PATH".to_string(),
        };
        let c = self.cur_theme.chrome();
        let (sh, pad) = (self.fonts.small.height, self.px(6.0));
        let w = self.fonts.small.width(&words) + 2 * pad;
        let x = content.x + col as i32 * cw;
        let y = content.y + (last_row.saturating_sub(offset) as i32 + 1) * ch + self.px(3.0);
        let r = Rect { x, y, w, h: sh + self.px(6.0) };
        self.canvas.round_fill(r, self.px(5.0), mix(c.panel, self.cur_accent, 40), 255);
        self.canvas.ring(r, self.px(5.0), 1, mix(c.panel, self.cur_accent, 110));
        let ty = y + self.px(3.0);
        self.canvas.text(&mut self.fonts.small, &words, (x + pad) as f32, ty, c.text, r);
        self.damage.push(r);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(t: &str) -> Vec<char> {
        t.chars().collect()
    }

    #[test]
    fn motions_move_as_vims_do_on_a_path() {
        let t = s("~/scripts/jot/src/app/promptchips.rs");
        let end = t.len() - 1;
        // b from the end: rs, the dot, promptchips.
        let b1 = motion('b', &t, end, None).unwrap().0;
        let b2 = motion('b', &t, b1, None).unwrap().0;
        let b3 = motion('b', &t, b2, None).unwrap().0;
        assert_eq!(t[b3..].iter().collect::<String>(), "promptchips.rs");
        // e from there: the end of promptchips; cw takes that far.
        let (e, r) = motion('e', &t, b3, None).unwrap();
        assert_eq!(t[b3..=e].iter().collect::<String>(), "promptchips");
        assert_eq!(r, (b3, e + 1));
        // dt. from promptchips: up to the dot.
        let (_, (a, z)) = motion('t', &t, b3, Some('.')).unwrap();
        assert_eq!(t[a..z].iter().collect::<String>(), "promptchips");
        // F/ back to the slash before.
        assert_eq!(t[motion('F', &t, b3, Some('/')).unwrap().0], '/');
        assert!(motion('f', &t, end, Some('x')).is_none());
    }

    #[test]
    fn a_path_is_split_at_its_slashes() {
        let t = s("~/Downloads/report.pdf");
        let p: Vec<String> = parts(&t).iter().map(|(a, b)| t[*a..*b].iter().collect()).collect();
        assert_eq!(p, ["~", "Downloads", "report.pdf"]);
        let d = s("~/scripts/jot/");
        assert_eq!(parts(&d).len(), 3);
    }
}
