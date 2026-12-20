//! What is kept between runs. Settings and workspaces you write yourself
//! live in ~/.config/jot/config.toml; the workspaces as you left them
//! are saved as you go to ~/.local/state/jot/session.toml, and brought
//! back when jot starts: each pane's command, started afresh in the
//! folder it was in.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::layout::{Dir, Node, PaneId};
use crate::pty::home;

/// A layout as written in a file. A pane is its command ("" for your
/// shell), or a table with the folder it was in; a split is a table of
/// `v` (side by side) or `h` (stacked) panes, with their shares.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Spec {
    Command(String),
    Across {
        v: Vec<Spec>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        sizes: Vec<f32>,
    },
    Down {
        h: Vec<Spec>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        sizes: Vec<f32>,
    },
    Pane {
        #[serde(default)]
        cmd: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cwd: Option<String>,
        /// Empty space, not a terminal.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        empty: bool,
        /// Its pane in the running session, to be taken up again.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<u64>,
        /// The machine it runs on, if not the one whose session this is.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        host: Option<String>,
        /// Its name for good (JOT_PANE_KEY in its shell): the same after
        /// a restart, so a script can tell the pane it was in. Written by
        /// the session, which knows it; a window leaves it out.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        key: Option<String>,
    },
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct WorkspaceSpec {
    #[serde(default)]
    pub name: String,
    /// The machine its panes are on, reached by ssh; none for the machine
    /// whose session this is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// The shorthand: panes in a row, `split` deciding which way.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub panes: Vec<String>,
    /// In the config: always open, with these agents running (keep.rs).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agents: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub split: Option<Dir>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout: Option<Spec>,
    /// Its own accent and theme, over the ones in the settings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme: Option<String>,
    /// Commands it runs when it opens, and each time it is gone to.
    #[serde(default, rename = "on-open", skip_serializing_if = "Option::is_none")]
    pub on_open: Option<String>,
    #[serde(default, rename = "on-focus", skip_serializing_if = "Option::is_none")]
    pub on_focus: Option<String>,
    /// Its name in the session that shares it among windows, and how many
    /// times it has been changed there: a window's change made from an
    /// older one is not taken. None from a jot before sharing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rev: Option<u64>,
    /// The machine whose session shares it, when not the session this is
    /// written for (one window says all its workspaces to its own machine's
    /// session, to be brought back; each is shared by its home's only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home: Option<String>,
    /// Its layout as last saved (option A on the "jot: pane header badge"
    /// canvas, Workspaces page): what Revert brings back, and what it
    /// opens as after a restart. `layout` is how it is now, a draft when
    /// the two differ. None from a jot before drafts: its layout is saved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saved: Option<Spec>,
    /// Its mark (which of the workspace glyphs) and its color when it has
    /// none of its own (an accent's name; "default" for the settings'),
    /// given once, as it is made, and kept: moving or closing the others
    /// does not change them. None from a jot before: given as it opens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mark: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tint: Option<String>,
    /// The pane you were in, by its terminal's name in its session: the
    /// focus where it was after a restart (jot restart) or a reopen.
    /// None from a jot before: the first pane.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focus: Option<u64>,
    /// The roamer, not a workspace of the tabs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roamer: Option<RoamPlace>,
}

/// A pane to be started: its command and folder.
#[derive(Clone)]
pub struct Start {
    pub cmd: String,
    pub cwd: PathBuf,
    /// A pane the session already has, to be taken up rather than started.
    pub pane: Option<u64>,
    /// The machine to start it on, if not the window's choice.
    pub host: Option<String>,
    /// Its name for good, as it was before a restart (see Spec::Pane).
    pub key: Option<String>,
}

impl WorkspaceSpec {
    pub fn folder(&self) -> PathBuf {
        self.cwd.as_deref().map(expand).unwrap_or_else(home)
    }

    /// The layout, with `start` called for each pane to be made, giving
    /// back its id.
    pub fn build(&self, start: &mut impl FnMut(Start) -> PaneId) -> Node {
        let cwd = self.folder();
        let spec = match (&self.layout, self.panes.is_empty()) {
            (Some(l), _) => l.clone(),
            (None, false) if self.panes.len() == 1 => Spec::Command(self.panes[0].clone()),
            (None, false) => match self.split.unwrap_or(Dir::Across) {
                Dir::Across => Spec::Across { v: self.panes.iter().cloned().map(Spec::Command).collect(), sizes: vec![] },
                Dir::Down => Spec::Down { h: self.panes.iter().cloned().map(Spec::Command).collect(), sizes: vec![] },
            },
            (None, true) => Spec::Command(String::new()),
        };
        build(&spec, &cwd, start)
    }
}

fn build(spec: &Spec, cwd: &Path, start: &mut impl FnMut(Start) -> PaneId) -> Node {
    let split = |dir, kids: &Vec<Spec>, sizes: &Vec<f32>, start: &mut dyn FnMut(&Spec) -> Node| {
        if kids.is_empty() {
            return None;
        }
        let children: Vec<Node> = kids.iter().map(|k| start(k)).collect();
        let n = children.len();
        let sizes = if sizes.len() == n && sizes.iter().all(|s| *s > 0.0) {
            let total: f32 = sizes.iter().sum();
            sizes.iter().map(|s| s / total).collect()
        } else {
            vec![1.0 / n as f32; n]
        };
        Some(if n == 1 { children.into_iter().next().unwrap() } else { Node::Split { dir, children, sizes } })
    };
    match spec {
        Spec::Command(cmd) => Node::Pane(start(Start { cmd: cmd.clone(), cwd: cwd.to_path_buf(), pane: None, host: None, key: None })),
        Spec::Pane { cmd, cwd: dir, id, host, key, .. } => {
            let cwd = dir.as_deref().map(expand).unwrap_or_else(|| cwd.to_path_buf());
            Node::Pane(start(Start { cmd: cmd.clone(), cwd, pane: *id, host: host.clone(), key: key.clone() }))
        }
        Spec::Across { v, sizes } => split(Dir::Across, v, sizes, &mut |k| build(k, cwd, start)).unwrap_or_else(|| build(&Spec::Command(String::new()), cwd, start)),
        Spec::Down { h, sizes } => split(Dir::Down, h, sizes, &mut |k| build(k, cwd, start)).unwrap_or_else(|| build(&Spec::Command(String::new()), cwd, start)),
    }
}

/// A layout as it is now, to be saved: `pane` gives each pane's command
/// and the folder it is in.
pub fn spec(node: &Node, pane: &impl Fn(PaneId) -> (String, Option<PathBuf>, bool, Option<String>)) -> Spec {
    match node {
        Node::Pane(id) => {
            let (cmd, cwd, empty, host) = pane(*id);
            Spec::Pane { cmd, cwd: cwd.map(|p| shorten(&p)), empty, id: Some(crate::mux::split_id(*id).1), host, key: None }
        }
        Node::Split { dir, children, sizes } => {
            let kids = children.iter().map(|c| spec(c, pane)).collect();
            let sizes = shares(sizes, children.len()).into_iter().map(|s| s as f32 / 1000.0).collect();
            match dir {
                Dir::Across => Spec::Across { v: kids, sizes },
                Dir::Down => Spec::Down { h: kids, sizes },
            }
        }
    }
}

