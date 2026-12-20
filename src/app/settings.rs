//! Settings, on Ctrl , or from the right-click menu and the palette (the
//! "jot: Settings" canvas): a window over the panes, its pages down the
//! left under a field that finds a setting in any of them. A setting is one
//! line: its name, its control at the right, and a small arrow back to how
//! it started when it is not. What is changed is seen at once and written to
//! the config. What each does is here; the pages are drawn in
//! settings_page.rs.

use crate::canvas::icons;
use super::*;
use crate::field::TextField;
use crate::font;
use crate::theme::ACCENTS;
use crate::themes;

pub const SECTIONS: [&str; 7] = ["General", "Appearance", "Terminal", "Workspaces", "Machines", "Quake", "Shortcuts"];
/// The pages, by their place among them.
pub const GENERAL: usize = 0;
pub const APPEARANCE: usize = 1;
pub const TERMINAL: usize = 2;
pub const WORKSPACES: usize = 3;
pub const MACHINES: usize = 4;
pub const QUAKE: usize = 5;
pub const SHORTCUTS: usize = 6;

/// A setting, for Reset.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Key {
    Theme,
    Accent,
    Family,
    Size,
    LineHeight,
    Contrast,
    UiFamily,
    UiSize,
    WebSize,
    Captions,
    /// A workspace's theme, in the list of themes.
    WsTheme,
    Ligatures,
    CommandBars,
    PromptChips,
    /// Opened at login (login.rs), no setting of the config's; the last
    /// session brought back without asking.
    Login,
    /// Started at boot (boot.rs), its terminals kept running with no window.
    Boot,
    Restore,
    Web,
    WebPort,
    WsColors,
    Bold,
    QuakeHeight,
    QuakeWidth,
    QuakePosition,
    QuakeAlign,
    QuakeMonitor,
    QuakeAllWorkspaces,
    QuakeHideOnBlur,
    /// The long-command editor's colors.
    EditorColors,
    /// How colours written in a pane are shown (see COLOR_MARKS).
    ColorMarks,
    /// The project open in its list: its theme, its tint.
    ProjTheme,
    ProjTint,
    /// A project always open added (Settings › Workspaces).
    KeepAdd,
    /// The debug log: a switch every jot on the machine shares, not a setting.
    Debug,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Hit {
    Section(usize),
    /// The field that finds a setting; its ×.
    Search,
    SearchClear,
    /// The theme picker (finder.rs), Settings back after it.
    Themes,
    Accent(usize),
    Toggle(Key),
    Step(Key, i32),
    /// One of a setting's choices, by its place among them.
    Pick(Key, usize),
    /// A list opened: of fonts, or of a setting's choices.
    Open(Key),
    Item(usize),
    Reset(Key),
    /// A font and its size, which share a line.
    ResetFont(Key),
    Thumb,
    Track,
    Close,
    /// jot's version copied; `jot --quake` copied; config.toml and the
    /// debug log opened in your editor.
    CopyVersion,
    CopyQuake,
    OpenConfig,
    OpenLog,
    /// Start at boot: turned on again where it did not take; starting
    /// before a login turned on, or its command copied to run by hand.
    BootFix,
    LingerFix,
    CopyLinger,
    /// Reaching this machine from elsewhere (reach/): linked to Google or
    /// not, the devices let in forgotten, its door opened or shut.
    GoogleIn,
    GoogleOut,
    DevicesForget,
    ReachToggle,
    /// A workspace's row, opened where it is or closed up again; its name's
    /// field; its accent (an index into the accents, or past them for its
    /// own); that typed as hex; its theme's list; the workspace closed.
    Ws(usize),
    WsName(usize),
    WsAccent(usize, usize),
    WsHex(usize),
    WsTheme(usize),
    WsClose(usize),
    /// A project's row, as a workspace's.
    Project(usize),
    /// A terminal set to a project by hand, set back.
    SetBack(u64),
    /// The project open: its mark and color picked, its theme's list
    /// opened; a folder of it taken off, one added; a project added.
    ProjIcon(usize),
    ProjColor(usize),
    ProjThemeOpen,
    FolderRemove(usize),
    FolderAdd,
    ProjNew,
    /// Projects always open (keep_page.rs): one added; one of its
    /// agents on or off, it taken off, its agents started; an agent running made one of them.
    KeepAdd,
    KeepAgent(usize, usize),
    KeepRemove(usize),
    KeepOpen(usize),
    KeepLive(usize),
    /// One of an open workspace's agents, always open in its folder or not.
    WsAgent(usize, usize),
    /// A machine's row: edited, tried again, its ⋮; why it cannot be
    /// reached, to rest on; the Add field, a host from ~/.ssh/config.
    MachineEdit(usize),
    /// A color picked for the machine being edited (usize::MAX: by its name).
    MachineColor(usize),
    /// An icon picked for the machine being edited: one of COMMON_ICONS
    /// (by place), or of Solar's whole set in the popover (crate::solar_set
    /// place, past COMMON_ICONS' length).
    MachineIcon(usize),
    /// More…: the popover of every icon, opened or closed.
    MachineIcons,
    /// The popover of every icon itself: a click on it stays in it.
    IconPop,
    /// A button of the machine being edited: Test, Open in config.toml,
    /// Remove (0, 1, 2), what its ⋮ held.
    MachineAct(u8),
    MachineReconnect(usize),
    MachineWhy(usize),
    MachineAddField,
    MachineSuggest(usize),
    MachineAdd,
    /// A machine's row tested; the fix its test offers, run.
    MachineTest(usize),
    MachineFix(usize),
    /// A machine being edited: a field picked (1 name, 2 host, 3 its
    /// Downloads folder); connected at startup (true) or on first use;
    /// Cancel, Save.
    EditField(u8),
    EditStart(bool),
    EditCancel,
    EditSave,
    /// jot in the browser: its port typed; its page opened, its address copied.
    WebPort,
    WebOpen,
    WebCopy,
    /// The quake window in its picture: an edge dragged, its width (true)
    /// or its height; its size as it started.
    QuakeEdge(bool),
    QuakeSize,
    /// A shortcut, to rest on for what it does in full.
    Shortcut(usize),
}

pub struct Dropdown {
    pub key: Key,
    /// For a workspace's theme, which workspace; a machine's ⋮, which row.
    pub ws: usize,
    pub items: Vec<String>,
    /// The one there now, ticked.
    pub current: Option<usize>,
    /// A few choices: no field to filter them.
    pub plain: bool,
    pub filter: TextField,
    pub selected: usize,
    pub first: usize,
    pub anchor: Rect,
}

impl Dropdown {
    pub fn shown(&self) -> Vec<(usize, String)> {
        let f = self.filter.string().to_lowercase();
        self.items.iter().enumerate().filter(|(_, n)| n.to_lowercase().contains(&f)).map(|(i, n)| (i, n.clone())).collect()
    }
}

