//! A chip's own menu ("jot: chip menus" canvas): right clicked on a path,
//! a link, a hash or a colour, its menu, not the pane's. A row at its top
//! says what it is (its name; the kind, its size, a video's length); the
//! rows are what can be done with that kind of thing, one level of
//! submenus, each submenu row showing the value it copies dim at its right.
//!
//!   File     Copy · Copy contents · Copy as › · Insert path ─ Show in folder ·
//!            Send to ›
//!   Folder   Open in a pane · cd here · New workspace here ─ Copy ·
//!            Copy as › · Insert path ─ Show in folder
//!   Link     Open in browser · Show QR code ─ Copy · (a picture's: Copy image,
//!            fetched) · Copy as › · Insert link
//!   Server   Open in browser · Show QR code ─ Copy · Copy as ›
//!   Picture  Preview · Open in jog · Open with › ─ Copy · Copy image · Copy as › ·
//!            Insert path ─ Show in folder · Send to ›
//!   Video    Play in jog · Show frames · Save as GIF ─ Copy · Copy frame ·
//!            Copy as › · Insert path ─ Show in folder · Send to ›
//!   Commit   Copy · Copy as › Short hash, Full hash, Subject
//!   Colour   Copy · Copy as rgb() · Copy as hsl()
//!
//! What needs a program not there (jog, ffmpeg, xclip, curl, git, gio) is left
//! out; so is what needs the file here, for a path on another machine.
//! The picture, the frames and the QR code are shown in a panel over the
//! window (`Panel`), gone with a click or a key.

use super::card::{media_of, Media, Pic};
use super::links::{Link, Target, Token};
use super::overlay::{Menu, MenuHead};
use super::*;
use crate::palette::{Action, ChipDo, Item};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Whether a picture here can be put on the clipboard (a PNG as it is, else
/// made one with ffmpeg).
pub(super) fn copies_image(path: &Path) -> bool {
    image_clipper().is_some() && (is_png(&path.display().to_string()) || ffmpeg())
}

/// What kind of thing a chip is, for its menu.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Kind {
    File,
    Folder,
    Picture,
    Video,
    Link,
    /// A link to a server on this machine (localhost, 127.0.0.1, 0.0.0.0).
    Server,
    Commit,
    Color,
    /// A size, a UUID, a version...: copied, nothing more.
    Text,
}

/// All a chip's menu is made from, found first so making it is plain.
#[derive(Clone, Debug, Default)]
pub(super) struct Facts {
    pub kind: Option<Kind>,
    pub pane: PaneId,
    /// The machine the thing is on (the pane's), 0 this computer.
    pub machine: usize,
    /// The link, the hash, the colour as written; a path in full.
    pub text: String,
    pub path: Option<PathBuf>,
    pub cwd: Option<PathBuf>,
    pub head: Option<MenuHead>,
    pub jog: bool,
    pub ffmpeg: bool,
    /// A picture can be put on the clipboard (xclip, wl-copy).
    pub clip_image: bool,
    /// This computer's address on its network, for a server's link.
    pub lan: Option<String>,
    /// A commit's whole hash, and its subject.
    pub full_hash: Option<String>,
    pub subject: Option<String>,
    /// A colour: its value and alpha.
    pub color: Option<(u32, u8)>,
    /// Send to ›'s rows (transfers.rs), and the programs that open a
    /// picture (Open with ›).
    pub send: Vec<Option<Item>>,
    pub open_with: Vec<Option<Item>>,
    /// A server's chip in a pane's header, which a click opens (not copies).
    pub port_chip: bool,
    /// The machine's host as ssh knows it, another machine's: for its
    /// host:path, as scp and rsync write one.
    pub host: Option<String>,
    /// Copy as › ends in Edit…: the prompt-chips setting is on.
    pub edit: bool,
    /// A link to a picture (its path ends .png, .jpg…), and curl to fetch it.
    pub image_url: bool,
    pub curl: bool,
}

fn row(label: &str, hint: &str, d: ChipDo) -> Option<Item> {
    Some(Item { label: label.into(), hint: hint.into(), action: Action::Chip(d) })
}

/// `path` as written from `cwd`: under it without it ("src/a.rs"), the
/// folder itself ".", near it with ".." ("../b/c.rs"); with only the root
/// in common, in full.
pub(super) fn relative_path(path: &Path, cwd: &Path) -> String {
    let p: Vec<_> = path.components().collect();
    let c: Vec<_> = cwd.components().collect();
    let common = p.iter().zip(&c).take_while(|(a, b)| a == b).count();
    if common <= 1 {
        return path.display().to_string();
    }
    let mut parts: Vec<String> = vec!["..".to_string(); c.len() - common];
    parts.extend(p[common..].iter().map(|x| x.as_os_str().to_string_lossy().into_owned()));
    if parts.is_empty() {
        ".".into()
    } else {
        parts.join("/")
    }
}

/// A link to a server on this machine: its port (80 when not said).
pub(super) fn local_server(url: &str) -> Option<u16> {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let hostport = rest.split(['/', '?', '#']).next()?;
    let (host, port) = match hostport.strip_prefix('[') {
        Some(v6) => {
            let (h, after) = v6.split_once(']')?;
            (h, after.strip_prefix(':'))
        }
        None => match hostport.rsplit_once(':') {
            Some((h, p)) => (h, Some(p)),
            None => (hostport, None),
        },
    };
    if !matches!(host, "localhost" | "127.0.0.1" | "0.0.0.0" | "::1" | "::") {
        return None;
    }
    match port {
        Some(p) => p.parse().ok(),
        None => Some(if url.starts_with("https") { 443 } else { 80 }),
    }
}

/// The link with its host made this computer's address on the network
/// (for a phone to open).
pub(super) fn with_host(url: &str, ip: &str) -> String {
    let (scheme, rest) = url.split_once("://").unwrap_or(("http", url));
    let cut = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (hostport, tail) = rest.split_at(cut);
    let port = if hostport.starts_with('[') { hostport.rsplit_once("]:").map(|(_, p)| p) } else { hostport.rsplit_once(':').map(|(_, p)| p) };
    match port {
        Some(p) => format!("{scheme}://{ip}:{p}{tail}"),
        None => format!("{scheme}://{ip}{tail}"),
    }
}

/// A link written as Markdown: its text the link without its scheme.
pub(super) fn markdown_link(url: &str) -> String {
    let shown = url.split_once("://").map_or(url, |(_, r)| r).trim_end_matches('/');
    format!("[{shown}]({url})")
}

