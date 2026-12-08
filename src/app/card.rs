//! A link's or a path's card (the "jot: link hover" canvas): the pointer on
//! a URL, a file or a folder underlines it at once; rested there a moment
//! (CARD_AFTER), a card opens under it saying what it is, with what can be
//! done to it a click away.
//!
//! - A URL: its site first, its path under it; Open, Copy link.
//! - A file: its name, its folder, its size and when it changed; its
//!   first lines (or those round the line it is named at, that line lit);
//!   Open (at that line), Copy path, and Copy name (Copy contents for one
//!   just written).
//! - A folder: what is in it, folders first; Open a pane here, Copy path.
//!   One mostly of pictures and videos: a grid of them, and Open in jog.
//! - A picture or a video: the picture, made by jog (`jog --thumb`), its
//!   details as jog says them (`jog --info`); a video's with a play mark
//!   and its length. Open in jog, Copy path, Copy image. Without jog, a
//!   PNG is read here and the rest have no picture.
//!
//! The chevron in its corner folds it to one line (its name, its details
//! and its buttons); jot remembers, and the cards after open folded until
//! one is unfolded. The card stays while the pointer is on the link or on
//! it, and goes as it leaves both, or with a key.

use super::links::{Link, Target};
use super::*;
use crate::canvas::{icons, mix};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

/// How long the pointer rests on a link before its card opens.
pub(super) const CARD_AFTER: Duration = Duration::from_millis(600);
/// How long a button says "Copied".
const COPIED_FOR: Duration = Duration::from_millis(1200);

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Media {
    Picture,
    Video,
}

/// A picture or a video, by its name.
pub(super) fn media_of(path: &Path) -> Option<Media> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "tif" | "tiff" | "heic" | "heif" | "avif" | "jxl" | "ico" | "tga" | "qoi" | "exr" | "hdr" | "dng" | "cr2" | "nef" | "arw" => Some(Media::Picture),
        "mp4" | "mkv" | "webm" | "mov" | "avi" | "m4v" | "wmv" | "flv" | "mpg" | "mpeg" | "ts" | "3gp" | "ogv" => Some(Media::Video),
        _ => None,
    }
}

/// Whether jog, the picture and video viewer, is there: it makes the
/// cards' pictures and opens them.
pub(super) fn jog() -> bool {
    static FOUND: OnceLock<bool> = OnceLock::new();
    *FOUND.get_or_init(|| std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join("jog").is_file())))
}

/// A file opened in jog, apart from jot.
pub(super) fn open_in_jog(path: &Path) {
    open_detached(Path::new("jog"), &[path.as_os_str()]);
}

/// A picture made for a card, as ARGB pixels, opaque (as canvas::picture
/// draws them).
pub(super) struct Pic {
    pub w: u32,
    pub h: u32,
    pub px: Vec<u32>,
}

pub(super) enum Thumb {
    Waiting,
    Ready(std::rc::Rc<Pic>),
    Missing,
}

/// What a card's worker made: a picture, or what jog says of a file.
pub(super) enum Made {
    Thumb(PathBuf, (u32, u32), Option<Pic>),
    Info(PathBuf, String),
}

pub(super) enum Body {
    None,
    /// A URL's path.
    Line(String),
    /// A file's lines, by number, the one it is named at lit.
    Lines { lines: Vec<(u32, String)>, at: Option<u32> },
    /// A folder's names, each whether it is a folder, and how many more.
    Items { items: Vec<(String, bool)>, more: usize },
    Picture { video: bool },
    Pictures(Vec<PathBuf>),
}

#[derive(Clone, PartialEq, Debug)]
pub(super) enum Do {
    Open,
    Jog(PathBuf),
    Copy(String),
    CopyImage(PathBuf),
    Fold,
}

pub(super) struct Button {
    pub label: String,
    pub hint: &'static str,
    pub act: Do,
}

pub(super) struct Card {
    pub link: Link,
    /// The row of the link the pointer is on, in the window.
    pub anchor: Rect,
    pub icon: char,
    pub name: String,
    pub place: String,
    pub meta: String,
    /// A picture's or video's, whose details jog gives.
    pub media: Option<(PathBuf, Media)>,
    pub body: Body,
    pub buttons: Vec<Button>,
    pub rect: Rect,
    pub hits: Vec<(Rect, Do)>,
    pub lit: Option<Do>,
    pub copied: Option<(Do, Instant)>,
}

/// The size of a picture on a card, and of one in a folder's grid, in
/// logical pixels.
const BIG: (f32, f32) = (446.0, 320.0);
const GRID: (f32, f32) = (150.0, 90.0);

fn human_size(n: u64) -> String {
    let f = n as f64;
    if n < 1024 {
        format!("{n} B")
    } else if f < 1024.0 * 1024.0 {
        format!("{:.0} KB", f / 1024.0)
    } else if f < 1024.0 * 1024.0 * 1024.0 {
        format!("{:.1} MB", f / 1024.0 / 1024.0)
    } else {
        format!("{:.1} GB", f / 1024.0 / 1024.0 / 1024.0)
    }
}

