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
    /// The pane's own menu: its three chips over the rows.
    pub top: Option<MenuTop>,
    /// A chip's menu: a row at the top saying what it is (chipmenu.rs).
    pub head: Option<MenuHead>,
}

/// The top of a pane's menu (RM5 on the "jot: not built yet" canvas):
/// Copy, Paste and Clear side by side, always in the same place, and the
/// command clicked on, named under them.
#[derive(Clone, Debug, Default)]
pub struct MenuTop {
    pub chips: Vec<TopChip>,
    /// The chip under the pointer.
    pub lit: Option<usize>,
    pub caption: String,
    /// Beside the menu's rows (or empty): a row that steps a size in place,
    /// the menu staying open (its text sizes, P2 on the "Pane menu · text
    /// size" board of the "jot: left panel" canvas).
    pub steps: Vec<Option<MenuStep>>,
}

/// A row's stepper, at its right: −, its value (a click puts it back), +.
#[derive(Clone, Debug)]
pub struct MenuStep {
    pub minus: Action,
    pub reset: Action,
    pub plus: Action,
    pub value: String,
}

#[derive(Clone, Debug)]
pub struct TopChip {
    pub label: &'static str,
    /// Its key, said on hover.
    pub key: &'static str,
    /// None: nothing to do (Copy with nothing selected), dim.
    pub action: Option<Action>,
}