/// Seconds as a video's length: 0:07, 3:25, 1:02:03.
pub(super) fn length(secs: f64) -> String {
    let s = secs.round() as u64;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

/// The menu for a chip: its rows and its submenus.
pub(super) fn build(f: &Facts) -> (Vec<Option<Item>>, Vec<Vec<Option<Item>>>) {
    let mut items: Vec<Option<Item>> = Vec::new();
    let mut kids: Vec<Vec<Option<Item>>> = Vec::new();
    let mut sub = |label: &str, rows: Vec<Option<Item>>, items: &mut Vec<Option<Item>>| {
        if rows.iter().any(Option::is_some) {
            items.push(Some(Item { label: label.into(), hint: "›".into(), action: Action::Submenu(kids.len()) }));
            kids.push(rows);
        }
    };
    let here = f.machine == 0;
    let Some(kind) = f.kind else { return (items, kids) };
    match kind {
        Kind::File | Kind::Folder | Kind::Picture | Kind::Video => {
            let Some(path) = f.path.clone() else { return (items, kids) };
            let full = path.display().to_string();
            let rel = f.cwd.as_ref().map(|c| relative_path(&path, c)).unwrap_or_else(|| full.clone());
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| full.clone());
            let parent = path.parent().map(|p| p.display().to_string()).unwrap_or_default();
            let parent_dir = path.parent().map(Path::to_path_buf).unwrap_or_else(|| path.clone());
            let mut forms = vec![row("Full path", &full, ChipDo::Copy(full.clone())), row("Relative path", &rel, ChipDo::Copy(rel.clone())), row("Name", &name, ChipDo::Copy(name.clone())), if parent.is_empty() { None } else { row("Parent folder", &parent, ChipDo::Copy(parent.clone())) }];
            // What it is for, first: a folder's panes, a picture's and a
            // video's viewers.
            match kind {
                // (A pane or a workspace is opened on jot's own machines only.)
                Kind::Folder if f.machine == super::away::ELSEWHERE => items.extend([row("cd here", "", ChipDo::Cd(f.pane, path.clone())), None]),
                Kind::Folder => items.extend([row("Open in a pane", "", ChipDo::OpenPane(f.machine, path.clone())), row("cd here", "", ChipDo::Cd(f.pane, path.clone())), row("New workspace here", "", ChipDo::NewWorkspace(f.machine, path.clone())), None]),
                Kind::Picture if here => {
                    items.push(row("Preview", "", ChipDo::Preview(path.clone())));
                    if f.jog {
                        items.push(row("Open in jog", "", ChipDo::OpenJog(path.clone())));
                    }
                    sub("Open with", f.open_with.clone(), &mut items);
                    items.push(None);
                }
                Kind::Video if here => {
                    if f.jog {
                        items.push(row("Play in jog", "", ChipDo::OpenJog(path.clone())));
                    }
                    if f.ffmpeg {
                        items.push(row("Show frames", "", ChipDo::Frames(path.clone())));
                        items.push(row("Save as GIF", "", ChipDo::Gif(path.clone())));
                    }
                    items.push(None);
                }
                _ => {}
            }
            items.push(row("Copy", "click", ChipDo::Copy(full.clone())));
            // The thing itself on the clipboard: here at once, from another of
            // jot's machines once it is fetched (transfers.rs).
            if f.machine != super::away::ELSEWHERE {
                items.push(row("Copy file", "", ChipDo::CopyFile(f.machine, path.clone())));
            }
            // The thing itself, right under its name, not in Copy as ›: a
            // picture (a PNG as it is, else made one with ffmpeg), a
            // video's frame, a file's text.
            match kind {
                Kind::Picture if here && f.clip_image && (is_png(&full) || f.ffmpeg) => items.push(row("Copy image", "", ChipDo::CopyImage(path.clone()))),
                Kind::Video if here && f.clip_image && f.ffmpeg => items.push(row("Copy frame", "", ChipDo::CopyFrame(path.clone()))),
                Kind::File if here => items.push(row("Copy contents", "", ChipDo::CopyContents(path.clone()))),
                Kind::File if f.machine != super::away::ELSEWHERE => items.push(row("Copy contents", "", ChipDo::CopyContentsFrom(f.machine, path.clone()))),
                _ => {}
            }
            // As scp and rsync write a path on another machine.
            if let Some(h) = f.host.as_ref().filter(|_| !here) {
                let at = format!("{h}:{full}");
                forms.push(row(&format!("{h}:path"), &at, ChipDo::Copy(at.clone())));
            }
            // Last, the path in a flyout to change before it is copied.
            if f.edit {
                forms.extend([None, row("Edit…", "", ChipDo::Edit(f.pane, full.clone()))]);
            }
            sub("Copy as", forms, &mut items);
            items.push(row("Insert path", "", ChipDo::Insert(f.pane, rel.clone())));
            if !here && f.machine != super::away::ELSEWHERE && kind != Kind::Folder {
                items.push(row("Download", "~/Downloads", ChipDo::Download(f.machine, path.clone())));
            }
            items.push(None);
            // A folder here is shown as itself; on another machine it is
            // a pane there (Open in a pane).
            if kind != Kind::Folder && f.machine != super::away::ELSEWHERE {
                items.push(row("Show in folder", "", ChipDo::ShowInFolder(f.machine, parent_dir)));
            } else if here {
                items.push(row("Show in folder", "", ChipDo::ShowInFolder(0, path.clone())));
            }
            if kind != Kind::Folder {
                sub("Send to", f.send.clone(), &mut items);
            }
        }
        Kind::Link => {
            let url = f.text.clone();
            items.extend([row("Open in browser", "", ChipDo::Open(url.clone())), row("Show QR code", "", ChipDo::Qr(url.clone())), None, row("Copy", "click", ChipDo::Copy(url.clone()))]);
            // A link to a picture: the picture itself, fetched (curl).
            if f.image_url && f.clip_image && f.curl && (is_png(url_path(&url)) || f.ffmpeg) {
                items.push(row("Copy image", "", ChipDo::CopyUrlImage(url.clone())));
            }
            let md = markdown_link(&url);
            let mut forms = vec![row("Link", &url, ChipDo::Copy(url.clone())), row("Markdown link", &md, ChipDo::Copy(md.clone()))];
            if f.edit {
                forms.extend([None, row("Edit…", "", ChipDo::Edit(f.pane, url.clone()))]);
            }
            sub("Copy as", forms, &mut items);
            items.push(row("Insert link", "", ChipDo::Insert(f.pane, url.clone())));
        }
        Kind::Server => {
            let url = f.text.clone();
            let port = local_server(&url).unwrap_or(80);
            // A phone reads the code: the address it can reach.
            let reach = f.lan.as_ref().map(|ip| with_host(&url, ip));
            let (open_hint, copy_hint) = if f.port_chip { ("click", "") } else { ("", "click") };
            items.extend([row("Open in browser", open_hint, ChipDo::Open(url.clone())), row("Show QR code", "", ChipDo::Qr(reach.clone().unwrap_or_else(|| url.clone()))), None, row("Copy", copy_hint, ChipDo::Copy(url.clone()))]);
            let mut forms = vec![row("Link", &url, ChipDo::Copy(url.clone()))];
            if let (Some(r), Some(ip)) = (&reach, &f.lan) {
                forms.push(row("Link with IP address", r, ChipDo::Copy(r.clone())));
                forms.push(row("IP address", ip, ChipDo::Copy(ip.clone())));
            }
            forms.push(row("Port", &port.to_string(), ChipDo::Copy(port.to_string())));
            if f.edit {
                forms.extend([None, row("Edit…", "", ChipDo::Edit(f.pane, url.clone()))]);
            }
            sub("Copy as", forms, &mut items);
        }
        Kind::Commit => {
            items.push(row("Copy", "click", ChipDo::Copy(f.text.clone())));
            if let Some(full) = f.full_hash.clone() {
                let short: String = full.chars().take(7.max(f.text.len())).collect();
                let mut forms = vec![row("Short hash", &short, ChipDo::Copy(short.clone())), row("Full hash", &full, ChipDo::Copy(full.clone()))];
                if let Some(s) = f.subject.clone().filter(|s| !s.is_empty()) {
                    forms.push(row("Subject", &s, ChipDo::Copy(s.clone())));
                }
                sub("Copy as", forms, &mut items);
            }
        }
        Kind::Color => {
            items.push(row("Copy", "click", ChipDo::Copy(f.text.clone())));
            if let Some((rgb, alpha)) = f.color {
                let [_, rgb_form, hsl_form] = super::links::color_forms(rgb, alpha);
                items.push(row("Copy as rgb()", &rgb_form, ChipDo::Copy(rgb_form.clone())));
                items.push(row("Copy as hsl()", &hsl_form, ChipDo::Copy(hsl_form.clone())));
            }
        }
        Kind::Text => items.push(row("Copy", "click", ChipDo::Copy(f.text.clone()))),
    }
    // No line at the end, or two in a row.
    let mut tidy: Vec<Option<Item>> = Vec::new();
    for it in items {
        if it.is_some() || tidy.last().is_some_and(|l| l.is_some()) {
            tidy.push(it);
        }
    }
    while matches!(tidy.last(), Some(None)) {
        tidy.pop();
    }
    (tidy, kids)
}