#[derive(Default)]
pub struct Settings {
    /// How far the page is scrolled, in pixels.
    pub scroll: i32,
    /// Where the popover of every icon (a machine's More…) was last drawn,
    /// for the wheel over it.
    pub icon_pop: Option<Rect>,
    pub hover: Option<Hit>,
    /// What can be clicked, where it was last drawn.
    pub hits: Vec<(Rect, Hit)>,
    pub content_h: i32,
    pub view_h: i32,
    /// The page shown.
    pub section: usize,
    /// What is looked for, in every page; whether its field was clicked.
    pub search: TextField,
    pub searching: bool,
    pub dropdown: Option<Dropdown>,
    /// The workspace, or the project (by name), open in its list.
    pub ws: Option<usize>,
    pub project: Option<String>,
    /// A workspace being renamed, and its name so far.
    pub renaming: Option<(usize, TextField)>,
    /// The open workspace's color as hex, while it is typed.
    pub hex: Option<TextField>,
    /// The scrollbar's thumb being dragged: where from, and the scroll then.
    pub drag: Option<(i32, i32)>,
    /// The quake window's picture, where it was last drawn, and the edge of
    /// it being dragged: its width (true) or its height.
    pub screen: Rect,
    pub edge: Option<bool>,
    /// A folder for a project being typed (true), or a new project's name.
    pub adding: Option<(bool, TextField)>,
    /// The installed fonts, read once: monospaced, and all.
    mono: Option<Vec<String>>,
    all: Option<Vec<String>>,
    /// A machine being edited, and the Add field while it has the keys.
    pub medit: Option<MachineEdit>,
    pub madd: Option<TextField>,
    /// The browser's port being typed; how it stood when last drawn.
    pub web_port: Option<TextField>,
    pub web_state: Option<crate::webstate::State>,
    /// Start at boot as it stands (boot.rs), looked at as General opens.
    pub boot: Option<crate::boot::Status>,
    /// The agents running (keep.rs), and when that was looked at.
    pub live: Vec<crate::keep::Live>,
    pub live_at: Option<Instant>,
    /// Those just started, until they are seen to run.
    pub started: Vec<(crate::keep::Live, Instant)>,
    /// What was just copied: ticked until the pointer leaves it.
    pub copied: Option<Hit>,
}

/// A machine being edited: its host as it was (empty: this machine, of which
/// only the Downloads folder is jot's to set), its fields, which has the
/// keys, and when it is connected.
pub struct MachineEdit {
    pub was: String,
    pub name: TextField,
    pub host: TextField,
    pub downloads: TextField,
    pub drop_folder: TextField,
    /// Its badge's color as picked here; None: by its name.
    pub color: Option<String>,
    /// Its badge's mark as picked here, by Solar's name; None: the server.
    pub icon: Option<String>,
    /// The popover of every icon (More…), open: what is typed to find one.
    pub icons: Option<TextField>,
    /// Its first row shown, scrolled.
    pub icons_at: usize,
    pub focus: u8,
    pub start: bool,
}

/// The quake window's choices, as the config has them.
pub const QUAKE_POSITIONS: &[&str] = &["top", "bottom"];
pub const QUAKE_ALIGNS: &[&str] = &["left", "center", "right"];
pub const QUAKE_MONITORS: &[&str] = &["pointer", "primary"];
/// What to do with the last session, as the config has it.
pub const RESTORES: &[&str] = &["always", "ask"];
/// How a colour written in a pane is shown (the "jot: colors in output"
/// canvas): its own colour behind it, that at a third with a line at its
/// foot, a line under it, a square in the space before it, the best of
/// those where each fits, or not at all.
pub(super) const COLOR_MARKS: &[&str] = &["Background", "Soft background", "Underline", "Square", "Mixed", "Off"];

/// A shortcut: its group, its name, its keys, and what it does in full.
pub struct Shortcut(pub &'static str, pub &'static str, pub &'static str, pub &'static str);

pub const SHORTCUTS_LIST: &[Shortcut] = &[
    Shortcut("Panes", "Split right", "Alt V", "Split right"),
    Shortcut("Panes", "Split down", "Alt S", "Split down"),
    Shortcut("Panes", "Split left", "Alt Shift V", "Split left"),
    Shortcut("Panes", "Split up", "Alt Shift S", "Split up"),
    Shortcut("Panes", "New pane", "Ctrl N", "New pane to the right"),
    Shortcut("Panes", "Move focus", "Alt H J K L", "Move to the pane left, down, up or right"),
    Shortcut("Panes", "Resize", "Alt Arrows", "Resize this pane"),
    Shortcut("Panes", "Equalize", "Alt =", "Equalize pane sizes"),
    Shortcut("Panes", "Maximize", "Alt Shift F", "Maximize pane, or restore"),
    Shortcut("Panes", "Close", "Alt X", "Close pane"),
    Shortcut("Workspaces", "Go to workspace", "Alt 1–9", "Go to a workspace by number"),
    Shortcut("Workspaces", "Next", "Ctrl Tab", "Next workspace; Ctrl Shift Tab for the previous"),
    Shortcut("Workspaces", "Up, down the list", "Alt PgUp PgDn", "The workspace above or below in the sidebar"),
    Shortcut("Workspaces", "New", "Ctrl T", "New workspace in this pane's folder; also Alt Shift N"),
    Shortcut("Workspaces", "Close", "Ctrl W", "Close workspace; its terminals keep running"),
    Shortcut("Workspaces", "Reopen closed", "Ctrl Shift T", "Reopen the last closed workspace"),
    Shortcut("Workspaces", "Undo layout", "Ctrl Shift Z", "Undo the last layout change in this workspace"),
    Shortcut("Terminals", "New terminal", "Alt N", "New terminal in this pane; the current one keeps running"),
    Shortcut("Terminals", "Previous, next", "Alt , .", "Previous or next terminal in this pane"),
    Shortcut("Terminals", "Scroll a line", "Alt Shift K J", "Scroll up or down a line; Alt Shift U D for half a pane, G for the bottom"),
    Shortcut("Terminals", "Scroll a page", "Shift PgUp PgDn", "Scroll up or down a page"),
    Shortcut("Search", "Everything", "Ctrl K", "Go to a workspace, pane or folder"),
    Shortcut("Search", "Commands", "Ctrl P", "Command palette"),
    Shortcut("Search", "Current pane", "Ctrl F", "Find in pane; Enter goes to the previous match"),
    Shortcut("Commands", "Queue", "Alt ;", "Queue a command behind the running one"),
    Shortcut("Commands", "Restart", "Ctrl R", "Restart the running command, or run the last again; Ctrl Shift R kills it first"),
    Shortcut("Commands", "Open in editor", "Ctrl Shift E", "Edit the command in a larger editor"),
    Shortcut("Commands", "Jump between prompts", "Ctrl Shift ↑ ↓", "Previous or next prompt"),
    Shortcut("Commands", "Type in all panes", "Alt Shift M", "Type in every pane; click a pane's Multi tag to leave it out"),
    Shortcut("Text", "Copy", "Ctrl Shift C", "Copy the selection"),
    Shortcut("Text", "Paste", "Ctrl Shift V", "Paste"),
    Shortcut("Text", "Clipboard history", "Ctrl Shift H", "Clipboard history: everything copied, to copy again, join or save"),
    Shortcut("Text", "Scroll mode", "Alt P", "Scroll mode: J K to move, / to find, V to select, Y to copy, Q to leave"),
    Shortcut("Text", "Zoom text", "Ctrl = −", "Larger or smaller text; Ctrl 0 resets it"),
    Shortcut("Window", "New window", "Ctrl Shift N", "New window"),
    Shortcut("Window", "Move pane to window", "Alt Shift O", "Move pane to a new window, and back"),
    Shortcut("Window", "Keep preview", "Ctrl Shift S", "Keep the panes opened for a look"),
    Shortcut("Window", "Tools", "Ctrl Shift I", "Tools: Find, History, Background, Timers, Notes, Clipboard"),
    Shortcut("Window", "Roamer", "Alt `", "Show or hide the roamer; Alt Shift ` moves it to the next side"),
    Shortcut("Window", "Move pane to roamer", "Alt Shift R", "Move pane to the roamer, and back"),
    Shortcut("Window", "Settings", "Ctrl ,", "Settings"),
];

