//! The palette, as jog's: Ctrl K to find a workspace, a pane or a project
//! folder, Ctrl P for a command (what is typed after `>`). Enter to go.
//! `@` finds only workspaces. With nothing typed, what was run from it
//! lately comes first.

use std::path::PathBuf;

use crate::layout::Dir;

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Split(Dir),
    /// Split, the new pane before: left, or up.
    SplitBefore(Dir),
    Close,
    /// The terminal in the pane ended, the pane with it (Kill terminal);
    /// asked first when it runs a command, and then for sure.
    EndPane,
    KillTerminalNow,
    /// A terminal no pane here shows, by machine and its name there: shown
    /// in the pane you are in.
    ShowTerminal(usize, u64),
    /// The picker of those terminals; the pane given the next or the one
    /// before.
    PickTerminal,
    NewWindow,
    /// `jot restart`: the session, the quake window and every window
    /// as the jot installed now, each as it was.
    RestartAll,
    /// `jot restore`: the last session, kept as the session started afresh,
    /// in a window of its own.
    RestoreLast,
    /// The quake window full width, centered (its width kept), its height
    /// the default again.
    QuakeFullWidth,
    QuakeCenter,
    QuakeResetHeight,
    QuakeHide,
    NewTerminalHere,
    NextTerminal,
    PrevTerminal,
    /// A terminal no pane here shows: in a split beside the pane you are
    /// in; or ended.
    SplitTerminal(usize, u64),
    /// A terminal shown in a new jot window too, as a link opened in one.
    OpenInNewWindow(usize, u64),
    KillFree(usize, u64),
    /// The shells in no window with nothing running, ended.
    CloseIdle,
    /// A terminal ended wherever it is shown (by machine and its name there).
    KillTerm(u64, u64),
    /// A terminal renamed, by machine and its name there.
    RenameTerminal(usize, u64),
    /// A machine in the sidebar: a new terminal on it; reached again;
    /// its terminals no pane shows ended; taken out of the sidebar.
    NewTerminalOn(usize),
    Reconnect(usize),
    KillFreeOn(usize),
    RemoveMachine(usize),
    /// The sidebar shown, or tucked away.
    Sidebar,
    /// A workspace on another machine: its session reached by ssh.
    Connect(String),
    /// A machine added to the sidebar.
    AddMachine(String),
    /// The box for a machine to connect to.
    ConnectPrompt,
    /// The window closed and every pane ended, the session with them.
    QuitAll,
    NewPane,
    Reopen,
    Zoom,
    Equalize,
    Only,
    GoTo(usize),
    /// A pane, by its workspace and id.
    Pane(usize, u64),
    /// A command run in a pane (Ctrl K's ! Ran): that pane gone to, at the
    /// command (workspace, pane, its place among the pane's commands).
    RanAt(usize, u64, usize),
    NewWorkspace,
    Open(PathBuf),
    Rename,
    /// The pane you are in put in a project by hand (None: in none),
    /// wherever its folder is; its project's settings; a project made.
    SetProject(Option<String>),
    ProjectSettings(String),
    /// The pane you are in: its own icon, color or theme (None: its
    /// project's again); the menus picking them; all of it its project's
    /// again; the projects, to move it to another.
    PaneIcon(Option<char>),
    PaneColor(Option<u32>),
    PaneTheme(Option<String>),
    PaneIconMenu,
    PaneThemeMenu,
    /// The text selected, looked for in the pane's Tools.
    FindSelection,
    PaneColorMenu,
    ResetPane,
    MoveToProject,
    NewProject,
    CloseWorkspace,
    ReopenWorkspace,
    /// A workspace, by its place (draft.rs, from its sidebar row): saved as
    /// it is; put back as saved; its layout as it is made a new workspace,
    /// or as saved copied; moved up or down; deleted (its terminals run
    /// on); renamed in place; its mark and colors.
    WorkspaceSave(usize),
    WorkspaceRevert(usize),
    /// Its layout as saved before the last change (Ctrl Shift Z).
    WorkspaceUndo(usize),
    /// A pane shown for a look kept, its workspace saved with it.
    KeepPane(u64),
    /// The pane you are in, its own text a step larger (1), smaller (-1),
    /// or (0) the window's again (textsize.rs).
    PaneText(i32),
    /// The window's text, every pane's, a point larger (1), smaller (-1),
    /// or (0) config.toml's size again (Ctrl = / Ctrl − / Ctrl 0).
    WindowText(i32),
    WorkspaceSaveAsNew(usize),
    WorkspaceDuplicate(usize),
    WorkspaceMove(usize, i32),
    WorkspaceDelete(usize),
    /// A workspace's untouched terminals ended (terminals.rs `untouched`).
    CloseUntouched(usize),
    WorkspaceRename(usize),
    WorkspaceLook(usize),
    Roam,
    /// The roamer docked at a side (by Dock::ALL), or over the panes.
    RoamDock(u8),
    RoamFloat,
    RoamNext,
    /// The pane you are in into the roamer, or back out of it.
    Promote,
    Clear,
    Copy,
    Paste,
    /// The clipboard history (app::clips).
    ClipboardHistory,
    FontLarger,
    FontSmaller,
    FontReset,
    StatusLine,
    Broadcast,
    PopOut,
    CopyOutput,
    CopyCommand,
    /// The command under the menu: again, or into the editor first.
    Rerun,
    /// A minimized pane's row: back, back and alone, its command
    /// restarted or stopped, its last line copied, it closed.
    MiniRestore(u64),
    MiniFocus(u64),
    MiniRestart(u64),
    MiniStop(u64),
    MiniCopyLine(u64),
    MiniClose(u64),
    /// The pane under the menu made empty space; empty space a terminal
    /// again, or taken out.
    MakeSpace,
    SpaceToTerminal(u64),
    SpaceRemove(u64),
    EditCommand,
    CommandLine,
    /// The pane shrunk to a row at the top of its workspace.
    Minimize,
    /// From a caption's tags, for the pane with this id: typing into
    /// several, a tee, a filter.
    MultiSkip(u64),
    MultiAll,
    TeeStop(u64),
    TeeOpen(u64),
    TeeCopyPath(u64),
    FilterStop(u64),
    NotifyOff(u64),
    /// The machines menu's Add a machine…: the box asking for its name.
    AddMachinePrompt,
    /// The text field of a pane's command line: its menu.
    FieldCut,
    FieldCopy,
    FieldPaste,
    FieldSelectAll,
    Settings,
    Palette,
    /// Opens the n-th submenu of the right-click menu.
    Submenu(usize),
    /// The workspace you are in given this accent, by name; None: chosen
    /// for it, as the settings' Color each workspace does.
    WsAccent(Option<String>),
    /// The project bar shows this machine's workspaces: the one you were
    /// in last there.
    ShowMachine(usize),
    /// Ctrl K's own: narrowed to a chip; a section opened past its first
    /// few; a command put in the field to run; text copied; a folder in a
    /// new pane; a link opened.
    Scope(Scope),
    Unfold(String),
    Fill(String),
    CopyText(String),
    PaneAt(PathBuf),
    OpenUrl(String),
    /// A file on machine `from` sent to a machine's Downloads folder (none:
    /// this computer), from a path's Send to › (transfers.rs).
    SendTo(usize, String, Option<String>),
    /// Settings › Machines.
    MachinesSettings,
    /// A command run: in a new pane beside the one you are in, or in that
    /// pane (after what it runs, if it is busy).
    RunBeside(String),
    RunHere(String),
    /// A pane's command again; its last output copied; told when it ends.
    RestartPane(u64),
    CopyLastOutput(u64),
    NotifyPane(u64),
    /// A pane's Tools (app/tools/): opened at its last tab;
    /// the selection pinned to its notes.
    ToolsOpen(u64),
    PinNote,
    /// A Find result in a pane's Tools: shown where it is; kept in its notes.
    FindGo(u64, usize),
    /// A tab of a pane's Tools shown (by its place in Tab::ALL).
    ToolsTab(u64, u8),
    /// The Clipboard tab's menus: how several are joined; how it groups.
    ClipJoin(u8),
    ClipGroup(u8),
    ClipScope(u64, u8),
    NoteLine(u64, String),
    /// Whose a note (the n-th a view shows) or a to-do is: a pane's, or 0,
    /// global; a to-do started with Claude, changed, deleted.
    NoteScope(u64, usize, u64),
    TodoScope(u64, u64, u64),
    TodoStart(u64),
    TodoEdit(u64, u64),
    TodoDelete(u64),
    /// One of jot's own panels (app/panel.rs), by its place among PANELS.
    Panel(u8),
    /// The quick bar (app/quickbar.rs): shown or hidden in a pane; a
    /// command run there (in the background or not), kept on it or not.
    QuickBar(u64),
    QuickRun(u64, String, bool),
    QuickKeep(u64, String, bool),
    /// A pane header's command chip (chip.rs): its job stopped (Ctrl C),
    /// paused (Ctrl Z), killed, written to a file, a command queued after
    /// it, its row shown again, what it printed so far copied.
    JobStop(u64),
    JobPause(u64),
    JobKill(u64),
    JobTee(u64),
    JobQueue(u64),
    JobShowRow(u64),
    JobOutput(u64),
    /// A line a pane printed: the pane gone to, its find open on the word,
    /// the `n`-th match from the newest picked.
    OutputAt(u64, String, usize),
    /// The themes, to pick one from (shown as moved over); one picked.
    ThemeStep,
    /// The same for one pane; the collection asked for (themes.rs).
    PaneThemeStep(u64),
    MoreThemes,
    Theme(usize),
    /// Asked first in Ctrl K: done.
    Confirmed(Box<Action>),
    /// A row of a chip's own menu (chipmenu.rs).
    Chip(ChipDo),
}