/// When a file changed, as a person says it: just now, 5 min ago, today
/// 21:45, Dec 02.
pub(super) fn human_when(t: SystemTime, now: SystemTime) -> String {
    let ago = now.duration_since(t).unwrap_or_default().as_secs();
    if ago < 60 {
        return "just now".into();
    }
    if ago < 3600 {
        return format!("{} min ago", ago / 60);
    }
    let secs = t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()) as libc::time_t;
    let fmt = |at: libc::time_t, f: &std::ffi::CStr| unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&at, &mut tm);
        let mut buf = [0u8; 64];
        let n = libc::strftime(buf.as_mut_ptr() as *mut libc::c_char, buf.len(), f.as_ptr(), &tm);
        String::from_utf8_lossy(&buf[..n]).into_owned()
    };
    let today = now.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()) as libc::time_t;
    if fmt(secs, c"%Y%j") == fmt(today, c"%Y%j") {
        format!("today {}", fmt(secs, c"%H:%M"))
    } else {
        fmt(secs, c"%b %d")
    }
}

/// A path as it is said: home as ~.
fn said(path: &Path) -> String {
    let home = crate::pty::home();
    match path.strip_prefix(&home) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".into(),
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    }
}

/// A URL's site and the rest of it.
pub(super) fn site_of(url: &str) -> (String, String) {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    match rest.find('/') {
        Some(i) => (rest[..i].to_string(), rest[i..].to_string()),
        None => (rest.to_string(), String::new()),
    }
}

/// The lines a file's card shows: round line `at` (two before, two after)
/// or its first six; None for one that is not text.
pub(super) fn file_lines(path: &Path, at: Option<u32>) -> Option<Vec<(u32, String)>> {
    use std::io::{BufRead, Read};
    let mut head = Vec::new();
    std::fs::File::open(path).ok()?.take(8192).read_to_end(&mut head).ok()?;
    if head.contains(&0) {
        return None;
    }
    let (from, to) = match at {
        Some(n) => (n.saturating_sub(2).max(1), n + 2),
        None => (1, 6),
    };
    let reader = std::io::BufReader::new(std::fs::File::open(path).ok()?);
    let mut out = Vec::new();
    for (i, line) in reader.split(b'\n').enumerate() {
        let n = i as u32 + 1;
        if n > to || i > 200_000 {
            break;
        }
        let Ok(line) = line else { break };
        if n >= from {
            let text = String::from_utf8_lossy(&line).replace('\t', "    ").trim_end_matches('\r').to_string();
            out.push((n, text.chars().take(160).collect()));
        }
    }
    Some(out)
}

/// What is in a folder, folders first, each by name (hidden ones left
/// out): the first `keep`, how many there are, and the pictures and
/// videos among them.
pub(super) fn folder_items(dir: &Path, keep: usize) -> (Vec<(String, bool)>, usize, Vec<PathBuf>) {
    let mut all: Vec<(String, bool)> = Vec::new();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten().take(5000) {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let is_dir = e.file_type().is_ok_and(|t| t.is_dir()) || e.path().is_dir();
        all.push((name, is_dir));
    }
    all.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.to_lowercase().cmp(&b.0.to_lowercase())));
    let media: Vec<PathBuf> = all.iter().filter(|(n, d)| !d && media_of(Path::new(n)).is_some()).map(|(n, _)| dir.join(n)).collect();
    let count = all.len();
    all.truncate(keep);
    (all, count, media)
}

/// A PNG's pixels, opaque (see over), shrunk to fit `fit` if it is larger.
pub(super) fn decode_png(bytes: &[u8], fit: (u32, u32)) -> Option<Pic> {
    let mut d = png::Decoder::new(std::io::Cursor::new(bytes));
    d.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut r = d.read_info().ok()?;
    let mut buf = vec![0u8; r.output_buffer_size()?];
    let info = r.next_frame(&mut buf).ok()?;
    let (w, h) = (info.width, info.height);
    let ch = match info.color_type {
        png::ColorType::Rgba => 4,
        png::ColorType::Rgb => 3,
        png::ColorType::GrayscaleAlpha => 2,
        png::ColorType::Grayscale => 1,
        _ => return None,
    };
    let px_at = |x: u32, y: u32| -> u32 {
        let i = ((y * w + x) * ch) as usize;
        let (r, g, b, a) = match ch {
            4 => (buf[i], buf[i + 1], buf[i + 2], buf[i + 3]),
            3 => (buf[i], buf[i + 1], buf[i + 2], 255),
            2 => (buf[i], buf[i], buf[i], buf[i + 1]),
            _ => (buf[i], buf[i], buf[i], 255),
        };
        // Transparent parts over the card's dark.
        let over = |c: u8| (c as u32 * a as u32 + 0x20 * (255 - a as u32)) / 255;
        0xFF00_0000 | (over(r) << 16) | (over(g) << 8) | over(b)
    };
    let k = (w as f32 / fit.0 as f32).max(h as f32 / fit.1 as f32).max(1.0);
    let (tw, th) = (((w as f32 / k) as u32).max(1), ((h as f32 / k) as u32).max(1));
    let mut px = Vec::with_capacity((tw * th) as usize);
    for y in 0..th {
        for x in 0..tw {
            px.push(px_at(((x as f32 + 0.5) * k) as u32 % w.max(1), ((y as f32 + 0.5) * k) as u32 % h.max(1)));
        }
    }
    Some(Pic { w: tw, h: th, px })
}

