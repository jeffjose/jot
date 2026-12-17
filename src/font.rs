//! Glyphs, rasterized once and kept. The terminal's font is Fira Code
//! unless another is chosen, bold and regular, with a system font found by
//! fontconfig for any character it does not have; the interface's is
//! Geist unless another is. Box-drawing and block characters are drawn
//! from their shapes instead, to fill the cell exactly and join their
//! neighbours.

use std::collections::HashMap;
use std::process::Command;
use std::rc::Rc;

use swash::scale::{Render, ScaleContext, Source};
use swash::zeno::Format;

const FIRA: &[u8] = include_bytes!("../assets/FiraCode-Medium.ttf");
const FIRA_BOLD: &[u8] = include_bytes!("../assets/FiraCode-Bold.ttf");
const GEIST: &[u8] = include_bytes!("../assets/Geist-Medium.ttf");

/// The fonts jot has with it, used by these names whatever is installed.
pub const TERMINAL_DEFAULT: &str = "Fira Code";
pub const INTERFACE_DEFAULT: &str = "Geist";

/// Which fonts, at what sizes in points.
#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    pub family: String,
    pub size: f32,
    pub ui_family: String,
    pub ui_size: f32,
    /// Joined characters, as Fira Code draws => and !=.
    pub ligatures: bool,
    /// Bold text in the font's bold; else in its usual weight, as VS Code
    /// draws it with a family that has no bold, like Fira Code Medium.
    pub bold: bool,
    /// Subpixel text, and the order of the screen's stripes; None for gray.
    pub lcd: Option<Lcd>,
    /// The height of a line, as a share of the font's own.
    pub line_height: f32,
}

/// A glyph's coverage, placed relative to the top left of its cell.
/// Compact 40-byte layout (with combined normal + lifted coverage buffer) so
/// all 96 regular ASCII glyphs fit in < 4 KB (100% L1d resident).
pub struct Glyph {
    pub left: i32,
    pub top: i32,
    pub width: u16,
    pub height: u16,
    /// Four coverages a pixel [B, G, R, 0] for subpixel text (matches 0x00RRGGBB LE).
    pub lcd: bool,
    /// Combined `[normal + 32B pad, lifted + 32B pad]` in a single allocation.
    cov_pair: Box<[u8]>,
    /// For an emoji, its own colors, alpha in the top byte; then the
    /// coverage is not used. Double-boxed to keep `Glyph` 40 bytes (99.99% None).
    pub color: Option<Box<Box<[u32]>>>,
}

impl Glyph {
    #[cfg(test)]
    pub fn from_cov(left: i32, top: i32, width: usize, height: usize, cov: &[u8], lcd: bool) -> Self {
        Self { left, top, width: width as u16, height: height as u16, lcd, cov_pair: crate::canvas::make_cov_pair(cov), color: None }
    }

    #[inline(always)]
    pub fn cov(&self) -> &[u8] {
        let half = self.cov_pair.len() >> 1;
        // SAFETY: `half <= self.cov_pair.len()`.
        unsafe { self.cov_pair.get_unchecked(..half) }
    }

    #[inline(always)]
    pub fn cov_lifted(&self) -> &[u8] {
        let half = self.cov_pair.len() >> 1;
        // SAFETY: `half <= self.cov_pair.len()`.
        unsafe { self.cov_pair.get_unchecked(half..) }
    }
}

const SHAPE_SETS: usize = 2048;
const SHAPE_SLOTS: usize = SHAPE_SETS * 2; // 2-way set-associative (4096 slots, fits full 60x200 code screens without thrashing)

/// Inline small-byte key for `ShapeSlot` (24 bytes total — exact same size as
/// `String` — eliminates heap allocation on miss and pointer chasing on hit for
/// all ligature runs up to 22 bytes).
#[derive(Clone)]
enum ShapeKey {
    Inline([u8; 22], u8),
    Heap(Box<[u8]>),
}

impl Default for ShapeKey {
    #[inline(always)]
    fn default() -> Self {
        ShapeKey::Inline([0u8; 22], 0)
    }
}

impl ShapeKey {
    #[inline(always)]
    fn as_bytes(&self) -> &[u8] {
        match self {
            ShapeKey::Inline(buf, len) => unsafe { buf.get_unchecked(..*len as usize) },
            ShapeKey::Heap(b) => b,
        }
    }

    #[inline(always)]
    fn set(&mut self, bytes: &[u8]) {
        if bytes.len() <= 22 {
            let mut buf = [0u8; 22];
            buf[..bytes.len()].copy_from_slice(bytes);
            *self = ShapeKey::Inline(buf, bytes.len() as u8);
        } else {
            *self = ShapeKey::Heap(bytes.into());
        }
    }
}

/// 2-way set-associative cache slot for shaped ligature runs (4096 slots, single
/// FxHash lookup, inline small-key storage).
#[derive(Clone, Default)]
struct ShapeSlot {
    hash: u64,
    key: ShapeKey,
    diffs: Option<Rc<[(u16, u16)]>>,
}

#[inline(always)]
fn fx_hash_bytes(bytes: &[u8]) -> u64 {
    const K: u64 = 0x517c_c1b7_2722_0a95;
    let len = bytes.len();
    let ptr = bytes.as_ptr();
    // Fast 1-multiply path for short tokens (2..=8 bytes — most code/ligature runs).
    let mut h: u64 = 0xcbf2_9ce4_8422_2325 ^ (len as u64);
    if len <= 8 {
        let w = if len >= 4 {
            // SAFETY: len in 4..=8, so both 0..4 and (len-4)..len are in bounds.
            let lo = unsafe { (ptr as *const u32).read_unaligned() } as u64;
            let hi = unsafe { (ptr.add(len - 4) as *const u32).read_unaligned() } as u64;
            lo | (hi << 32)
        } else if len >= 2 {
            // SAFETY: len in 2..=3.
            let lo = unsafe { (ptr as *const u16).read_unaligned() } as u64;
            let hi = unsafe { *ptr.add(len - 1) } as u64;
            lo | (hi << 16)
        } else if len == 1 {
            unsafe { *ptr as u64 }
        } else {
            0
        };
        h = (h ^ w).wrapping_mul(K);
        return if h == 0 { 1 } else { h };
    }
    let mut i = 0usize;
    while i + 8 <= len {
        let w = unsafe { (ptr.add(i) as *const u64).read_unaligned() };
        h = (h.rotate_left(5) ^ w).wrapping_mul(K);
        i += 8;
    }
    if i < len {
        // Overlapping final 8-byte word (safe since len > 8).
        let w = unsafe { (ptr.add(len - 8) as *const u64).read_unaligned() };
        h = (h.rotate_left(5) ^ w).wrapping_mul(K);
    }
    if h == 0 { 1 } else { h }
}

/// Fast ASCII lookup table of characters that can participate in programming
/// ligatures (plus `"ww"` handled inline). Shared by terminal rendering and benchmarks.
pub const LIG_SYM: [bool; 128] = {
    let mut t = [false; 128];
    let s = b"=<>!-|&*/:.+~#_%^?;\\[]{}()";
    let mut i = 0;
    while i < s.len() {
        t[s[i] as usize] = true;
        i += 1;
    }
    t
};

/// Runs of text shaped, by text and boldness: only the `(char_idx, glyph_id)`
/// entries whose shaped glyph differs from the plain glyph.
pub struct Fonts {
    pub px: f32,
    pub cell_w: i32,
    pub cell_h: i32,
    /// Monotonic generation ID uniquely identifying this `Fonts` instance for
    /// `Canvas::glyph_solid` pre-blended bitmap caching.
    pub cache_gen: u32,
    baseline: i32,
    regular: Rc<Face>,
    bold: std::cell::OnceCell<Rc<Face>>,
    family: String,
    want_bold: bool,
    /// Fonts found for characters the terminal's font lacks, by file.
    fallback: Vec<Rc<Face>>,
    fallback_files: HashMap<String, usize>,
    /// Which font has each character: None for the terminal's own, else
    /// a fallback; a character no font has is drawn with its blank.
    which: HashMap<char, Option<usize>>,
    /// Glyphs by character and style (bold 1, italic 2), and by glyph
    /// number for the ones ligatures make.
    /// Direct O(1) style-major cache for printable ASCII (0x20..0x7F) × (bold|italic 0..4),
    /// allocated lazily on first glyph lookup so `Fonts::new` stays allocation-free.
    ascii_cache: Option<Box<[Option<Glyph>; 384]>>,
    cache: HashMap<(char, u8), Glyph>,
    /// Fast direct-mapped cache for ligature glyphs by `(glyph_id, style)` (avoids
    /// HashMap SipHash on every ligature cell), with `by_id` fallback.
    by_id_vec: Vec<Glyph>,
    by_id_lut: Option<Box<[(u32, u32); 256]>>,
    by_id: HashMap<(u16, u8), usize>,
    /// Direct-mapped FxHash cache for shaped runs (by text and boldness).
    shaped: [Vec<ShapeSlot>; 2],
    /// Reusable rustybuzz shaping buffer (avoids per-call allocations).
    rb_buf: Option<rustybuzz::UnicodeBuffer>,
    pub ligatures: bool,
    /// Shared lazily-initialized swash rasterizer across terminal + all UI fonts
    /// (1 `ScaleContext` instead of 7, and zero allocation during `Fonts::new`).
    scaler: Rc<std::cell::RefCell<Option<ScaleContext>>>,
    lcd: Option<Lcd>,
    /// The interface: its text, headings, and the smaller words under
    /// a setting.
    pub ui: UiFont,
    pub heading: UiFont,
    pub small: UiFont,
    /// The sidebar's: names at the interface's size, details at its
    /// small size: one scale, body, detail and heading (the "jot: type and
    /// icon sizes" canvas).
    pub side: UiFont,
    pub side_small: UiFont,
    /// The terminal's font for jot's own use, where a command's output
    /// is shown outside a terminal.
    pub mono: UiFont,
}

