//! Settings, on Ctrl , or from the right-click menu and the palette: a
//! window over the panes, its sections as tabs down the left, each a page
//! of its own on the right that scrolls when it is long. Each setting is a row:
//! its name, a line on what it does, its control at the right, and Reset
//! when it is not as it started. What is changed is seen at once and
//! written to the config.

use crate::canvas::icons;
use super::*;
use crate::canvas::{mix, on};
use crate::font;
use crate::theme::ACCENTS;
use crate::themes;


const SECTIONS: [&str; 11] = ["Appearance", "Startup", "Workspaces", "Projects", "Machines", "Browser", "Fonts", "Quake", "Keys", "Debug", "About"];
/// The Projects page's place among them.
pub const PROJECTS: usize = 3;
/// The Machines page's place.
pub const MACHINES: usize = 4;
/// The Browser page's.
pub const BROWSER: usize = 5;
/// The Startup page's, and the Workspaces page's.
const STARTUP: usize = 1;
pub const WORKSPACES: usize = 2;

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
    StatusLine,
    /// A workspace's theme, in the list of themes.
    WsTheme,
    Ligatures,
    CommandBars,
    PromptChips,
    /// Opened at login (login.rs), no setting of the config's; the last
    /// session brought back without asking.
    Login,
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
    /// The project shown in Settings › Projects: its theme, its tint.
    ProjTheme,
    ProjTint,
    /// The debug log: a switch every jot on the machine shares, not a setting.
    Debug,
}

const ALL_KEYS: [Key; 28] = [Key::Restore, Key::WebSize, Key::Bold, Key::WsColors, Key::CommandBars, Key::PromptChips, Key::Web, Key::WebPort, Key::Ligatures, Key::Theme, Key::Accent, Key::Contrast, Key::EditorColors, Key::ColorMarks, Key::Family, Key::Size, Key::LineHeight, Key::UiFamily, Key::UiSize, Key::Captions, Key::StatusLine, Key::QuakeHeight, Key::QuakeWidth, Key::QuakePosition, Key::QuakeAlign, Key::QuakeMonitor, Key::QuakeAllWorkspaces, Key::QuakeHideOnBlur];

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Hit {
    Section(usize),
    Theme(usize),
    /// The theme picker, with the collection (themes.rs).
    MoreThemes,
    Accent(usize),
    Toggle(Key),
    Step(Key, i32),
    Open(Key),
    Item(usize),
    Reset(Key),
    Thumb,
    Track,
    Close,
    /// A workspace's accent: an index into the accents, or none for the settings'.
    WsAccent(usize, usize),
    WsTheme(usize),
    /// A workspace's accent swatch, which opens its colors.
    WsAccentOpen(usize),
    /// A workspace's name, which a click lets you change.
    WsName(usize),
    WsGo(usize),
    /// Closing a workspace: once to ask, again to do it.
    WsClose(usize),
    WsNew,
    /// Not closing the workspace after all.
    WsKeep,
    /// A project in Settings › Projects, shown below the list.
    Project(usize),
    /// A terminal set to a project by hand, set back.
    SetBack(u64),
    /// The project shown: its mark and color picked, its theme's list
    /// opened; a folder of it taken off, one added; a project added.
    ProjIcon(usize),
    ProjColor(usize),
    ProjThemeOpen,
    FolderRemove(usize),
    FolderAdd,
    ProjNew,
    /// Settings › Machines: a row's Edit…, Reconnect; Open config.toml;
    /// the Add field, a host from ~/.ssh/config, Add.
    MachineEdit(usize),
    MachineReconnect(usize),
    MachineConfig,
    MachineAddField,
    MachineSuggest(usize),
    MachineAdd,
    /// A machine's row tested; the fix its test offers, run.
    MachineTest(usize),
    MachineFix(usize),
    /// A machine being edited: a field picked (1 name, 2 host, 3 its
    /// Downloads folder); Connect when jot starts (true) or when used;
    /// Remove, Open in config.toml, Cancel, Save.
    EditField(u8),
    EditStart(bool),
    EditRemove,
    EditConfig,
    EditCancel,
    EditSave,
    /// Settings › Browser: its port typed; its page opened, its address copied.
    WebPort,
    WebOpen,
    WebCopy,
}

pub struct Dropdown {
    pub key: Key,
    /// For a workspace's theme, which workspace.
    pub ws: usize,
    pub items: Vec<String>,
    pub filter: crate::field::TextField,
    pub selected: usize,
    pub first: usize,
    pub anchor: Rect,
}

impl Dropdown {
    fn shown(&self) -> Vec<(usize, String)> {
        let f = self.filter.string().to_lowercase();
        self.items.iter().enumerate().filter(|(_, n)| n.to_lowercase().contains(&f)).map(|(i, n)| (i, n.clone())).collect()
    }
}

pub struct Settings {
    /// How far the page is scrolled, in pixels.
    pub scroll: i32,
    pub hover: Option<Hit>,
    /// What can be clicked, where it was last drawn.
    pub hits: Vec<(Rect, Hit)>,
    pub content_h: i32,
    pub view_h: i32,
    /// Where each section starts on the page.
    pub tops: Vec<i32>,
    /// The page shown: Appearance, Fonts, Keys or About.
    pub section: usize,
    pub dropdown: Option<Dropdown>,
    /// A workspace's colors open, under its swatch.
    pub accent_pop: Option<(usize, Rect)>,
    /// A workspace being renamed, and its name so far.
    pub renaming: Option<(usize, crate::field::TextField)>,
    /// A workspace whose close button has been clicked once.
    pub closing: Option<usize>,
    /// A color typed as hex in a workspace's colors.
    pub hex: crate::field::TextField,
    /// The scrollbar's thumb being dragged: where from, and the scroll then.
    pub drag: Option<(i32, i32)>,
    /// The project shown in Settings › Projects, by name.
    pub project: Option<String>,
    /// A folder for it being typed (true), or a new project's name.
    pub adding: Option<(bool, crate::field::TextField)>,
    /// The installed fonts, read once: monospaced, and all.
    mono: Option<Vec<String>>,
    all: Option<Vec<String>>,
    /// Settings › Machines: a machine being edited, and the Add field
    /// while it has the keys.
    pub medit: Option<MachineEdit>,
    pub madd: Option<crate::field::TextField>,
    /// Settings › Browser: the port being typed; how it stood when last
    /// drawn; its address just copied.
    pub web_port: Option<crate::field::TextField>,
    pub web_state: Option<crate::webstate::State>,
    pub web_copied: bool,
}


/// A machine being edited in Settings › Machines (board 6b): its host as it
/// was (empty: this computer), its fields, which has the keys, and Connect.
pub struct MachineEdit {
    pub was: String,
    pub name: crate::field::TextField,
    pub host: crate::field::TextField,
    pub downloads: crate::field::TextField,
    pub focus: u8,
    pub start: bool,
}
/// The red of something that cannot be undone.
const DANGER: u32 = 0xC9423A;

/// The quake window's choices, as the config has them.
const QUAKE_POSITIONS: &[&str] = &["top", "bottom"];
const QUAKE_ALIGNS: &[&str] = &["left", "center", "right"];
/// How a colour written in a pane is shown (the "jot: colors in output"
/// canvas): its own colour behind it, that at a third with a line at its
/// foot, a line under it, a square in the space before it, the best of
/// those where each fits, or not at all.
pub(super) const COLOR_MARKS: &[&str] = &["Background", "Soft background", "Underline", "Square", "Mixed", "Off"];
const QUAKE_MONITORS: &[&str] = &["pointer", "primary"];

const KEYS: &[(&str, &str)] = &[
    ("Ctrl F", "Find in pane; Enter goes to the previous match"),
    ("Ctrl K", "Go to workspace, pane or folder"),
    ("Ctrl P", "Command palette"),
    ("Ctrl ,", "Settings"),
    ("Alt V", "Split right"),
    ("Alt S", "Split down"),
    ("Alt Shift V", "Split left"),
    ("Alt Shift S", "Split up"),
    ("Alt H J K L", "Move to the pane left, down, up or right"),
    ("Ctrl N", "New pane to the right"),
    ("Alt X", "Close pane"),
    ("Ctrl W", "Close workspace; its terminals run on"),
    ("Ctrl Shift T", "Reopen closed workspace"),
    ("Alt Shift F", "Maximize pane / restore"),
    ("Alt Arrows", "Resize pane"),
    ("Alt =", "Equalize pane sizes"),
    ("Alt N", "New terminal in this pane; the one it showed runs on"),
    ("Alt ,  Alt .", "Previous / next terminal in this pane"),
    ("Alt 1–9", "Go to a workspace"),
    ("Ctrl Tab  Ctrl Shift Tab", "The next / previous workspace tab"),
    ("Alt PgUp  Alt PgDn", "The workspace before / after, as the sidebar lists them"),
    ("Ctrl T  Alt Shift N", "New workspace, in this pane's folder"),
    ("Ctrl Shift S", "Keep the panes shown for a look (splits and closes are saved as you make them)"),
    ("Ctrl Shift Z", "Undo the last layout change in this workspace"),
    ("Ctrl Shift N", "New window"),
    ("Alt Shift M", "Multi: type into every pane; click a MULTI tag to skip one"),
    ("Alt ;", "Pane command line: queue behind the running command (or just type while it runs); ↑ for history, → takes the grey suggestion"),
    ("Ctrl R", "Restart the running command, or run the last again (Ctrl Shift R: kill it first)"),
    ("Alt P", "Scroll mode: j k to move, / to find, n N, v to select, y to copy, q to leave"),
    ("Alt Shift O", "Move pane to a new window, and back"),
    ("Alt Shift R", "Move pane to the roamer, and back"),
    ("Ctrl Shift ↑ ↓", "Previous / next prompt"),
    ("Ctrl Shift E", "Edit the command in a larger editor"),
    ("Ctrl Shift I", "Tools: Find, History, Background, Timers, Notes, Clipboard"),
    ("Alt `", "Roamer"),
    ("Alt Shift `", "Roamer: next side"),
    ("Ctrl Shift C", "Copy"),
    ("Ctrl Shift V", "Paste"),
    ("Ctrl Shift H", "Clipboard history: everything copied, to copy again, join or save"),
    ("Shift PageUp", "Scroll up a page"),
    ("Alt Shift K  J", "Scroll this pane a line up / down (U D: half a pane; G: to the bottom)"),
    ("Ctrl =  -  0", "Zoom in, out, reset"),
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
        Key::StatusLine => "status-line",
        Key::WsTheme => "theme",
        Key::Ligatures => "ligatures",
        Key::CommandBars => "command-bars",
        Key::PromptChips => "prompt-chips",
        Key::Web => "web",
        Key::Restore => "restore",
        Key::Login => "",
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
        Key::Debug | Key::ProjTheme | Key::ProjTint => "",
    }
}

impl App {
    pub(super) fn open_settings(&mut self) {
        self.palette = None;
        self.menu = None;
        // The machines as config.toml has them now, edited by hand or not.
        let read = persist::load_config();
        self.config.machine = read.machine;
        self.config.downloads = read.downloads;
        self.settings = Some(Settings { scroll: 0, hover: None, hits: Vec::new(), content_h: 0, view_h: 1, tops: Vec::new(), section: 0, dropdown: None, accent_pop: None, renaming: None, closing: None, hex: crate::field::TextField::default(), drag: None, project: None, adding: None, mono: None, all: None, medit: None, madd: None, web_port: None, web_state: None, web_copied: false });
        self.full = true;
        self.redraw();
    }