/// `~` at the front of a path, as home.
pub fn expand(path: &str) -> PathBuf {
    match path.strip_prefix('~') {
        Some(rest) => home().join(rest.trim_start_matches('/')),
        None => PathBuf::from(path),
    }
}

/// Home at the front of a path, as `~`.
pub fn shorten(path: &Path) -> String {
    match path.strip_prefix(home()) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".into(),
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    }
}

pub fn default_font_size() -> f32 {
    14.0
}
fn default_downloads() -> String {
    "~/Downloads".into()
}
/// Where a file dropped on a pane of a machine is put there: a folder of
/// jot's own, kept over a restart, not the Downloads folder.
pub const DROP_FOLDER: &str = "~/.cache/jot/drop";
fn default_drop_folder() -> String {
    DROP_FOLDER.into()
}
fn default_scrollback() -> usize {
    40960
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Config {
    #[serde(default = "default_font_size")]
    pub font_size: f32,
    #[serde(default = "default_scrollback")]
    pub scrollback: usize,
    /// A status line along the bottom: host, workspaces, clock.
    #[serde(default)]
    pub status_line: bool,
    /// A bar along the bottom in the workspace's color: its name, the folder
    /// of the pane you are in, and its machine. Off by default since the
    /// workspaces moved to the title bar, which says all it did.
    #[serde(default)]
    pub project_bar: bool,
    /// The workspaces as tabs across jot's own title bar, the machine's chip
    /// before them ("P5a" on the "jot: refresh, with Rex" canvas); off, they
    /// are listed at the sidebar's top as before. With the desktop's title
    /// bar they are at the sidebar's top either way.
    #[serde(default = "yes")]
    pub workspace_tabs: bool,
    /// The window's title bar: "jot" (jot's own, in its interface font) or
    /// "system" (the desktop's).
    #[serde(default = "default_title_bar")]
    pub title_bar: String,
    /// The long-command editor's colors: "Terminal" (the theme's own) or
    /// one of the schemes Settings offers.
    #[serde(default = "default_editor_colors")]
    pub editor_colors: String,
    /// How a colour written in a pane (#3E63DD, rgb(), hsl()) is shown:
    /// "Background" (its own colour behind it), "Soft background",
    /// "Underline", "Square" (in the space before it), "Mixed" (the square,
    /// else a hex's # as the colour, else the underline) or "Off".
    #[serde(default = "default_color_marks")]
    pub color_marks: String,
    /// A caption along the top of each pane.
    #[serde(default = "yes")]
    pub captions: bool,
    /// The quake window (jot --quake), as Tilix's Quake mode: its share of
    /// the monitor's height and width, in percent; top or bottom; left,
    /// center or right; on the monitor the pointer is on, or the primary;
    /// on every workspace (always over every other window); hidden when it
    /// loses focus.
    #[serde(default = "default_quake_height")]
    pub quake_height: u32,
    #[serde(default = "default_quake_width")]
    pub quake_width: u32,
    #[serde(default = "default_quake_position")]
    pub quake_position: String,
    #[serde(default = "default_quake_align")]
    pub quake_align: String,
    /// Where the quake window's sides are, as dragged: each one's distance
    /// in from the screen's edge, in percent of its width. Unset (below
    /// zero): as quake-width and quake-align say.
    #[serde(default = "unset_side", rename = "quake-left")]
    pub quake_left: f32,
    #[serde(default = "unset_side", rename = "quake-right")]
    pub quake_right: f32,
    #[serde(default = "default_quake_monitor")]
    pub quake_monitor: String,
    #[serde(default = "yes")]
    pub quake_all_workspaces: bool,
    #[serde(default)]
    pub quake_hide_on_blur: bool,
    /// Characters joined as the font draws them, => and != in Fira Code.
    #[serde(default = "yes")]
    pub ligatures: bool,
    /// A bar beside each command and its output, green or red by how it
    /// ended, with its time when it failed or was slow.
    #[serde(default)]
    pub command_bars: bool,
    /// Paths and links on the line typed at a shell prompt drawn as
    /// chips, with their keys, their flyout and @ (promptchips.rs).
    #[serde(default = "yes")]
    pub prompt_chips: bool,
    /// Letters that, typed quickly while typing in a path's path mode,
    /// leave typing as Esc does (vim's jk); empty: Esc alone.
    #[serde(default = "default_path_escape")]
    pub path_escape: String,
    /// This machine's session started as the machine starts, its terminals
    /// brought back with no window (boot.rs): on unless turned off.
    #[serde(default = "yes")]
    pub start_at_boot: bool,
    /// jot in a browser on this machine, at http://localhost and web-port
    /// (webhost.rs).
    #[serde(default = "yes")]
    pub web: bool,
    #[serde(default = "default_web_port")]
    pub web_port: u16,
    /// The size of the text in a browser's tab, as last set there (Ctrl - and
    /// +, or Settings › Machines); none, as everywhere.
    #[serde(default)]
    pub web_font_size: Option<f32>,
    /// Bold text drawn in the font's bold; off (the default), in its
    /// usual weight.
    #[serde(default)]
    pub bold_text: bool,
    /// Subpixel text: "auto" as the desktop has it, "rgb", "bgr" or "none".
    #[serde(default = "default_subpixel")]
    pub subpixel: String,
    /// Workspaces without an accent of their own are each given a
    /// different one, all but the first.
    #[serde(default = "yes")]
    pub workspace_colors: bool,
    /// The color theme, by name.
    #[serde(default = "default_theme")]
    pub theme: String,
    /// The color of what is picked out: a Radix color by name, or RRGGBB.
    #[serde(default = "default_accent")]
    pub accent: String,
    /// The terminal's font, by family.
    #[serde(default = "default_font_family")]
    pub font_family: String,
    /// The font of jot's own words: captions, menus, settings.
    #[serde(default = "default_ui_font_family")]
    pub ui_font_family: String,
    /// The height of a line, as a share of the font's own: 1.1 is VS Code's.
    /// Text is made darker or lighter until it has this much contrast
    /// with its ground, as VS Code's terminal does; 1 leaves it as it is.
    #[serde(default = "default_min_contrast")]
    pub min_contrast: f32,
    #[serde(default = "default_line_height")]
    pub line_height: f32,
    #[serde(default = "default_ui_font_size")]
    pub ui_font_size: f32,
    /// Folders whose folders are projects, offered by the palette to open
    /// as workspaces.
    #[serde(default = "default_projects")]
    pub projects: Vec<String>,
    /// Slash commands of your own: "name" = "text" puts the text on the
    /// command line; "!name" = "command" runs it.
    #[serde(default)]
    pub slash: std::collections::BTreeMap<String, String>,
    /// What puts frames on the screen: "gpu" (with the CPU when there
    /// is no GPU to use), or "cpu".
    /// The last session at the start: "ask" (open fresh, with a card to
    /// bring it back), "always", or "never".
    #[serde(default = "default_restore")]
    pub restore: String,
    #[serde(default = "default_renderer")]
    pub renderer: String,
    /// Patterns looked for in what panes print, and what to do on them.
    #[serde(default, rename = "trigger")]
    pub triggers: Vec<TriggerSpec>,
    /// Workspaces to start with when there is no saved session.
    #[serde(default, rename = "workspace")]
    pub workspaces: Vec<WorkspaceSpec>,
    /// Where files sent to this computer from another are saved.
    #[serde(default = "default_downloads")]
    pub downloads: String,
    /// Where a file dropped on a pane here from another machine is put.
    #[serde(default = "default_drop_folder")]
    pub drop_folder: String,
    /// The other machines jot connects to ([[machine]]), Settings ›
    /// Machines writing them in place.
    #[serde(default)]
    pub machine: Vec<MachineSpec>,
    /// How to resume programs after a restart, over the built-in ones
    /// (resume.rs).
    #[serde(default)]
    pub resume: Vec<crate::resume::Rule>,
    /// Its workspaces that say their agents, always open (keep.rs): read off
    /// `workspaces`, which a window takes as it starts.
    #[serde(skip)]
    pub keep_open: Vec<crate::keep::Keep>,
}

pub fn default_web_port() -> u16 {
    5680
}
pub fn yes() -> bool {
    true
}

/// Path mode's quick way out of typing, as vim's jk.
pub fn default_path_escape() -> String {
    "jk".into()
}

pub fn default_accent() -> String {
    "indigo".into()
}

pub fn default_font_family() -> String {
    crate::font::TERMINAL_DEFAULT.into()
}

pub fn default_ui_font_family() -> String {
    crate::font::INTERFACE_DEFAULT.into()
}

pub fn default_min_contrast() -> f32 {
    4.5
}

pub fn default_line_height() -> f32 {
    1.1
}

pub fn default_ui_font_size() -> f32 {
    14.0
}

/// Tilix's Quake defaults.
pub fn default_quake_height() -> u32 {
    40
}

pub fn default_quake_width() -> u32 {
    100
}

pub fn default_quake_position() -> String {
    "top".into()
}

pub fn default_quake_align() -> String {
    "center".into()
}

pub fn default_quake_monitor() -> String {
    "pointer".into()
}

pub fn default_subpixel() -> String {
    "auto".into()
}

pub fn default_title_bar() -> String {
    "jot".into()
}

pub fn default_editor_colors() -> String {
    "Terminal".into()
}

pub fn default_color_marks() -> String {
    "Background".into()
}

pub fn default_theme() -> String {
    "Default".into()
}

fn default_projects() -> Vec<String> {
    ["~/scripts", "~/code", "~/src", "~/projects", "~/dev"].iter().map(|s| s.to_string()).collect()
}

impl Default for Config {
    fn default() -> Self {
        Config { resume: Vec::new(), keep_open: Vec::new(), font_size: default_font_size(), scrollback: default_scrollback(), triggers: Vec::new(), renderer: default_renderer(), restore: default_restore(), status_line: false, project_bar: false, workspace_tabs: true, title_bar: default_title_bar(), editor_colors: default_editor_colors(), color_marks: default_color_marks(), captions: true, quake_height: default_quake_height(), quake_width: default_quake_width(), quake_position: default_quake_position(), quake_align: default_quake_align(), quake_left: unset_side(), quake_right: unset_side(), quake_monitor: default_quake_monitor(), quake_all_workspaces: true, quake_hide_on_blur: false, ligatures: true, command_bars: false, prompt_chips: true, path_escape: default_path_escape(), start_at_boot: true, web: true, web_port: default_web_port(), web_font_size: None, bold_text: false, subpixel: default_subpixel(), workspace_colors: true, theme: default_theme(), accent: default_accent(), font_family: default_font_family(), ui_font_family: default_ui_font_family(), ui_font_size: default_ui_font_size(), line_height: default_line_height(), min_contrast: default_min_contrast(), projects: default_projects(), slash: Default::default(), workspaces: Vec::new(), machine: Vec::new(), downloads: default_downloads(), drop_folder: default_drop_folder() }
    }
}

/// Where the roamer is (app/roamer.rs): its side, whether it was up, how
/// much of the window it takes at each side. Its terminals are a workspace's,
/// shared among the windows as any; having this makes that one the roamer.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RoamPlace {
    #[serde(default)]
    pub dock: u8,
    #[serde(default)]
    pub floaty: bool,
    #[serde(default)]
    pub up: bool,
    #[serde(default)]
    pub tab: bool,
    /// In thousandths.
    #[serde(default)]
    pub size: Vec<u32>,
}

