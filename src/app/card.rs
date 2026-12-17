

//! A link's or a path's card ("B" on the "jot: link card rework" canvas):
//! rested on a moment (CARD_AFTER), a link gets a strip of buttons right
//! over the pointer, above the link (under it with no room above), each
//! an icon and a word (strip_of): Copy always (the URL, the path with its
//! line), a ⌄ with the other ways to copy it, what that kind is for, Peek
//! for what has something to show, a ⋮ with the rest. On Peek, or rested on PEEK_AFTER
//! longer, the peek, on top of the strip: a picture or a video (made by
//! jog, `jog --thumb`; a video's play mark and length, a picture's size,
//! as `jog --info` says them), a file's lines (or those round the line it
//! is named at, that line lit), a folder's names
//! (one mostly of pictures, a grid of them). A URL has no peek. Without
//! jog, a PNG is read here and the rest have no picture.
//!
//! The strip and the peek stay while the pointer is on the link or on
//! them, and go as it leaves, or with a key. A click on the peek opens the
//! link.

use super::links::{Link, Target};
use super::*;
use crate::canvas::{icons, mix};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// How long the pointer rests on a link before its card opens.
pub(super) const CARD_AFTER: Duration = Duration::from_millis(600);
/// How long a button says "Copied".
const COPIED_FOR: Duration = Duration::from_millis(1200);

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Media {
    Picture,
    Video,
}

/// Pack 2..=4 lowercase ASCII extension bytes into a single `u32` for O(1) dispatch.
#[inline(always)]
const fn pack_ext(b: &[u8]) -> u32 {
    match b.len() {
        2 => (b[0] as u32) | ((b[1] as u32) << 8),
        3 => (b[0] as u32) | ((b[1] as u32) << 8) | ((b[2] as u32) << 16),
        4 => (b[0] as u32) | ((b[1] as u32) << 8) | ((b[2] as u32) << 16) | ((b[3] as u32) << 24),
        _ => 0,
    }
}

#[inline(always)]
fn classify_media_ext(ext: &[u8]) -> Option<Media> {
    let key = match ext.len() {
        2 => (ext[0].to_ascii_lowercase() as u32) | ((ext[1].to_ascii_lowercase() as u32) << 8),
        3 => (ext[0].to_ascii_lowercase() as u32)
            | ((ext[1].to_ascii_lowercase() as u32) << 8)
            | ((ext[2].to_ascii_lowercase() as u32) << 16),
        4 => (ext[0].to_ascii_lowercase() as u32)
            | ((ext[1].to_ascii_lowercase() as u32) << 8)
            | ((ext[2].to_ascii_lowercase() as u32) << 16)
            | ((ext[3].to_ascii_lowercase() as u32) << 24),
        _ => return None,
    };
    const K_PNG: u32 = pack_ext(b"png");
    const K_JPG: u32 = pack_ext(b"jpg");
    const K_JPEG: u32 = pack_ext(b"jpeg");
    const K_GIF: u32 = pack_ext(b"gif");
    const K_WEBP: u32 = pack_ext(b"webp");
    const K_BMP: u32 = pack_ext(b"bmp");
    const K_TIF: u32 = pack_ext(b"tif");
    const K_TIFF: u32 = pack_ext(b"tiff");
    const K_HEIC: u32 = pack_ext(b"heic");
    const K_HEIF: u32 = pack_ext(b"heif");
    const K_AVIF: u32 = pack_ext(b"avif");
    const K_JXL: u32 = pack_ext(b"jxl");
    const K_ICO: u32 = pack_ext(b"ico");
    const K_TGA: u32 = pack_ext(b"tga");
    const K_QOI: u32 = pack_ext(b"qoi");
    const K_EXR: u32 = pack_ext(b"exr");
    const K_HDR: u32 = pack_ext(b"hdr");
    const K_DNG: u32 = pack_ext(b"dng");
    const K_CR2: u32 = pack_ext(b"cr2");
    const K_NEF: u32 = pack_ext(b"nef");
    const K_ARW: u32 = pack_ext(b"arw");

    const K_MP4: u32 = pack_ext(b"mp4");
    const K_MKV: u32 = pack_ext(b"mkv");
    const K_WEBM: u32 = pack_ext(b"webm");
    const K_MOV: u32 = pack_ext(b"mov");
    const K_AVI: u32 = pack_ext(b"avi");
    const K_M4V: u32 = pack_ext(b"m4v");
    const K_WMV: u32 = pack_ext(b"wmv");
    const K_FLV: u32 = pack_ext(b"flv");
    const K_MPG: u32 = pack_ext(b"mpg");
    const K_MPEG: u32 = pack_ext(b"mpeg");
    const K_TS: u32 = pack_ext(b"ts");
    const K_3GP: u32 = pack_ext(b"3gp");
    const K_OGV: u32 = pack_ext(b"ogv");

    match key {
        K_PNG | K_JPG | K_JPEG | K_GIF | K_WEBP | K_BMP | K_TIF | K_TIFF | K_HEIC | K_HEIF
        | K_AVIF | K_JXL | K_ICO | K_TGA | K_QOI | K_EXR | K_HDR | K_DNG | K_CR2 | K_NEF
        | K_ARW => Some(Media::Picture),
        K_MP4 | K_MKV | K_WEBM | K_MOV | K_AVI | K_M4V | K_WMV | K_FLV | K_MPG | K_MPEG
        | K_TS | K_3GP | K_OGV => Some(Media::Video),
        _ => None,
    }
}

/// Zero-alloc O(1) media classification directly from raw filename bytes.
#[inline]
fn media_of_bytes(name: &[u8]) -> Option<Media> {
    let dot = name.iter().rposition(|&b| b == b'.')?;
    classify_media_ext(&name[dot + 1..])
}