fn config_key(key: Key) -> &'static str {
    match key {
        Key::Theme => "theme",
        Key::Accent => "accent",
        Key::Family => "font-family",
        Key::Size => "font-size",
        Key::LineHeight => "line-height",
        Key::Contrast => "min-contrast",
        Key::UiFamily => "ui-font-family",
        Key::UiSize => "ui-font-size",
        Key::WebSize => "web-font-size",
        Key::Captions => "captions",
        Key::WsTheme => "theme",
        Key::Ligatures => "ligatures",
        Key::CommandBars => "command-bars",
        Key::PromptChips => "prompt-chips",
        Key::Web => "web",
        Key::Restore => "restore",
        Key::Login | Key::Boot => "",
        Key::WebPort => "web-port",
        Key::WsColors => "workspace-colors",
        Key::Bold => "bold-text",
        Key::QuakeHeight => "quake-height",
        Key::QuakeWidth => "quake-width",
        Key::QuakePosition => "quake-position",
        Key::QuakeAlign => "quake-align",
        Key::QuakeMonitor => "quake-monitor",
        Key::QuakeAllWorkspaces => "quake-all-workspaces",
        Key::QuakeHideOnBlur => "quake-hide-on-blur",
        Key::EditorColors => "editor-colors",
        Key::ColorMarks => "color-marks",
        Key::Debug | Key::ProjTheme | Key::ProjTint | Key::KeepAdd => "",
    }
}

impl App {
    pub(super) fn open_settings(&mut self) {
        self.palette = None;
        self.menu = None;
        // The machines as config.toml has them now, edited by hand or not.
        let read = persist::load_config();
        self.config.machine = read.machine;
        self.config.keep_open = read.keep_open;
        self.config.downloads = read.downloads;
        self.config.drop_folder = read.drop_folder;
        self.settings = Some(Settings::default());
        self.boot_looked();
        self.full = true;
        self.redraw();
    }

    /// Start at boot looked at again, for Settings › General to say.
    pub(super) fn boot_looked(&mut self) {
        let status = (!cfg!(target_arch = "wasm32")).then(crate::boot::status);
        if let Some(s) = &mut self.settings {
            s.boot = status;
        }
    }

    /// Appearance again, when the theme picker was opened from there.
    pub(super) fn settings_again(&mut self) {
        if std::mem::take(&mut self.settings_after) {
            self.open_settings();
            if let Some(s) = &mut self.settings {
                s.section = APPEARANCE;
            }
        }
    }

    /// The project open in its list.
    fn shown_project(&self) -> Option<String> {
        self.settings.as_ref().and_then(|s| s.project.clone())
    }

    /// What was typed for a project kept (a folder added to it, or a new
    /// project made and shown), or let go of.
    fn finish_adding(&mut self, keep: bool) {
        let Some((folder, field)) = self.settings.as_mut().and_then(|s| s.adding.take()) else { return };
        let typed = field.string().trim().to_string();
        if keep && !typed.is_empty() {
            if folder {
                if let Some(name) = self.shown_project() {
                    let path = persist::shorten(&persist::expand(&typed));
                    super::projects::change(|b| {
                        let f = b.folders.entry(name).or_default();
                        if !f.contains(&path) {
                            f.push(path);
                        }
                    });
                }
            } else {
                super::projects::change(|b| {
                    if !b.made.contains(&typed) {
                        b.made.push(typed.clone());
                    }
                });
                if let Some(s) = &mut self.settings {
                    (s.ws, s.project) = (None, Some(typed));
                }
            }
        }
        self.full = true;
        self.side_dirty = true;
        self.redraw();
    }

    /// Settings › Workspaces, a project open (a project's cog in its badge's list).
    pub(super) fn open_project_settings(&mut self, name: &str) {
        self.open_settings();
        if let Some(s) = &mut self.settings {
            s.section = WORKSPACES;
            s.project = Some(name.to_string());
        }
    }

    pub(super) fn close_settings(&mut self) {
        self.settings = None;
        self.full = true;
        self.redraw();
        if let Some(w) = &self.window {
            w.set_cursor(CursorIcon::Text);
        }
    }

    pub(super) fn modified(&self, key: Key) -> bool {
        let c = &self.config;
        match key {
            Key::Theme => themes::by_name(&c.theme).name != themes::by_name(&persist::default_theme()).name,
            Key::Accent => crate::theme::accent(&c.accent) != crate::theme::accent(&persist::default_accent()),
            Key::Family => !c.font_family.eq_ignore_ascii_case(font::TERMINAL_DEFAULT),
            Key::Size => self.font_size != persist::default_font_size(),
            Key::LineHeight => (c.line_height - persist::default_line_height()).abs() > 0.001,
            Key::Contrast => (c.min_contrast - persist::default_min_contrast()).abs() > 0.001,
            Key::UiFamily => !c.ui_font_family.eq_ignore_ascii_case(font::INTERFACE_DEFAULT),
            Key::UiSize => c.ui_font_size != persist::default_ui_font_size(),
            Key::WebSize => c.web_font_size.is_some_and(|s| s != c.font_size),
            Key::Captions => !c.captions,
            Key::WsTheme => false,
            Key::Ligatures => !c.ligatures,
            Key::CommandBars => c.command_bars,
            Key::PromptChips => !c.prompt_chips,
            Key::Web => !c.web,
            Key::Restore => c.restore != persist::default_restore(),
            Key::Login | Key::Boot => false,
            Key::WebPort => c.web_port != persist::default_web_port(),
            Key::WsColors => !c.workspace_colors,
            Key::Bold => c.bold_text,
            Key::QuakeHeight => c.quake_height != persist::default_quake_height(),
            Key::QuakeWidth => c.quake_width != persist::default_quake_width(),
            Key::QuakePosition => !c.quake_position.eq_ignore_ascii_case(&persist::default_quake_position()),
            Key::QuakeAlign => !c.quake_align.eq_ignore_ascii_case(&persist::default_quake_align()),
            Key::QuakeMonitor => !c.quake_monitor.eq_ignore_ascii_case(&persist::default_quake_monitor()),
            Key::QuakeAllWorkspaces => !c.quake_all_workspaces,
            Key::QuakeHideOnBlur => c.quake_hide_on_blur,
            Key::EditorColors => !c.editor_colors.eq_ignore_ascii_case(&persist::default_editor_colors()),
            Key::ColorMarks => !c.color_marks.eq_ignore_ascii_case(&persist::default_color_marks()),
            Key::Debug | Key::ProjTheme | Key::ProjTint | Key::KeepAdd => false,
        }
    }

    pub(super) fn set_theme(&mut self, i: usize) {
        let Some(theme) = themes::at(i) else { return };
        themes::keep(theme.name);
        self.theme = theme;
        self.config.theme = theme.name.to_string();
        // Each pane takes it, unless its workspace has a theme of its own,
        // as the next frame is drawn.
        self.full = true;
        persist::set_config_value("theme", &format!("{:?}", theme.name));
    }

    fn set_family(&mut self, key: Key, name: String) {
        match key {
            Key::Family => self.config.font_family = name.clone(),
            _ => self.config.ui_font_family = name.clone(),
        }
        persist::set_config_value(config_key(key), &format!("{name:?}"));
        self.reload_fonts();
    }