    /// The project Settings › Projects shows: the one picked, else the first.
    fn shown_project(&self) -> Option<String> {
        self.settings.as_ref().and_then(|s| s.project.clone()).or_else(|| self.project_rows().first().map(|r| r.project.name.clone()))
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
                    s.project = Some(typed);
                }
            }
        }
        self.full = true;
        self.side_dirty = true;
        self.redraw();
    }

    /// Settings › Projects, at a project (a project's cog in its badge's list).
    pub(super) fn open_project_settings(&mut self, name: &str) {
        self.open_settings();
        if let Some(s) = &mut self.settings {
            s.section = PROJECTS;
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

    fn modified(&self, key: Key) -> bool {
        let c = &self.config;
        match key {
            Key::Theme => !c.theme.eq_ignore_ascii_case(&persist::default_theme()),
            Key::Accent => crate::theme::accent(&c.accent) != crate::theme::accent(&persist::default_accent()),
            Key::Family => !c.font_family.eq_ignore_ascii_case(font::TERMINAL_DEFAULT),
            Key::Size => self.font_size != persist::default_font_size(),
            Key::LineHeight => (c.line_height - persist::default_line_height()).abs() > 0.001,
            Key::Contrast => (c.min_contrast - persist::default_min_contrast()).abs() > 0.001,
            Key::UiFamily => !c.ui_font_family.eq_ignore_ascii_case(font::INTERFACE_DEFAULT),
            Key::UiSize => c.ui_font_size != persist::default_ui_font_size(),
            Key::WebSize => c.web_font_size.is_some_and(|s| s != c.font_size),
            Key::Captions => !c.captions,
            Key::StatusLine => c.status_line,
            Key::WsTheme => false,
            Key::Ligatures => !c.ligatures,
            Key::CommandBars => c.command_bars,
            Key::PromptChips => !c.prompt_chips,
            Key::Web => !c.web,
            Key::Restore => c.restore != persist::default_restore(),
            Key::Login => false,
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
            Key::Debug | Key::ProjTheme | Key::ProjTint => false,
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
            Key::Login => {}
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
            Key::StatusLine => {
                self.config.status_line = false;
                self.relayout();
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
            Key::Debug => return,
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
        let mut field = crate::field::TextField::new(&name);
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
                ws.name = name;
                self.unsaved = true;
                self.set_title();
            }
        }
        self.full = true;
        self.redraw();
    }

    pub(super) fn settings_do(&mut self, hit: Hit) {
        match hit {
            Hit::Section(i) => {
                if let Some(s) = &mut self.settings {
                    s.section = i;
                    s.medit = None;
                    s.madd = None;
                    s.web_port = None;
                    s.web_copied = false;
                    s.scroll = 0;
                    s.dropdown = None;
                }
            }
            Hit::Project(i) => {
                let name = self.project_rows().get(i).map(|r| r.project.name.clone());
                if let Some(s) = &mut self.settings {
                    s.project = name;
                }
            }
            Hit::SetBack(sid) => self.set_back(sid),
            h @ (Hit::WebPort | Hit::WebOpen | Hit::WebCopy) => self.web_hit(h),
            h @ (Hit::MachineEdit(_) | Hit::MachineTest(_) | Hit::MachineFix(_) | Hit::MachineReconnect(_) | Hit::MachineConfig | Hit::MachineAddField | Hit::MachineSuggest(_) | Hit::MachineAdd | Hit::EditField(_) | Hit::EditStart(_) | Hit::EditRemove | Hit::EditConfig | Hit::EditCancel | Hit::EditSave) => self.machine_hit(h),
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
                let anchor = self.settings.as_ref().and_then(|s| s.hits.iter().find(|(_, h)| *h == hit).map(|(r, _)| *r)).unwrap_or_default();
                let current = self.shown_project().and_then(|n| super::projects::look_of(&n).theme);
                let mut items = vec!["As the workspace".to_string()];
                themes::load();
                items.extend(themes::all().iter().map(|(_, t, _)| t.name.to_string()));
                let selected = current.and_then(|c| items.iter().position(|n| *n == c)).unwrap_or(0);
                if let Some(s) = &mut self.settings {
                    s.dropdown = Some(Dropdown { key: Key::ProjTheme, ws: 0, items, filter: crate::field::TextField::default(), selected, first: selected.saturating_sub(4), anchor });
                }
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
                if let Some(s) = &mut self.settings {
                    s.adding = Some((hit == Hit::FolderAdd, crate::field::TextField::default()));
                }
            }
            Hit::Theme(i) => self.set_theme(i),
            Hit::MoreThemes => {
                self.settings = None;
                self.open_theme_step(None);
            }
            Hit::Accent(i) => {
                let (name, color) = ACCENTS[i];
                self.accent = color;
                self.config.accent = name.to_string();
                persist::set_config_value("accent", &format!("{name:?}"));
            }
            Hit::Toggle(Key::Login) => {
                if let Err(e) = crate::login::set(!crate::login::on()) {
                    self.toast("Open at login", &e.to_string(), None, None);
                }
                self.full = true;
                self.redraw();
            }
            Hit::Toggle(Key::Restore) => {
                self.config.restore = if self.config.restore == "always" { "ask" } else { "always" }.into();
                persist::set_config_value("restore", &format!("{:?}", self.config.restore));
                self.full = true;
                self.redraw();
            }
            // The switch every jot here looks for, not a setting.
            Hit::Toggle(Key::Debug) => {
                let on = !crate::debug();
                if let Err(e) = crate::debuglog::set(on) {
                    self.toast("Debug log", &e.to_string(), None, None);
                }
                self.full = true;
                self.redraw();
            }
            Hit::Toggle(key) => {
                let on = match key {
                    Key::Captions => {
                        self.config.captions = !self.config.captions;
                        self.config.captions
                    }
                    Key::Bold => {
                        self.config.bold_text = !self.config.bold_text;
                        self.config.bold_text
                    }
                    Key::WsColors => {
                        self.config.workspace_colors = !self.config.workspace_colors;
                        self.config.workspace_colors
                    }
                    Key::CommandBars => {
                        self.config.command_bars = !self.config.command_bars;
                        self.config.command_bars
                    }
                    Key::PromptChips => {
                        self.config.prompt_chips = !self.config.prompt_chips;
                        if !self.config.prompt_chips {
                            self.prompt_chips_off();
                        }
                        self.config.prompt_chips
                    }
                    Key::Web => {
                        self.config.web = !self.config.web;
                        self.web_moved();
                        self.config.web
                    }
                    Key::Ligatures => {
                        self.config.ligatures = !self.config.ligatures;
                        self.config.ligatures
                    }
                    Key::QuakeAllWorkspaces => {
                        self.config.quake_all_workspaces = !self.config.quake_all_workspaces;
                        self.config.quake_all_workspaces
                    }
                    Key::QuakeHideOnBlur => {
                        self.config.quake_hide_on_blur = !self.config.quake_hide_on_blur;
                        self.config.quake_hide_on_blur
                    }
                    _ => {
                        self.config.status_line = !self.config.status_line;
                        self.config.status_line
                    }
                };
                persist::set_config_value(config_key(key), if on { "true" } else { "false" });
                if key == Key::WsColors {
                    self.retint();
                }
                if key == Key::CommandBars || key == Key::PromptChips {
                    self.refresh_panes();
                }
                if key == Key::Ligatures || key == Key::Bold {
                    self.reload_fonts();
                }
                if matches!(key, Key::QuakeAllWorkspaces | Key::QuakeHideOnBlur) {
                    self.quake_apply_settings();
                }
                self.relayout();
            }
            Hit::Step(Key::Size, by) => {
                self.set_font_size(self.font_size + by as f32);
                self.config.font_size = self.font_size;
                persist::set_config_value("font-size", &format!("{}", self.font_size));
            }
            Hit::Step(Key::WebSize, by) => {
                let size = (self.config.web_font_size.unwrap_or(self.config.font_size) + by as f32).clamp(6.0, 48.0);
                self.web_text_size(size);
                // This one a tab: at once. Another takes it as it is reloaded.
                if cfg!(target_arch = "wasm32") {
                    self.set_font_size(size);
                }
            }
            Hit::Step(Key::Contrast, by) => {
                let v = ((self.config.min_contrast * 2.0).round() + by as f32) / 2.0;
                self.config.min_contrast = v.clamp(1.0, 21.0);
                persist::set_config_value("min-contrast", &format!("{:.1}", self.config.min_contrast));
                self.refresh_panes();
            }
            Hit::Step(Key::LineHeight, by) => {
                let v = ((self.config.line_height * 20.0).round() + by as f32) / 20.0;
                self.config.line_height = v.clamp(0.8, 2.0);
                persist::set_config_value("line-height", &format!("{:.2}", self.config.line_height));
                self.reload_fonts();
            }
            // The quake window's size, by fives of a percent.
            // A project's tint, by tens of a percent, to 60; none at 0.
            Hit::Step(Key::ProjTint, by) => {
                if let Some(name) = self.shown_project() {
                    super::projects::change(|b| {
                        let l = b.looks.entry(name).or_default();
                        let v = (l.tint.unwrap_or(0) as i32 + by * 10).clamp(0, 60) as u8;
                        l.tint = (v > 0).then_some(v);
                    });
                }
            }
            Hit::Step(key @ (Key::QuakeHeight | Key::QuakeWidth), by) => {
                let v = if key == Key::QuakeHeight { &mut self.config.quake_height } else { &mut self.config.quake_width };
                *v = ((*v as i32 + by * 5).clamp(10, 100)) as u32;
                let v = *v;
                persist::set_config_value(config_key(key), &v.to_string());
                if key == Key::QuakeWidth {
                    self.quake_sides_unset();
                }
                self.quake_apply_settings();
            }
            // Its choices, the arrows going round them.
            Hit::Step(key @ (Key::QuakePosition | Key::QuakeAlign | Key::QuakeMonitor | Key::EditorColors | Key::ColorMarks), by) => {
                let (choices, now): (&[&str], &mut String) = match key {
                    Key::EditorColors => (super::editor::syntax::SCHEMES, &mut self.config.editor_colors),
                    Key::ColorMarks => (COLOR_MARKS, &mut self.config.color_marks),
                    Key::QuakePosition => (QUAKE_POSITIONS, &mut self.config.quake_position),
                    Key::QuakeAlign => (QUAKE_ALIGNS, &mut self.config.quake_align),
                    _ => (QUAKE_MONITORS, &mut self.config.quake_monitor),
                };
                let i = choices.iter().position(|c| c.eq_ignore_ascii_case(now)).unwrap_or(0) as i32;
                let next = choices[(i + by).rem_euclid(choices.len() as i32) as usize];
                *now = next.to_string();
                persist::set_config_value(config_key(key), &format!("{next:?}"));
                if key == Key::QuakeAlign {
                    self.quake_sides_unset();
                }
                if key == Key::ColorMarks {
                    self.refresh_panes();
                } else if key != Key::EditorColors {
                    self.quake_apply_settings();
                }
            }
            Hit::Step(_, by) => {
                self.config.ui_font_size = (self.config.ui_font_size + by as f32).clamp(8.0, 32.0);
                persist::set_config_value("ui-font-size", &format!("{}", self.config.ui_font_size));
                self.reload_fonts();
            }
            Hit::Open(key) => {
                let anchor = self.settings.as_ref().and_then(|s| s.hits.iter().find(|(_, h)| *h == hit).map(|(r, _)| *r)).unwrap_or_default();
                let current = if key == Key::Family { self.config.font_family.clone() } else { self.config.ui_font_family.clone() };
                if let Some(s) = &mut self.settings {
                    let items = if key == Key::Family { s.mono.get_or_insert_with(|| font::families(true)).clone() } else { s.all.get_or_insert_with(|| font::families(false)).clone() };
                    let selected = items.iter().position(|n| n.eq_ignore_ascii_case(&current)).unwrap_or(0);
                    s.dropdown = Some(Dropdown { key, ws: 0, items, filter: crate::field::TextField::default(), selected, first: selected.saturating_sub(4), anchor });
                }
            }
            Hit::Item(i) => {
                let picked = self.settings.as_mut().and_then(|s| s.dropdown.take()).and_then(|d| d.items.get(i).cloned().map(|n| (d.key, d.ws, i, n)));
                match picked {
                    // The first of a workspace's themes is the settings' own.
                    Some((Key::WsTheme, wi, i, name)) => {
                        themes::keep(&name);
                        if let Some(ws) = self.workspaces.get_mut(wi) {
                            ws.theme = (i > 0).then_some(name);
                        }
                        self.unsaved = true;
                        self.full = true;
                    }
                    // A project's theme; the first is its workspace's.
                    Some((Key::ProjTheme, _, i, theme)) => {
                        themes::keep(&theme);
                        if let Some(name) = self.shown_project() {
                            super::projects::change(|b| b.looks.entry(name).or_default().theme = (i > 0).then_some(theme));
                        }
                        self.full = true;
                    }
                    Some((key, _, _, name)) => self.set_family(key, name),
                    None => {}
                }
            }
            Hit::Reset(key) => self.reset(key),
            Hit::Close => return self.close_settings(),
            Hit::WsAccentOpen(wi) => {
                let typed = self.workspaces.get(wi).and_then(|w| w.accent.clone()).filter(|a| a.starts_with('#')).map(|a| a[1..].to_string()).unwrap_or_default();
                let anchor = self.settings.as_ref().and_then(|s| s.hits.iter().find(|(_, h)| *h == hit).map(|(r, _)| *r)).unwrap_or_default();
                if let Some(s) = &mut self.settings {
                    s.accent_pop = if s.accent_pop.is_some_and(|(w, _)| w == wi) { None } else { Some((wi, anchor)) };
                    s.hex = crate::field::TextField::new(&typed);
                    s.hex.anchor = Some(0);
                }
            }
            Hit::WsAccent(wi, i) => {
                if let Some(s) = &mut self.settings {
                    s.accent_pop = None;
                }
                if let Some(ws) = self.workspaces.get_mut(wi) {
                    ws.accent = ACCENTS.get(i).map(|(n, _)| n.to_string());
                }
                self.unsaved = true;
            }
            Hit::WsName(wi) => {
                if self.settings.as_ref().is_some_and(|s| s.renaming.as_ref().is_some_and(|(r, _)| *r == wi)) {
                    return;
                }
                self.start_rename(wi);
            }
            Hit::WsGo(wi) => self.go_to(wi),
            Hit::WsKeep => {}
            // The first click asks; the second, in settings_click, closes.
            Hit::WsClose(wi) => {
                if let Some(s) = &mut self.settings {
                    s.closing = Some(wi);
                }
            }
            Hit::WsNew => {
                self.new_workspace();
                self.start_rename(self.workspaces.len() - 1);
            }
            Hit::WsTheme(wi) => {
                let anchor = self.settings.as_ref().and_then(|s| s.hits.iter().find(|(_, h)| *h == hit).map(|(r, _)| *r)).unwrap_or_default();
                let current = self.workspaces.get(wi).and_then(|w| w.theme.clone());
                let mut items = vec!["Default theme".to_string()];
                themes::load();
                items.extend(themes::all().iter().map(|(_, t, _)| t.name.to_string()));
                let selected = current.and_then(|c| items.iter().position(|n| *n == c)).unwrap_or(0);
                if let Some(s) = &mut self.settings {
                    s.dropdown = Some(Dropdown { key: Key::WsTheme, ws: wi, items, filter: crate::field::TextField::default(), selected, first: selected.saturating_sub(4), anchor });
                }
            }
            Hit::Thumb | Hit::Track => {}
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

    pub(super) fn settings_key(&mut self, event: &winit::event::KeyEvent) {
        let PhysicalKey::Code(code) = event.physical_key else { return };
        // A machine's field, or the Add field, has them (machines.rs).
        if self.machine_key(code, event.text.as_deref()) {
            return;
        }
        if self.web_key(code, event.text.as_deref()) {
            return;
        }
        let page = self.settings.as_ref().map_or(400, |s| s.view_h * 9 / 10);
        let step = self.px(48.0);
        // A project's folder, or a new project's name, being typed.
        if self.settings.as_ref().is_some_and(|s| s.adding.is_some()) {
            match code {
                KeyCode::Enter | KeyCode::NumpadEnter => return self.finish_adding(true),
                KeyCode::Escape => return self.finish_adding(false),
                _ => {}
            }
            let pasted = if self.mods.control_key() && code == KeyCode::KeyV { self.clip_get(false) } else { None };
            let mods = self.mods;
            if let Some((_, field)) = self.settings.as_mut().and_then(|s| s.adding.as_mut()) {
                field.key(code, mods, event.text.as_deref(), &mut || pasted.clone(), &mut |_| {});
            }
            self.full = true;
            return self.redraw();
        }
        // With a name being typed, the keys are its.
        if self.settings.as_ref().is_some_and(|s| s.renaming.is_some()) {
            match code {
                KeyCode::Enter | KeyCode::NumpadEnter => return self.finish_rename(true),
                KeyCode::Escape => return self.finish_rename(false),
                _ => {}
            }
            let pasted = if self.mods.control_key() && code == KeyCode::KeyV { self.clip_get(false) } else { None };
            let copied: std::cell::RefCell<Option<String>> = std::cell::RefCell::new(None);
            let mods = self.mods;
            if let Some((_, field)) = self.settings.as_mut().and_then(|s| s.renaming.as_mut()) {
                let copied = &copied;
                field.key(code, mods, event.text.as_deref(), &mut || pasted.clone(), &mut |t| *copied.borrow_mut() = Some(t));
            }
            if let Some(s) = copied.into_inner() {
                self.clip_set(s, false);
            }
            self.full = true;
            return self.redraw();
        }
        // With a workspace's colors open, the keys go to the hex box.
        if let Some((wi, _)) = self.settings.as_ref().and_then(|s| s.accent_pop) {
            match code {
                KeyCode::Escape => {
                    if let Some(s) = &mut self.settings {
                        s.accent_pop = None;
                    }
                }
                KeyCode::Enter | KeyCode::NumpadEnter => {
                    let typed = self.settings.as_ref().map(|s| s.hex.string()).unwrap_or_default();
                    if let Some(color) = hex_color(&typed) {
                        if let Some(ws) = self.workspaces.get_mut(wi) {
                            ws.accent = Some(format!("#{color:06x}"));
                        }
                        if let Some(s) = &mut self.settings {
                            s.accent_pop = None;
                        }
                        self.unsaved = true;
                    }
                }
                _ => {
                    let pasted = if self.mods.control_key() && code == KeyCode::KeyV { self.clip_get(false) } else { None };
                    let mods = self.mods;
                    if let Some(s) = &mut self.settings {
                        s.hex.key(code, mods, event.text.as_deref(), &mut || pasted.clone(), &mut |_| {});
                    }
                }
            }
            self.full = true;
            return self.redraw();
        }
        // With a font list open, the keys are its.
        let list_open = self.settings.as_ref().is_some_and(|s| s.dropdown.is_some());
        if list_open {
            let mut pick = None;
            let pasted = if self.mods.control_key() && code == KeyCode::KeyV { self.clip_get(false) } else { None };
            let copied: std::cell::RefCell<Option<String>> = std::cell::RefCell::new(None);
            if let Some(s) = &mut self.settings {
                let Some(d) = &mut s.dropdown else { return };
                let n = d.shown().len();
                match code {
                    KeyCode::Escape => s.dropdown = None,
                    KeyCode::Enter | KeyCode::NumpadEnter => pick = d.shown().get(d.selected).map(|(i, _)| *i),
                    KeyCode::ArrowUp => d.selected = d.selected.saturating_sub(1),
                    KeyCode::ArrowDown => d.selected = (d.selected + 1).min(n.saturating_sub(1)),
                    KeyCode::PageUp => d.selected = d.selected.saturating_sub(10),
                    KeyCode::PageDown => d.selected = (d.selected + 10).min(n.saturating_sub(1)),
                    _ => {
                        let mods = self.mods;
                        let copied = &copied;
                        let out = d.filter.key(code, mods, event.text.as_deref(), &mut || pasted.clone(), &mut |t| *copied.borrow_mut() = Some(t));
                        if out == crate::field::Outcome::Changed {
                            d.selected = 0;
                        }
                    }
                }
            }
            if let Some(s) = copied.into_inner() {
                self.clip_set(s, false);
            }
            if let Some(i) = pick {
                return self.settings_do(Hit::Item(i));
            }
            self.full = true;
            return self.redraw();
        }
        match code {
            KeyCode::Escape if self.settings.as_ref().is_some_and(|s| s.accent_pop.is_some()) => {
                if let Some(s) = &mut self.settings {
                    s.accent_pop = None;
                }
                self.full = true;
                self.redraw();
            }
            KeyCode::Escape => self.close_settings(),
            KeyCode::ArrowUp => self.scroll_by(-step),
            KeyCode::ArrowDown => self.scroll_by(step),
            KeyCode::PageUp => self.scroll_by(-page),
            KeyCode::PageDown | KeyCode::Space => self.scroll_by(page),
            KeyCode::Home => self.scroll_by(-1_000_000),
            KeyCode::End => self.scroll_by(1_000_000),
            KeyCode::Tab => {
                let Some(s) = &self.settings else { return };
                let now = s.section;
                let n = SECTIONS.len();
                let next = if self.mods.shift_key() { (now + n - 1) % n } else { (now + 1) % n };
                self.settings_do(Hit::Section(next));
            }
            _ => {}
        }
    }

    fn settings_rect(&self) -> Rect {
        let (w, h) = (self.canvas.width, self.canvas.height);
        let width = self.px(940.0).min(w - 2 * self.px(24.0));
        let height = self.px(660.0).min(h - 2 * self.px(24.0));
        Rect { x: (w - width) / 2, y: (h - height) / 2, w: width, h: height }
    }

    fn settings_hit(&self, x: i32, y: i32) -> Option<Hit> {
        self.settings.as_ref()?.hits.iter().rev().find(|(r, _)| r.contains(x, y)).map(|(_, h)| *h)
    }

    /// A click while the settings are open: theirs, wherever it is. A
    /// click outside them closes them; outside a font list, the list.
    pub(super) fn settings_click(&mut self, event_loop: &ActiveEventLoop) -> bool {
        if self.settings.is_none() {
            return false;
        }
        let (x, y) = self.pointer;
        let hit = self.settings_hit(x, y);
        // A click off the name being typed keeps what was typed.
        if self.settings.as_ref().is_some_and(|s| s.renaming.as_ref().is_some_and(|(r, _)| hit != Some(Hit::WsName(*r)))) {
            self.finish_rename(true);
        }
        if hit != Some(Hit::WebPort) {
            self.web_port_typed(true);
        }
        // A second click on a workspace's Close closes it; any other click
        // forgets the first.
        if let Some(wi) = self.settings.as_mut().and_then(|s| s.closing.take()) {
            if hit == Some(Hit::WsClose(wi)) {
                let mut ids = Vec::new();
                if let Some(ws) = self.workspaces.get(wi) {
                    ws.root.panes(&mut ids);
                }
                for id in ids {
                    self.close(id, event_loop);
                }
                self.full = true;
                self.redraw();
                return true;
            }
            self.full = true;
            self.redraw();
        }
        let list_open = self.settings.as_ref().is_some_and(|s| s.dropdown.is_some());
        // With the colors open, a click picks one, or closes them.
        if self.settings.as_ref().is_some_and(|s| s.accent_pop.is_some()) {
            match hit {
                Some(h @ Hit::WsAccent(..)) => self.settings_do(h),
                Some(Hit::Track) => {}
                _ => {
                    if let Some(s) = &mut self.settings {
                        s.accent_pop = None;
                    }
                    self.full = true;
                    self.redraw();
                }
            }
            return true;
        }
        match hit {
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
            Some(Hit::Track) => {
                let page = self.settings.as_ref().map_or(0, |s| s.view_h * 9 / 10);
                let thumb_y = self.settings.as_ref().and_then(|s| s.hits.iter().find(|(_, h)| *h == Hit::Thumb).map(|(r, _)| r.y)).unwrap_or(0);
                self.scroll_by(if y < thumb_y { -page } else { page });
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
        let hit = self.settings_hit(x, y);
        if let Some(s) = &mut self.settings {
            if s.hover != hit {
                s.hover = hit;
                self.redraw();
            }
        }
        if let Some(w) = &self.window {
            w.set_cursor(CursorIcon::Default);
        }
        true
    }

    pub(super) fn settings_scroll(&mut self, lines: isize) -> bool {
        if self.settings.is_none() {
            return false;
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

    pub(super) fn draw_settings(&mut self) {
        let c = self.theme.chrome();
        // What it covers kept (see floats_off): its panel, or the whole
        // window while a list or a color picker hangs off it, which can go
        // past the panel.
        let pops = self.settings.as_ref().is_some_and(|s| s.accent_pop.is_some() || s.dropdown.is_some());
        let area = if pops {
            Rect { x: 0, y: 0, w: self.canvas.width, h: self.canvas.height }
        } else {
            let (r, m) = (self.settings_rect(), self.px(32.0));
            Rect { x: r.x - m, y: r.y - m, w: r.w + 2 * m, h: r.h + 2 * m }
        };
        if self.settings.is_some() {
            self.float_save(area);
        }
        let Some(mut st) = self.settings.take() else { return };
        let scale = self.scale;
        let px = |v: f32| (v * scale).round() as i32;
        let r = self.settings_rect();
        let accent = self.accent;
        let accent_text = mix(accent, 0xFFFFFF, 110);
        let mut hits: Vec<(Rect, Hit)> = Vec::new();
        let hover = st.hover;
        let (renaming, closing) = (st.renaming.clone(), st.closing);
        let adding = st.adding.clone();
        let modified: Vec<Key> = ALL_KEYS.into_iter().filter(|k| self.modified(*k)).collect();
        let current_theme = themes::all().iter().find(|(_, t, _)| std::ptr::eq(*t, self.theme)).map(|t| t.0);
        let current_accent = ACCENTS.iter().position(|(_, c)| *c == self.accent);
        let (family, size, ui_family, ui_size, line_height) = (self.config.font_family.clone(), self.font_size, self.config.ui_font_family.clone(), self.config.ui_font_size, self.config.line_height);
        let (captions, status_line) = (self.config.captions, self.config.status_line);
        let ws_rows: Vec<(String, Option<String>, Option<String>, bool)> = self.workspaces.iter().enumerate().map(|(i, w)| (w.name.clone(), w.accent.clone(), w.theme.clone(), i == self.current)).collect();
        let (ws_given, ws_colors) = (self.ws_accents(), self.config.workspace_colors);
        let min_contrast = self.config.min_contrast;
        let editor_scheme = super::editor::syntax::scheme(&self.config.editor_colors, self.cur_theme);
        let color_marks = self.config.color_marks.clone();
        let ligatures = self.config.ligatures;
        let bold_text = self.config.bold_text;
        let command_bars = self.config.command_bars;
        let prompt_chips = self.config.prompt_chips;
        let web_size = self.config.web_font_size.unwrap_or(self.config.font_size);
        let startup = if st.section == STARTUP { (crate::login::on(), self.config.restore == "always") } else { (false, false) };
        let web = (self.config.web, self.config.web_port, if st.section == BROWSER { crate::webstate::read() } else { None });
        st.web_state = web.2.clone();
        let q = &self.config;
        let quake = (q.quake_height, q.quake_width, capitalize(&q.quake_position), capitalize(&q.quake_align), capitalize(&q.quake_monitor), q.quake_all_workspaces, q.quake_hide_on_blur);
        let version = crate::version();
        let project_rows = if st.section == PROJECTS { self.project_rows() } else { Vec::new() };
        let machine_rows = if st.section == MACHINES { self.machine_rows() } else { Vec::new() };
        let tests: HashMap<String, Vec<super::machines::Step>> = if st.section == MACHINES { self.machine_tests.lock().map(|t| t.clone()).unwrap_or_default() } else { HashMap::new() };
        let ssh_free: Vec<String> = if st.section == MACHINES { super::machines::ssh_hosts().into_iter().filter(|h| !self.config.machine.iter().any(|s| s.host == *h)).take(6).collect() } else { Vec::new() };
        let dark = self.cur_theme.dark;
        let canvas_h = self.canvas.height;
        let canvas = &mut self.canvas;
        let fonts = &mut self.fonts;
        let (uh, sh_, hh) = (fonts.ui.height, fonts.small.height, fonts.heading.height);

        canvas.panel(r, px(12.0), c.panel, c.edge);

        // Down the left: the sections, the one in view picked out.
        let side_w = px(210.0).min(r.w / 3);
        let side = Rect { x: r.x + 1, y: r.y + 1, w: side_w, h: r.h - 2 };
        canvas.round_fill(side, px(11.0), c.side, 255);
        canvas.fill(Rect { x: side.x + side.w - px(12.0), y: side.y, w: px(12.0), h: side.h }, c.side);
        canvas.fill(Rect { x: side.x + side.w, y: side.y, w: 1, h: side.h }, c.edge);
        let pad = px(20.0);
        canvas.text(&mut fonts.heading, "Settings", (side.x + pad) as f32, side.y + pad, c.text, side);
        let in_view = st.section;
        let section = st.section;
        let nav_h = uh + px(16.0);
        let mut ny = side.y + pad + hh + pad;
        for (i, name) in SECTIONS.iter().enumerate() {
            let row = Rect { x: side.x + px(10.0), y: ny, w: side.w - px(20.0), h: nav_h };
            // As the sidebar picks out its rows: a neutral step lighter, never
            // the accent; a fainter one under the pointer.
            if i == in_view {
                canvas.round_fill(row, px(6.0), mix(c.side, c.text, 11), 255);
            } else if hover == Some(Hit::Section(i)) {
                canvas.round_fill(row, px(6.0), mix(c.side, c.text, 5), 255);
            }
            let fg = if i == in_view { c.text } else { c.dim };
            canvas.text(&mut fonts.ui, name, (row.x + px(12.0)) as f32, row.y + (nav_h - uh) / 2, fg, row);
            hits.push((row, Hit::Section(i)));
            ny += nav_h + px(2.0);
        }

        // At the top right: close.
        let cs = px(30.0);
        let close = Rect { x: r.x + r.w - cs - px(12.0), y: r.y + px(12.0), w: cs, h: cs };
        if hover == Some(Hit::Close) {
            canvas.round_fill(close, cs / 2, c.hover, 255);
        }
        let stroke = if hover == Some(Hit::Close) { c.text } else { c.dim };
        solar(canvas, icons::CLOSE, close.x + cs / 2, close.y + cs / 2, px(18.0), stroke);

        // On the right, the page, scrolled, kept inside its area.
        let view = Rect { x: side.x + side.w + 1, y: r.y + px(8.0), w: r.x + r.w - (side.x + side.w + 1) - px(18.0), h: r.h - px(16.0) };
        let body = Rect { x: view.x + px(32.0), y: view.y, w: view.w - px(64.0) - cs, h: view.h };
        let right = body.x + body.w;
        canvas.clip = Some(view);
        let mut y = view.y + px(16.0) - st.scroll;
        let mut tops = Vec::new();
        let row_pad = px(14.0);
        let mut page: Vec<(Rect, Hit)> = Vec::new();
        let field_h = uh + px(14.0);
        let row_h = uh + px(4.0) + sh_ + 2 * row_pad;
        let rule = mix(c.panel, c.edge, 160);
        let scroll = st.scroll;

        // A heading for each section.
        let heading = |canvas: &mut Canvas, fonts: &mut font::Fonts, y: &mut i32, tops: &mut Vec<i32>, name: &str| {
            tops.push(*y + scroll - view.y - px(16.0));
            canvas.text(&mut fonts.heading, name, body.x as f32, *y + px(8.0), c.text, view);
            *y += hh + px(20.0);
        };
        // A setting's name and what it does, with Reset after the name when
        // it has been changed. Returns the middle of the row, for its control.
        let title = |canvas: &mut Canvas, fonts: &mut font::Fonts, page: &mut Vec<(Rect, Hit)>, y: i32, name: &str, what: &str, key: Key| {
            let end = canvas.text(&mut fonts.ui, name, body.x as f32, y + row_pad, c.text, view);
            if modified.contains(&key) {
                let rx = end + px(10.0);
                let rw = fonts.small.width("Reset");
                let color = if hover == Some(Hit::Reset(key)) { c.text } else { accent_text };
                canvas.text(&mut fonts.small, "Reset", rx as f32, y + row_pad + (uh - sh_) / 2, color, view);
                page.push((Rect { x: rx - px(4.0), y: y + row_pad - px(2.0), w: rw + px(8.0), h: uh + px(4.0) }, Hit::Reset(key)));
            }
            canvas.text(&mut fonts.small, what, body.x as f32, y + row_pad + uh + px(4.0), c.dim, view);
            y + row_h / 2
        };
        let stepper = |canvas: &mut Canvas, fonts: &mut font::Fonts, page: &mut Vec<(Rect, Hit)>, mid: i32, key: Key, value: &str| {
            let b = field_h;
            let plus = Rect { x: right - b, y: mid - b / 2, w: b, h: b };
            let vw = px(52.0);
            let minus = Rect { x: plus.x - vw - b, y: plus.y, w: b, h: b };
            for (rect, by, glyph) in [(minus, -1, "−"), (plus, 1, "+")] {
                let hit = Hit::Step(key, by);
                canvas.round_fill(rect, px(7.0), if hover == Some(hit) { c.hover } else { c.field }, 255);
                canvas.ring(rect, px(7.0), 1, c.edge);
                let gw = fonts.ui.width(glyph);
                canvas.text(&mut fonts.ui, glyph, (rect.x + (b - gw) / 2) as f32, rect.y + (b - uh) / 2, c.text, rect);
                page.push((rect, hit));
            }
            let w = fonts.ui.width(value);
            canvas.text(&mut fonts.ui, value, (minus.x + b + (vw - w) / 2) as f32, mid - uh / 2, c.text, view);
        };
        let button = |canvas: &mut Canvas, fonts: &mut font::Fonts, page: &mut Vec<(Rect, Hit)>, r: Rect, label: &str, hit: Hit, filled: bool| {
            let lit = hover == Some(hit);
            if filled {
                canvas.round_fill(r, px(7.0), if lit { mix(accent, 0xFFFFFF, 30) } else { accent }, 255);
            } else {
                canvas.round_fill(r, px(7.0), if lit { c.hover } else { c.field }, 255);
                canvas.ring(r, px(7.0), 1, c.edge);
            }
            let tw = fonts.ui.width(label);
            canvas.text(&mut fonts.ui, label, (r.x + (r.w - tw) / 2) as f32, r.y + (r.h - uh) / 2, if filled { on(accent) } else { c.text }, r);
            page.push((r, hit));
        };
        let bw = |fonts: &mut font::Fonts, label: &str| fonts.ui.width(label) + px(28.0);

        // Each section is a page of its own.
        if section == 0 {
        // ---- Appearance ----
        heading(canvas, fonts, &mut y, &mut tops, "Appearance");
        let mid = title(canvas, fonts, &mut page, y, "Color theme", "Colors for the terminal and the window around it.", Key::Theme);
        let w = bw(fonts, "More themes…");
        button(canvas, fonts, &mut page, Rect { x: right - w, y: mid - field_h / 2, w, h: field_h }, "More themes…", Hit::MoreThemes, false);
        y += row_h - row_pad / 2;
        for dark in [true, false] {
            canvas.text(&mut fonts.small, if dark { "DARK" } else { "LIGHT" }, body.x as f32, y, c.faint, view);
            y += sh_ + px(10.0);
            let gap = px(12.0);
            let cols = ((body.w + gap) / (px(180.0) + gap)).max(2);
            let card_w = (body.w - gap * (cols - 1)) / cols;
            let card_h = px(78.0);
            let group: Vec<(usize, &crate::theme::Theme)> = themes::mine().into_iter().filter(|(_, t)| t.dark == dark).collect();
            for (k, (i, t)) in group.iter().enumerate() {
                let (col, rowi) = (k as i32 % cols, k as i32 / cols);
                let card = Rect { x: body.x + col * (card_w + gap), y: y + rowi * (card_h + gap), w: card_w, h: card_h };
                canvas.round_fill(card, px(8.0), t.bg, 255);
                // A few lines of code in the theme's colors.
                let bar_h = px(5.0);
                let lines: [&[(u32, f32)]; 3] = [&[(t.ansi[4], 26.0), (t.fg, 46.0)], &[(t.ansi[2], 18.0), (t.ansi[3], 34.0), (t.fg, 14.0)], &[(t.ansi[5], 14.0), (t.fg, 40.0), (t.ansi[1], 16.0)]];
                for (li, segs) in lines.iter().enumerate() {
                    let mut bx = card.x + px(12.0);
                    let by = card.y + px(12.0) + li as i32 * px(11.0);
                    for (c, w) in segs.iter() {
                        let w = px(*w);
                        canvas.round_fill(Rect { x: bx, y: by, w, h: bar_h }, bar_h / 2, *c, 255);
                        bx += w + px(5.0);
                    }
                }
                canvas.text(&mut fonts.small, t.name, (card.x + px(12.0)) as f32, card.y + card_h - sh_ - px(10.0), t.fg, card);
                if Some(*i) == current_theme {
                    canvas.ring(Rect { x: card.x - px(3.0), y: card.y - px(3.0), w: card.w + px(6.0), h: card.h + px(6.0) }, px(10.0), px(2.0), accent);
                } else if hover == Some(Hit::Theme(*i)) {
                    canvas.ring(card, px(8.0), 1, mix(t.bg, t.fg, 110));
                } else {
                    canvas.ring(card, px(8.0), 1, mix(c.panel, c.edge, 200));
                }
                page.push((card, Hit::Theme(*i)));
            }
            let rows = (group.len() as i32 + cols - 1) / cols;
            y += rows * (card_h + gap) + px(12.0);
        }
        canvas.fill(Rect { x: body.x, y, w: body.w, h: 1 }, rule);

        title(canvas, fonts, &mut page, y, "Accent", "Highlight color for the focused pane, menus and switches.", Key::Accent);
        y += row_h - row_pad / 2;
        {
            let d = px(24.0);
            let gap = px(10.0);
            let per_row = ((body.w + gap) / (d + gap)).max(1);
            for (i, (_, color)) in ACCENTS.iter().enumerate() {
                let (col, rowi) = (i as i32 % per_row, i as i32 / per_row);
                let dot = Rect { x: body.x + px(4.0) + col * (d + gap), y: y + rowi * (d + gap), w: d, h: d };
                canvas.round_fill(dot, d / 2, *color, 255);
                if Some(i) == current_accent {
                    canvas.ring(Rect { x: dot.x - px(4.0), y: dot.y - px(4.0), w: d + px(8.0), h: d + px(8.0) }, d, px(2.0), c.text);
                } else if hover == Some(Hit::Accent(i)) {
                    canvas.ring(Rect { x: dot.x - px(3.0), y: dot.y - px(3.0), w: d + px(6.0), h: d + px(6.0) }, d, 1, c.dim);
                }
                page.push((dot, Hit::Accent(i)));
            }
            let rows = (ACCENTS.len() as i32 + per_row - 1) / per_row;
            y += rows * (d + gap) + px(14.0);
        }
        canvas.fill(Rect { x: body.x, y, w: body.w, h: 1 }, rule);

        {
            let mid = title(canvas, fonts, &mut page, y, "Minimum contrast", "Adjusts text that is hard to read on its background. VS Code uses 4.5; 1 turns it off.", Key::Contrast);
            stepper(canvas, fonts, &mut page, mid, Key::Contrast, &format!("{min_contrast:.1}"));
            y += row_h;
            canvas.fill(Rect { x: body.x, y, w: body.w, h: 1 }, rule);
        }
        {
            // The long-command editor's colors, with a command in them.
            let mid = title(canvas, fonts, &mut page, y, "Edit command colors", "Syntax colors in the long-command editor (Ctrl Shift E).", Key::EditorColors);
            {
                // Its name before − and +, side by side: names are wider than a
                // stepper's number.
                let b = field_h;
                let plus = Rect { x: right - b, y: mid - b / 2, w: b, h: b };
                let minus = Rect { x: plus.x - b - px(6.0), ..plus };
                for (rect, by, glyph) in [(minus, -1, "−"), (plus, 1, "+")] {
                    let hit = Hit::Step(Key::EditorColors, by);
                    canvas.round_fill(rect, px(7.0), if hover == Some(hit) { c.hover } else { c.field }, 255);
                    canvas.ring(rect, px(7.0), 1, c.edge);
                    let gw = fonts.ui.width(glyph);
                    canvas.text(&mut fonts.ui, glyph, (rect.x + (b - gw) / 2) as f32, rect.y + (b - uh) / 2, c.text, rect);
                    page.push((rect, hit));
                }
                let nw = fonts.ui.width(editor_scheme.name);
                canvas.text(&mut fonts.ui, editor_scheme.name, (minus.x - px(12.0) - nw) as f32, mid - uh / 2, c.text, view);
            }
            y += row_h;
            let sample = "FOO=1 git log --oneline -n 5 | grep \"fix\" > ~/out.txt # recent";
            let lines = vec![sample.chars().collect::<Vec<char>>()];
            let (cw, ch) = (fonts.cell_w, fonts.cell_h);
            let pad = px(12.0);
            let strip = Rect { x: body.x, y: y - row_pad / 2, w: (sample.len() as i32 * cw + 2 * pad).min(body.w), h: ch + 2 * pad };
            canvas.round_fill(strip, px(8.0), editor_scheme.bg, 255);
            canvas.ring(strip, px(8.0), 1, c.edge);
            for tok in super::editor::syntax::tokens(&lines).into_iter().flatten() {
                for k in tok.start..tok.end {
                    let x = strip.x + pad + k as i32 * cw;
                    if lines[0][k] != ' ' && x + cw <= strip.x + strip.w - pad {
                        let g = fonts.glyph(lines[0][k], 0);
                        canvas.glyph(g, x, strip.y + pad, editor_scheme.color(tok.kind), strip);
                    }
                }
            }
            y = strip.y + strip.h + px(18.0);
            canvas.fill(Rect { x: body.x, y, w: body.w, h: 1 }, rule);
        }
        {
            // How colours written in a pane are shown: its name before − and +.
            let mid = title(canvas, fonts, &mut page, y, "Colors in output", "How #3E63DD, rgb() and hsl() in a pane show their color.", Key::ColorMarks);
            let b = field_h;
            let plus = Rect { x: right - b, y: mid - b / 2, w: b, h: b };
            let minus = Rect { x: plus.x - b - px(6.0), ..plus };
            for (rect, by, glyph) in [(minus, -1, "−"), (plus, 1, "+")] {
                let hit = Hit::Step(Key::ColorMarks, by);
                canvas.round_fill(rect, px(7.0), if hover == Some(hit) { c.hover } else { c.field }, 255);
                canvas.ring(rect, px(7.0), 1, c.edge);
                let gw = fonts.ui.width(glyph);
                canvas.text(&mut fonts.ui, glyph, (rect.x + (b - gw) / 2) as f32, rect.y + (b - uh) / 2, c.text, rect);
                page.push((rect, hit));
            }
            let name = COLOR_MARKS.iter().find(|m| m.eq_ignore_ascii_case(&color_marks)).copied().unwrap_or(COLOR_MARKS[0]);
            let nw = fonts.ui.width(name);
            canvas.text(&mut fonts.ui, name, (minus.x - px(12.0) - nw) as f32, mid - uh / 2, c.text, view);
            y += row_h;
            canvas.fill(Rect { x: body.x, y, w: body.w, h: 1 }, rule);
        }
        for (name, what, key, value) in [
            ("Pane captions", "Each pane's title along its bottom edge.", Key::Captions, captions),
            ("Status line", "Workspaces, host and clock along the bottom of the window.", Key::StatusLine, status_line),
            ("Command bars", "A green or red bar beside each command for success or failure, with the time slow ones took.", Key::CommandBars, command_bars),
            ("Chips at the prompt", "Paths and links on the line you type, as chips.", Key::PromptChips, prompt_chips),
        ] {
            let mid = title(canvas, fonts, &mut page, y, name, what, key);
            let (sw, sh) = (px(40.0), px(22.0));
            let pill = Rect { x: right - sw, y: mid - sh / 2, w: sw, h: sh };
            canvas.round_fill(pill, sh / 2, if value { accent } else { c.hover }, 255);
            let k = sh - px(6.0);
            let kx = if value { pill.x + sw - k - px(3.0) } else { pill.x + px(3.0) };
            canvas.round_fill(Rect { x: kx, y: pill.y + px(3.0), w: k, h: k }, k / 2, 0xFFFFFF, 255);
            page.push((Rect { x: pill.x - px(4.0), y: pill.y - px(4.0), w: sw + px(8.0), h: sh + px(8.0) }, Hit::Toggle(key)));
            y += row_h;
            canvas.fill(Rect { x: body.x, y, w: body.w, h: 1 }, rule);
        }
        y += px(32.0);

        }
        if section == STARTUP {
        // ---- Startup (login.rs) ----
        heading(canvas, fonts, &mut y, &mut tops, "Startup");
        for (key, on_, name, what) in [
            (Key::Login, startup.0, "Open jot at login", "Everything as it was: workspaces, folders, and Claude, agy and Codex resumed."),
            (Key::Restore, startup.1, "Restore the last session", "When jot starts afresh, as after a reboot. Off, it asks first."),
        ] {
            let mid = title(canvas, fonts, &mut page, y, name, what, key);
            let (sw, sh) = (px(40.0), px(22.0));
            let pill = Rect { x: right - sw, y: mid - sh / 2, w: sw, h: sh };
            canvas.round_fill(pill, sh / 2, if on_ { accent } else { c.hover }, 255);
            let k = sh - px(6.0);
            let kx = if on_ { pill.x + sw - k - px(3.0) } else { pill.x + px(3.0) };
            canvas.round_fill(Rect { x: kx, y: pill.y + px(3.0), w: k, h: k }, k / 2, 0xFFFFFF, 255);
            page.push((Rect { x: pill.x - px(4.0), y: pill.y - px(4.0), w: sw + px(8.0), h: sh + px(8.0) }, Hit::Toggle(key)));
            y += row_h;
            canvas.fill(Rect { x: body.x, y, w: body.w, h: 1 }, rule);
        }
        y += px(32.0);
        }
        if section == WORKSPACES {
        heading(canvas, fonts, &mut y, &mut tops, "Workspaces");
        canvas.text(&mut fonts.small, "Click a name to rename it. Default uses the theme and accent from Appearance.", body.x as f32, y - px(8.0), c.dim, view);
        y += sh_ + px(12.0);
        {
            let mid = title(canvas, fonts, &mut page, y, "Color each workspace", "Every workspace after the first gets its own accent, chosen by name. Pick one to override it.", Key::WsColors);
            let (sw, sh) = (px(40.0), px(22.0));
            let pill = Rect { x: right - sw, y: mid - sh / 2, w: sw, h: sh };
            canvas.round_fill(pill, sh / 2, if ws_colors { accent } else { c.hover }, 255);
            let k = sh - px(6.0);
            let kx = if ws_colors { pill.x + sw - k - px(3.0) } else { pill.x + px(3.0) };
            canvas.round_fill(Rect { x: kx, y: pill.y + px(3.0), w: k, h: k }, k / 2, 0xFFFFFF, 255);
            page.push((Rect { x: pill.x - px(4.0), y: pill.y - px(4.0), w: sw + px(8.0), h: sh + px(8.0) }, Hit::Toggle(Key::WsColors)));
            y += row_h + px(16.0);
        }
        // The workspaces as a list in a box, a row each, its controls in
        // columns at the right, and a row at the end for a new one.
        let many = ws_rows.len() > 1;
        let rh = px(52.0);
        let group = Rect { x: body.x, y, w: body.w, h: rh * (ws_rows.len() as i32 + 1) };
        canvas.round_fill(group, px(10.0), c.side, 255);
        let (gap, ib) = (px(10.0), px(30.0));
        let x_close = group.x + group.w - gap - ib;
        let x_go = x_close - px(4.0) - ib;
        let tw = px(180.0).min(body.w / 4);
        let x_theme = x_go - px(10.0) - tw;
        let aw = px(110.0);
        let x_acc = x_theme - px(8.0) - aw;
        let dot = px(2.0).max(2);
        for (wi, (name, accent_name, theme_name, here)) in ws_rows.iter().enumerate() {
            let top = group.y + wi as i32 * rh;
            if wi > 0 {
                canvas.fill(Rect { x: group.x + px(14.0), y: top, w: group.w - px(28.0), h: 1 }, c.edge);
            }
            let cy = top + rh / 2;
            let ctl = |x: i32, w: i32| Rect { x, y: cy - field_h / 2, w, h: field_h };
            let (its, auto) = ws_given.get(wi).copied().unwrap_or((accent, false));
            // Its number on its color.
            let d = px(24.0);
            let badge = Rect { x: group.x + px(14.0), y: cy - d / 2, w: d, h: d };
            canvas.round_fill(badge, d / 2, its, 255);
            let num = format!("{}", wi + 1);
            let nw = fonts.small.width(&num);
            canvas.text(&mut fonts.small, &num, (badge.x + (d - nw) / 2) as f32, cy - sh_ / 2, on(its), badge);
            // Its name, which a click makes a field.
            let nx = badge.x + d + px(10.0);
            let ty = cy - uh / 2;
            let end = match renaming.as_ref().filter(|(rw, _)| *rw == wi) {
                Some((_, field)) => {
                    let b = ctl(nx, px(220.0).min(x_acc - px(16.0) - nx));
                    canvas.round_fill(b, px(7.0), c.field, 255);
                    canvas.ring(b, px(7.0), 1, accent);
                    field.draw(canvas, &mut fonts.ui, b.x + px(8.0), ty, c.text, mix(accent, c.panel, 140), true, b);
                    page.push((b, Hit::WsName(wi)));
                    b.x + b.w
                }
                None => {
                    let room = x_acc - px(90.0) - nx;
                    let b = ctl(nx, (fonts.ui.width(name) + px(16.0)).min(room));
                    if hover == Some(Hit::WsName(wi)) {
                        canvas.round_fill(b, px(7.0), c.hover, 255);
                    }
                    canvas.text_fit(&mut fonts.ui, name, b.x + px(8.0), ty, b.w - px(16.0), c.text, b);
                    page.push((b, Hit::WsName(wi)));
                    b.x + b.w
                }
            };
            if *here {
                let t = "current";
                let pw = fonts.small.width(t) + px(14.0);
                let pill = Rect { x: end + px(6.0), y: cy - (sh_ + px(6.0)) / 2, w: pw, h: sh_ + px(6.0) };
                canvas.round_fill(pill, pill.h / 2, c.hover, 255);
                canvas.text(&mut fonts.small, t, (pill.x + px(7.0)) as f32, pill.y + px(3.0), c.dim, pill);
            }
            if closing == Some(wi) {
                // Asked to close: what it means, and the two ways out.
                let bw = fonts.ui.width("Close") + px(28.0);
                let kw = fonts.ui.width("Keep") + px(28.0);
                let close = ctl(group.x + group.w - gap - bw, bw);
                let keep = ctl(close.x - px(8.0) - kw, kw);
                canvas.round_fill(close, px(7.0), if hover == Some(Hit::WsClose(wi)) { mix(DANGER, 0xFFFFFF, 30) } else { DANGER }, 255);
                canvas.text(&mut fonts.ui, "Close", (close.x + px(14.0)) as f32, ty, 0xFFFFFF, close);
                canvas.round_fill(keep, px(7.0), if hover == Some(Hit::WsKeep) { c.hover } else { c.field }, 255);
                canvas.ring(keep, px(7.0), 1, c.edge);
                canvas.text(&mut fonts.ui, "Keep", (keep.x + px(14.0)) as f32, ty, c.text, keep);
                let ask = "This closes all its panes.";
                let qw = fonts.small.width(ask);
                canvas.text(&mut fonts.small, ask, (keep.x - px(12.0) - qw) as f32, cy - sh_ / 2, c.dim, view);
                page.push((close, Hit::WsClose(wi)));
                page.push((keep, Hit::WsKeep));
                continue;
            }
            // Its accent: the color and what it is, opening the colors.
            let ab = ctl(x_acc, aw);
            canvas.round_fill(ab, px(7.0), if hover == Some(Hit::WsAccentOpen(wi)) { c.hover } else { c.field }, 255);
            canvas.ring(ab, px(7.0), 1, c.edge);
            let sd = px(14.0);
            canvas.round_fill(Rect { x: ab.x + px(10.0), y: cy - sd / 2, w: sd, h: sd }, sd / 2, its, 255);
            let its_name = accent_name.clone().map(|n| if n.starts_with('#') { n } else { capitalize(&n) }).unwrap_or_else(|| if auto { "Auto" } else { "Default" }.into());
            canvas.text_fit(&mut fonts.ui, &its_name, ab.x + px(32.0), ty, aw - px(56.0), if accent_name.is_some() { c.text } else { c.dim }, ab);
            solar(canvas, icons::CHEVRON_DOWN, ab.x + ab.w - px(16.0), cy, px(14.0), c.dim);
            page.push((ab, Hit::WsAccentOpen(wi)));
            // Its theme.
            let tb = ctl(x_theme, tw);
            canvas.round_fill(tb, px(7.0), if hover == Some(Hit::WsTheme(wi)) { c.hover } else { c.field }, 255);
            canvas.ring(tb, px(7.0), 1, c.edge);
            let shown = theme_name.clone().unwrap_or_else(|| "Default theme".into());
            canvas.text_fit(&mut fonts.ui, &shown, tb.x + px(12.0), ty, tw - px(40.0), if theme_name.is_some() { c.text } else { c.dim }, tb);
            solar(canvas, icons::CHEVRON_DOWN, tb.x + tb.w - px(16.0), cy, px(14.0), c.dim);
            page.push((tb, Hit::WsTheme(wi)));
            // Go there, and close it: icons.
            if !*here {
                let b = ctl(x_go, ib);
                let lit = hover == Some(Hit::WsGo(wi));
                if lit {
                    canvas.round_fill(b, px(7.0), c.hover, 255);
                }
                solar(canvas, icons::ARROW_RIGHT, b.x + ib / 2, cy, px(16.0), if lit { c.text } else { c.dim });
                page.push((b, Hit::WsGo(wi)));
            }
            if many {
                let b = ctl(x_close, ib);
                let lit = hover == Some(Hit::WsClose(wi));
                if lit {
                    canvas.round_fill(b, px(7.0), c.hover, 255);
                }
                solar(canvas, icons::CLOSE, b.x + ib / 2, cy, px(14.0), if lit { DANGER } else { c.dim });
                page.push((b, Hit::WsClose(wi)));
            }
        }
        // A new one, in the focused pane's folder, named as you like.
        let nb = Rect { x: group.x + px(4.0), y: group.y + group.h - rh + px(4.0), w: group.w - px(8.0), h: rh - px(8.0) };
        canvas.fill(Rect { x: group.x + px(14.0), y: group.y + group.h - rh, w: group.w - px(28.0), h: 1 }, c.edge);
        let lit = hover == Some(Hit::WsNew);
        if lit {
            canvas.round_fill(nb, px(7.0), c.hover, 255);
        }
        let pc = (group.x + px(14.0) + px(12.0), nb.y + nb.h / 2);
        let arm = px(6.0);
        canvas.fill(Rect { x: pc.0 - arm, y: pc.1 - dot / 2, w: 2 * arm, h: dot }, accent_text);
        canvas.fill(Rect { x: pc.0 - dot / 2, y: pc.1 - arm, w: dot, h: 2 * arm }, accent_text);
        canvas.text(&mut fonts.ui, "New workspace", (group.x + px(14.0) + px(34.0)) as f32, nb.y + (nb.h - uh) / 2, if lit { c.text } else { accent_text }, nb);
        page.push((nb, Hit::WsNew));
        canvas.ring(group, px(10.0), 1, c.edge);
        y = group.y + group.h + px(24.0);
        }
        if section == PROJECTS {
        // ---- Projects ----
        heading(canvas, fonts, &mut y, &mut tops, "Projects");
        canvas.text(&mut fonts.small, "A terminal takes the look of the project its folder is in, or of the one it is put in from its badge.", body.x as f32, y - px(8.0), c.dim, view);
        y += sh_ + px(16.0);
        // A project's mark as its badge has it: on a wash of its color.
        let mark = |canvas: &mut Canvas, r: Rect, p: &super::projects::Project| {
            let col = if p.colored { p.color } else { c.dim };
            canvas.round_fill(r, r.w * 28 / 100, col, if dark { 64 } else { 44 });
            let ink = if !p.colored { c.text } else if dark { mix(col, 0xFFFFFF, 77) } else { mix(col, 0x000000, 40) };
            canvas.icon_in(p.icon, r, r.w * 64 / 100, ink);
        };
        let shown = st.project.clone().or_else(|| project_rows.first().map(|r| r.project.name.clone()));
        // A row that adds something: a + and its words; clicked, a field
        // to type it in (Enter keeps it, Escape lets it go).
        let add_row = |canvas: &mut Canvas, fonts: &mut font::Fonts, page: &mut Vec<(Rect, Hit)>, y: i32, words: &str, typing: Option<&crate::field::TextField>, hit: Hit, hint: &str| -> i32 {
            let b = Rect { x: body.x, y, w: body.w, h: field_h };
            match typing {
                Some(field) => {
                    canvas.round_fill(b, px(7.0), c.field, 255);
                    canvas.ring(b, px(7.0), 1, accent);
                    if field.text.is_empty() {
                        canvas.text(&mut fonts.ui, hint, (b.x + px(10.0)) as f32, y + (field_h - uh) / 2, c.faint, b);
                    }
                    field.draw(canvas, &mut fonts.ui, b.x + px(10.0), y + (field_h - uh) / 2, c.text, mix(accent, c.panel, 140), true, b);
                }
                None => {
                    let lit = hover == Some(hit);
                    if lit {
                        canvas.round_fill(b, px(7.0), c.hover, 255);
                    }
                    solar(canvas, icons::PLUS, b.x + px(14.0), y + field_h / 2, px(14.0), if lit { c.text } else { accent_text });
                    canvas.text(&mut fonts.ui, words, (b.x + px(28.0)) as f32, y + (field_h - uh) / 2, if lit { c.text } else { accent_text }, b);
                }
            }
            page.push((b, hit));
            y + field_h
        };
        // The projects as a list in a box, a row each.
        let rh = px(48.0);
        if project_rows.is_empty() {
            canvas.text(&mut fonts.ui, "No projects yet: a terminal in a git repository is in one.", body.x as f32, y, c.dim, view);
            y += uh + px(24.0);
        } else {
            let group = Rect { x: body.x, y, w: body.w, h: rh * project_rows.len() as i32 };
            canvas.round_fill(group, px(10.0), c.side, 255);
            for (i, row) in project_rows.iter().enumerate() {
                let top = group.y + i as i32 * rh;
                if i > 0 {
                    canvas.fill(Rect { x: group.x + px(14.0), y: top, w: group.w - px(28.0), h: 1 }, c.edge);
                }
                let cell = Rect { x: group.x + px(4.0), y: top + px(4.0), w: group.w - px(8.0), h: rh - px(8.0) };
                let picked = shown.as_ref() == Some(&row.project.name);
                if picked {
                    canvas.round_fill(cell, px(7.0), mix(c.side, c.text, 22), 255);
                } else if hover == Some(Hit::Project(i)) {
                    canvas.round_fill(cell, px(7.0), c.hover, 255);
                }
                let cy = top + rh / 2;
                let d = px(24.0);
                mark(canvas, Rect { x: group.x + px(14.0), y: cy - d / 2, w: d, h: d }, &row.project);
                let nx = group.x + px(14.0) + d + px(12.0);
                let end = canvas.text(&mut fonts.ui, &row.project.name, nx as f32, cy - uh / 2, c.text, view);
                let detail = match (row.folders.len(), row.by_hand.len()) {
                    (1, 0) => row.folders[0].clone(),
                    (0, 0) => "made by hand".to_string(),
                    (0, n) => format!("{n} terminal{} set by hand", if n == 1 { "" } else { "s" }),
                    (f, 0) => format!("{f} folders"),
                    (f, n) => format!("{f} folder{}, {n} set by hand", if f == 1 { "" } else { "s" }),
                };
                canvas.text_fit(&mut fonts.small, &detail, end + px(10.0), cy - sh_ / 2, (group.x + group.w - px(40.0) - end).max(0), c.dim, view);
                solar(canvas, icons::CHEVRON_RIGHT, group.x + group.w - px(22.0), cy, px(14.0), c.dim);
                page.push((cell, Hit::Project(i)));
            }
            canvas.ring(group, px(10.0), 1, c.edge);
            y = group.y + group.h + px(10.0);
        }
        // A project of its own: its name typed, then shown below.
        {
            let typing = adding.as_ref().filter(|(folder, _)| !*folder).map(|(_, f)| f.clone());
            y = add_row(canvas, fonts, &mut page, y, "Add a project", typing.as_ref(), Hit::ProjNew, "Its name");
            y += px(18.0);
        }
        // The one picked: its mark and name, its folders, and the
        // terminals put in it by hand.
        if let Some(row) = project_rows.iter().find(|r| Some(&r.project.name) == shown.as_ref()) {
            let d = px(40.0);
            mark(canvas, Rect { x: body.x, y, w: d, h: d }, &row.project);
            canvas.text(&mut fonts.heading, &row.project.name, (body.x + d + px(14.0)) as f32, y + (d - hh) / 2, c.text, view);
            y += d + px(20.0);
            // Its mark and its color: picked here, for every pane in it.
            canvas.fill(Rect { x: body.x, y, w: body.w, h: 1 }, rule);
            title(canvas, fonts, &mut page, y, "Icon and color", "Its mark and color, on its panes' badges and sidebar rows.", Key::Debug);
            y += row_h - row_pad / 2;
            {
                let (cell, gap) = (px(30.0), px(6.0));
                let per = ((body.w + gap) / (cell + gap)).max(1);
                for (i, glyph) in icons::PROJECT.iter().enumerate() {
                    let r = Rect { x: body.x + (i as i32 % per) * (cell + gap), y: y + (i as i32 / per) * (cell + gap), w: cell, h: cell };
                    let picked = *glyph == row.project.icon;
                    if picked {
                        canvas.round_fill(r, px(7.0), if row.project.colored { row.project.color } else { c.dim }, if dark { 64 } else { 44 });
                    } else if hover == Some(Hit::ProjIcon(i)) {
                        canvas.round_fill(r, px(7.0), c.hover, 255);
                    }
                    let ink = if picked && !row.project.colored { c.text } else if picked { if dark { mix(row.project.color, 0xFFFFFF, 77) } else { mix(row.project.color, 0x000000, 40) } } else { c.dim };
                    canvas.icon_in(*glyph, r, px(16.0), ink);
                    page.push((r, Hit::ProjIcon(i)));
                }
                y += ((icons::PROJECT.len() as i32 + per - 1) / per) * (cell + gap) + px(6.0);
                let sd = px(22.0);
                for (i, (color, _)) in super::projects::COLORS.iter().enumerate() {
                    let r = Rect { x: body.x + i as i32 * (sd + px(10.0)), y, w: sd, h: sd };
                    canvas.round_fill(r, sd / 2, *color, 255);
                    if row.project.colored && *color == row.project.color {
                        canvas.ring(Rect { x: r.x - px(3.0), y: r.y - px(3.0), w: r.w + px(6.0), h: r.h + px(6.0) }, sd / 2 + px(3.0), px(2.0), c.text);
                    } else if hover == Some(Hit::ProjColor(i)) {
                        canvas.ring(Rect { x: r.x - px(2.0), y: r.y - px(2.0), w: r.w + px(4.0), h: r.h + px(4.0) }, sd / 2 + px(2.0), 1, c.dim);
                    }
                    page.push((r, Hit::ProjColor(i)));
                }
                y += sd + px(20.0);
            }
            canvas.fill(Rect { x: body.x, y, w: body.w, h: 1 }, rule);
            title(canvas, fonts, &mut page, y, "Folders", &format!("A terminal in one of these, or in a folder under one, is {}. The deepest wins when projects overlap.", row.project.name), Key::Debug);
            y += row_h - row_pad / 2;
            for (i, f) in row.configured.iter().enumerate() {
                let cy = y + field_h / 2;
                canvas.text_fit(&mut fonts.ui, f, body.x, cy - uh / 2, body.w - field_h - px(10.0), c.text, view);
                let b = Rect { x: right - field_h, y: cy - field_h / 2, w: field_h, h: field_h };
                let lit = hover == Some(Hit::FolderRemove(i));
                if lit {
                    canvas.round_fill(b, px(7.0), c.hover, 255);
                }
                solar(canvas, icons::CLOSE, b.x + b.w / 2, cy, px(14.0), if lit { c.text } else { c.dim });
                page.push((b, Hit::FolderRemove(i)));
                y += field_h + px(6.0);
            }
            for f in &row.folders {
                let cy = y + field_h / 2;
                let end = canvas.text(&mut fonts.ui, f, body.x as f32, cy - uh / 2, c.text, view);
                canvas.text(&mut fonts.small, "its git repository", (end + px(10.0)) as f32, cy - sh_ / 2, c.dim, view);
                y += field_h + px(6.0);
            }
            let typing = adding.as_ref().filter(|(folder, _)| *folder).map(|(_, f)| f.clone());
            y = add_row(canvas, fonts, &mut page, y, "Add a folder", typing.as_ref(), Hit::FolderAdd, "~/path/to/it");
            y += px(14.0);
            // Its theme, for its panes in any workspace.
            canvas.fill(Rect { x: body.x, y, w: body.w, h: 1 }, rule);
            let mid = title(canvas, fonts, &mut page, y, "Theme", "Its terminals in this theme, in any workspace.", Key::Debug);
            {
                let tw = px(220.0).min(body.w / 2);
                let tb = Rect { x: right - tw, y: mid - field_h / 2, w: tw, h: field_h };
                canvas.round_fill(tb, px(7.0), if hover == Some(Hit::ProjThemeOpen) { c.hover } else { c.field }, 255);
                canvas.ring(tb, px(7.0), 1, c.edge);
                let shown_theme = row.look.theme.clone().unwrap_or_else(|| "As the workspace".into());
                canvas.text_fit(&mut fonts.ui, &shown_theme, tb.x + px(12.0), mid - uh / 2, tw - px(40.0), if row.look.theme.is_some() { c.text } else { c.dim }, tb);
                solar(canvas, icons::CHEVRON_DOWN, tb.x + tb.w - px(16.0), mid, px(14.0), c.dim);
                page.push((tb, Hit::ProjThemeOpen));
            }
            y += row_h;
            // Its tint: the theme as it is, its ground washed toward its color.
            canvas.fill(Rect { x: body.x, y, w: body.w, h: 1 }, rule);
            let mid = title(canvas, fonts, &mut page, y, "Tint its panes", &format!("The theme as it is, its background washed toward {}'s color.", row.project.name), Key::Debug);
            let tint = row.look.tint.map_or("Off".to_string(), |t| format!("{t}%"));
            stepper(canvas, fonts, &mut page, mid, Key::ProjTint, &tint);
            y += row_h;
            canvas.fill(Rect { x: body.x, y, w: body.w, h: 1 }, rule);
            title(canvas, fonts, &mut page, y, &format!("Terminals set to {} by hand", row.project.name), "They stay in it wherever they go, until set back.", Key::Debug);
            y += row_h - row_pad / 2;
            if row.by_hand.is_empty() {
                canvas.text(&mut fonts.ui, "None.", body.x as f32, y, c.dim, view);
                y += uh + px(14.0);
            }
            for (sid, label) in &row.by_hand {
                let cy = y + field_h / 2;
                canvas.text_fit(&mut fonts.ui, label, body.x, cy - uh / 2, body.w / 2, c.text, view);
                let bw = fonts.ui.width("Set back") + px(28.0);
                let b = Rect { x: right - bw, y: cy - field_h / 2, w: bw, h: field_h };
                canvas.round_fill(b, px(7.0), if hover == Some(Hit::SetBack(*sid)) { c.hover } else { c.field }, 255);
                canvas.ring(b, px(7.0), 1, c.edge);
                canvas.text(&mut fonts.ui, "Set back", (b.x + px(14.0)) as f32, cy - uh / 2, c.text, b);
                page.push((b, Hit::SetBack(*sid)));
                y += field_h + px(10.0);
            }
        }
        }
        if section == MACHINES {
        // ---- Machines (the "jot: send to, and machines" canvas, 6 and 6b) ----
        heading(canvas, fonts, &mut y, &mut tops, "Machines");
        // Open config.toml, at the heading's right.
        {
            let w = bw(fonts, "Open config.toml");
            let top = y - hh - px(20.0) + px(8.0) + (hh - field_h) / 2;
            button(canvas, fonts, &mut page, Rect { x: right - w, y: top, w, h: field_h }, "Open config.toml", Hit::MachineConfig, false);
        }
        if let Some(e) = &st.medit {
            // One machine, edited (6b).
            let local = e.was.is_empty();
            let row = machine_rows.iter().find(|r| r.host == e.was);
            let name = row.map(|r| r.name.clone()).unwrap_or_else(|| e.was.clone());
            let end = canvas.text(&mut fonts.ui, &name, body.x as f32, y, c.text, view);
            if let Some(r) = row {
                canvas.text(&mut fonts.ui, &r.state, (end + px(10.0)) as f32, y, c.dim, view);
            }
            y += uh + px(18.0);
            let lw = px(160.0);
            let fields: [(u8, &str, &crate::field::TextField, &str); 3] = [
                (1, "Name", &e.name, "As the sidebar, the title bar and Send to show it."),
                (2, "Host", &e.host, "A host in ~/.ssh/config, or user@host."),
                (3, "Downloads folder", &e.downloads, ""),
            ];
            for (i, label, field, hint) in fields {
                if local && i != 3 {
                    continue;
                }
                let b = Rect { x: body.x + lw, y, w: body.w - lw, h: field_h };
                canvas.text(&mut fonts.ui, label, body.x as f32, y + (field_h - uh) / 2, c.dim, view);
                let focused = e.focus == i;
                canvas.round_fill(b, px(7.0), c.field, 255);
                canvas.ring(b, px(7.0), 1, if focused { accent } else { c.edge });
                field.draw(canvas, &mut fonts.ui, b.x + px(10.0), y + (field_h - uh) / 2, c.text, mix(accent, c.panel, 140), focused, b);
                page.push((b, Hit::EditField(i)));
                y += field_h + px(6.0);
                if !hint.is_empty() {
                    canvas.text(&mut fonts.small, hint, b.x as f32, y, c.dim, view);
                    y += sh_ + px(6.0);
                }
                y += px(10.0);
            }
            if !local {
                // Connect: when jot starts, or when first used.
                canvas.text(&mut fonts.ui, "Connect", body.x as f32, y + (field_h - uh) / 2, c.dim, view);
                let mut sx = body.x + lw;
                let seg = Rect { x: sx, y, w: bw(fonts, "When jot starts") + bw(fonts, "When I use it") + px(4.0), h: field_h };
                canvas.round_fill(seg, px(7.0), c.field, 255);
                canvas.ring(seg, px(7.0), 1, c.edge);
                for (label, start) in [("When jot starts", true), ("When I use it", false)] {
                    let w = bw(fonts, label);
                    let r = Rect { x: sx + px(2.0), y: y + px(2.0), w, h: field_h - px(4.0) };
                    let on_ = e.start == start;
                    if on_ || hover == Some(Hit::EditStart(start)) {
                        canvas.round_fill(r, px(6.0), c.hover, 255);
                    }
                    let tw = fonts.ui.width(label);
                    canvas.text(&mut fonts.ui, label, (r.x + (w - tw) / 2) as f32, y + (field_h - uh) / 2, if on_ { c.text } else { c.dim }, r);
                    page.push((r, Hit::EditStart(start)));
                    sx += w;
                }
                y += field_h + px(16.0);
            }
            canvas.fill(Rect { x: body.x, y, w: body.w, h: 1 }, rule);
            y += px(16.0);
            let mut x = body.x;
            if !local {
                let w = bw(fonts, "Remove machine");
                button(canvas, fonts, &mut page, Rect { x, y, w, h: field_h }, "Remove machine", Hit::EditRemove, false);
                x += w + px(8.0);
            }
            let w = bw(fonts, "Open in config.toml");
            button(canvas, fonts, &mut page, Rect { x, y, w, h: field_h }, "Open in config.toml", Hit::EditConfig, false);
            let sw = bw(fonts, "Save");
            button(canvas, fonts, &mut page, Rect { x: right - sw, y, w: sw, h: field_h }, "Save", Hit::EditSave, true);
            let cw = bw(fonts, "Cancel");
            button(canvas, fonts, &mut page, Rect { x: right - sw - px(8.0) - cw, y, w: cw, h: field_h }, "Cancel", Hit::EditCancel, false);
            y += field_h + px(20.0);
        } else {
            // Each machine: its name, connected or not, what it holds; its
            // Downloads folder, or why it cannot connect; Test, Edit…. A
            // test's steps under it as they go, what failed in words, and
            // a button for what can be fixed from here.
            let rh = uh + sh_ + px(30.0);
            let line_h = sh_ + px(7.0);
            let bh = uh + px(10.0);
            let wrap_w = body.w - px(120.0);
            // A failed step's words, a line each, as wide as fits.
            let wrap = |fonts: &mut font::Fonts, text: &str| -> Vec<String> {
                let mut out = Vec::new();
                for para in text.lines() {
                    let mut line = String::new();
                    for word in para.split(' ') {
                        let tried = if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
                        if fonts.small.width(&tried) > wrap_w && !line.is_empty() {
                            out.push(std::mem::take(&mut line));
                            line = word.to_string();
                        } else {
                            line = tried;
                        }
                    }
                    out.push(line);
                }
                out
            };
            let test_h = |fonts: &mut font::Fonts, steps: &[super::machines::Step]| -> i32 {
                if steps.is_empty() {
                    return 0;
                }
                let mut h = px(4.0);
                for s in steps {
                    h += match s.ok {
                        Some(false) => wrap(fonts, &s.said).len() as i32 * line_h + if s.fix.is_some() { bh + px(10.0) } else { px(4.0) },
                        _ => line_h,
                    };
                }
                h + px(10.0)
            };
            let heights: Vec<i32> = machine_rows.iter().map(|r| rh + tests.get(&r.host).map_or(0, |s| test_h(fonts, s))).collect();
            let group = Rect { x: body.x, y, w: body.w, h: heights.iter().sum() };
            canvas.round_fill(group, px(10.0), c.side, 255);
            let mut top = group.y;
            for (i, row) in machine_rows.iter().enumerate() {
                if i > 0 {
                    canvas.fill(Rect { x: group.x + px(14.0), y: top, w: group.w - px(28.0), h: 1 }, c.edge);
                }
                let ty = top + px(12.0);
                let end = canvas.text(&mut fonts.ui, &row.name, (group.x + px(16.0)) as f32, ty, c.text, view);
                canvas.text(&mut fonts.ui, &row.state, (end + px(10.0)) as f32, ty, if row.why.is_some() { 0xE5484D } else { c.dim }, view);
                let ew = bw(fonts, "Edit…");
                let by = top + (rh - bh) / 2;
                let mut bx = group.x + group.w - px(14.0) - ew;
                button(canvas, fonts, &mut page, Rect { x: bx, y: by, w: ew, h: bh }, "Edit…", Hit::MachineEdit(i), false);
                let steps = tests.get(&row.host);
                if !row.host.is_empty() {
                    let testing = steps.is_some_and(|s| s.iter().any(|s| s.ok.is_none()));
                    let label = if testing { "Testing…" } else { "Test" };
                    let tw = bw(fonts, label);
                    bx -= tw + px(8.0);
                    button(canvas, fonts, &mut page, Rect { x: bx, y: by, w: tw, h: bh }, label, Hit::MachineTest(i), false);
                }
                if let (Some(k), Some(_)) = (row.k, &row.why) {
                    let rw = bw(fonts, "Reconnect");
                    bx -= rw + px(8.0);
                    button(canvas, fonts, &mut page, Rect { x: bx, y: by, w: rw, h: bh }, "Reconnect", Hit::MachineReconnect(k), false);
                }
                if !row.counts.is_empty() && row.why.is_none() {
                    let cw = fonts.small.width(&row.counts);
                    canvas.text(&mut fonts.small, &row.counts, (bx - px(14.0) - cw) as f32, ty + (uh - sh_) / 2, c.dim, view);
                }
                let sub = match &row.why {
                    Some(why) => why.lines().next().unwrap_or("").to_string(),
                    None => format!("Downloads to {}", row.downloads),
                };
                canvas.text_fit(&mut fonts.small, &sub, group.x + px(16.0), ty + uh + px(6.0), bx - px(30.0) - group.x, c.dim, view);
                // The test, a step a line: ✓ or ✗ (… while it runs), its
                // name, what it found; a failed one's words, and its fix.
                if let Some(steps) = steps {
                    let mut sy = top + rh - px(4.0);
                    let x0 = group.x + px(16.0);
                    let nx = x0 + px(20.0);
                    let vx = nx + px(56.0);
                    for s in steps {
                        let m = px(12.0);
                        match s.ok {
                            Some(ok) => canvas.icon_in(if ok { crate::canvas::icons::CHECK } else { crate::canvas::icons::DANGER }, Rect { x: x0, y: sy + (fonts.small.height - m) / 2, w: m, h: m }, m, if ok { 0x30A66D } else { 0xE5484D }),
                            None => {
                                canvas.text(&mut fonts.small, "…", x0 as f32, sy, c.dim, view);
                            }
                        }
                        canvas.text(&mut fonts.small, s.name, nx as f32, sy, c.text, view);
                        match s.ok {
                            Some(false) => {
                                for (n, l) in wrap(fonts, &s.said).iter().enumerate() {
                                    canvas.text(&mut fonts.small, l, vx as f32, sy, if n == 0 { c.text } else { c.dim }, view);
                                    sy += line_h;
                                }
                                if let Some(super::machines::Fix::Run(label, _)) = &s.fix {
                                    let w = bw(fonts, &label);
                                    button(canvas, fonts, &mut page, Rect { x: vx, y: sy + px(2.0), w, h: bh }, &label, Hit::MachineFix(i), true);
                                    sy += bh + px(10.0);
                                } else {
                                    sy += px(4.0);
                                }
                            }
                            Some(true) => {
                                canvas.text(&mut fonts.small, &s.said, vx as f32, sy, c.dim, view);
                                sy += line_h;
                            }
                            None => {
                                canvas.text(&mut fonts.small, "testing…", vx as f32, sy, c.faint, view);
                                sy += line_h;
                            }
                        }
                    }
                }
                top += heights[i];
            }
            canvas.ring(group, px(10.0), 1, c.edge);
            y = group.y + group.h + px(20.0);
            // Add a machine: typed, or one of ~/.ssh/config's hosts.
            canvas.text(&mut fonts.ui, "Add a machine", body.x as f32, y, c.text, view);
            y += uh + px(10.0);
            let aw = bw(fonts, "Add");
            let b = Rect { x: body.x, y, w: body.w - aw - px(8.0), h: field_h };
            canvas.round_fill(b, px(7.0), c.field, 255);
            canvas.ring(b, px(7.0), 1, if st.madd.is_some() { accent } else { c.edge });
            let fy = y + (field_h - uh) / 2;
            match &st.madd {
                Some(f) if !f.string().is_empty() => {
                    f.draw(canvas, &mut fonts.ui, b.x + px(10.0), fy, c.text, mix(accent, c.panel, 140), true, b);
                }
                other => {
                    canvas.text(&mut fonts.ui, "Host name, or user@host", (b.x + px(10.0)) as f32, fy, c.faint, b);
                    if let Some(f) = other {
                        f.draw(canvas, &mut fonts.ui, b.x + px(10.0), fy, c.text, mix(accent, c.panel, 140), true, b);
                    }
                }
            }
            page.push((b, Hit::MachineAddField));
            button(canvas, fonts, &mut page, Rect { x: b.x + b.w + px(8.0), y, w: aw, h: field_h }, "Add", Hit::MachineAdd, false);
            y += field_h + px(10.0);
            if !ssh_free.is_empty() {
                let end = canvas.text(&mut fonts.small, "In your ~/.ssh/config:", body.x as f32, y + px(4.0), c.dim, view);
                let mut cx = end + px(10.0);
                for (i, h) in ssh_free.iter().enumerate() {
                    let w = fonts.small.width(h) + px(18.0);
                    let r = Rect { x: cx, y, w, h: sh_ + px(8.0) };
                    canvas.round_fill(r, px(6.0), if hover == Some(Hit::MachineSuggest(i)) { c.hover } else { c.field }, 255);
                    canvas.ring(r, px(6.0), 1, c.edge);
                    canvas.text(&mut fonts.small, h, (r.x + px(9.0)) as f32, y + px(4.0), c.text, r);
                    page.push((r, Hit::MachineSuggest(i)));
                    cx += w + px(6.0);
                }
                y += sh_ + px(18.0);
            }
            y += px(6.0);
            canvas.text(&mut fonts.small, "jot connects with ssh: user, port and keys come from ~/.ssh/config. It needs jot installed on the machine.", body.x as f32, y, c.dim, view);
            y += sh_ + px(10.0);
        }
        }
        if section == BROWSER {
        // ---- Browser (webhost.rs) ----
        use crate::webstate::State;
        heading(canvas, fonts, &mut y, &mut tops, "Browser");
        let (on_, port, state) = web;
        {
            let mid = title(canvas, fonts, &mut page, y, "jot in the browser", "These terminals in Chrome, on this machine only.", Key::Web);
            let (sw, sh) = (px(40.0), px(22.0));
            let pill = Rect { x: right - sw, y: mid - sh / 2, w: sw, h: sh };
            canvas.round_fill(pill, sh / 2, if on_ { accent } else { c.hover }, 255);
            let k = sh - px(6.0);
            let kx = if on_ { pill.x + sw - k - px(3.0) } else { pill.x + px(3.0) };
            canvas.round_fill(Rect { x: kx, y: pill.y + px(3.0), w: k, h: k }, k / 2, 0xFFFFFF, 255);
            page.push((Rect { x: pill.x - px(4.0), y: pill.y - px(4.0), w: sw + px(8.0), h: sh + px(8.0) }, Hit::Toggle(Key::Web)));
            y += row_h;
            canvas.fill(Rect { x: body.x, y, w: body.w, h: 1 }, rule);
        }
        {
            let mid = title(canvas, fonts, &mut page, y, "Port", "At the end of its address. From 1024 to 65535.", Key::WebPort);
            let w = px(96.0);
            let b = Rect { x: right - w, y: mid - field_h / 2, w, h: field_h };
            let bad = st.web_port.as_ref().is_some_and(|f| crate::webstate::port(&f.string()).is_none());
            canvas.round_fill(b, px(7.0), if hover == Some(Hit::WebPort) && st.web_port.is_none() { c.hover } else { c.field }, 255);
            canvas.ring(b, px(7.0), 1, if bad { DANGER } else if st.web_port.is_some() { c.dim } else { c.edge });
            let ty = b.y + (field_h - uh) / 2;
            match &st.web_port {
                Some(f) => {
                    f.draw(canvas, &mut fonts.ui, b.x + px(12.0), ty, c.text, mix(c.panel, c.text, 50), true, b);
                }
                None => {
                    canvas.text(&mut fonts.ui, &port.to_string(), (b.x + px(12.0)) as f32, ty, c.text, b);
                }
            }
            page.push((b, Hit::WebPort));
            y += row_h;
            canvas.fill(Rect { x: body.x, y, w: body.w, h: 1 }, rule);
        }
        {
            let mid = title(canvas, fonts, &mut page, y, "Text size", "Of its tabs. Ctrl + and Ctrl − in one set it too.", Key::WebSize);
            stepper(canvas, fonts, &mut page, mid, Key::WebSize, &format!("{web_size}"));
            y += row_h;
            canvas.fill(Rect { x: body.x, y, w: body.w, h: 1 }, rule);
        }
        // Its address, when it is there; else why not.
        if on_ {
            let (name, what, color) = match &state {
                Some(State::On(p)) => (format!("http://localhost:{p}"), "Running".to_string(), 0x30A66D),
                Some(State::Starting(p)) => (format!("http://localhost:{p}"), "Starting…".to_string(), c.faint),
                Some(State::Taken(p, who)) => {
                    let by = if who.is_empty() { "Another program has it".to_string() } else { format!("{who} has it") };
                    (format!("Port {p} is taken"), format!("{by}. Pick another port, or end it and jot takes this one."), 0xE5484D)
                }
                None => ("Not running".to_string(), "The session is from an older jot: jot restart brings it up to date.".to_string(), 0xE5484D),
            };
            canvas.text(&mut fonts.ui, &name, body.x as f32, y + row_pad, c.text, view);
            let d = px(7.0);
            let sy = y + row_pad + uh + px(4.0);
            canvas.round_fill(Rect { x: body.x, y: sy + (sh_ - d) / 2, w: d, h: d }, d / 2, color, 255);
            canvas.text(&mut fonts.small, &what, (body.x + d + px(7.0)) as f32, sy, c.dim, view);
            if matches!(state, Some(State::On(_))) {
                let by = y + (row_h - field_h) / 2;
                let w = bw(fonts, "Open");
                button(canvas, fonts, &mut page, Rect { x: right - w, y: by, w, h: field_h }, "Open", Hit::WebOpen, false);
                // As wide copied as not, so that nothing moves.
                let cw = bw(fonts, "Copied");
                button(canvas, fonts, &mut page, Rect { x: right - w - px(8.0) - cw, y: by, w: cw, h: field_h }, if st.web_copied { "Copied" } else { "Copy" }, Hit::WebCopy, false);
            }
            y += row_h;
        }
        y += px(32.0);
        }
        if section == 6 {
        // ---- Fonts ----
        heading(canvas, fonts, &mut y, &mut tops, "Fonts");
        let field_w = px(260.0).min(body.w / 2);
        let rows: [(&str, &str, Key); 7] = [
            ("Terminal font", "Used in panes. Monospaced fonts only.", Key::Family),
            ("Terminal font size", "In points. Ctrl = and Ctrl - also change it.", Key::Size),
            ("Line height", "Space between lines, relative to the font. VS Code uses 1.10.", Key::LineHeight),
            ("Ligatures", "Draw pairs like => and != as single symbols.", Key::Ligatures),
            ("Bold text", "Use the font's bold weight. Off keeps all text one weight.", Key::Bold),
            ("Interface font", "Used for menus, captions and settings.", Key::UiFamily),
            ("Interface font size", "In points.", Key::UiSize),
        ];
        for (name, what, key) in rows {
            let mid = title(canvas, fonts, &mut page, y, name, what, key);
            match key {
                Key::Family | Key::UiFamily => {
                    let value = if key == Key::Family { &family } else { &ui_family };
                    let field = Rect { x: right - field_w, y: mid - field_h / 2, w: field_w, h: field_h };
                    canvas.round_fill(field, px(7.0), if hover == Some(Hit::Open(key)) { c.hover } else { c.field }, 255);
                    canvas.ring(field, px(7.0), 1, c.edge);
                    canvas.text_fit(&mut fonts.ui, value, field.x + px(12.0), field.y + (field_h - uh) / 2, field_w - px(44.0), c.text, field);
                    // A chevron at its right.
                    solar(canvas, icons::CHEVRON_DOWN, field.x + field.w - px(18.0), mid, px(14.0), c.dim);
                    page.push((field, Hit::Open(key)));
                }
                Key::Size => stepper(canvas, fonts, &mut page, mid, key, &format!("{size}")),
                Key::LineHeight => stepper(canvas, fonts, &mut page, mid, key, &format!("{line_height:.2}")),
                Key::Ligatures | Key::Bold => {
                    let on = if key == Key::Bold { bold_text } else { ligatures };
                    let (sw, sh) = (px(40.0), px(22.0));
                    let pill = Rect { x: right - sw, y: mid - sh / 2, w: sw, h: sh };
                    canvas.round_fill(pill, sh / 2, if on { accent } else { c.hover }, 255);
                    let k = sh - px(6.0);
                    let kx = if on { pill.x + sw - k - px(3.0) } else { pill.x + px(3.0) };
                    canvas.round_fill(Rect { x: kx, y: pill.y + px(3.0), w: k, h: k }, k / 2, 0xFFFFFF, 255);
                    page.push((Rect { x: pill.x - px(4.0), y: pill.y - px(4.0), w: sw + px(8.0), h: sh + px(8.0) }, Hit::Toggle(key)));
                }
                _ => stepper(canvas, fonts, &mut page, mid, key, &format!("{ui_size}")),
            }
            y += row_h;
            canvas.fill(Rect { x: body.x, y, w: body.w, h: 1 }, rule);
        }
        y += px(32.0);

        }
        if section == 7 {
        // ---- Quake ----
        heading(canvas, fonts, &mut y, &mut tops, "Quake");
        canvas.text(&mut fonts.small, "jot --quake shows a terminal over everything, and hides it again: bind a key to it in", body.x as f32, y - px(8.0), c.dim, view);
        y += sh_ + px(4.0);
        canvas.text(&mut fonts.small, "your desktop's keyboard settings. Changes hold from the next time it is shown.", body.x as f32, y - px(8.0), c.dim, view);
        y += sh_ + px(12.0);
        let (height, width, position, align, monitor, all, blur) = quake;
        for (name, what, key, value) in [
            ("Height", "Its share of the monitor's height.", Key::QuakeHeight, format!("{height}%")),
            ("Width", "Its share of the monitor's width.", Key::QuakeWidth, format!("{width}%")),
            ("Position", "Along the top of the screen, or the bottom.", Key::QuakePosition, position),
            ("Alignment", "Where it sits when narrower than the screen.", Key::QuakeAlign, align),
            ("Monitor", "The one the pointer is on, or the primary.", Key::QuakeMonitor, monitor),
        ] {
            let mid = title(canvas, fonts, &mut page, y, name, what, key);
            stepper(canvas, fonts, &mut page, mid, key, &value);
            y += row_h;
            canvas.fill(Rect { x: body.x, y, w: body.w, h: 1 }, rule);
        }
        for (name, what, key, value) in [
            ("On every workspace", "Shown on whichever workspace you are on.", Key::QuakeAllWorkspaces, all),
            ("Hide when focus leaves", "Hidden when you click another window, not only on its key.", Key::QuakeHideOnBlur, blur),
        ] {
            let mid = title(canvas, fonts, &mut page, y, name, what, key);
            let (sw, sh) = (px(40.0), px(22.0));
            let pill = Rect { x: right - sw, y: mid - sh / 2, w: sw, h: sh };
            canvas.round_fill(pill, sh / 2, if value { accent } else { c.hover }, 255);
            let k = sh - px(6.0);
            let kx = if value { pill.x + sw - k - px(3.0) } else { pill.x + px(3.0) };
            canvas.round_fill(Rect { x: kx, y: pill.y + px(3.0), w: k, h: k }, k / 2, 0xFFFFFF, 255);
            page.push((Rect { x: pill.x - px(4.0), y: pill.y - px(4.0), w: sw + px(8.0), h: sh + px(8.0) }, Hit::Toggle(key)));
            y += row_h;
            canvas.fill(Rect { x: body.x, y, w: body.w, h: 1 }, rule);
        }
        y += px(32.0);

        }
        if section == 8 {
        // ---- Keys ----
        heading(canvas, fonts, &mut y, &mut tops, "Keys");
        let key_h = sh_ + px(10.0);
        for (keys, what) in KEYS {
            let mut kx = body.x;
            for cap in keys.split("  ") {
                let w = fonts.small.width(cap) + px(14.0);
                let chip = Rect { x: kx, y: y + px(6.0), w, h: key_h };
                canvas.round_fill(chip, px(5.0), c.field, 255);
                canvas.ring(chip, px(5.0), 1, c.edge);
                canvas.text(&mut fonts.small, cap, (chip.x + px(7.0)) as f32, chip.y + px(5.0), c.text, view);
                kx += w + px(6.0);
            }
            canvas.text(&mut fonts.ui, what, (body.x + body.w * 2 / 5) as f32, y + px(6.0) + (key_h - uh) / 2, c.dim, view);
            y += key_h + px(12.0);
        }
        y += px(32.0);

        }
        if section == 9 {
        // ---- Debug ----
        heading(canvas, fonts, &mut y, &mut tops, "Debug");
        {
            let value = crate::debug();
            let mid = title(canvas, fonts, &mut page, y, "Debug log", "Every jot here writes what it does to the log. Also jot debug on, off.", Key::Debug);
            let (sw, sh) = (px(40.0), px(22.0));
            let pill = Rect { x: right - sw, y: mid - sh / 2, w: sw, h: sh };
            canvas.round_fill(pill, sh / 2, if value { accent } else { c.hover }, 255);
            let k = sh - px(6.0);
            let kx = if value { pill.x + sw - k - px(3.0) } else { pill.x + px(3.0) };
            canvas.round_fill(Rect { x: kx, y: pill.y + px(3.0), w: k, h: k }, k / 2, 0xFFFFFF, 255);
            page.push((Rect { x: pill.x - px(4.0), y: pill.y - px(4.0), w: sw + px(8.0), h: sh + px(8.0) }, Hit::Toggle(Key::Debug)));
            y += row_h;
            canvas.fill(Rect { x: body.x, y, w: body.w, h: 1 }, rule);
            y += px(16.0);
            let log = crate::debuglog::log_path();
            let size = std::fs::metadata(&log).map(|m| format!("{} KB", m.len().div_ceil(1024))).unwrap_or_else(|_| "none yet".into());
            for (k, v) in [("Log file", persist::shorten(&log)), ("Size", size)] {
                canvas.text(&mut fonts.ui, k, body.x as f32, y, c.dim, view);
                canvas.text(&mut fonts.ui, &v, (body.x + body.w * 2 / 5) as f32, y, c.text, view);
                y += uh + px(14.0);
            }
        }
        }
        if section == 10 {
        // ---- About ----
        heading(canvas, fonts, &mut y, &mut tops, "About");
        for (k, v) in [
            ("Version", version),
            ("Terminal", "libghostty-vt 1.0.0".to_string()),
            ("Settings file", persist::shorten(&persist::config_path())),
            ("Shell", std::env::var("SHELL").unwrap_or_default()),
        ] {
            canvas.text(&mut fonts.ui, k, body.x as f32, y, c.dim, view);
            canvas.text(&mut fonts.ui, &v, (body.x + body.w * 2 / 5) as f32, y, c.text, view);
            y += uh + px(14.0);
        }
        }
        // A little room below the last row.
        y += px(24.0);

        st.content_h = y + st.scroll - view.y;
        st.view_h = view.h;
        st.tops = tops;
        st.scroll = st.scroll.clamp(0, (st.content_h - st.view_h).max(0));
        canvas.clip = None;
        // Only what can be seen can be clicked.
        hits.extend(page.into_iter().filter_map(|(rect, h)| {
            let top = rect.y.max(view.y);
            let bottom = (rect.y + rect.h).min(view.y + view.h);
            (bottom > top).then_some((Rect { x: rect.x, y: top, w: rect.w, h: bottom - top }, h))
        }));
        hits.push((close, Hit::Close));

        // The scrollbar, when the page is longer than the view.
        if st.content_h > st.view_h {
            let track = Rect { x: view.x + view.w + px(4.0), y: view.y + px(52.0), w: px(8.0), h: view.h - px(60.0) };
            let thumb_h = (track.h * st.view_h / st.content_h).max(px(32.0));
            let thumb_y = track.y + (track.h - thumb_h) * st.scroll / (st.content_h - st.view_h).max(1);
            let thumb = Rect { x: track.x + px(1.0), y: thumb_y, w: px(6.0), h: thumb_h };
            let busy = st.drag.is_some() || hover == Some(Hit::Thumb);
            canvas.round_fill(thumb, px(3.0), if busy { c.dim } else { c.faint }, 255);
            hits.push((track, Hit::Track));
            hits.push((Rect { x: track.x - px(4.0), y: thumb.y, w: track.w + px(8.0), h: thumb.h }, Hit::Thumb));
        }

        // A workspace's colors, over everything, under its swatch.
        if let Some((wi, anchor)) = st.accent_pop {
            let current = ws_rows.get(wi).and_then(|w| w.1.clone());
            let (d, gap, cols) = (px(22.0), px(10.0), 5);
            let rows = (ACCENTS.len() as i32 + cols - 1) / cols;
            let chip_h = uh + px(12.0);
            let w = cols * (d + gap) - gap + 2 * px(14.0);
            let h = px(12.0) + chip_h + px(10.0) + rows * (d + gap) - gap + px(12.0) + chip_h + px(10.0);
            let below = anchor.y + anchor.h + px(6.0);
            let top = if below + h <= canvas_h { below } else { (anchor.y - h - px(6.0)).max(0) };
            let pop = Rect { x: (anchor.x + anchor.w - w).max(0), y: top, w, h };
            canvas.panel(pop, px(10.0), c.panel, c.edge);
            hits.push((pop, Hit::Track));
            // The settings' own accent first, then the colors.
            let chip = Rect { x: pop.x + px(10.0), y: pop.y + px(10.0), w: pop.w - px(20.0), h: chip_h };
            let on_settings = current.is_none();
            canvas.round_fill(chip, px(6.0), if on_settings { c.hover } else if hover == Some(Hit::WsAccent(wi, usize::MAX)) { c.field } else { c.panel }, 255);
            let dot = Rect { x: chip.x + px(8.0), y: chip.y + (chip_h - px(12.0)) / 2, w: px(12.0), h: px(12.0) };
            if ws_colors && wi > 0 {
                canvas.ring(dot, px(6.0), px(1.5).max(1), c.dim);
            } else {
                canvas.round_fill(dot, px(6.0), self.accent, 255);
            }
            canvas.text(&mut fonts.ui, if ws_colors && wi > 0 { "Auto" } else { "Default accent" }, (chip.x + px(28.0)) as f32, chip.y + (chip_h - uh) / 2, c.text, chip);
            hits.push((chip, Hit::WsAccent(wi, usize::MAX)));
            for (i, (an, color)) in ACCENTS.iter().enumerate() {
                let (col, row) = (i as i32 % cols, i as i32 / cols);
                let dot = Rect { x: pop.x + px(14.0) + col * (d + gap), y: chip.y + chip_h + px(10.0) + row * (d + gap), w: d, h: d };
                canvas.round_fill(dot, d / 2, *color, 255);
                if current.as_deref().is_some_and(|a| a.eq_ignore_ascii_case(an)) {
                    canvas.ring(Rect { x: dot.x - px(3.0), y: dot.y - px(3.0), w: d + px(6.0), h: d + px(6.0) }, d, px(2.0), c.text);
                } else if hover == Some(Hit::WsAccent(wi, i)) {
                    canvas.ring(Rect { x: dot.x - px(2.0), y: dot.y - px(2.0), w: d + px(4.0), h: d + px(4.0) }, d, 1, c.dim);
                }
                hits.push((dot, Hit::WsAccent(wi, i)));
            }
            // Any color, typed as hex; Enter takes it.
            let hb = Rect { x: pop.x + px(10.0), y: chip.y + chip_h + px(10.0) + rows * (d + gap) - gap + px(12.0), w: pop.w - px(20.0), h: chip_h };
            let typed = st.hex.string();
            let valid = hex_color(&typed);
            canvas.round_fill(hb, px(6.0), c.field, 255);
            canvas.ring(hb, px(6.0), 1, if valid.is_some() { accent } else { c.edge });
            let ty = hb.y + (chip_h - uh) / 2;
            let tx = canvas.text(&mut fonts.ui, "#", (hb.x + px(10.0)) as f32, ty, c.faint, hb) + px(2.0);
            if typed.is_empty() {
                canvas.text(&mut fonts.ui, "ff8800", tx as f32, ty, c.faint, hb);
            }
            st.hex.draw(canvas, &mut fonts.ui, tx, ty, c.text, mix(accent, c.panel, 140), true, hb);
            if let Some(color) = valid {
                let sd = px(14.0);
                canvas.round_fill(Rect { x: hb.x + hb.w - px(10.0) - sd, y: hb.y + (chip_h - sd) / 2, w: sd, h: sd }, sd / 2, color, 255);
            }
        }

        // A font list, over everything, under its field.
        if let Some(d) = &mut st.dropdown {
            let row = uh + px(12.0);
            let rows = 10usize;
            let w = d.anchor.w.max(px(280.0));
            let h = px(8.0) + field_h + px(6.0) + rows as i32 * row + px(8.0);
            let below = d.anchor.y + d.anchor.h + px(4.0);
            let top = if below + h <= canvas_h { below } else { (d.anchor.y - h - px(4.0)).max(0) };
            let list = Rect { x: (d.anchor.x + d.anchor.w - w).max(0), y: top, w, h };
            canvas.panel(list, px(10.0), c.panel, c.edge);
            let filter = Rect { x: list.x + px(8.0), y: list.y + px(8.0), w: list.w - px(16.0), h: field_h };
            canvas.round_fill(filter, px(6.0), c.field, 255);
            let ty = filter.y + (field_h - uh) / 2;
            if d.filter.text.is_empty() {
                canvas.text(&mut fonts.ui, "Type to filter", (filter.x + px(10.0)) as f32, ty, c.faint, filter);
                canvas.fill(Rect { x: filter.x + px(10.0), y: ty, w: px(2.0).max(2), h: uh }, c.text);
            } else {
                d.filter.draw(canvas, &mut fonts.ui, filter.x + px(10.0), ty, c.text, mix(accent, c.panel, 140), true, filter);
            }
            let shown = d.shown();
            d.selected = d.selected.min(shown.len().saturating_sub(1));
            if d.selected < d.first {
                d.first = d.selected;
            } else if d.selected >= d.first + rows {
                d.first = d.selected + 1 - rows;
            }
            d.first = d.first.min(shown.len().saturating_sub(rows));
            hits.push((list, Hit::Track));
            let ws_theme_name = if d.key == Key::WsTheme { ws_rows.get(d.ws).map(|w| w.2.clone().unwrap_or_else(|| "Default theme".into())).unwrap_or_default() } else { String::new() };
            let current = match d.key {
                Key::Family => &family,
                Key::WsTheme => &ws_theme_name,
                _ => &ui_family,
            };
            for (k, (i, name)) in shown.iter().enumerate().skip(d.first).take(rows) {
                let rr = Rect { x: list.x + px(6.0), y: filter.y + field_h + px(6.0) + (k - d.first) as i32 * row, w: list.w - px(12.0), h: row };
                // The row picked: the right-click menu's soft grey, never
                // the accent; the font in use keeps its accent text.
                if k == d.selected {
                    canvas.round_fill(rr, px(6.0), mix(c.panel, c.text, if dark { 36 } else { 22 }), 255);
                } else if hover == Some(Hit::Item(*i)) {
                    canvas.round_fill(rr, px(6.0), c.field, 255);
                }
                let fg = if name.eq_ignore_ascii_case(current) { accent_text } else { c.text };
                canvas.text_fit(&mut fonts.ui, name, rr.x + px(10.0), rr.y + (row - uh) / 2, rr.w - px(20.0), fg, rr);
                hits.push((rr, Hit::Item(*i)));
            }
            if shown.is_empty() {
                canvas.text(&mut fonts.ui, "No font by that name", (list.x + px(16.0)) as f32, filter.y + field_h + px(14.0), c.faint, list);
            }
        }

        st.hits = hits;
        self.settings = Some(st);
        self.damage.push(area);
        // In from the right, fading (appear.rs).
        self.appear_float("settings", area, 12, 0);
    }
}

/// One of the icons, `size` square, centred on cx, cy.
fn solar(canvas: &mut Canvas, icon: char, cx: i32, cy: i32, size: i32, color: u32) {
    let clip = Rect { x: cx - size / 2, y: cy - size / 2, w: size, h: size };
    canvas.icon(icon, size, clip.x, clip.y, color, clip);
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

/// A color typed as RRGGBB (or RGB), with or without its #.
fn hex_color(s: &str) -> Option<u32> {
    let s = s.trim().trim_start_matches('#');
    let s: String = match s.len() {
        3 => s.chars().flat_map(|c| [c, c]).collect(),
        6 => s.to_string(),
        _ => return None,
    };
    u32::from_str_radix(&s, 16).ok()
}