/// A picture or a video, by its name (zero allocation).
pub(super) fn media_of(path: &Path) -> Option<Media> {
    let ext = path.extension()?.to_str()?;
    classify_media_ext(ext.as_bytes())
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

#[derive(Clone)]
pub(super) enum Thumb {
    Waiting,
    Ready(std::rc::Rc<Pic>),
    Missing,
}

/// What a card's worker made: a picture, or what jog says of a file.
pub(super) enum Made {
    Thumb(PathBuf, (u32, u32), Option<Pic>),
    Info(PathBuf, String),
    /// The theme collection there, or not (themes.rs).
    Themes,
    /// A link's picture on the clipboard (its link), or why not
    /// (chipmenu.rs).
    Clipped(Result<String, String>),
    /// A file's text read on another machine (Copy contents), or why not.
    Contents(Result<String, String>),
}

pub(super) enum Body {
    None,
    /// A file's lines, by number, the one it is named at lit.
    Lines { lines: Vec<(u32, String)>, at: Option<u32> },
    /// A folder's names, each whether it is a folder, and how many more.
    Items { items: Vec<(String, bool)>, more: usize },
    Picture { video: bool },
    Pictures(Vec<PathBuf>),
    /// A colour: it, and it as hex, rgb() and hsl() to copy.
    Color { rgb: u32, alpha: u8, forms: [String; 3] },
}

#[derive(Clone, PartialEq, Debug)]
pub(super) enum Do {
    /// The link, as a click on it does.
    Open,
    /// The URL, or the path (a file's line after it).
    Copy(String),
    /// Typed at its pane's prompt, quoted as its shell needs (chipdrag.rs
    /// drop_word): no copying and pasting.
    Insert,
    /// What is in it shown: the picture, the lines, the names.
    Peek,
    /// Copy's ⌄: the other ways to copy it (the menu's Copy as ›).
    As,
    /// The ⋮: its whole menu, as a right click's.
    More,
    /// One of its menu's rows, on the strip: cd here, In a pane, Copy image.
    Chip(crate::palette::ChipDo),
}

/// What a link's strip has, in order (H5 on the "jot: not built yet"
/// canvas): Copy always, first; what that kind of thing is for; the rest
/// behind the ⋮. `machine` is the one it is on, `peek` whether there is
/// something in it to show, `image` whether a picture can be copied.
fn strip_of(link: &Link, machine: usize, peek: bool, image: bool) -> Vec<Do> {
    use crate::palette::ChipDo;
    let here = machine == 0;
    let mut out = vec![Do::Copy(link.target.text())];
    match &link.target {
        Target::Text(_, kind) => {
            if *kind == super::links::Token::Hash {
                out.push(Do::As);
            }
            out.push(Do::Insert);
            return out;
        }
        Target::Url(_) => out.extend([Do::As, Do::Open, Do::Insert]),
        Target::Folder(dir) => {
            out.extend([Do::As, Do::Chip(ChipDo::Cd(link.pane, dir.clone()))]);
            // (A pane can be opened on jot's own machines only.)
            if machine != super::away::ELSEWHERE {
                out.push(Do::Chip(ChipDo::OpenPane(machine, dir.clone())));
            }
        }
        Target::File(path, _) => {
            out.push(Do::As);
            match media_of(path) {
                Some(Media::Picture) if here && image => out.push(Do::Chip(ChipDo::CopyImage(path.clone()))),
                // (A video's Play before Insert: it is what it is for.)
                Some(Media::Video) if here => out.extend([Do::Open, Do::Insert]),
                _ => out.push(Do::Insert),
            }
            // (On another machine there is nothing here to open.)
            if here && !out.contains(&Do::Open) {
                out.push(Do::Open);
            }
        }
    }
    if peek {
        out.push(Do::Peek);
    }
    out.push(Do::More);
    out
}

/// A strip button's icon and its word; the ⌄ and the ⋮ have none.
fn face(act: &Do, link: &Link) -> (char, &'static str) {
    use crate::palette::ChipDo;
    let video = matches!(&link.target, Target::File(p, _) if media_of(p) == Some(Media::Video));
    match act {
        Do::Copy(_) => (icons::COPY, "Copy"),
        Do::As => (icons::CHEVRON_DOWN, ""),
        Do::Insert => (icons::ARROW_DOWN, "Insert"),
        Do::Open if video => (icons::PLAY, "Play"),
        Do::Open => (icons::OPEN, "Open"),
        Do::Peek => (icons::EYE, "Peek"),
        Do::More => (icons::MORE, ""),
        Do::Chip(ChipDo::Cd(..)) => (icons::TERMINAL, "cd here"),
        Do::Chip(ChipDo::OpenPane(..)) => (icons::SPLIT_RIGHT, "In a pane"),
        Do::Chip(_) => (icons::COPY, "Copy image"),
    }
}

pub(super) struct Card {
    pub link: Link,
    /// The row of the link the pointer is on, in the window.
    pub anchor: Rect,
    /// Where the pointer was as it opened (its x), and the link's first
    /// and last rows: the strip opens over the pointer, above the first
    /// row (under the last when there is no room above).
    pub at_x: i32,
    pub first: Rect,
    pub last: Rect,
    /// What jog says of a picture or a video (its size, a video's length).
    pub meta: String,
    /// A picture's or video's, whose details jog gives.
    pub media: Option<(PathBuf, Media)>,
    pub body: Body,
    /// Its buttons, in the order drawn (strip_of).
    pub buttons: Vec<Do>,
    /// Where its buttons are, and the peek when it is shown.
    pub rect: Rect,
    pub peek_rect: Option<Rect>,
    pub hits: Vec<(Rect, Do)>,
    pub lit: Option<Do>,
    /// The ⌄ or the ⋮ whose menu is up: the strip stays, that button lit.
    pub held: Option<Do>,
    pub copied: Option<(Do, Instant)>,
    /// The peek shown: the eye pointed at, or the pointer rested on the
    /// link PEEK_AFTER longer.
    pub peek: bool,
    pub since: Instant,
    pub way: Way,
}

impl Card {
    /// Whether a point is on it: its buttons, or the peek.
    pub(super) fn contains(&self, x: i32, y: i32) -> bool {
        self.rect.contains(x, y) || self.peek_rect.is_some_and(|r| r.contains(x, y))
    }
}

/// The pointer's way from a link to its strip, over what lies between (text,
/// other links): followed as a nested menu follows it to its submenu.
#[derive(Clone, Copy)]
pub(super) struct Way {
    /// The nearest it has been to the strip since it left the link, and when
    /// it last came nearer.
    near: i32,
    moved: Instant,
}

/// How long the pointer may stop on its way, or stray, before it is taken
/// to be going elsewhere.
const WAY: Duration = Duration::from_millis(300);

/// How far a point is from `r`.
fn away(r: Rect, x: i32, y: i32) -> i32 {
    let dx = (r.x - x).max(x - (r.x + r.w)).max(0);
    let dy = (r.y - y).max(y - (r.y + r.h)).max(0);
    ((dx * dx + dy * dy) as f32).sqrt() as i32
}

impl Way {
    pub fn new() -> Way {
        Way { near: i32::MAX, moved: Instant::now() }
    }

    /// The pointer `d` from the strip now: whether it is still on its way
    /// there. Coming nearer it always is; turned back by more than `stray`,
    /// it is not; else for WAY.
    fn on(&mut self, d: i32, stray: i32, now: Instant) -> bool {
        if d < self.near {
            (self.near, self.moved) = (d, now);
            return true;
        }
        d <= self.near.saturating_add(stray) && now.duration_since(self.moved) < WAY
    }
}

/// A button of a strip, as it is drawn.
struct Face<'a> {
    icon: char,
    /// None: its icon alone, narrow (⌄, ⋮).
    word: &'a str,
    w: i32,
    /// The pointer is on it, or its menu is up.
    on: bool,
    /// On a lighter step at rest: what is most often wanted.
    main: bool,
    copied: bool,
}

/// A selection's copy button (as Google Docs and Notion have one): where it
/// is, when it was clicked (a tick, then gone), and whether the pointer is
/// on it.
pub(super) struct SelCopy {
    pub rect: Rect,
    pub copied: Option<Instant>,
    pub lit: bool,
    /// The selection when it names a file or folder where its text is
    /// (links.rs selection_link, "jot: remote panes" board 13): its strip
    /// is then a chip's, Copy file and the rest beside Copy.
    pub link: Option<Link>,
    /// Where it was let go of, the pane and the row: looked at again when
    /// an answer comes from the other machine.
    pub from: Option<(PaneId, u64)>,
    pub at: (i32, i32),
    /// Its buttons as drawn, and the one the pointer is on.
    pub hits: Vec<(Rect, SelDo)>,
    pub on: Option<SelDo>,
}

/// A selection strip's buttons.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum SelDo {
    Copy,
    CopyFile,
    Download,
    More,
}

/// How much longer the pointer rests on a link, its buttons shown, before
/// the peek opens by itself.
const PEEK_AFTER: Duration = Duration::from_millis(1000);

/// The size of a peek's picture, and of one in a folder's grid, in
/// logical pixels.
const BIG: (f32, f32) = (300.0, 300.0);
const GRID: (f32, f32) = (150.0, 90.0);

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn count_newlines_avx2(buf: &[u8]) -> usize {
    use std::arch::x86_64::*;
    let len = buf.len();
    let ptr = buf.as_ptr();
    let v_nl = _mm256_set1_epi8(b'\n' as i8);
    let zero = _mm256_setzero_si256();
    let mut total = 0usize;
    let mut i = 0usize;
    while i + 32 <= len {
        let mut acc = _mm256_setzero_si256();
        let block_end = (i + 255 * 32).min(len & !31);
        while i < block_end {
            let v = _mm256_loadu_si256(ptr.add(i) as *const __m256i);
            let eq = _mm256_cmpeq_epi8(v, v_nl);
            acc = _mm256_sub_epi8(acc, eq);
            i += 32;
        }
        let sad = _mm256_sad_epu8(acc, zero);
        let lo = _mm256_castsi256_si128(sad);
        let hi = _mm256_extracti128_si256(sad, 1);
        let sum = _mm_add_epi64(lo, hi);
        let s0 = _mm_cvtsi128_si64(sum) as usize;
        let s1 = _mm_cvtsi128_si64(_mm_srli_si128(sum, 8)) as usize;
        total += s0 + s1;
    }
    while i < len {
        total += (*ptr.add(i) == b'\n') as usize;
        i += 1;
    }
    total
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn find_nth_newline_avx2(buf: &[u8], need: usize) -> usize {
    use std::arch::x86_64::*;
    let len = buf.len();
    let ptr = buf.as_ptr();
    let v_nl = _mm256_set1_epi8(b'\n' as i8);
    let mut seen = 0usize;
    let mut i = 0usize;
    while i + 32 <= len {
        let v = _mm256_loadu_si256(ptr.add(i) as *const __m256i);
        let mut m = _mm256_movemask_epi8(_mm256_cmpeq_epi8(v, v_nl)) as u32;
        if m != 0 {
            let c = m.count_ones() as usize;
            if seen + c >= need {
                while m != 0 {
                    seen += 1;
                    if seen == need {
                        return i + m.trailing_zeros() as usize + 1;
                    }
                    m &= m - 1;
                }
            }
            seen += c;
        }
        i += 32;
    }
    while i < len {
        if *ptr.add(i) == b'\n' {
            seen += 1;
            if seen == need {
                return i + 1;
            }
        }
        i += 1;
    }
    len
}

#[cfg(target_arch = "x86_64")]
#[inline]
fn has_avx2() -> bool {
    use std::sync::atomic::{AtomicU8, Ordering};
    static CACHED: AtomicU8 = AtomicU8::new(0);
    match CACHED.load(Ordering::Relaxed) {
        1 => false,
        2 => true,
        _ => {
            let ok = is_x86_feature_detected!("avx2");
            CACHED.store(if ok { 2 } else { 1 }, Ordering::Relaxed);
            ok
        }
    }
}

#[inline]
fn count_newlines(buf: &[u8]) -> usize {
    #[cfg(target_arch = "x86_64")]
    if buf.len() >= 32 && has_avx2() {
        return unsafe { count_newlines_avx2(buf) };
    }
    buf.iter().filter(|&&b| b == b'\n').count()
}

#[inline]
fn find_nth_newline(buf: &[u8], need: usize) -> usize {
    #[cfg(target_arch = "x86_64")]
    if buf.len() >= 32 && has_avx2() {
        return unsafe { find_nth_newline_avx2(buf, need) };
    }
    let mut seen = 0usize;
    for (idx, &b) in buf.iter().enumerate() {
        if b == b'\n' {
            seen += 1;
            if seen == need {
                return idx + 1;
            }
        }
    }
    buf.len()
}

/// The lines a file's card shows: round line `at` (two before, two after)
/// or its first six; None for one that is not text.
/// Single-open reused 256 KB buffer + explicit AVX2 newline counting/skipping
/// + zero-copy single-chunk line borrow.
pub(crate) fn file_lines(path: &Path, at: Option<u32>) -> Option<Vec<(u32, String)>> {
    use std::cell::RefCell;
    use std::io::Read;
    // Not a network share's file from the window's thread (fsprobe.rs).
    if crate::fsprobe::is_remote(path) {
        return None;
    }
    let mut file = crate::fsprobe::timed("open", path, || std::fs::File::open(path)).ok()?;
    thread_local! {
        static READ_BUF: RefCell<Vec<u8>> = RefCell::new(vec![0u8; 256 * 1024]);
    }
    READ_BUF.with(|cell| {
        let mut buf = cell.borrow_mut();
        let mut filled = file.read(&mut buf).ok()?;
        let mut pos = 0usize;
        if super::finder::find_byte_fast(&buf[..filled.min(8192)], 0).is_some() {
            return None;
        }
        let (from, to) = match at {
            Some(n) => (n.saturating_sub(2).max(1), n + 2),
            None => (1, 6),
        };
        const MAX_LINE: u32 = 200_001;
        let mut out = Vec::with_capacity((to.saturating_sub(from) + 1) as usize);
        if from > MAX_LINE {
            return Some(out);
        }
        let mut cur_line = 1u32;
        while cur_line < from {
            if pos >= filled {
                filled = match file.read(&mut buf) {
                    Ok(0) | Err(_) => return Some(out),
                    Ok(n) => n,
                };
                pos = 0;
            }
            let slice = &buf[pos..filled];
            let need = (from - cur_line) as usize;
            let nl = count_newlines(slice);
            if nl < need {
                cur_line += nl as u32;
                pos = filled;
            } else {
                pos += find_nth_newline(slice, need);
                cur_line = from;
            }
        }
        let mut line = Vec::new();
        let end = to.min(MAX_LINE);
        while cur_line <= end {
            if pos >= filled {
                filled = match file.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => n,
                };
                pos = 0;
            }
            let raw_line: &[u8] = if let Some(rel) = super::finder::find_byte_fast(&buf[pos..filled], b'\n') {
                let start = pos;
                pos += rel + 1;
                &buf[start..start + rel]
            } else {
                line.clear();
                line.extend_from_slice(&buf[pos..filled]);
                loop {
                    filled = match file.read(&mut buf) {
                        Ok(0) | Err(_) => {
                            pos = filled;
                            break;
                        }
                        Ok(n) => n,
                    };
                    if let Some(rel) = super::finder::find_byte_fast(&buf[..filled], b'\n') {
                        line.extend_from_slice(&buf[..rel]);
                        pos = rel + 1;
                        break;
                    }
                    line.extend_from_slice(&buf[..filled]);
                }
                &line[..]
            };
            let raw_line = if raw_line.last() == Some(&b'\r') {
                &raw_line[..raw_line.len() - 1]
            } else {
                raw_line
            };
            let text = String::from_utf8_lossy(raw_line);
            let mut s = String::with_capacity(text.len().min(160));
            let mut count = 0usize;
            for ch in text.chars() {
                if ch == '\t' {
                    for _ in 0..4.min(160 - count) {
                        s.push(' ');
                        count += 1;
                    }
                } else {
                    s.push(ch);
                    count += 1;
                }
                if count >= 160 {
                    break;
                }
            }
            out.push((cur_line, s));
            cur_line += 1;
        }
        Some(out)
    })
}