/// Whether a program is on the PATH.
fn on_path(name: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(name).is_file()))
}

fn ffmpeg() -> bool {
    static FOUND: OnceLock<bool> = OnceLock::new();
    *FOUND.get_or_init(|| on_path("ffmpeg"))
}

fn curl() -> bool {
    static FOUND: OnceLock<bool> = OnceLock::new();
    *FOUND.get_or_init(|| on_path("curl"))
}

/// A link's path, without its query or fragment: what its name ends in.
fn url_path(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    rest.split(['?', '#']).next().unwrap_or(rest)
}

/// Whether a path or a link's path names a PNG.
fn is_png(path: &str) -> bool {
    Path::new(path).extension().is_some_and(|e| e.eq_ignore_ascii_case("png"))
}

/// The picture a link points at, fetched, as a PNG: as it came, or made
/// one with ffmpeg.
fn fetch_picture(url: &str) -> Result<PathBuf, String> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("jot-clip");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let ext = Path::new(url_path(url)).extension().and_then(|e| e.to_str()).unwrap_or("img").to_ascii_lowercase();
    let out = dir.join(format!("download.{ext}"));
    let got = std::process::Command::new("curl")
        .args(["-sSfL", "--max-time", "30", "--max-filesize", "50000000", "-o"])
        .arg(&out)
        .arg(url)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .output()
        .map_err(|e| e.to_string())?;
    if !got.status.success() {
        let why = String::from_utf8_lossy(&got.stderr).trim().trim_start_matches("curl: ").to_string();
        return Err(if why.is_empty() { "The download failed".into() } else { why });
    }
    if ext == "png" {
        return Ok(out);
    }
    to_png(&out, false).ok_or_else(|| "It could not be made a PNG".into())
}

/// A PNG put on the clipboard as a picture (xclip, wl-copy), which go on
/// in the background holding it.
fn put_picture(png: &Path) -> Result<(), String> {
    let (exe, args) = image_clipper().ok_or("Needs xclip or wl-copy")?;
    let mut cmd = std::process::Command::new(exe);
    cmd.args(args).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    // xclip reads the file named; wl-copy what it is given.
    if exe == "xclip" {
        cmd.arg(png).stdin(std::process::Stdio::null());
    } else {
        cmd.stdin(std::fs::File::open(png).map_err(|e| e.to_string())?);
    }
    let ok = cmd.status().is_ok_and(|s| s.success());
    if ok { Ok(()) } else { Err(format!("{exe} failed")) }
}