/// The same, with its terminals, as a window's own layout kept it before they
/// were shared (read, not written): its
/// terminals, the side it is at, whether it was up, how much of the window
/// it takes at each side.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RoamSpec {
    #[serde(default)]
    pub dock: u8,
    #[serde(default)]
    pub floaty: bool,
    #[serde(default)]
    pub up: bool,
    #[serde(default)]
    pub tab: bool,
    #[serde(default)]
    pub size: Vec<f32>,
    pub layout: Spec,
}

impl RoamSpec {
    pub fn shared(self) -> WorkspaceSpec {
        let place = RoamPlace { dock: self.dock, floaty: self.floaty, up: self.up, tab: self.tab, size: self.size.iter().map(|s| (s * 1000.0).round() as u32).collect() };
        WorkspaceSpec { name: "Roamer".into(), layout: Some(self.layout), roamer: Some(place), ..Default::default() }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Session {
    #[serde(default)]
    pub current: usize,
    /// Windows that quit with workspaces of their own, after this one: the
    /// session gives a window one's, and this many more open, each taking
    /// up the next (see App::new).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub more: u32,
    /// Said by the session to the first window (not the quake window) to
    /// come since it started, with none to take up: that window offers the
    /// last session, as one that started the session does. Never saved.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub first: bool,
    /// What each pane's program is resumed with, by the pane's name for
    /// good (its key): an agent's session (see resume.rs).
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub resume: std::collections::BTreeMap<String, String>,
    /// Its first terminal's folder, all a jot before the roamer reads.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roam: Option<String>,
    /// The roamer, with its terminals.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roamer: Option<RoamSpec>,
    #[serde(default, rename = "workspace")]
    pub workspaces: Vec<WorkspaceSpec>,
    /// Panes that were in windows of their own.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub popouts: Vec<Spec>,
    /// Where the window was, how large, its zoom: opened so again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<WindowState>,
    /// Each window's own, when there were more than one: its workspaces,
    /// where it was. Saved by the session for after the machine restarts,
    /// with every window's workspaces above as well (all an older jot reads).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub windows: Vec<Session>,
    /// The workspace shown, by its id, when it is one the session shares:
    /// a window that gets them from the session goes to it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_id: Option<u64>,
}

fn config_dir() -> PathBuf {
    renamed(std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or_else(|| home().join(".config")))
}

pub fn state_dir() -> PathBuf {
    renamed(std::env::var_os("XDG_STATE_HOME").map(PathBuf::from).unwrap_or_else(|| home().join(".local/state")))
}

/// jot's folder in `base`; one left from when it was called jterm is
/// moved to it, the first time.
fn renamed(base: PathBuf) -> PathBuf {
    let dir = base.join("jot");
    let old = base.join("jterm");
    if !dir.exists() && old.is_dir() {
        let _ = std::fs::rename(&old, &dir);
    }
    dir
}

const CONFIG: &str = include_str!("../assets/config.toml");

pub fn load_config() -> Config {
    let path = config_dir().join("config.toml");
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(_) => {
            // The first run writes the file, every setting shown and
            // commented out.
            let _ = std::fs::create_dir_all(config_dir());
            let _ = std::fs::write(&path, CONFIG);
            return Config::default();
        }
    };
    let mut config: Config = toml::from_str(&text).unwrap_or_else(|e| {
        eprintln!("jot: {} not read: {e}", path.display());
        Config::default()
    });
    config.keep_open = crate::keep::of(&config.workspaces);
    config
}

pub fn load_session() -> Option<Session> {
    let text = std::fs::read_to_string(state_dir().join("session.toml")).ok()?;
    toml::from_str::<Session>(&text).ok().filter(|s| !s.workspaces.is_empty())
}

pub fn save_session(session: &Session) {
    let Ok(text) = toml::to_string(session) else { return };
    let dir = state_dir();
    let _ = std::fs::create_dir_all(&dir);
    let tmp = dir.join("session.toml.tmp");
    if std::fs::write(&tmp, format!("# Saved by jot as you work: the workspaces as you left them.\n\n{text}")).is_ok() {
        let _ = std::fs::rename(tmp, dir.join("session.toml"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspaces_are_tabs_and_the_foot_bar_is_off_by_default() {
        let c: Config = toml::from_str("").unwrap();
        assert!(c.workspace_tabs);
        assert!(!c.project_bar);
        let c: Config = toml::from_str("workspace-tabs = false\nproject-bar = true").unwrap();
        assert!(!c.workspace_tabs);
        assert!(c.project_bar);
    }

    #[test]
    fn the_last_session_comes_back_by_default() {
        // Asked for: jot opens the last session, no card to take up first.
        let c: Config = toml::from_str("font-size = 14").unwrap();
        assert_eq!(c.restore, "always");
    }

    // Asked for: bold text off unless turned on, in a config without the
    // setting and in the default one.
    #[test]
    fn bold_text_is_off_by_default() {
        let c: Config = toml::from_str("font-size = 14").unwrap();
        assert!(!c.bold_text);
        assert!(!Config::default().bold_text);
    }

    #[test]
    fn reads_layouts() {
        let s: Config = toml::from_str(
            r#"
            [[workspace]]
            name = "jot"
            cwd = "~/scripts/jot"
            layout = { v = [ { h = ["claude", "claude"] }, "", { cmd = "htop", cwd = "/tmp" } ], sizes = [2, 1, 1] }

            [[workspace]]
            panes = ["claude", ""]
            split = "h"
            "#,
        )
        .unwrap();
        let mut n = 0;
        let node = s.workspaces[0].build(&mut |_| {
            n += 1;
            n
        });
        let mut ids = Vec::new();
        node.panes(&mut ids);
        assert_eq!(ids, vec![1, 2, 3, 4]);
        let Node::Split { dir: Dir::Across, sizes, .. } = &node else { panic!("{node:?}") };
        assert!((sizes[0] - 0.5).abs() < 1e-6);
        let node = s.workspaces[1].build(&mut |_| 9);
        assert!(matches!(node, Node::Split { dir: Dir::Down, .. }));
        // And back.
        let spec = spec(&node, &|_| ("claude".into(), None, false, None));
        let text = toml::to_string(&WorkspaceSpec { name: "x".into(), cwd: None, panes: vec![], split: None, layout: Some(spec), ..Default::default() }).unwrap();
        let back: WorkspaceSpec = toml::from_str(&text).unwrap();
        assert!(matches!(back.layout, Some(Spec::Down { ref h, .. }) if h.len() == 2), "{text}");
    }
}

pub fn config_path() -> PathBuf {
    config_dir().join("config.toml")
}

/// Sets one top-level setting in the config file, keeping the rest of it
/// as it is written, comments and all: the line that has it, or has it
/// commented out, is replaced; else it goes in above the first table.
pub fn set_config_value(key: &str, value: &str) {
    let path = config_path();
    let text = std::fs::read_to_string(&path).unwrap_or_else(|_| CONFIG.to_string());
    let setting = format!("{key} = {value}");
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    let tables = lines.iter().position(|l| l.trim_start().starts_with('[')).unwrap_or(lines.len());
    let is_key = |l: &str| {
        let l = l.trim_start();
        l.strip_prefix(key).is_some_and(|rest| rest.trim_start().starts_with('='))
    };
    let commented = |l: &str| l.trim_start().strip_prefix('#').is_some_and(|rest| is_key(rest.trim_start()));
    if let Some(i) = lines[..tables].iter().position(|l| is_key(l)) {
        lines[i] = setting;
    } else if let Some(i) = lines[..tables].iter().position(|l| commented(l)) {
        lines[i] = setting;
    } else {
        lines.insert(tables, setting);
    }
    write_config(&(lines.join("\n") + "\n"));
}

/// Takes a setting out of the config file, so it is as it started: its
/// line is commented out again, the rest of the file left as it is.
pub fn unset_config_value(key: &str) {
    let path = config_path();
    let Ok(text) = std::fs::read_to_string(&path) else { return };
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    let tables = lines.iter().position(|l| l.trim_start().starts_with('[')).unwrap_or(lines.len());
    let mut changed = false;
    for line in lines[..tables].iter_mut() {
        let t = line.trim_start();
        if t.strip_prefix(key).is_some_and(|rest| rest.trim_start().starts_with('=')) {
            *line = format!("# {t}");
            changed = true;
        }
    }
    if changed {
        write_config(&(lines.join("\n") + "\n"));
    }
}

/// A trigger in the config: a pattern, and notify (a desktop notice),
/// open (the link on the line), or run (`command`, with the line in
/// $JOT_MATCH).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TriggerSpec {
    #[serde(rename = "match")]
    pub pattern: String,
    #[serde(default = "default_action")]
    pub action: String,
    #[serde(default)]
    pub command: Option<String>,
}

pub fn default_restore() -> String {
    "always".into()
}

fn default_renderer() -> String {
    "gpu".into()
}

fn default_action() -> String {
    "notify".into()
}

/// Where panes' scrollback is kept between runs.
fn scrollback_dir() -> PathBuf {
    state_dir().join("scrollback")
}

/// Each pane's scrollback, by its place (as "1-2", workspace and pane),
/// written; any kept from panes that are gone taken away.
pub fn save_scrollback(dumps: &[(String, String)]) {
    let dir = scrollback_dir();
    let _ = std::fs::create_dir_all(&dir);
    for (name, text) in dumps {
        let tmp = dir.join(format!("{name}.vt.tmp"));
        if std::fs::write(&tmp, text).is_ok() {
            let _ = std::fs::rename(tmp, dir.join(format!("{name}.vt")));
        }
    }
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().trim_end_matches(".vt").to_string();
            if !dumps.iter().any(|(n, _)| *n == name) {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
}

/// A pane's scrollback from the last run, and when it was kept.
pub fn load_scrollback(name: &str) -> Option<(String, std::time::SystemTime)> {
    let path = scrollback_dir().join(format!("{name}.vt"));
    let when = std::fs::metadata(&path).and_then(|m| m.modified()).ok()?;
    Some((std::fs::read_to_string(path).ok()?, when))
}

/// When the last session was saved.
/// Where the last session is kept as it was when this machine's session
/// last started afresh (after a reboot, or jot kill): what `jot restore`
/// opens, whatever has been saved over session.toml since.
pub fn last_session_path() -> PathBuf {
    state_dir().join("session.last.toml")
}

/// The session saved, kept apart (last_session_path) as a session starts
/// afresh, before anything this one does is saved over it. One with no
/// workspaces is not kept: the one kept before stays.
pub fn keep_last_session() {
    let from = state_dir().join("session.toml");
    let worth = std::fs::read_to_string(&from).ok().and_then(|t| toml::from_str::<Session>(&t).ok()).is_some_and(|s| !s.workspaces.is_empty());
    if worth {
        let _ = std::fs::copy(&from, last_session_path());
    }
}

pub fn session_saved_at() -> Option<std::time::SystemTime> {
    std::fs::metadata(state_dir().join("session.toml")).and_then(|m| m.modified()).ok()
}

/// Which panes a layout makes are empty space, in the order it makes them.
pub fn empty_in_order(spec: &Spec) -> Vec<bool> {
    match spec {
        Spec::Command(_) => vec![false],
        Spec::Pane { empty, .. } => vec![*empty],
        Spec::Across { v: kids, .. } | Spec::Down { h: kids, .. } => {
            if kids.is_empty() {
                vec![false]
            } else {
                kids.iter().flat_map(empty_in_order).collect()
            }
        }
    }
}

/// How the window's sidebar was left: shown or tucked away, how wide, and
/// how much of its height the workspaces were given (dragged; None, as
/// many as fit in two fifths).
pub fn load_sidebar() -> (bool, f32, Option<f32>) {
    let text = std::fs::read_to_string(state_dir().join("sidebar")).unwrap_or_default();
    let mut words = text.split_whitespace();
    let open = words.next().map_or(true, |w| w != "hidden");
    let width = words.next().and_then(|w| w.parse().ok()).unwrap_or(240.0);
    let split = words.next().and_then(|w| w.parse::<f32>().ok()).filter(|f| (0.0..=1.0).contains(f));
    (open, width, split)
}

pub fn save_sidebar(open: bool, width: f32, split: Option<f32>) {
    let _ = std::fs::create_dir_all(state_dir());
    let split = split.map(|f| format!(" {f:.3}")).unwrap_or_default();
    let _ = std::fs::write(state_dir().join("sidebar"), format!("{} {width:.0}{split}\n", if open { "shown" } else { "hidden" }));
}

/// The session's names of a layout's panes on its own machine (those it
/// names, and on no other machine), in order.
pub fn ids_in_order(spec: &Spec) -> Vec<u64> {
    match spec {
        Spec::Command(_) => Vec::new(),
        Spec::Pane { id, host, .. } => id.filter(|_| host.is_none()).into_iter().collect(),
        Spec::Across { v: kids, .. } | Spec::Down { h: kids, .. } => kids.iter().flat_map(ids_in_order).collect(),
    }
}

/// A machine jot connects to, as config.toml's [[machine]] says it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MachineSpec {
    /// As ssh knows it: a Host in ~/.ssh/config, or user@host.
    pub host: String,
    /// As jot shows it, when not the host.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Where files sent to it are saved; ~/Downloads when not said.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub downloads: Option<String>,
    /// Where a file dropped on a pane of it is put; DROP_FOLDER when not said.
    #[serde(default, rename = "drop-folder", skip_serializing_if = "Option::is_none")]
    pub drop_folder: Option<String>,
    /// Its badge's color, a name of theme::ACCENTS or #RRGGBB; one picked
    /// by its host's name when not said (theme::machine_tint).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// Its badge's mark, a name of app::machines::MACHINE_ICONS ("server",
    /// "cloud", …); Solar's server when not said.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// "start": connected when jot starts (the default); "use": when first
    /// used.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connect: Option<String>,
}

impl MachineSpec {
    pub fn new(host: &str) -> MachineSpec {
        MachineSpec { host: host.to_string(), ..Default::default() }
    }

    pub fn shown(&self) -> &str {
        self.name.as_deref().filter(|n| !n.trim().is_empty()).unwrap_or(&self.host)
    }

    pub fn downloads(&self) -> &str {
        self.downloads.as_deref().filter(|d| !d.trim().is_empty()).unwrap_or("~/Downloads")
    }

    pub fn drop_folder(&self) -> &str {
        self.drop_folder.as_deref().filter(|d| !d.trim().is_empty()).unwrap_or(DROP_FOLDER)
    }

    pub fn on_start(&self) -> bool {
        self.connect.as_deref() != Some("use")
    }

    /// Its [[machine]] block, as written in config.toml.
    fn block(&self) -> String {
        let q = |s: &str| format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""));
        let mut out = String::from("[[machine]]\n");
        if let Some(n) = self.name.as_deref().filter(|n| !n.trim().is_empty() && *n != self.host) {
            out += &format!("name = {}\n", q(n));
        }
        out += &format!("host = {}\n", q(&self.host));
        if let Some(d) = self.downloads.as_deref().filter(|d| !d.trim().is_empty() && *d != "~/Downloads") {
            out += &format!("downloads = {}\n", q(d));
        }
        if let Some(d) = self.drop_folder.as_deref().filter(|d| !d.trim().is_empty() && *d != DROP_FOLDER) {
            out += &format!("drop-folder = {}\n", q(d));
        }
        if let Some(c) = self.color.as_deref().filter(|c| !c.trim().is_empty()) {
            out += &format!("color = {}\n", q(c));
        }
        if let Some(i) = self.icon.as_deref().filter(|i| !i.trim().is_empty() && *i != "server") {
            out += &format!("icon = {}\n", q(i));
        }
        if !self.on_start() {
            out += "connect = \"use\"\n";
        }
        out
    }
}

/// `text` (config.toml) with its [[machine]] blocks made `specs`: the old
/// blocks taken out, the new written where the first was (else at the
/// end); the rest of the file, comments and all, as it was.
pub fn with_machines(text: &str, specs: &[MachineSpec]) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let mut out: Vec<String> = Vec::new();
    let mut at: Option<usize> = None;
    let mut i = 0;
    while i < lines.len() {
        if lines[i].trim() == "[[machine]]" {
            at.get_or_insert(out.len());
            i += 1;
            // Its keys, up to the next table; the comments and blank lines
            // just before that table stay with it.
            let mut end = i;
            while end < lines.len() && !lines[end].trim_start().starts_with('[') {
                end += 1;
            }
            let mut keep = end;
            while keep > i && (lines[keep - 1].trim().is_empty() || lines[keep - 1].trim_start().starts_with('#')) {
                keep -= 1;
            }
            out.extend(lines[keep..end].iter().map(|l| l.to_string()));
            i = end;
            continue;
        }
        out.push(lines[i].to_string());
        i += 1;
    }
    let blocks: Vec<String> = specs.iter().map(MachineSpec::block).collect();
    let insert = blocks.join("\n");
    match at {
        Some(p) => {
            out.insert(p, insert.trim_end().to_string());
            if p + 1 < out.len() && !out[p + 1].trim().is_empty() {
                out.insert(p + 1, String::new());
            }
        }
        None if !blocks.is_empty() => {
            while out.last().is_some_and(|l| l.trim().is_empty()) {
                out.pop();
            }
            out.push(String::new());
            out.push(insert.trim_end().to_string());
        }
        None => {}
    }
    let mut text = out.join("\n");
    // No blocks left where they were: the blank line they leave, once.
    while text.contains("\n\n\n") {
        text = text.replace("\n\n\n", "\n\n");
    }
    text.trim_end().to_string() + "\n"
}