/// What a chip's menu does (app/chipmenu.rs). Machines by their index
/// (0 this computer), panes by their id.
#[derive(Clone, Debug, PartialEq)]
pub enum ChipDo {
    /// Text on the clipboard.
    Copy(String),
    /// A picture on the clipboard, as image/png; a video's first frame;
    /// a file's text.
    CopyImage(PathBuf),
    CopyFrame(PathBuf),
    CopyContents(PathBuf),
    /// The picture a link points at, fetched, on the clipboard.
    CopyUrlImage(String),
    /// Text at a pane's cursor, pasted, no Enter.
    Insert(u64, String),
    /// The folder that has it, or the folder itself, in the file manager
    /// (here) or in a pane on that machine.
    ShowInFolder(usize, PathBuf),
    /// A folder in a new pane beside, a pane's shell gone to it, a new
    /// workspace there.
    OpenPane(usize, PathBuf),
    Cd(u64, PathBuf),
    NewWorkspace(usize, PathBuf),
    /// Opened with what opens it (xdg-open), in jog, with a program
    /// named by its .desktop file.
    Open(String),
    OpenJog(PathBuf),
    OpenWith(PathBuf, PathBuf),
    /// Shown in a panel over the window: a QR code of this text, a
    /// picture, a video's frames.
    Qr(String),
    Preview(PathBuf),
    Frames(PathBuf),
    /// A video made a GIF beside it (ffmpeg).
    Gif(PathBuf),
    /// The text in a flyout to change before it is copied (promptchips.rs).
    Edit(u64, String),
    /// The file or folder itself on the clipboard (a file manager pastes it,
    /// jot's paste types its path); from another machine, fetched into this
    /// computer's drop folder first.
    CopyFile(usize, PathBuf),
    /// Fetched from another machine into this computer's Downloads.
    Download(usize, PathBuf),
    /// A file's text, read on another machine.
    CopyContentsFrom(usize, PathBuf),
}