/// The program that puts a picture on the clipboard, and its arguments.
fn image_clipper() -> Option<(&'static str, &'static [&'static str])> {
    static FOUND: OnceLock<Option<(&'static str, &'static [&'static str])>> = OnceLock::new();
    *FOUND.get_or_init(|| {
        if std::env::var_os("WAYLAND_DISPLAY").is_some() && on_path("wl-copy") {
            Some(("wl-copy", &["--type", "image/png"]))
        } else if on_path("xclip") {
            Some(("xclip", &["-selection", "clipboard", "-t", "image/png", "-i"]))
        } else {
            None
        }
    })
}

/// A command's words out, run in `dir`, if it did well.
fn output(dir: &Path, argv: &[&str]) -> Option<String> {
    let o = std::process::Command::new(argv[0]).args(&argv[1..]).current_dir(dir).stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null()).output().ok()?;
    o.status.success().then(|| String::from_utf8_lossy(&o.stdout).trim().to_string())
}

/// This computer's address on its network: the one a packet out would
/// leave from (nothing is sent).
fn lan_address() -> Option<String> {
    let s = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("192.0.2.1:9").ok()?;
    let ip = s.local_addr().ok()?.ip();
    (!ip.is_loopback() && !ip.is_unspecified()).then(|| ip.to_string())
}

/// The programs registered to open a file like `path` (gio), by their
/// names as their .desktop files give them.
fn open_with(path: &Path) -> Vec<Option<Item>> {
    if !on_path("gio") || !on_path("xdg-mime") {
        return Vec::new();
    }
    let dir = path.parent().unwrap_or(Path::new("/"));
    let Some(mime) = output(dir, &["xdg-mime", "query", "filetype", &path.display().to_string()]) else { return Vec::new() };
    let Some(said) = output(dir, &["gio", "mime", &mime]) else { return Vec::new() };
    // Registered applications: one a line, indented, up to the next head.
    let mut ids: Vec<String> = Vec::new();
    let mut on = false;
    for line in said.lines() {
        if line.starts_with("Registered applications") {
            on = true;
        } else if !line.starts_with(char::is_whitespace) {
            on = false;
        } else if on {
            let id = line.trim().to_string();
            if !id.is_empty() && !ids.contains(&id) {
                ids.push(id);
            }
        }
    }
    let mut dirs: Vec<PathBuf> = vec![std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|| pty::home().join(".local/share"))];
    dirs.extend(std::env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".into()).split(':').map(PathBuf::from));
    let mut out = Vec::new();
    let mut names: Vec<String> = Vec::new();
    for id in ids {
        let Some(file) = dirs.iter().map(|d| d.join("applications").join(&id)).find(|f| f.is_file()) else { continue };
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        let name = text.lines().find_map(|l| l.strip_prefix("Name=")).unwrap_or(&id).to_string();
        if names.contains(&name) {
            continue;
        }
        names.push(name.clone());
        out.push(Some(Item { label: name, hint: String::new(), action: Action::Chip(ChipDo::OpenWith(file, path.to_path_buf())) }));
        if out.len() == 8 {
            break;
        }
    }
    out
}

/// A thing shown over the window from a chip's menu: a QR code, a
/// picture, a video's frames.
pub(super) enum Panel {
    Qr { text: String, n: usize, dark: Vec<bool> },
    /// Its picture made on a thread, kept in the card's pictures under
    /// `key` at `size`.
    Picture { title: String, key: PathBuf, size: (u32, u32) },
}

impl App {
    /// A right click on a chip: its menu.
    pub(super) fn open_chip_menu(&mut self, link: Link) {
        self.chip_menu_at(&link, self.pointer, false);
    }

    /// A chip's menu at `at`; `copy_as`, its ways to copy it alone (the
    /// strip's ⌄, card.rs), or the whole of it where there are none.
    pub(super) fn chip_menu_at(&mut self, link: &Link, at: (i32, i32), copy_as: bool) {
        let facts = self.chip_facts(link);
        if copy_as {
            let (items, mut kids) = build(&facts);
            let forms = items.iter().flatten().find_map(|i| match i.action {
                Action::Submenu(k) if i.label == "Copy as" => Some(k),
                _ => None,
            });
            if let Some(k) = forms {
                return self.put_chip_menu(kids.swap_remove(k), Vec::new(), None, at);
            }
        }
        self.show_chip_menu(facts, at);
    }

    /// A right click on a pane's port chip: the server's menu.
    pub(super) fn open_port_menu(&mut self, pane: PaneId, port: u16) {
        let link = Link::here(pane, Vec::new(), Target::Url(format!("http://localhost:{port}/")));
        let mut facts = self.chip_facts(&link);
        facts.port_chip = true;
        self.show_chip_menu(facts, self.pointer);
    }

    fn show_chip_menu(&mut self, f: Facts, at: (i32, i32)) {
        let (mut items, children) = build(&f);
        if items.is_empty() {
            return;
        }
        // Text selected in its pane (a path, a link, dragged over): copied
        // from here too, as from the pane's own menu.
        if self.panes.get(&f.pane).is_some_and(|p| p.term.selection_text().is_some()) {
            items.splice(0..0, [Some(Item { label: "Copy selection".into(), hint: "Ctrl Shift C".into(), action: Action::Copy }), None]);
        }
        self.put_chip_menu(items, children, f.head, at);
    }

    fn put_chip_menu(&mut self, items: Vec<Option<Item>>, children: Vec<Vec<Option<Item>>>, head: Option<MenuHead>, at: (i32, i32)) {
        self.close_card();
        self.palette = None;
        self.menu_at = at;
        self.menu = Some(Menu { items, at, hover: None, children, open: None, icons: Vec::new(), cogs: Vec::new(), top: None, head });
        self.full = true;
        self.redraw();
    }

    /// What the chip is, and what is there to do with it.
    pub(super) fn chip_facts(&self, link: &Link) -> Facts {
        // The machine its text is on (an ssh's rows are that machine's),
        // and the folder it was found from there.
        let machine = link.machine;
        let here = machine == 0;
        let cwd = if here { link.cwd.clone().or_else(|| self.panes.get(&link.pane).and_then(|p| p.pty.cwd())) } else { link.cwd.clone() };
        let mut f = Facts { pane: link.pane, machine, cwd: cwd.clone(), jog: super::card::jog(), ffmpeg: ffmpeg(), clip_image: image_clipper().is_some(), edit: self.config.prompt_chips, ..Default::default() };
        f.host = self.machines.get(machine).and_then(|m| m.host.clone()).filter(|_| machine != 0);
        let away = if here { String::new() } else { format!(" on {}", if link.on.is_empty() { self.machine_name(machine) } else { link.on.clone() }) };
        let size = |p: &Path| if crate::fsprobe::is_remote(p) { None } else { crate::fsprobe::timed("stat", p, || std::fs::metadata(p)).ok().filter(|m| m.is_file()).map(|m| super::transfers::size(m.len())) };
        let name_of = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.display().to_string());
        match &link.target {
            Target::File(path, _) => {
                let kind = match media_of(path) {
                    Some(Media::Picture) => Kind::Picture,
                    Some(Media::Video) => Kind::Video,
                    None => Kind::File,
                };
                let what = match kind {
                    Kind::Picture => "Picture",
                    Kind::Video => "Video",
                    _ => "File",
                };
                let mut sub = format!("{what}{away}");
                if here {
                    // A picture's size as jog said it, if it has; a
                    // video's length (ffprobe); and the bytes.
                    let said = self.card_infos.get(path).cloned().filter(|s| !s.is_empty());
                    match (kind, said) {
                        (Kind::Picture, Some(s)) => sub = format!("{sub} · {s}"),
                        (Kind::Video, _) if on_path("ffprobe") => {
                            let secs = output(path.parent().unwrap_or(Path::new("/")), &["ffprobe", "-v", "error", "-show_entries", "format=duration", "-of", "default=nw=1:nk=1", &path.display().to_string()]).and_then(|s| s.parse::<f64>().ok());
                            if let Some(s) = secs {
                                sub = format!("{sub} · {}", length(s));
                            }
                            if let Some(b) = size(path) {
                                sub = format!("{sub} · {b}");
                            }
                        }
                        _ => {
                            if let Some(b) = size(path) {
                                sub = format!("{sub} · {b}");
                            }
                        }
                    }
                    if kind == Kind::Picture {
                        f.open_with = open_with(path);
                    }
                }
                f.send = self.send_to_items(machine, &path.display().to_string());
                f.head = Some(MenuHead { title: name_of(path), sub, swatch: None });
                f.kind = Some(kind);
                f.path = Some(path.clone());
                f.text = path.display().to_string();
            }
            Target::Folder(path) => {
                let mut sub = format!("Folder{away}");
                if here {
                    if let Some(rd) = crate::fsprobe::local_dir(path) {
                        let n = rd.count();
                        sub = format!("{sub} · {n} item{}", if n == 1 { "" } else { "s" });
                    }
                }
                f.head = Some(MenuHead { title: name_of(path), sub, swatch: None });
                f.kind = Some(Kind::Folder);
                f.path = Some(path.clone());
                f.text = path.display().to_string();
            }
            Target::Url(url) => {
                let shown = url.split_once("://").map_or(url.as_str(), |(_, r)| r).trim_end_matches('/').to_string();
                // A server on this computer: its link from a pane here.
                let server = here && local_server(url).is_some();
                if server {
                    f.lan = lan_address();
                }
                f.kind = Some(if server { Kind::Server } else { Kind::Link });
                f.image_url = matches!(media_of(Path::new(url_path(url))), Some(Media::Picture));
                f.curl = curl();
                f.head = Some(MenuHead { title: shown, sub: if server { "Local server".into() } else { "Link".into() }, swatch: None });
                f.text = url.clone();
            }
            Target::Text(text, Token::Color) => {
                f.color = super::links::color_of(text);
                f.kind = Some(Kind::Color);
                f.head = Some(MenuHead { title: text.clone(), sub: "Color".into(), swatch: f.color.map(|c| c.0) });
                f.text = text.clone();
            }
            Target::Text(text, kind) => {
                // A hash a commit has, in the pane's repository (here).
                let commit = match (*kind == Token::Hash && here, &cwd) {
                    (true, Some(dir)) => output(dir, &["git", "rev-parse", "--verify", "--quiet", &format!("{text}^{{commit}}")]),
                    _ => None,
                };
                f.text = text.clone();
                match commit {
                    Some(full) => {
                        let dir = cwd.clone().unwrap_or_else(pty::home);
                        let subject = output(&dir, &["git", "log", "-1", "--format=%s", &full]).unwrap_or_default();
                        f.full_hash = Some(full);
                        f.kind = Some(Kind::Commit);
                        f.head = Some(MenuHead { title: text.clone(), sub: if subject.is_empty() { "Commit".into() } else { format!("Commit · {subject}") }, swatch: None });
                        f.subject = Some(subject);
                    }
                    None => {
                        let name = kind.name();
                        let mut cap = name.chars();
                        let said = cap.next().map(|c| c.to_uppercase().collect::<String>() + cap.as_str()).unwrap_or_default();
                        f.kind = Some(Kind::Text);
                        f.head = Some(MenuHead { title: text.clone(), sub: said, swatch: None });
                    }
                }
            }
        }
        f
    }

    /// A chip menu's row, done.
    pub(super) fn chip_do(&mut self, d: ChipDo) {
        match d {
            ChipDo::Copy(t) => self.clip_set(t, false),
            ChipDo::CopyContents(p) => match std::fs::read(&p) {
                Ok(bytes) if bytes.len() <= 4 << 20 => match String::from_utf8(bytes) {
                    Ok(text) => self.clip_set(text, false),
                    Err(_) => self.toast("Not text", &p.display().to_string(), None, None),
                },
                Ok(_) => self.toast("Too large to copy", &p.display().to_string(), None, None),
                Err(e) => self.toast("Can't read it", &e.to_string(), None, None),
            },
            ChipDo::CopyImage(p) => {
                let png = if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("png")) { Some(p.clone()) } else { to_png(&p, false) };
                self.clip_picture(png);
            }
            ChipDo::CopyUrlImage(url) => self.clip_url_picture(url),
            ChipDo::CopyFrame(p) => {
                let png = to_png(&p, true);
                self.clip_picture(png);
            }
            // Quoted as the pane's shell needs, as a drag or the card's ↓ is.
            ChipDo::Insert(id, text) => self.insert_word(id, &text),
            ChipDo::ShowInFolder(0, dir) => {
                let _ = std::process::Command::new("xdg-open").arg(&dir).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn();
            }
            ChipDo::ShowInFolder(k, dir) | ChipDo::OpenPane(k, dir) => {
                let host = self.machines.get(k).and_then(|m| m.host.clone());
                self.split_with(Dir::Across, Start { cmd: String::new(), cwd: dir, pane: None, host, key: None });
            }
            ChipDo::Cd(id, dir) => self.run_in(id, &format!("cd {}", super::transfers::shell_word(&dir.display().to_string()))),
            ChipDo::NewWorkspace(k, dir) => {
                let host = self.machines.get(k).and_then(|m| m.host.clone());
                self.add_workspace(&WorkspaceSpec { name: String::new(), host, cwd: Some(dir.display().to_string()), panes: vec![], split: None, layout: None, ..Default::default() });
                self.go_to(self.workspaces.len() - 1);
            }
            ChipDo::Open(u) => automate::run_detached(&format!("xdg-open '{}'", u.replace('\'', "")), &pty::home(), &[]),
            ChipDo::OpenJog(p) => super::card::open_in_jog(&p),
            ChipDo::OpenWith(app, p) => open_detached(Path::new("gio"), &["launch".as_ref(), app.as_os_str(), p.as_os_str()]),
            ChipDo::Qr(text) => match qr(&text) {
                Some((n, dark)) => {
                    self.chip_panel = Some(Panel::Qr { text, n, dark });
                    self.full = true;
                }
                None => self.toast("Too long for a QR code", "", None, None),
            },
            ChipDo::Preview(p) => self.show_picture(p, false),
            ChipDo::Frames(p) => self.show_picture(p, true),
            ChipDo::Gif(p) => self.make_gif(p),
            ChipDo::Edit(pane, text) => self.edit_before_copy(pane, &text),
            ChipDo::CopyFile(0, p) => self.copy_file_here(p),
            ChipDo::CopyFile(k, p) => self.fetch_to_copy(k, &p.display().to_string()),
            ChipDo::Download(k, p) => self.send_file(k, &p.display().to_string(), 0, None),
            ChipDo::CopyContentsFrom(0, p) => return self.chip_do(ChipDo::CopyContents(p)),
            ChipDo::CopyContentsFrom(k, p) => {
                let Some(host) = self.machines.get(k).and_then(|m| m.host.clone()) else { return };
                let (tx, proxy, path) = (self.card_tx.clone(), self.proxy.clone(), p.display().to_string());
                std::thread::spawn(move || {
                    const MAX: usize = 4 << 20;
                    let made = match super::transfers::read_far(&host, &path, MAX + 1) {
                        Ok(b) if b.len() > MAX => Err("Larger than 4 MB".to_string()),
                        Ok(b) => String::from_utf8(b).map_err(|_| "Not text".to_string()),
                        Err(why) => Err(why),
                    };
                    let _ = tx.send(super::card::Made::Contents(made));
                    let _ = proxy.send_event(());
                });
            }
        }
        self.redraw();
    }

    /// A file or folder of this computer's on the clipboard as itself
    /// (text/uri-list: a file manager, a browser's upload paste it), its
    /// path as the selection a middle click pastes; jot's own paste types
    /// the path, quoted (App::paste).
    pub(super) fn copy_file_here(&mut self, p: PathBuf) {
        self.clip_set(p.display().to_string(), false);
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(cb) = self.clipboard.as_mut() {
            let _ = cb.set().file_list(&[&p]);
        }
        self.copied_file = Some(p);
    }

    /// A PNG put on the clipboard as a picture.
    fn clip_picture(&mut self, png: Option<PathBuf>) {
        let Some(png) = png else {
            return self.toast("Can't copy the picture", "", None, None);
        };
        match put_picture(&png) {
            // The clipboard is a picture now, not the text jot put there last.
            Ok(()) => self.copied.0 = None,
            Err(why) => self.toast("Can't copy the picture", &why, None, None),
        }
    }

    /// A link's picture fetched and put on the clipboard, away from the
    /// window; said when it is there, or why not (card.rs takes it in).
    fn clip_url_picture(&mut self, url: String) {
        let (tx, proxy) = (self.card_tx.clone(), self.proxy.clone());
        std::thread::spawn(move || {
            let done = fetch_picture(&url).and_then(|png| put_picture(&png)).map(|()| url.clone());
            let _ = tx.send(super::card::Made::Clipped(done));
            let _ = proxy.send_event(());
        });
    }

    /// A picture, or a video's frames, in a panel over the window.
    fn show_picture(&mut self, path: PathBuf, frames: bool) {
        let size = (self.px(900.0).min(self.canvas.width * 4 / 5).max(1) as u32, self.px(640.0).min(self.canvas.height * 3 / 4).max(1) as u32);
        let key = if frames { PathBuf::from(format!("{}#frames", path.display())) } else { path.clone() };
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if !self.card_thumbs.contains_key(&(key.clone(), size)) {
            self.card_thumbs.insert((key.clone(), size), super::card::Thumb::Waiting);
            let tx = self.card_tx.clone();
            let proxy = self.proxy.clone();
            let k = key.clone();
            std::thread::spawn(move || {
                let png = if frames { frames_png(&path, size) } else { picture_png(&path, size) };
                let pic = png.and_then(|b| super::card::decode_png(&b, size));
                let _ = tx.send(super::card::Made::Thumb(k, size, pic));
                let _ = proxy.send_event(());
            });
        }
        self.chip_panel = Some(Panel::Picture { title: name, key, size });
        self.full = true;
    }

    /// A video made a GIF beside it, on a thread; said when it is made.
    fn make_gif(&mut self, path: PathBuf) {
        let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "video".into());
        let dir = path.parent().map(Path::to_path_buf).unwrap_or_else(pty::home);
        let mut out = dir.join(format!("{stem}.gif"));
        let mut n = 2;
        while out.exists() {
            out = dir.join(format!("{stem}-{n}.gif"));
            n += 1;
        }
        let news = self.chip_news.clone();
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            let filter = "fps=12,scale='min(480,iw)':-2:flags=lanczos,split[a][b];[a]palettegen[p];[b][p]paletteuse";
            let ok = std::process::Command::new("ffmpeg").args(["-v", "error", "-y", "-i"]).arg(&path).args(["-vf", filter]).arg(&out).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status().is_ok_and(|s| s.success());
            let said = if ok { ("Saved".to_string(), out.display().to_string()) } else { ("Can't make the GIF".to_string(), path.display().to_string()) };
            if let Ok(mut l) = news.lock() {
                l.push(said);
            }
            let _ = proxy.send_event(());
        });
    }

    /// What threads of the chip menus have to say, said.
    pub(super) fn chip_news_tick(&mut self) {
        let said: Vec<(String, String)> = self.chip_news.lock().map(|mut l| std::mem::take(&mut *l)).unwrap_or_default();
        for (title, body) in said {
            self.toast(&title, &body, None, None);
        }
    }

    /// The panel gone (a click, a key).
    pub(super) fn close_chip_panel(&mut self) -> bool {
        if self.chip_panel.take().is_some() {
            self.full = true;
            self.redraw();
            return true;
        }
        false
    }

    /// The panel, in the middle of the window: its picture or its code,
    /// its name or its text under it.
    pub(super) fn draw_chip_panel(&mut self) {
        let Some(panel) = self.chip_panel.as_ref() else { return };
        let c = self.cur_theme.chrome();
        let pad = self.px(14.0);
        let line = self.fonts.ui.height;
        let (cw, chh) = (self.canvas.width, self.canvas.height);
        match panel {
            Panel::Qr { text, n, dark } => {
                let (text, n, dark) = (text.clone(), *n, dark.clone());
                // Four modules of white all round, as a reader wants.
                let side = (n + 8) as i32;
                let m = (self.px(300.0).min(chh * 2 / 3) / side).max(2);
                let code = side * m;
                let w = (code + 2 * pad).max(self.fonts.ui.width(&text).min(self.px(420.0)) + 2 * pad);
                let r = Rect { x: (cw - w) / 2, y: (chh - code - line - 3 * pad) / 2, w, h: code + line + 3 * pad };
                self.canvas.panel(r, pad, c.panel, c.edge);
                let q = Rect { x: r.x + (w - code) / 2, y: r.y + pad, w: code, h: code };
                self.canvas.fill(q, 0xFFFFFF);
                for (i, on) in dark.iter().enumerate() {
                    if *on {
                        let (x, y) = ((i % n) as i32 + 4, (i / n) as i32 + 4);
                        self.canvas.fill(Rect { x: q.x + x * m, y: q.y + y * m, w: m, h: m }, 0x000000);
                    }
                }
                let ty = q.y + code + pad;
                let tw = self.fonts.ui.width(&text).min(w - 2 * pad);
                self.canvas.text_fit(&mut self.fonts.ui, &text, r.x + (w - tw) / 2, ty, w - 2 * pad, c.faint, r);
            }
            Panel::Picture { title, key, size } => {
                let (title, key, size) = (title.clone(), key.clone(), *size);
                let (pw, ph, ready) = match self.card_thumbs.get(&(key.clone(), size)) {
                    Some(super::card::Thumb::Ready(p)) => (p.w as i32, p.h as i32, Some(p.clone())),
                    _ => (self.px(320.0), self.px(200.0), None),
                };
                let w = pw.max(self.px(240.0)) + 2 * pad;
                let r = Rect { x: (cw - w) / 2, y: (chh - ph - line - 3 * pad) / 2, w, h: ph + line + 3 * pad };
                self.canvas.panel(r, pad, c.panel, c.edge);
                let area = Rect { x: r.x + (w - pw) / 2, y: r.y + pad, w: pw, h: ph };
                match (ready, self.card_thumbs.get(&(key, size))) {
                    (Some(p), _) => {
                        let p: std::rc::Rc<Pic> = p;
                        self.canvas.picture(&p.px, p.w, (0, 0, p.w, p.h), area, area);
                    }
                    (None, Some(super::card::Thumb::Missing)) => {
                        let say = "No preview";
                        let tw = self.fonts.ui.width(say);
                        self.canvas.text(&mut self.fonts.ui, say, (area.x + (area.w - tw) / 2) as f32, area.y + (area.h - line) / 2, c.faint, r);
                    }
                    _ => {}
                }
                let tw = self.fonts.ui.width(&title).min(w - 2 * pad);
                self.canvas.text_fit(&mut self.fonts.ui, &title, r.x + (w - tw) / 2, area.y + ph + pad, w - 2 * pad, c.faint, r);
            }
        }
        self.damage.push(Rect { x: 0, y: 0, w: cw, h: chh });
    }
}