    /// A setting back as it started, its line in the config commented out.
    fn reset(&mut self, key: Key) {
        match key {
            Key::Theme => {
                let i = themes::all().iter().find(|(_, t, _)| t.name == persist::default_theme()).map_or(0, |t| t.0);
                self.set_theme(i);
            }
            Key::Accent => {
                self.config.accent = persist::default_accent();
                self.accent = crate::theme::accent(&self.config.accent);
            }
            Key::Family => {
                self.config.font_family = persist::default_font_family();
                self.reload_fonts();
            }
            Key::UiFamily => {
                self.config.ui_font_family = persist::default_ui_font_family();
                self.reload_fonts();
            }
            Key::Size => {
                self.config.font_size = persist::default_font_size();
                self.set_font_size(self.config.font_size);
            }
            Key::Contrast => {
                self.config.min_contrast = persist::default_min_contrast();
                self.refresh_panes();
            }
            Key::LineHeight => {
                self.config.line_height = persist::default_line_height();
                self.reload_fonts();
            }
            Key::WebSize => {
                self.config.web_font_size = None;
                if cfg!(target_arch = "wasm32") {
                    self.set_font_size(self.config.font_size);
                }
            }
            Key::UiSize => {
                self.config.ui_font_size = persist::default_ui_font_size();
                self.reload_fonts();
            }
            Key::Captions => {
                self.config.captions = true;
                self.relayout();
            }
            Key::WsTheme | Key::ProjTheme | Key::ProjTint => {}
            Key::Bold => {
                self.config.bold_text = false;
                self.reload_fonts();
            }
            Key::WsColors => {
                self.config.workspace_colors = true;
                self.retint();
            }
            Key::CommandBars => {
                self.config.command_bars = false;
                self.refresh_panes();
            }
            Key::PromptChips => {
                self.config.prompt_chips = true;
                self.refresh_panes();
            }
            // The session's server sees them in the config (webhost.rs).
            Key::Login | Key::Boot => {}
            Key::Restore => self.config.restore = persist::default_restore(),
            Key::Web => self.config.web = true,
            Key::WebPort => {
                self.config.web_port = persist::default_web_port();
                self.web_moved();
            }
            Key::Ligatures => {
                self.config.ligatures = true;
                self.reload_fonts();
            }
            // The quake window's: read again each time it is shown.
            Key::QuakeHeight => self.config.quake_height = persist::default_quake_height(),
            Key::QuakeWidth => {
                self.config.quake_width = persist::default_quake_width();
                self.quake_sides_unset();
            }
            Key::QuakePosition => self.config.quake_position = persist::default_quake_position(),
            Key::EditorColors => self.config.editor_colors = persist::default_editor_colors(),
            Key::ColorMarks => {
                self.config.color_marks = persist::default_color_marks();
                self.refresh_panes();
            }
            Key::QuakeAlign => {
                self.config.quake_align = persist::default_quake_align();
                self.quake_sides_unset();
            }
            Key::QuakeMonitor => self.config.quake_monitor = persist::default_quake_monitor(),
            Key::QuakeAllWorkspaces => self.config.quake_all_workspaces = true,
            Key::QuakeHideOnBlur => self.config.quake_hide_on_blur = false,
            Key::Debug | Key::KeepAdd => return,
        }
        persist::unset_config_value(config_key(key));
        if matches!(key, Key::QuakeHeight | Key::QuakeWidth | Key::QuakePosition | Key::QuakeAlign | Key::QuakeMonitor | Key::QuakeAllWorkspaces | Key::QuakeHideOnBlur) {
            self.quake_apply_settings();
        }
    }

    /// A workspace's name, made a field with all of it selected.
    fn start_rename(&mut self, wi: usize) {
        self.finish_rename(true);
        let Some(name) = self.workspaces.get(wi).map(|w| w.name.clone()) else { return };
        let mut field = TextField::new(&name);
        field.anchor = Some(0);
        if let Some(s) = &mut self.settings {
            s.renaming = Some((wi, field));
        }
    }

    /// The name typed kept, or let go of; an empty one is not kept.
    fn finish_rename(&mut self, keep: bool) {
        let Some((wi, field)) = self.settings.as_mut().and_then(|s| s.renaming.take()) else { return };
        let name = field.string().trim().to_string();
        if keep && !name.is_empty() {
            if let Some(ws) = self.workspaces.get_mut(wi) {
                if ws.name != name {
                    ws.name = name;
                    self.unsaved = true;
                    self.set_title();
                }
            }
        }
        self.full = true;
        self.redraw();
    }

    /// The open workspace's color typed as hex, kept when it is one.
    fn finish_hex(&mut self, keep: bool) {
        let Some(s) = &mut self.settings else { return };
        let Some(field) = s.hex.take() else { return };
        if let (true, Some(color), Some(wi)) = (keep, hex_color(&field.string()), s.ws) {
            if let Some(ws) = self.workspaces.get_mut(wi) {
                ws.accent = Some(format!("#{color:06x}"));
                self.unsaved = true;
            }
        }
        self.full = true;
        self.redraw();
    }

    /// Where `hit` was last drawn.
    fn hit_rect(&self, hit: Hit) -> Rect {
        self.settings.as_ref().and_then(|s| s.hits.iter().rev().find(|(_, h)| *h == hit).map(|(r, _)| *r)).unwrap_or_default()
    }

    /// A list opened under what was clicked.
    pub(super) fn open_list(&mut self, key: Key, ws: usize, items: Vec<String>, current: Option<usize>, plain: bool, anchor: Rect) {
        let selected = current.unwrap_or(0);
        if let Some(s) = &mut self.settings {
            s.dropdown = Some(Dropdown { key, ws, items, current, plain, filter: TextField::default(), selected, first: selected.saturating_sub(4), anchor });
        }
    }

    /// The themes to pick from for a workspace or a project, the first its own
    /// none, and which of them `now` is.
    fn theme_choices(now: Option<String>) -> (Vec<String>, Option<usize>) {
        themes::load();
        let mut items = vec!["Default".to_string()];
        items.extend(themes::all().iter().map(|(_, t, _)| t.name.to_string()));
        let at = now.map_or(Some(0), |c| items.iter().position(|n| *n == c));
        (items, at)
    }

    /// Choice `i` of a setting taken.
    fn pick(&mut self, key: Key, i: usize) {
        let (choices, now): (&[&str], &mut String) = match key {
            Key::EditorColors => (super::editor::syntax::SCHEMES, &mut self.config.editor_colors),
            Key::ColorMarks => (COLOR_MARKS, &mut self.config.color_marks),
            Key::Restore => (RESTORES, &mut self.config.restore),
            Key::QuakePosition => (QUAKE_POSITIONS, &mut self.config.quake_position),
            Key::QuakeAlign => (QUAKE_ALIGNS, &mut self.config.quake_align),
            Key::QuakeMonitor => (QUAKE_MONITORS, &mut self.config.quake_monitor),
            _ => return,
        };
        let Some(next) = choices.get(i) else { return };
        *now = next.to_string();
        persist::set_config_value(config_key(key), &format!("{next:?}"));
        match key {
            Key::ColorMarks => self.refresh_panes(),
            Key::QuakeAlign => {
                self.quake_sides_unset();
                self.quake_apply_settings();
            }
            Key::QuakePosition | Key::QuakeMonitor => self.quake_apply_settings(),
            _ => {}
        }
    }

