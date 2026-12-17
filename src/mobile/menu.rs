//! Long press, as Android's: it takes while the finger is still down (a
//! heavy click), and what was held opens a menu of what one wants with it
//! at that moment (the user, 2026-12-16: "users long press to get context
//! menu .. and it should have reasonable options that users need at that
//! moment"). A terminal on the list, a workspace, a machine, the folder,
//! a command, a choice of Claude's, a row of Ctrl K; an icon button says
//! its name; the arrow keys repeat while held; terminal text keeps its
//! line pick.

use super::*;
use crate::canvas::{icons, mix};

/// What a menu's row does.
#[derive(Clone, PartialEq, Debug)]
pub(crate) enum MenuAct {
    Open(u64),
    Rename(u64),
    /// Copy this, and say so in a word.
    Copy(String, &'static str),
    /// Lazily copy a command's output only when tapped (avoids 2,000-row scan on long press).
    CopyOutput(u64, usize),
    /// A new terminal in this folder.
    NewIn(String),
    /// Type this into the terminal shown.
    Type(String),
    Close(u64),
    /// The workspace's terminal shown last, or the list narrowed to it.
    OpenWs(usize),
    ShowWs(usize),
    Machine(usize),
    Reconnect,
    /// A command again, in the terminal shown or a new one.
    Run(String),
    RunNew(String),
    GoRow(u64),
    Answer(u8),
    Next(i32),
    CopyScreen,
    Paste,
    /// As the desktop's Clear: the screen and what scrolled off gone, and
    /// Ctrl L for the shell to draw its prompt again at the top.
    Clear,
    Find,
}

#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Menu {
    pub title: String,
    pub under: String,
    pub rows: Vec<(char, String, MenuAct)>,
}

impl Mobile {
    /// A long press took, at `(x, y)`, the finger still down.
    pub(super) fn long_press(&mut self, x: f32, y: f32) {
        let (x, y) = (x as i32, y as i32);
        let hit = self.hit_at(x, y);
        let menu = match hit {
            Some(Hit::Row(id)) => Some(self.term_menu(id)),
            Some(Hit::Title) => self.current.map(|id| {
                let mut m = self.term_menu(id);
                m.rows.retain(|r| !matches!(r.2, MenuAct::Open(_)));
                m.rows.insert(0, (icons::CHEVRON_RIGHT, "Next terminal".into(), MenuAct::Next(1)));
                m.rows.insert(1, (icons::CHEVRON_LEFT, "Terminal before".into(), MenuAct::Next(-1)));
                m
            }),
            Some(Hit::Chip(Some(wi))) => Some(self.ws_menu(wi)),
            Some(Hit::MoreWs) => self.current.and_then(|id| self.workspaces.iter().position(|w| w.panes.contains(&id))).map(|wi| self.ws_menu(wi)),
            Some(Hit::Machines) => {
                let name = self.machine();
                self.prefs.machines.iter().position(|m| m.0 == name).map(|i| self.machine_menu(i))
            }
            Some(Hit::Machine(i)) => Some(self.machine_menu(i)),
            Some(Hit::Folder) => self.current.map(|id| self.folder_menu(self.folder_of(id))),
            Some(Hit::TCmd(i)) => self.cmd_menu(i),
            Some(Hit::Answer(n)) => self.answers.iter().find(|a| a.0 == n).map(|(n, words)| Menu { title: format!("{n}. {words}"), under: "Claude's choice".into(), rows: vec![(icons::CHECK, format!("Send {n}"), MenuAct::Answer(*n))] }),
            Some(Hit::Pick(i)) => match self.picks.get(i).cloned() {
                Some(finder::Pick::Term(id)) => Some(self.term_menu(id)),
                Some(finder::Pick::Folder(f)) => Some(self.folder_menu(f)),
                Some(finder::Pick::Fill(cmd)) => Some(self.history_menu(cmd)),
                Some(finder::Pick::Line(_, line)) => Some(Menu { title: line.clone(), under: "A line it printed".into(), rows: vec![(icons::COPY, "Copy".into(), MenuAct::Copy(line.clone(), "Copied")), (icons::TERMINAL, "Type it".into(), MenuAct::Type(line))] }),
                Some(finder::Pick::Workspace(wi)) => Some(self.ws_menu(wi)),
                Some(finder::Pick::Machine(mi)) => Some(self.machine_menu(mi)),
                _ => None,
            },
            // An icon button: its name, as Android's tooltips.
            Some(Hit::Act(a)) if !self.sheet.open() => {
                self.say(a.word());
                return;
            }
            Some(Hit::Info) => {
                self.say("This terminal");
                return;
            }
            Some(Hit::More) => {
                self.say("Actions");
                return;
            }
            Some(Hit::Back) => {
                self.say("Back to the list");
                return;
            }
            // The terminal: the desktop's right-click menu on a pane, as
            // far as a phone has it (the user: "clear is needed"), the line
            // held first.
            None if self.term_area().contains(x, y) => self.current.map(|id| {
                let line = self.pick_at(x, y, true).map(|p| p.text).unwrap_or_default();
                self.pane_menu(id, line)
            }),
            _ => None,
        };
        match menu {
            Some(m) => {
                self.menu_armed = None;
                self.sheet_of = SheetOf::Menu(Rc::new(m));
                self.sheet.go(true);
            }
            None => self.tap(x as f32, y as f32),
        }
        self.dirty = true;
    }