#[derive(Clone, Debug)]
pub struct Item {
    pub label: String,
    /// The key that does the same, or what kind of thing it is.
    pub hint: String,
    pub action: Action,
}

/// What the box is for: finding, or naming the workspace.
#[derive(Clone, Copy, PartialEq)]
pub enum Mode {
    Find,
    Rename,
    /// A terminal's name, by machine and its name in that machine's session.
    RenameTerminal(usize, u64),
    /// A machine to make the pane a shell on: one of ~/.ssh/config's, or
    /// any typed.
    Machine,
    /// A machine to add to the sidebar.
    AddMachine,
    /// A project's name, for the pane you are in.
    NewProject,
}

/// What Ctrl K is narrowed to, by its chip in the field ("jot: Ctrl K and
/// > rework" canvas, P3): typed as the first character, or Tab.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Scope {
    Commands,
    Places,
    Ran,
    Output,
    Folders,
    Run,
}

impl Scope {
    pub const ALL: [Scope; 6] = [Scope::Commands, Scope::Places, Scope::Ran, Scope::Output, Scope::Folders, Scope::Run];

    pub fn key(self) -> char {
        match self {
            Scope::Commands => '>',
            Scope::Places => '@',
            Scope::Ran => '!',
            Scope::Output => '#',
            Scope::Folders => '~',
            Scope::Run => '$',
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Scope::Commands => "Commands",
            Scope::Places => "Places",
            Scope::Ran => "Ran",
            Scope::Output => "Output",
            Scope::Folders => "Folders",
            Scope::Run => "Run",
        }
    }