#[cold]
#[inline(never)]
fn cmp_non_ascii_bytes(a: &[u8], b: &str) -> std::cmp::Ordering {
    let a = String::from_utf8_lossy(a);
    a.to_lowercase().cmp(&b.to_lowercase())
}

/// Case-insensitive name comparison matching `folder_items` sort order,
/// short-circuiting on the first differing ASCII byte without pre-scanning `is_ascii()`.
#[inline]
fn cmp_name_str(a: &str, b: &str) -> std::cmp::Ordering {
    cmp_raw_vs_str(a.as_bytes(), b)
}

/// Zero-alloc comparison of raw filename bytes against an already-kept `&str` name.
#[inline]
fn cmp_raw_vs_str(raw: &[u8], b: &str) -> std::cmp::Ordering {
    let bb = b.as_bytes();
    let n = raw.len().min(bb.len());
    let mut i = 0;
    while i < n {
        let ca = raw[i];
        let cb = bb[i];
        if (ca | cb) >= 0x80 {
            return cmp_non_ascii_bytes(raw, b);
        }
        let la = ca.to_ascii_lowercase();
        let lb = cb.to_ascii_lowercase();
        if la != lb {
            return la.cmp(&lb);
        }
        i += 1;
    }
    raw.len().cmp(&bb.len())
}

/// What is in a folder, folders first, each by name (hidden ones left
/// out): the first `keep`, how many there are, and the pictures and
/// videos among them.
/// On Linux reads `dirent` entries directly from `opendir`/`readdir` so
/// skipped entries incur zero `OsString`/`String` heap allocations; falls
/// back to `std::fs::read_dir` on other targets.
pub(crate) fn folder_items(dir: &Path, keep: usize) -> (Vec<(String, bool)>, usize, Vec<PathBuf>) {
    use std::cmp::Ordering;
    let mut top: Vec<(String, bool)> = Vec::with_capacity(keep);
    let mut media_names: Vec<String> = Vec::new();
    let mut count = 0usize;

    let cmp_entry = |a: &(String, bool), b: &(String, bool)| b.1.cmp(&a.1).then_with(|| cmp_name_str(&a.0, &b.0));

    let push_entry = |top: &mut Vec<(String, bool)>, media_names: &mut Vec<String>, raw: &[u8], is_dir: bool, is_media: bool, wants_top: bool| {
        let name = String::from_utf8_lossy(raw).into_owned();
        if is_media {
            if !wants_top {
                media_names.push(name);
                return;
            }
            media_names.push(name.clone());
        }
        let entry = (name, is_dir);
        if top.len() < keep {
            let idx = top.partition_point(|x| cmp_entry(x, &entry) != Ordering::Greater);
            top.insert(idx, entry);
        } else {
            top[keep - 1] = entry;
            let mut i = keep - 1;
            while i > 0 && cmp_entry(&top[i], &top[i - 1]) == Ordering::Less {
                top.swap(i, i - 1);
                i -= 1;
            }
        }
    };

    #[cfg(target_os = "linux")]
    {
        use std::ffi::CStr;
        use std::os::unix::ffi::OsStrExt;
        if !crate::fsprobe::is_remote(dir) {
            let dir_bytes = dir.as_os_str().as_bytes();
            let mut stack_path = [0u8; 512];
            let heap_path;
            let cptr = if !dir_bytes.contains(&0) {
                if dir_bytes.len() < stack_path.len() {
                    stack_path[..dir_bytes.len()].copy_from_slice(dir_bytes);
                    stack_path[dir_bytes.len()] = 0;
                    Some(stack_path.as_ptr() as *const libc::c_char)
                } else {
                    let mut v = Vec::with_capacity(dir_bytes.len() + 1);
                    v.extend_from_slice(dir_bytes);
                    v.push(0);
                    heap_path = v;
                    Some(heap_path.as_ptr() as *const libc::c_char)
                }
            } else {
                None
            };
            if let Some(cptr) = cptr {
                let dfd = crate::fsprobe::timed("read_dir", dir, || unsafe {
                    libc::open(cptr, libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC)
                });
                if dfd >= 0 {
                    thread_local! {
                        static DIR_BUF: std::cell::RefCell<Vec<u8>> = std::cell::RefCell::new(vec![0u8; 128 * 1024]);
                    }
                    DIR_BUF.with(|cell| {
                        let mut buf = cell.borrow_mut();
                        let mut seen = 0usize;
                        'read: while seen < 5000 {
                            let nread = unsafe {
                                libc::syscall(libc::SYS_getdents64, dfd, buf.as_mut_ptr(), buf.len())
                            };
                            if nread <= 0 {
                                break;
                            }
                            let nread = nread as usize;
                            let mut off = 0usize;
                            while off < nread {
                                if seen >= 5000 {
                                    break 'read;
                                }
                                // Linux kernel `struct linux_dirent64` ABI:
                                //   0..8: d_ino (u64)
                                //   8..16: d_off (i64)
                                //  16..18: d_reclen (u16)
                                //  18..19: d_type (u8)
                                //  19..  : d_name (NUL-terminated)
                                let base = unsafe { buf.as_ptr().add(off) };
                                let reclen = unsafe { (base.add(16) as *const u16).read_unaligned() } as usize;
                                let dtype = unsafe { *base.add(18) };
                                let name_ptr = unsafe { base.add(19) as *const libc::c_char };
                                let raw = unsafe { CStr::from_ptr(name_ptr).to_bytes() };
                                off += reclen;
                                if raw == b"." || raw == b".." {
                                    continue;
                                }
                                seen += 1;
                                if raw.first() == Some(&b'.') {
                                    continue;
                                }
                                count += 1;
                                let is_dir = match dtype {
                                    libc::DT_DIR => true,
                                    libc::DT_REG => false,
                                    libc::DT_LNK | libc::DT_UNKNOWN => unsafe {
                                        let mut st: libc::stat = std::mem::zeroed();
                                        libc::fstatat(dfd, name_ptr, &mut st, 0) == 0 && (st.st_mode & libc::S_IFMT) == libc::S_IFDIR
                                    },
                                    _ => false,
                                };
                                let is_media = !is_dir && media_of_bytes(raw).is_some();
                                let wants_top = if keep == 0 {
                                    false
                                } else if top.len() < keep {
                                    true
                                } else {
                                    let worst = &top[keep - 1];
                                    match worst.1.cmp(&is_dir) {
                                        Ordering::Less => true,
                                        Ordering::Greater => false,
                                        Ordering::Equal => cmp_raw_vs_str(raw, &worst.0) == Ordering::Less,
                                    }
                                };
                                if wants_top || is_media {
                                    push_entry(&mut top, &mut media_names, raw, is_dir, is_media, wants_top);
                                }
                            }
                        }
                    });
                    unsafe { libc::close(dfd) };
                    if media_names.len() > 1 {
                        media_names.sort_by(|a, b| cmp_name_str(a, b));
                    }
                    let media: Vec<PathBuf> = media_names.into_iter().map(|n| dir.join(n)).collect();
                    return (top, count, media);
                }
            }
            return (top, count, Vec::new());
        }
        return (top, count, Vec::new());
    }

    #[cfg(not(target_os = "linux"))]
    {
        for e in crate::fsprobe::local_dir(dir).into_iter().flatten().flatten().take(5000) {
            let os = e.file_name();
            let raw = os.as_encoded_bytes();
            if raw.starts_with(b".") {
                continue;
            }
            count += 1;
            let is_dir = match e.file_type() {
                Ok(ft) if ft.is_dir() => true,
                Ok(ft) if ft.is_symlink() => e.path().is_dir(),
                Ok(_) => false,
                Err(_) => e.path().is_dir(),
            };
            let is_media = !is_dir && media_of_bytes(raw).is_some();
            let wants_top = if keep == 0 {
                false
            } else if top.len() < keep {
                true
            } else {
                let worst = &top[keep - 1];
                match worst.1.cmp(&is_dir) {
                    Ordering::Less => true,
                    Ordering::Greater => false,
                    Ordering::Equal => cmp_raw_vs_str(raw, &worst.0) == Ordering::Less,
                }
            };
            if wants_top || is_media {
                push_entry(&mut top, &mut media_names, raw, is_dir, is_media, wants_top);
            }
        }
        if media_names.len() > 1 {
            media_names.sort_by(|a, b| cmp_name_str(a, b));
        }
        let media: Vec<PathBuf> = media_names.into_iter().map(|n| dir.join(n)).collect();
        (top, count, media)
    }
}