    /// A switch turned over.
    fn toggle(&mut self, key: Key) {
        let c = &mut self.config;
        let on = match key {
            Key::Boot => {
                // On, or meant to be (on by default, not taken): off.
                let to = !(crate::boot::on() || self.config.start_at_boot);
                self.config.start_at_boot = to;
                match crate::boot::set(to) {
                    Ok(Some(said)) => self.toast("Start at boot", &said, None, None),
                    Ok(None) => {}
                    Err(e) => self.toast("Start at boot", &e.to_string(), None, None),
                }
                self.boot_looked();
                return;
            }
            Key::Login => {
                if let Err(e) = crate::login::set(!crate::login::on()) {
                    self.toast("Open at login", &e.to_string(), None, None);
                }
                return;
            }
            // The switch every jot here looks for, not a setting.
            Key::Debug => {
                if let Err(e) = crate::debuglog::set(!crate::debug()) {
                    self.toast("Debug log", &e.to_string(), None, None);
                }
                return;
            }
            Key::Captions => &mut c.captions,
            Key::Bold => &mut c.bold_text,
            Key::WsColors => &mut c.workspace_colors,
            Key::CommandBars => &mut c.command_bars,
            Key::PromptChips => &mut c.prompt_chips,
            Key::Web => &mut c.web,
            Key::Ligatures => &mut c.ligatures,
            Key::QuakeAllWorkspaces => &mut c.quake_all_workspaces,
            Key::QuakeHideOnBlur => &mut c.quake_hide_on_blur,
            _ => return,
        };
        *on = !*on;
        let on = *on;
        persist::set_config_value(config_key(key), if on { "true" } else { "false" });
        match key {
            Key::WsColors => self.retint(),
            Key::PromptChips => {
                if !on {
                    self.prompt_chips_off();
                }
                self.refresh_panes();
            }
            Key::CommandBars => self.refresh_panes(),
            Key::Web => self.web_moved(),
            Key::Ligatures | Key::Bold => self.reload_fonts(),
            Key::QuakeAllWorkspaces | Key::QuakeHideOnBlur => self.quake_apply_settings(),
            _ => {}
        }
        self.relayout();
    }

    /// The quake window's width now, dragged or set.
    pub(super) fn quake_width(&self) -> i32 {
        (super::quake::Shape::of(&self.config).rect()[2] * 100.0).round() as i32
    }

    /// The quake window's width (true) or height, in percent of the screen.
    fn quake_size(&mut self, width: bool, v: i32) {
        let v = v.clamp(10, 100) as u32;
        let at = if width { &mut self.config.quake_width } else { &mut self.config.quake_height };
        if *at == v && !(width && self.config.quake_left >= 0.0) {
            return;
        }
        *at = v;
        if width {
            self.quake_sides_unset();
        }
        persist::set_config_value(config_key(if width { Key::QuakeWidth } else { Key::QuakeHeight }), &v.to_string());
        self.quake_apply_settings();
    }

    fn step(&mut self, key: Key, by: i32) {
        match key {
            Key::Size => {
                self.set_font_size(self.font_size + by as f32);
                self.config.font_size = self.font_size;
                persist::set_config_value("font-size", &format!("{}", self.font_size));
            }
            Key::WebSize => {
                let size = (self.config.web_font_size.unwrap_or(self.config.font_size) + by as f32).clamp(6.0, 48.0);
                self.web_text_size(size);
                // This one a tab: at once. Another takes it as it is reloaded.
                if cfg!(target_arch = "wasm32") {
                    self.set_font_size(size);
                }
            }
            Key::Contrast => {
                let v = ((self.config.min_contrast * 2.0).round() + by as f32) / 2.0;
                self.config.min_contrast = v.clamp(1.0, 21.0);
                persist::set_config_value("min-contrast", &format!("{:.1}", self.config.min_contrast));
                self.refresh_panes();
            }
            Key::LineHeight => {
                let v = ((self.config.line_height * 20.0).round() + by as f32) / 20.0;
                self.config.line_height = v.clamp(0.8, 2.0);
                persist::set_config_value("line-height", &format!("{:.2}", self.config.line_height));
                self.reload_fonts();
            }
            Key::UiSize => {
                self.config.ui_font_size = (self.config.ui_font_size + by as f32).clamp(8.0, 32.0);
                persist::set_config_value("ui-font-size", &format!("{}", self.config.ui_font_size));
                self.reload_fonts();
            }
            // A project's tint, by tens of a percent, to 60; none at 0.
            Key::ProjTint => {
                if let Some(name) = self.shown_project() {
                    super::projects::change(|b| {
                        let l = b.looks.entry(name).or_default();
                        let v = (l.tint.unwrap_or(0) as i32 + by * 10).clamp(0, 60) as u8;
                        l.tint = (v > 0).then_some(v);
                    });
                }
            }
            Key::QuakeHeight => self.quake_size(false, self.config.quake_height as i32 + by * 5),
            Key::QuakeWidth => self.quake_size(true, self.quake_width() + by * 5),
            _ => {}
        }
    }

    /// A list's row taken.
    fn take_item(&mut self, i: usize) {
        let Some(d) = self.settings.as_mut().and_then(|s| s.dropdown.take()) else { return };
        let Some(name) = d.items.get(i).cloned() else { return };
        match d.key {
            // The first of a workspace's themes is the settings' own.
            Key::WsTheme => {
                let own = (i > 0).then(|| {
                    themes::keep(&name);
                    name
                });
                if let Some(ws) = self.workspaces.get_mut(d.ws) {
                    ws.theme = own;
                }
                self.unsaved = true;
            }
            // A project's theme; the first is its workspace's.
            Key::ProjTheme => {
                if let Some(project) = self.shown_project() {
                    let own = (i > 0).then(|| {
                        themes::keep(&name);
                        name
                    });
                    super::projects::change(|b| b.looks.entry(project).or_default().theme = own);
                }
            }
            Key::KeepAdd => self.keep_add(&name, crate::keep::PROGRAMS[0]),
            Key::Family | Key::UiFamily => self.set_family(d.key, name),
            key => self.pick(key, i),
        }
    }