/// Writes the machines into config.toml, in place.
pub fn save_machines(specs: &[MachineSpec]) {
    let text = std::fs::read_to_string(config_path()).unwrap_or_else(|_| CONFIG.to_string());
    write_config(&with_machines(&text, specs));
}

/// Writes a workspace's agents into config.toml (see with_agents).
pub fn save_agents(folder: &str, name: &str, agents: Option<&[String]>) {
    let text = std::fs::read_to_string(config_path()).unwrap_or_else(|_| CONFIG.to_string());
    write_config(&with_agents(&text, folder, name, agents));
}

/// config.toml written whole, at once. A link (to a dotfiles repository)
/// stays one: what it leads to is written.
fn write_config(text: &str) {
    let path = config_path();
    let _ = std::fs::create_dir_all(config_dir());
    let path = std::fs::canonicalize(&path).unwrap_or(path);
    let tmp = path.with_extension("toml.tmp");
    if std::fs::write(&tmp, text).is_ok() {
        let _ = std::fs::rename(tmp, path);
    }
}

/// `text` (config.toml) with the [[workspace]] in `folder` having `agents`:
/// its line changed, else a block for it at the end. None: no longer always
/// open, its block taken out, or only that line when it says more than its
/// name and folder. The rest of the file as it was.
pub fn with_agents(text: &str, folder: &str, name: &str, agents: Option<&[String]>) -> String {
    let q = |s: &str| format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""));
    let line = agents.map(|a| format!("agents = [{}]", a.iter().map(|a| q(a)).collect::<Vec<_>>().join(", ")));
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    let head = |l: &str| l.split('#').next().unwrap_or("").trim() == "[[workspace]]";
    let same = |cwd: &str| crate::keep::clean(&expand(cwd)) == crate::keep::clean(&expand(folder));
    let at = (0..lines.len()).filter(|&i| head(&lines[i])).find_map(|i| {
        // Up to the next table, less the comments and blank lines over it.
        let mut end = (i + 1..lines.len()).find(|&j| lines[j].starts_with('[')).unwrap_or(lines.len());
        while end > i + 1 && (lines[end - 1].trim().is_empty() || lines[end - 1].trim_start().starts_with('#')) {
            end -= 1;
        }
        let own: toml::Table = toml::from_str(&lines[i + 1..end].join("\n")).ok()?;
        let here = own.get("cwd").and_then(|c| c.as_str()).is_some_and(same);
        // A table of its own after it ([workspace.layout]): more to it.
        let sub = lines[end..].iter().find(|l| l.starts_with('[')).is_some_and(|l| l.starts_with("[workspace."));
        here.then(|| (i, end, sub || own.keys().any(|k| !["name", "cwd", "agents"].contains(&k.as_str()))))
    });
    match (at, line) {
        (None, None) => return text.to_string(),
        (None, Some(line)) => {
            while lines.last().is_some_and(|l| l.trim().is_empty()) {
                lines.pop();
            }
            lines.extend([String::new(), "[[workspace]]".into(), format!("name = {}", q(name)), format!("cwd = {}", q(folder)), line]);
        }
        (Some((i, end, false)), None) => {
            lines.drain(i..end);
            while i > 0 && i < lines.len() && lines[i].trim().is_empty() && lines[i - 1].trim().is_empty() {
                lines.remove(i);
            }
        }
        (Some((i, end, _)), line) => {
            let was = (i + 1..end).find(|&j| lines[j].trim_start().strip_prefix("agents").is_some_and(|r| r.trim_start().starts_with('=')));
            let put = match was {
                Some(j) => {
                    // Written over several lines, it ends where it can be read.
                    let last = (j..end).find(|&e| toml::from_str::<toml::Table>(&lines[j..=e].join("\n")).is_ok()).unwrap_or(j);
                    lines.drain(j..=last);
                    j
                }
                None => end,
            };
            if let Some(line) = line {
                lines.insert(put, line);
            }
        }
    }
    lines.join("\n").trim_end().to_string() + "\n"
}

