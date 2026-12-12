//! What floats over the panes: the palette (Cmd-K) and the right-click
//! menu, both drawn as jog draws its own, a panel with the pick filled in.

use super::*;
use crate::field::{Outcome, TextField};
use crate::palette::{self, Action, Item, Mode, Palette};


/// The right-click menu: items, with lines between groups (None). Rows
/// whose action is Submenu(n) open `children[n]` beside them.
pub struct Menu {
    pub items: Vec<Option<Item>>,
    pub at: (i32, i32),
    pub hover: Option<usize>,
    pub children: Vec<Vec<Option<Item>>>,
    /// The submenu shown: the row it hangs from, and the row hovered in it.
    pub open: Option<(usize, Option<usize>)>,
    /// Beside `items` (or empty): a mark in its color before a row, and a
    /// cog after it that does its own thing (a project's settings, where
    /// the row puts the pane in it).
    pub icons: Vec<Option<(char, u32)>>,
    pub cogs: Vec<Option<Action>>,
    /// A chip's menu: a row at the top saying what it is (chipmenu.rs).
    pub head: Option<MenuHead>,
}

/// The row at the top of a chip's menu: its name, what it is (dim after
/// it), and a colour's swatch before them.
#[derive(Clone, Debug, PartialEq)]
pub struct MenuHead {
    pub title: String,
    pub sub: String,
    pub swatch: Option<u32>,
}

/// The widest a value at the right of a row is drawn (a path, a link),
/// cut with … where it would be wider: enough to tell what it is, not all
/// of it, so a menu stays as wide as a menu.
const HINT_ROOM: f32 = 120.0;
/// The widest a chip menu's head row's name is drawn.
const HEAD_ROOM: f32 = 200.0;