    pub fn of(c: char) -> Option<Scope> {
        Scope::ALL.into_iter().find(|s| s.key() == c)
    }
}

/// What a row of Ctrl K shows at its left.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Mark {
    #[default]
    None,
    /// An icon of jot's font, gray.
    Icon(char),
    /// A character or two, gray, on a small square.
    Text(String),
    /// A workspace's mark in its color.
    Tile(u32, Option<char>),
    /// A theme's ground and three of its colors.
    Theme([u32; 4]),
    /// A pane split as the pane header draws it: across (a line down its
    /// middle) or not (a line across it).
    Split(bool),
}

/// How a row of Ctrl K is shown, besides its label and hint: the
/// section it is in, its mark, a dim word after its name, the command it
/// runs, and at its right its workspace; a switch, a ✓ or ✗.
#[derive(Clone, Debug, Default)]
pub struct Look {
    pub group: String,
    /// Said after the section's name, on its first row.
    pub note: String,
    pub mark: Mark,
    pub detail: String,
    /// The detail's own color (amber for one waiting on you).
    pub tone: Option<u32>,
    pub run: String,
    /// Said dim after the command: how long it has run.
    pub since: String,
    pub tile: Option<(u32, Option<char>)>,
    pub right: String,
    pub toggle: Option<bool>,
    pub ok: Option<bool>,
    /// The label in the terminal's font: a line printed, a command.
    pub mono: bool,
    /// Ctrl Enter and Alt Enter: beside, here.
    pub ctrl: Option<Action>,
    pub alt: Option<Action>,
    /// What Ctrl C copies.
    pub copy: Option<String>,
    /// Greyed: there, but cannot be done now.
    pub off: bool,
}

/// A step after a command, in the field as its chip ("P4 · Steps"): a
/// theme to pick, shown as it is moved over; a yes to something that
/// loses work.
#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    /// For every pane, or one of them; the one it had.
    Theme { was: String, pane: Option<u64> },
    Confirm(Box<Action>, String),
}

pub struct Palette {
    pub mode: Mode,
    pub field: crate::field::TextField,
    pub matches: Vec<Item>,
    pub selected: usize,
    /// The first row shown, when there are more than fit.
    pub first: usize,
    pub scope: Option<Scope>,
    pub step: Option<Step>,
    /// Each match's look, in Find (else empty).
    pub looks: Vec<Look>,
    /// Sections opened past their first few.
    pub unfolded: Vec<String>,
    /// How far the list is scrolled, and whether it should be brought to
    /// the row picked when next drawn.
    pub scroll: i32,
    pub follow: bool,
    /// Every pane's text, read once a search of the output needs it.
    pub texts: Option<Vec<(u64, Vec<String>)>>,
    /// Each terminal as the sidebar names it, and its folder where that is
    /// not its workspace's (by machine and session), read once.
    pub names: Option<std::collections::HashMap<(usize, u64), (String, String)>>,
}