    fn term_menu(&self, id: u64) -> Menu {
        let folder = self.folder_of(id);
        let mut rows = Vec::new();
        if self.current != Some(id) || self.home {
            rows.push((icons::TERMINAL, "Open".to_string(), MenuAct::Open(id)));
        }
        rows.push((icons::PENCIL, "Rename…".into(), MenuAct::Rename(id)));
        rows.push((icons::COPY, "Copy folder path".into(), MenuAct::Copy(folder.clone(), "Copied the path")));
        rows.push((icons::PLUS, "New terminal here".into(), MenuAct::NewIn(folder.clone())));
        rows.push((icons::CLOSE, "Close terminal".into(), MenuAct::Close(id)));
        let ws = self.workspaces.iter().find(|w| w.panes.contains(&id)).map(|w| w.name.clone()).unwrap_or_default();
        Menu { title: self.name_of(id), under: if ws.is_empty() { folder } else { format!("{ws} · {folder}") }, rows }
    }

    /// A long press on the terminal: the desktop pane's right-click menu
    /// (Rename, Find, Copy output, Clear, Close…) less what a phone has no
    /// room for (splits, pop out), with the line held to copy.
    pub(super) fn pane_menu(&self, id: u64, line: String) -> Menu {
        let mut rows = Vec::new();
        if !line.trim().is_empty() {
            rows.push((icons::COPY, "Copy this line".to_string(), MenuAct::Copy(line.trim().to_string(), "Copied the line")));
        }
        rows.push((icons::COPY, "Copy screen".into(), MenuAct::CopyScreen));
        rows.push((icons::CLIPBOARD, "Paste".into(), MenuAct::Paste));
        let last = self.terms.get(&id).map_or(0, |t| t.commands.len());
        if last > 0 {
            rows.push((icons::CLIPBOARD, "Copy output".into(), MenuAct::CopyOutput(id, last - 1)));
        }
        rows.push((icons::CLOSE, "Clear".into(), MenuAct::Clear));
        rows.push((icons::SEARCH, "Find".into(), MenuAct::Find));
        rows.push((icons::PENCIL, "Rename…".into(), MenuAct::Rename(id)));
        rows.push((icons::PLUS, "New terminal here".into(), MenuAct::NewIn(self.folder_of(id))));
        rows.push((icons::CLOSE, "Close terminal".into(), MenuAct::Close(id)));
        Menu { title: self.name_of(id), under: self.folder_of(id), rows }
    }

    fn ws_menu(&self, wi: usize) -> Menu {
        let w = &self.workspaces[wi];
        let n = w.panes.iter().filter(|p| self.terms.contains_key(p)).count();
        let first_folder = w.panes.iter().find(|p| self.terms.contains_key(p)).map(|p| self.folder_of(*p)).unwrap_or_default();
        let mut rows = vec![(icons::TERMINAL, "Open its last terminal".to_string(), MenuAct::OpenWs(wi)), (icons::SEARCH, "Show only this on the list".into(), MenuAct::ShowWs(wi))];
        if !first_folder.is_empty() {
            rows.push((icons::PLUS, format!("New terminal in {first_folder}"), MenuAct::NewIn(first_folder)));
        }
        Menu { title: w.name.clone(), under: if n == 1 { "1 terminal".into() } else { format!("{n} terminals") }, rows }
    }