    pub(super) fn settings_do(&mut self, hit: Hit) {
        match hit {
            Hit::Section(i) => {
                if let Some(s) = &mut self.settings {
                    s.section = i;
                    s.medit = None;
                    s.madd = None;
                    s.web_port = None;
                    s.copied = None;
                    s.scroll = 0;
                    s.dropdown = None;
                    s.search = TextField::default();
                    s.searching = false;
                }
                if i == GENERAL {
                    self.boot_looked();
                }
            }
            Hit::Search => {
                if let Some(s) = &mut self.settings {
                    s.searching = true;
                }
            }
            Hit::SearchClear => {
                if let Some(s) = &mut self.settings {
                    s.search = TextField::default();
                    s.scroll = 0;
                }
            }
            // A row of either list opened where it is, or closed up again;
            // from what was found, on its page.
            Hit::Ws(_) | Hit::Project(_) => {
                let project = match hit {
                    Hit::Project(i) => self.project_rows().get(i).map(|r| r.project.name.clone()),
                    _ => None,
                };
                if let Some(s) = &mut self.settings {
                    if !s.search.text.is_empty() {
                        s.search = TextField::default();
                        s.searching = false;
                        s.section = WORKSPACES;
                        s.scroll = 0;
                        (s.ws, s.project) = (None, None);
                    }
                    s.hex = None;
                    s.ws = match hit {
                        Hit::Ws(i) if s.ws != Some(i) => Some(i),
                        _ => None,
                    };
                    let was = s.project.take();
                    s.project = project.filter(|p| was.as_ref() != Some(p));
                }
            }
            Hit::SetBack(sid) => self.set_back(sid),
            Hit::KeepAdd | Hit::KeepAgent(..) | Hit::KeepRemove(_) | Hit::KeepOpen(_) | Hit::KeepLive(_) | Hit::WsAgent(..) => {
                let anchor = self.hit_rect(hit);
                self.keep_hit(hit, anchor);
            }
            Hit::CopyVersion | Hit::CopyQuake => {
                let text = if hit == Hit::CopyVersion { crate::version() } else { "jot --quake".to_string() };
                self.clip_set(text, false);
                if let Some(s) = &mut self.settings {
                    s.copied = Some(hit);
                }
            }
            Hit::BootFix => {
                if let Err(e) = crate::boot::set(true) {
                    self.toast("Start at boot", &e.to_string(), None, None);
                }
                self.boot_looked();
            }
            Hit::LingerFix => {
                if let Err(e) = crate::boot::enable_linger() {
                    self.toast("Start before login", &format!("{e}. Run it yourself: sudo {}", crate::boot::linger_command()), None, None);
                }
                self.boot_looked();
            }
            #[cfg(not(target_arch = "wasm32"))]
            Hit::GoogleIn => crate::reach::cli::link_in_background(|| {}),
            #[cfg(not(target_arch = "wasm32"))]
            Hit::GoogleOut => crate::reach::State::update(|s| s.google = None),
            #[cfg(not(target_arch = "wasm32"))]
            Hit::DevicesForget => crate::reach::State::update(|s| s.devices.clear()),
            #[cfg(not(target_arch = "wasm32"))]
            Hit::ReachToggle => crate::reach::State::update(|s| s.off = !s.off),
            #[cfg(target_arch = "wasm32")]
            Hit::GoogleIn | Hit::GoogleOut | Hit::DevicesForget | Hit::ReachToggle => {}
            Hit::CopyLinger => {
                self.clip_set(crate::boot::linger_command(), false);
                if let Some(s) = &mut self.settings {
                    s.copied = Some(hit);
                }
            }
            Hit::OpenConfig => {
                self.close_settings();
                self.open_config_at(None);
            }
            Hit::OpenLog => {
                self.close_settings();
                self.open_in_editor(&crate::debuglog::log_path(), None);
            }
            Hit::WebPort | Hit::WebOpen | Hit::WebCopy => self.web_hit(hit),
            Hit::IconPop => {}
            // The machine being edited: what its ⋮ held, now by its Save.
            Hit::MachineAct(a) => {
                let was = self.settings.as_ref().and_then(|s| s.medit.as_ref()).map(|e| e.was.clone()).unwrap_or_default();
                if let Some(i) = self.machine_rows().iter().position(|r| !r.host.is_empty() && r.host == was) {
                    match a {
                        0 => self.machine_hit(Hit::MachineTest(i)),
                        1 => self.machine_config(i),
                        _ => self.machine_remove(i),
                    }
                }
            }
            Hit::MachineEdit(_) | Hit::MachineColor(_) | Hit::MachineIcon(_) | Hit::MachineIcons | Hit::MachineTest(_) | Hit::MachineFix(_) | Hit::MachineReconnect(_) | Hit::MachineAddField | Hit::MachineSuggest(_) | Hit::MachineAdd | Hit::EditField(_) | Hit::EditStart(_) | Hit::EditCancel | Hit::EditSave => self.machine_hit(hit),
            Hit::ProjIcon(i) => {
                if let Some(name) = self.shown_project() {
                    super::projects::change(|b| b.looks.entry(name).or_default().icon = icons::PROJECT.get(i).copied());
                }
            }
            Hit::ProjColor(i) => {
                if let Some(name) = self.shown_project() {
                    // The one it has, clicked again: none again (gray, the
                    // workspace having the color).
                    let pick = super::projects::COLORS.get(i).map(|c| c.0);
                    super::projects::change(|b| {
                        let l = b.looks.entry(name).or_default();
                        l.color = if l.color == pick { None } else { pick };
                    });
                }
            }
            Hit::ProjThemeOpen => {
                let (items, at) = Self::theme_choices(self.shown_project().and_then(|n| super::projects::look_of(&n).theme));
                let anchor = self.hit_rect(hit);
                self.open_list(Key::ProjTheme, 0, items, at, false, anchor);
            }
            Hit::WsTheme(wi) => {
                let (items, at) = Self::theme_choices(self.workspaces.get(wi).and_then(|w| w.theme.clone()));
                let anchor = self.hit_rect(hit);
                self.open_list(Key::WsTheme, wi, items, at, false, anchor);
            }
            Hit::FolderRemove(i) => {
                if let Some(name) = self.shown_project() {
                    super::projects::change(|b| {
                        if let Some(f) = b.folders.get_mut(&name) {
                            if i < f.len() {
                                f.remove(i);
                            }
                            if f.is_empty() {
                                b.folders.remove(&name);
                            }
                        }
                    });
                }
            }
            Hit::FolderAdd | Hit::ProjNew => {
                if let Some(s) = self.settings.as_mut().filter(|s| s.adding.is_none()) {
                    s.adding = Some((hit == Hit::FolderAdd, TextField::default()));
                }
            }
            Hit::Themes => {
                self.settings = None;
                self.open_theme_step(None);
                self.settings_after = true;
            }
            Hit::Accent(i) => {
                let (name, color) = ACCENTS[i];
                self.accent = color;
                self.config.accent = name.to_string();
                persist::set_config_value("accent", &format!("{name:?}"));
            }
            Hit::Toggle(key) => self.toggle(key),
            Hit::Step(key, by) => self.step(key, by),
            Hit::Pick(key, i) => self.pick(key, i),
            Hit::Open(key) => {
                let anchor = self.hit_rect(hit);
                let at = |items: &[&str], now: &str| items.iter().position(|n| n.eq_ignore_ascii_case(now));
                let (items, current, plain) = match key {
                    Key::EditorColors => {
                        let all = super::editor::syntax::SCHEMES;
                        (all.iter().map(|s| s.to_string()).collect(), at(all, &self.config.editor_colors), true)
                    }
                    Key::ColorMarks => (COLOR_MARKS.iter().map(|s| s.to_string()).collect(), at(COLOR_MARKS, &self.config.color_marks), true),
                    _ => {
                        let now = if key == Key::Family { self.config.font_family.clone() } else { self.config.ui_font_family.clone() };
                        let Some(s) = &mut self.settings else { return };
                        let items = if key == Key::Family { s.mono.get_or_insert_with(|| font::families(true)).clone() } else { s.all.get_or_insert_with(|| font::families(false)).clone() };
                        let at = items.iter().position(|n| n.eq_ignore_ascii_case(&now));
                        (items, at, false)
                    }
                };
                self.open_list(key, 0, items, current, plain, anchor);
            }
            Hit::Item(i) => self.take_item(i),
            Hit::Reset(key) => self.reset(key),
            Hit::ResetFont(key) => {
                self.reset(key);
                self.reset(if key == Key::Family { Key::Size } else { Key::UiSize });
            }
            Hit::QuakeSize => {
                self.reset(Key::QuakeHeight);
                self.reset(Key::QuakeWidth);
            }
            Hit::Close => return self.close_settings(),
            Hit::WsAccent(wi, i) => {
                if let Some(ws) = self.workspaces.get_mut(wi) {
                    ws.accent = ACCENTS.get(i).map(|(n, _)| n.to_string());
                }
                self.unsaved = true;
            }
            Hit::WsHex(wi) => {
                let now = self.workspaces.get(wi).and_then(|w| w.accent.as_deref()?.strip_prefix('#').map(String::from)).unwrap_or_default();
                if let Some(s) = self.settings.as_mut().filter(|s| s.hex.is_none()) {
                    let mut f = TextField::new(&now);
                    f.anchor = Some(0);
                    s.hex = Some(f);
                }
            }
            Hit::WsName(wi) => {
                if !self.settings.as_ref().is_some_and(|s| s.renaming.as_ref().is_some_and(|(r, _)| *r == wi)) {
                    self.start_rename(wi);
                }
            }
            // (In settings_click: closing needs the event loop, dragging the
            // pointer. The rest are to rest on.)
            Hit::WsClose(_) | Hit::QuakeEdge(_) | Hit::Thumb | Hit::Track | Hit::MachineWhy(_) | Hit::Shortcut(_) => {}
        }
        self.full = true;
        self.redraw();
    }