impl Palette {
    pub fn new() -> Palette {
        Palette::with(Mode::Find, crate::field::TextField::default())
    }

    pub fn with(mode: Mode, field: crate::field::TextField) -> Palette {
        Palette { mode, field, matches: Vec::new(), selected: 0, first: 0, scope: None, step: None, looks: Vec::new(), unfolded: Vec::new(), scroll: 0, follow: true, texts: None, names: None }
    }

    pub fn look(&self, i: usize) -> Option<&Look> {
        self.looks.get(i)
    }

    pub fn typed(&self) -> String {
        self.field.string()
    }

    pub fn label(&self) -> &'static str {
        match (self.mode, self.field.text.first().copied()) {
            (Mode::Rename, _) | (Mode::RenameTerminal(..), _) => "Name:",
            (Mode::Machine, _) => "Machine:",
            (Mode::AddMachine, _) => "Add machine:",
            (Mode::NewProject, _) => "Project:",
            (_, None) if !self.matches.is_empty() => "Find:",
            (_, Some('>')) => "Run:",
            (_, Some('@')) => "Workspace:",
            _ => "Find:",
        }
    }

    /// Moves the pick by `by` rows, keeping it among the `rows` shown.
    pub fn step(&mut self, by: isize, rows: usize) {
        if self.matches.is_empty() {
            return;
        }
        let n = self.matches.len() as isize;
        self.selected = (self.selected as isize + by).clamp(0, n - 1) as usize;
        self.follow = true;
        self.show_selected(rows);
    }

    pub fn show_selected(&mut self, rows: usize) {
        let rows = rows.max(1);
        if self.selected < self.first {
            self.first = self.selected;
        } else if self.selected >= self.first + rows {
            self.first = self.selected + 1 - rows;
        }
    }
}

#[inline]
fn find_ascii_ci(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    crate::app::finder::find_ascii_ci(haystack, needle)
}

/// How well `name` matches `query`, or None: whole words first, then the
/// start of a word, then anywhere; with `loose`, the letters in order
/// with others between.
pub fn score(name: &str, query: &str, loose: bool) -> Option<i32> {
    let qtrim = query.trim();
    if qtrim.is_empty() {
        return Some(0);
    }
    // Safe on UTF-8 names (e.g. containing `—` or `·`) whenever `query` is ASCII.
    if qtrim.is_ascii() {
        let nb = name.as_bytes();
        let qb = qtrim.as_bytes();
        if let Some(at) = find_ascii_ci(nb, qb) {
            let word_start = at == 0 || !name[..at].ends_with(|c: char| c.is_alphanumeric());
            return Some(1000 - at as i32 + if word_start { 500 } else { 0 } - nb.len() as i32);
        }
        // Every word typed found somewhere, in any order (zero alloc).
        // Skip completely for single-word queries (already missed `find_ascii_ci(nb, qb)`).
        if qb.iter().any(u8::is_ascii_whitespace) {
            let mut word_count = 0usize;
            let mut all_found = true;
            for w in qtrim.split_ascii_whitespace() {
                word_count += 1;
                if find_ascii_ci(nb, w.as_bytes()).is_none() {
                    all_found = false;
                    break;
                }
            }
            if word_count > 1 && all_found {
                return Some(400 - nb.len() as i32);
            }
        }
        if !loose {
            return None;
        }
        if nb.is_ascii() {
            let mut ni = 0usize;
            let mut gaps = 0i32;
            for &qc in qb {
                if qc.is_ascii_whitespace() {
                    continue;
                }
                let ql = qc.to_ascii_lowercase();
                let mask = if ql.is_ascii_lowercase() { 0x20u8 } else { 0x00u8 };
                let mut found = false;
                while ni < nb.len() {
                    let b = nb[ni];
                    ni += 1;
                    if (b | mask) == ql {
                        found = true;
                        break;
                    }
                    gaps += 1;
                }
                if !found {
                    return None;
                }
            }
            return Some(100 - gaps - nb.len() as i32);
        }
        let mut chars = name.chars();
        let mut gaps = 0i32;
        for &qc in qb {
            if qc.is_ascii_whitespace() {
                continue;
            }
            let ql = qc.to_ascii_lowercase() as char;
            loop {
                match chars.next() {
                    Some(c) if c.to_ascii_lowercase() == ql => break,
                    Some(_) => gaps += 1,
                    None => return None,
                }
            }
        }
        return Some(100 - gaps - nb.len() as i32);
    }
    let (name, query) = (name.to_lowercase(), qtrim.to_lowercase());
    if let Some(at) = name.find(&query) {
        let word_start = at == 0 || !name[..at].ends_with(|c: char| c.is_alphanumeric());
        return Some(1000 - at as i32 + if word_start { 500 } else { 0 } - name.len() as i32);
    }
    // Every word typed found somewhere, in any order.
    let words: Vec<&str> = query.split_whitespace().collect();
    if words.len() > 1 && words.iter().all(|w| name.contains(w)) {
        return Some(400 - name.len() as i32);
    }
    if !loose {
        return None;
    }
    let mut chars = name.chars();
    let mut gaps = 0;
    for q in query.chars().filter(|c| !c.is_whitespace()) {
        loop {
            match chars.next() {
                Some(c) if c == q => break,
                Some(_) => gaps += 1,
                None => return None,
            }
        }
    }
    Some(100 - gaps - name.len() as i32)
}