/// What jog says of a file, from `jog --info`'s line: after the name,
/// the shape left out (`2416×1464 · PNG · 201 KB`).
pub(super) fn info_words(line: &str, path: &Path) -> String {
    let p = path.display().to_string();
    let rest = line.trim().strip_prefix(&p).and_then(|r| r.strip_prefix(':')).unwrap_or(line).trim();
    // The ratio after the size, "(1.65:1)", says what the size does.
    let mut out = String::new();
    let mut skip = false;
    for ch in rest.chars() {
        match ch {
            '(' => skip = true,
            ')' if skip => skip = false,
            _ if !skip => out.push(ch),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ").replace(" ·", "  ·")
}

/// A video's length in what jog says of it (`0:12`).
pub(super) fn length_in(meta: &str) -> Option<&str> {
    meta.split_whitespace().find(|w| w.contains(':') && w.split(':').all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit())))
}

impl App {
    /// The card of the link lit, made now.
    pub(super) fn make_card(&mut self) -> Option<Card> {
        let link = self.link.clone()?;
        let p = self.panes.get(&link.pane)?;
        let (cw, ch) = (self.fonts.cell_w, self.fonts.cell_h);
        // The row of it the pointer is on, else its first.
        let rows: Vec<Rect> = link.spans.iter().map(|s| Rect { x: p.content.x + s.x0 as i32 * cw, y: p.content.y + s.y as i32 * ch, w: (s.x1 - s.x0 + 1) as i32 * cw, h: ch }).collect();
        let (px, py) = self.pointer;
        let anchor = rows.iter().find(|r| py >= r.y && py < r.y + r.h).or(rows.first()).copied()?;
        let _ = px;
        let now = SystemTime::now();
        // A plain click opens it, so Open needs no hint; in a program that
        // takes the mouse, it is a Ctrl click.
        let open_hint = if self.mouse_to_program(link.pane) { "Ctrl click" } else { "" };
        let b = |label: &str, hint: &'static str, act: Do| Button { label: label.into(), hint, act };
        let mut card = Card { link: link.clone(), anchor, icon: icons::FILE, name: String::new(), place: String::new(), meta: String::new(), media: None, body: Body::None, buttons: Vec::new(), rect: Rect::default(), hits: Vec::new(), lit: None, copied: None };
        match &link.target {
            Target::Url(url) => {
                let (site, rest) = site_of(url);
                card.icon = icons::GLOBE;
                card.name = site;
                card.body = if rest.len() > 1 { Body::Line(rest) } else { Body::None };
                card.buttons = vec![b("Open", open_hint, Do::Open), b("Copy link", "", Do::Copy(url.clone()))];
            }
            Target::Folder(dir) => {
                let (items, count, media) = folder_items(dir, 12);
                let files = items.iter().filter(|(_, d)| !d).count().max(count.saturating_sub(items.iter().filter(|(_, d)| *d).count()));
                card.icon = icons::FOLDER;
                card.name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| said(dir));
                card.place = dir.parent().map(said).unwrap_or_default();
                if !media.is_empty() && media.len() * 2 >= files {
                    card.meta = format!("{} pictures", media.len());
                    let shown: Vec<PathBuf> = media.into_iter().take(6).collect();
                    for m in &shown {
                        self.card_ask(m, self.thumb_size(GRID));
                    }
                    card.body = Body::Pictures(shown);
                    card.buttons = vec![b("Open a pane here", open_hint, Do::Open), b("Open in jog", "", Do::Jog(dir.clone())), b("Copy path", "", Do::Copy(dir.display().to_string()))];
                } else {
                    card.meta = format!("{count} item{}", if count == 1 { "" } else { "s" });
                    card.body = Body::Items { more: count.saturating_sub(items.len()), items };
                    card.buttons = vec![b("Open a pane here", open_hint, Do::Open), b("Copy path", "", Do::Copy(dir.display().to_string()))];
                }
            }
            Target::File(path, line) => {
                let meta = std::fs::metadata(path).ok();
                let size = meta.as_ref().map_or(0, |m| m.len());
                let changed = meta.as_ref().and_then(|m| m.modified().ok());
                card.name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                card.place = path.parent().map(said).unwrap_or_default();
                card.meta = format!("{}{}", human_size(size), changed.map(|t| format!("  ·  {}", human_when(t, now))).unwrap_or_default());
                let copy_path = path.display().to_string();
                if let Some(kind) = media_of(path) {
                    card.icon = if kind == Media::Video { icons::VIDEO } else { icons::PICTURE };
                    card.media = Some((path.clone(), kind));
                    card.body = Body::Picture { video: kind == Media::Video };
                    self.card_ask(path, self.thumb_size(BIG));
                    self.card_info(path);
                    if let Some(said) = self.card_infos.get(path) {
                        card.meta = said.clone();
                    }
                    let open = if jog() { "Open in jog" } else { "Open" };
                    card.buttons = vec![b(open, open_hint, Do::Open), b("Copy path", "", Do::Copy(copy_path))];
                    if kind == Media::Picture {
                        card.buttons.push(b("Copy image", "", Do::CopyImage(path.clone())));
                    }
                } else {
                    card.icon = icons::FILE;
                    let lines = file_lines(path, *line);
                    if let Some(lines) = lines.filter(|l| !l.is_empty()) {
                        card.body = Body::Lines { lines, at: *line };
                    }
                    if let Some(n) = line {
                        card.meta = format!("line {n}  ·  {}", card.meta);
                    }
                    let open = line.map_or("Open".to_string(), |n| format!("Open at line {n}"));
                    card.buttons = vec![b(&open, open_hint, Do::Open), b("Copy path", "", Do::Copy(copy_path))];
                    // Just written (a program said it saved it): its contents
                    // are the likelier thing to want; else its name.
                    let fresh = changed.is_some_and(|t| now.duration_since(t).unwrap_or_default() < Duration::from_secs(600));
                    match (fresh && size <= 1 << 20, std::fs::read_to_string(path)) {
                        (true, Ok(text)) => card.buttons.push(b("Copy contents", "", Do::Copy(text))),
                        _ => card.buttons.push(b("Copy name", "", Do::Copy(card.name.clone()))),
                    }
                }
            }
        }
        Some(card)
    }

    fn thumb_size(&self, (w, h): (f32, f32)) -> (u32, u32) {
        (self.px(w).max(1) as u32, self.px(h).max(1) as u32)
    }

    /// A picture of `path` fitting `size`, asked of jog on a thread of its
    /// own (a PNG read here without jog), unless asked already.
    pub(super) fn card_ask(&mut self, path: &Path, size: (u32, u32)) {
        let key = (path.to_path_buf(), size);
        if self.card_thumbs.contains_key(&key) {
            return;
        }
        self.card_thumbs.insert(key, Thumb::Waiting);
        let (tx, proxy, path) = (self.card_tx.clone(), self.proxy.clone(), path.to_path_buf());
        std::thread::spawn(move || {
            let png = if jog() {
                std::process::Command::new("jog").arg("--thumb").arg(format!("{}x{}", size.0, size.1)).arg(&path).stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null()).output().ok().filter(|o| o.status.success()).map(|o| o.stdout)
            } else if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("png")) {
                std::fs::read(&path).ok()
            } else {
                None
            };
            let pic = png.and_then(|b| decode_png(&b, size));
            let _ = tx.send(Made::Thumb(path, size, pic));
            let _ = proxy.send_event(());
        });
    }

    /// What jog says of `path` (its size, length, format), asked once.
    pub(super) fn card_info(&mut self, path: &Path) {
        if !jog() || self.card_infos.contains_key(path) || self.card_info_asked.contains(path) {
            return;
        }
        self.card_info_asked.insert(path.to_path_buf());
        let (tx, proxy, path) = (self.card_tx.clone(), self.proxy.clone(), path.to_path_buf());
        std::thread::spawn(move || {
            let out = std::process::Command::new("jog").arg("--info").arg(&path).stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null()).output();
            if let Some(o) = out.ok().filter(|o| o.status.success()) {
                let line = String::from_utf8_lossy(&o.stdout).lines().next().unwrap_or("").to_string();
                let words = info_words(&line, &path);
                if !words.is_empty() {
                    let _ = tx.send(Made::Info(path, words));
                    let _ = proxy.send_event(());
                }
            }
        });
    }

    /// What the workers made, taken in; the card made once the pointer has
    /// rested on its link, and a "Copied" let go. When to look again, if a
    /// card is waiting to open.
    pub(super) fn card_tick(&mut self) -> Option<Instant> {
        let mut changed = false;
        while let Ok(m) = self.card_rx.try_recv() {
            match m {
                Made::Thumb(path, size, pic) => {
                    self.card_thumbs.insert((path, size), pic.map_or(Thumb::Missing, |p| Thumb::Ready(std::rc::Rc::new(p))));
                }
                Made::Info(path, words) => {
                    if let Some(c) = self.card.as_mut().filter(|c| c.media.as_ref().is_some_and(|(p, _)| *p == path)) {
                        c.meta = words.clone();
                    }
                    self.card_infos.insert(path, words);
                }
            }
            changed = true;
        }
        let now = Instant::now();
        if let Some(c) = self.card.as_mut() {
            if c.copied.as_ref().is_some_and(|(_, at)| now.duration_since(*at) >= COPIED_FOR) {
                c.copied = None;
                changed = true;
            }
        }
        let mut next = self.card.as_ref().and_then(|c| c.copied.as_ref().map(|(_, at)| *at + COPIED_FOR));
        match self.card_due {
            Some(due) if due <= now => {
                self.card_due = None;
                if self.link.is_some() && self.card.is_none() {
                    self.card = self.make_card();
                    changed = true;
                }
            }
            Some(due) => next = Some(next.map_or(due, |n| n.min(due))),
            None => {}
        }
        if changed && self.card.is_some() {
            self.full = true;
            self.redraw();
        }
        next
    }

    /// The card gone (a key, the pointer leaving it and its link).
    pub(super) fn close_card(&mut self) {
        self.card_due = None;
        if self.card.take().is_some() {
            self.full = true;
            self.redraw();
        }
    }

    /// The pointer over the card: its button lit, the hand on one. True
    /// when it is on the card. Off both the card and its link, the card goes.
    pub(super) fn card_hover(&mut self, x: i32, y: i32) -> bool {
        let Some(card) = self.card.as_mut() else { return false };
        let slack = (self.scale * 4.0) as i32;
        let near = Rect { x: card.rect.x - slack, y: card.rect.y - slack, w: card.rect.w + 2 * slack, h: card.rect.h + 2 * slack };
        if near.contains(x, y) {
            let lit = card.hits.iter().find(|(r, _)| r.contains(x, y)).map(|(_, d)| d.clone());
            if lit != card.lit {
                card.lit = lit.clone();
                self.full = true;
                self.redraw();
            }
            if let Some(w) = &self.window {
                w.set_cursor(if lit.is_some() { CursorIcon::Pointer } else { CursorIcon::Default });
            }
            return true;
        }
        let (anchor, target) = (card.anchor, card.link.target.clone());
        if !anchor.contains(x, y) && self.link_at_point((x, y)).is_none_or(|l| l.target != target) {
            self.close_card();
            self.link_cell = None;
        }
        false
    }

    /// A click on the card: what its button does. True when it was on it.
    pub(super) fn card_click(&mut self) -> bool {
        let (x, y) = self.pointer;
        let Some(card) = self.card.as_ref() else { return false };
        if !card.rect.contains(x, y) {
            return false;
        }
        let Some(act) = card.hits.iter().find(|(r, _)| r.contains(x, y)).map(|(_, d)| d.clone()) else { return true };
        match act.clone() {
            Do::Open => {
                self.link = Some(card.link.clone());
                self.close_card();
                self.open_link();
            }
            Do::Jog(p) => {
                open_in_jog(&p);
                self.close_card();
            }
            Do::Copy(text) => {
                self.clip_set(text, false);
                self.card_copied(act);
            }
            Do::CopyImage(path) => {
                copy_image(path);
                self.card_copied(act);
            }
            Do::Fold => {
                self.card_folded = !self.card_folded;
                let _ = std::fs::create_dir_all(persist::state_dir());
                let _ = std::fs::write(persist::state_dir().join("card"), if self.card_folded { "folded\n" } else { "open\n" });
                self.full = true;
                self.redraw();
            }
        }
        true
    }

    fn card_copied(&mut self, act: Do) {
        if let Some(c) = self.card.as_mut() {
            c.copied = Some((act, Instant::now()));
        }
        self.full = true;
        self.redraw();
    }

    /// The card, over all else but the toasts and tooltips.
    pub(super) fn draw_card(&mut self) {
        let Some(mut card) = self.card.take() else { return };
        let c = self.cur_theme.chrome();
        let bg = self.cur_theme.bg;
        let scale = self.scale;
        let px = |v: f32| (v * scale).round() as i32;
        let folded = self.card_folded;
        let (sh, uh, mh) = (self.fonts.small.height, self.fonts.ui.height, self.fonts.mono.height);
        let pad = px(12.0);
        let gap = px(8.0);
        let ih = px(14.0);
        let head_h = uh.max(px(22.0)) + px(14.0);
        let btn_h = px(24.0);
        let chev = px(22.0);
        let margin = px(6.0);
        let copied = card.copied.as_ref().map(|(d, _)| d.clone());
        let label = |b: &Button| if copied.as_ref() == Some(&b.act) { "Copied".to_string() } else { b.label.clone() };
        let btn_w = |app: &mut App, b: &Button, hint: bool| {
            // By its own label, "Copied" shown in it: the card does not move.
            let mut w = app.fonts.small.width(&b.label).max(app.fonts.small.width("Copied")) + px(18.0);
            if hint && !b.hint.is_empty() {
                w += app.fonts.small.width(b.hint) + px(8.0);
            }
            w
        };
        // Folded: one line, its first two buttons in it.
        let folded_btns: Vec<usize> = (0..card.buttons.len().min(2)).collect();
        let thumb = card.media.as_ref().and_then(|(p, _)| match self.card_thumbs.get(&(p.clone(), self.thumb_size(BIG))) {
            Some(Thumb::Ready(pic)) => Some(pic.clone()),
            _ => None,
        });
        let name_w = self.fonts.ui.width(&card.name);
        let meta_w = self.fonts.small.width(&card.meta);
        let place_w = self.fonts.small.width(&card.place).min(px(220.0));
        let max_w = self.canvas.width - 2 * margin;
        let w = if folded {
            let mut w = pad + px(28.0).max(ih) + gap + name_w + gap + place_w + px(16.0) + meta_w + px(10.0);
            for &i in &folded_btns {
                w += btn_w(self, &card.buttons[i], true) + px(4.0);
            }
            (w + px(6.0) + chev + pad).min(max_w)
        } else {
            px(470.0).min(max_w)
        };
        let inner = w - 2 * pad;
        let body_h = if folded {
            0
        } else {
            match &card.body {
                Body::None => 0,
                Body::Line(_) => sh + px(10.0),
                Body::Lines { lines, .. } => lines.len() as i32 * (mh + px(2.0)) + px(12.0),
                Body::Items { items, more } => (items.len() + usize::from(*more > 0)).div_ceil(3) as i32 * (sh + px(6.0)) + px(12.0),
                Body::Picture { .. } => {
                    let pic_h = match &thumb {
                        Some(t) => ((inner as f32 * t.h as f32 / t.w.max(1) as f32) as i32).min(px(BIG.1)),
                        None => inner * 9 / 16,
                    };
                    pic_h + px(4.0)
                }
                Body::Pictures(ps) => ps.len().div_ceil(3) as i32 * (px(84.0) + px(6.0)) + px(4.0),
            }
        };
        let foot_h = if folded { 0 } else { btn_h + px(20.0) };
        let h = head_h + body_h + foot_h;
        // Under the row the pointer is on; over it when there is no room below.
        let x = card.anchor.x.clamp(margin, (self.canvas.width - w - margin).max(margin));
        let below = card.anchor.y + card.anchor.h;
        let y = if below + h + margin > self.canvas.height { (card.anchor.y - h).max(margin) } else { below };
        let r = Rect { x, y, w, h };
        let s = px(16.0);
        let area = Rect { x: r.x - s, y: r.y - s, w: r.w + 2 * s, h: r.h + 2 * s };
        self.float_save(area);
        self.canvas.panel(r, px(9.0), c.panel, c.edge);
        let mut hits: Vec<(Rect, Do)> = Vec::new();
        let lit = card.lit.clone();

        // Its head: what it is, its name and where, its details, the chevron.
        let mid = r.y + head_h / 2;
        let mut hx = r.x + pad;
        if let (true, Some(t)) = (folded, &thumb) {
            let d = Rect { x: hx, y: mid - px(9.0), w: px(28.0), h: px(18.0) };
            let src = cover(t, d);
            self.canvas.picture(&t.px, t.w, src, d, r);
            hx += d.w + gap;
        } else {
            let ink = if card.icon == icons::FOLDER { 0x61AFEF } else { c.dim };
            self.canvas.icon_in(card.icon, Rect { x: hx, y: mid - ih / 2, w: ih, h: ih }, ih, ink);
            hx += ih + gap;
        }
        let chev_r = Rect { x: r.x + r.w - pad - chev + px(6.0), y: mid - chev / 2, w: chev, h: chev };
        // Folded, the buttons sit before the chevron.
        let mut right = chev_r.x - px(6.0);
        if folded {
            for &i in folded_btns.iter().rev() {
                let b = &card.buttons[i];
                let bw = btn_w(self, b, true);
                let br = Rect { x: right - bw, y: mid - px(10.0), w: bw, h: px(20.0) };
                self.draw_card_button(br, &label(b), b.hint, i == 0, lit.as_ref() == Some(&b.act), r);
                hits.push((br, b.act.clone()));
                right = br.x - px(4.0);
            }
            right -= px(6.0);
        }
        let meta_x = right - meta_w;
        if !card.meta.is_empty() {
            self.canvas.text(&mut self.fonts.small, &card.meta, meta_x as f32, mid - sh / 2, c.faint, r);
        }
        let name_end = self.canvas.text_fit(&mut self.fonts.ui, &card.name, hx, mid - uh / 2, (meta_x - px(12.0) - hx).max(0), c.text, r);
        if !card.place.is_empty() {
            let px0 = name_end + gap;
            self.canvas.text_fit(&mut self.fonts.small, &card.place, px0, mid - sh / 2, (meta_x - px(12.0) - px0).max(0), c.dim, r);
        }
        if lit == Some(Do::Fold) {
            self.canvas.round_fill(chev_r, px(5.0), c.hover, 255);
        }
        self.canvas.icon_in(if folded { icons::CHEVRON_DOWN } else { icons::CHEVRON_UP }, chev_r, px(12.0), c.dim);
        hits.push((chev_r, Do::Fold));

        if !folded {
            // Its body.
            let by = r.y + head_h;
            let body = Rect { x: r.x + pad, y: by, w: inner, h: body_h };
            match &card.body {
                Body::None => {}
                Body::Line(text) => {
                    self.canvas.text_fit(&mut self.fonts.small, text, body.x, by + px(2.0), inner, c.faint, r);
                }
                Body::Lines { lines, at } => {
                    let well = Rect { x: r.x + 1, y: by, w: r.w - 2, h: body_h };
                    self.canvas.fill(well, bg);
                    let numw = self.fonts.mono.width(&lines.last().map_or(1, |l| l.0).to_string());
                    let mut ly = by + px(6.0);
                    for (n, text) in lines {
                        let here = Some(*n) == *at;
                        if here {
                            self.canvas.round_fill(Rect { x: r.x + 1, y: ly - px(1.0), w: r.w - 2, h: mh + px(2.0) }, 0, 0x3E63DD, 40);
                        }
                        let num = n.to_string();
                        let nx = body.x + numw - self.fonts.mono.width(&num);
                        self.canvas.text(&mut self.fonts.mono, &num, nx as f32, ly, if here { c.dim } else { mix(bg, c.faint, 160) }, r);
                        let tx = body.x + numw + px(12.0);
                        self.canvas.text_fit(&mut self.fonts.mono, text, tx, ly, (r.x + r.w - pad - tx).max(0), if here { c.text } else { c.dim }, r);
                        ly += mh + px(2.0);
                    }
                }
                Body::Items { items, more } => {
                    let well = Rect { x: r.x + 1, y: by, w: r.w - 2, h: body_h };
                    self.canvas.fill(well, bg);
                    let colw = inner / 3;
                    let rowh = sh + px(6.0);
                    let small_ih = px(12.0);
                    let mut all: Vec<(String, Option<bool>)> = items.iter().map(|(n, d)| (n.clone(), Some(*d))).collect();
                    if *more > 0 {
                        all.push((format!("and {more} more"), None));
                    }
                    for (i, (name, dir)) in all.iter().enumerate() {
                        let cx = body.x + (i as i32 % 3) * colw;
                        let cy = by + px(6.0) + (i as i32 / 3) * rowh;
                        let mut tx = cx;
                        if let Some(d) = dir {
                            self.canvas.icon_in(if *d { icons::FOLDER } else { icons::FILE }, Rect { x: cx, y: cy + (sh - small_ih) / 2, w: small_ih, h: small_ih }, small_ih, if *d { 0x61AFEF } else { c.faint });
                            tx += small_ih + px(6.0);
                        }
                        let ink = match dir {
                            Some(true) => mix(c.text, 0x61AFEF, 60),
                            Some(false) => c.dim,
                            None => c.faint,
                        };
                        self.canvas.text_fit(&mut self.fonts.small, name, tx, cy, (cx + colw - px(6.0) - tx).max(0), ink, r);
                    }
                }
                Body::Picture { video, .. } => {
                    let d = Rect { x: body.x, y: by, w: inner, h: body_h - px(4.0) };
                    match &thumb {
                        Some(t) => {
                            // As it is, centered in its room: a tall one narrower.
                            let k = (d.w as f32 / t.w as f32).min(d.h as f32 / t.h as f32);
                            let (dw, dh) = ((t.w as f32 * k) as i32, (t.h as f32 * k) as i32);
                            let dest = Rect { x: d.x + (d.w - dw) / 2, y: d.y + (d.h - dh) / 2, w: dw, h: dh };
                            self.canvas.fill(d, bg);
                            self.canvas.picture(&t.px, t.w, (0, 0, t.w, t.h), dest, r);
                        }
                        None => self.canvas.round_fill(d, px(6.0), bg, 255),
                    }
                    if *video {
                        let pr = px(26.0);
                        let disc = Rect { x: d.x + d.w / 2 - pr, y: d.y + d.h / 2 - pr, w: 2 * pr, h: 2 * pr };
                        self.canvas.round_fill(disc, pr, 0x000000, 115);
                        self.canvas.icon_in(icons::PLAY, disc, px(20.0), 0xFFFFFF);
                        if let Some(len) = length_in(&card.meta) {
                            let lw = self.fonts.small.width(len) + px(14.0);
                            let badge = Rect { x: d.x + d.w - lw - px(8.0), y: d.y + d.h - px(28.0), w: lw, h: px(20.0) };
                            self.canvas.round_fill(badge, px(4.0), 0x000000, 150);
                            self.canvas.text(&mut self.fonts.small, len, (badge.x + px(7.0)) as f32, badge.y + (badge.h - sh) / 2, 0xF2F2F3, r);
                        }
                    }
                }
                Body::Pictures(ps) => {
                    let colw = (inner - 2 * px(6.0)) / 3;
                    let size = self.thumb_size(GRID);
                    for (i, p) in ps.iter().enumerate() {
                        let d = Rect { x: body.x + (i as i32 % 3) * (colw + px(6.0)), y: by + (i as i32 / 3) * (px(84.0) + px(6.0)), w: colw, h: px(84.0) };
                        match self.card_thumbs.get(&(p.clone(), size)) {
                            Some(Thumb::Ready(t)) => {
                                let t = t.clone();
                                let src = cover(&t, d);
                                self.canvas.picture(&t.px, t.w, src, d, r);
                            }
                            _ => self.canvas.round_fill(d, px(5.0), bg, 255),
                        }
                    }
                }
            }
            // Its buttons.
            let fy = r.y + head_h + body_h + px(10.0);
            let mut bx = r.x + pad;
            for (i, b) in card.buttons.iter().enumerate() {
                let bw = btn_w(self, b, true);
                let br = Rect { x: bx, y: fy, w: bw, h: btn_h };
                self.draw_card_button(br, &label(b), b.hint, i == 0, lit.as_ref() == Some(&b.act), r);
                hits.push((br, b.act.clone()));
                bx += bw + px(6.0);
            }
        }
        card.rect = r;
        card.hits = hits;
        self.card = Some(card);
        self.damage.push(area);
    }

    fn draw_card_button(&mut self, br: Rect, label: &str, hint: &str, primary: bool, lit: bool, clip: Rect) {
        let c = self.cur_theme.chrome();
        let radius = (6.0 * self.scale) as i32;
        if primary {
            self.canvas.round_fill(br, radius, if lit { mix(c.hover, c.text, 30) } else { c.hover }, 255);
        } else {
            if lit {
                self.canvas.round_fill(br, radius, c.field, 255);
            }
            self.canvas.ring(br, radius, 1, c.edge);
        }
        let sh = self.fonts.small.height;
        let x0 = br.x + (9.0 * self.scale) as i32;
        let end = self.canvas.text(&mut self.fonts.small, label, x0 as f32, br.y + (br.h - sh) / 2, c.text, clip);
        if !hint.is_empty() {
            self.canvas.text(&mut self.fonts.small, hint, (end + (8.0 * self.scale) as i32) as f32, br.y + (br.h - sh) / 2, c.faint, clip);
        }
    }
}