/// The machines the sidebar kept before config.toml had them (a host a
/// line in the state folder): read once, the file then renamed so it is
/// not read again.
pub fn take_old_machines() -> Vec<String> {
    let old = state_dir().join("machines");
    let Ok(text) = std::fs::read_to_string(&old) else { return Vec::new() };
    let _ = std::fs::rename(&old, state_dir().join("machines.moved-to-config"));
    text.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect()
}

#[cfg(test)]
mod machine_tests {
    use super::{with_machines, MachineSpec};

    #[test]
    fn a_workspace_s_agents_are_written_in_place_the_rest_kept() {
        let has = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let keeps = |t: &str| crate::keep::of(&toml::from_str::<super::Config>(t).unwrap().workspaces);
        let text = "font-size = 14\n\n# mine\n[[workspace]]\nname = \"big\"\ncwd = \"~/big\"\npanes = [\"\", \"\"]\n\n# the machines\n[[machine]]\nhost = \"s\"\n";
        // One not there: at the end.
        let a = super::with_agents(text, "~/flick", "flick", Some(&has(&["claude", "agy"])));
        assert_eq!(a, format!("{text}\n[[workspace]]\nname = \"flick\"\ncwd = \"~/flick\"\nagents = [\"claude\", \"agy\"]\n"));
        assert_eq!(keeps(&a).len(), 1);
        // Changed, also when written by hand over a few lines.
        let hand = a.replace("[\"claude\", \"agy\"]", "[\n  \"claude\", # it\n  \"agy\",\n]");
        let b = super::with_agents(&hand, "~/flick/", "flick", Some(&has(&["agy"])));
        assert!(b.ends_with("cwd = \"~/flick\"\nagents = [\"agy\"]\n"), "{b}");
        // Gone with its block, the file as it was.
        assert_eq!(super::with_agents(&b, "~/flick", "flick", None), text);
        // One that says more keeps the rest of what it says.
        let c = super::with_agents(text, "~/big", "big", Some(&[]));
        assert!(c.contains("panes = [\"\", \"\"]\nagents = []\n\n# the machines"), "{c}");
        assert!(keeps(&c)[0].agents.is_empty());
        assert_eq!(super::with_agents(&c, "~/big", "big", None), text);
    }