/// A QR code of `text`: its side in modules, and which are dark, row by
/// row.
pub(super) fn qr(text: &str) -> Option<(usize, Vec<bool>)> {
    let code = qrcode::QrCode::new(text.as_bytes()).ok()?;
    let n = code.width();
    let dark = code.to_colors().into_iter().map(|c| c == qrcode::Color::Dark).collect();
    Some((n, dark))
}

/// A picture as PNG bytes fitting `size`: jog's, else ffmpeg's, else the
/// file itself when it is a PNG.
fn picture_png(path: &Path, size: (u32, u32)) -> Option<Vec<u8>> {
    let run = |cmd: &mut std::process::Command| cmd.stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null()).output().ok().filter(|o| o.status.success() && !o.stdout.is_empty()).map(|o| o.stdout);
    if super::card::jog() {
        if let Some(b) = run(std::process::Command::new("jog").arg("--thumb").arg(format!("{}x{}", size.0, size.1)).arg(path)) {
            return Some(b);
        }
    }
    if ffmpeg() {
        let scale = format!("scale='min({},iw)':'min({},ih)':force_original_aspect_ratio=decrease", size.0, size.1);
        if let Some(b) = run(std::process::Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(path).args(["-frames:v", "1", "-vf", &scale, "-f", "image2pipe", "-vcodec", "png", "-"])) {
            return Some(b);
        }
    }
    std::fs::read(path).ok().filter(|_| path.extension().is_some_and(|e| e.eq_ignore_ascii_case("png")))
}