    fn machine_menu(&self, i: usize) -> Menu {
        let name = self.prefs.machines.get(i).map(|m| m.0.clone()).unwrap_or_default();
        let here = name == self.machine();
        let mut rows = Vec::new();
        if here {
            rows.push((icons::RESTART, "Reconnect".to_string(), MenuAct::Reconnect));
        } else {
            rows.push((icons::MONITOR, format!("Go to {name}"), MenuAct::Machine(i)));
        }
        rows.push((icons::COPY, "Copy its name".into(), MenuAct::Copy(name.clone(), "Copied")));
        let under = if here {
            match &self.link {
                Link::Up => "Connected".to_string(),
                Link::Reaching => "Connecting".to_string(),
                Link::Down(why) => why.clone(),
            }
        } else {
            "Machine".into()
        };
        Menu { title: name, under, rows }
    }

    fn folder_menu(&self, folder: String) -> Menu {
        Menu {
            title: folder.clone(),
            under: format!("on {}", self.machine()),
            rows: vec![
                (icons::COPY, "Copy path".into(), MenuAct::Copy(folder.clone(), "Copied the path")),
                (icons::PLUS, "New terminal here".into(), MenuAct::NewIn(folder.clone())),
                (icons::TERMINAL, "Type it".into(), MenuAct::Type(folder)),
            ],
        }
    }

    fn cmd_menu(&self, i: usize) -> Option<Menu> {
        let id = self.current?;
        let c = self.terms.get(&id)?.commands.get(i)?;
        let (line, row) = (c.line.clone(), c.row);
        Some(Menu {
            title: line.clone(),
            under: "A command it ran".into(),
            rows: vec![
                (icons::COPY, "Copy".into(), MenuAct::Copy(line.clone(), "Copied")),
                (icons::CLIPBOARD, "Copy its output".into(), MenuAct::CopyOutput(id, i)),
                (icons::RESTART, "Run again".into(), MenuAct::Run(line.clone())),
                (icons::ARROW_DOWN, "Go to it".into(), MenuAct::GoRow(row)),
            ],
        })
    }

    fn history_menu(&self, cmd: String) -> Menu {
        Menu {
            title: cmd.clone(),
            under: "From your history".into(),
            rows: vec![
                (icons::PLAY, "Run here".into(), MenuAct::Run(cmd.clone())),
                (icons::PLUS, "Run in a new terminal".into(), MenuAct::RunNew(cmd.clone())),
                (icons::COPY, "Copy".into(), MenuAct::Copy(cmd, "Copied")),
            ],
        }
    }

    /// A row of the menu, tapped.
    pub(super) fn menu_do(&mut self, i: usize) {
        let SheetOf::Menu(m) = &self.sheet_of else { return };
        let Some(act) = m.rows.get(i).map(|r| r.2.clone()) else { return };
        // Close asks: the first tap arms it.
        if matches!(act, MenuAct::Close(_)) && self.menu_armed != Some(i) {
            self.menu_armed = Some(i);
            self.dirty = true;
            return;
        }
        self.sheet.go(false);
        self.menu_armed = None;
        match act {
            MenuAct::Open(id) => self.show(id),
            MenuAct::Rename(id) => {
                self.show(id);
                self.open_finder();
                self.pick(finder::Pick::Rename);
            }
            MenuAct::Copy(text, said) => {
                let ok = !text.is_empty() && platform::copy(&text);
                self.say(if ok { said } else { "Nothing to copy" });
            }
            MenuAct::CopyOutput(id, idx) => {
                let text = self.cmd_output_of(id, idx);
                let ok = !text.is_empty() && platform::copy(&text);
                self.say(if ok { "Copied its output" } else { "Nothing to copy" });
            }
            MenuAct::NewIn(folder) => self.start("", &folder),
            MenuAct::Type(text) => self.send(text.as_bytes()),
            MenuAct::Close(id) => {
                if let Some(c) = &self.client {
                    c.close(id);
                }
                if self.current == Some(id) {
                    self.go_home();
                }
                self.say("Closed");
            }
            MenuAct::OpenWs(wi) => {
                let found = self.workspaces.get(wi).and_then(|ws| self.prefs.recent.iter().copied().find(|r| ws.panes.contains(r)).or_else(|| ws.panes.iter().copied().find(|p| self.terms.contains_key(p))));
                if let Some(id) = found {
                    self.show(id);
                }
            }
            MenuAct::ShowWs(wi) => {
                self.ws_filter = Some(wi);
                self.list_y = 0.0;
                if !self.home {
                    self.go_home();
                }
            }
            MenuAct::Machine(i) => self.switch_machine(i),
            MenuAct::Reconnect => self.set_do(settings::SetHit::Reconnect),
            MenuAct::Run(cmd) => self.send(format!("{cmd}\r").as_bytes()),
            MenuAct::RunNew(cmd) => {
                let cwd = self.current.and_then(|c| self.terms.get(&c)).map(|t| t.cwd.clone()).unwrap_or_default();
                self.start(&cmd, &cwd);
            }
            MenuAct::GoRow(row) => {
                if let Some(t) = self.current.and_then(|c| self.terms.get_mut(&c)) {
                    t.vt.scroll_to(row);
                    t.fling = 0.0;
                }
                if self.right.open() {
                    self.close_term_page();
                }
            }
            MenuAct::Answer(n) => self.send(n.to_string().as_bytes()),
            MenuAct::Next(by) => self.next_round(by),
            MenuAct::CopyScreen => self.act(input::Act::CopyScreen),
            MenuAct::Paste => self.act(input::Act::Paste),
            MenuAct::Find => self.act(input::Act::Find),
            MenuAct::Clear => {
                if let Some(t) = self.current.and_then(|c| self.terms.get_mut(&c)) {
                    t.vt.clear();
                    t.commands.clear();
                }
                self.send(b"\x0c");
            }
        }
        self.dirty = true;
    }