/// The commands, each with its key.
pub fn commands() -> Vec<Item> {
    let c = |label: &str, hint: &str, action| Item { label: label.into(), hint: hint.into(), action };
    vec![
        c("Split right", "Alt V", Action::Split(Dir::Across)),
        c("Split down", "Alt S", Action::Split(Dir::Down)),
        c("Split left", "Alt Shift V", Action::SplitBefore(Dir::Across)),
        c("Split up", "Alt Shift S", Action::SplitBefore(Dir::Down)),
        c("New pane", "Ctrl N", Action::NewPane),
        c("Close pane", "Alt X", Action::Close),
        c("Kill terminal (ends its shell)", "", Action::EndPane),
        c("Swap terminal…", "Alt '", Action::PickTerminal),
        c(if crate::quake_mode() { "Open in jot window" } else { "New window" }, "Ctrl Shift N", Action::NewWindow),
        c("New terminal in this pane", "Alt N", Action::NewTerminalHere),
        c("Next terminal in this pane", "Alt .", Action::NextTerminal),
        c("Previous terminal in this pane", "Alt ,", Action::PrevTerminal),
        c("Pop out pane", "Alt Shift O", Action::PopOut),
        c("Move pane to roamer or back", "Alt Shift R", Action::Promote),
        c("Reopen closed pane", "", Action::Reopen),
        c("Maximize pane / restore", "Alt Shift F", Action::Zoom),
        c("Minimize pane", "", Action::Minimize),
        c("Equalize pane sizes", "Alt =", Action::Equalize),
        c("Close other panes", "", Action::Only),
        c("New workspace", "Ctrl T", Action::NewWorkspace),
        c("Rename workspace…", "", Action::Rename),
        c("Save workspace", "Ctrl Shift S", Action::WorkspaceSave(usize::MAX)),
        c("Revert workspace to saved", "", Action::WorkspaceRevert(usize::MAX)),
        c("Undo layout change", "Ctrl Shift Z", Action::WorkspaceUndo(usize::MAX)),
        c("Close workspace", "Ctrl W", Action::CloseWorkspace),
        c("Reopen closed workspace", "Ctrl Shift T", Action::ReopenWorkspace),
        c("Roamer", "Alt `", Action::Roam),
        c("To-do", "", Action::Panel(2)),
        c("Notes", "", Action::Panel(0)),
        c("Clipboard", "", Action::Panel(1)),
        c("Clear terminal", "", Action::Clear),
        c("Copy", "Ctrl Shift C", Action::Copy),
        c("Paste", "Ctrl Shift V", Action::Paste),
        c("Clipboard history", "Ctrl Shift H", Action::ClipboardHistory),
        c("Zoom in", "Ctrl =", Action::FontLarger),
        c("Zoom out", "Ctrl -", Action::FontSmaller),
        c("Reset zoom", "Ctrl 0", Action::FontReset),
        c("Toggle status line", "", Action::StatusLine),
        c("Type into multiple panes", "Alt Shift M", Action::Broadcast),
        c("Pane command line: run or queue", "Alt ;", Action::CommandLine),
        c("Settings", "Ctrl ,", Action::Settings),
        c("Connect to machine…", "", Action::ConnectPrompt),
        c("Show or hide the sidebar", "", Action::Sidebar),
        c("Restart jot", "", Action::RestartAll),
        c("Restore last session", "", Action::RestoreLast),
        c("Quit and end all panes", "", Action::QuitAll),
        c("Go to workspace, pane or folder", "Ctrl K", Action::Palette),
    ]
}