/// A PNG's pixels, opaque (see over), shrunk to fit `fit` if it is larger.
pub(super) fn decode_png(bytes: &[u8], fit: (u32, u32)) -> Option<Pic> {
    let mut d = png::Decoder::new(std::io::Cursor::new(bytes));
    d.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut r = d.read_info().ok()?;
    let mut buf = vec![0u8; r.output_buffer_size()?];
    let info = r.next_frame(&mut buf).ok()?;
    let (w, h) = (info.width, info.height);
    if w == 0 || h == 0 {
        return None;
    }
    let ch = match info.color_type {
        png::ColorType::Rgba => 4usize,
        png::ColorType::Rgb => 3,
        png::ColorType::GrayscaleAlpha => 2,
        png::ColorType::Grayscale => 1,
        _ => return None,
    };
    let k = (w as f32 / fit.0 as f32).max(h as f32 / fit.1 as f32).max(1.0);
    let (tw, th) = (((w as f32 / k) as u32).max(1), ((h as f32 / k) as u32).max(1));
    let sx_lut: Vec<usize> = (0..tw).map(|x| (((x as f32 + 0.5) * k) as u32 % w) as usize * ch).collect();
    let mut px = Vec::with_capacity((tw * th) as usize);
    let row_stride = w as usize * ch;
    #[inline(always)]
    fn over255(c: u32, a: u32) -> u32 {
        let t = c * a + 0x20 * (255 - a) + 128;
        (t + (t >> 8)) >> 8
    }
    for y in 0..th {
        let sy = (((y as f32 + 0.5) * k) as u32 % h) as usize;
        let row = &buf[sy * row_stride..(sy + 1) * row_stride];
        match ch {
            4 => {
                for &sx in &sx_lut {
                    let a = row[sx + 3] as u32;
                    if a == 255 {
                        px.push(0xFF00_0000 | ((row[sx] as u32) << 16) | ((row[sx + 1] as u32) << 8) | row[sx + 2] as u32);
                    } else {
                        px.push(0xFF00_0000 | (over255(row[sx] as u32, a) << 16) | (over255(row[sx + 1] as u32, a) << 8) | over255(row[sx + 2] as u32, a));
                    }
                }
            }
            3 => {
                for &sx in &sx_lut {
                    px.push(0xFF00_0000 | ((row[sx] as u32) << 16) | ((row[sx + 1] as u32) << 8) | row[sx + 2] as u32);
                }
            }
            2 => {
                for &sx in &sx_lut {
                    let v = over255(row[sx] as u32, row[sx + 1] as u32);
                    px.push(0xFF00_0000 | (v << 16) | (v << 8) | v);
                }
            }
            _ => {
                for &sx in &sx_lut {
                    let v = row[sx] as u32;
                    px.push(0xFF00_0000 | (v << 16) | (v << 8) | v);
                }
            }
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
        let (cw, ch) = self.cell_for(p);
        // The row of it the pointer is on, else its first.
        let rows: Vec<Rect> = link.spans.iter().map(|s| Rect { x: p.content.x + s.x0 as i32 * cw, y: p.content.y + s.y as i32 * ch, w: (s.x1 - s.x0 + 1) as i32 * cw, h: ch }).collect();
        let (px, py) = self.pointer;
        let anchor = rows.iter().find(|r| py >= r.y && py < r.y + r.h).or(rows.first()).copied()?;
        let (first, last) = (*rows.first()?, *rows.last()?);
        let mut card = Card { link: link.clone(), anchor, at_x: px, first, last, meta: String::new(), media: None, body: Body::None, buttons: Vec::new(), rect: Rect::default(), peek_rect: None, hits: Vec::new(), lit: None, held: None, copied: None, peek: false, since: Instant::now(), way: Way::new() };
        match &link.target {
            // A colour: its card shown at once, the colour as hex, rgb and
            // hsl to copy.
            Target::Text(text, kind) => {
                if *kind == super::links::Token::Color {
                    if let Some((rgb, alpha)) = super::links::color_of(text) {
                        card.body = Body::Color { rgb, alpha, forms: super::links::color_forms(rgb, alpha) };
                        card.peek = true;
                    }
                }
            }
            // A URL's peek would be its own text: none.
            Target::Url(_) => {}
            // (On another machine: nothing of it here to show, until it is
            // fetched from there; never this computer's file of that name.)
            Target::Folder(_) | Target::File(..) if link.machine != 0 => {}
            Target::Folder(dir) => {
                let (items, count, media) = folder_items(dir, 12);
                let files = items.iter().filter(|(_, d)| !d).count().max(count.saturating_sub(items.iter().filter(|(_, d)| *d).count()));
                if !media.is_empty() && media.len() * 2 >= files {
                    let shown: Vec<PathBuf> = media.into_iter().take(6).collect();
                    for m in &shown {
                        self.card_ask(m, self.thumb_size(GRID));
                    }
                    card.body = Body::Pictures(shown);
                } else if count > 0 {
                    card.body = Body::Items { more: count.saturating_sub(items.len()), items };
                }
            }
            Target::File(path, line) => {
                if let Some(kind) = media_of(path) {
                    card.media = Some((path.clone(), kind));
                    card.body = Body::Picture { video: kind == Media::Video };
                    self.card_ask(path, self.thumb_size(BIG));
                    self.card_info(path);
                    if let Some(said) = self.card_infos.get(path) {
                        card.meta = said.clone();
                    }
                } else if let Some(lines) = file_lines(path, *line).filter(|l| !l.is_empty()) {
                    card.body = Body::Lines { lines, at: *line };
                }
            }
        }
        let peek = !matches!(card.body, Body::None | Body::Color { .. });
        let image = matches!(&link.target, Target::File(p, _) if super::chipmenu::copies_image(p));
        card.buttons = strip_of(&link, link.machine, peek, image);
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
        if self.card_thumbs.len() >= 64 {
            self.card_thumbs.clear();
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
        if self.card_infos.len() >= 256 {
            self.card_infos.clear();
            self.card_info_asked.clear();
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
                Made::Clipped(Ok(url)) => {
                    // The clipboard is a picture now, not the text jot put
                    // there last.
                    self.copied.0 = None;
                    let name = url.rsplit('/').next().unwrap_or(&url).split(['?', '#']).next().unwrap_or("").to_string();
                    self.toast("Picture copied", &name, None, None);
                }
                Made::Themes => self.themes_came(),
                Made::Clipped(Err(why)) => self.toast("Can't copy the picture", &why, None, None),
                Made::Contents(Ok(text)) => self.clip_set(text, false),
                Made::Contents(Err(why)) => self.toast("Can't copy its contents", &why, None, None),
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
        // The pointer stopped between a link and its strip, or strayed: the
        // strip goes, and what it is on now is looked at.
        let (x, y) = self.pointer;
        let between = self.card.as_ref().filter(|c| c.held.is_none() && !c.contains(x, y) && !c.anchor.contains(x, y)).map(|c| (c.way.moved + WAY, c.link.target.clone())).filter(|(_, t)| self.link_at_point((x, y)).is_none_or(|l| l.target != *t));
        let mut way_out = None;
        if let Some((at, _)) = between {
            if at <= now {
                self.close_card();
                self.link_cell = None;
                self.update_link();
            } else {
                way_out = Some(at);
            }
        }
        let mut next = self.card.as_ref().and_then(|c| c.copied.as_ref().map(|(_, at)| *at + COPIED_FOR));
        if let Some(at) = way_out {
            next = Some(next.map_or(at, |n| n.min(at)));
        }
        // A selection's copy button, ticked: gone after a moment.
        if let Some(at) = self.sel_copy.as_ref().and_then(|s| s.copied) {
            if now.duration_since(at) >= COPIED_FOR {
                self.sel_copy_off();
            } else {
                next = Some(next.map_or(at + COPIED_FOR, |n| n.min(at + COPIED_FOR)));
            }
        }
        // A link's "Copied", gone after a moment.
        match self.copied_flash {
            Some((_, at)) if now.duration_since(at) >= COPIED_FOR => {
                self.copied_flash = None;
                self.full = true;
                self.redraw();
            }
            Some((_, at)) => next = Some(next.map_or(at + COPIED_FOR, |n| n.min(at + COPIED_FOR))),
            None => {}
        }
        // Rested on longer: the peek, by itself.
        if let Some(c) = self.card.as_mut().filter(|c| !c.peek && c.held.is_none() && c.buttons.contains(&Do::Peek)) {
            let due = c.since + PEEK_AFTER;
            if due <= now {
                c.peek = true;
                changed = true;
            } else {
                next = Some(next.map_or(due, |n| n.min(due)));
            }
        }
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
        // Its menu gone some other way (a panel opened over it): it too.
        if self.menu.is_none() && self.card.as_ref().is_some_and(|c| c.held.is_some()) {
            self.close_card();
        }
        if changed && (self.card.is_some() || self.chip_panel.is_some()) {
            self.full = true;
            self.redraw();
        }
        // The Clipboard tab's pictures, come in (tools/clip.rs).
        if changed && self.clips_panel.is_some() {
            self.tools_dirty = true;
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
        let grow = |r: Rect| Rect { x: r.x - slack, y: r.y - slack, w: r.w + 2 * slack, h: r.h + 2 * slack };
        if grow(card.rect).contains(x, y) || card.peek_rect.is_some_and(|r| grow(r).contains(x, y)) {
            card.way = Way { near: 0, moved: Instant::now() };
            let lit = card.hits.iter().find(|(r, _)| r.contains(x, y)).map(|(_, d)| d.clone());
            if lit != card.lit {
                // On the eye: the peek.
                if lit == Some(Do::Peek) {
                    card.peek = true;
                }
                card.lit = lit.clone();
                self.full = true;
                self.redraw();
            }
            if let Some(w) = &self.window {
                w.set_cursor(CursorIcon::Default);
            }
            return true;
        }
        let (anchor, target) = (card.anchor, card.link.target.clone());
        // Off the link, on its way to the strip: what it passes over is
        // passed by.
        let d = [Some(card.rect), card.peek_rect].into_iter().flatten().map(|r| away(r, x, y)).min().unwrap_or(0);
        if anchor.contains(x, y) || self.link_at_point((x, y)).is_some_and(|l| l.target == target) {
            if let Some(c) = self.card.as_mut() {
                // From here, not from where it once was.
                c.way = Way { near: d, moved: Instant::now() };
            }
            return false;
        }
        let stray = self.px(24.0);
        if self.card.as_mut().is_some_and(|c| c.way.on(d, stray, Instant::now())) {
            return true;
        }
        self.close_card();
        self.link_cell = None;
        false
    }

    /// The pointer moved while the strip's ⌄ or ⋮ has its menu up: on the
    /// strip its buttons light as ever; off it, the one held stays lit.
    /// True when it is on the strip.
    pub(super) fn card_held_hover(&mut self, x: i32, y: i32) -> bool {
        let Some(card) = self.card.as_mut().filter(|c| c.held.is_some()) else { return false };
        let on = card.rect.contains(x, y);
        let lit = card.hits.iter().find(|(r, _)| on && r.contains(x, y)).map(|(_, d)| d.clone());
        if lit != card.lit {
            card.lit = lit;
            self.full = true;
            self.redraw();
        }
        on
    }

    /// Its menu gone: the strip stays while the pointer is on it or on its
    /// link, else it goes as well.
    pub(super) fn card_let_go(&mut self) {
        let (x, y) = self.pointer;
        let Some(card) = self.card.as_mut() else { return };
        if card.held.take().is_none() {
            return;
        }
        // (The wait for its peek begun again: it does not come at once.)
        card.since = Instant::now();
        if !card.contains(x, y) && !card.anchor.contains(x, y) {
            self.close_card();
        }
    }

    /// A click on the card: what its button does. True when it was on it.
    pub(super) fn card_click(&mut self) -> bool {
        let (x, y) = self.pointer;
        // Its menu up: that goes first, and the button that opened it has
        // done its part.
        if let Some(held) = self.card.as_ref().filter(|c| c.rect.contains(x, y)).and_then(|c| c.held.clone()) {
            let again = self.card.as_ref().is_some_and(|c| c.hits.iter().any(|(r, d)| *d == held && r.contains(x, y)));
            self.close_overlay();
            if again {
                return true;
            }
        }
        if self.menu.is_some() {
            return false;
        }
        let Some(card) = self.card.as_ref() else { return false };
        if !card.contains(x, y) {
            return false;
        }
        let Some(act) = card.hits.iter().find(|(r, _)| r.contains(x, y)).map(|(_, d)| d.clone()) else {
            // The peek clicked: the link opened, as a click on it does.
            if card.peek_rect.is_some_and(|r| r.contains(x, y)) {
                self.link = Some(card.link.clone());
                self.close_card();
                self.open_link();
            }
            return true;
        };
        match act.clone() {
            Do::Open => {
                self.link = Some(card.link.clone());
                self.close_card();
                self.open_link();
            }
            Do::Copy(text) => {
                self.clip_set(text, false);
                self.card_copied(act);
            }
            Do::Insert => {
                let link = card.link.clone();
                self.close_card();
                self.insert_link(&link);
            }
            Do::Peek => {
                if let Some(c) = self.card.as_mut() {
                    c.peek = true;
                }
                self.full = true;
                self.redraw();
            }
            Do::As | Do::More => {
                let link = card.link.clone();
                let under = card.hits.iter().find(|(_, d)| *d == act).map(|(r, _)| *r).unwrap_or_default();
                self.strip_menu(&link, under, act == Do::As);
            }
            Do::Chip(d) => {
                self.close_card();
                self.chip_do(d);
            }
        }
        true
    }

    /// The strip's ⌄ or ⋮: a menu under it, the ways to copy it or all that
    /// can be done with it.
    fn strip_menu(&mut self, link: &Link, under: Rect, copy_as: bool) {
        let gap = self.px(6.0);
        // (Opening a menu puts the card away: kept apart meanwhile.)
        let card = self.card.take();
        self.chip_menu_at(link, (under.x, under.y + under.h + gap), copy_as);
        let Some(mut card) = card.filter(|_| self.menu.is_some()) else { return };
        card.held = Some(if copy_as { Do::As } else { Do::More });
        // With no room under the strip, over it, not on it.
        if let Some((b, _)) = self.menu_boxes() {
            let (m, s) = (b.rect, card.rect);
            if m.y < s.y + s.h && s.y < m.y + m.h {
                if let Some(menu) = self.menu.as_mut() {
                    menu.at.1 = (s.y - gap - m.h).max(0);
                }
            }
        }
        self.card = Some(card);
    }

    fn card_copied(&mut self, act: Do) {
        if let Some(c) = self.card.as_mut() {
            c.copied = Some((act, Instant::now()));
        }
        self.full = true;
        self.redraw();
    }

    /// A selection's copy button, just below and right of where the mouse
    /// let go of it (kept in the window).
    pub(super) fn sel_copy_at(&mut self, (x, y): (i32, i32)) {
        // The pane and row it was let go of on: a path there, its strip a chip's.
        let from = self.text_at((x, y)).map(|(id, (_, row))| (id, row));
        let link = from.and_then(|(id, row)| self.selection_link(id, row));
        self.sel_copy = Some(SelCopy { rect: Rect::default(), copied: None, lit: false, link, from, at: (x, y), hits: Vec::new(), on: None });
        self.sel_place();
        self.redraw();
    }

    /// The strip's buttons, by what the selection is: Copy; for a file or a
    /// folder, Copy file, Download from another of jot's machines, and ⋮
    /// (its whole menu).
    fn sel_buttons(link: Option<&Link>) -> Vec<SelDo> {
        let mut out = vec![SelDo::Copy];
        if let Some(l) = link {
            if l.machine != super::away::ELSEWHERE {
                out.push(SelDo::CopyFile);
            }
            if l.machine != 0 && l.machine != super::away::ELSEWHERE && matches!(l.target, Target::File(..)) {
                out.push(SelDo::Download);
            }
            out.push(SelDo::More);
        }
        out
    }

    fn sel_face(&mut self, d: SelDo) -> (char, &'static str, i32) {
        match d {
            SelDo::Copy => (icons::COPY, "Copy", self.face_w("Copy").max(self.face_w("Copied"))),
            SelDo::CopyFile => (icons::COPY, "Copy file", self.face_w("Copy file").max(self.face_w("Copied"))),
            SelDo::Download => (icons::ARROW_DOWN, "Download", self.face_w("Download")),
            SelDo::More => (icons::MORE, "", self.px(28.0)),
        }
    }

    /// The strip placed below and right of where the selection was let go
    /// of (above with no room), kept in the window, as wide as its buttons.
    fn sel_place(&mut self) {
        let Some(s) = self.sel_copy.as_ref() else { return };
        let ((x, y), buttons) = (s.at, Self::sel_buttons(s.link.as_ref()));
        let gaps = (buttons.len() as i32 - 1).max(0) * (self.px(4.0) + 1);
        let w: i32 = buttons.iter().map(|d| self.sel_face(*d).2).sum::<i32>() + gaps + 2 * self.px(3.0);
        let h = self.px(34.0);
        let margin = self.px(4.0);
        let rx = (x + self.px(10.0)).clamp(margin, (self.canvas.width - w - margin).max(margin));
        let below = y + self.px(14.0);
        let ry = if below + h + margin <= self.canvas.height { below } else { (y - self.px(14.0) - h).max(margin) };
        if let Some(s) = self.sel_copy.as_mut() {
            s.rect = Rect { x: rx, y: ry, w, h };
        }
    }

    /// An answer came from another machine: the selection looked at again,
    /// its strip a chip's once it names something there.
    pub(super) fn sel_refresh(&mut self) {
        let Some((id, row)) = self.sel_copy.as_ref().filter(|s| s.link.is_none() && s.copied.is_none()).and_then(|s| s.from) else { return };
        let Some(link) = self.selection_link(id, row) else { return };
        if let Some(s) = self.sel_copy.as_mut() {
            s.link = Some(link);
        }
        self.sel_place();
        self.full = true;
        self.redraw();
    }

    /// The copy button gone (a click elsewhere, a key).
    pub(super) fn sel_copy_off(&mut self) {
        if self.sel_copy.take().is_some() {
            self.full = true;
            self.redraw();
        }
    }

    /// A click on the copy button: the selection to the clipboard, the
    /// button a tick a moment. True when it was on it.
    pub(super) fn sel_copy_click(&mut self) -> bool {
        let (x, y) = self.pointer;
        let Some(s) = self.sel_copy.as_ref().filter(|s| s.rect.contains(x, y)) else { return false };
        let hit = s.hits.iter().find(|(r, _)| r.contains(x, y)).map(|(_, d)| *d);
        let link = s.link.clone();
        let path = link.as_ref().and_then(|l| match &l.target {
            Target::File(p, _) | Target::Folder(p) => Some((l.machine, p.clone())),
            _ => None,
        });
        match (hit, path) {
            (Some(SelDo::CopyFile), Some((k, p))) => self.chip_do(crate::palette::ChipDo::CopyFile(k, p)),
            (Some(SelDo::Download), Some((k, p))) => {
                self.chip_do(crate::palette::ChipDo::Download(k, p));
                self.sel_copy_off();
                return true;
            }
            (Some(SelDo::More), _) => {
                let under = s.rect;
                self.sel_copy_off();
                if let Some(l) = link {
                    self.chip_menu_at(&l, (under.x, under.y + under.h + self.px(4.0)), false);
                }
                return true;
            }
            (None, _) => return true,
            _ => self.copy(false),
        }
        if let Some(s) = self.sel_copy.as_mut() {
            s.copied = Some(Instant::now());
            s.lit = hit == Some(SelDo::CopyFile);
        }
        self.redraw();
        true
    }

    /// The pointer over the strip: the button under it lit. True when on it.
    pub(super) fn sel_copy_hover(&mut self, x: i32, y: i32) -> bool {
        let Some(s) = self.sel_copy.as_mut() else { return false };
        let on = s.rect.contains(x, y);
        let lit = s.hits.iter().find(|(r, _)| r.contains(x, y)).map(|(_, d)| *d);
        if lit != s.on {
            s.on = lit;
            self.redraw();
        }
        if on {
            if let Some(w) = &self.window {
                w.set_cursor(CursorIcon::Default);
            }
        }
        on
    }

    pub(super) fn draw_sel_copy(&mut self) {
        let Some(s) = self.sel_copy.as_ref() else { return };
        // (`lit` after a click: which button said Copied, Copy or Copy file.)
        let (r, copied, file_copied, on, buttons) = (s.rect, s.copied.is_some(), s.lit, s.on, Self::sel_buttons(s.link.as_ref()));
        let sp = self.px(16.0);
        let area = Rect { x: r.x - sp, y: r.y - sp, w: r.w + 2 * sp, h: r.h + 2 * sp };
        self.float_save(area);
        // The same as a link's strip: Copy alone, or a path's buttons.
        let faces: Vec<(SelDo, char, &'static str, i32)> = buttons.iter().map(|d| {
            let (icon, word, w) = self.sel_face(*d);
            (*d, icon, word, w)
        }).collect();
        let faces: Vec<Face> = faces
            .iter()
            .map(|(d, icon, word, w)| {
                let said = copied && ((*d == SelDo::Copy && !file_copied) || (*d == SelDo::CopyFile && file_copied));
                Face { icon: *icon, word, w: *w, on: on == Some(*d), main: *d == SelDo::Copy, copied: said }
            })
            .collect();
        let rects = self.draw_strip(r, &faces);
        let hits: Vec<(Rect, SelDo)> = rects.into_iter().zip(buttons).collect();
        if let Some(s) = self.sel_copy.as_mut() {
            s.hits = hits;
        }
        self.damage.push(area);
    }

    /// "✓ Copied" just over where a link, a path or a hash was clicked to
    /// copy it, a moment.
    pub(super) fn draw_copied(&mut self) {
        let Some(((x, y), _)) = self.copied_flash else { return };
        let c = self.cur_theme.chrome();
        let scale = self.scale;
        let px = move |v: f32| (v * scale).round() as i32;
        let sh = self.fonts.small.height;
        let words = "Copied";
        let ib = px(12.0);
        let w = px(8.0) + ib + px(5.0) + self.fonts.small.width(words) + px(9.0);
        let h = sh + px(10.0);
        let margin = px(4.0);
        // Over the pointer; under it where that is the link's card (its
        // strip, a colour's card); beside the card where both are.
        let (cw, chh) = (self.canvas.width, self.canvas.height);
        let fit_x = |x: i32| x.clamp(margin, (cw - w - margin).max(margin));
        let fit_y = |y: i32| y.clamp(margin, (chh - h - margin).max(margin));
        let card: Vec<Rect> = self.card.as_ref().map(|c| [Some(c.rect).filter(|r| r.w > 0), c.peek_rect].into_iter().flatten().collect()).unwrap_or_default();
        let clear = |r: &Rect| card.iter().all(|k| r.x + r.w <= k.x || k.x + k.w <= r.x || r.y + r.h <= k.y || k.y + k.h <= r.y);
        let above = Rect { x: fit_x(x - w / 2), y: fit_y(y - h - px(12.0)), w, h };
        let below = Rect { y: fit_y(y + px(16.0)), ..above };
        let r = if clear(&above) {
            above
        } else if clear(&below) {
            below
        } else {
            // Beside the card, at the pointer's height: its right, else its left.
            let (left, right) = card.iter().fold((i32::MAX, i32::MIN), |(l, r), k| (l.min(k.x), r.max(k.x + k.w)));
            let x = if right + px(8.0) + w + margin <= cw { right + px(8.0) } else { left - px(8.0) - w };
            Rect { x: fit_x(x), y: fit_y(y - h / 2), w, h }
        };
        let s = px(16.0);
        let area = Rect { x: r.x - s, y: r.y - s, w: r.w + 2 * s, h: r.h + 2 * s };
        self.float_save(area);
        self.canvas.panel(r, px(6.0), c.panel, c.edge);
        self.canvas.icon_in(icons::CHECK, Rect { x: r.x + px(8.0), y: r.y + (h - ib) / 2, w: ib, h: ib }, ib, 0x8FD6A8);
        self.canvas.text(&mut self.fonts.small, words, (r.x + px(8.0) + ib + px(5.0)) as f32, r.y + (h - sh) / 2, c.text, r);
        self.damage.push(area);
    }

    /// How wide a strip's button is: its icon, its word after it.
    fn face_w(&mut self, word: &str) -> i32 {
        self.px(8.0) + self.px(16.0) + self.px(6.0) + self.fonts.ui.width(word) + self.px(9.0)
    }

    /// A strip of buttons, each its icon and its word, a line between one
    /// and the next: a link's, and a selection's. Where each is.
    fn draw_strip(&mut self, strip: Rect, faces: &[Face]) -> Vec<Rect> {
        let c = self.cur_theme.chrome();
        let scale = self.scale;
        let px = |v: f32| (v * scale).round() as i32;
        let (inset, ib, uh) = (px(3.0), px(16.0), self.fonts.ui.height);
        let bh = strip.h - 2 * inset;
        self.canvas.panel(strip, px(7.0), c.panel, c.edge);
        let mut out = Vec::new();
        let mut bx = strip.x + inset;
        for (i, f) in faces.iter().enumerate() {
            if i > 0 {
                self.canvas.fill(Rect { x: bx + px(2.0), y: strip.y + (strip.h - px(16.0)) / 2, w: 1, h: px(16.0) }, c.edge);
                bx += px(2.0) + 1 + px(2.0);
            }
            let br = Rect { x: bx, y: strip.y + inset, w: f.w, h: bh };
            let step = if f.on { 34 } else if f.main { 20 } else { 0 };
            if step > 0 {
                self.canvas.round_fill(br, px(5.0), mix(c.panel, c.text, step), 255);
            }
            let (icon, word, ink, text) = match f {
                // (In Copy's own width: nothing moves.)
                Face { copied: true, .. } => (icons::CHECK, "Copied", 0x8FD6A8, 0x8FD6A8),
                _ if step > 0 => (f.icon, f.word, c.text, c.text),
                _ => (f.icon, f.word, c.dim, mix(c.dim, c.text, 130)),
            };
            if word.is_empty() {
                self.canvas.icon_in(icon, br, if icon == icons::CHEVRON_DOWN { px(12.0) } else { ib }, ink);
            } else {
                let tw = self.fonts.ui.width(word);
                let between = px(6.0).min((f.w - ib - tw) / 3).max(0);
                let x = br.x + (f.w - ib - between - tw) / 2;
                self.canvas.icon_in(icon, Rect { x, y: br.y, w: ib, h: bh }, ib, ink);
                self.canvas.text(&mut self.fonts.ui, word, (x + ib + between) as f32, br.y + (bh - uh) / 2, text, br);
            }
            out.push(br);
            bx += f.w;
        }
        out
    }

    /// The card, over all else but the toasts and tooltips ("B" on the
    /// "jot: link card rework" canvas): its buttons in a strip over the
    /// pointer (Copy lit, Open, the eye), and, peeked, what is in it on top
    /// of the strip: a picture or a video, a file's lines, a folder's names.
    pub(super) fn draw_card(&mut self) {
        let Some(mut card) = self.card.take() else { return };
        let c = self.cur_theme.chrome();
        let bg = self.cur_theme.bg;
        let scale = self.scale;
        let px = |v: f32| (v * scale).round() as i32;
        let (sh, mh) = (self.fonts.small.height, self.fonts.mono.height);
        let margin = px(6.0);
        let (cw, ch) = (self.canvas.width, self.canvas.height);

        // One anchor, the pointer (the "B, placed" board on the "jot: link
        // card rework" canvas): Copy's middle right over where it was as the
        // strip opened, the rest after it; the peek on top of the
        // strip, from its left edge. Above the link's first row; under its
        // last when there is no room above for them. Only the window's
        // edges move them sideways.
        let (bh, inset, ib) = (px(28.0), px(3.0), px(16.0));
        // Each its icon and its word, a line between one and the next; the
        // ⌄ and the ⋮ narrow. In a window too narrow for that, the words
        // go but Copy's.
        let line = px(2.0) + 1 + px(2.0);
        let mut faces: Vec<(Do, char, &str, i32)> = Vec::new();
        for words in [true, false] {
            faces = card
                .buttons
                .iter()
                .map(|act| {
                    let (icon, word) = face(act, &card.link);
                    let word = if words || matches!(act, Do::Copy(_)) { word } else { "" };
                    let w = match (act, word) {
                        (Do::As | Do::More, _) => px(22.0),
                        (_, "") => px(28.0),
                        _ => px(8.0) + ib + px(6.0) + self.fonts.ui.width(word) + px(9.0),
                    };
                    (act.clone(), icon, word, w)
                })
                .collect();
            if faces.iter().map(|f| f.3 + line).sum::<i32>() + 2 * inset + 2 * margin <= cw {
                break;
            }
        }
        let sw = faces.iter().map(|f| f.3).sum::<i32>() + (faces.len() as i32 - 1).max(0) * line + 2 * inset;
        let shh = bh + 2 * inset;
        let gap = px(3.0);
        let first_w = faces.first().map_or(0, |f| f.3);
        let sx = (card.at_x - inset - first_w / 2).min(cw - sw - margin).max(margin);

        // The peek's size: what it will be when shown, so the strip need not
        // move when it comes (a picture as tall as it may be until its own
        // comes).
        let thumb = card.media.as_ref().and_then(|(p, _)| match self.card_thumbs.get(&(p.clone(), self.thumb_size(BIG))) {
            Some(Thumb::Ready(pic)) => Some(pic.clone()),
            _ => None,
        });
        let (pw, ph, planned) = match &card.body {
            Body::Picture { .. } => {
                let w = px(BIG.0);
                let h = match &thumb {
                    Some(t) => ((w as f32 * t.h as f32 / t.w.max(1) as f32) as i32).clamp(px(60.0), px(BIG.1)),
                    None => w * 9 / 16,
                };
                // A tall picture narrower, as it is.
                let w = match &thumb {
                    Some(t) if (w as f32 * t.h as f32 / t.w.max(1) as f32) as i32 > h => ((h as f32 * t.w as f32 / t.h.max(1) as f32) as i32).max(px(60.0)),
                    _ => w,
                };
                (w + 2, h + 2, px(BIG.1) + 2)
            }
            Body::Pictures(ps) => {
                let h = ps.len().div_ceil(3) as i32 * (px(84.0) + px(6.0)) + px(6.0);
                (px(380.0), h, h)
            }
            Body::Lines { lines, .. } => {
                let h = lines.len() as i32 * (mh + px(2.0)) + px(12.0);
                (px(460.0), h, h)
            }
            Body::Items { items, more } => {
                let h = (items.len() + usize::from(*more > 0)).div_ceil(3) as i32 * (sh + px(6.0)) + px(12.0);
                (px(380.0), h, h)
            }
            Body::Color { .. } => {
                let h = px(34.0) + 3 * px(24.0) + px(4.0);
                (px(210.0), h, h)
            }
            Body::None => (0, 0, 0),
        };
        let pw = pw.min(cw - 2 * margin);
        let tall = shh + if planned > 0 { gap + planned } else { 0 };
        let room_above = card.first.y - gap - margin;
        let room_below = ch - margin - (card.last.y + card.last.h + gap);
        let up = room_above >= tall || (room_below < tall && room_above >= room_below);
        let sy = if up { card.first.y - gap - shh } else { card.last.y + card.last.h + gap };
        let sy = sy.clamp(margin, (ch - shh - margin).max(margin));
        let strip = Rect { x: sx, y: sy, w: sw, h: shh };
        let peek = (card.peek && pw > 0).then(|| {
            // From the strip's left edge; near the window's right edge, to
            // its right edge.
            let x = if sx + pw <= cw - margin { sx } else { (sx + sw - pw).max(margin) };
            let y = if up { (sy - gap - ph).max(margin) } else { (sy + shh + gap).min((ch - ph - margin).max(margin)) };
            Rect { x, y, w: pw, h: ph }
        });


        let s = px(16.0);
        let both = match peek {
            Some(p) => {
                let (x0, y0) = (strip.x.min(p.x), strip.y.min(p.y));
                let (x1, y1) = ((strip.x + strip.w).max(p.x + p.w), (strip.y + strip.h).max(p.y + p.h));
                Rect { x: x0, y: y0, w: x1 - x0, h: y1 - y0 }
            }
            None => strip,
        };
        let area = Rect { x: both.x - s, y: both.y - s, w: both.w + 2 * s, h: both.h + 2 * s };
        self.float_save(area);
        let lit = card.lit.clone();

        let mut peek_hits: Vec<(Rect, Do)> = Vec::new();
        if let Some(r) = peek {
            self.canvas.panel(r, px(8.0), c.panel, c.edge);
            let inner = Rect { x: r.x + 1, y: r.y + 1, w: r.w - 2, h: r.h - 2 };
            match &card.body {
                Body::Picture { video } => {
                    match &thumb {
                        Some(t) => self.canvas.picture(&t.px, t.w, cover(t, inner), inner, r),
                        None => self.canvas.fill(inner, bg),
                    }
                    if *video {
                        let pr = px(20.0);
                        let disc = Rect { x: inner.x + inner.w / 2 - pr, y: inner.y + inner.h / 2 - pr, w: 2 * pr, h: 2 * pr };
                        self.canvas.round_fill(disc, pr, 0x000000, 115);
                        self.canvas.icon_in(icons::PLAY, disc, px(16.0), 0xFFFFFF);
                    }
                    // Its length (a video) or its size (a picture), in a corner.
                    let said = if *video { length_in(&card.meta) } else { card.meta.split_whitespace().find(|w| w.contains('×')) };
                    if let Some(said) = said {
                        let lw = self.fonts.small.width(said) + px(12.0);
                        let badge = Rect { x: inner.x + inner.w - lw - px(6.0), y: inner.y + inner.h - px(24.0), w: lw, h: px(18.0) };
                        self.canvas.round_fill(badge, px(4.0), 0x000000, 150);
                        self.canvas.text(&mut self.fonts.small, said, (badge.x + px(6.0)) as f32, badge.y + (badge.h - sh) / 2, 0xF2F2F3, r);
                    }
                }
                Body::Pictures(ps) => {
                    let colw = (inner.w - 4 * px(6.0)) / 3;
                    let size = self.thumb_size(GRID);
                    for (i, p) in ps.iter().enumerate() {
                        let d = Rect { x: inner.x + px(6.0) + (i as i32 % 3) * (colw + px(6.0)), y: inner.y + px(6.0) + (i as i32 / 3) * (px(84.0) + px(6.0)), w: colw, h: px(84.0) };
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
                Body::Lines { lines, at } => {
                    let well = Rect { x: inner.x, y: inner.y + px(4.0), w: inner.w, h: inner.h - px(8.0) };
                    self.canvas.fill(well, bg);
                    let numw = self.fonts.mono.width(&lines.last().map_or(1, |l| l.0).to_string());
                    let lx = inner.x + px(10.0);
                    let mut ly = inner.y + px(6.0);
                    for (n, text) in lines {
                        let here = Some(*n) == *at;
                        if here {
                            self.canvas.round_fill(Rect { x: inner.x, y: ly - px(1.0), w: inner.w, h: mh + px(2.0) }, 0, 0x3E63DD, 40);
                        }
                        let num = n.to_string();
                        let nx = lx + numw - self.fonts.mono.width(&num);
                        self.canvas.text(&mut self.fonts.mono, &num, nx as f32, ly, if here { c.dim } else { mix(bg, c.faint, 160) }, r);
                        let tx = lx + numw + px(12.0);
                        self.canvas.text_fit(&mut self.fonts.mono, text, tx, ly, (inner.x + inner.w - px(10.0) - tx).max(0), if here { c.text } else { c.dim }, r);
                        ly += mh + px(2.0);
                    }
                }
                Body::Items { items, more } => {
                    let colw = (inner.w - px(20.0)) / 3;
                    let rowh = sh + px(6.0);
                    let small_ih = px(12.0);
                    let mut all: Vec<(String, Option<bool>)> = items.iter().map(|(n, d)| (n.clone(), Some(*d))).collect();
                    if *more > 0 {
                        all.push((format!("and {more} more"), None));
                    }
                    for (i, (name, dir)) in all.iter().enumerate() {
                        let cx = inner.x + px(10.0) + (i as i32 % 3) * colw;
                        let cy = inner.y + px(6.0) + (i as i32 / 3) * rowh;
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
                Body::Color { rgb, alpha, forms } => {
                    // The colour across its top (over a checkerboard when
                    // see-through), then it as hex, rgb and hsl, a row each,
                    // a click on one copying it.
                    let band = Rect { x: inner.x, y: inner.y, w: inner.w, h: px(34.0) };
                    if *alpha < 255 {
                        let s = px(6.0).max(2);
                        let mut yy = band.y;
                        while yy < band.y + band.h {
                            let mut xx = band.x;
                            while xx < band.x + band.w {
                                let odd = ((xx - band.x) / s + (yy - band.y) / s) % 2 == 1;
                                self.canvas.fill(Rect { x: xx, y: yy, w: s.min(band.x + band.w - xx), h: s.min(band.y + band.h - yy) }, if odd { 0x5A5A5A } else { 0x8A8A8A });
                                xx += s;
                            }
                            yy += s;
                        }
                    }
                    self.canvas.round_fill(band, 0, *rgb, *alpha as u32);
                    let written = card.link.target.text();
                    let mut ry = band.y + band.h + px(2.0);
                    for form in forms.iter() {
                        let row = Rect { x: inner.x + px(2.0), y: ry, w: inner.w - px(4.0), h: px(24.0) };
                        let act = Do::Copy(form.clone());
                        let lit_row = lit.as_ref() == Some(&act);
                        // The row of the form it was written in: #, rgb() or hsl().
                        let kind = |s: &str| s.chars().take_while(|c| c.is_ascii_alphabetic() || *c == '#').collect::<String>().to_ascii_lowercase().trim_end_matches('a').to_string();
                        let was = kind(form) == kind(&written);
                        if lit_row || was {
                            self.canvas.round_fill(row, px(5.0), mix(c.panel, c.text, if lit_row { 30 } else { 16 }), 255);
                        }
                        self.canvas.text_fit(&mut self.fonts.mono, form, row.x + px(8.0), row.y + (row.h - mh) / 2, (row.w - px(34.0)).max(0), if lit_row || was { c.text } else { c.dim }, r);
                        // Copied from its row, or the colour clicked as written (its row).
                        let copied = card.copied.as_ref().is_some_and(|(d, _)| *d == act || (was && *d == Do::Copy(written.clone())));
                        let ib = px(14.0);
                        let ir = Rect { x: row.x + row.w - px(8.0) - ib, y: row.y + (row.h - ib) / 2, w: ib, h: ib };
                        self.canvas.icon_in(if copied { icons::CHECK } else { icons::COPY }, ir, px(12.0), if copied { 0x8FD6A8 } else { c.dim });
                        peek_hits.push((row, act));
                        ry += px(24.0);
                    }
                }
                Body::None => {}
            }
        }

        // The strip's buttons: Copy on a lighter step (it is what is most
        // often wanted), Peek too while the peek is shown.
        let shown: Vec<Face> = faces
            .iter()
            .map(|(act, icon, word, w)| {
                let on = lit.as_ref() == Some(act) || card.held.as_ref() == Some(act);
                let copied = matches!(act, Do::Copy(_)) && card.copied.as_ref().is_some_and(|(d, _)| d == act);
                Face { icon: *icon, word, w: *w, on, main: matches!(act, Do::Copy(_)) || *act == Do::Peek && card.peek, copied }
            })
            .collect();
        let mut hits: Vec<(Rect, Do)> = self.draw_strip(strip, &shown).into_iter().zip(faces.into_iter().map(|f| f.0)).collect();
        card.rect = strip;
        card.peek_rect = peek;
        hits.extend(peek_hits);
        card.hits = hits;
        self.card = Some(card);
        self.damage.push(area);
        // In from 4 px toward its link, fading (appear.rs).
        self.appear_float("card", area, 0, 4);
    }
}

/// The part of a picture that fills `d` as its middle, the rest cut.
pub(super) fn cover(t: &Pic, d: Rect) -> (u32, u32, u32, u32) {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn strip(target: Target, machine: usize, peek: bool) -> Vec<&'static str> {
        let link = Link::here(1, Vec::new(), target);
        strip_of(&link, machine, peek, true).iter().map(|d| match d { Do::As => "⌄", Do::More => "⋮", d => face(d, &link).1 }).collect()
    }

    #[test]
    fn the_way_to_a_strip_is_followed_not_a_turn_away() {
        let (t, ms) = (Instant::now(), Duration::from_millis);
        let mut w = Way { near: 60, moved: t };
        // Nearer, however slow or roundabout.
        assert!(w.on(50, 24, t + ms(500)));
        assert!(w.on(20, 24, t + ms(1500)));
        // A little off it, a moment; not for good.
        assert!(w.on(35, 24, t + ms(1600)));
        assert!(!w.on(35, 24, t + ms(1900)));
        // Turned away: at once.
        assert!(!w.on(60, 24, t + ms(1510)));
        assert_eq!(away(Rect { x: 10, y: 10, w: 20, h: 10 }, 33, 24), 5);
        assert_eq!(away(Rect { x: 10, y: 10, w: 20, h: 10 }, 15, 15), 0);
    }

    /// Copy always, first, whatever it is; the rest by its kind.
    #[test]
    fn a_links_strip_is_by_its_kind() {
        let file = |p: &str| Target::File(p.into(), None);
        assert_eq!(strip(file("/a/main.rs"), 0, true), ["Copy", "⌄", "Insert", "Open", "Peek", "⋮"]);
        assert_eq!(strip(file("/a/main.rs"), 1, false), ["Copy", "⌄", "Insert", "⋮"]);
        assert_eq!(strip(Target::Folder("/a".into()), 0, true), ["Copy", "⌄", "cd here", "In a pane", "Peek", "⋮"]);
        assert_eq!(strip(Target::Url("http://localhost:5173/".into()), 0, false), ["Copy", "⌄", "Open", "Insert", "⋮"]);
        assert_eq!(strip(file("/a/shot.png"), 0, true), ["Copy", "⌄", "Copy image", "Open", "Peek", "⋮"]);
        assert_eq!(strip(file("/a/demo.mp4"), 0, true), ["Copy", "⌄", "Play", "Insert", "Peek", "⋮"]);
        assert_eq!(strip(Target::Text("3553904".into(), super::super::links::Token::Hash), 0, false), ["Copy", "⌄", "Insert"]);
        assert_eq!(strip(Target::Text("#3E63DD".into(), super::super::links::Token::Color), 0, false), ["Copy", "Insert"]);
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