    /// The menu, as a sheet: what was held, then its rows.
    pub(super) fn draw_menu(&mut self, p: f32) {
        let SheetOf::Menu(m) = &self.sheet_of else { return };
        let m = Rc::clone(m);
        let c = self.theme.chrome();
        let s = self.scale;
        let (w, h) = (self.canvas.width, self.canvas.height);
        let row_h = dp(s, 52.0);
        let (title_h, sub_h, body_h) = (self.ty.title.height, self.ty.sub.height, self.ty.body.height);
        let head = dp(s, 26.0) + title_h + if m.under.is_empty() { 0 } else { sub_h + dp(s, 2.0) } + dp(s, 12.0);
        let sh = head + m.rows.len() as i32 * row_h + dp(s, 14.0) + self.bottom_inset();
        let y = h - (p * sh as f32).round() as i32;
        let ground = self.ground();
        let panel = Rect { x: 0, y, w, h: sh + dp(s, 24.0) };
        self.canvas.round_fill(panel, dp(s, 24.0), ground, 255);
        self.hits.push((panel, Hit::Panel));
        let grab = Rect { x: (w - dp(s, 36.0)) / 2, y: y + dp(s, 10.0), w: dp(s, 36.0), h: dp(s, 4.0) };
        self.canvas.round_fill(grab, dp(s, 2.0), mix(ground, c.text, 70), 255);
        let tx = dp(s, 24.0);
        self.canvas.text_fit(&mut self.ty.title, &m.title, tx, y + dp(s, 26.0), w - 2 * tx, c.text, panel);
        if !m.under.is_empty() {
            self.canvas.text_fit(&mut self.ty.sub, &m.under, tx, y + dp(s, 26.0) + title_h + dp(s, 2.0), w - 2 * tx, c.dim, panel);
        }
        let card = Rect { x: dp(s, 14.0), y: y + head, w: w - dp(s, 28.0), h: m.rows.len() as i32 * row_h };
        self.canvas.round_fill(card, dp(s, 16.0), mix(ground, c.text, 16), 255);
        for (i, (icon, word, act)) in m.rows.iter().enumerate() {
            let r = Rect { x: card.x, y: card.y + i as i32 * row_h, w: card.w, h: row_h };
            let armed = self.menu_armed == Some(i);
            let warn = matches!(act, MenuAct::Close(_));
            let ink = if warn { 0xE5787A } else { c.text };
            if armed {
                self.canvas.round_fill(r, dp(s, 16.0), mix(ground, 0xE5484D, 60), 255);
            }
            let ib = Rect { x: r.x + dp(s, 14.0), y: r.y, w: dp(s, 22.0), h: r.h };
            self.canvas.icon_in(*icon, ib, dp(s, 18.0), if warn { ink } else { c.dim });
            let word = if armed { "Tap again to close" } else { word.as_str() };
            self.canvas.text_fit(&mut self.ty.body, word, ib.x + ib.w + dp(s, 14.0), r.y + (row_h - body_h) / 2, r.w - dp(s, 64.0), ink, r);
            self.hits.push((r, Hit::Menu(i)));
        }
    }
}