    fn scroll_by(&mut self, by: i32) {
        if let Some(s) = &mut self.settings {
            s.scroll = (s.scroll + by).clamp(0, (s.content_h - s.view_h).max(0));
            self.full = true;
            self.redraw();
        }
    }

    /// A field being typed in: given the key, with copy and paste.
    pub(super) fn settings_field(&mut self, code: KeyCode, text: Option<&str>, field: impl FnOnce(&mut Settings) -> Option<&mut TextField>) -> crate::field::Outcome {
        let pasted = if self.mods.control_key() && code == KeyCode::KeyV { self.clip_get(false) } else { None };
        let copied: std::cell::RefCell<Option<String>> = std::cell::RefCell::new(None);
        let mods = self.mods;
        let out = match self.settings.as_mut().and_then(field) {
            Some(f) => f.key(code, mods, text, &mut || pasted.clone(), &mut |t| *copied.borrow_mut() = Some(t)),
            None => crate::field::Outcome::Moved,
        };
        if let Some(s) = copied.into_inner() {
            self.clip_set(s, false);
        }
        self.full = true;
        self.redraw();
        out
    }

    pub(super) fn settings_key(&mut self, event: &winit::event::KeyEvent) {
        let PhysicalKey::Code(code) = event.physical_key else { return };
        let text = event.text.as_deref();
        // A machine's field, or the Add field, has them (machines.rs); the
        // browser's port (browser.rs).
        if self.machine_key(code, text) || self.web_key(code, text) {
            return;
        }
        let Some(s) = &self.settings else { return };
        let enter = matches!(code, KeyCode::Enter | KeyCode::NumpadEnter);
        let escape = code == KeyCode::Escape;
        // A project's folder or a new project's name, a workspace's name, its
        // color: Enter keeps what is typed, Escape lets it go.
        if s.adding.is_some() {
            if enter || escape {
                return self.finish_adding(enter);
            }
            self.settings_field(code, text, |s| s.adding.as_mut().map(|a| &mut a.1));
            return;
        }
        if s.renaming.is_some() {
            if enter || escape {
                return self.finish_rename(enter);
            }
            self.settings_field(code, text, |s| s.renaming.as_mut().map(|r| &mut r.1));
            return;
        }
        if s.hex.is_some() {
            if enter || escape {
                return self.finish_hex(enter);
            }
            self.settings_field(code, text, |s| s.hex.as_mut());
            return;
        }
        // With a list open, the keys are its.
        if let Some(d) = &s.dropdown {
            let (n, at, plain) = (d.shown().len(), d.selected, d.plain);
            let picked = d.shown().get(at).map(|(i, _)| *i);
            let last = n.saturating_sub(1);
            let to = match code {
                KeyCode::ArrowUp => at.saturating_sub(1),
                KeyCode::ArrowDown => (at + 1).min(last),
                KeyCode::PageUp => at.saturating_sub(10),
                KeyCode::PageDown => (at + 10).min(last),
                _ if escape => {
                    if let Some(s) = &mut self.settings {
                        s.dropdown = None;
                    }
                    self.full = true;
                    return self.redraw();
                }
                _ if enter => {
                    if let Some(i) = picked {
                        self.settings_do(Hit::Item(i));
                    } else if d.key == Key::KeepAdd {
                        // A folder in none of the lists, typed in full.
                        let typed = d.filter.string();
                        if let Some(s) = &mut self.settings {
                            s.dropdown = None;
                        }
                        self.keep_add(&typed, crate::keep::PROGRAMS[0]);
                        self.full = true;
                        self.redraw();
                    }
                    return;
                }
                _ if plain => return,
                _ => {
                    let changed = self.settings_field(code, text, |s| s.dropdown.as_mut().map(|d| &mut d.filter)) == crate::field::Outcome::Changed;
                    if changed { 0 } else { at }
                }
            };
            if let Some(d) = self.settings.as_mut().and_then(|s| s.dropdown.as_mut()) {
                d.selected = to;
            }
            self.full = true;
            return self.redraw();
        }
        let page = s.view_h * 9 / 10;
        let step = self.px(38.0);
        let empty = s.search.text.is_empty();
        match code {
            KeyCode::Escape if !empty => self.settings_do(Hit::SearchClear),
            KeyCode::Escape => self.close_settings(),
            KeyCode::ArrowUp => self.scroll_by(-step),
            KeyCode::ArrowDown => self.scroll_by(step),
            KeyCode::PageUp => self.scroll_by(-page),
            KeyCode::PageDown => self.scroll_by(page),
            KeyCode::Space if empty => self.scroll_by(page),
            KeyCode::Home if empty => self.scroll_by(-1_000_000),
            KeyCode::End if empty => self.scroll_by(1_000_000),
            KeyCode::Tab => {
                let n = SECTIONS.len();
                let next = if self.mods.shift_key() { (s.section + n - 1) % n } else { (s.section + 1) % n };
                self.settings_do(Hit::Section(next));
            }
            // Anything else typed looks for a setting.
            _ => {
                if self.settings_field(code, text, |s| Some(&mut s.search)) == crate::field::Outcome::Changed {
                    if let Some(s) = &mut self.settings {
                        s.scroll = 0;
                    }
                }
            }
        }
    }

    pub(super) fn settings_rect(&self) -> Rect {
        let (w, h) = (self.canvas.width, self.canvas.height);
        let width = self.px(940.0).min(w - 2 * self.px(24.0));
        let height = self.px(620.0).min(h - 2 * self.px(24.0));
        Rect { x: (w - width) / 2, y: (h - height) / 2, w: width, h: height }
    }

    fn settings_hit(&self, x: i32, y: i32) -> Option<Hit> {
        self.settings.as_ref()?.hits.iter().rev().find(|(r, _)| r.contains(x, y)).map(|(_, h)| *h)
    }

    /// What the pointer rests on, for its tooltip: a shortcut in full, why a
    /// machine cannot be reached, what an icon does.
    pub(super) fn settings_tip(&self) -> Option<(Rect, String)> {
        let (x, y) = self.pointer;
        let s = self.settings.as_ref().filter(|s| s.dropdown.is_none())?;
        let (r, hit) = s.hits.iter().rev().find(|(r, _)| r.contains(x, y))?;
        let words = match hit {
            Hit::Shortcut(i) => {
                let Shortcut(_, name, _, full) = SHORTCUTS_LIST.get(*i)?;
                if name == full {
                    return None;
                }
                full.to_string()
            }
            Hit::MachineWhy(i) => self.machine_rows().get(*i)?.why.clone()?,
            h @ (Hit::CopyVersion | Hit::CopyQuake | Hit::WebCopy | Hit::CopyLinger) => if s.copied == Some(*h) { "Copied" } else { "Copy" }.into(),
            Hit::Reset(_) | Hit::ResetFont(_) | Hit::QuakeSize => "Reset".into(),
            _ => return None,
        };
        Some((*r, words))
    }