    #[test]
    fn machines_are_written_in_place_comments_kept() {
        let text = "# jot's settings\nfont-size = 14\n\n# a trigger\n[[trigger]]\npattern = \"x\"\naction = \"toast\"\n";
        let one = vec![MachineSpec::new("skyfall")];
        let a = with_machines(text, &one);
        assert!(a.starts_with("# jot's settings\nfont-size = 14\n"), "{a}");
        assert!(a.contains("# a trigger\n[[trigger]]"), "{a}");
        assert!(a.ends_with("\n[[machine]]\nhost = \"skyfall\"\n"), "{a}");
        // Written again with two: in the same place, the rest as it was.
        let two = vec![MachineSpec { name: Some("Sky".into()), downloads: Some("~/in".into()), ..MachineSpec::new("skyfall") }, MachineSpec { connect: Some("use".into()), ..MachineSpec::new("jj@cinder") }];
        let b = with_machines(&a, &two);
        assert!(b.contains("[[machine]]\nname = \"Sky\"\nhost = \"skyfall\"\ndownloads = \"~/in\"\n\n[[machine]]\nhost = \"jj@cinder\"\nconnect = \"use\"\n"), "{b}");
        // A drop folder of its own is written; the usual one is not.
        let own = MachineSpec { drop_folder: Some("~/drops".into()), ..MachineSpec::new("skyfall") };
        assert!(own.block().contains("drop-folder = \"~/drops\"\n"), "{}", own.block());
        let usual = MachineSpec { drop_folder: Some(super::DROP_FOLDER.into()), ..MachineSpec::new("skyfall") };
        assert!(!usual.block().contains("drop-folder"));
        assert_eq!(MachineSpec::new("x").drop_folder(), "~/.cache/jot/drop");
        let read: super::Config = toml::from_str("drop-folder = \"~/d\"\n[[machine]]\nhost = \"s\"\ndrop-folder = \"/tmp/x\"\n").unwrap();
        assert_eq!((read.drop_folder.as_str(), read.machine[0].drop_folder()), ("~/d", "/tmp/x"));
        assert_eq!(b.matches("[[machine]]").count(), 2);
        assert!(b.contains("# a trigger\n[[trigger]]"));
        // Parsed back as written.
        #[derive(serde::Deserialize)]
        struct C {
            machine: Vec<MachineSpec>,
        }
        let c: C = toml::from_str(&b).unwrap();
        assert_eq!(c.machine, two);
        // All taken out: no blocks, nothing else lost.
        let none = with_machines(&b, &[]);
        assert!(!none.contains("[[machine]]"), "{none}");
        assert!(none.contains("font-size = 14") && none.contains("[[trigger]]"), "{none}");
    }