/// The rows of a pane's menu: what was clicked on (text selected, else a
/// command, by its pane), then Split › and More › (submenus 0 and 1).
fn pane_rows(selection: bool, command: Option<(PaneId, &str)>, busy: bool) -> Vec<Option<Item>> {
    let c = |label: &str, hint: &str, action| Some(Item { label: label.into(), hint: hint.into(), action });
    let mut items = Vec::new();
    if selection {
        items.extend([c("Pin to Notes", "", Action::PinNote), c("Find in Tools", "", Action::FindSelection), None]);
    } else if let Some((id, cmd)) = command {
        items.extend([c("Copy output", "", Action::CopyOutput), c("Copy command", "", Action::CopyCommand)]);
        // (One running still is not one to run again.)
        if !busy {
            items.push(c("Run again", "", Action::Rerun));
        }
        items.extend([c("Edit command", "", Action::EditCommand), c("Pin to quick bar", "", Action::QuickKeep(id, cmd.to_string(), true)), None]);
    }
    items.extend([c("Split", "›", Action::Submenu(0)), c("More", "›", Action::Submenu(1))]);
    items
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
    /// The stepper part the pointer was on (row, part), last it moved.
    static STEP_LIT: std::cell::Cell<Option<(usize, usize)>> = const { std::cell::Cell::new(None) };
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
        self.settings_after = false;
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
        self.theme_back();
        self.theme_preview = None;
        self.look_back();
        if self.palette.take().is_some() | self.menu.take().is_some() {
            self.full = true;
            self.redraw();
            self.card_let_go();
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
                self.look_behind();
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
        self.look_back();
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
            Action::CloseIdle => self.close_idle(),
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
                let ws = self.here_mut();
                ws.zoom = if ws.zoom.is_some() { None } else { Some(ws.focus) };
                self.changed();
            }
            Action::Equalize => {
                self.here_mut().root.equalize();
                self.changed();
            }
            Action::Only => self.only(),
            Action::GoTo(i) => self.go_to(i),
            Action::RanAt(wi, id, block) => {
                self.run(Action::Pane(wi, id), event_loop);
                self.go_to_block(id, block);
            }
            Action::Pane(wi, id) => {
                if self.roam_holds(id) {
                    return self.go_roam(id);
                }
                self.go_to(wi);
                self.roamer.on = false;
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
            Action::WindowText(0) => self.set_font_size(self.config.font_size),
            Action::WindowText(d) => self.set_font_size(self.font_size + d as f32),
            Action::PaneText(0) => self.pane_text_step(None),
            Action::PaneText(d) => self.pane_text_step(Some(d)),
            Action::WorkspaceSaveAsNew(wi) => self.copy_workspace(wi, true),
            Action::WorkspaceDuplicate(wi) => self.copy_workspace(wi, false),
            Action::WorkspaceMove(wi, by) => self.move_workspace(wi, by),
            Action::WorkspaceDelete(wi) => self.delete_workspace(wi, event_loop),
            Action::CloseUntouched(wi) => self.close_untouched(wi, event_loop),
            Action::WorkspaceRename(wi) => self.rename_workspace_at(wi),
            Action::AddMachinePrompt => self.add_machine_prompt(),
            Action::WorkspaceLook(wi) => {
                self.go_to(wi);
                self.open_settings();
                if let Some(s) = &mut self.settings {
                    s.section = super::settings::WORKSPACES;
                }
            }
            Action::Roam => self.toggle_roam(),
            Action::RoamDock(i) => self.dock_roamer(super::tools::Dock::ALL[i as usize % 4]),
            Action::RoamFloat => self.float_roamer(),
            Action::RoamNext => self.next_roam_side(),
            Action::Promote => self.promote(),
            Action::Clear => {
                // What was selected goes with what it was on (it stayed over
                // empty space), and its copy button with it.
                self.sel_copy_off();
                if let Some(p) = self.focused().and_then(|f| self.panes.get_mut(&f)) {
                    p.term.clear_selection();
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
            Action::PaneTheme(t) => {
                if let Some(t) = &t {
                    crate::themes::keep(t);
                }
                self.set_pane_look(|l| l.theme = t);
            }
            Action::PaneIconMenu => return self.open_pane_icon_menu(),
            Action::PaneColorMenu => return self.open_pane_color_menu(),
            Action::PaneThemeMenu => return self.open_theme_menu(),
            Action::FindSelection => self.find_selection(),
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
            Action::ToolsTab(id, k) => self.tools_show(id, super::tools::Tab::ALL[(k as usize).min(6)]),
            Action::ClipJoin(i) => self.clip_join_set(i),
            Action::ClipGroup(i) => self.clip_group_set(i),
            Action::ClipScope(id, i) => self.clip_scope_choose(id, i),
            Action::NoteLine(id, text) => self.add_note(id, &text, true),
            Action::NoteScope(view, k, p) => self.note_scope(view, k, p),
            Action::TodoScope(view, id, p) => self.todo_scope(view, id, p),
            Action::TodoStart(id) => self.todo_start(id),
            Action::TodoEdit(view, id) => self.todo_edit(view, id),
            Action::TodoDelete(id) => self.todo_delete(id),
            Action::Panel(i) => self.panel_toggle(super::panel::PANELS[(i as usize).min(2)]),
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
            | Action::PaneThemeStep(_)
            | Action::MoreThemes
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
        let selection = mix(c.panel, c.text, 60);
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

    /// The right-click menu, at the pointer (RM5 on the "jot: not built
    /// yet" canvas): Copy, Paste and Clear as chips on top, what was
    /// clicked on under them, the rest in Split › and More ›. Everything is
    /// in Ctrl K as well.
    pub(super) fn open_menu(&mut self) {
        let c = |label: &str, hint: &str, action| Some(Item { label: label.into(), hint: hint.into(), action });
        let focused = self.focused();
        let selection = focused.and_then(|f| self.panes.get(&f)).is_some_and(|p| p.term.selection_text().is_some());
        let under = self.pane_at(self.pointer.0, self.pointer.1).map(|(id, _)| id);
        let command = self.command_at(self.pointer).and_then(|cmd| under.map(|id| (id, cmd)));
        // The pane under the pointer running a command: not one to run again.
        let busy = under.and_then(|id| self.panes.get(&id)).is_some_and(|p| p.shell.marked && !p.shell.at_prompt && p.shell.running.is_some());
        // Clicked on what is selected: about that. Beside it (an output
        // copied is left selected), about the command there; Copy still copies.
        let on_selection = selection && self.text_at(self.pointer).is_some_and(|(id, cell)| self.panes.get(&id).is_some_and(|p| p.term.selected_at(cell)));
        let mut items = pane_rows(on_selection, command.as_ref().map(|(id, cmd)| (*id, cmd.as_str())), busy);
        // What is selected names a file or a folder where it is ("jot: remote
        // panes", board 13): its chip's rows first, Copy file among them (Copy
        // is the chip on top), its name and kind under the chips.
        let mut file_kids: Vec<Vec<Option<Item>>> = Vec::new();
        let mut file_caption = None;
        let picked = self.text_at(self.pointer).filter(|_| on_selection).and_then(|(id, (_, row))| self.selection_link(id, row));
        if let Some(link) = picked {
            let facts = self.chip_facts(&link);
            file_caption = facts.head.as_ref().map(|h| format!("{} · {}", h.title, h.sub));
            let (rows, kids) = super::chipmenu::build(&facts);
            // (Its submenus come after Split and More.)
            let mut rows: Vec<Option<Item>> = rows
                .into_iter()
                .filter(|r| !r.as_ref().is_some_and(|i| i.label == "Copy" && i.hint == "click"))
                .map(|r| {
                    r.map(|mut i| {
                        if let Action::Submenu(k) = i.action {
                            i.action = Action::Submenu(k + 2);
                        }
                        i
                    })
                })
                .collect();
            while matches!(rows.first(), Some(None)) {
                rows.remove(0);
            }
            rows.push(None);
            rows.extend(items);
            items = rows;
            file_kids = kids;
        }
        let split = vec![
            c("Right", "Alt V", Action::Split(Dir::Across)),
            c("Down", "Alt S", Action::Split(Dir::Down)),
            c("Left", "Alt Shift V", Action::SplitBefore(Dir::Across)),
            c("Up", "Alt Shift S", Action::SplitBefore(Dir::Down)),
        ];
        let mut more = Vec::new();
        if let Some(f) = focused {
            more.extend([c("Tools", "Ctrl Shift I", Action::ToolsOpen(f as u64)), c(if self.qbar_on(f) { "Hide quick bar" } else { "Quick bar" }, "Ctrl Shift B", Action::QuickBar(f as u64))]);
            more.push(None);
        }
        more.extend([
            c(self.state_label(&Action::Zoom).unwrap_or_default(), "Alt Shift F", Action::Zoom),
            c("Minimize", "", Action::Minimize),
            c("Pop out", "Alt Shift O", Action::PopOut),
            c(&self.promote_label(), "Alt Shift R", Action::Promote),
            c("Swap terminal…", "Alt '", Action::PickTerminal),
            c("Make empty space", "", Action::MakeSpace),
            c("New pane", "Ctrl N", Action::NewPane),
            c("Reopen closed pane", "", Action::Reopen),
            None,
            c("Command line", "Alt ;", Action::CommandLine),
            c(self.state_label(&Action::Broadcast).unwrap_or_default(), "Alt Shift M", Action::Broadcast),
            None,
            if focused.is_some() { c("Theme…", "", Action::PaneThemeMenu) } else { None },
            c("Settings…", "Ctrl ,", Action::Settings),
            None,
            c("Kill terminal", "", Action::EndPane),
        ]);
        more.dedup_by(|a, b| a.is_none() && b.is_none());
        let chips = vec![
            TopChip { label: "Copy", key: "Ctrl Shift C", action: selection.then_some(Action::Copy) },
            TopChip { label: "Paste", key: "Ctrl Shift V", action: Some(Action::Paste) },
            TopChip { label: "Clear", key: "", action: Some(Action::Clear) },
        ];
        let caption = command.filter(|_| !on_selection).and_then(|(_, cmd)| cmd.lines().next().map(|l| l.trim().to_string())).or(file_caption).unwrap_or_default();
        // Text size, each named for what it changes: this pane (its step
        // over the window's), all panes (the window's size). P2 on the
        // "Pane menu · text size" board.
        let mut items = items;
        let mut steps: Vec<Option<MenuStep>> = vec![None; items.len()];
        let pane_step = focused.and_then(|f| self.panes.get(&f)).map(|p| p.font_step);
        items.push(None);
        steps.push(None);
        if let Some(s) = pane_step {
            items.push(c("This pane", "", Action::PaneText(0)));
            let value = match s.cmp(&0) {
                std::cmp::Ordering::Greater => format!("+{s}"),
                std::cmp::Ordering::Less => format!("−{}", -s),
                std::cmp::Ordering::Equal => "0".into(),
            };
            steps.push(Some(MenuStep { minus: Action::PaneText(-1), reset: Action::PaneText(0), plus: Action::PaneText(1), value }));
        }
        items.push(c("All panes", "", Action::WindowText(0)));
        steps.push(Some(MenuStep { minus: Action::WindowText(-1), reset: Action::WindowText(0), plus: Action::WindowText(1), value: format!("{}", self.font_size.round() as i32) }));
        self.palette = None;
        self.menu_at = self.pointer;
        self.menu = Some(Menu { items, at: self.pointer, hover: None, children: [vec![split, more], file_kids].concat(), open: None, icons: Vec::new(), cogs: Vec::new(), top: Some(MenuTop { chips, lit: None, caption, steps }), head: None });
        self.full = true;
        self.redraw();
    }

    /// The pane's themes, as a menu where the last one was.
    fn open_theme_menu(&mut self) {
        let Some(f) = self.focused() else { return };
        let (items, at) = (self.pane_theme_items(f), self.menu_at);
        self.menu = Some(Menu { items, at, hover: None, children: Vec::new(), open: None, icons: Vec::new(), cogs: Vec::new(), top: None, head: None });
        self.full = true;
        self.redraw();
    }

    /// How tall a menu's chips are with the line and the command under
    /// them, and how wide it is at least to hold them.
    fn menu_top_size(&self, top: &MenuTop) -> (i32, i32) {
        let pad = (self.scale * 8.0).round() as i32;
        let caption = if top.caption.is_empty() { 0 } else { self.fonts.small.height + self.px(6.0) };
        (pad / 2 + self.px(28.0) + pad + caption, self.px(250.0))
    }

    /// Where its chips are, side by side, as wide as each other.
    fn top_chips(&self, b: &MenuBox, n: i32) -> Vec<Rect> {
        let gap = self.px(4.0);
        let (x0, w) = (b.rect.x + b.pad, b.rect.w - 2 * b.pad + gap);
        (0..n).map(|i| Rect { x: x0 + w * i / n, y: b.rect.y + b.pad, w: w * (i + 1) / n - w * i / n - gap, h: self.px(28.0) }).collect()
    }

    /// The chip of the menu's top under a point, and where it is.
    pub(super) fn top_chip_at(&mut self, x: i32, y: i32) -> Option<(usize, Rect)> {
        let n = self.menu.as_ref()?.top.as_ref()?.chips.len() as i32;
        let (main, _) = self.menu_boxes()?;
        self.top_chips(&main, n).into_iter().enumerate().find(|(_, r)| r.contains(x, y))
    }

    fn draw_menu_top(&mut self, b: &MenuBox, top: &MenuTop) {
        let c = self.cur_theme.chrome();
        let uh = self.fonts.ui.height;
        let rects = self.top_chips(b, top.chips.len() as i32);
        for (i, (chip, r)) in top.chips.iter().zip(&rects).enumerate() {
            let on = chip.action.is_some();
            let step = if on && top.lit == Some(i) { 36 } else { 14 };
            self.canvas.round_fill(*r, self.px(6.0), mix(c.panel, c.text, step), 255);
            let w = self.fonts.ui.width(chip.label);
            self.canvas.text(&mut self.fonts.ui, chip.label, (r.x + (r.w - w) / 2) as f32, r.y + (r.h - uh) / 2, if on { c.text } else { c.faint }, *r);
        }
        let Some(r) = rects.first() else { return };
        let line = r.y + r.h + b.sep_h * 3 / 4;
        self.canvas.fill(Rect { x: b.rect.x + b.pad, y: line, w: b.rect.w - 2 * b.pad, h: 1 }, c.edge);
        if !top.caption.is_empty() {
            let (x, y) = (b.rect.x + b.pad * 3 / 2, line + self.px(6.0));
            self.canvas.text_fit(&mut self.fonts.small, &top.caption, x, y, b.rect.w - 3 * b.pad, c.faint, b.rect);
        }
    }

    /// Where a list of items goes: at a point, kept inside the window; a
    /// submenu beside its parent, on the left when there is no room right.
    /// `head`: a chip's row at the top, as wide as its words.
    fn menu_box(&mut self, items: &[Option<Item>], at: (i32, i32), beside: Option<Rect>, extra: i32, (top_h, least): (i32, i32), head: Option<&MenuHead>) -> MenuBox {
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
        let head_h = head_h + top_h;
        let w = (widest.max(head_w) + 4 * pad + extra).max(least);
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
        let top = m.top.clone().map_or((0, 0), |t| self.menu_top_size(&t));
        let main = self.menu_box(&items, at, None, extra, top, head.as_ref());
        let sub = sub.map(|(row, kids)| {
            let top = main.tops(&items)[row];
            (self.menu_box(&kids, (0, top), Some(main.rect), 0, (0, 0), None), kids)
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

    /// A stepper row's three parts, at its right: −, the value, +.
    fn step_rects(&self, b: &MenuBox, top: i32) -> [Rect; 3] {
        let (side, mid, h) = (self.px(28.0), self.px(36.0), b.row_h - self.px(6.0));
        let x = b.rect.x + b.rect.w - b.pad * 3 / 2 - (2 * side + mid);
        let y = top + (b.row_h - h) / 2;
        [Rect { x, y, w: side, h }, Rect { x: x + side, y, w: mid, h }, Rect { x: x + side + mid, y, w: side, h }]
    }

    /// The stepper part under the pointer: its row, which part (0 −, 1 the
    /// value, 2 +), and what it does.
    pub(super) fn menu_step_at(&mut self, x: i32, y: i32) -> Option<(usize, usize, Action)> {
        let (main, _) = self.menu_boxes()?;
        let m = self.menu.as_ref()?;
        let steps = &m.top.as_ref()?.steps;
        let tops = main.tops(&m.items);
        for (i, s) in steps.iter().enumerate() {
            let Some(s) = s else { continue };
            let Some(&top) = tops.get(i) else { continue };
            if let Some(part) = self.step_rects(&main, top).iter().position(|r| r.contains(x, y)) {
                return Some((i, part, [&s.minus, &s.reset, &s.plus][part].clone()));
            }
        }
        None
    }

    /// The steppers' values, as they are now: after a step, the menu open.
    fn menu_steps_again(&mut self) {
        let pane = self.focused().and_then(|f| self.panes.get(&f)).map(|p| p.font_step);
        let window = self.font_size.round() as i32;
        let Some(top) = self.menu.as_mut().and_then(|m| m.top.as_mut()) else { return };
        for s in top.steps.iter_mut().flatten() {
            s.value = match (&s.reset, pane) {
                (Action::PaneText(_), Some(p)) if p > 0 => format!("+{p}"),
                (Action::PaneText(_), Some(p)) if p < 0 => format!("−{}", -p),
                (Action::PaneText(_), _) => "0".into(),
                _ => window.to_string(),
            };
        }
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
        if let Some(top) = self.menu.as_ref().filter(|_| own).and_then(|m| m.top.clone()) {
            self.draw_menu_top(&b, &top);
        }
        let (mark, gap, cog_icon) = (self.px(16.0), self.px(8.0), self.px(16.0));
        let room = self.px(HINT_ROOM);
        // The row lit: a soft grey over the menu, its text as it was.
        let lit_row = mix(c.panel, c.text, if self.cur_theme.dark { 36 } else { 22 });
        let dark = self.cur_theme.dark;
        let pointer = self.pointer;
        // The rows that step a size: where their parts are, their values.
        let steps: Vec<Option<([Rect; 3], String)>> = match self.menu.as_ref().filter(|_| own).and_then(|m| m.top.as_ref()) {
            Some(t) => b.tops(items).into_iter().enumerate().map(|(i, top)| t.steps.get(i).cloned().flatten().map(|s| (self.step_rects(&b, top), s.value))).collect(),
            None => Vec::new(),
        };
        let ui = &mut self.fonts.ui;
        for (i, top) in b.tops(items).into_iter().enumerate() {
            if let Some(Some((parts, value))) = steps.get(i) {
                // A stepper: −, the value, +, at the row's right, as one
                // pill (the row itself is not lit: its parts are).
                let Some(item) = &items[i] else { continue };
                let ty = top + (row_h - ui.height) / 2;
                self.canvas.text(ui, &item.label, (r.x + pad * 3 / 2) as f32, ty, c.text, r);
                let all = Rect { x: parts[0].x, y: parts[0].y, w: parts[2].x + parts[2].w - parts[0].x, h: parts[0].h };
                self.canvas.round_fill(all, pad / 2, mix(c.panel, c.text, if dark { 22 } else { 14 }), 255);
                for (k, p) in parts.iter().enumerate() {
                    let over = p.contains(pointer.0, pointer.1);
                    if over {
                        self.canvas.round_fill(*p, pad / 2, mix(c.panel, c.text, if dark { 44 } else { 30 }), 255);
                    }
                    let ink = if over { c.text } else if k == 1 { c.text } else { c.dim };
                    let words = match k {
                        0 => "A−",
                        2 => "A+",
                        _ => value.as_str(),
                    };
                    let w = ui.width(words);
                    self.canvas.text(ui, words, (p.x + (p.w - w) / 2) as f32, ty, ink, r);
                }
                continue;
            }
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
            // A stepper's part: done, the menu left open to step again.
            if let Some((.., action)) = self.menu_step_at(x, y) {
                if button == MouseButton::Left {
                    self.run(action, event_loop);
                    self.menu_steps_again();
                    self.menu_relit = true;
                    self.full = true;
                    self.redraw();
                }
                return true;
            }
            // A row's cog: its own thing, not the row's.
            if let Some(action) = self.menu_cog_at(x, y) {
                self.close_overlay();
                if button == MouseButton::Left {
                    self.run(action, event_loop);
                }
                return true;
            }
            // One of its chips: done, or nothing where there is nothing to do.
            if let Some((i, _)) = self.top_chip_at(x, y) {
                let action = self.menu.as_ref().and_then(|m| m.top.as_ref()?.chips[i].action.clone());
                if let Some(action) = action {
                    self.close_overlay();
                    if button == MouseButton::Left {
                        self.run(action, event_loop);
                    }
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
            self.card_held_hover(x, y);
            let hit = self.menu_hit(x, y);
            // Onto a cog or off it, in the same row: that row again.
            let on_cog = self.menu_cog_at(x, y).is_some();
            let cog_changed = COG_LIT.with(|c| c.replace(on_cog) != on_cog);
            // Onto a stepper's part or off it: its row again.
            let on_step = self.menu_step_at(x, y).map(|(i, part, _)| (i, part));
            let step_changed = STEP_LIT.with(|c| c.replace(on_step) != on_step);
            if cog_changed || step_changed {
                self.menu_relit = true;
                self.redraw();
            }
            let lit = self.top_chip_at(x, y).map(|(i, _)| i);
            if let Some(t) = self.menu.as_mut().and_then(|m| m.top.as_mut()).filter(|t| t.lit != lit) {
                t.lit = lit;
                self.menu_relit = true;
                self.redraw();
            }
            let Some(m) = &mut self.menu else { return true };
            let (hover, open) = match hit {
                // On a chip: no row lit, no submenu.
                _ if lit.is_some() => (None, None),
                Some((true, h)) => (None, m.open.map(|(p, _)| (p, h))),
                Some((false, Some(row))) => match m.items[row].as_ref().map(|i| &i.action) {
                    Some(Action::Submenu(_)) => (Some(row), Some((row, m.open.filter(|(p, _)| *p == row).and_then(|(_, h)| h)))),
                    _ => (Some(row), None),
                },
                // Off any row: what is open stays open, so the pointer can
                // cross to it.
                _ => (None, m.open.map(|(p, _)| (p, None))),
            };
            // A theme hovered in a Theme submenu, or in the themes' own menu:
            // shown on the pane.
            let of_row = hover.and_then(|row| match &m.items.get(row)?.as_ref()?.action {
                Action::PaneTheme(Some(name)) => Some(crate::theme::Theme::by_name(name)),
                _ => None,
            });
            let previewing = open.and_then(|(parent, row)| match m.items.get(parent)?.as_ref()?.action {
                Action::Submenu(k) => match &m.children.get(k)?.get(row?)?.as_ref()?.action {
                    Action::PaneTheme(Some(name)) => Some(crate::theme::Theme::by_name(name)),
                    _ => None,
                },
                _ => None,
            });
            let preview = of_row.or(previewing).and_then(|t| self.focused().map(|f| (f, t)));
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
        if kind == Tag::Pin {
            return self.open_roam_menu();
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
            Tag::Close => vec![c("Close pane", "Alt X", Action::Close), c("Kill terminal", "", Action::EndPane)],
            Tag::Keep => vec![c("Keep", "click", Action::KeepPane(id))],
            Tag::TextSize => vec![c("Text larger", "Ctrl Shift =", Action::PaneText(1)), c("Text smaller", "Ctrl Shift −", Action::PaneText(-1)), c("Window's text size", "click", Action::PaneText(0))],
            Tag::Project | Tag::PaneCog | Tag::Pin | Tag::Job | Tag::History | Tag::Bell | Tag::Stop => Vec::new(),
        };
        while matches!(items.last(), Some(None)) {
            items.pop();
        }
        self.palette = None;

        self.menu_at = self.pointer;
        self.menu = Some(Menu { items, at: self.pointer, hover: None, children: Vec::new(), open: None, icons: Vec::new(), cogs: Vec::new(), top: None, head: None });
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
            Action::Zoom if self.here().zoom.is_some() => "Restore",
            Action::Zoom => "Maximize",
            Action::StatusLine if self.config.status_line => "Hide status line",
            Action::StatusLine => "Show status line",
            _ => return None,
        })
    }
}

impl App {
    /// A menu of these items at the pointer: no line at its ends.
    pub(super) fn open_items_menu(&mut self, items: Vec<Option<Item>>) {
        self.open_items_menu_at(items, self.pointer);
    }

    /// The same, its top left at a place (under the button it is of).
    pub(super) fn open_items_menu_at(&mut self, mut items: Vec<Option<Item>>, at: (i32, i32)) {
        // Items left out leave their separators; one between groups is enough.
        items.dedup_by(|a, b| a.is_none() && b.is_none());
        while matches!(items.last(), Some(None)) {
            items.pop();
        }
        while matches!(items.first(), Some(None)) {
            items.remove(0);
        }
        self.palette = None;
        self.menu_at = at;
        self.menu = Some(Menu { items, at, hover: None, children: Vec::new(), open: None, icons: Vec::new(), cogs: Vec::new(), top: None, head: None });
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

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(selection: bool, command: Option<&str>, busy: bool) -> Vec<String> {
        pane_rows(selection, command.map(|c| (7, c)), busy).iter().map(|i| i.as_ref().map_or("─".into(), |i| i.label.clone())).collect()
    }

    /// The pane's menu is about what was clicked on.
    #[test]
    fn a_panes_menu_is_about_what_was_clicked() {
        assert_eq!(labels(false, None, false), ["Split", "More"]);
        assert_eq!(labels(false, Some("git status"), false), ["Copy output", "Copy command", "Run again", "Edit command", "Pin to quick bar", "─", "Split", "More"]);
        // Running still: not one to run again.
        assert!(!labels(false, Some("cargo build"), true).contains(&"Run again".to_string()));
        // Text selected: about that, whatever it is on.
        assert_eq!(labels(true, Some("git status"), false), ["Pin to Notes", "Find in Tools", "─", "Split", "More"]);
    }
}