/// Six frames of a video, three by two, as one PNG (ffmpeg).
fn frames_png(path: &Path, size: (u32, u32)) -> Option<Vec<u8>> {
    let secs: f64 = std::process::Command::new("ffprobe").args(["-v", "error", "-show_entries", "format=duration", "-of", "default=nw=1:nk=1"]).arg(path).output().ok().and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse().ok()).unwrap_or(6.0);
    let each = (size.0 / 3).max(16);
    let filter = format!("fps={:.4},scale={each}:-2,tile=3x2:padding=4:color=0x202020", 6.0 / secs.max(0.1));
    let o = std::process::Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(path).args(["-vf", &filter, "-frames:v", "1", "-f", "image2pipe", "-vcodec", "png", "-"]).stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null()).output().ok()?;
    (o.status.success() && !o.stdout.is_empty()).then_some(o.stdout)
}

/// A picture made a PNG (or a video's first frame), in the runtime
/// folder, for the clipboard.
fn to_png(path: &Path, frame: bool) -> Option<PathBuf> {
    if !ffmpeg() {
        return None;
    }
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("jot-clip");
    std::fs::create_dir_all(&dir).ok()?;
    let out = dir.join(if frame { "frame.png" } else { "picture.png" });
    let mut cmd = std::process::Command::new("ffmpeg");
    cmd.args(["-v", "error", "-y"]);
    if frame {
        cmd.args(["-ss", "0"]);
    }
    cmd.arg("-i").arg(path).args(["-frames:v", "1"]).arg(&out);
    let ok = cmd.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status().is_ok_and(|s| s.success());
    ok.then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(items: &[Option<Item>]) -> Vec<String> {
        items.iter().map(|i| i.as_ref().map_or("─".to_string(), |i| i.label.clone())).collect()
    }

    fn file(kind: Kind, path: &str) -> Facts {
        Facts { kind: Some(kind), pane: 7, machine: 0, path: Some(PathBuf::from(path)), cwd: Some(PathBuf::from("/home/jj/proj")), jog: true, ffmpeg: true, clip_image: true, ..Default::default() }
    }

    #[test]
    fn relative_paths_go_up_and_down() {
        let cwd = Path::new("/home/jj/proj");
        assert_eq!(relative_path(Path::new("/home/jj/proj/src/a.rs"), cwd), "src/a.rs");
        assert_eq!(relative_path(Path::new("/home/jj/proj"), cwd), ".");
        assert_eq!(relative_path(Path::new("/home/jj/other/b.rs"), cwd), "../other/b.rs");
        assert_eq!(relative_path(Path::new("/home/jj"), cwd), "..");
        assert_eq!(relative_path(Path::new("/tmp/x.png"), cwd), "/tmp/x.png");
    }

    #[test]
    fn servers_here_are_known_and_given_an_address() {
        assert_eq!(local_server("http://localhost:5173/"), Some(5173));
        assert_eq!(local_server("http://127.0.0.1:8000/docs?x=1"), Some(8000));
        assert_eq!(local_server("http://0.0.0.0:3000"), Some(3000));
        assert_eq!(local_server("http://[::1]:9000/"), Some(9000));
        assert_eq!(local_server("http://localhost/"), Some(80));
        assert_eq!(local_server("https://example.com:8443/"), None);
        assert_eq!(with_host("http://localhost:5173/app", "192.168.1.20"), "http://192.168.1.20:5173/app");
        assert_eq!(with_host("http://0.0.0.0:3000", "10.0.0.5"), "http://10.0.0.5:3000");
        assert_eq!(markdown_link("https://example.com/a/"), "[example.com/a](https://example.com/a/)");
    }

    #[test]
    fn video_lengths() {
        assert_eq!(length(7.4), "0:07");
        assert_eq!(length(3723.0), "1:02:03");
    }

    #[test]
    fn colours_are_given_as_rgb_and_hsl() {
        let f = Facts { kind: Some(Kind::Color), text: "#3E63DD".into(), color: super::super::links::color_of("#3E63DD"), ..Default::default() };
        let (items, kids) = build(&f);
        assert_eq!(labels(&items), ["Copy", "Copy as rgb()", "Copy as hsl()"]);
        assert!(kids.is_empty());
        assert_eq!(items[1].as_ref().unwrap().hint, "rgb(62, 99, 221)");
        assert_eq!(items[2].as_ref().unwrap().hint, "hsl(226 70% 55%)");
    }

    #[test]
    fn a_file_here_has_its_forms_and_send_to() {
        let mut f = file(Kind::File, "/home/jj/proj/src/a b.rs");
        f.send = vec![Some(Item { label: "skyfall".into(), hint: "~/Downloads".into(), action: Action::MachinesSettings })];
        let (items, kids) = build(&f);
        assert_eq!(labels(&items), ["Copy", "Copy file", "Copy contents", "Copy as", "Insert path", "─", "Show in folder", "Send to"]);
        assert_eq!(items[1].as_ref().unwrap().action, Action::Chip(ChipDo::CopyFile(0, "/home/jj/proj/src/a b.rs".into())));
        assert_eq!(items[2].as_ref().unwrap().action, Action::Chip(ChipDo::CopyContents("/home/jj/proj/src/a b.rs".into())));
        assert_eq!(labels(&kids[0]), ["Full path", "Relative path", "Name", "Parent folder"]);
        assert_eq!(kids[0][1].as_ref().unwrap().hint, "src/a b.rs");
        // (Raw: quoted for the pane's shell as it is typed, insert_word.)
        assert_eq!(items[4].as_ref().unwrap().action, Action::Chip(ChipDo::Insert(7, "src/a b.rs".into())));
    }

    /// With prompt chips on, Copy as › ends in Edit…, its flyout given the
    /// path or the link to change before it is copied.
    #[test]
    fn copy_as_ends_in_edit() {
        let mut f = file(Kind::File, "/home/jj/proj/notes.txt");
        f.edit = true;
        let (_, kids) = build(&f);
        assert_eq!(labels(&kids[0]), ["Full path", "Relative path", "Name", "Parent folder", "─", "Edit…"]);
        assert_eq!(kids[0][5].as_ref().unwrap().action, Action::Chip(ChipDo::Edit(7, "/home/jj/proj/notes.txt".into())));
        let link = Facts { kind: Some(Kind::Link), pane: 1, text: "https://example.com/a".into(), edit: true, ..Default::default() };
        let (_, kids) = build(&link);
        assert_eq!(labels(&kids[0]), ["Link", "Markdown link", "─", "Edit…"]);
    }

    /// A link to a picture: Copy image, under Copy, fetched with curl.
    #[test]
    fn a_link_to_a_picture_copies_the_picture() {
        let mut f = Facts { kind: Some(Kind::Link), pane: 1, text: "https://foo.example/a/foo.png?v=2#top".into(), clip_image: true, curl: true, ..Default::default() };
        f.image_url = matches!(media_of(Path::new(url_path(&f.text))), Some(Media::Picture));
        assert!(f.image_url);
        let (items, _) = build(&f);
        assert_eq!(labels(&items), ["Open in browser", "Show QR code", "─", "Copy", "Copy image", "Copy as", "Insert link"]);
        assert_eq!(items[4].as_ref().unwrap().action, Action::Chip(ChipDo::CopyUrlImage(f.text.clone())));
        // Not without curl; nor for a page.
        f.curl = false;
        assert!(!labels(&build(&f).0).contains(&"Copy image".to_string()));
        assert_eq!(url_path("https://foo.example/page?x=1.png"), "foo.example/page");
        assert!(media_of(Path::new(url_path("https://foo.example/page?x=1.png"))).is_none());
        assert!(is_png(url_path("https://foo.example/A.PNG#x")));
    }

    /// A text file on another of jot's machines ("jot: remote panes", board
    /// 13): Copy file fetches it, its contents read there, Download, and
    /// host:path for scp; on a host jot does not manage, only its names.
    #[test]
    fn a_file_on_another_machine_is_fetched_read_and_named_for_scp() {
        let mut f = file(Kind::File, "~/media/notes.txt");
        f.machine = 1;
        f.host = Some("skyfall".into());
        let (items, kids) = build(&f);
        assert_eq!(labels(&items), ["Copy", "Copy file", "Copy contents", "Copy as", "Insert path", "Download", "─", "Show in folder"]);
        assert_eq!(items[1].as_ref().unwrap().action, Action::Chip(ChipDo::CopyFile(1, "~/media/notes.txt".into())));
        assert_eq!(items[2].as_ref().unwrap().action, Action::Chip(ChipDo::CopyContentsFrom(1, "~/media/notes.txt".into())));
        assert_eq!(items[5].as_ref().unwrap().action, Action::Chip(ChipDo::Download(1, "~/media/notes.txt".into())));
        assert_eq!(labels(&kids[0]).last().unwrap(), "skyfall:path");
        assert_eq!(kids[0].last().unwrap().as_ref().unwrap().action, Action::Chip(ChipDo::Copy("skyfall:~/media/notes.txt".into())));
        f.machine = super::super::away::ELSEWHERE;
        f.host = None;
        let (items, _) = build(&f);
        assert_eq!(labels(&items), ["Copy", "Copy as", "Insert path"]);
    }

    #[test]
    fn a_file_elsewhere_is_only_named_and_sent() {
        let mut f = file(Kind::Picture, "/home/jj/proj/shot.png");
        f.machine = 2;
        let (items, kids) = build(&f);
        assert_eq!(labels(&items), ["Copy", "Copy file", "Copy as", "Insert path", "Download", "─", "Show in folder"]);
        assert_eq!(labels(&kids[0]), ["Full path", "Relative path", "Name", "Parent folder"]);
    }

    #[test]
    fn pictures_videos_and_folders_lead_with_what_they_are_for() {
        let (items, kids) = build(&file(Kind::Picture, "/home/jj/proj/shot.png"));
        assert_eq!(labels(&items), ["Preview", "Open in jog", "─", "Copy", "Copy file", "Copy image", "Copy as", "Insert path", "─", "Show in folder"]);
        assert_eq!(labels(&kids[0]), ["Full path", "Relative path", "Name", "Parent folder"]);
        let (items, kids) = build(&file(Kind::Video, "/home/jj/proj/clip.mp4"));
        assert_eq!(labels(&items), ["Play in jog", "Show frames", "Save as GIF", "─", "Copy", "Copy file", "Copy frame", "Copy as", "Insert path", "─", "Show in folder"]);
        assert_eq!(labels(&kids[0])[0], "Full path");
        let mut no_ffmpeg = file(Kind::Video, "/home/jj/proj/clip.mp4");
        no_ffmpeg.ffmpeg = false;
        let (items, _) = build(&no_ffmpeg);
        assert_eq!(labels(&items)[..2], ["Play in jog", "─"]);
        assert!(!labels(&items).contains(&"Copy frame".to_string()));
        // A JPEG is made a PNG with ffmpeg; without it, not offered.
        let mut jpg = file(Kind::Picture, "/home/jj/proj/shot.jpg");
        jpg.ffmpeg = false;
        assert!(!labels(&build(&jpg).0).contains(&"Copy image".to_string()));
        let (items, _) = build(&file(Kind::Folder, "/home/jj/proj/src"));
        assert_eq!(labels(&items), ["Open in a pane", "cd here", "New workspace here", "─", "Copy", "Copy file", "Copy as", "Insert path", "─", "Show in folder"]);
    }

    #[test]
    fn links_servers_and_commits() {
        let f = Facts { kind: Some(Kind::Link), pane: 1, text: "https://example.com/a?b=1&c=2".into(), ..Default::default() };
        let (items, kids) = build(&f);
        assert_eq!(labels(&items), ["Open in browser", "Show QR code", "─", "Copy", "Copy as", "Insert link"]);
        assert_eq!(labels(&kids[0]), ["Link", "Markdown link"]);
        let f = Facts { kind: Some(Kind::Server), text: "http://localhost:5173/".into(), lan: Some("192.168.1.20".into()), ..Default::default() };
        let (items, kids) = build(&f);
        assert_eq!(labels(&items), ["Open in browser", "Show QR code", "─", "Copy", "Copy as"]);
        assert_eq!(items[1].as_ref().unwrap().action, Action::Chip(ChipDo::Qr("http://192.168.1.20:5173/".into())));
        assert_eq!(labels(&kids[0]), ["Link", "Link with IP address", "IP address", "Port"]);
        assert_eq!(kids[0][3].as_ref().unwrap().hint, "5173");
        let f = Facts { kind: Some(Kind::Commit), text: "088c625".into(), cwd: Some("/r".into()), full_hash: Some("088c625aa".into()), subject: Some("Fix tabs".into()), ..Default::default() };
        let (items, kids) = build(&f);
        assert_eq!(labels(&items), ["Copy", "Copy as"]);
        assert_eq!(labels(&kids[0]), ["Short hash", "Full hash", "Subject"]);
        assert_eq!(kids[0][1].as_ref().unwrap().action, Action::Chip(ChipDo::Copy("088c625aa".into())));
        let f = Facts { kind: Some(Kind::Commit), text: "088c625".into(), full_hash: Some("088c625aa".into()), ..Default::default() };
        assert_eq!(labels(&build(&f).1[0]), ["Short hash", "Full hash"]);
    }

    #[test]
    fn a_qr_code_is_square() {
        let (n, dark) = qr("http://192.168.1.20:5173/").unwrap();
        assert_eq!(dark.len(), n * n);
        assert!(n >= 21);
    }
}