    #[test]
    fn a_machine_between_tables_keeps_the_comment_of_the_next() {
        let text = "[[machine]]\nhost = \"a\"\n\n# the next one\n[[trigger]]\npattern = \"y\"\naction = \"toast\"\n";
        let out = with_machines(text, &[MachineSpec::new("b")]);
        assert!(out.starts_with("[[machine]]\nhost = \"b\"\n\n# the next one\n[[trigger]]"), "{out}");
    }
}

/// `path` as it is asked for when what is there now is wanted: a browser's
/// jot answers for its own files with what it last heard (web/std's
/// known.rs), which after another window's write is the file before it. Under
/// this name, which is the same file, it asks, and waits.
pub fn now(path: &Path) -> PathBuf {
    PathBuf::from(format!("/{}", path.display()))
}

/// Names given to terminals (/rename, or the sidebar's Rename), one a line:
/// the machine (empty for this one), its terminal's name in that machine's
/// session, and the name, split by tabs.
pub fn load_term_names() -> Vec<(String, u64, String)> {
    names_in(&state_dir().join("names"))
}

fn names_in(path: &Path) -> Vec<(String, u64, String)> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let mut f = l.splitn(3, '\t');
            let host = f.next()?.to_string();
            let sid = f.next()?.parse().ok()?;
            let name = f.next()?.to_string();
            (!name.is_empty()).then_some((host, sid, name))
        })
        .collect()
}

/// Reads `names` only if its modification timestamp changed since `last_mtime`.
/// Avoids periodic file reads and parsing when no window has renamed a terminal.
pub fn load_term_names_if_changed(last_mtime: &mut Option<std::time::SystemTime>) -> Option<Vec<(String, u64, String)>> {
    let path = state_dir().join("names");
    let mtime = std::fs::metadata(&path).ok().and_then(|m| m.modified().ok());
    if mtime == *last_mtime {
        return None;
    }
    *last_mtime = mtime;
    Some(names_in(&now(&path)))
}

pub fn save_term_names(names: &[(String, u64, String)]) {
    let _ = std::fs::create_dir_all(state_dir());
    let _ = std::fs::write(state_dir().join("names"), names.iter().map(|(h, s, n)| format!("{h}\t{s}\t{}\n", n.replace(['\t', '\n'], " "))).collect::<String>());
}

/// The main window as it was left: where, how large (in pixels, its size
/// before it was maximized when it is), whether maximized, and the font
/// size Ctrl = and Ctrl - had made it; opened so again.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct WindowState {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
    pub maximized: bool,
    pub font_size: f32,
}

pub fn load_window() -> Option<WindowState> {
    let text = std::fs::read_to_string(state_dir().join("window")).ok()?;
    let mut w = text.split_whitespace();
    let mut next = || w.next();
    let (x, y, width, height) = (next()?.parse().ok()?, next()?.parse().ok()?, next()?.parse().ok()?, next()?.parse().ok()?);
    let maximized = next()? == "maximized";
    let font_size = next()?.parse().ok()?;
    (width > 0 && height > 0).then_some(WindowState { x, y, w: width, h: height, maximized, font_size })
}