    /// A click while the settings are open: theirs, wherever it is. A
    /// click outside them closes them; outside a list, the list.
    pub(super) fn settings_click(&mut self, event_loop: &ActiveEventLoop) -> bool {
        if self.settings.is_none() {
            return false;
        }
        let (x, y) = self.pointer;
        let hit = self.settings_hit(x, y);
        // A click off what is being typed keeps it.
        let s = self.settings.as_ref();
        let renaming = s.and_then(|s| s.renaming.as_ref()).is_some_and(|(r, _)| hit != Some(Hit::WsName(*r)));
        let hexing = s.is_some_and(|s| s.hex.is_some() && !matches!(hit, Some(Hit::WsHex(_))));
        let adding = s.and_then(|s| s.adding.as_ref()).is_some_and(|(folder, _)| hit != Some(if *folder { Hit::FolderAdd } else { Hit::ProjNew }));
        let saving = s.and_then(|s| s.medit.as_ref()).is_some_and(|e| e.was.is_empty() && hit != Some(Hit::EditField(3)));
        if renaming {
            self.finish_rename(true);
        }
        if hexing {
            self.finish_hex(true);
        }
        if adding {
            self.finish_adding(true);
        }
        if saving {
            self.machine_hit(Hit::EditSave);
        }
        if hit != Some(Hit::WebPort) {
            self.web_port_typed(true);
        }
        if let Some(s) = self.settings.as_mut().filter(|s| s.searching && hit != Some(Hit::Search)) {
            s.searching = false;
            self.full = true;
            self.redraw();
        }
        let list_open = self.settings.as_ref().is_some_and(|s| s.dropdown.is_some());
        // The popover of every icon: a click off it closes it, and does
        // nothing else.
        let icons_open = self.settings.as_ref().and_then(|s| s.medit.as_ref()).is_some_and(|e| e.icons.is_some());
        if icons_open && !matches!(hit, Some(Hit::IconPop | Hit::MachineIcon(_) | Hit::MachineIcons)) {
            if let Some(e) = self.settings.as_mut().and_then(|s| s.medit.as_mut()) {
                e.icons = None;
            }
            self.full = true;
            self.redraw();
            return true;
        }
        match hit {
            Some(Hit::IconPop) => {}
            Some(Hit::Item(i)) => self.settings_do(Hit::Item(i)),
            Some(Hit::Track) if list_open => {}
            _ if list_open => {
                if let Some(s) = &mut self.settings {
                    s.dropdown = None;
                }
                self.full = true;
                self.redraw();
            }
            Some(Hit::Thumb) => {
                if let Some(s) = &mut self.settings {
                    s.drag = Some((y, s.scroll));
                }
            }
            Some(Hit::QuakeEdge(width)) => {
                // Dragged before by hand to where it is: sized from there.
                if width && self.config.quake_left >= 0.0 {
                    let shape = super::quake::Shape::of(&self.config);
                    let side = shape.align(&self.config.quake_align).to_string();
                    let w = self.quake_width();
                    self.pick(Key::QuakeAlign, QUAKE_ALIGNS.iter().position(|a| *a == side).unwrap_or(1));
                    self.quake_size(true, w);
                }
                if let Some(s) = &mut self.settings {
                    s.edge = Some(width);
                }
            }
            Some(Hit::Track) => {
                let page = self.settings.as_ref().map_or(0, |s| s.view_h * 9 / 10);
                let thumb_y = self.hit_rect(Hit::Thumb).y;
                self.scroll_by(if y < thumb_y { -page } else { page });
            }
            // As Ctrl W: its terminals run on, Ctrl Shift T brings it back.
            Some(Hit::WsClose(wi)) => {
                if let Some(s) = &mut self.settings {
                    s.ws = None;
                }
                self.delete_workspace(wi, event_loop);
                self.full = true;
                self.redraw();
            }
            Some(hit) => self.settings_do(hit),
            None if !self.settings_rect().contains(x, y) => self.close_settings(),
            None => {}
        }
        true
    }

    pub(super) fn settings_release(&mut self) {
        if let Some(s) = &mut self.settings {
            s.drag = None;
            s.edge = None;
        }
    }

    pub(super) fn settings_hover(&mut self, x: i32, y: i32) -> bool {
        let Some(s) = &self.settings else { return false };
        if let Some((from_y, from_scroll)) = s.drag {
            let ratio = s.content_h as f32 / s.view_h.max(1) as f32;
            let max = (s.content_h - s.view_h).max(0);
            let to = (from_scroll + ((y - from_y) as f32 * ratio) as i32).clamp(0, max);
            if let Some(s) = &mut self.settings {
                s.scroll = to;
            }
            self.redraw();
            return true;
        }
        // The quake window's edge, dragged: its width from the side it keeps
        // to (from the middle, both ways), its height from the edge it is on.
        if let Some(width) = s.edge {
            let r = s.screen;
            let part = |at: i32, len: i32| at as f32 * 100.0 / len.max(1) as f32;
            let v = if width {
                match self.config.quake_align.to_ascii_lowercase().as_str() {
                    "left" => part(x - r.x, r.w),
                    "right" => part(r.x + r.w - x, r.w),
                    _ => 2.0 * part((x - r.x - r.w / 2).abs(), r.w),
                }
            } else if self.config.quake_position.eq_ignore_ascii_case("bottom") {
                part(r.y + r.h - y, r.h)
            } else {
                part(y - r.y, r.h)
            };
            self.quake_size(width, v.round() as i32);
            self.full = true;
            self.redraw();
            return true;
        }
        let hit = self.settings_hit(x, y);
        if let Some(s) = &mut self.settings {
            if s.hover != hit {
                s.hover = hit;
                if s.copied.is_some() && s.copied != hit {
                    s.copied = None;
                }
                self.redraw();
            }
        }
        if let Some(w) = &self.window {
            w.set_cursor(match hit {
                Some(Hit::QuakeEdge(true)) => CursorIcon::EwResize,
                Some(Hit::QuakeEdge(false)) => CursorIcon::NsResize,
                _ => CursorIcon::Default,
            });
        }
        true
    }

    pub(super) fn settings_scroll(&mut self, lines: isize) -> bool {
        if self.settings.is_none() {
            return false;
        }
        // Over the popover of every icon: its rows (kept in its length when
        // drawn).
        let (x, y) = self.pointer;
        if let Some(s) = self.settings.as_mut().filter(|s| s.icon_pop.is_some_and(|r| r.contains(x, y))) {
            if let Some(e) = s.medit.as_mut().filter(|e| e.icons.is_some()) {
                e.icons_at = (e.icons_at as isize + lines.signum()).max(0) as usize;
                self.full = true;
                self.redraw();
                return true;
            }
        }
        if let Some(d) = self.settings.as_mut().and_then(|s| s.dropdown.as_mut()) {
            let n = d.shown().len();
            d.selected = (d.selected as isize + lines.signum() * 3).clamp(0, n.saturating_sub(1) as isize) as usize;
            self.full = true;
            self.redraw();
            return true;
        }
        let by = lines as i32 * self.px(16.0);
        self.scroll_by(by);
        true
    }
}

/// A color typed as RRGGBB (or RGB), with or without its #.
pub fn hex_color(s: &str) -> Option<u32> {
    let s = s.trim().trim_start_matches('#');
    let s: String = match s.len() {
        3 => s.chars().flat_map(|c| [c, c]).collect(),
        6 => s.to_string(),
        _ => return None,
    };
    u32::from_str_radix(&s, 16).ok()
}