thread_local! {
    /// Whether the pointer was on a menu row's cog, last it moved.
    static COG_LIT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// A row's hint that is one of jot's icons (a tick: canvas::icons::CHECK),
/// drawn as the icon, not as a letter of the interface font.
fn hint_glyph(hint: &str) -> Option<char> {
    let mut chars = hint.chars();
    let c = chars.next()?;
    (chars.next().is_none() && ('\u{e000}'..='\u{f8ff}').contains(&c)).then_some(c)
}

/// A value at the right of a row, cut to `room` with …: a path from its
/// front, so its name stays, anything else at its end.
fn fit_hint(ui: &mut crate::font::UiFont, s: &str, room: i32) -> String {
    if ui.width(s) <= room {
        return s.to_string();
    }
    // A link without its scheme: its host is what tells it apart.
    let s = s.split_once("://").filter(|(p, _)| p.len() <= 5 && !p.contains('/')).map_or(s, |(_, r)| r);
    if ui.width(s) <= room {
        return s.to_string();
    }
    let chars: Vec<char> = s.chars().collect();
    let path = s.starts_with('/') || s.starts_with('~') || s.starts_with("..");
    for n in (1..chars.len()).rev() {
        let cut: String = if path { format!("…{}", chars[chars.len() - n..].iter().collect::<String>()) } else { format!("{}…", chars[..n].iter().collect::<String>()) };
        if ui.width(&cut) <= room {
            return cut;
        }
    }
    "…".into()
}


/// Where a menu, or a submenu, is drawn.
#[derive(Clone, Copy)]
pub struct MenuBox {
    pub rect: Rect,
    pub pad: i32,
    pub row_h: i32,
    pub sep_h: i32,
    /// The height of the head row and the line under it (0 without one).
    pub head: i32,
}

impl MenuBox {
    /// The top of each row.
    fn tops(&self, items: &[Option<Item>]) -> Vec<i32> {
        let mut top = self.rect.y + self.pad / 2 + self.head;
        items
            .iter()
            .map(|i| {
                let t = top;
                top += if i.is_some() { self.row_h } else { self.sep_h };
                t
            })
            .collect()
    }

    /// The item row at a point, not counting lines between groups.
    fn row_at(&self, items: &[Option<Item>], x: i32, y: i32) -> Option<usize> {
        if !self.rect.contains(x, y) {
            return None;
        }
        let tops = self.tops(items);
        (0..items.len()).find(|&i| items[i].is_some() && y >= tops[i] && y < tops[i] + self.row_h)
    }
}

pub struct Layout {
    pub panel: Rect,
    pub pad: i32,
    pub head: i32,
    pub row_h: i32,
    pub rows: usize,
}

impl App {
    fn recent_path() -> PathBuf {
        std::env::var_os("XDG_STATE_HOME").map(PathBuf::from).unwrap_or_else(|| pty::home().join(".local/state")).join("jot/palette-recent")
    }

    pub(super) fn load_recent(&mut self) {
        let text = std::fs::read_to_string(Self::recent_path()).unwrap_or_default();
        self.recent = text.lines().filter(|l| !l.is_empty()).map(str::to_string).collect();
    }

    pub(super) fn remember(&mut self, label: &str) {
        self.recent.retain(|l| l != label);
        self.recent.insert(0, label.to_string());
        self.recent.truncate(30);
        let path = Self::recent_path();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(path, self.recent.join("\n"));
    }

    pub(super) fn open_palette(&mut self) {
        self.open_palette_with("");
    }

    /// The palette with something already typed: `>` for the commands,
    /// on Ctrl P, as jog has it.
    pub(super) fn open_palette_with(&mut self, typed: &str) {
        self.menu = None;
        self.settings = None;
        let mut p = Palette::new();
        // `>` (Ctrl P) and the like: the chip, not the character.
        match typed.chars().next().and_then(palette::Scope::of) {
            Some(scope) => {
                p.scope = Some(scope);
                p.field = TextField::new(typed[1..].trim_start());
            }
            None => p.field = TextField::new(typed),
        }
        self.palette = Some(p);
        self.palette_changed();
    }

    fn palette_changed(&mut self) {
        let Some(mode) = self.palette.as_ref().map(|p| p.mode) else { return };
        if mode == Mode::Machine || mode == Mode::AddMachine {
            let typed = self.palette.as_ref().map(|p| p.typed()).unwrap_or_default();
            let matches = machine_items(&typed, mode == Mode::AddMachine);
            if let Some(p) = &mut self.palette {
                p.matches = matches;
                p.selected = 0;
                p.first = 0;
            }
        }
        if mode == Mode::Find {
            self.finder_typed();
        }
        self.full = true;
        self.redraw();
    }

    pub(super) fn close_overlay(&mut self) {
        if self.palette.take().is_some() | self.menu.take().is_some() {
            self.full = true;
            self.redraw();
        }
    }

    /// A key while the palette is open: all keys go to it.
    pub(super) fn palette_key(&mut self, event: &winit::event::KeyEvent, event_loop: &ActiveEventLoop) {
        let PhysicalKey::Code(code) = event.physical_key else { return };
        if self.finder_key(code, event_loop) {
            return;
        }
        let find = self.palette.as_ref().is_some_and(|p| p.mode == Mode::Find);
        let rows = if find { 8 } else { self.palette_layout().map_or(1, |l| l.rows) };
        let mods = self.mods;
        let ctrl = mods.control_key();
        // The clipboard, for Ctrl C, X and V in what is typed.
        let pasted = if ctrl && code == KeyCode::KeyV { self.clip_get(false) } else { None };
        let copied: std::cell::RefCell<Option<String>> = std::cell::RefCell::new(None);
        let Some(p) = &mut self.palette else { return };
        let outcome = match code {
            KeyCode::Escape => return self.close_overlay(),
            KeyCode::Enter | KeyCode::NumpadEnter => {
                return self.palette_run(event_loop);
            }
            KeyCode::ArrowUp => {
                p.step(-1, rows);
                Outcome::Moved
            }
            KeyCode::ArrowDown | KeyCode::Tab => {
                p.step(1, rows);
                Outcome::Moved
            }
            KeyCode::KeyP if ctrl => {
                p.step(-1, rows);
                Outcome::Moved
            }
            KeyCode::KeyN if ctrl => {
                p.step(1, rows);
                Outcome::Moved
            }
            KeyCode::PageUp => {
                p.step(-(rows as isize), rows);
                Outcome::Moved
            }
            KeyCode::PageDown => {
                p.step(rows as isize, rows);
                Outcome::Moved
            }
            _ => {
                let copied = &copied;
                p.field.key(code, mods, event.text.as_deref(), &mut || pasted.clone(), &mut |s| *copied.borrow_mut() = Some(s))
            }
        };
        if let Some(s) = copied.into_inner() {
            self.clip_set(s, false);
        }
        match outcome {
            Outcome::Changed => self.palette_changed(),
            Outcome::Moved => {
                self.finder_moved();
                self.full = true;
                self.redraw();
            }
            Outcome::Ignored => {}
        }
    }

    pub(super) fn palette_run(&mut self, event_loop: &ActiveEventLoop) {
        if self.finder_enter() {
            return;
        }
        let Some(p) = self.palette.take() else { return };
        self.full = true;
        if let Mode::RenameTerminal(k, sid) = p.mode {
            self.name_terminal(k, sid, &p.typed());
            return self.redraw();
        }
        if p.mode == Mode::NewProject {
            self.new_project(&p.typed());
            return self.redraw();
        }
        if p.mode == Mode::Rename {
            let name = p.typed().trim().to_string();
            if !name.is_empty() {
                self.ws_mut().name = name;
                self.unsaved = true;
                self.set_title();
            }
            return self.redraw();
        }
        // A machine as typed, when none listed is picked.
        if (p.mode == Mode::Machine || p.mode == Mode::AddMachine) && p.matches.is_empty() {
            let host = p.typed().trim().to_string();
            if !host.is_empty() {
                self.run(if p.mode == Mode::AddMachine { Action::AddMachine(host) } else { Action::Connect(host) }, event_loop);
            }
            return self.redraw();
        }
        let Some(item) = p.matches.get(p.selected).cloned() else { return self.redraw() };
        self.remember(&item.label);
        self.run(item.action, event_loop);
    }

    /// Does what the palette or the menu picked.
    pub(super) fn run(&mut self, action: Action, event_loop: &ActiveEventLoop) {
        self.full = true;
        match action {
            Action::Split(dir) => self.split(dir),
            Action::SplitBefore(dir) => self.split_side(dir, true),
            Action::Close => self.close_pane(event_loop),
            Action::EndPane => self.kill_terminal(false, event_loop),
            Action::KillTerminalNow => self.kill_terminal(true, event_loop),
            Action::ShowTerminal(k, sid) => {
                if let Some(at) = self.focused() {
                    self.take_terminal(k, sid, terminals::Place::Peek(at));
                }
            }
            Action::PickTerminal => self.terminal_picker(),
            Action::NewWindow => self.new_window(),
            Action::RestartAll => self.restart_all(),
            Action::RestoreLast => {
                let exe = std::env::current_exe().map(|e| std::path::PathBuf::from(e.to_string_lossy().trim_end_matches(" (deleted)"))).unwrap_or_else(|_| std::path::PathBuf::from("jot"));
                super::open_detached(&exe, &["restore".as_ref()]);
            }
            Action::QuakeFullWidth => self.quake_full_width(),
            Action::QuakeCenter => self.quake_center(),
            Action::QuakeResetHeight => self.quake_reset_height(),
            Action::QuakeHide => self.quake_hide(),
            Action::NewTerminalHere => self.new_terminal_here(),
            Action::NextTerminal => self.step_terminal(1),
            Action::PrevTerminal => self.step_terminal(-1),
            Action::SplitTerminal(k, sid) => {
                if let Some(at) = self.focused() {
                    self.take_terminal(k, sid, terminals::Place::Split(at, Dir::Across, false));
                }
            }
            Action::OpenInNewWindow(k, sid) => self.open_in_new_window(k, sid),
            Action::KillFree(k, sid) => self.kill_free(k, sid),
            Action::KillTerm(k, sid) => self.kill_term_now(k as usize, sid, event_loop),
            Action::RenameTerminal(k, sid) => self.rename_terminal(k, sid),
            Action::NewTerminalOn(k) => self.new_terminal_on(k),
            Action::Reconnect(k) => {
                if let Some(m) = self.machines.get(k) {
                    m.client.try_again();
                }
            }
            Action::KillFreeOn(k) => {
                for f in self.free_terminals().into_iter().filter(|f| f.k == k && !f.elsewhere) {
                    self.kill_free(f.k, f.sid);
                }
            }
            Action::RemoveMachine(k) => self.remove_machine(k),
            Action::QuitAll => {
                // Every pane ended, not left in the session.
                self.save_scrollback();
                self.popouts.clear();
                for p in self.panes.values_mut() {
                    p.pty.end = true;
                }
                self.panes.clear();
                event_loop.exit();
            }
            Action::NewPane => self.new_pane(),
            Action::Reopen => self.reopen(),
            Action::Zoom => {
                if !self.roam_shown {
                    let ws = self.ws_mut();
                    ws.zoom = if ws.zoom.is_some() { None } else { Some(ws.focus) };
                    self.changed();
                }
            }
            Action::Equalize => {
                self.ws_mut().root.equalize();
                self.changed();
            }
            Action::Only => self.only(),
            Action::GoTo(i) => self.go_to(i),
            Action::RanAt(wi, id, block) => {
                self.run(Action::Pane(wi, id), event_loop);
                self.go_to_block(id, block);
            }
            Action::Pane(wi, id) => {
                self.go_to(wi);
                self.roam_shown = false;
                if let Some(ws) = self.workspaces.get_mut(wi) {
                    if ws.zoom.is_some_and(|z| z != id) {
                        ws.zoom = None;
                    }
                }
                self.set_focus(id);
                self.relayout();
            }
            Action::NewWorkspace => self.new_workspace(),
            Action::Open(dir) => {
                self.add_workspace(&WorkspaceSpec { name: String::new(), cwd: Some(dir.display().to_string()), panes: vec![], split: None, layout: None, ..Default::default() });
                self.go_to(self.workspaces.len() - 1);
            }
            Action::Sidebar => self.toggle_sidebar(),
            Action::ConnectPrompt => {
                self.palette = Some(Palette::with(Mode::Machine, TextField::default()));
                self.palette_changed();
            }
            Action::Connect(host) => self.connect_pane(&host),
            Action::AddMachine(host) => self.add_machine(&host),
            Action::Rename if self.rename_workspace() => {}
            Action::Rename => {
                let name = self.ws().name.clone();
                // The name is all selected, to type over or to change.
                let mut field = TextField::new(&name);
                field.anchor = Some(0);
                self.palette = Some(Palette::with(Mode::Rename, field));
            }
            Action::ShowMachine(k) => self.show_machine(k),
            Action::WsAccent(name) => {
                let cur = self.current;
                if let Some(ws) = self.workspaces.get_mut(cur) {
                    ws.accent = name;
                }
                self.unsaved = true;
                self.retint();
                self.full = true;
            }
            // As Ctrl W: its terminals run on, Ctrl Shift T brings it back.
            Action::CloseWorkspace => self.delete_workspace(self.current, event_loop),
            Action::ReopenWorkspace => self.reopen_workspace(),
            // (usize::MAX from the palette: the one you are in.)
            Action::WorkspaceSave(wi) => self.save_workspace(if wi == usize::MAX { self.current } else { wi }),
            Action::WorkspaceRevert(wi) => self.revert_workspace(if wi == usize::MAX { self.current } else { wi }),
            Action::WorkspaceUndo(wi) => self.undo_layout(if wi == usize::MAX { self.current } else { wi }),
            Action::KeepPane(id) => self.keep_pane(id),
            Action::WorkspaceSaveAsNew(wi) => self.copy_workspace(wi, true),
            Action::WorkspaceDuplicate(wi) => self.copy_workspace(wi, false),
            Action::WorkspaceMove(wi, by) => self.move_workspace(wi, by),
            Action::WorkspaceDelete(wi) => self.delete_workspace(wi, event_loop),
            Action::WorkspaceRename(wi) => self.rename_workspace_at(wi),
            Action::GoPane(id) => self.go_pane(id),
            Action::AddMachinePrompt => self.add_machine_prompt(),
            Action::WorkspaceLook(wi) => {
                self.go_to(wi);
                self.open_settings();
                if let Some(s) = &mut self.settings {
                    s.section = 1;
                }
            }
            Action::Roam => self.toggle_roam(),
            Action::Clear => {
                if let Some(p) = self.focused().and_then(|f| self.panes.get_mut(&f)) {
                    p.term.clear();
                    // The shell draws its prompt again at the top.
                    p.pty.write(b"\x0c");
                    p.full = true;
                }
            }
            Action::Copy => self.copy(false),
            Action::Paste => self.paste(false),
            Action::ClipboardHistory => self.toggle_clips(),
            Action::FontLarger => self.set_font_size(self.font_size + 1.0),
            Action::FontSmaller => self.set_font_size(self.font_size - 1.0),
            Action::FontReset => self.set_font_size(self.config.font_size),
            Action::Settings => self.open_settings(),
            Action::SetProject(name) => self.set_project(name),
            Action::ProjectSettings(name) => self.open_project_settings(&name),
            Action::NewProject => self.new_project_prompt(),
            Action::PaneIcon(i) => self.set_pane_look(|l| l.icon = i),
            Action::PaneColor(c) => self.set_pane_look(|l| l.color = c),
            Action::PaneTheme(t) => self.set_pane_look(|l| l.theme = t),
            Action::PaneIconMenu => return self.open_pane_icon_menu(),
            Action::PaneColorMenu => return self.open_pane_color_menu(),
            Action::ResetPane => self.reset_pane(),
            Action::MoveToProject => {
                if let Some(id) = self.focused() {
                    let at = self.menu_at;
                    return self.open_project_menu(id, at);
                }
            }
            Action::Broadcast => self.toggle_broadcast(),
            Action::PopOut => self.pop_out(event_loop),
            Action::CopyOutput => self.copy_output_at(self.menu_at),
            Action::CopyCommand => self.copy_command_at(self.menu_at),
            Action::Rerun => self.rerun_at(self.menu_at),
            Action::Pin => {
                if let (Some(cmd), Some((id, _))) = (self.command_at(self.menu_at), self.pane_at(self.menu_at.0, self.menu_at.1)) {
                    self.pin_add(id, &cmd);
                }
            }
            Action::PinRun(id, i) => self.pin_run(id, i),
            Action::MiniRestore(id) => self.restore(id),
            Action::MiniFocus(id) => {
                self.restore(id);
                let ws = self.ws_mut();
                ws.zoom = Some(id);
                self.changed();
            }
            Action::MiniRestart(id) => self.restart(id),
            Action::MiniStop(id) => self.stop_job(id),
            Action::ToolsOpen(id) => self.tools_toggle(id, None, true),
            Action::PinNote => self.pin_selection(),
            Action::FindGo(id, k) => self.find_pick(id, k),
            Action::ToolsTab(id, k) => self.tools_show(id, super::tools::Tab::ALL[(k as usize).min(5)]),
            Action::ClipJoin(i) => self.clip_join_set(i),
            Action::ClipGroup(i) => self.clip_group_set(i),
            Action::ClipScope(id, i) => self.clip_scope_choose(id, i),
            Action::NoteLine(id, text) => self.add_note(id, &text, true),
            Action::QuickBar(id) => self.toggle_qbar(id),
            Action::QuickRun(id, cmd, bg) => self.quick_run(id, &cmd, bg),
            Action::QuickKeep(id, cmd, keep) => self.qbar_keep(id, &cmd, keep),
            Action::JobStop(id) => self.stop_job(id),
            Action::JobPause(id) => self.pause_job(id),
            Action::JobKill(id) => self.kill_job(id),
            Action::JobTee(id) => self.tee(id, ""),
            Action::JobQueue(id) => {
                self.set_focus(id);
                if self.bar.as_ref().is_none_or(|b| b.pane != id) {
                    self.bar = None;
                    self.toggle_bar();
                }
            }
            Action::JobShowRow(id) => self.hide_job_row(id, false),
            Action::JobOutput(id) => self.copy_job_output(id),
            Action::MiniCopyLine(id) => {
                if let Some(line) = self.panes.get(&id).map(|p| p.last_line.clone()) {
                    self.clip_set(line, false);
                }
            }
            Action::MiniClose(id) => self.close(id, event_loop),
            Action::MakeSpace => {
                if let Some((id, _)) = self.pane_at(self.menu_at.0, self.menu_at.1).or_else(|| self.focused().map(|f| (f, (0, 0)))) {
                    self.make_space(id);
                }
            }
            Action::SpaceToTerminal(id) => self.space_to_terminal(id),
            Action::SpaceRemove(id) => self.remove_space(id),
            Action::PinRemove(id, i) => self.pin_remove(id, i),
            Action::PinEdit(id, i) => {
                if let Some(cmd) = self.panes.get(&id).and_then(|p| p.pins.get(i)).map(|pin| pin.cmd.clone()) {
                    let busy = !self.pane_waiting(id);
                    self.open_editor_with(id, &cmd, busy);
                }
            }
            Action::EditCommand => self.edit_command_at(self.menu_at),
            Action::CommandLine => self.toggle_bar(),
            Action::Minimize => {
                if let Some(id) = self.focused() {
                    self.minimize(id);
                }
            }
            Action::MultiSkip(id) => self.toggle_multi_pane(id),
            Action::MultiAll => {
                if let Some(ws) = self.workspaces.get_mut(self.current) {
                    ws.left_out.clear();
                }
                self.refresh_panes();
            }
            Action::TeeStop(id) => self.stop_tee(id),
            Action::TeeOpen(id) => {
                if let Some(path) = self.panes.get(&id).and_then(|p| p.tee.as_ref()).map(|t| t.path.clone()) {
                    automate::run_detached(&format!("xdg-open '{}'", path.display().to_string().replace('\'', "")), &pty::home(), &[]);
                }
            }
            Action::TeeCopyPath(id) => {
                if let Some(path) = self.panes.get(&id).and_then(|p| p.tee.as_ref()).map(|t| t.path.display().to_string()) {
                    self.clip_set(path, false);
                }
            }
            Action::FilterStop(id) => self.stop_filter(id),
            Action::NotifyOff(id) => self.set_notify(id, false),
            Action::FieldCut | Action::FieldCopy | Action::FieldPaste | Action::FieldSelectAll if self.editor().is_some() => self.editor_menu_do(&action),
            Action::FieldCut | Action::FieldCopy | Action::FieldPaste | Action::FieldSelectAll => self.bar_field_do(&action),
            Action::Palette => self.open_palette(),
            Action::SendTo(from, path, to) => {
                let to = match to {
                    Some(h) => {
                        let k = self.machine(&h);
                        self.machines[k].added = true;
                        k
                    }
                    None => 0,
                };
                self.send_file(from, &path, to, None);
            }
            Action::Chip(d) => return self.chip_do(d),
            Action::MachinesSettings => {
                self.open_settings();
                if let Some(s) = &mut self.settings {
                    s.section = super::settings::MACHINES;
                }
            }
            a @ (Action::Scope(_)
            | Action::Unfold(_)
            | Action::Fill(_)
            | Action::CopyText(_)
            | Action::PaneAt(_)
            | Action::OpenUrl(_)
            | Action::RunBeside(_)
            | Action::RunHere(_)
            | Action::RestartPane(_)
            | Action::CopyLastOutput(_)
            | Action::NotifyPane(_)
            | Action::OutputAt(..)
            | Action::ThemeStep
            | Action::Theme(_)
            | Action::Confirmed(_)) => return self.finder_run(a, event_loop),
            Action::Submenu(_) => {}
            Action::StatusLine => {
                self.config.status_line = !self.config.status_line;
                self.relayout();
            }
        }
        self.redraw();
    }

    pub(super) fn palette_layout(&self) -> Option<Layout> {
        let p = self.palette.as_ref()?;
        let (w, h) = (self.canvas.width, self.canvas.height);
        let line = self.fonts.ui.height;
        let pad = self.px(12.0);
        let (head, row_h) = (line + 2 * pad, line * 2);
        let fit = ((h * 3 / 4 - head) / row_h).clamp(1, 10) as usize;
        let rows = if matches!(p.mode, Mode::Rename | Mode::RenameTerminal(..) | Mode::NewProject) { 0 } else { fit.min(p.matches.len()) };
        let width = (self.px(14.0) * 42).min(w - 2 * self.px(16.0));
        let height = head + rows as i32 * row_h + if rows > 0 { pad / 2 } else { 0 };
        // A fifth of the way down, where it stays as matches come and go.
        let top = (h - head - fit as i32 * row_h) / 5;
        Some(Layout { panel: Rect { x: (w - width) / 2, y: top.max(pad), w: width, h: height }, pad, head, row_h, rows })
    }

    pub(super) fn draw_palette(&mut self) {
        if self.palette.as_ref().is_some_and(|p| p.mode == Mode::Find) {
            return self.draw_finder();
        }
        let c = self.cur_theme.chrome();
        let Some(l) = self.palette_layout() else { return };
        let Some(p) = self.palette.as_ref() else { return };
        let (label, field, mode) = (p.label(), p.field.clone(), p.mode);
        let note = match (mode, p.matches.len()) {
            (Mode::Rename | Mode::RenameTerminal(..), _) => "Enter to rename (empty: its own name again)".to_string(),
            (Mode::Machine | Mode::AddMachine, 0) => "Enter to connect".to_string(),
            (Mode::NewProject, _) => "Enter to put this pane in it".to_string(),
            (_, 0) => "No matches".to_string(),
            (_, n) => format!("{} of {n}", p.selected + 1),
        };
        let shown: Vec<(usize, Item)> = p.matches.iter().cloned().enumerate().skip(p.first).take(l.rows).collect();
        let selected = p.selected;
        let r = l.panel;
        let m = self.px(24.0);
        let area = Rect { x: r.x - m, y: r.y - m, w: r.w + 2 * m, h: r.h + 2 * m };
        self.float_save(area);
        self.canvas.panel(r, l.pad * 2 / 3, c.panel, c.edge);
        let ui = &mut self.fonts.ui;
        let (x, y) = (r.x + l.pad, r.y + l.pad);
        let after_label = self.canvas.text(ui, label, x as f32, y, c.dim, r);
        let typed_x = after_label + l.pad;
        let selection = mix(self.cur_accent, c.panel, 140);
        field.draw(&mut self.canvas, ui, typed_x, y, c.text, selection, true, r);
        let note_w = ui.width(&note);
        self.canvas.text(ui, &note, (r.x + r.w - l.pad - note_w) as f32, y, c.dim, r);
        for (row, (at, item)) in shown.iter().enumerate() {
            let top = r.y + l.head + row as i32 * l.row_h;
            let picked = *at == selected;
            if picked {
                self.canvas.round_fill(Rect { x: r.x + l.pad / 2, y: top + 1, w: r.w - l.pad, h: l.row_h - 2 }, l.pad * 3 / 4, mix(c.panel, c.text, if self.cur_theme.dark { 36 } else { 22 }), 255);
            }
            let (main, dim) = (c.text, c.dim);
            let ty = top + (l.row_h - ui.height) / 2;
            let row_clip = Rect { x: r.x, y: top, w: r.w, h: l.row_h };
            self.canvas.text(ui, &item.label, (r.x + l.pad * 3 / 2) as f32, ty, main, row_clip);
            let hint_w = ui.width(&item.hint);
            self.canvas.text(ui, &item.hint, (r.x + r.w - l.pad * 3 / 2 - hint_w) as f32, ty, dim, row_clip);
        }
        self.damage.push(area);
        self.appear_float("palette", area, 0, -8);
    }

    fn palette_row_at(&self, x: i32, y: i32) -> Option<usize> {
        let l = self.palette_layout()?;
        let p = self.palette.as_ref()?;
        let row = (y - l.panel.y - l.head).div_euclid(l.row_h);
        (l.panel.contains(x, y) && (0..l.rows as i32).contains(&row)).then(|| p.first + row as usize)
    }

    /// The right-click menu, at the pointer: what is used most on top,
    /// the rest in Pane and Workspace. Everything is in Ctrl P as well.
    pub(super) fn open_menu(&mut self) {
        let c = |label: &str, hint: &str, action| Some(Item { label: label.into(), hint: hint.into(), action });
        let pane = self.focused().and_then(|f| self.panes.get(&f));
        let has_selection = pane.is_some_and(|p| p.term.selection_text().is_some());
        // The pane's themes, hovered shown on it (Theme ›).
        let theme_items = self.focused().map(|f| self.pane_theme_items(f)).unwrap_or_default();
        let has_command = self.command_at(self.pointer).is_some();
        // The pane under the pointer running a command: not one to rerun.
        let busy = self.pane_at(self.pointer.0, self.pointer.1).and_then(|(id, _)| self.panes.get(&id)).is_some_and(|p| p.shell.marked && !p.shell.at_prompt && p.shell.running.is_some());
        let mut items = Vec::new();
        if has_selection {
            items.push(c("Copy", "Ctrl Shift C", Action::Copy));
        }
        items.extend([
            c("Paste", "Ctrl Shift V", Action::Paste),
            c("Clear terminal", "", Action::Clear),
            if has_selection { c("Pin to Notes", "", Action::PinNote) } else { None },
            if has_command { c("Copy output", "", Action::CopyOutput) } else { None },
            if has_command { c("Copy command", "", Action::CopyCommand) } else { None },
            None,
            if has_command && !busy { c("Rerun", "", Action::Rerun) } else { None },
            if has_command { c("Edit command", "", Action::EditCommand) } else { None },
            if has_command { c("Pin", "", Action::Pin) } else { None },
            None,
            c("Split right", "Alt V", Action::Split(Dir::Across)),
            c("Split down", "Alt S", Action::Split(Dir::Down)),
            c("Close pane", "Alt X", Action::Close),
            None,
            self.focused().and_then(|f| c("Tools", "Ctrl Shift I", Action::ToolsOpen(f as u64))),
            self.focused().and_then(|f| c(if self.qbar_on(f) { "Hide the quick bar" } else { "Quick bar" }, "Ctrl Shift B", Action::QuickBar(f as u64))),
            None,
            c("Pane", "›", Action::Submenu(0)),
            c("Workspace", "›", Action::Submenu(1)),
            if theme_items.is_empty() { None } else { c("Theme", "›", Action::Submenu(2)) },
            None,
            c("Settings", "Ctrl ,", Action::Settings),
        ]);
        let children = vec![
            vec![
                c(self.state_label(&Action::Zoom).unwrap_or_default(), "Alt Shift F", Action::Zoom),
                c("Minimize", "", Action::Minimize),
                c("Make empty space", "", Action::MakeSpace),
                c("Show another terminal here", "Alt '", Action::PickTerminal),
                c("Kill terminal", "", Action::EndPane),
                c("Split left", "Alt Shift V", Action::SplitBefore(Dir::Across)),
                c("Split up", "Alt Shift S", Action::SplitBefore(Dir::Down)),
                c("New pane", "Ctrl N", Action::NewPane),
                c("Reopen closed pane", "", Action::Reopen),
                c("Pop out", "Alt Shift O", Action::PopOut),
                c("Command line", "Alt ;", Action::CommandLine),
                c(self.state_label(&Action::Broadcast).unwrap_or_default(), "Alt Shift M", Action::Broadcast),
            ],
            vec![
                c("New workspace", "Ctrl T", Action::NewWorkspace),
                c("Rename workspace…", "", Action::Rename),
                None,
                c("Toggle roaming terminal", "Alt `", Action::Roam),
            ],
            theme_items,
        ];
        self.palette = None;
        // No line where the menu starts, or two in a row.
        let mut tidy: Vec<Option<Item>> = Vec::new();
        for it in items {
            if it.is_some() || tidy.last().is_some_and(|l| l.is_some()) {
                tidy.push(it);
            }
        }
        self.menu_at = self.pointer;
        self.menu = Some(Menu { items: tidy, at: self.pointer, hover: None, children, open: None, icons: Vec::new(), cogs: Vec::new(), head: None });
        self.full = true;
        self.redraw();
    }

    /// Where a list of items goes: at a point, kept inside the window; a
    /// submenu beside its parent, on the left when there is no room right.
    /// `head`: a chip's row at the top, as wide as its words.
    fn menu_box(&mut self, items: &[Option<Item>], at: (i32, i32), beside: Option<Rect>, extra: i32, head: Option<&MenuHead>) -> MenuBox {
        let ui = &mut self.fonts.ui;
        let pad = (self.scale * 8.0).round() as i32;
        // Rows on the scale: room for 16 icons and 14 text (the "jot: type
        // and icon sizes" canvas).
        let row_h = ui.height + pad + (self.scale * 6.0).round() as i32;
        let sep_h = pad;
        let glyph_w = (self.scale * 13.0).round() as i32;
        let room = (self.scale * HINT_ROOM).round() as i32;
        let ui = &mut self.fonts.ui;
        let widest = items.iter().flatten().map(|i| ui.width(&i.label) + if i.hint.is_empty() { 0 } else { (if hint_glyph(&i.hint).is_some() { glyph_w } else { ui.width(&i.hint).min(room) }) + 3 * pad }).max().unwrap_or(0);
        let (head_w, head_h) = match head {
            Some(h) => (ui.width(&h.title).min((self.scale * HEAD_ROOM).round() as i32) + if h.sub.is_empty() { 0 } else { pad + ui.width(&h.sub).min(room) } + if h.swatch.is_some() { ui.height + pad } else { 0 }, if items.is_empty() { row_h } else { row_h + sep_h }),
            None => (0, 0),
        };
        let w = widest.max(head_w) + 4 * pad + extra;
        let h = items.iter().map(|i| if i.is_some() { row_h } else { sep_h }).sum::<i32>() + pad + head_h;
        let (mut x, mut y) = at;
        match beside {
            Some(p) => {
                x = p.x + p.w - pad / 4;
                if x + w > self.canvas.width {
                    x = (p.x - w + pad / 4).max(0);
                }
                y = (y - pad / 2).min(self.canvas.height - h).max(0);
            }
            None => {
                if x + w > self.canvas.width {
                    x = (x - w).max(0);
                }
                if y + h > self.canvas.height {
                    y = (y - h).max(0);
                }
            }
        }
        MenuBox { rect: Rect { x, y, w, h }, pad, row_h, sep_h, head: head_h }
    }

    /// The menu's box, and the open submenu's with its items.
    pub(super) fn menu_boxes(&mut self) -> Option<(MenuBox, Option<(MenuBox, Vec<Option<Item>>)>)> {
        let m = self.menu.as_ref()?;
        let (items, at, open) = (m.items.clone(), m.at, m.open);
        let extra = self.menu_extra();
        let m = self.menu.as_ref()?;
        let sub = open.and_then(|(row, _)| match items.get(row)?.as_ref()?.action {
            Action::Submenu(k) => Some((row, m.children.get(k)?.clone())),
            _ => None,
        });
        let head = m.head.clone();
        let main = self.menu_box(&items, at, None, extra, head.as_ref());
        let sub = sub.map(|(row, kids)| {
            let top = main.tops(&items)[row];
            (self.menu_box(&kids, (0, top), Some(main.rect), 0, None), kids)
        });
        Some((main, sub))
    }

    /// The room a menu's marks and cogs take, beside its words.
    fn menu_extra(&self) -> i32 {
        let Some(m) = self.menu.as_ref() else { return 0 };
        let row_h = self.fonts.ui.height + self.px(8.0);
        let marks = if m.icons.iter().any(Option::is_some) { self.px(16.0) + self.px(8.0) } else { 0 };
        let cogs = if m.cogs.iter().any(Option::is_some) { row_h + self.px(4.0) } else { 0 };
        marks + cogs
    }

    /// A row's cog, at its right.
    fn cog_rect(b: &MenuBox, top: i32) -> Rect {
        let r = b.rect;
        Rect { x: r.x + r.w - b.pad / 2 - b.row_h, y: top, w: b.row_h, h: b.row_h }
    }

    /// The menu row whose cog is under the pointer.
    pub(super) fn menu_cog_at(&mut self, x: i32, y: i32) -> Option<Action> {
        let (main, _) = self.menu_boxes()?;
        let m = self.menu.as_ref()?;
        let tops = main.tops(&m.items);
        (0..m.items.len()).find(|&i| m.cogs.get(i).is_some_and(Option::is_some) && Self::cog_rect(&main, tops[i]).contains(x, y)).and_then(|i| m.cogs[i].clone())
    }

    fn draw_menu_box(&mut self, b: MenuBox, items: &[Option<Item>], hover: Option<usize>, whole: bool, own: bool) {
        // The menu's own marks and cogs (a submenu has none).
        let (icons, cogs) = match self.menu.as_ref() {
            Some(m) if own => (m.icons.clone(), m.cogs.clone()),
            _ => (Vec::new(), Vec::new()),
        };
        let marks = icons.iter().any(Option::is_some);
        let c = self.cur_theme.chrome();
        let MenuBox { rect: r, pad, row_h, sep_h, .. } = b;
        if whole {
            self.canvas.panel(r, pad, c.panel, c.edge);
        } else {
            // Only its rows again (a row lit, another not): the inside
            // filled afresh, its edge and shadow as they were, drawing
            // them again would darken the shadow.
            self.canvas.fill(Rect { x: r.x + pad / 2, y: r.y + pad / 2, w: r.w - pad, h: r.h - pad }, c.panel);
        }
        if let Some(head) = self.menu.as_ref().filter(|_| own).and_then(|m| m.head.clone()) {
            self.draw_menu_head(&b, &head);
        }
        let (mark, gap, cog_icon) = (self.px(16.0), self.px(8.0), self.px(16.0));
        let room = self.px(HINT_ROOM);
        // The row lit: a soft grey over the menu, its text as it was.
        let lit_row = mix(c.panel, c.text, if self.cur_theme.dark { 36 } else { 22 });
        let dark = self.cur_theme.dark;
        let pointer = self.pointer;
        let ui = &mut self.fonts.ui;
        for (i, top) in b.tops(items).into_iter().enumerate() {
            let Some(item) = &items[i] else {
                self.canvas.fill(Rect { x: r.x + pad, y: top + sep_h / 2, w: r.w - 2 * pad, h: 1 }, c.edge);
                continue;
            };
            let picked = hover == Some(i);
            if picked {
                self.canvas.round_fill(Rect { x: r.x + pad / 2, y: top, w: r.w - pad, h: row_h }, pad / 2, lit_row, 255);
            }
            let (main, dim) = if picked { (c.text, c.dim) } else { (c.text, c.faint) };
            let ty = top + (row_h - ui.height) / 2;
            let mut lx = r.x + pad * 3 / 2;
            if marks {
                if let Some(Some((glyph, color))) = icons.get(i) {
                    // Its color, lifted on a dark ground, on the lit row
                    // as on the others (the row lit is grey).
                    let ink = if dark { mix(*color, 0xFFFFFF, 77) } else { mix(*color, 0x000000, 40) };
                    self.canvas.icon_in(*glyph, Rect { x: lx, y: top + (row_h - mark) / 2, w: mark, h: mark }, mark, ink);
                }
                lx += mark + gap;
            }
            self.canvas.text(ui, &item.label, lx as f32, ty, main, r);
            let mut hint_right = r.x + r.w - pad * 3 / 2;
            if let Some(Some(_)) = cogs.get(i) {
                let cr = Self::cog_rect(&b, top);
                let over = cr.contains(pointer.0, pointer.1);
                if over {
                    self.canvas.round_fill(Rect { x: cr.x + 2, y: cr.y + 2, w: cr.w - 4, h: cr.h - 4 }, pad / 2, if picked { main } else { c.text }, 40);
                }
                self.canvas.icon_in(crate::canvas::icons::SETTINGS, cr, cog_icon, if over { main } else { dim });
                hint_right = cr.x - pad / 2;
            }
            if let Some(g) = hint_glyph(&item.hint) {
                let s = cog_icon;
                self.canvas.icon_in(g, Rect { x: hint_right - s, y: top + (row_h - s) / 2, w: s, h: s }, s, if picked { main } else { c.text });
            } else if !item.hint.is_empty() {
                let shown = fit_hint(ui, &item.hint, room);
                let hw = ui.width(&shown);
                self.canvas.text(ui, &shown, (hint_right - hw) as f32, ty, dim, r);
            }
        }
    }

    /// A chip menu's head: a colour's swatch, the name, what it is dim
    /// after it, and a line under them.
    fn draw_menu_head(&mut self, b: &MenuBox, head: &MenuHead) {
        let c = self.cur_theme.chrome();
        let MenuBox { rect: r, pad, row_h, sep_h, .. } = *b;
        let room = self.px(HINT_ROOM);
        let top = r.y + pad / 2;
        let ui = &mut self.fonts.ui;
        let ty = top + (row_h - ui.height) / 2;
        let mut lx = r.x + pad * 3 / 2;
        if let Some(rgb) = head.swatch {
            let s = ui.height;
            let sq = Rect { x: lx, y: top + (row_h - s) / 2, w: s, h: s };
            self.canvas.round_fill(sq, pad / 3, rgb, 255);
            self.canvas.ring(sq, pad / 3, 1, c.edge);
            lx += s + pad;
        }
        let right = r.x + r.w - pad * 3 / 2;
        let sub_w = if head.sub.is_empty() { 0 } else { ui.width(&head.sub).min(room) + pad };
        let end = self.canvas.text_fit(ui, &head.title, lx, ty, right - lx - sub_w, c.text, r);
        if !head.sub.is_empty() {
            let shown = fit_hint(ui, &head.sub, room);
            self.canvas.text(ui, &shown, (end + pad) as f32, ty, c.faint, r);
        }
        // (A menu that is its head alone, an empty state, has no line.)
        if r.h > row_h + pad {
            self.canvas.fill(Rect { x: r.x + pad, y: top + row_h + sep_h / 2, w: r.w - 2 * pad, h: 1 }, c.edge);
        }
    }

    /// The menu, and its open submenu: drawn `whole` in a full frame, or
    /// only their rows when the row lit is all that changed, which is all
    /// that goes to the screen then (not the window under it, again).
    pub(super) fn draw_menu(&mut self, whole: bool) {
        let Some((main, sub)) = self.menu_boxes() else { return };
        let Some(m) = self.menu.as_ref() else { return };
        let (items, open) = (m.items.clone(), m.open);
        // The row a submenu hangs from stays lit while it is open.
        let hover = open.map(|(row, _)| row).or(m.hover);
        // What was under the submenu put back (it may be gone, or another
        // open), unless the frame is drawn whole anyway.
        let under = self.menu_under.take();
        if let (false, Some(u)) = (whole, &under) {
            self.canvas.restore(u);
            self.damage.push(u.0);
        }
        // New (its first moments, drawn whole): what is under it kept, to
        // lay it back over in from 6 px above, fading (appear.rs).
        let fresh = whole && self.appear_at.get("menu").is_none_or(|at| at.elapsed() < super::ease::QUICK);
        let s = (self.scale * 24.0).round().max(24.0) as i32;
        let area = Rect { x: main.rect.x - s, y: main.rect.y - s, w: main.rect.w + 2 * s, h: main.rect.h + 2 * s };
        let under = fresh.then(|| self.canvas.save(area));
        self.draw_menu_box(main, &items, hover, whole, true);
        if !whole {
            self.damage.push(main.rect);
        }
        if let Some(u) = under {
            self.appear("menu", area, Some(&u), 0, -6);
            // (Drawn only on whole frames: whole ones, until it has come.)
            if self.appear_at.get("menu").is_some_and(|at| at.elapsed() < super::ease::QUICK) {
                self.full = true;
            }
        }
        // The submenu drawn whole, its shadow too, over what is kept to
        // put back when it goes: opening or closing one is its own patch,
        // not the window drawn again.
        if let Some((b, kids)) = sub {
            let s = (self.scale * 24.0).round().max(24.0) as i32;
            let area = Rect { x: b.rect.x - s, y: b.rect.y - s, w: b.rect.w + 2 * s, h: b.rect.h + 2 * s };
            self.menu_under = Some(self.canvas.save(area));
            self.draw_menu_box(b, &kids, open.and_then(|(_, h)| h), true, false);
            if !whole {
                self.damage.push(area);
            }
        }
        if whole {
            self.damage.push(Rect { x: 0, y: 0, w: self.canvas.width, h: self.canvas.height });
        }
    }

    /// What is under the pointer in the menu: a row of the submenu, or
    /// of the menu itself, as (in the submenu, row).
    fn menu_hit(&mut self, x: i32, y: i32) -> Option<(bool, Option<usize>)> {
        let (main, sub) = self.menu_boxes()?;
        if let Some((b, kids)) = &sub {
            if b.rect.contains(x, y) {
                return Some((true, b.row_at(kids, x, y)));
            }
        }
        let items = self.menu.as_ref()?.items.clone();
        main.rect.contains(x, y).then(|| (false, main.row_at(&items, x, y)))
    }

    /// A click while something floats: the palette or the menu gets it.
    /// True when it was theirs.
    pub(super) fn overlay_click(&mut self, button: MouseButton, event_loop: &ActiveEventLoop) -> bool {
        let (x, y) = self.pointer;
        if self.menu.is_some() {
            // A row's cog: its own thing, not the row's.
            if let Some(action) = self.menu_cog_at(x, y) {
                self.close_overlay();
                if button == MouseButton::Left {
                    self.run(action, event_loop);
                }
                return true;
            }
            let hit = self.menu_hit(x, y);
            let item = match hit {
                Some((true, Some(row))) => self.menu.as_ref().and_then(|m| {
                    let (parent, _) = m.open?;
                    let Action::Submenu(k) = m.items[parent].as_ref()?.action else { return None };
                    m.children.get(k)?.get(row)?.clone()
                }),
                Some((false, Some(row))) => self.menu.as_ref().and_then(|m| m.items[row].clone()),
                _ => None,
            };
            match item {
                // A row with a submenu opens it, as hovering does.
                Some(Item { action: Action::Submenu(_), .. }) => {
                    if let (Some(m), Some((false, Some(row)))) = (&mut self.menu, hit) {
                        m.open = Some((row, None));
                    }
                    self.full = true;
                    self.redraw();
                }
                Some(item) => {
                    self.close_overlay();
                    if button == MouseButton::Left {
                        self.run(item.action, event_loop);
                    }
                }
                // On a line between groups: nothing. Elsewhere: gone.
                None if hit.is_some() => {}
                None => self.close_overlay(),
            }
            return true;
        }
        if self.palette.as_ref().is_some_and(|p| p.mode == Mode::Find) {
            if button == MouseButton::Left {
                self.finder_click(event_loop);
            } else {
                self.close_overlay();
            }
            return true;
        }
        if self.palette.is_some() {
            match self.palette_row_at(x, y) {
                Some(row) if button == MouseButton::Left => {
                    if let Some(p) = &mut self.palette {
                        p.selected = row;
                    }
                    self.palette_run(event_loop);
                }
                _ if self.palette_layout().is_some_and(|l| l.panel.contains(x, y)) => {}
                _ => self.close_overlay(),
            }
            return true;
        }
        false
    }

    /// The pointer over the menu or the palette: the row under it picked.
    pub(super) fn overlay_hover(&mut self, x: i32, y: i32) -> bool {
        if self.menu.is_some() {
            let hit = self.menu_hit(x, y);
            // Onto a cog or off it, in the same row: that row again.
            let on_cog = self.menu_cog_at(x, y).is_some();
            let cog_changed = COG_LIT.with(|c| c.replace(on_cog) != on_cog);
            if cog_changed {
                self.menu_relit = true;
                self.redraw();
            }
            let Some(m) = &mut self.menu else { return true };
            let (hover, open) = match hit {
                Some((true, h)) => (None, m.open.map(|(p, _)| (p, h))),
                Some((false, Some(row))) => match m.items[row].as_ref().map(|i| &i.action) {
                    Some(Action::Submenu(_)) => (Some(row), Some((row, m.open.filter(|(p, _)| *p == row).and_then(|(_, h)| h)))),
                    _ => (Some(row), None),
                },
                // Off any row: what is open stays open, so the pointer can
                // cross to it.
                _ => (None, m.open.map(|(p, _)| (p, None))),
            };
            // A theme hovered in a Theme submenu: shown on the pane.
            let previewing = open.and_then(|(parent, row)| match m.items.get(parent)?.as_ref()?.action {
                Action::Submenu(k) => match &m.children.get(k)?.get(row?)?.as_ref()?.action {
                    Action::PaneTheme(Some(name)) => Some(crate::theme::Theme::by_name(name)),
                    _ => None,
                },
                _ => None,
            });
            let preview = previewing.and_then(|t| self.focused().map(|f| (f, t)));
            if preview.map(|p| (p.0, p.1 as *const _)) != self.theme_preview.map(|p| (p.0, p.1 as *const _)) {
                self.theme_preview = preview;
                self.full = true;
                self.redraw();
            }
            let Some(m) = &mut self.menu else { return true };
            if m.hover != hover || m.open != open {
                // Only the menu drawn again: its rows, and a submenu come or
                // gone as a patch of its own (see draw_menu).
                self.menu_relit = true;
                m.hover = hover;
                m.open = open;
                self.redraw();
            }
            return true;
        }
        if self.palette.as_ref().is_some_and(|p| p.mode == Mode::Find) {
            self.finder_hover(x, y);
            return true;
        }
        if self.palette.is_some() {
            if let Some(row) = self.palette_row_at(x, y) {
                if let Some(p) = &mut self.palette {
                    if p.selected != row {
                        p.selected = row;
                        self.redraw();
                    }
                }
            }
            return true;
        }
        false
    }

    /// The window's title: the workspace shown, its machine. Set each
    /// frame it differs from the one the window has (switching workspace,
    /// renaming one, a machine lost), so it is never left behind.
    pub(super) fn set_title(&mut self) {
        let Some(ws) = self.workspaces.get(self.current) else { return };
        let m = &self.machines[self.focused().map_or(0, |f| crate::mux::split_id(f).0).min(self.machines.len() - 1)];
        let title = match &m.host {
            Some(host) if !m.client.connected() => format!("{} · {host}, reconnecting… · jot", ws.name),
            Some(host) => format!("{} · {host} · jot", ws.name),
            None => format!("{} · jot", ws.name),
        };
        if title != self.title_shown {
            if let Some(w) = &self.window {
                w.set_title(&title);
            }
            self.title_shown = title;
        }
    }
}

impl App {
    /// The menu for a tag on a pane's caption, at the pointer.
    pub(super) fn open_tag_menu(&mut self, id: PaneId, kind: super::watch::Tag) {
        use super::watch::Tag;
        let c = |label: &str, hint: &str, action| Some(Item { label: label.into(), hint: hint.into(), action });
        if kind == Tag::PaneCog {
            let r = self.multi_tags.iter().find(|(_, p, k)| *p == id && *k == Tag::PaneCog).map(|(r, ..)| *r).unwrap_or_default();
            return self.open_pane_menu(id, (r.x, r.y + r.h + self.px(2.0)));
        }
        if kind == Tag::Project {
            let r = self.multi_tags.iter().find(|(_, p, k)| *p == id && *k == Tag::Project).map(|(r, ..)| *r).unwrap_or_default();
            return self.open_project_menu(id, (r.x, r.y + r.h + self.px(2.0)));
        }
        // The header's command chip: what can be done to its command (chip.rs).
        if kind == Tag::Job {
            let r = self.multi_tags.iter().find(|(_, p, k)| *p == id && *k == Tag::Job).map(|(r, ..)| *r).unwrap_or_default();
            return self.chip_menu(id, r);
        }
        let mut items: Vec<Option<Item>> = match kind {
            Tag::Multi => {
                let skipped = self.typed_into(id) == Some(false);
                let any_skipped = self.workspaces.get(self.current).is_some_and(|w| !w.left_out.is_empty());
                vec![
                    c("Stop multi", "Alt Shift M", Action::Broadcast),
                    None,
                    c(if skipped { "Include this pane" } else { "Skip this pane" }, "click", Action::MultiSkip(id)),
                    if any_skipped { c("Include all panes", "", Action::MultiAll) } else { None },
                ]
            }
            Tag::Tee => {
                let name = self.panes.get(&id).and_then(|p| p.tee.as_ref()).and_then(|t| t.path.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                vec![c(&format!("Open {name}"), "", Action::TeeOpen(id)), c("Copy path", "", Action::TeeCopyPath(id)), None, c("Stop", "", Action::TeeStop(id))]
            }
            Tag::Filter => vec![c("Stop", "click", Action::FilterStop(id))],
            Tag::Notify => vec![c("Cancel", "click", Action::NotifyOff(id))],
            Tag::TeeStop => vec![c("Stop", "", Action::TeeStop(id))],
            Tag::Focus => vec![c(self.state_label(&Action::Zoom).unwrap_or_default(), "Alt Shift F", Action::Zoom)],
            Tag::Minimize => vec![c("Minimize", "", Action::Minimize)],
            Tag::Port(port) => return self.open_port_menu(id, port),
            Tag::Split => vec![c("Split right", "Alt V", Action::Split(Dir::Across)), c("Split down", "Alt S", Action::Split(Dir::Down)), c("Split left", "Alt Shift V", Action::SplitBefore(Dir::Across)), c("Split up", "Alt Shift S", Action::SplitBefore(Dir::Down))],
            Tag::Close => vec![c("Close pane (it runs on)", "Alt X", Action::Close), c("Kill terminal", "", Action::EndPane)],
            Tag::Keep => vec![c("Keep", "click", Action::KeepPane(id))],
            Tag::Project | Tag::Rename | Tag::PaneCog | Tag::Job | Tag::Bell => Vec::new(),
        };
        while matches!(items.last(), Some(None)) {
            items.pop();
        }
        self.palette = None;

        self.menu_at = self.pointer;
        self.menu = Some(Menu { items, at: self.pointer, hover: None, children: Vec::new(), open: None, icons: Vec::new(), cogs: Vec::new(), head: None });
        self.full = true;
        self.redraw();
    }
}

impl App {
    /// What a command that turns something on and off is called now: by
    /// what it would do.
    pub(super) fn state_label(&self, action: &Action) -> Option<&'static str> {
        Some(match action {
            Action::Broadcast if self.ws().broadcast => "Stop multi",
            Action::Broadcast => "Start multi",
            Action::Zoom if self.ws().zoom.is_some() => "Restore",
            Action::Zoom => "Maximize",
            Action::StatusLine if self.config.status_line => "Hide status line",
            Action::StatusLine => "Show status line",
            _ => return None,
        })
    }
}

impl App {
    /// A menu of these items at the pointer: no line at its ends.
    pub(super) fn open_items_menu(&mut self, mut items: Vec<Option<Item>>) {
        // Items left out leave their separators; one between groups is enough.
        items.dedup_by(|a, b| a.is_none() && b.is_none());
        while matches!(items.last(), Some(None)) {
            items.pop();
        }
        while matches!(items.first(), Some(None)) {
            items.remove(0);
        }
        self.palette = None;
        self.menu_at = self.pointer;
        self.menu = Some(Menu { items, at: self.pointer, hover: None, children: Vec::new(), open: None, icons: Vec::new(), cogs: Vec::new(), head: None });
        self.full = true;
        self.redraw();
    }
}

/// The machines to offer: the hosts named in ~/.ssh/config (no wildcards),
/// those with `typed` in them; and what is typed, as ssh would take it.
fn machine_items(typed: &str, add: bool) -> Vec<Item> {
    let act = |h: String| if add { Action::AddMachine(h) } else { Action::Connect(h) };
    let config = std::fs::read_to_string(crate::pty::home().join(".ssh/config")).unwrap_or_default();
    let mut hosts: Vec<String> = Vec::new();
    for line in config.lines() {
        let line = line.trim();
        let Some(rest) = line.strip_prefix("Host ").or_else(|| line.strip_prefix("host ")) else { continue };
        for h in rest.split_whitespace() {
            if !h.contains(['*', '?', '!']) && !hosts.iter().any(|x| x == h) {
                hosts.push(h.to_string());
            }
        }
    }
    let t = typed.trim();
    let mut items: Vec<Item> = hosts.into_iter().filter(|h| h.to_lowercase().contains(&t.to_lowercase())).map(|h| Item { label: h.clone(), hint: "ssh config".into(), action: act(h) }).collect();
    if !t.is_empty() && !items.iter().any(|i| i.label == t) {
        items.push(Item { label: t.to_string(), hint: "connect".into(), action: act(t.to_string()) });
    }
    items
}

impl App {
    /// The box for a machine to add to the sidebar.
    pub(super) fn add_machine_prompt(&mut self) {
        self.palette = Some(Palette::with(Mode::AddMachine, TextField::default()));
        self.palette_changed();
    }
}