pub fn save_window(s: &WindowState) {
    let _ = std::fs::create_dir_all(state_dir());
    let _ = std::fs::write(state_dir().join("window"), format!("{} {} {} {} {} {}\n", s.x, s.y, s.w, s.h, if s.maximized { "maximized" } else { "normal" }, s.font_size));
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

/// The machines whose terminals the sidebar folds away, one a line (an
/// empty line: this one).
pub fn load_folded() -> std::collections::HashSet<String> {
    std::fs::read_to_string(state_dir().join("sidebar-folded")).map(|t| t.lines().map(str::to_string).collect()).unwrap_or_default()
}

pub fn save_folded(hosts: &std::collections::HashSet<String>) {
    let _ = std::fs::create_dir_all(state_dir());
    let mut lines: Vec<&str> = hosts.iter().map(String::as_str).collect();
    lines.sort();
    let _ = std::fs::write(state_dir().join("sidebar-folded"), lines.iter().map(|h| format!("{h}\n")).collect::<String>());
}

/// Each part's share of a split of `n`, in thousandths that add up to a
/// thousand: the same again from what was written, so that windows telling
/// theirs to one another settle. Equal, when they cannot be told.
pub fn shares(sizes: &[f32], n: usize) -> Vec<i32> {
    let total: f32 = sizes.iter().sum();
    let told = sizes.len() == n && total > 0.0 && sizes.iter().all(|s| *s > 0.0);
    let of = |i: usize| if told { sizes[i] / total } else { 1.0 / n as f32 };
    let mut out: Vec<i32> = (0..n).map(|i| (of(i) * 1000.0).round() as i32).collect();
    // What rounding added or took, from the largest.
    let over = out.iter().sum::<i32>() - 1000;
    if let Some(big) = out.iter_mut().max() {
        *big -= over;
    }
    out
}

/// A layout's shape, with where the lines between its panes are: what
/// windows sharing it keep the same. Not the folders and commands
/// (which change as they are used).
fn sized_shape(spec: &Spec) -> String {
    let split = |way: char, kids: &[Spec], sizes: &[f32]| format!("{way}{:?}({})", shares(sizes, kids.len()), kids.iter().map(sized_shape).collect::<Vec<_>>().join(","));
    match spec {
        Spec::Across { v, sizes } => split('a', v, sizes),
        Spec::Down { h, sizes } => split('d', h, sizes),
        _ => shape(spec),
    }
}

/// How a layout is split: which way each split goes and the terminals in
/// it, in order, and nothing else of it.
pub fn shape(spec: &Spec) -> String {
    match spec {
        Spec::Command(c) => format!("c{c:?}"),
        Spec::Pane { id, empty, host, .. } => format!("p{}{}{}", host.as_deref().map_or(String::new(), |h| format!("{h}:")), id.map_or(String::from("-"), |i| i.to_string()), if *empty { "e" } else { "" }),
        Spec::Across { v, .. } => format!("a({})", v.iter().map(shape).collect::<Vec<_>>().join(",")),
        Spec::Down { h, .. } => format!("d({})", h.iter().map(shape).collect::<Vec<_>>().join(",")),
    }
}

impl WorkspaceSpec {
    /// What windows sharing it keep the same: the layout's shape and
    /// sizes, its name, accent and theme, and the shape it was saved as.
    pub fn shared_shape(&self) -> String {
        format!("{}|{:?}|{:?}|{}|{}|{:?}", self.name, self.accent, self.theme, self.layout.as_ref().map(sized_shape).unwrap_or_default(), self.saved.as_ref().map(shape).unwrap_or_default(), self.roamer)
    }

    /// Whether the session it is written for shares it: its home (it was
    /// made there), with an id and a terminal in it, on any machine.
    pub fn shareable(&self) -> bool {
        self.id.is_some() && self.home.is_none() && self.host.is_none() && self.layout.as_ref().is_some_and(|l| !panes_in_order(l).is_empty())
    }
}

/// Every terminal a layout has, in order, with the machine it is on (None:
/// the session's own), empty space and all.
pub fn panes_in_order(spec: &Spec) -> Vec<(Option<String>, u64)> {
    match spec {
        Spec::Command(_) => Vec::new(),
        Spec::Pane { id, host, .. } => id.map(|i| (host.clone(), i)).into_iter().collect(),
        Spec::Across { v: kids, .. } | Spec::Down { h: kids, .. } => kids.iter().flat_map(panes_in_order).collect(),
    }
}

#[cfg(test)]
mod sharing_tests {
    use super::*;

    #[test]
    fn shares_written_and_read_again_are_the_same() {
        for sizes in [vec![1.0 / 3.0; 3], vec![0.5005, 0.24975, 0.24975], vec![0.123456, 0.3, 0.576544], vec![2.0, 1.0, 1.0], vec![0.05; 20]] {
            let once = shares(&sizes, sizes.len());
            assert_eq!(once.iter().sum::<i32>(), 1000, "{sizes:?}");
            let written: Vec<f32> = once.iter().map(|s| *s as f32 / 1000.0).collect();
            assert_eq!(shares(&written, written.len()), once, "{sizes:?}");
        }
        assert_eq!(shares(&[], 2), [500, 500]);
    }

    fn pane(host: Option<&str>, id: u64) -> Spec {
        Spec::Pane { cmd: String::new(), cwd: None, empty: false, id: Some(id), host: host.map(str::to_string), key: None }
    }

    #[test]
    fn a_shape_tells_machines_apart() {
        let here = Spec::Across { v: vec![pane(None, 5), pane(None, 6)], sizes: vec![] };
        let there = Spec::Across { v: vec![pane(None, 5), pane(Some("skyfall"), 6)], sizes: vec![] };
        assert_ne!(shape(&here), shape(&there), "terminal 6 here and on skyfall are two terminals");
    }

    #[test]
    fn a_shape_is_not_its_sizes() {
        let a = Spec::Down { h: vec![pane(None, 1), pane(None, 2)], sizes: vec![0.5, 0.5] };
        let b = Spec::Down { h: vec![pane(None, 1), pane(None, 2)], sizes: vec![0.8, 0.2] };
        assert_eq!(shape(&a), shape(&b));
    }

    #[test]
    fn what_a_session_shares() {
        let ws = |id: Option<u64>, home: Option<&str>, layout: Option<Spec>| WorkspaceSpec { id, home: home.map(str::to_string), layout, ..Default::default() };
        assert!(ws(Some(1), None, Some(pane(None, 1))).shareable());
        assert!(ws(Some(1), None, Some(pane(Some("skyfall"), 1))).shareable(), "mixing machines, or all another's");
        assert!(!ws(None, None, Some(pane(None, 1))).shareable(), "a jot before sharing: no id");
        assert!(!ws(Some(1), Some("skyfall"), Some(pane(None, 1))).shareable(), "another machine is its home");
        assert!(!ws(Some(1), None, None).shareable(), "nothing in it");
    }

    #[test]
    fn its_terminals_with_their_machines() {
        let l = Spec::Across { v: vec![pane(None, 1), Spec::Down { h: vec![pane(Some("sky"), 2), pane(None, 3)], sizes: vec![] }], sizes: vec![] };
        assert_eq!(panes_in_order(&l), vec![(None, 1), (Some("sky".into()), 2), (None, 3)]);
    }

    #[test]
    fn an_older_jot_reads_a_shared_workspace() {
        // The fields sharing added are skipped by a jot that does not know
        // them, and default when missing.
        let old = "name = \"w\"\n[layout]\ncmd = \"\"\nid = 3\n";
        let w: WorkspaceSpec = toml::from_str(old).unwrap();
        assert_eq!((w.id, w.rev, w.home), (None, None, None));
    }

    #[test]
    fn a_saved_pane_s_key_starts_it_again() {
        let text = "name = \"w\"\n[layout]\nv = [ { cmd = \"\", id = 3, key = \"0123456789abcdef\" }, { cmd = \"\", id = 4 } ]\n";
        let w: WorkspaceSpec = toml::from_str(text).unwrap();
        let mut keys = Vec::new();
        w.build(&mut |s: Start| {
            keys.push(s.key);
            keys.len() as PaneId
        });
        assert_eq!(keys, vec![Some("0123456789abcdef".to_string()), None]);
    }
}

/// A quake window's side not set by hand (see Config::quake_left).
pub fn unset_side() -> f32 {
    -1.0
}

/// The quake window's font size, as Ctrl = and Ctrl - left it (it keeps no
/// window state of its own: where it shows is its settings').
pub fn load_quake_font() -> Option<f32> {
    std::fs::read_to_string(state_dir().join("quake-font")).ok()?.trim().parse().ok()
}

pub fn save_quake_font(size: f32) {
    let _ = std::fs::create_dir_all(state_dir());
    let _ = std::fs::write(state_dir().join("quake-font"), format!("{size}\n"));
}