/// The file fontconfig has for `family` in a weight, if it has that family
/// at all: fc-match answers every question with something.
fn find(family: &str, weight: &str) -> Option<Face> {
    let pattern = format!("{family}:weight={weight}");
    let out = Command::new("fc-match").args(["-f", "%{family}|%{file}|%{index}", &pattern]).output().ok()?;
    let out = String::from_utf8(out.stdout).ok()?;
    let mut parts = out.rsplitn(3, '|');
    let index: u32 = parts.next()?.trim().parse().unwrap_or(0);
    let file = parts.next()?;
    let families = parts.next()?;
    if !families.split(',').any(|f| f.trim().eq_ignore_ascii_case(family.trim())) {
        return None;
    }
    Face::new(std::fs::read(file).ok()?, index)
}

enum FontBytes {
    Static(&'static [u8]),
    Owned(Box<[u8]>),
}

impl FontBytes {
    #[inline]
    fn as_slice(&self) -> &[u8] {
        match self {
            FontBytes::Static(s) => s,
            FontBytes::Owned(b) => b,
        }
    }
}

/// Metrics for an interface glyph (compact 12-byte layout).
#[derive(Clone, Copy, Default)]
pub struct UiMetrics {
    pub xmin: i16,
    pub ymin: i16,
    pub width: u16,
    pub height: u16,
    pub advance_width: f32,
}

/// A font with its bytes kept, for shaping its ligatures and rasterizing via swash.
/// Uses `swash::FontRef` directly (zero upfront outline parsing on startup!).
pub struct Face {
    /// Cached rustybuzz face for shaping, initialized lazily on first ligature
    /// shape. Declared BEFORE `bytes` so Rust drops it before `bytes` is freed.
    rb: std::cell::OnceCell<Option<rustybuzz::Face<'static>>>,
    /// Whether this face has an OpenType GSUB table (computed lazily once).
    has_gsub: std::cell::OnceCell<bool>,
    /// Face-level shared ligature cache (glyph IDs depend only on the font face
    /// and text, never on `px` size or DPI scale — so font zoom / DPI changes /
    /// new windows reuse shaped ligature results immediately).
    shaped: std::cell::RefCell<Vec<ShapeSlot>>,
    bytes: FontBytes,
    index: u32,
    /// Cached TrueType/TTC table offset + swash cache key so `swash_ref()` skips
    /// header parsing on every lookup/rasterization.
    swash_offset: u32,
    swash_key: swash::CacheKey,
    /// Unscaled font metrics cached once on load so `line_metrics(px)` avoids re-parsing tables.
    metrics_unscaled: swash::Metrics,
    /// Precomputed glyph indices for printable ASCII (0x20..128) to avoid repeated cmap lookups.
    ascii_ids: [u16; 128],
    /// Its name for swash's caches, the same for every glyph: without one
    /// swash takes each glyph for a new font, and sets the font up again
    /// (its tables read, its hinting program run) for every glyph drawn.
    key: u64,
}

impl Face {
    fn from_bytes(bytes: FontBytes, index: u32) -> Option<Face> {
        let font_ref = swash::FontRef::from_index(bytes.as_slice(), index as usize)?;
        let swash_offset = font_ref.offset;
        let swash_key = font_ref.key;
        let metrics_unscaled = font_ref.metrics(&[]);
        let cmap = font_ref.charmap();
        let mut ascii_ids = [0u16; 128];
        for i in 0x20..128usize {
            ascii_ids[i] = cmap.map(i as u8 as char);
        }
        static KEYS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let key = KEYS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Some(Face {
            rb: std::cell::OnceCell::new(),
            has_gsub: std::cell::OnceCell::new(),
            shaped: std::cell::RefCell::new(Vec::new()),
            bytes,
            index,
            swash_offset,
            swash_key,
            metrics_unscaled,
            ascii_ids,
            key,
        })
    }

    fn new(bytes: Vec<u8>, index: u32) -> Option<Face> {
        Self::from_bytes(FontBytes::Owned(bytes.into_boxed_slice()), index)
    }

    fn new_static(bytes: &'static [u8], index: u32) -> Option<Face> {
        Self::from_bytes(FontBytes::Static(bytes), index)
    }

    #[inline(always)]
    fn swash_ref(&self) -> Option<swash::FontRef<'_>> {
        Some(swash::FontRef { data: self.bytes.as_slice(), offset: self.swash_offset, key: self.swash_key })
    }

    #[inline(always)]
    fn line_metrics(&self, px: f32) -> Option<(f32, f32, f32)> {
        let m = self.metrics_unscaled.scale(px);
        // swash descent is positive below baseline; return (ascent, -descent, leading)
        // matching fontdue's horizontal_line_metrics convention.
        Some((m.ascent, -m.descent, m.leading))
    }

    #[inline]
    fn advance_width(&self, gid: u16, px: f32) -> f32 {
        self.swash_ref()
            .map(|f| f.glyph_metrics(&[]).scale(px).advance_width(gid))
            .unwrap_or(0.0)
    }

    #[inline]
    fn glyph_index(&self, c: char) -> u16 {
        let u = c as u32;
        if u < 128 {
            self.ascii_ids[u as usize]
        } else {
            self.swash_ref().map(|f| f.charmap().map(c)).unwrap_or(0)
        }
    }

    /// Cached rustybuzz face, parsed once lazily on first shaping call.
    fn rb_face(&self) -> Option<&rustybuzz::Face<'static>> {
        self.rb
            .get_or_init(|| {
                let slice: &'static [u8] = match &self.bytes {
                    FontBytes::Static(s) => s,
                    // SAFETY: `self.bytes` is a heap-allocated `Box<[u8]>` whose
                    // buffer address is stable and is declared after `self.rb`,
                    // so `self.rb` is guaranteed to be dropped before `self.bytes`.
                    FontBytes::Owned(b) => unsafe { std::slice::from_raw_parts(b.as_ptr(), b.len()) },
                };
                rustybuzz::Face::from_slice(slice, self.index)
            })
            .as_ref()
    }

    #[inline]
    fn has_gsub(&self) -> bool {
        *self.has_gsub.get_or_init(|| {
            ttf_parser::Face::parse(self.bytes.as_slice(), self.index)
                .ok()
                .and_then(|f| f.tables().gsub)
                .is_some()
        })
    }

    /// A glyph by number, hinted, as coverage: where its box starts right
    /// of the pen and above the baseline. With `lcd`, three coverages a
    /// pixel, one for each of its stripes, red first (or blue, for BGR).
    fn raster(&self, ctx: &mut ScaleContext, id: u16, px: f32, lcd: Option<Lcd>) -> Raster {
        let wide = if lcd.is_some() { 3.0 } else { 1.0 };
        let image = self.swash_ref().and_then(|font| {
            let mut scaler = ctx.builder_with_id(font, [self.key, self.index as u64]).size(px).hint(true).build();
            Render::new(&[Source::Outline]).format(Format::Alpha).transform(Some(swash::zeno::Transform::scale(wide, 1.0))).render(&mut scaler, id)
        });
        let Some(img) = image else {
            return Raster { left: 0, top: 0, width: 0, height: 0, coverage: Vec::new(), lcd: false };
        };
        let (left, top, width, height) = (img.placement.left, img.placement.top, img.placement.width as usize, img.placement.height as usize);
        match lcd {
            None => Raster { left, top, width, height, coverage: img.data, lcd: false },
            Some(order) => {
                let (px0, w, coverage) = lcd_filter(&img.data, left, width, height, order);
                Raster { left: px0, top, width: w, height, coverage, lcd: true }
            }
        }
    }
}

/// The order of a screen's stripes, for subpixel text.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Lcd {
    Rgb,
    Bgr,
}