/// The folders in each of `roots`: the projects that can be opened.
pub fn projects(roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for root in roots {
        let Ok(entries) = std::fs::read_dir(root) else { continue };
        let mut dirs: Vec<PathBuf> = entries
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
            .map(|e| e.path())
            .collect();
        dirs.sort();
        out.extend(dirs);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closest_first() {
        // A word at the start beats one inside; the letters in order count
        // only when nothing else matches.
        assert!(score("Split right", "split", false) > score("Close other splits", "split", false));
        assert!(score("Split right", "splr", false).is_none());
        assert!(score("Split right", "splr", true).is_some());
        assert!(score("Paste", "zzzz", true).is_none());
    }

    #[test]
    fn a_first_character_is_a_chip() {
        assert_eq!(Scope::of('>'), Some(Scope::Commands));
        assert_eq!(Scope::of('$'), Some(Scope::Run));
        assert_eq!(Scope::of('a'), None);
    }
}

/// A command's mark in Ctrl K and the menus, where jot has one.
pub fn command_mark(a: &Action) -> Mark {
    use crate::canvas::icons;
    match a {
        Action::Split(d) | Action::SplitBefore(d) => Mark::Split(*d == Dir::Across),
        Action::Close | Action::EndPane | Action::CloseWorkspace => Mark::Icon(icons::CLOSE),
        Action::NewPane | Action::NewWorkspace | Action::NewWindow | Action::NewTerminalHere => Mark::Icon(icons::PLUS),
        Action::PickTerminal | Action::NextTerminal | Action::PrevTerminal | Action::Roam | Action::CommandLine => Mark::Icon(icons::TERMINAL),
        Action::Panel(0) => Mark::Icon(icons::NOTES),
        Action::Panel(1) => Mark::Icon(icons::CLIPBOARD),
        Action::Panel(_) => Mark::Icon(icons::TODO),
        Action::PopOut => Mark::Icon(icons::OPEN),
        Action::Promote => Mark::Icon(icons::PIN),
        Action::Reopen | Action::ReopenWorkspace | Action::RestartAll | Action::RestoreLast | Action::WorkspaceRevert(_) | Action::WorkspaceUndo(_) => Mark::Icon(icons::RESTART),
        Action::Zoom | Action::Only => Mark::Icon(icons::FOCUS),
        Action::Minimize => Mark::Icon(icons::MINUS),
        Action::Rename => Mark::Icon(icons::PENCIL),
        Action::WorkspaceSave(_) => Mark::Icon(icons::CHECK),
        Action::Clear => Mark::Icon(icons::TRASH),
        Action::Copy | Action::ClipboardHistory => Mark::Icon(icons::COPY),
        Action::Paste => Mark::Icon(icons::ARROW_DOWN),
        Action::FontLarger => Mark::Icon(icons::PLUS),
        Action::FontSmaller => Mark::Icon(icons::MINUS),
        Action::Settings => Mark::Icon(icons::SETTINGS),
        Action::ConnectPrompt => Mark::Icon(icons::MONITOR),
        Action::Sidebar => Mark::Icon(icons::SIDEBAR),
        Action::Palette => Mark::Icon(icons::SEARCH),
        _ => Mark::None,
    }
}
