//! Slash commands, typed at a shell prompt: a `/` as the first thing on
//! the line opens a list by the cursor that narrows as you type. The keys
//! still go to the shell as they are typed; Tab or Enter takes the pick,
//! rubbing out the `/…` typed and doing the command. A second `/`, or
//! nothing left that matches, and the list goes, the line being a path.

use super::*;
use crate::palette::Action;

/// What a slash command does.
#[derive(Clone, Debug)]
pub enum Does {
    /// One of jot's own, as the palette and the menu run them.
    Act(Action),
    /// Text put on the command line, not run.
    Insert(String),
    /// A command line typed and run.
    Run(String),
    /// This terminal, or this workspace, given the name that follows.
    Rename,
    RenameWs,
    /// Scroll mode on the pane (see copymode.rs).
    Scroll,
    /// Scroll mode with what follows found and lit.
    Grep,
}

#[derive(Clone, Debug)]
pub struct Command {
    pub name: String,
    pub what: String,
    pub does: Does,
}

impl Command {
    fn new(name: &str, what: &str, does: Does) -> Command {
        Command { name: name.into(), what: what.into(), does }
    }

    /// Whether it takes a word after it, picked from a list.
    fn takes_arg(&self) -> bool {
        matches!(self.does, Does::Grep | Does::Rename | Does::RenameWs)
    }
}

/// A row of the list: a command, or a value for one.
#[derive(Clone, Debug)]
pub struct Row {
    pub label: String,
    pub what: String,
    /// The group it is from, shown at the right.
    pub kind: &'static str,
    /// A command line, not a slash command: shown without the `/`, in mono.
    pub bare: bool,
}

/// The list open for a pane: what has been typed after the `/`.
pub struct Slash {
    pub pane: PaneId,
    pub typed: String,
    pub selected: usize,
    pub first: usize,
    /// Opened after a space mid-line, not at the start: only what puts
    /// text on the line, by the start of its name.
    pub mid: bool,
}

const SHOWN: usize = 8;

impl App {
    /// The commands there are: jot's, then the config's own.
    pub(super) fn slash_commands(&self) -> Vec<Command> {
        // Few on purpose: each earns its place. A bare verb is about this
        // pane; -ws, this workspace. Everything else is a key or the palette.
        let mut all = vec![
            Command::new("clear", "Clear this terminal", Does::Act(Action::Clear)),
            Command::new("rename", "Rename this terminal", Does::Rename),
            Command::new("rename-ws", "Rename this workspace", Does::RenameWs),
            Command::new("scroll", "Scroll mode: j k to move, q to leave", Does::Scroll),
            Command::new("grep", "Find mode: n N between matches, q to leave", Does::Grep),
        ];
        // The config's: "name" = "text" puts the text on the line; a name
        // starting with ! runs it.
        for (name, text) in &self.config.slash {
            let (name, does) = match name.strip_prefix('!') {
                Some(n) => (n, Does::Run(text.clone())),
                None => (name.as_str(), Does::Insert(text.clone())),
            };
            all.push(Command::new(name, text, does));
        }
        all
    }

    /// The command named exactly as typed before a space, if it takes a
    /// word after it.
    fn slash_arg_command(&self, typed: &str) -> Option<(Command, String)> {
        let (name, arg) = typed.split_once(' ')?;
        let c = self.slash_commands().into_iter().find(|c| c.name == name && c.takes_arg())?;
        Some((c, arg.to_string()))
    }