/// Coverage at three times the width made into a pixel's three stripes,
/// smoothed across its neighbours by FreeType's default LCD filter so
/// that edges are not fringed with color. Returns the first pixel, the
/// width in pixels, and the coverages, 4 bytes a pixel in `[B, G, R, 0]`
/// order (matching little-endian `0x00RRGGBB` canvas pixels for SIMD).
fn lcd_filter(data: &[u8], left3: i32, w3: usize, h: usize, order: Lcd) -> (i32, usize, Vec<u8>) {
    const TAPS: [u32; 5] = [0x08, 0x4D, 0x56, 0x4D, 0x08];
    let first = (left3 - 2).div_euclid(3);
    let last = (left3 + w3 as i32 + 2 + 2).div_euclid(3);
    let w = (last - first).max(0) as usize;
    if w == 0 || h == 0 {
        return (first, 0, Vec::new());
    }
    let mut out = vec![0u8; w * 4 * h];
    let mut min_x = w;
    let mut max_x = 0usize;
    let pad_start = (left3 - first * 3 + 2) as usize;
    let total_subs = w * 3 + 4;
    let use_stack = total_subs <= 512 && pad_start + w3 <= total_subs;
    let mut stack_row = [0u8; 512];
    let bgr = order == Lcd::Bgr;
    for y in 0..h {
        let row = &data[y * w3..(y + 1) * w3];
        let out_row = &mut out[y * w * 4..(y + 1) * w * 4];
        if use_stack {
            stack_row[..total_subs].fill(0);
            stack_row[pad_start..pad_start + w3].copy_from_slice(row);
            for p in 0..w {
                let s0 = p * 3;
                let mut any = 0u8;
                for s in 0..3 {
                    let b = s0 + s;
                    let v = (TAPS[0] * stack_row[b] as u32
                        + TAPS[1] * stack_row[b + 1] as u32
                        + TAPS[2] * stack_row[b + 2] as u32
                        + TAPS[3] * stack_row[b + 3] as u32
                        + TAPS[4] * stack_row[b + 4] as u32)
                        >> 8;
                    let ch = if bgr { s } else { 2 - s };
                    let bv = v.min(255) as u8;
                    out_row[p * 4 + ch] = bv;
                    any |= bv;
                }
                if any != 0 {
                    if p < min_x {
                        min_x = p;
                    }
                    if p + 1 > max_x {
                        max_x = p + 1;
                    }
                }
            }
        } else {
            let at = |sub: i32| -> u32 {
                let i = sub - left3;
                if i < 0 || i >= w3 as i32 { 0 } else { row[i as usize] as u32 }
            };
            for p in 0..w {
                let mut any = 0u8;
                for s in 0..3 {
                    let sub = (first + p as i32) * 3 + s as i32;
                    let v: u32 = (0..5).map(|k| TAPS[k] * at(sub - 2 + k as i32)).sum::<u32>() / 256;
                    let ch = if bgr { s } else { 2 - s };
                    let bv = v.min(255) as u8;
                    out_row[p * 4 + ch] = bv;
                    any |= bv;
                }
                if any != 0 {
                    if p < min_x {
                        min_x = p;
                    }
                    if p + 1 > max_x {
                        max_x = p + 1;
                    }
                }
            }
        }
    }
    // Trim strictly all-zero left/right columns in-place (zero extra allocation).
    if min_x >= max_x {
        return (first, 0, Vec::new());
    }
    if min_x == 0 && max_x == w {
        return (first, w, out);
    }
    let nw = max_x - min_x;
    for y in 0..h {
        let src = (y * w + min_x) * 4;
        let dst = y * nw * 4;
        out.copy_within(src..src + nw * 4, dst);
    }
    out.truncate(nw * 4 * h);
    (first + min_x as i32, nw, out)
}

/// A glyph's coverage as rasterized, before it is placed in a cell.
struct Raster {
    left: i32,
    /// From the baseline up to the top of its box.
    top: i32,
    width: usize,
    height: usize,
    coverage: Vec<u8>,
    /// Three coverages a pixel, red green blue, rather than one.
    lcd: bool,
}

thread_local! {
    /// Faces as loaded, by what they were asked for: a font is read and
    /// parsed once, whatever sizes it is made in afterwards (a change of
    /// size, or of the screen's scale, makes only the sizes again).
    static FACES: std::cell::RefCell<HashMap<String, (Rc<Face>, Rc<Face>)>> = Default::default();
    /// The terminal's fallbacks: for each character fontconfig was asked
    /// about, the file with it; and those files' faces.
    static TERM_BY_CHAR: std::cell::RefCell<HashMap<char, Option<String>>> = Default::default();
    static TERM_BY_FILE: std::cell::RefCell<HashMap<String, Rc<Face>>> = Default::default();
}

/// A face loaded once, under `key`.
fn loaded(key: String, load: impl FnOnce() -> (Rc<Face>, Rc<Face>)) -> (Rc<Face>, Rc<Face>) {
    if let Some(f) = FACES.with(|m| m.borrow().get(&key).cloned()) {
        return f;
    }
    let f = load();
    FACES.with(|m| m.borrow_mut().insert(key, f.clone()));
    f
}

/// The terminal's font, regular and bold.
fn terminal_font(family: &str, with_bold: bool) -> (Rc<Face>, Rc<Face>) {
    loaded(format!("terminal|{family}|{with_bold}"), || {
        if !with_bold {
            let regular = if !family.eq_ignore_ascii_case(TERMINAL_DEFAULT) {
                find(family, "medium")
                    .or_else(|| find(family, "regular"))
                    .unwrap_or_else(|| Face::new_static(FIRA, 0).unwrap())
            } else {
                Face::new_static(FIRA, 0).unwrap()
            };
            let regular = Rc::new(regular);
            return (regular.clone(), regular);
        }
        // Reuse the already-loaded regular face if `with_bold == false` loaded it earlier.
        let regular = loaded(format!("terminal|{family}|false"), || {
            let f = if !family.eq_ignore_ascii_case(TERMINAL_DEFAULT) {
                find(family, "medium")
                    .or_else(|| find(family, "regular"))
                    .unwrap_or_else(|| Face::new_static(FIRA, 0).unwrap())
            } else {
                Face::new_static(FIRA, 0).unwrap()
            };
            let f = Rc::new(f);
            (f.clone(), f)
        })
        .0;
        let bold = if !family.eq_ignore_ascii_case(TERMINAL_DEFAULT) {
            find(family, "bold")
                .map(Rc::new)
                .unwrap_or_else(|| regular.clone())
        } else {
            Rc::new(Face::new_static(FIRA_BOLD, 0).unwrap())
        };
        (regular, bold)
    })
}

/// The interface's font at a size of its own (the mobile client's titles,
/// rows and labels), gray: no subpixel order on a phone.
pub fn ui_font(family: &str, px: f32) -> UiFont {
    UiFont::new(&interface_font(family), px, None, &Rc::new(std::cell::RefCell::new(None)))
}

/// The terminal's font as a line of the interface writes it: commands
/// and output in lists (the mobile client's Ctrl K, its panels), as the
/// desktop's `fonts.mono` is.
pub fn mono_font(family: &str, px: f32) -> UiFont {
    UiFont::new(&terminal_font(family, false).0, px, None, &Rc::new(std::cell::RefCell::new(None)))
}

fn interface_font(family: &str) -> Rc<Face> {
    loaded(format!("interface|{family}"), || {
        if !family.eq_ignore_ascii_case(INTERFACE_DEFAULT) {
            if let Some(f) = find(family, "medium").or_else(|| find(family, "regular")) {
                let f = Rc::new(f);
                return (f.clone(), f);
            }
        }
        let f = Rc::new(Face::new_static(GEIST, 0).unwrap());
        (f.clone(), f)
    })
    .0
}

/// The font families installed, by name, each once, A to Z: only those
/// whose letters are all one width with `mono`. The fonts jot has
/// with it are among them.
pub fn families(mono: bool) -> Vec<String> {
    let mut args = vec!["-f", "%{family[0]}\n"];
    if mono {
        args.push(":spacing=100");
    }
    let out = Command::new("fc-list").args(&args).output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    let mut names: Vec<String> = out.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect();
    names.push(if mono { TERMINAL_DEFAULT } else { INTERFACE_DEFAULT }.to_string());
    names.sort_by_key(|n| n.to_lowercase());
    names.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    names
}