/// The part of a picture that fills `d` as its middle, the rest cut.
fn cover(t: &Pic, d: Rect) -> (u32, u32, u32, u32) {
    let want = d.w as f32 / d.h.max(1) as f32;
    let have = t.w as f32 / t.h.max(1) as f32;
    if have > want {
        let w = (t.h as f32 * want) as u32;
        ((t.w - w.min(t.w)) / 2, 0, w.min(t.w).max(1), t.h)
    } else {
        let h = (t.w as f32 / want) as u32;
        (0, (t.h - h.min(t.h)) / 2, t.w, h.min(t.h).max(1))
    }
}

/// A picture put on the clipboard as a PNG (a picture of another kind made
/// one by jog), by xclip or wl-copy, on a thread of its own.
fn copy_image(path: PathBuf) {
    std::thread::spawn(move || {
        let png = if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("png")) {
            std::fs::read(&path).ok()
        } else if jog() {
            std::process::Command::new("jog").args(["--thumb", "8192x8192"]).arg(&path).stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null()).output().ok().filter(|o| o.status.success()).map(|o| o.stdout)
        } else {
            None
        };
        let Some(png) = png else { return };
        let mut cmd = if std::env::var_os("WAYLAND_DISPLAY").is_some() {
            let mut c = std::process::Command::new("wl-copy");
            c.args(["--type", "image/png"]);
            c
        } else {
            let mut c = std::process::Command::new("xclip");
            c.args(["-selection", "clipboard", "-t", "image/png", "-i"]);
            c
        };
        if let Ok(mut child) = cmd.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn() {
            use std::io::Write;
            if let Some(mut stdin) = child.stdin.take() {
                let _ = stdin.write_all(&png);
            }
            let _ = child.wait();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_url_is_its_site_and_the_rest() {
        assert_eq!(site_of("https://accounts.google.com/o/oauth2/auth?x=1"), ("accounts.google.com".into(), "/o/oauth2/auth?x=1".into()));
        assert_eq!(site_of("https://example.com"), ("example.com".into(), String::new()));
    }

    #[test]
    fn pictures_and_videos_are_known_by_their_names() {
        assert_eq!(media_of(Path::new("a/red.PNG")), Some(Media::Picture));
        assert_eq!(media_of(Path::new("green.mp4")), Some(Media::Video));
        assert_eq!(media_of(Path::new("notes.txt")), None);
        assert_eq!(media_of(Path::new("Makefile")), None);
    }

    #[test]
    fn what_jog_says_is_kept_less_its_name_and_ratio() {
        let p = Path::new("/x/green.mp4");
        assert_eq!(info_words("/x/green.mp4: 1280×720 (16:9) · 0:12 · H.264 · 30 fps · 0.5 Mb/s · 710 KB", p), "1280×720  · 0:12  · H.264  · 30 fps  · 0.5 Mb/s  · 710 KB");
        assert_eq!(length_in("1280×720  · 0:12  · H.264"), Some("0:12"));
        assert_eq!(length_in("2416×1464  · PNG  · 201 KB"), None);
    }

    #[test]
    fn a_file_s_lines_are_those_round_its_line() {
        let dir = std::env::temp_dir().join(format!("jot-card-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let f = dir.join("t.rs");
        std::fs::write(&f, (1..=50).map(|n| format!("line {n}\n")).collect::<String>()).unwrap();
        let got = file_lines(&f, Some(42)).unwrap();
        assert_eq!(got.iter().map(|l| l.0).collect::<Vec<_>>(), vec![40, 41, 42, 43, 44]);
        assert_eq!(file_lines(&f, None).unwrap().len(), 6);
        std::fs::write(dir.join("b.bin"), [0u8, 1, 2, 3]).unwrap();
        assert!(file_lines(&dir.join("b.bin"), None).is_none());
        let (items, count, media) = folder_items(&dir, 12);
        assert_eq!(count, 2);
        assert!(items.iter().any(|(n, _)| n == "t.rs") && media.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_change_is_said_as_a_person_would() {
        let now = SystemTime::now();
        assert_eq!(human_when(now - Duration::from_secs(5), now), "just now");
        assert_eq!(human_when(now - Duration::from_secs(300), now), "5 min ago");
        assert_eq!(human_size(92), "92 B");
        assert_eq!(human_size(8 * 1024), "8 KB");
    }
}

#[cfg(test)]
mod png_tests {
    #[test]
    fn a_png_is_read_opaque_and_shrunk_to_fit() {
        // 4 by 2, all green, as jog's thumbnails are RGB.
        let mut bytes = Vec::new();
        {
            let mut e = png::Encoder::new(&mut bytes, 4, 2);
            e.set_color(png::ColorType::Rgb);
            e.set_depth(png::BitDepth::Eight);
            let mut w = e.write_header().unwrap();
            w.write_image_data(&[0x30, 0xA4, 0x6C].repeat(8)).unwrap();
        }
        let pic = super::decode_png(&bytes, (2, 2)).expect("read");
        assert_eq!((pic.w, pic.h), (2, 1));
        // Opaque: canvas::picture draws nothing of a pixel without alpha.
        assert_eq!(pic.px[0], 0xFF30A46C);
    }
}