    /// The rows for what has been typed: commands whose names start with
    /// it, then those that have it anywhere; or, after a command that
    /// takes a word and a space, its values the same way.
    pub(super) fn slash_rows(&self, typed: &str, mid: bool) -> Vec<Row> {
        let rank = |name: &str, q: &str| -> Option<u8> {
            let (n, q) = (name.to_lowercase(), q.to_lowercase());
            if n.starts_with(&q) {
                Some(0)
            } else if n.contains(&q) {
                Some(1)
            } else {
                None
            }
        };
        if mid && typed.is_empty() {
            return Vec::new();
        }
        if let Some((c, arg)) = self.slash_arg_command(typed).filter(|_| !mid) {
            // Free text after it: one row, saying what it will do.
            let arg = arg.trim();
            let what = match (&c.does, arg.is_empty()) {
                (Does::Rename, true) => "Type the new name, or Enter to rename it in place",
                (Does::Rename, false) => "The new name for this terminal",
                (Does::RenameWs, true) => "Type the new name, or Enter to rename it in its tab",
                (Does::RenameWs, false) => "The new name for this workspace",
                (_, true) => "Type what to find, or Enter to type it in the mode",
                _ => "Find it: n N between matches, q to leave",
            };
            let label = if arg.is_empty() { c.name.clone() } else { format!("{} {arg}", c.name) };
            return vec![Row { label, what: what.to_string(), kind: kind_of(&c.does), bare: false }];
        }
        if typed.contains(' ') {
            return Vec::new();
        }
        let mut rows: Vec<(u8, Row)> = self
            .slash_commands()
            .into_iter()
            .filter_map(|c| {
                let label = if c.takes_arg() && !mid { format!("{} …", c.name) } else { c.name.clone() };
                if mid && !(matches!(c.does, Does::Insert(_)) && c.name.starts_with(typed)) {
                    return None;
                }
                rank(&c.name, typed).map(|r| (r, Row { label, what: c.what.clone(), kind: kind_of(&c.does), bare: false }))
            })
            .collect();
        rows.sort_by_key(|(r, _)| *r);
        rows.into_iter().map(|(_, r)| r).collect()
    }

    /// A key while typing at a prompt. Opens the list on a `/` that
    /// starts the line; with it open, ↑ ↓ pick, Tab and Enter take, Esc
    /// closes, and what is typed narrows it. True when the key was the
    /// list's and is not to go to the shell.
    pub(super) fn slash_key(&mut self, id: PaneId, code: KeyCode, text: &str, event_loop: &ActiveEventLoop) -> bool {
        let plain = !self.mods.control_key() && !self.mods.alt_key() && !self.mods.super_key();
        let before = self.panes.get(&id).filter(|p| p.shell.at_prompt).and_then(|p| p.shell.line.clone());
        self.follow_line(id, code, text, plain);
        // A key the list takes leaves the line as it was.
        let restore = |app: &mut App| {
            if let Some(p) = app.panes.get_mut(&id) {
                p.shell.line = before.clone();
            }
        };
        let Some(s) = &self.slash else {
            if plain {
                self.slash_open(id, code, text, before.as_deref() == Some(""));
            }
            return false;
        };
        if s.pane != id {
            self.close_slash();
            return false;
        }
        let n = self.slash_rows(&s.typed, s.mid).len();
        match code {
            KeyCode::ArrowDown | KeyCode::ArrowUp if plain => {
                restore(self);
                if let Some(s) = &mut self.slash {
                    s.selected = if code == KeyCode::ArrowDown { (s.selected + 1).min(n.saturating_sub(1)) } else { s.selected.saturating_sub(1) };
                    s.first = s.first.min(s.selected).max((s.selected + 1).saturating_sub(SHOWN));
                }
                self.full = true;
                self.redraw();
                true
            }
            KeyCode::Escape => {
                restore(self);
                self.close_slash();
                true
            }
            KeyCode::Tab | KeyCode::Enter | KeyCode::NumpadEnter if plain && n > 0 => {
                restore(self);
                self.slash_take(event_loop);
                true
            }
            KeyCode::Backspace => {
                let gone = self.slash.as_mut().is_some_and(|s| s.typed.pop().is_none());
                if gone {
                    self.close_slash();
                } else {
                    self.slash_narrowed();
                }
                false
            }
            _ if plain && !text.is_empty() && !text.chars().any(char::is_control) => {
                // A second slash, or a space mid-line: a path, or words,
                // after all.
                let mid = self.slash.as_ref().is_some_and(|s| s.mid);
                let has_word = self.slash.as_ref().is_some_and(|s| s.typed.contains(' '));
                if (text.contains('/') && !has_word) || (mid && text.contains(char::is_whitespace)) {
                    self.close_slash();
                    return false;
                }
                if let Some(s) = &mut self.slash {
                    s.typed.push_str(text);
                }
                self.slash_narrowed();
                false
            }
            // Anything else, Ctrl C, the arrows across: the list goes and
            // the key is the shell's.
            _ => {
                self.close_slash();
                false
            }
        }
    }