impl Fonts {
    pub fn new(choice: &Choice, scale: f32) -> Fonts {
        let px = choice.size * scale;
        let ui_px = choice.ui_size * scale;
        let regular = terminal_font(&choice.family, false).0;
        let bold = std::cell::OnceCell::new();
        if !choice.bold {
            let _ = bold.set(regular.clone());
        }
        let scaler = Rc::new(std::cell::RefCell::new(None));
        let mono = UiFont::new(&regular, choice.size * scale, choice.lcd, &scaler);
        let (ascent, descent, line_gap) = regular.line_metrics(px).expect("line metrics");
        let cell_w = regular.advance_width(regular.glyph_index('M'), px).round().max(1.0) as i32;
        let natural = ascent - descent + line_gap;
        let cell_h = (natural * choice.line_height.clamp(0.8, 2.0)).round().max(1.0) as i32;
        // The room a taller line adds is shared above and below.
        let baseline = (ascent + line_gap / 2.0 + (cell_h as f32 - natural) / 2.0).round() as i32;
        let ui = interface_font(&choice.ui_family);
        static NEXT_GEN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);
        let cache_gen = NEXT_GEN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let heading = UiFont::new(&ui, ui_px * 1.29, choice.lcd, &scaler);
        let small = UiFont::new(&ui, ui_px * 0.9, choice.lcd, &scaler);
        let side = UiFont::new(&ui, ui_px, choice.lcd, &scaler);
        let side_small = UiFont::new(&ui, ui_px * 0.9, choice.lcd, &scaler);
        let ui_font = UiFont::new(&ui, ui_px, choice.lcd, &scaler);
        Fonts {
            px,
            cell_w,
            cell_h,
            cache_gen,
            baseline,
            regular,
            bold,
            family: choice.family.clone(),
            want_bold: choice.bold,
            fallback: Vec::new(),
            fallback_files: HashMap::new(),
            which: HashMap::new(),
            ascii_cache: None,
            cache: HashMap::new(),
            by_id_vec: Vec::new(),
            by_id_lut: None,
            by_id: HashMap::new(),
            // Lazily allocated on first `shape()` call so `Fonts::new` stays ~0.01 ms.
            shaped: [Vec::new(), Vec::new()],
            rb_buf: None,
            ligatures: choice.ligatures,
            scaler,
            lcd: choice.lcd,
            heading,
            small,
            side,
            side_small,
            ui: ui_font,
            mono,
        }
    }

    #[inline(always)]
    fn bold_face(&self) -> &Rc<Face> {
        self.bold.get_or_init(|| {
            if self.want_bold {
                terminal_font(&self.family, true).1
            } else {
                self.regular.clone()
            }
        })
    }

    fn font_for(&mut self, c: char) -> Option<usize> {
        if let Some(&w) = self.which.get(&c) {
            return w;
        }
        let w = if self.regular.glyph_index(c) != 0 { None } else { self.find_fallback(c) };
        self.which.insert(c, w);
        w
    }

    /// Asks fontconfig for a font with `c`, once per character for as
    /// long as jot runs (not again with each size).
    fn find_fallback(&mut self, c: char) -> Option<usize> {
        let file = match TERM_BY_CHAR.with(|m| m.borrow().get(&c).cloned()) {
            Some(file) => file?,
            None => {
                let file = font_file_with(c, "monospace");
                TERM_BY_CHAR.with(|m| m.borrow_mut().insert(c, file.clone()));
                file?
            }
        };
        if let Some(&i) = self.fallback_files.get(&file) {
            return (self.fallback[i].glyph_index(c) != 0).then_some(i);
        }
        let font = match TERM_BY_FILE.with(|m| m.borrow().get(&file).cloned()) {
            Some(f) => f,
            None => {
                let f = if file == BUNDLED {
                    Rc::new(Face::new_static(SYMBOLS, 0)?)
                } else {
                    Rc::new(Face::new(read_font(&file)?, 0)?)
                };
                TERM_BY_FILE.with(|m| m.borrow_mut().insert(file.clone(), f.clone()));
                f
            }
        };
        let i = self.fallback.len();
        self.fallback.push(font);
        self.fallback_files.insert(file, i);
        (self.fallback[i].glyph_index(c) != 0).then_some(i)
    }

    /// An emoji in color from Twemoji, two cells wide and as tall as a
    /// cell, in their middle (one cell, `style` 4, when the next has text);
    /// None for a character Twemoji has no colors for. A picture when
    /// nothing says how only for those Unicode draws so (see
    /// emoji_by_default); any with Twemoji's colors when a variation
    /// selector asks (`style` 8, U+FE0F), and none when one asks for text
    /// (16, U+FE0E).
    fn emoji(&self, c: char, style: u8) -> Option<Glyph> {
        if style & 16 != 0 || (style & 8 == 0 && !emoji_by_default(c)) {
            return None;
        }
        let cells = if style & 4 != 0 { 1 } else { 2 };
        let side = self.cell_h.min(cells * self.cell_w) as u32;
        let (w, h, pixels) = crate::emoji::twemoji(&c.to_string(), side)?;
        Some(Glyph {
            left: (cells * self.cell_w - w) / 2,
            top: (self.cell_h - h) / 2,
            width: w as u16,
            height: h as u16,
            lcd: false,
            cov_pair: Box::new([]),
            color: Some(Box::new(pixels.into_boxed_slice())),
        })
    }

    /// A character's glyph in a style: 1 bold, 2 italic, 4 room for one
    /// cell only (the next has text), 8 and 16 as a variation selector
    /// asks (see emoji).
    #[inline(always)]
    pub fn glyph(&mut self, c: char, style: u8) -> &Glyph {
        let u = (c as u32).wrapping_sub(0x20);
        if u < 96 && (style & 8) == 0 {
            let s = (style & 3) as usize;
            // Style-major: regular ASCII (`s == 0`) sits contiguously in slots 0..96 (< 4 KB).
            let idx = s * 96 + (u as usize);
            let hit = self.ascii_cache.as_ref().is_some_and(|cache| cache[idx].is_some());
            if !hit {
                return self.fill_ascii_glyph(c, u + 0x20, s, idx);
            }
            // SAFETY: checked `Some` immediately above.
            return unsafe { self.ascii_cache.as_ref().unwrap_unchecked()[idx].as_ref().unwrap_unchecked() };
        }
        self.glyph_non_ascii(c, style)
    }

    #[cold]
    #[inline(never)]
    fn fill_ascii_glyph(&mut self, c: char, u: u32, s: usize, idx: usize) -> &Glyph {
        let face = if s & 1 != 0 { self.bold_face() } else { &self.regular };
        let gid = face.ascii_ids[u as usize];
        let r = if gid != 0 {
            let mut guard = self.scaler.borrow_mut();
            let ctx = guard.get_or_insert_with(ScaleContext::new);
            face.raster(ctx, gid, self.px, self.lcd)
        } else {
            let which = self.font_for(c);
            let f = match which {
                Some(i) => &self.fallback[i],
                None if s & 1 != 0 => self.bold_face(),
                None => &self.regular,
            };
            let mut guard = self.scaler.borrow_mut();
            let ctx = guard.get_or_insert_with(ScaleContext::new);
            f.raster(ctx, f.glyph_index(c), self.px, self.lcd)
        };
        let placed = self.place(r, s as u8);
        let cache = self.ascii_cache.get_or_insert_with(|| {
            (0..384).map(|_| None).collect::<Vec<_>>().into_boxed_slice().try_into().ok().unwrap()
        });
        cache[idx] = Some(placed);
        // SAFETY: just populated above.
        unsafe { cache[idx].as_ref().unwrap_unchecked() }
    }

    #[cold]
    #[inline(never)]
    fn glyph_non_ascii(&mut self, c: char, style: u8) -> &Glyph {
        if !self.cache.contains_key(&(c, style)) {
            let g = match shapes::draw(c, self.cell_w, self.cell_h).or_else(|| self.emoji(c, style)) {
                Some(g) => g,
                None => {
                    let which = self.font_for(c);
                    let face = match which {
                        Some(i) => &self.fallback[i],
                        None if style & 1 != 0 => self.bold_face(),
                        None => &self.regular,
                    };
                    let r = {
                        let mut guard = self.scaler.borrow_mut();
                        let ctx = guard.get_or_insert_with(ScaleContext::new);
                        face.raster(ctx, face.glyph_index(c), self.px, self.lcd)
                    };
                    self.place(r, style)
                }
            };
            self.cache.insert((c, style), g);
        }
        &self.cache[&(c, style)]
    }

    /// A glyph by its number in the terminal's font, as a ligature makes.
    #[inline(always)]
    pub fn glyph_id(&mut self, id: u16, style: u8) -> &Glyph {
        let style = style & 3;
        let key = ((id as u32) << 2) | (style as u32);
        if let Some(ref lut) = self.by_id_lut {
            let slot = (((key as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 56) as usize) & 255;
            let (k, idx) = lut[slot];
            if k == key + 1 {
                return &self.by_id_vec[idx as usize];
            }
        }
        self.glyph_id_slow(id, style, key)
    }

    #[cold]
    #[inline(never)]
    fn glyph_id_slow(&mut self, id: u16, style: u8, key: u32) -> &Glyph {
        let idx = if let Some(&i) = self.by_id.get(&(id, style)) {
            i
        } else {
            let face = if style & 1 != 0 { self.bold_face() } else { &self.regular };
            let r = {
                let mut guard = self.scaler.borrow_mut();
                let ctx = guard.get_or_insert_with(ScaleContext::new);
                face.raster(ctx, id, self.px, self.lcd)
            };
            let g = self.place(r, style);
            let i = self.by_id_vec.len();
            self.by_id_vec.push(g);
            self.by_id.insert((id, style), i);
            i
        };
        let slot = (((key as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 56) as usize) & 255;
        let lut = self.by_id_lut.get_or_insert_with(|| Box::new([(0u32, 0u32); 256]));
        lut[slot] = (key + 1, idx as u32);
        &self.by_id_vec[idx]
    }

    /// A glyph placed in its cell; slanted when italic, there being no
    /// italic face: each row shifted right the higher it is.
    fn place(&self, r: Raster, style: u8) -> Glyph {
        let mut top = self.baseline - r.top;
        if style & 2 == 0 || r.width == 0 {
            let stride = if r.lcd { 4 } else { 1 };
            let mut cov = r.coverage;
            let mut h = r.height;
            let w = r.width;
            // Trim strictly all-zero top/bottom rows (bit-for-bit identical).
            if w > 0 && h > 0 {
                let row_bytes = w * stride;
                let mut y0 = 0usize;
                while y0 < h && cov[y0 * row_bytes..(y0 + 1) * row_bytes].iter().all(|&b| b == 0) {
                    y0 += 1;
                }
                let mut y1 = h;
                while y1 > y0 && cov[(y1 - 1) * row_bytes..y1 * row_bytes].iter().all(|&b| b == 0) {
                    y1 -= 1;
                }
                if y0 > 0 || y1 < h {
                    let nh = y1 - y0;
                    if nh == 0 {
                        cov.clear();
                        h = 0;
                    } else {
                        cov.copy_within(y0 * row_bytes..y1 * row_bytes, 0);
                        cov.truncate(nh * row_bytes);
                        top += y0 as i32;
                        h = nh;
                    }
                }
            }
            let cov_pair = crate::canvas::make_cov_pair(&cov);
            return Glyph { left: r.left, top, width: w as u16, height: h as u16, lcd: r.lcd, cov_pair, color: None };
        }
        let stride = if r.lcd { 4 } else { 1 };
        let channels = if r.lcd { 3 } else { 1 };
        let slant = 0.2;
        let extra = (r.height as f32 * slant).ceil() as usize;
        let w = r.width + extra;
        let mut out = vec![0u8; w * r.height * stride];
        // The shift is measured from the baseline, so the glyph leans
        // about where it stands.
        let base = r.top as f32;
        for y in 0..r.height {
            let shift = ((base - y as f32) * slant).max(0.0);
            let (whole, frac) = (shift.floor() as usize, shift.fract());
            for x in 0..r.width {
                for ch in 0..channels {
                    let v = r.coverage[(y * r.width + x) * stride + ch] as f32;
                    let at = x + whole;
                    if at < w {
                        let o = &mut out[(y * w + at) * stride + ch];
                        *o = (*o as f32 + v * (1.0 - frac)).min(255.0) as u8;
                    }
                    if at + 1 < w {
                        let o = &mut out[(y * w + at + 1) * stride + ch];
                        *o = (*o as f32 + v * frac).min(255.0) as u8;
                    }
                }
            }
        }
        let cov_pair = crate::canvas::make_cov_pair(&out);
        Glyph { left: r.left, top, width: w as u16, height: r.height as u16, lcd: r.lcd, cov_pair, color: None }
    }

    /// Shapes a single run via rustybuzz (GPOS disabled since terminal cells are
    /// fixed-width and only GSUB glyph IDs are used) and returns `(char_idx, glyph_id)` diffs.
    fn shape_uncached(&mut self, text: &str, bold: bool) -> Option<Rc<[(u16, u16)]>> {
        let mut buf = self.rb_buf.take().unwrap_or_default();
        let face = if bold { self.bold_face() } else { &self.regular };
        if !face.has_gsub() {
            self.rb_buf = Some(buf);
            return None;
        }
        let Some(rb) = face.rb_face() else {
            self.rb_buf = Some(buf);
            return None;
        };
        buf.push_str(text);
        let ascii = text.is_ascii();
        if ascii {
            buf.set_direction(rustybuzz::Direction::LeftToRight);
            buf.set_script(rustybuzz::script::LATIN);
        }
        // Disable GPOS positioning features we ignore (monospace cells use only glyph_id).
        static NO_GPOS: std::sync::OnceLock<[rustybuzz::Feature; 3]> = std::sync::OnceLock::new();
        let feats = NO_GPOS.get_or_init(|| {
            [
                rustybuzz::Feature::new(rustybuzz::ttf_parser::Tag::from_bytes(b"kern"), 0, ..),
                rustybuzz::Feature::new(rustybuzz::ttf_parser::Tag::from_bytes(b"mark"), 0, ..),
                rustybuzz::Feature::new(rustybuzz::ttf_parser::Tag::from_bytes(b"mkmk"), 0, ..),
            ]
        });
        let out = rustybuzz::shape(rb, feats, buf);
        let infos = out.glyph_infos();
        let diffs = if ascii && infos.len() == text.len() {
            let mut stack = [(0u16, 0u16); 64];
            let mut n_stack = 0usize;
            let mut heap: Vec<(u16, u16)> = Vec::new();
            for (k, (g, &b)) in infos.iter().zip(text.as_bytes()).enumerate() {
                let id = g.glyph_id as u16;
                if id != face.ascii_ids[b as usize] {
                    if heap.is_empty() && n_stack < stack.len() {
                        stack[n_stack] = (k as u16, id);
                        n_stack += 1;
                    } else {
                        if heap.is_empty() {
                            heap.extend_from_slice(&stack[..n_stack]);
                        }
                        heap.push((k as u16, id));
                    }
                }
            }
            if !heap.is_empty() {
                Some(Rc::from(heap))
            } else if n_stack > 0 {
                Some(Rc::from(&stack[..n_stack]))
            } else {
                None
            }
        } else {
            let mut d = Vec::new();
            let mut n = 0usize;
            for (k, c) in text.chars().enumerate() {
                n += 1;
                if let Some(g) = infos.get(k) {
                    let id = g.glyph_id as u16;
                    if id != face.glyph_index(c) {
                        d.push((k as u16, id));
                    }
                }
            }
            (infos.len() == n && !d.is_empty()).then(|| Rc::from(d))
        };
        self.rb_buf = Some(out.clear());
        diffs
    }

    /// The `(char_index, glyph_id)` diffs for a run of text as the font's
    /// ligatures draw it, or None when they do not line up one to one or the
    /// font changes nothing. Zero allocation on cache hit; shares shaped glyph
    /// IDs at the `Face` level across font size/DPI/window rebuilds.
    #[inline(always)]
    pub fn shape(&mut self, text: &str, bold: bool) -> Option<&[(u16, u16)]> {
        if !self.ligatures || text.is_empty() {
            return None;
        }
        let slot = bold as usize;
        let bytes = text.as_bytes();
        let h = fx_hash_bytes(bytes);
        // Use the TOP 11 bits of the multiplicative hash (2048 sets × 2-way = 4096 slots).
        let base = ((h >> 53) as usize) * 2;
        if self.shaped[slot].len() == SHAPE_SLOTS {
            let hit = {
                let e0 = unsafe { self.shaped[slot].get_unchecked(base) };
                if e0.hash == h && e0.key.as_bytes() == bytes {
                    Some(base)
                } else {
                    let e1 = unsafe { self.shaped[slot].get_unchecked(base + 1) };
                    if e1.hash == h && e1.key.as_bytes() == bytes { Some(base + 1) } else { None }
                }
            };
            if let Some(i) = hit {
                return unsafe { self.shaped[slot].get_unchecked(i) }.diffs.as_deref();
            }
        }
        self.shape_miss(text, bold, slot, h, base)
    }

    #[cold]
    #[inline(never)]
    fn shape_miss(&mut self, text: &str, bold: bool, slot: usize, h: u64, base: usize) -> Option<&[(u16, u16)]> {
        if self.shaped[slot].is_empty() {
            self.shaped[slot].resize(SHAPE_SLOTS, ShapeSlot::default());
        }
        let bytes = text.as_bytes();
        let shared = {
            let face = if bold { self.bold_face() } else { &self.regular };
            let mut fcache = face.shaped.borrow_mut();
            if fcache.is_empty() {
                fcache.resize(SHAPE_SLOTS, ShapeSlot::default());
            }
            if fcache[base].hash == h && fcache[base].key.as_bytes() == bytes {
                Some(fcache[base].diffs.clone())
            } else if fcache[base + 1].hash == h && fcache[base + 1].key.as_bytes() == bytes {
                Some(fcache[base + 1].diffs.clone())
            } else {
                None
            }
        };
        let result = match shared {
            Some(d) => d,
            None => {
                let d = self.shape_uncached(text, bold);
                let face = if bold { self.bold_face() } else { &self.regular };
                let mut fcache = face.shaped.borrow_mut();
                let victim = if fcache[base].hash == 0 {
                    base
                } else if fcache[base + 1].hash == 0 {
                    base + 1
                } else {
                    base + ((h >> 48) as usize & 1)
                };
                let fe = &mut fcache[victim];
                fe.hash = h;
                fe.key.set(bytes);
                fe.diffs = d.clone();
                d
            }
        };
        let table = &mut self.shaped[slot];
        let victim = if table[base].hash == 0 {
            base
        } else if table[base + 1].hash == 0 {
            base + 1
        } else {
            base + ((h >> 48) as usize & 1)
        };
        let entry = &mut table[victim];
        entry.hash = h;
        entry.key.set(bytes);
        entry.diffs = result;
        entry.diffs.as_deref()
    }

    /// Scans a slice of row characters for ASCII symbol runs (single-pass uninit
    /// stack byte buffer + LUT) and calls `on_diff(col, glyph_id)` for each ligature substitution.
    #[cfg(test)]
    #[inline]
    pub fn shape_chars_row(&mut self, row: &[char], bold: bool, run_buf: &mut String, mut on_diff: impl FnMut(usize, u16)) {
        if !self.ligatures {
            return;
        }
        // 0 = normal graphic, 1 = ligature symbol, 2 = 'w' (triggers on "ww").
        const LIG_CLASS: [u8; 128] = {
            let mut t = [0u8; 128];
            let mut i = 0usize;
            while i < 128 {
                if LIG_SYM[i] {
                    t[i] = 1;
                }
                i += 1;
            }
            t[b'w' as usize] = 2;
            t
        };
        let n = row.len();
        let mut stack = std::mem::MaybeUninit::<[u8; 256]>::uninit();
        let stack_ptr = stack.as_mut_ptr() as *mut u8;
        let mut i = 0usize;
        while i < n {
            // Fast skip of spaces and non-graphic characters.
            let c0 = unsafe { *row.get_unchecked(i) } as u32;
            if c0.wrapping_sub(0x21) >= 94 {
                i += 1;
                while i < n && (unsafe { *row.get_unchecked(i) } as u32).wrapping_sub(0x21) >= 94 {
                    i += 1;
                }
                continue;
            }
            let mut j = i;
            let mut has_sym = false;
            let mut prev_w = false;
            while j < n {
                let u = unsafe { *row.get_unchecked(j) } as u32;
                if u.wrapping_sub(0x21) >= 94 {
                    break;
                }
                let b = u as u8;
                let k = j - i;
                if k < 256 {
                    unsafe { *stack_ptr.add(k) = b };
                }
                let cls = unsafe { *LIG_CLASS.get_unchecked(b as usize) };
                if cls == 1 {
                    has_sym = true;
                    prev_w = false;
                } else if cls == 2 {
                    if prev_w {
                        has_sym = true;
                    }
                    prev_w = true;
                } else {
                    prev_w = false;
                }
                j += 1;
            }
            let rlen = j - i;
            if rlen >= 2 && has_sym {
                let run_str: &str = if rlen <= 256 {
                    // SAFETY: every byte in `stack[..rlen]` was written above and is ASCII 0x21..=0x7E.
                    unsafe { std::str::from_utf8_unchecked(std::slice::from_raw_parts(stack_ptr, rlen)) }
                } else {
                    run_buf.clear();
                    for &c in &row[i..j] {
                        run_buf.push(c);
                    }
                    run_buf.as_str()
                };
                if let Some(diffs) = self.shape(run_str, bold) {
                    for &(k, id) in diffs {
                        on_diff(i + k as usize, id);
                    }
                }
            }
            i = j;
        }
    }

    /// The glyph number a character has without ligatures.
    #[allow(dead_code)]
    pub fn plain_id(&self, c: char, bold: bool) -> u16 {
        if bold { self.bold_face().glyph_index(c) } else { self.regular.glyph_index(c) }
    }
}

/// A cached glyph for an interface font (compact 32-byte layout with combined
/// normal + pre-lifted coverage buffer).
pub struct UiGlyph {
    pub metrics: UiMetrics,
    cov_pair: Box<[u8]>,
}

impl UiGlyph {
    #[inline(always)]
    pub fn cov(&self) -> &[u8] {
        let half = self.cov_pair.len() >> 1;
        unsafe { self.cov_pair.get_unchecked(..half) }
    }

    #[inline(always)]
    pub fn lifted(&self) -> &[u8] {
        let half = self.cov_pair.len() >> 1;
        unsafe { self.cov_pair.get_unchecked(half..) }
    }
}

/// An interface font at one size, for jot's own words.
pub struct UiFont {
    face: Rc<Face>,
    scaler: Rc<std::cell::RefCell<Option<ScaleContext>>>,
    pub lcd: Option<Lcd>,
    pub px: f32,
    pub ascent: i32,
    pub height: i32,
    ascii_cache: Option<Box<[Option<UiGlyph>; 96]>>,
    /// Dedicated O(1) slot for `'…'` (U+2026) used heavily by `text_fit`.
    ellipsis: Option<Box<UiGlyph>>,
    cache: HashMap<char, UiGlyph>,
}

impl UiFont {
    fn new(face: &Rc<Face>, px: f32, lcd: Option<Lcd>, scaler: &Rc<std::cell::RefCell<Option<ScaleContext>>>) -> UiFont {
        // The face shared, parsed once: only the size is its own.
        let face = face.clone();
        let (ascent, descent, _) = face.line_metrics(px).expect("line metrics");
        // The ascent on a whole pixel, as hinting puts the tops of letters.
        UiFont {
            face,
            scaler: scaler.clone(),
            lcd,
            px,
            ascent: ascent.round() as i32,
            height: (ascent - descent).ceil() as i32,
            ascii_cache: None,
            ellipsis: None,
            cache: HashMap::new(),
        }
    }

    fn make_glyph(&mut self, c: char) -> UiGlyph {
        let gid = self.face.glyph_index(c);
        let own = gid != 0 || c.is_whitespace();
        let fallback = if own { None } else { ui_fallback(c) };
        let face = fallback.as_deref().unwrap_or(&self.face);
        if own || fallback.is_some() {
            let gid = if own { gid } else { face.glyph_index(c) };
            let adv = face.advance_width(gid, self.px);
            let r = {
                let mut guard = self.scaler.borrow_mut();
                let ctx = guard.get_or_insert_with(ScaleContext::new);
                face.raster(ctx, gid, self.px, self.lcd)
            };
            let m = UiMetrics {
                xmin: r.left as i16,
                ymin: (r.top - r.height as i32) as i16,
                width: r.width as u16,
                height: r.height as u16,
                advance_width: adv,
            };
            let cov_pair = crate::canvas::make_cov_pair(&r.coverage);
            UiGlyph { metrics: m, cov_pair }
        } else {
            UiGlyph { metrics: UiMetrics::default(), cov_pair: Box::new([]) }
        }
    }

    #[cold]
    #[inline(never)]
    fn glyph_miss(&mut self, c: char) -> &UiGlyph {
        let u = (c as u32).wrapping_sub(0x20);
        if u < 96 {
            let idx = u as usize;
            let made = self.make_glyph(c);
            let cache = self.ascii_cache.get_or_insert_with(|| {
                (0..96).map(|_| None).collect::<Vec<_>>().into_boxed_slice().try_into().ok().unwrap()
            });
            cache[idx] = Some(made);
            return unsafe { cache[idx].as_ref().unwrap_unchecked() };
        }
        if c == '…' {
            let made = self.make_glyph(c);
            self.ellipsis = Some(Box::new(made));
            return unsafe { self.ellipsis.as_deref().unwrap_unchecked() };
        }
        if !self.cache.contains_key(&c) {
            let made = self.make_glyph(c);
            self.cache.insert(c, made);
        }
        &self.cache[&c]
    }

    /// A character's coverage, hinted as the terminal's are, with the
    /// font's own advance so words keep their width. A character the
    /// interface's font lacks (a program's title often has symbols: a
    /// spinner, a star, an emoji) is drawn from a font that has it, as
    /// fontconfig finds; none has it, it is left out, not drawn as the
    /// font's box for a missing letter.
    #[inline(always)]
    pub fn glyph(&mut self, c: char) -> &UiGlyph {
        let u = (c as u32).wrapping_sub(0x20);
        if u < 96 {
            let idx = u as usize;
            if self.ascii_cache.as_ref().is_some_and(|cache| cache[idx].is_some()) {
                return unsafe { self.ascii_cache.as_ref().unwrap_unchecked()[idx].as_ref().unwrap_unchecked() };
            }
        } else if c == '…' && self.ellipsis.is_some() {
            return unsafe { self.ellipsis.as_deref().unwrap_unchecked() };
        }
        self.glyph_miss(c)
    }

    pub fn width(&mut self, text: &str) -> i32 {
        text.chars().map(|c| self.glyph(c).metrics.advance_width).sum::<f32>().round() as i32
    }

    /// Zero-alloc width measurement for a `&[char]` slice (e.g. `TextField`).
    #[allow(dead_code)]
    pub fn width_chars(&mut self, chars: &[char]) -> i32 {
        chars.iter().map(|&c| self.glyph(c).metrics.advance_width).sum::<f32>().round() as i32
    }
}


/// Box-drawing (U+2500–257F) and block (U+2580–259F) characters drawn
/// from their shapes.
mod shapes {
    use super::Glyph;

    /// Line weights of the four arms, up, right, down, left: 0 none,
    /// 1 light, 2 heavy, 3 double.
    fn arms(c: char) -> Option<[u8; 4]> {
        Some(match c {
            '─' => [0, 1, 0, 1],
            '━' => [0, 2, 0, 2],
            '│' => [1, 0, 1, 0],
            '┃' => [2, 0, 2, 0],
            '┌' => [0, 1, 1, 0],
            '┍' => [0, 2, 1, 0],
            '┎' => [0, 1, 2, 0],
            '┏' => [0, 2, 2, 0],
            '┐' => [0, 0, 1, 1],
            '┑' => [0, 0, 1, 2],
            '┒' => [0, 0, 2, 1],
            '┓' => [0, 0, 2, 2],
            '└' => [1, 1, 0, 0],
            '┕' => [1, 2, 0, 0],
            '┖' => [2, 1, 0, 0],
            '┗' => [2, 2, 0, 0],
            '┘' => [1, 0, 0, 1],
            '┙' => [1, 0, 0, 2],
            '┚' => [2, 0, 0, 1],
            '┛' => [2, 0, 0, 2],
            '├' => [1, 1, 1, 0],
            '┝' => [1, 2, 1, 0],
            '┠' => [2, 1, 2, 0],
            '┣' => [2, 2, 2, 0],
            '┤' => [1, 0, 1, 1],
            '┥' => [1, 0, 1, 2],
            '┨' => [2, 0, 2, 1],
            '┫' => [2, 0, 2, 2],
            '┬' => [0, 1, 1, 1],
            '┯' => [0, 2, 1, 2],
            '┰' => [0, 1, 2, 1],
            '┳' => [0, 2, 2, 2],
            '┴' => [1, 1, 0, 1],
            '┷' => [1, 2, 0, 2],
            '┸' => [2, 1, 0, 1],
            '┻' => [2, 2, 0, 2],
            '┼' => [1, 1, 1, 1],
            '┿' => [1, 2, 1, 2],
            '╂' => [2, 1, 2, 1],
            '╋' => [2, 2, 2, 2],
            '╴' => [0, 0, 0, 1],
            '╵' => [1, 0, 0, 0],
            '╶' => [0, 1, 0, 0],
            '╷' => [0, 0, 1, 0],
            '╸' => [0, 0, 0, 2],
            '╹' => [2, 0, 0, 0],
            '╺' => [0, 2, 0, 0],
            '╻' => [0, 0, 2, 0],
            '═' => [0, 3, 0, 3],
            '║' => [3, 0, 3, 0],
            '╔' => [0, 3, 3, 0],
            '╗' => [0, 0, 3, 3],
            '╚' => [3, 3, 0, 0],
            '╝' => [3, 0, 0, 3],
            '╠' => [3, 3, 3, 0],
            '╣' => [3, 0, 3, 3],
            '╦' => [0, 3, 3, 3],
            '╩' => [3, 3, 0, 3],
            '╬' => [3, 3, 3, 3],
            _ => return None,
        })
    }

    struct Bits {
        cov: Vec<u8>,
        w: i32,
        h: i32,
    }

    impl Bits {
        fn fill(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, a: u8) {
            for y in y0.max(0)..y1.min(self.h) {
                for x in x0.max(0)..x1.min(self.w) {
                    let p = &mut self.cov[(y * self.w + x) as usize];
                    *p = (*p).max(a);
                }
            }
        }
    }

    pub fn draw(c: char, w: i32, h: i32) -> Option<Glyph> {
        let (wu, hu) = (w as usize, h as usize);
        let mut b = Bits { cov: vec![0u8; wu * hu], w, h };
        let light = (h as f32 / 18.0).round().max(1.0) as i32;
        let heavy = light * 2;
        let (cx, cy) = (w / 2, h / 2);
        if let Some(arms) = arms(c) {
            let t = |weight: u8| if weight == 2 { heavy } else { light };
            // Horizontal arms run to the middle and as far again as the
            // vertical line is thick, so the corners close.
            let vt = t(arms[0].max(arms[2]));
            let ht = t(arms[1].max(arms[3]));
            for (i, &weight) in arms.iter().enumerate() {
                if weight == 0 {
                    continue;
                }
                let th = t(weight);
                let offsets: &[i32] = if weight == 3 { &[-light, light] } else { &[0] };
                for &o in offsets {
                    match i {
                        0 => b.fill(cx - th / 2 + o, 0, cx - th / 2 + o + th, cy + ht / 2 + ht % 2 + if weight == 3 { light } else { 0 }, 255),
                        2 => b.fill(cx - th / 2 + o, cy - ht / 2 - if weight == 3 { light } else { 0 }, cx - th / 2 + o + th, h, 255),
                        1 => b.fill(cx - vt / 2 - if weight == 3 { light } else { 0 }, cy - th / 2 + o, w, cy - th / 2 + o + th, 255),
                        _ => b.fill(0, cy - th / 2 + o, cx + vt / 2 + vt % 2 + if weight == 3 { light } else { 0 }, cy - th / 2 + o + th, 255),
                    }
                }
            }
            let cov_pair = crate::canvas::make_cov_pair(&b.cov);
            return Some(Glyph { left: 0, top: 0, width: wu as u16, height: hu as u16, lcd: false, cov_pair, color: None });
        }
        // Rounded corners: a quarter of a circle from the middle of one
        // edge to the middle of the other, smoothed.
        if let Some((sx, sy)) = match c {
            '╭' => Some((1, 1)),
            '╮' => Some((-1, 1)),
            '╯' => Some((-1, -1)),
            '╰' => Some((1, -1)),
            _ => None,
        } {
            let r = (w.min(h) / 2) as f32;
            // The circle's centre, inside the corner the arc bends round.
            let (ox, oy) = (cx as f32 + 0.5 * light as f32 % 2.0 + sx as f32 * r, cy as f32 + sy as f32 * r);
            let half = light as f32 / 2.0;
            for y in 0..h {
                for x in 0..w {
                    let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                    let dx = px - ox;
                    let dy = py - oy;
                    let inside = dx * sx as f32 <= 0.0 && dy * sy as f32 <= 0.0;
                    let a = if inside {
                        let d = ((dx * dx + dy * dy).sqrt() - r).abs();
                        ((half + 0.5 - d).clamp(0.0, 1.0) * 255.0) as u8
                    } else {
                        0
                    };
                    b.cov[y as usize * wu + x as usize] = a;
                }
            }
            // The straight runs beyond the arc to the cell's edges.
            let lx = cx - light / 2;
            let ly = cy - light / 2;
            if sy == 1 {
                b.fill(lx, (oy) as i32, lx + light, h, 255);
            } else {
                b.fill(lx, 0, lx + light, oy.ceil() as i32, 255);
            }
            if sx == 1 {
                b.fill(ox as i32, ly, w, ly + light, 255);
            } else {
                b.fill(0, ly, ox.ceil() as i32, ly + light, 255);
            }
            let cov_pair = crate::canvas::make_cov_pair(&b.cov);
            return Some(Glyph { left: 0, top: 0, width: wu as u16, height: hu as u16, lcd: false, cov_pair, color: None });
        }
        let eighth_h = |n: i32| (h * n + 4) / 8;
        let eighth_w = |n: i32| (w * n + 4) / 8;
        let quad = |b: &mut Bits, q: [bool; 4]| {
            // top left, top right, bottom left, bottom right
            if q[0] {
                b.fill(0, 0, cx, cy, 255);
            }
            if q[1] {
                b.fill(cx, 0, w, cy, 255);
            }
            if q[2] {
                b.fill(0, cy, cx, h, 255);
            }
            if q[3] {
                b.fill(cx, cy, w, h, 255);
            }
        };
        match c {
            '▀' => b.fill(0, 0, w, cy, 255),
            '▁'..='▇' | '█' => {
                let n = c as i32 - '▀' as i32;
                b.fill(0, h - eighth_h(n), w, h, 255);
            }
            '▉'..='▏' => {
                let n = 8 - (c as i32 - '█' as i32);
                b.fill(0, 0, eighth_w(n), h, 255);
            }
            '▐' => b.fill(cx, 0, w, h, 255),
            '░' => b.fill(0, 0, w, h, 64),
            '▒' => b.fill(0, 0, w, h, 128),
            '▓' => b.fill(0, 0, w, h, 192),
            '▔' => b.fill(0, 0, w, eighth_h(1), 255),
            '▕' => b.fill(w - eighth_w(1), 0, w, h, 255),
            '▖' => quad(&mut b, [false, false, true, false]),
            '▗' => quad(&mut b, [false, false, false, true]),
            '▘' => quad(&mut b, [true, false, false, false]),
            '▙' => quad(&mut b, [true, false, true, true]),
            '▚' => quad(&mut b, [true, false, false, true]),
            '▛' => quad(&mut b, [true, true, true, false]),
            '▜' => quad(&mut b, [true, true, false, true]),
            '▝' => quad(&mut b, [false, true, false, false]),
            '▞' => quad(&mut b, [false, true, true, false]),
            '▟' => quad(&mut b, [false, true, true, true]),
            _ => return None,
        }
        let cov_pair = crate::canvas::make_cov_pair(&b.cov);
        Some(Glyph { left: 0, top: 0, width: wu as u16, height: hu as u16, lcd: false, cov_pair, color: None })
    }
}


/// Whether a character is drawn as a color emoji when nothing says how:
/// Unicode's Emoji_Presentation. Below U+1F000 most symbols are text by
/// default (✓ ✔ ★ ⌘ ⏎ ☐), drawn in the text's color as other terminals
/// and editors draw them; only these few are pictures.
fn emoji_by_default(c: char) -> bool {
    let u = c as u32;
    if u >= 0x1F000 {
        return true;
    }
    matches!(u,
        0x231A..=0x231B | 0x23E9..=0x23EC | 0x23F0 | 0x23F3 | 0x25FD..=0x25FE | 0x2614..=0x2615 | 0x2648..=0x2653 | 0x267F | 0x2693 | 0x26A1
        | 0x26AA..=0x26AB | 0x26BD..=0x26BE | 0x26C4..=0x26C5 | 0x26CE | 0x26D4 | 0x26EA | 0x26F2..=0x26F3 | 0x26F5 | 0x26FA | 0x26FD
        | 0x2705 | 0x270A..=0x270B | 0x2728 | 0x274C | 0x274E | 0x2753..=0x2755 | 0x2757 | 0x2795..=0x2797 | 0x27B0 | 0x27BF
        | 0x2B1B..=0x2B1C | 0x2B50 | 0x2B55)
}

/// Read X11 `RESOURCE_MANAGER` directly via x11-dl (avoids spawning `xrdb`).
/// Returns `Some(Some(s))` if X11 connected and had `RESOURCE_MANAGER`,
/// `Some(None)` if X11 connected with no property set, or `None` if X11 could not open.
#[cfg(not(target_arch = "wasm32"))]
fn x11_resource_manager() -> Option<Option<String>> {
    let xlib = x11_dl::xlib::Xlib::open().ok()?;
    unsafe {
        let dpy = (xlib.XOpenDisplay)(std::ptr::null());
        if dpy.is_null() {
            return None;
        }
        let ptr = (xlib.XResourceManagerString)(dpy);
        let res = if ptr.is_null() {
            None
        } else {
            Some(std::ffi::CStr::from_ptr(ptr).to_string_lossy().into_owned())
        };
        (xlib.XCloseDisplay)(dpy);
        Some(res)
    }
}

#[cfg(target_arch = "wasm32")]
fn x11_resource_manager() -> Option<Option<String>> {
    None
}

/// Subpixel text as the setting asks: "rgb", "bgr" or "none", or "auto"
/// to do as the desktop does. Chrome and other X11 programs follow
/// Xft.rgba; on Wayland, GNOME's own setting says.
pub fn lcd_for(setting: &str) -> Option<Lcd> {
    match setting.trim().to_lowercase().as_str() {
        "rgb" => return Some(Lcd::Rgb),
        "bgr" => return Some(Lcd::Bgr),
        "none" | "gray" | "grayscale" | "off" => return None,
        _ => {}
    }
    static FOUND: std::sync::OnceLock<Option<Lcd>> = std::sync::OnceLock::new();
    *FOUND.get_or_init(|| {
        let run = |cmd: &str, args: &[&str]| Command::new(cmd).args(args).output().ok().map(|o| String::from_utf8_lossy(&o.stdout).into_owned());
        let from = |order: &str| match order.trim().trim_matches('\'') {
            "rgb" => Some(Lcd::Rgb),
            "bgr" => Some(Lcd::Bgr),
            _ => None,
        };
        if std::env::var_os("DISPLAY").is_some() {
            let rm = match x11_resource_manager() {
                Some(v) => v,
                None => run("xrdb", &["-query"]),
            };
            if let Some(out) = rm {
                if let Some(line) = out.lines().find(|l| l.starts_with("Xft.rgba:")) {
                    return from(line.trim_start_matches("Xft.rgba:"));
                }
            }
        }
        // Only query GNOME gsettings when running under a GNOME/desktop session
        // (avoids spawning two gsettings subprocesses on bare X11/Xvfb).
        let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
        if !desktop.is_empty() || std::env::var_os("WAYLAND_DISPLAY").is_some() {
            let aa = run("gsettings", &["get", "org.gnome.desktop.interface", "font-antialiasing"])?;
            if aa.trim().trim_matches('\'') != "rgba" {
                return None;
            }
            return from(&run("gsettings", &["get", "org.gnome.desktop.interface", "font-rgba-order"])?);
        }
        None
    })
}

/// Symbols no font a phone has: arrows, technical (⏵ ⏸ ⏺), shapes,
/// dingbats (✻ ✶), a subset of Noto Sans Symbols 2 (OFL,
/// assets/NotoSansSymbols2-LICENSE.txt), named by BUNDLED where a font's
/// file would be.
const SYMBOLS: &[u8] = include_bytes!("../assets/NotoSansSymbols2-subset.ttf");
const BUNDLED: &str = "<jot>/NotoSansSymbols2-subset.ttf";

/// A font file's bytes, the bundled one's too.
fn read_font(file: &str) -> Option<Vec<u8>> {
    if file == BUNDLED {
        return Some(SYMBOLS.to_vec());
    }
    std::fs::read(file).ok()
}

/// A font file with character `c` in it, of a kind (`monospace`, `sans`):
/// fontconfig's answer; on Android, which has none, the first of the
/// system's own fonts that has it (symbols, then the rest).
fn font_file_with(c: char, kind: &str) -> Option<String> {
    #[cfg(target_os = "android")]
    {
        let _ = kind;
        struct AndroidFontIndex {
            faces: Vec<(String, Option<Face>)>,
            extra_paths: Option<Vec<String>>,
        }
        thread_local! {
            static INDEX: std::cell::RefCell<AndroidFontIndex> = std::cell::RefCell::new(AndroidFontIndex {
                faces: Vec::new(),
                extra_paths: None,
            });
        }
        const SYSTEM: [&str; 7] = [
            "/system/fonts/DroidSansMono.ttf",
            "/system/fonts/NotoSansSymbols-Regular-Subsetted.ttf",
            "/system/fonts/NotoSansSymbols-Regular-Subsetted2.ttf",
            "/system/fonts/NotoSansMath-Regular.ttf",
            "/system/fonts/Roboto-Regular.ttf",
            "/system/fonts/DroidSans.ttf",
            "/system/fonts/NotoSansCJK-Regular.ttc",
        ];
        INDEX.with(|idx| {
            let mut idx = idx.borrow_mut();
            // 1. Check the 7 priority system fonts (loaded lazily once each).
            for path in SYSTEM {
                let pos = match idx.faces.iter().position(|(p, _)| p == path) {
                    Some(i) => i,
                    None => {
                        let face = std::fs::read(path).ok().and_then(|b| Face::new(b, 0));
                        idx.faces.push((path.to_string(), face));
                        idx.faces.len() - 1
                    }
                };
                if idx.faces[pos].1.as_ref().is_some_and(|f| f.glyph_index(c) != 0) {
                    return Some(path.to_string());
                }
            }
            // 2. Check bundled NotoSansSymbols2 BEFORE scanning /system/fonts (zero disk I/O!).
            let bpos = match idx.faces.iter().position(|(p, _)| p == BUNDLED) {
                Some(i) => i,
                None => {
                    idx.faces.push((BUNDLED.to_string(), Face::new_static(SYMBOLS, 0)));
                    idx.faces.len() - 1
                }
            };
            if idx.faces[bpos].1.as_ref().is_some_and(|f| f.glyph_index(c) != 0) {
                return Some(BUNDLED.to_string());
            }
            // 3. Check already-loaded extra system fonts.
            for (path, face) in idx.faces.iter().skip(SYSTEM.len() + 1) {
                if face.as_ref().is_some_and(|f| f.glyph_index(c) != 0) {
                    return Some(path.clone());
                }
            }
            // 4. Scan remaining /system/fonts once (skipping Emoji & weight/italic duplicates).
            let paths = idx.extra_paths.get_or_insert_with(|| {
                let mut all: Vec<String> = std::fs::read_dir("/system/fonts")
                    .into_iter()
                    .flatten()
                    .flatten()
                    .map(|e| e.path())
                    .filter(|p| p.extension().is_some_and(|x| x == "ttf" || x == "otf"))
                    .map(|p| p.display().to_string())
                    .filter(|p| {
                        !p.contains("Emoji")
                            && !p.contains("Italic")
                            && !p.contains("Bold")
                            && !p.contains("Thin")
                            && !p.contains("Light")
                            && !p.contains("Medium")
                            && !p.contains("Black")
                            && !SYSTEM.contains(&p.as_str())
                    })
                    .collect();
                all.sort();
                all
            });
            for path in paths.clone() {
                if idx.faces.iter().any(|(q, _)| *q == path) {
                    continue;
                }
                if let Some(face) = std::fs::read(&path).ok().and_then(|b| Face::new(b, 0)) {
                    if face.glyph_index(c) != 0 {
                        idx.faces.push((path.clone(), Some(face)));
                        return Some(path);
                    }
                }
            }
            None
        })
    }
    #[cfg(not(target_os = "android"))]
    {
        let pattern = format!("{kind}:charset={:x}:color=false", c as u32);
        let out = Command::new("fc-match").args(["-f", "%{file}", &pattern]).output().ok()?;
        String::from_utf8(out.stdout).ok()
    }
}

/// A font with `c` in it for the interface's text, asked of fontconfig
/// once per character and kept once loaded, shared by every interface
/// size.
fn ui_fallback(c: char) -> Option<std::rc::Rc<Face>> {
    thread_local! {
        static BY_CHAR: std::cell::RefCell<HashMap<char, Option<std::rc::Rc<Face>>>> = Default::default();
        static BY_FILE: std::cell::RefCell<HashMap<String, std::rc::Rc<Face>>> = Default::default();
    }
    if let Some(f) = BY_CHAR.with(|m| m.borrow().get(&c).cloned()) {
        return f;
    }
    let found = (|| {
        let file = font_file_with(c, "sans")?;
        let face = match BY_FILE.with(|m| m.borrow().get(&file).cloned()) {
            Some(f) => f,
            None => {
                let f = std::rc::Rc::new(Face::new(read_font(&file)?, 0)?);
                BY_FILE.with(|m| m.borrow_mut().insert(file, f.clone()));
                f
            }
        };
        (face.glyph_index(c) != 0).then_some(face)
    })();
    BY_CHAR.with(|m| m.borrow_mut().insert(c, found.clone()));
    found
}

#[cfg(test)]
mod metrics_tests {
    use super::*;

    #[test]
    fn swash_metrics_match_fontdue() {
        for &(bytes, name) in &[(FIRA, "FiraCode"), (GEIST, "Geist")] {
            let fd = fontdue::Font::from_bytes(bytes, fontdue::FontSettings::default()).unwrap();
            let sw = Face::new_static(bytes, 0).unwrap();
            for &px in &[13.0f32, 26.0] {
                let fm = fd.horizontal_line_metrics(px).unwrap();
                let (ascent, descent, line_gap) = sw.line_metrics(px).unwrap();
                assert!((ascent - fm.ascent).abs() < 0.05, "{name} {px} ascent: {ascent} vs {}", fm.ascent);
                assert!((descent - fm.descent).abs() < 0.05, "{name} {px} descent: {descent} vs {}", fm.descent);
                assert!((line_gap - fm.line_gap).abs() < 0.05, "{name} {px} gap: {line_gap} vs {}", fm.line_gap);
                for ch in ['M', 'a', 'W', '0', ' ', '─'] {
                    let fadv = fd.metrics(ch, px).advance_width;
                    let sadv = sw.advance_width(sw.glyph_index(ch), px);
                    assert!((sadv - fadv).abs() < 0.05, "{name} {px} {ch:?} adv: {sadv} vs {fadv}");
                }
            }
        }
    }

    #[test]
    fn fast_ligature_shape_matches_default_rustybuzz() {
        let choice = Choice {
            family: TERMINAL_DEFAULT.to_string(),
            size: 13.0,
            ui_family: INTERFACE_DEFAULT.to_string(),
            ui_size: 13.0,
            ligatures: true,
            bold: true,
            lcd: Some(Lcd::Rgb),
            line_height: 1.2,
        };
        let mut fonts = Fonts::new(&choice, 1.0);
        let samples = [
            "->", "=>", "!=", "==", "===", "!==", "<=", ">=", "::", ":::", "//", "/*", "*/", "&&", "||",
            "..", "...", "..=", "<<", ">>", "<=>", "<!--", "-->", "|>", "<|", "++", "--", "---", "**",
            "0xff", "0x1A2B", "10x20", "1920x1080", "www", "www.example.com", "12:34:56", "A-B", "a-b",
            "render_frame(canvas:", "&mut", "Canvas,", "color:", "u32)", "Result<usize,", "Error>",
            "cells.iter().enumerate()", "value_a(x,", "value_b(z)", "src/app.rs:3650",
            "550e8400-e29b-41d4-a716-446655440000", "2026-12-09T08:56:11Z", "worker-04",
            "foo::bar::baz(a->b != c && d <= e)", "/* width >= 1920 && height <= 2160 -> ok */",
            "#[derive(Clone, Debug)]", "fn main() -> Result<(), Box<dyn Error>>",
            "hello", "a", "", "x", "0", "foo_bar_baz", "((src >> 24) & 0xff)",
            "é -> café != naïve", "🦀 => ok",
        ];
        for bold in [false, true] {
            let face = if bold { fonts.bold_face() } else { &fonts.regular };
            let rb = face.rb_face().unwrap();
            let mut expected_list = Vec::new();
            for &s in &samples {
                let mut buf = rustybuzz::UnicodeBuffer::new();
                buf.push_str(s);
                let out = rustybuzz::shape(rb, &[], buf);
                let infos = out.glyph_infos();
                let mut d = Vec::new();
                let mut n = 0usize;
                for (k, c) in s.chars().enumerate() {
                    n += 1;
                    if let Some(g) = infos.get(k) {
                        let id = g.glyph_id as u16;
                        if id != face.glyph_index(c) {
                            d.push((k as u16, id));
                        }
                    }
                }
                expected_list.push((infos.len() == n && !d.is_empty()).then_some(d));
            }
            for (&s, expected) in samples.iter().zip(expected_list.iter()) {
                let got = fonts.shape(s, bold).map(|sl| sl.to_vec());
                assert_eq!(&got, expected, "mismatch for bold={bold} text={s:?}");
            }
        }
    }
}