    /// The list opened, when the line now calls for it: a `/` typed on an
    /// empty line; a space, a `/` and a first letter mid-line that start
    /// the name of something that puts text on the line; or the line
    /// rubbed back to either.
    fn slash_open(&mut self, id: PaneId, code: KeyCode, text: &str, was_empty: bool) {
        if text == "/" && was_empty {
            self.slash = Some(Slash { pane: id, typed: String::new(), selected: 0, first: 0, mid: false });
            self.full = true;
            return self.redraw();
        }
        let typing = !text.is_empty() && !text.contains('/') && !text.chars().any(|c| c.is_control() || c.is_whitespace());
        if code != KeyCode::Backspace && !typing {
            return;
        }
        let Some(line) = self.panes.get(&id).filter(|p| p.shell.at_prompt).and_then(|p| p.shell.line.clone()) else { return };
        let Some(at) = line.rfind('/') else { return };
        let (head, typed) = (&line[..at], &line[at + 1..]);
        if typed.contains(char::is_whitespace) {
            return;
        }
        let mid = !head.is_empty();
        // Mid-line, only right after a space, and while typing only on the
        // first letter: words further on are left alone.
        if mid && (!head.ends_with(char::is_whitespace) || typed.is_empty() || (code != KeyCode::Backspace && typed.chars().count() != 1)) {
            return;
        }
        if !mid && code != KeyCode::Backspace {
            return;
        }
        if !self.slash_rows(typed, mid).is_empty() {
            self.slash = Some(Slash { pane: id, typed: typed.to_string(), selected: 0, first: 0, mid });
            self.full = true;
            self.redraw();
        }
    }

    /// What is on the command line, followed key by key: printing keys
    /// add, Backspace takes away, Ctrl U and Ctrl C empty it; any other
    /// key makes it unknown until the next prompt.
    fn follow_line(&mut self, id: PaneId, code: KeyCode, text: &str, plain: bool) {
        let ctrl = self.mods.control_key();
        let Some(p) = self.panes.get_mut(&id) else { return };
        // A shell without marks (a plain bash, ssh to a box): followed from
        // whenever it has the terminal to itself, and each line entered kept
        // in its history, for the ⌄ (approximate: no exit, no place).
        let unmarked = !p.shell.marked;
        let enter = matches!(code, KeyCode::Enter | KeyCode::NumpadEnter);
        if unmarked && p.shell.line.is_none() && !p.pty.busy() {
            p.shell.line = Some(String::new());
        }
        if unmarked && enter {
            if let Some(cmd) = p.shell.line.clone().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()) {
                p.shell.history.retain(|h| *h != cmd);
                p.shell.history.push(cmd);
                // Its header's ⌄ shows, now there is something to list.
                p.full = true;
                if p.shell.history.len() > 500 {
                    p.shell.history.remove(0);
                }
            }
        }
        let line = &mut p.shell.line;
        if enter {
            p.shell.entered = line.clone();
        }
        let next = match code {
            KeyCode::KeyU | KeyCode::KeyC if ctrl => {
                p.shell.expanded = false;
                Some(String::new())
            }
            KeyCode::Backspace if plain => line.take().map(|mut l| {
                l.pop();
                l
            }),
            // A space after a history word (!!, !str, ^old^new): the shell has
            // put what it stands for on the line, which only the screen shows.
            _ if plain && text == " " && line.as_deref().is_some_and(history_word) => {
                p.shell.expanded = true;
                line.take().map(|l| l + text)
            }
            _ if plain && !text.is_empty() && !text.chars().any(char::is_control) => line.take().map(|l| l + text),
            KeyCode::ShiftLeft | KeyCode::ShiftRight | KeyCode::ControlLeft | KeyCode::ControlRight | KeyCode::AltLeft | KeyCode::AltRight => line.take(),
            _ => None,
        };
        *line = next;
    }

    /// After what is typed changed: back to the first row, or the list
    /// gone when nothing matches.
    fn slash_narrowed(&mut self) {
        let (typed, mid) = self.slash.as_ref().map(|s| (s.typed.clone(), s.mid)).unwrap_or_default();
        if self.slash_rows(&typed, mid).is_empty() && (mid || self.slash_arg_command(&typed).is_none()) {
            return self.close_slash();
        }
        if let Some(s) = &mut self.slash {
            s.selected = 0;
            s.first = 0;
        }
        self.full = true;
        self.redraw();
    }

    pub(super) fn close_slash(&mut self) {
        if self.slash.take().is_some() {
            self.full = true;
            self.redraw();
        }
    }

    /// The pick taken. A command that wants a word, taken with only its
    /// name typed, is filled in on the line for the word to be picked;
    /// anything else rubs out the `/…` and is done.
    fn slash_take(&mut self, event_loop: &ActiveEventLoop) {
        let Some(s) = &self.slash else { return };
        let (id, typed, selected, mid) = (s.pane, s.typed.clone(), s.selected, s.mid);
        let rows = self.slash_rows(&typed, mid);
        let Some(row) = rows.get(selected) else { return };
        let write = |app: &mut App, bytes: &[u8]| {
            for t in app.input_targets(id) {
                if let Some(p) = app.panes.get(&t) {
                    p.pty.write(bytes);
                }
            }
        };
        // A command that takes a word: its name and a space on the line,
        // and the list of its words.
        if let Some(name) = row.label.strip_suffix(" …") {
            let rest = format!("{name} ");
            let add = rest.strip_prefix(typed.as_str()).map(str::to_string).unwrap_or_else(|| {
                write(self, &vec![0x7f; typed.chars().count()]);
                rest.clone()
            });
            write(self, add.as_bytes());
            if let Some(p) = self.panes.get_mut(&id) {
                p.shell.line = Some(format!("/{rest}"));
            }
            if let Some(s) = &mut self.slash {
                s.typed = rest;
                s.selected = 0;
                s.first = 0;
            }
            self.full = true;
            return self.redraw();
        }
        let label = row.label.clone();
        // The `/` and what follows it, rubbed out from the line.
        if let Some(p) = self.panes.get_mut(&id) {
            let cut = format!("/{typed}");
            p.shell.line = p.shell.line.take().and_then(|l| l.strip_suffix(cut.as_str()).map(str::to_string));
        }
        write(self, &vec![0x7f; typed.chars().count() + 1]);
        self.slash = None;
        self.full = true;
        let (name, arg) = label.split_once(' ').map(|(n, a)| (n.to_string(), a.to_string())).unwrap_or((label.clone(), String::new()));
        let Some(c) = self.slash_commands().into_iter().find(|c| c.name == name) else { return };
        self.slash_apply(id, c.does, &arg, event_loop);
    }

    /// A slash command done, for pane `id`; `arg` is the word after it.
    pub(super) fn slash_apply(&mut self, id: PaneId, does: Does, arg: &str, event_loop: &ActiveEventLoop) {
        let write = |app: &mut App, bytes: &[u8]| {
            for t in app.input_targets(id) {
                if let Some(p) = app.panes.get(&t) {
                    p.pty.write(bytes);
                }
            }
        };
        match does {
            Does::Act(a) => self.run(a, event_loop),
            Does::Insert(text) => self.slash_insert(id, &text),
            Does::Run(cmd) => write(self, format!("{cmd}\r").as_bytes()),
            // The terminal in this pane renamed, in every window and the
            // sidebar, whatever title its program sets; with no name, in
            // place where its name is shown.
            Does::Rename => {
                let (k, sid) = crate::mux::split_id(id);
                match arg.trim() {
                    "" => self.rename_terminal(k, sid),
                    name => self.name_terminal(k, sid, name),
                }
            }
            // The workspace you are in: in its tab, or named outright.
            Does::RenameWs => match arg.trim() {
                "" => self.run(Action::Rename, event_loop),
                name => {
                    let cur = self.current;
                    if let Some(ws) = self.workspaces.get_mut(cur) {
                        ws.name = name.to_string();
                        self.unsaved = true;
                        self.set_title();
                        self.full = true;
                    }
                }
            },
            Does::Scroll => self.open_scroll_mode(id, None),
            Does::Grep => self.open_scroll_mode(id, Some(arg.trim())),
        }
        self.redraw();
    }

    /// Text put on the command line, counted as typed.
    fn slash_insert(&mut self, id: PaneId, text: &str) {
        for t in self.input_targets(id) {
            if let Some(p) = self.panes.get(&t) {
                p.pty.write(text.as_bytes());
            }
        }
        if let Some(p) = self.panes.get_mut(&id) {
            if let Some(l) = &mut p.shell.line {
                l.push_str(text);
            }
        }
    }

    /// The list, by the cursor: under it, or over it near the bottom.
    pub(super) fn draw_slash(&mut self) {
        let Some(s) = &self.slash else { return };
        let (id, typed, selected, first, mid) = (s.pane, s.typed.clone(), s.selected, s.first, s.mid);
        let Some(p) = self.panes.get(&id) else { return };
        if !p.rect.contains(p.content.x, p.content.y) {
            return;
        }
        let cur = p.term.cursor();
        let (cw, ch) = (self.fonts.cell_w, self.fonts.cell_h);
        let (content, bounds) = (p.content, p.rect);
        let rows = self.slash_rows(&typed, mid);
        // Its left at the slash, one column back from the cursor.
        let x = content.x + (cur.x as i32 - 1 - typed.chars().count() as i32).max(0) * cw;
        let below = content.y + (cur.y as i32 + 1) * ch + self.px(4.0);
        let above = content.y + cur.y as i32 * ch - self.px(4.0);
        self.draw_command_list(&rows, selected, first, x, below, above, false, bounds);
    }

    /// A list of slash commands at `x`: its top at `below`, or its bottom
    /// at `above` when it is asked to rise or would not fit under.
    #[allow(clippy::too_many_arguments)]
    /// Kept inside `bounds` (its pane): in a narrow one, the group at the
    /// right goes first, then what each does is cut short, then the names.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn draw_command_list(&mut self, rows: &[Row], selected: usize, first: usize, x: i32, below: i32, above: i32, rise: bool, bounds: Rect) {
        let c = self.cur_theme.chrome();
        let scale = self.scale;
        let px = |v: f32| (v * scale).round() as i32;
        let (uh, sh) = (self.fonts.ui.height, self.fonts.small.height);
        let row_h = uh + px(10.0);
        let shown: Vec<(usize, Row)> = rows.iter().cloned().enumerate().skip(first).take(SHOWN).collect();
        if shown.is_empty() {
            return;
        }
        let mut name_w = shown.iter().map(|(_, r)| if r.bare { self.fonts.mono.width(&r.label) } else { self.fonts.ui.width(&format!("/{}", r.label)) }).max().unwrap_or(0);
        let mut what_w = shown.iter().map(|(_, r)| self.fonts.small.width(&r.what)).max().unwrap_or(0);
        let mut kind_w = shown.iter().map(|(_, r)| self.fonts.small.width(r.kind)).max().unwrap_or(0);
        // The room it has: its pane, less a margin, and the window.
        let room = (bounds.w - px(16.0)).min(self.canvas.width - px(16.0)).max(px(120.0));
        let gap = px(16.0);
        let width = |n: i32, w: i32, k: i32| px(12.0) + n + if w > 0 { gap + w } else { 0 } + if k > 0 { gap + k } else { 0 } + px(12.0);
        if width(name_w, what_w, kind_w) > room {
            kind_w = 0;
        }
        if width(name_w, what_w, kind_w) > room {
            // What each does gets what is left, if that is worth showing.
            what_w = (room - width(name_w, 0, 0) - gap).max(0);
            if what_w < px(60.0) {
                what_w = 0;
            }
        }
        if width(name_w, what_w, kind_w) > room {
            name_w = room - px(24.0);
        }
        let w = width(name_w, what_w, kind_w).min(room);
        let h = shown.len() as i32 * row_h + px(8.0);
        let lo = bounds.x.max(0) + px(8.0);
        let hi = (bounds.x + bounds.w).min(self.canvas.width) - w - px(8.0);
        let x = x.min(hi).max(lo);
        let fits_below = below + h <= self.canvas.height - px(8.0);
        let y = if !rise && fits_below { below } else { (above - h).max(px(8.0)) };
        let r = Rect { x, y, w, h };
        let area = Rect { x: r.x - px(20.0), y: r.y - px(20.0), w: r.w + px(40.0), h: r.h + px(40.0) };
        self.float_save(area);
        self.canvas.panel(r, px(8.0), c.panel, c.edge);
        let lit_row = mix(c.panel, c.text, if self.cur_theme.dark { 36 } else { 22 });
        for (k, (i, row)) in shown.iter().enumerate() {
            let top = r.y + px(4.0) + k as i32 * row_h;
            let picked = *i == selected;
            // The row picked: the right-click menu's soft grey, its text as
            // it was; never the accent.
            if picked {
                self.canvas.round_fill(Rect { x: r.x + px(4.0), y: top, w: r.w - px(8.0), h: row_h }, px(6.0), lit_row, 255);
            }
            let (main, dim) = (c.text, c.dim);
            let ty = top + (row_h - uh) / 2;
            let nx = r.x + px(12.0);
            if row.bare {
                let mh = self.fonts.mono.height;
                self.canvas.text_fit(&mut self.fonts.mono, &row.label, nx, top + (row_h - mh) / 2, name_w, main, r);
            } else {
                self.canvas.text_fit(&mut self.fonts.ui, &format!("/{}", row.label), nx, ty, name_w, main, r);
            }
            if what_w > 0 {
                let wx = nx + name_w + gap;
                let room = (r.x + r.w - px(12.0) - if kind_w > 0 { kind_w + gap } else { 0 } - wx).max(0);
                self.canvas.text_fit(&mut self.fonts.small, &row.what, wx, top + (row_h - sh) / 2, room, dim, r);
            }
            if kind_w > 0 {
                let kw = self.fonts.small.width(row.kind);
                self.canvas.text(&mut self.fonts.small, row.kind, (r.x + r.w - px(12.0) - kw) as f32, top + (row_h - sh) / 2, if picked { dim } else { c.faint }, r);
            }
        }
        self.damage.push(area);
    }
}

fn kind_of(d: &Does) -> &'static str {
    match d {
        Does::Act(_) | Does::Rename | Does::Scroll | Does::Grep => "pane",
        Does::RenameWs => "workspace",
        Does::Insert(_) | Does::Run(_) => "yours",
    }
}

/// Whether a command line ends in a word the shell's history expands:
/// !!, !str, !?str, !$, !n, or ^old^new.
fn history_word(line: &str) -> bool {
    let word = line.rsplit(char::is_whitespace).next().unwrap_or("");
    (word.starts_with('!') && word.len() > 1 && !word.starts_with("!=")) || (word.starts_with('^') && word[1..].contains('^'))
}
