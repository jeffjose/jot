//! Links in what a pane shows: the URL under the pointer has a chip, a
//! soft tint, behind it and the hand; a click copies it, a double click
//! (or a Ctrl click) opens it in the browser. A URL that runs on past the
//! end of a row, wrapped, is one link across the rows. A path that is there on disk is a link
//! too: a file opens in your editor in a pane to the right, at the line
//! after it (`src/app.rs:42`), and a folder opens a pane in it.

use super::*;
use crate::vt::Span;
use std::path::PathBuf;

/// What a link goes to.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    Url(String),
    /// A file, and the line named after it.
    File(PathBuf, Option<u32>),
    Folder(PathBuf),
    /// A thing to copy, nothing to open: a size, a hash, a UUID, an
    /// email address, a version, a colour (see tokens). A click copies it.
    Text(String, Token),
}

/// What a Text is, for its tooltip.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Token {
    Size,
    Hash,
    Uuid,
    Email,
    Version,
    Color,
    Duration,
    Time,
}

impl Token {
    pub fn name(self) -> &'static str {
        match self {
            Token::Size => "size",
            Token::Hash => "hash",
            Token::Uuid => "UUID",
            Token::Email => "email address",
            Token::Version => "version",
            Token::Color => "color",
            Token::Duration => "duration",
            Token::Time => "time",
        }
    }
}

impl Target {
    /// As copied: the URL, or the path (a file's line after it).
    pub fn text(&self) -> String {
        match self {
            Target::Url(u) => u.clone(),
            Target::File(p, Some(n)) => format!("{}:{n}", p.display()),
            Target::File(p, None) | Target::Folder(p) => p.display().to_string(),
            Target::Text(t, _) => t.clone(),
        }
    }
}

/// Things to copy in a line of text, none a link (see Target::Text):
/// where each starts and ends, and what it is. A size (5.7GiB, 6.7 GB,
/// 4.0K as ls -h says it), a commit's hash (7 to 40 of 0-9 a-f, a digit
/// and a letter among them), a UUID, an email address, a version
/// (v1.2.3, 0.30.5-beta), a colour (#3E63DD).
#[inline]
fn starts_ascii_ci(slice: &[char], pat: &[u8]) -> bool {
    slice.len() >= pat.len()
        && slice
            .iter()
            .zip(pat.iter())
            .all(|(&c, &b)| c.is_ascii() && (c as u8).eq_ignore_ascii_case(&b))
}

#[inline]
fn color_fresh(line: &[char], i: usize) -> bool {
    if i == 0 {
        return true;
    }
    let prev = line[i - 1];
    !(prev.is_alphanumeric() || matches!(prev, '.' | '_' | '-' | '/' | '@' | '#'))
}

#[inline]
fn token_ends(line: &[char], j: usize) -> bool {
    match line.get(j).copied() {
        None => true,
        Some(c) => !(c.is_alphanumeric() || c == '_' || (c == '.' && line.get(j + 1).is_some_and(|d| d.is_alphanumeric()))),
    }
}

const TOK_ALNUM_HASH: u8 = 1;
const TOK_EMAIL_EXTRA: u8 = 2;
const TOK_NON_FRESH: u8 = 4;

const TOK_LUT: [u8; 128] = {
    let mut t = [0u8; 128];
    let mut i = 0usize;
    while i < 128 {
        let b = i as u8;
        let mut f = 0u8;
        if b.is_ascii_alphanumeric() {
            f |= TOK_ALNUM_HASH | TOK_NON_FRESH;
        }
        if b == b'#' {
            f |= TOK_ALNUM_HASH | TOK_NON_FRESH;
        }
        if matches!(b, b'.' | b'_' | b'%' | b'+' | b'-') {
            f |= TOK_EMAIL_EXTRA;
        }
        if matches!(b, b'.' | b'_' | b'-' | b'/' | b'@' | b'#') {
            f |= TOK_NON_FRESH;
        }
        t[i] = f;
        i += 1;
    }
    t
};

#[inline(always)]
fn is_non_fresh_prev(c: char) -> bool {
    let u = c as u32;
    if u < 128 {
        (TOK_LUT[u as usize] & TOK_NON_FRESH) != 0
    } else {
        c.is_alphanumeric()
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn contains_char_avx2(line: &[char], target: char) -> bool {
    use std::arch::x86_64::*;
    let n = line.len();
    let ptr = line.as_ptr() as *const i32;
    let vt = _mm256_set1_epi32(target as u32 as i32);
    let mut i = 0usize;
    while i + 8 <= n {
        let v = _mm256_loadu_si256(ptr.add(i) as *const __m256i);
        let eq = _mm256_cmpeq_epi32(v, vt);
        if _mm256_testz_si256(eq, eq) == 0 {
            return true;
        }
        i += 8;
    }
    while i < n {
        if *line.get_unchecked(i) == target {
            return true;
        }
        i += 1;
    }
    false
}

#[cfg(target_arch = "x86_64")]
#[inline(always)]
fn has_avx2() -> bool {
    use std::sync::atomic::{AtomicU8, Ordering};
    static CACHED: AtomicU8 = AtomicU8::new(0);
    match CACHED.load(Ordering::Relaxed) {
        1 => false,
        2 => true,
        _ => {
            let v = is_x86_feature_detected!("avx2");
            CACHED.store(if v { 2 } else { 1 }, Ordering::Relaxed);
            v
        }
    }
}

#[inline]
fn contains_char_fast(line: &[char], target: char) -> bool {
    #[cfg(target_arch = "x86_64")]
    if line.len() >= 16 && has_avx2() {
        return unsafe { contains_char_avx2(line, target) };
    }
    line.contains(&target)
}

pub fn tokens(line: &[char]) -> Vec<(usize, usize, Token)> {
    let mut out = Vec::new();
    let n = line.len();
    if n == 0 {
        return out;
    }
    let has_at = contains_char_fast(line, '@');
    let start_mask = if has_at { TOK_ALNUM_HASH | TOK_EMAIL_EXTRA } else { TOK_ALNUM_HASH };
    let mut i = 0;
    while i < n {
        let c = line[i];
        let u = c as u32;
        if u >= 128 || (TOK_LUT[u as usize] & start_mask) == 0 {
            i += 1;
            continue;
        }
        // A colour may follow a colon (color:#3E63DD); nothing else may
        // (a port, a time).
        let fresh = if i == 0 {
            true
        } else {
            let prev = line[i - 1];
            if prev == ':' {
                c == '#' || starts_ascii_ci(&line[i..], b"rgb") || starts_ascii_ci(&line[i..], b"hsl")
            } else {
                !is_non_fresh_prev(prev)
            }
        };
        if fresh {
            if let Some((end, kind)) = token_at(line, i, has_at) {
                out.push((i, end, kind));
                i = end;
                continue;
            }
        }
        // Advance past the current non-fresh run: any char where `is_non_fresh_prev`
        // is true guarantees the next position cannot be `fresh`.
        i += 1;
        while i < n && is_non_fresh_prev(line[i - 1]) {
            i += 1;
        }
    }
    out
}

/// The colour a token says (#3E63DD, #fff8, rgb(229, 72, 77), rgba(0 0 0 /
/// 50%), hsl(151 55% 42%), hsla(151deg, 55%, 42%, .5)): as 0xRRGGBB, and its
/// alpha 0 to 255.
pub fn color_of(text: &str) -> Option<(u32, u8)> {
    let t = text.trim();
    if let Some(h) = t.strip_prefix('#') {
        let bytes = h.as_bytes();
        let hex = |b: u8| -> Option<u32> {
            match b {
                b'0'..=b'9' => Some((b - b'0') as u32),
                b'a'..=b'f' => Some((b - b'a' + 10) as u32),
                b'A'..=b'F' => Some((b - b'A' + 10) as u32),
                _ => None,
            }
        };
        let (rgb, a) = match bytes.len() {
            3 => {
                let (r, g, b) = (hex(bytes[0])?, hex(bytes[1])?, hex(bytes[2])?);
                (((r * 17) << 16) | ((g * 17) << 8) | (b * 17), 255)
            }
            4 => {
                let (r, g, b, a) = (hex(bytes[0])?, hex(bytes[1])?, hex(bytes[2])?, hex(bytes[3])?);
                (((r * 17) << 16) | ((g * 17) << 8) | (b * 17), a * 17)
            }
            6 => {
                let (r0, r1, g0, g1, b0, b1) = (hex(bytes[0])?, hex(bytes[1])?, hex(bytes[2])?, hex(bytes[3])?, hex(bytes[4])?, hex(bytes[5])?);
                ((r0 << 20) | (r1 << 16) | (g0 << 12) | (g1 << 8) | (b0 << 4) | b1, 255)
            }
            8 => {
                let (r0, r1, g0, g1, b0, b1, a0, a1) = (hex(bytes[0])?, hex(bytes[1])?, hex(bytes[2])?, hex(bytes[3])?, hex(bytes[4])?, hex(bytes[5])?, hex(bytes[6])?, hex(bytes[7])?);
                ((r0 << 20) | (r1 << 16) | (g0 << 12) | (g1 << 8) | (b0 << 4) | b1, (a0 << 4) | a1)
            }
            _ => return None,
        };
        return Some((rgb, a as u8));
    }
    let open = t.find('(')?;
    let name = &t[..open];
    let is_rgb = name.eq_ignore_ascii_case("rgb") || name.eq_ignore_ascii_case("rgba");
    let is_hsl = !is_rgb && (name.eq_ignore_ascii_case("hsl") || name.eq_ignore_ascii_case("hsla"));
    if !is_rgb && !is_hsl {
        return None;
    }
    let inner = t[open + 1..].strip_suffix(')')?;
    // Its numbers, by commas, spaces or a slash before the alpha (zero heap allocation).
    let mut parts = [""; 4];
    let mut nparts = 0usize;
    for p in inner.split(|c: char| c == ',' || c == '/' || c.is_whitespace()) {
        if !p.is_empty() {
            if nparts >= 4 {
                return None;
            }
            parts[nparts] = p;
            nparts += 1;
        }
    }
    if nparts != 3 && nparts != 4 {
        return None;
    }
    let num = |p: &str| -> Option<(f32, bool)> {
        let (v, pct) = match p.strip_suffix('%') {
            Some(v) => (v, true),
            None => {
                let pb = p.as_bytes();
                let stripped = if pb.len() >= 3 && pb[pb.len() - 3..].eq_ignore_ascii_case(b"deg") {
                    &p[..p.len() - 3]
                } else {
                    p
                };
                (stripped, false)
            }
        };
        v.parse::<f32>().ok().filter(|f| f.is_finite()).map(|f| (f, pct))
    };
    let alpha = if nparts == 4 {
        let (v, pct) = num(parts[3])?;
        let a = if pct { v / 100.0 } else { v };
        (0.0..=1.0).contains(&a).then_some((a * 255.0).round() as u8)?
    } else {
        255
    };
    let rgb = if is_rgb {
        let mut out = 0u32;
        for &p in &parts[..3] {
            let (v, pct) = num(p)?;
            let v = if pct { v * 2.55 } else { v };
            (0.0..=255.0).contains(&v).then_some(())?;
            out = (out << 8) | v.round() as u32;
        }
        out
    } else {
        let (h, _) = num(parts[0])?;
        let (s, sp) = num(parts[1])?;
        let (l, lp) = num(parts[2])?;
        let (s, l) = (if sp { s / 100.0 } else { s }, if lp { l / 100.0 } else { l });
        ((0.0..=1.0).contains(&s) && (0.0..=1.0).contains(&l)).then_some(())?;
        let h = h.rem_euclid(360.0) / 60.0;
        let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
        let x = c * (1.0 - (h % 2.0 - 1.0).abs());
        let (r, g, b) = match h as u32 {
            0 => (c, x, 0.0),
            1 => (x, c, 0.0),
            2 => (0.0, c, x),
            3 => (0.0, x, c),
            4 => (x, 0.0, c),
            _ => (c, 0.0, x),
        };
        let m = l - c / 2.0;
        let to = |v: f32| ((v + m) * 255.0).round().clamp(0.0, 255.0) as u32;
        (to(r) << 16) | (to(g) << 8) | to(b)
    };
    Some((rgb, alpha))
}

/// How colours written in a pane are shown (Settings › Terminal, Color previews;
/// the "jot: colors in output" canvas).
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum ColorMarks {
    /// Its own colour behind it, in a rounded box; its text black or white.
    Background,
    /// That at a third, a line in the colour at its foot; its text as it was.
    Soft,
    /// A thick line under it in the colour.
    Underline,
    /// A square of it in the space before it (none where there is none).
    Square,
    /// The square; with no space before, a hex's # drawn as its colour; an
    /// rgb() or hsl() with none, the line.
    Mixed,
    Off,
}

impl From<&str> for ColorMarks {
    fn from(s: &str) -> Self {
        if s.eq_ignore_ascii_case("soft background") || s.eq_ignore_ascii_case("soft") {
            ColorMarks::Soft
        } else if s.eq_ignore_ascii_case("underline") {
            ColorMarks::Underline
        } else if s.eq_ignore_ascii_case("square") {
            ColorMarks::Square
        } else if s.eq_ignore_ascii_case("mixed") {
            ColorMarks::Mixed
        } else if s.eq_ignore_ascii_case("off") || s.eq_ignore_ascii_case("none") {
            ColorMarks::Off
        } else {
            ColorMarks::Background
        }
    }
}

/// Parse a `#hex` color starting at `i` (where `line[i] == '#'`).
#[inline(always)]
fn try_parse_hash_color(line: &[char], i: usize) -> Option<(usize, u32, u8)> {
    if !color_fresh(line, i) {
        return None;
    }
    let n = line.len();
    let mut e = i + 1;
    while e < n && unsafe { *line.get_unchecked(e) }.is_ascii_hexdigit() {
        e += 1;
    }
    let dlen = e - i - 1;
    if !matches!(dlen, 3 | 4 | 6 | 8) || !token_ends(line, e) {
        return None;
    }
    let hex = |c: char| -> u32 {
        let b = c as u8;
        if b <= b'9' {
            (b - b'0') as u32
        } else {
            ((b | 0x20) - b'a' + 10) as u32
        }
    };
    let (rgb, a) = match dlen {
        3 => {
            let (r, g, b) = (hex(line[i + 1]), hex(line[i + 2]), hex(line[i + 3]));
            (((r * 17) << 16) | ((g * 17) << 8) | (b * 17), 255u8)
        }
        4 => {
            let (r, g, b, a) = (hex(line[i + 1]), hex(line[i + 2]), hex(line[i + 3]), hex(line[i + 4]));
            (((r * 17) << 16) | ((g * 17) << 8) | (b * 17), (a * 17) as u8)
        }
        6 => {
            let rgb = (hex(line[i + 1]) << 20)
                | (hex(line[i + 2]) << 16)
                | (hex(line[i + 3]) << 12)
                | (hex(line[i + 4]) << 8)
                | (hex(line[i + 5]) << 4)
                | hex(line[i + 6]);
            (rgb, 255u8)
        }
        _ => {
            let rgb = (hex(line[i + 1]) << 20)
                | (hex(line[i + 2]) << 16)
                | (hex(line[i + 3]) << 12)
                | (hex(line[i + 4]) << 8)
                | (hex(line[i + 5]) << 4)
                | hex(line[i + 6]);
            let a = ((hex(line[i + 7]) << 4) | hex(line[i + 8])) as u8;
            (rgb, a)
        }
    };
    Some((e, rgb, a))
}

/// Parse an `rgb(...)` / `rgba(...)` / `hsl(...)` / `hsla(...)` color whose `'('` is at `paren`.
/// Returns `Some((start, end, rgb, alpha))` if valid and `start >= min_start`.
#[inline(always)]
fn try_parse_fn_color(line: &[char], paren: usize, min_start: usize) -> Option<(usize, usize, u32, u8)> {
    if paren < min_start + 3 {
        return None;
    }
    let prev = |k: usize| -> u8 {
        let c = unsafe { *line.get_unchecked(k) } as u32;
        if c < 128 { (c as u8) | 0x20 } else { 0 }
    };
    let p1 = prev(paren - 1);
    let start = match p1 {
        b'b' if prev(paren - 3) == b'r' && prev(paren - 2) == b'g' => paren - 3,
        b'l' if prev(paren - 3) == b'h' && prev(paren - 2) == b's' => paren - 3,
        b'a' if paren >= min_start + 4
            && ((prev(paren - 4) == b'r' && prev(paren - 3) == b'g' && prev(paren - 2) == b'b')
                || (prev(paren - 4) == b'h' && prev(paren - 3) == b's' && prev(paren - 2) == b'l')) =>
        {
            paren - 4
        }
        _ => return None,
    };
    let n = line.len();
    if !color_fresh(line, start) {
        return None;
    }
    let limit = n.min(start + 48);
    let close = (paren + 1..limit).find(|&j| unsafe { *line.get_unchecked(j) } == ')')?;
    let mut buf = [0u8; 64];
    let len = close + 1 - start;
    if len > buf.len() {
        return None;
    }
    for (k, &ch) in line[start..=close].iter().enumerate() {
        if !ch.is_ascii() {
            return None;
        }
        buf[k] = ch as u8;
    }
    let s = unsafe { std::str::from_utf8_unchecked(&buf[..len]) };
    let (rgb, a) = color_of(s)?;
    Some((start, close + 1, rgb, a))
}

/// Single-entry 2×-unrolled AVX2 scanner searching ONLY `'#' | '('` (~10× fewer
/// triggers than `'#' | 'r' | 'h'`, zero per-hit `vzeroupper` calls).
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn color_spans_avx2(line: &[char], out: &mut Vec<(usize, usize, u32, u8)>) {
    use std::arch::x86_64::*;
    let mut n = line.len();
    while n > 0 && *line.get_unchecked(n - 1) == ' ' {
        n -= 1;
    }
    if n < 4 {
        return;
    }
    let line = &line[..n];
    let ptr = line.as_ptr() as *const i32;
    let v_hash = _mm256_set1_epi32(b'#' as i32);
    let v_lp = _mm256_set1_epi32(b'(' as i32);
    let mut i = 0usize;
    let mut min_start = 0usize;
    while i + 16 <= n {
        let v0 = _mm256_loadu_si256(ptr.add(i) as *const __m256i);
        let v1 = _mm256_loadu_si256(ptr.add(i + 8) as *const __m256i);
        let h0 = _mm256_or_si256(_mm256_cmpeq_epi32(v0, v_hash), _mm256_cmpeq_epi32(v0, v_lp));
        let h1 = _mm256_or_si256(_mm256_cmpeq_epi32(v1, v_hash), _mm256_cmpeq_epi32(v1, v_lp));
        let any = _mm256_or_si256(h0, h1);
        if _mm256_testz_si256(any, any) != 0 {
            i += 16;
            continue;
        }
        let m0 = _mm256_movemask_ps(_mm256_castsi256_ps(h0)) as u32;
        let m1 = _mm256_movemask_ps(_mm256_castsi256_ps(h1)) as u32;
        let mut mask = m0 | (m1 << 8);
        let base = i;
        let mut next_i = base + 16;
        while mask != 0 {
            let bit = mask.trailing_zeros() as usize;
            let pos = base + bit;
            mask &= mask - 1;
            if pos < min_start {
                continue;
            }
            if *line.get_unchecked(pos) == '#' {
                if let Some((end, rgb, a)) = try_parse_hash_color(line, pos) {
                    out.push((pos, end, rgb, a));
                    min_start = end;
                    if end > next_i {
                        next_i = end;
                        break;
                    }
                }
            } else if let Some((start, end, rgb, a)) = try_parse_fn_color(line, pos, min_start) {
                out.push((start, end, rgb, a));
                min_start = end;
                if end > next_i {
                    next_i = end;
                    break;
                }
            }
        }
        i = next_i;
    }
    while i < n {
        let ch = *line.get_unchecked(i);
        if ch == '#' {
            if let Some((end, rgb, a)) = try_parse_hash_color(line, i) {
                out.push((i, end, rgb, a));
                min_start = end;
                i = end;
                continue;
            }
        } else if ch == '(' {
            if let Some((start, end, rgb, a)) = try_parse_fn_color(line, i, min_start) {
                out.push((start, end, rgb, a));
                min_start = end;
                i = end;
                continue;
            }
        }
        i += 1;
    }
}

/// The colours written in a row: where each starts and ends (end not
/// included), its colour and its alpha.
/// Fast direct scan for `#hex`, `rgb(...)`, `rgba(...)`, `hsl(...)`, `hsla(...)`
/// without running all other token matchers or allocating Strings per char.
pub fn color_spans(line: &[char]) -> Vec<(usize, usize, u32, u8)> {
    let mut out = Vec::new();
    let n = line.len();
    #[cfg(target_arch = "x86_64")]
    if n >= 16 && has_avx2() {
        unsafe { color_spans_avx2(line, &mut out) };
        return out;
    }
    let mut i = 0usize;
    let mut min_start = 0usize;
    while i < n {
        let ch = line[i];
        if ch == '#' {
            if let Some((end, rgb, a)) = try_parse_hash_color(line, i) {
                out.push((i, end, rgb, a));
                min_start = end;
                i = end;
                continue;
            }
        } else if ch == '(' {
            if let Some((start, end, rgb, a)) = try_parse_fn_color(line, i, min_start) {
                out.push((start, end, rgb, a));
                min_start = end;
                i = end;
                continue;
            }
        }
        i += 1;
    }
    out
}

/// A colour as hex, rgb() and hsl(), as its card offers it to copy (its
/// alpha in each when it has one).
pub fn color_forms(rgb: u32, alpha: u8) -> [String; 3] {
    let (r, g, b) = ((rgb >> 16) & 255, (rgb >> 8) & 255, rgb & 255);
    let (rf, gf, bf) = (r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0);
    let (max, min) = (rf.max(gf).max(bf), rf.min(gf).min(bf));
    let l = (max + min) / 2.0;
    let d = max - min;
    let s = if d == 0.0 { 0.0 } else { d / (1.0 - (2.0 * l - 1.0).abs()) };
    let h = if d == 0.0 {
        0.0
    } else if max == rf {
        60.0 * (((gf - bf) / d).rem_euclid(6.0))
    } else if max == gf {
        60.0 * ((bf - rf) / d + 2.0)
    } else {
        60.0 * ((rf - gf) / d + 4.0)
    };
    let a = alpha as f32 / 255.0;
    if alpha == 255 {
        [format!("#{rgb:06X}"), format!("rgb({r}, {g}, {b})"), format!("hsl({} {}% {}%)", h.round() as u32 % 360, (s * 100.0).round(), (l * 100.0).round())]
    } else {
        [format!("#{rgb:06X}{alpha:02X}"), format!("rgba({r}, {g}, {b}, {a:.2})"), format!("hsl({} {}% {}% / {a:.2})", h.round() as u32 % 360, (s * 100.0).round(), (l * 100.0).round())]
    }
}

#[inline]
fn scan_run(line: &[char], mut j: usize, ok: impl Fn(char) -> bool) -> usize {
    let n = line.len();
    while j < n && ok(line[j]) {
        j += 1;
    }
    j
}

#[inline]
fn eq_chars_ascii_ci(slice: &[char], s: &str) -> bool {
    slice.len() == s.len() && slice.iter().zip(s.bytes()).all(|(&c, b)| c.is_ascii() && (c as u8).eq_ignore_ascii_case(&b))
}

#[inline]
fn eq_chars_exact(slice: &[char], s: &str) -> bool {
    slice.len() == s.len() && slice.iter().zip(s.bytes()).all(|(&c, b)| c as u32 == b as u32)
}

/// The token that begins at `i`, if one does: where it ends, and what.
fn token_at(line: &[char], i: usize, has_at: bool) -> Option<(usize, Token)> {
    let n = line.len();
    let c0 = *line.get(i)?;
    let at = |j: usize| line.get(j).copied();
    let ends = |j: usize| token_ends(line, j);
    // #RGB, #RGBA, #RRGGBB, #RRGGBBAA.
    if c0 == '#' {
        let e = scan_run(line, i + 1, |c| c.is_ascii_hexdigit());
        return ([3, 4, 6, 8].contains(&(e - i - 1)) && ends(e)).then_some((e, Token::Color));
    }
    // rgb(), rgba(), hsl(), hsla(): to their ")", a colour in between.
    if matches!(c0, 'r' | 'R' | 'h' | 'H') {
        let prefix_len = if starts_ascii_ci(&line[i..], b"rgb(") || starts_ascii_ci(&line[i..], b"hsl(") {
            3
        } else if starts_ascii_ci(&line[i..], b"rgba(") || starts_ascii_ci(&line[i..], b"hsla(") {
            4
        } else {
            0
        };
        if prefix_len > 0 {
            let close = (i + prefix_len..n.min(i + 48)).find(|&j| line[j] == ')')?;
            let mut buf = [0u8; 49];
            let len = close + 1 - i;
            if len <= buf.len() && line[i..=close].iter().all(|c| c.is_ascii()) {
                for (k, &ch) in line[i..=close].iter().enumerate() {
                    buf[k] = ch as u8;
                }
                let text = unsafe { std::str::from_utf8_unchecked(&buf[..len]) };
                return color_of(text).is_some().then_some((close + 1, Token::Color));
            }
            let text: String = line[i..=close].iter().collect();
            return color_of(&text).is_some().then_some((close + 1, Token::Color));
        }
    }
    // A UUID: 8-4-4-4-12 (only possible when starting with hex digit and 36 chars remain).
    if c0.is_ascii_hexdigit() && i + 36 <= n && line[i + 8] == '-' && line[i + 13] == '-' && line[i + 18] == '-' && line[i + 23] == '-' {
        let mut j = i;
        let mut ok = true;
        for (idx, want) in [8usize, 4, 4, 4, 12].iter().enumerate() {
            let e = scan_run(line, j, |c| c.is_ascii_hexdigit());
            if e - j != *want {
                ok = false;
                break;
            }
            j = e;
            if idx < 4 {
                if at(j) != Some('-') {
                    ok = false;
                    break;
                }
                j += 1;
            }
        }
        if ok && ends(j) {
            return Some((j, Token::Uuid));
        }
    }
    // An email address (only check when the line contains '@' and starts with an email-local char).
    if has_at && (c0.is_ascii_alphanumeric() || matches!(c0, '.' | '_' | '%' | '+' | '-')) {
        let local = scan_run(line, i, |c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '%' | '+' | '-'));
        if local > i && at(local) == Some('@') {
            let host_end = scan_run(line, local + 1, |c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-'));
            let host = (local + 1..host_end).rev().find(|&k| line[k].is_ascii_alphanumeric()).map_or(local + 1, |k| k + 1);
            let hslice = &line[local + 1..host];
            if let Some(dot) = hslice.iter().rposition(|&c| c == '.') {
                let tld = &hslice[dot + 1..];
                if tld.len() >= 2 && tld.iter().all(|c| c.is_ascii_alphabetic()) {
                    return Some((host, Token::Email));
                }
            }
        }
    }
    // Date / Time / Number / Version / Size / Duration: only start with a digit or v/V+digit.
    let is_digit0 = c0.is_ascii_digit();
    if is_digit0 {
        let two = |j: usize| at(j).is_some_and(|c| c.is_ascii_digit()) && at(j + 1).is_some_and(|c| c.is_ascii_digit());
        let time_at = |j: usize| -> Option<usize> {
            (two(j) && at(j + 2) == Some(':') && two(j + 3)).then_some(())?;
            let mut e = j + 5;
            if at(e) == Some(':') && two(e + 1) {
                e += 3;
                if at(e) == Some('.') && at(e + 1).is_some_and(|c| c.is_ascii_digit()) {
                    e = scan_run(line, e + 1, |c| c.is_ascii_digit());
                }
            }
            if at(e) == Some('Z') {
                e += 1;
            } else if matches!(at(e), Some('+' | '-')) && two(e + 1) && at(e + 3) == Some(':') && two(e + 4) {
                e += 6;
            }
            Some(e)
        };
        if i + 10 <= n && line[i + 4] == '-' && line[i + 7] == '-' && scan_run(line, i, |c| c.is_ascii_digit()) == i + 4 && two(i + 5) && two(i + 8) {
            let mut e = i + 10;
            if matches!(at(e), Some('T' | ' ')) {
                if let Some(t) = time_at(e + 1) {
                    e = t;
                }
            }
            if ends(e) {
                return Some((e, Token::Time));
            }
        }
        if at(i + 2) == Some(':') {
            if let Some(e) = time_at(i).filter(|&e| e >= i + 8 && ends(e)) {
                return Some((e, Token::Time));
            }
        }
    }
    let v = usize::from(matches!(c0, 'v' | 'V') && at(i + 1).is_some_and(|c| c.is_ascii_digit()));
    if is_digit0 || v == 1 {
        let digits = scan_run(line, i + v, |c| c.is_ascii_digit());
        if digits > i + v {
            // A version: three parts or more, a pre-release after them.
            let mut e = digits;
            let mut parts = 1;
            while at(e) == Some('.') && at(e + 1).is_some_and(|c| c.is_ascii_digit()) {
                e = scan_run(line, e + 1, |c| c.is_ascii_digit());
                parts += 1;
            }
            if (3..=4).contains(&parts) {
                if at(e) == Some('-') && at(e + 1).is_some_and(|c| c.is_ascii_alphanumeric()) {
                    e = scan_run(line, e + 1, |c| c.is_ascii_alphanumeric() || c == '.');
                }
                if ends(e) {
                    return Some((e, Token::Version));
                }
            }
            if v == 0 && parts <= 2 {
                // A size: the number (one decimal part at most), a space or
                // none, its unit.
                let mut e = digits;
                if parts == 2 {
                    e = scan_run(line, digits + 1, |c| c.is_ascii_digit());
                }
                let after = if at(e) == Some(' ') { e + 1 } else { e };
                let word_end = scan_run(line, after, |c| c.is_ascii_alphabetic());
                let wslice = &line[after..word_end];
                if !wslice.is_empty() && wslice.len() <= 5 {
                    const LONG: [&str; 13] = ["B", "KB", "MB", "GB", "TB", "PB", "KiB", "MiB", "GiB", "TiB", "PiB", "kB", "bytes"];
                    let short = after == e && wslice.len() == 1 && matches!(wslice[0], 'K' | 'M' | 'G' | 'T' | 'P') && (parts == 2 || digits - i >= 2);
                    let unit = (LONG.iter().any(|&u| eq_chars_ascii_ci(wslice, u)) && !eq_chars_exact(wslice, "b")) || short;
                    if unit && ends(word_end) {
                        return Some((word_end, Token::Size));
                    }
                }
                // A duration: a number and its unit, or several (2m30s, 1h30m),
                // the units small letters (12M is a size).
                let mut e = i;
                let mut found = false;
                loop {
                    let d = scan_run(line, e, |c| c.is_ascii_digit());
                    if d == e {
                        break;
                    }
                    let mut m = d;
                    if at(m) == Some('.') && at(m + 1).is_some_and(|c| c.is_ascii_digit()) {
                        m = scan_run(line, m + 1, |c| c.is_ascii_digit());
                    }
                    let ulen = match at(m) {
                        Some('m') if at(m + 1) == Some('i') && at(m + 2) == Some('n') => 3,
                        Some('m') if at(m + 1) == Some('s') => 2,
                        Some('µ' | 'u' | 'n') if at(m + 1) == Some('s') => 2,
                        Some('h' | 'm' | 's' | 'd') => 1,
                        _ => break,
                    };
                    e = m + ulen;
                    found = true;
                }
                if found && ends(e) {
                    return Some((e, Token::Duration));
                }
            }
        }
    }
    // A commit's hash (lowercase hex 7..=40 chars with both digit and a-f).
    if c0.is_ascii_digit() || ('a'..='f').contains(&c0) {
        let e = scan_run(line, i, |c| c.is_ascii_digit() || ('a'..='f').contains(&c));
        let len = e - i;
        if (7..=40).contains(&len) && ends(e) && line[i..e].iter().any(|c| c.is_ascii_digit()) && line[i..e].iter().any(|c| c.is_ascii_alphabetic()) {
            return Some((e, Token::Hash));
        }
    }
    None
}

#[derive(Clone)]
pub struct Link {
    pub pane: PaneId,
    pub spans: Vec<Span>,
    pub target: Target,
    /// The machine its text is on (away.rs): 0 here, one of jot's, or
    /// ELSEWHERE; and that machine's name, empty here.
    pub machine: usize,
    pub on: String,
    /// The folder a path was found from, on that machine, when known.
    pub cwd: Option<PathBuf>,
}

impl Link {
    /// A link on this computer.
    pub fn here(pane: PaneId, spans: Vec<Span>, target: Target) -> Link {
        Link { pane, spans, target, machine: 0, on: String::new(), cwd: None }
    }
}

/// The URLs in a line of text: where each starts and ends (end not
/// included), by character. Zero-allocation `&[char]` scan anchored on `':'`
/// (far rarer than `'h'`/`'f'`), with trailing-space trim.
pub fn urls(line: &[char]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut n = line.len();
    while n > 0 && line[n - 1] == ' ' {
        n -= 1;
    }
    if n < 9 {
        return out;
    }
    let line = &line[..n];
    let mut min_start = 0usize;
    let mut c = 3usize;
    while c + 3 < n {
        if line[c] == ':' && line[c + 1] == '/' && line[c + 2] == '/' {
            let start = match line[c - 1] {
                's' if c >= min_start + 5 && line[c - 5..c] == ['h', 't', 't', 'p', 's'] => Some(c - 5),
                'p' if c >= min_start + 4 && line[c - 4..c] == ['h', 't', 't', 'p'] => Some(c - 4),
                'p' if c >= min_start + 3 && line[c - 3..c] == ['f', 't', 'p'] => Some(c - 3),
                'e' if c >= min_start + 4 && line[c - 4..c] == ['f', 'i', 'l', 'e'] => Some(c - 4),
                _ => None,
            };
            if let Some(start) = start {
                let mut end = c + 3;
                while end < n && !line[end].is_whitespace() && !matches!(line[end], '<' | '>' | '"' | '\'' | '`' | '|') {
                    end += 1;
                }
                // A sentence's full stop or a closing bracket is not the link's,
                // unless the link opened that bracket.
                while end > start {
                    let ch = line[end - 1];
                    let opened = |o: char, cl: char| ch == cl && line[start..end].iter().filter(|&&x| x == o).count() >= line[start..end].iter().filter(|&&x| x == cl).count();
                    if matches!(ch, '.' | ',' | ';' | ':' | '!' | '?') || (matches!(ch, ')' | ']' | '}') && !(opened('(', ')') || opened('[', ']') || opened('{', '}'))) {
                        end -= 1;
                    } else {
                        break;
                    }
                }
                if end - start > 8 {
                    out.push((start, end));
                }
                min_start = end.max(start + 1);
                c = min_start + 3;
                continue;
            }
        }
        c += 1;
    }
    out
}

const HOST_NON_FRESH_LUT: [bool; 128] = {
    let mut t = [false; 128];
    let mut i = 0usize;
    while i < 128 {
        let b = i as u8;
        t[i] = b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'/' | b':' | b'@' | b'[');
        i += 1;
    }
    t
};

#[inline(always)]
fn is_host_non_fresh(c: char) -> bool {
    let u = c as u32;
    if u < 128 {
        HOST_NON_FRESH_LUT[u as usize]
    } else {
        c.is_alphanumeric()
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn hosts_avx2(line: &[char]) -> Vec<(usize, usize, String)> {
    use std::arch::x86_64::*;
    let mut taken: Option<Vec<(usize, usize)>> = None;
    let mut out = Vec::new();
    let mut n = line.len();
    while n > 0 && *line.get_unchecked(n - 1) == ' ' {
        n -= 1;
    }
    if n < 7 {
        return out;
    }
    let line = &line[..n];
    let ptr = line.as_ptr() as *const i32;
    let v_l = _mm256_set1_epi32(b'l' as i32);
    let v_lb = _mm256_set1_epi32(b'[' as i32);
    let v_lo = _mm256_set1_epi32((b'0' - 1) as i32);
    let v_hi = _mm256_set1_epi32((b'9' + 1) as i32);
    let mut i = 0usize;
    let mut min_i = 0usize;
    while i + 8 <= n {
        let v = _mm256_loadu_si256(ptr.add(i) as *const __m256i);
        let is_dig = _mm256_and_si256(_mm256_cmpgt_epi32(v, v_lo), _mm256_cmpgt_epi32(v_hi, v));
        let hit = _mm256_or_si256(_mm256_or_si256(_mm256_cmpeq_epi32(v, v_l), _mm256_cmpeq_epi32(v, v_lb)), is_dig);
        if _mm256_testz_si256(hit, hit) == 0 {
            let mut m = _mm256_movemask_ps(_mm256_castsi256_ps(hit)) as u32;
            while m != 0 {
                let at = i + m.trailing_zeros() as usize;
                m &= m - 1;
                if at < min_i {
                    continue;
                }
                if at == 0 || !is_host_non_fresh(*line.get_unchecked(at - 1)) {
                    if let Some(end) = host_at(line, at) {
                        let urls_taken = taken.get_or_insert_with(|| urls(line));
                        if !urls_taken.iter().any(|(s, e)| at >= *s && at < *e) {
                            let mut url = String::with_capacity(7 + (end - at));
                            url.push_str("http://");
                            url.extend(&line[at..end]);
                            out.push((at, end, url));
                            min_i = end;
                        }
                    }
                }
            }
        }
        i = (i + 8).max(min_i);
    }
    while i < n {
        if i >= min_i && matches!(*line.get_unchecked(i), 'l' | '[' | '0'..='9') && (i == 0 || !is_host_non_fresh(*line.get_unchecked(i - 1))) {
            if let Some(end) = host_at(line, i) {
                let urls_taken = taken.get_or_insert_with(|| urls(line));
                if !urls_taken.iter().any(|(s, e)| i >= *s && i < *e) {
                    let mut url = String::with_capacity(7 + (end - i));
                    url.push_str("http://");
                    url.extend(&line[i..end]);
                    out.push((i, end, url));
                    i = end;
                    continue;
                }
            }
        }
        i += 1;
    }
    out
}

/// Addresses with no scheme a server prints ("listening on
/// 192.168.1.20:8080"): an IPv4 address (with a port or not), localhost or
/// an IPv6 one in brackets with a port, and a path after either: where
/// each starts and ends, and the URL it opens (http://). Not one inside a
/// URL `urls` found, nor a version (v1.2.3.4, 10.0.19041.1).
pub fn hosts(line: &[char]) -> Vec<(usize, usize, String)> {
    #[cfg(target_arch = "x86_64")]
    if line.len() >= 16 && has_avx2() {
        return unsafe { hosts_avx2(line) };
    }
    let mut taken: Option<Vec<(usize, usize)>> = None;
    let mut out = Vec::new();
    let n = line.len();
    let mut i = 0;
    while i < n {
        let c = line[i];
        if !matches!(c, 'l' | '[' | '0'..='9') {
            i += 1;
            continue;
        }
        // Begins a word: nothing of a name, a number or a path before it.
        if i == 0 || !is_host_non_fresh(line[i - 1]) {
            if let Some(end) = host_at(line, i) {
                let urls_taken = taken.get_or_insert_with(|| urls(line));
                if !urls_taken.iter().any(|(s, e)| i >= *s && i < *e) {
                    let text: String = line[i..end].iter().collect();
                    out.push((i, end, format!("http://{text}")));
                    i = end;
                    continue;
                }
            }
        }
        i += 1;
    }
    out
}

/// Where an address that begins at `i` ends, if one does (see hosts).
fn host_at(line: &[char], i: usize) -> Option<usize> {
    let c0 = line[i];
    if !matches!(c0, 'l' | '[' | '0'..='9') {
        return None;
    }
    let digits = |mut j: usize| {
        let from = j;
        while j < line.len() && line[j].is_ascii_digit() {
            j += 1;
        }
        (j > from).then_some(j)
    };
    const LOCALHOST: [char; 9] = ['l', 'o', 'c', 'a', 'l', 'h', 'o', 's', 't'];
    // The host, and whether a port must follow (no address is a bare word).
    let (mut end, needs_port) = if c0 == 'l' && line[i..].starts_with(&LOCALHOST) {
        (i + LOCALHOST.len(), true)
    } else if c0 == '[' {
        let close = (i + 1..line.len()).take_while(|&j| line[j].is_ascii_hexdigit() || line[j] == ':' || line[j] == ']').find(|&j| line[j] == ']')?;
        (close > i + 2 && line[i + 1..close].contains(&':')).then_some((close + 1, true))?
    } else if c0.is_ascii_digit() {
        let mut j = i;
        for part in 0..4 {
            if part > 0 {
                (line.get(j) == Some(&'.')).then_some(())?;
                j += 1;
            }
            let e = digits(j)?;
            if e - j > 3 {
                return None;
            }
            let mut val = 0u32;
            for &ch in &line[j..e] {
                val = val * 10 + (ch as u32 - '0' as u32);
            }
            if val > 255 {
                return None;
            }
            j = e;
        }
        (j, false)
    } else {
        return None;
    };
    // Not a fifth part, nor a name going on (10.0.19041.1, 1.2.3.4a).
    if line.get(end).is_some_and(|c| c.is_alphanumeric() || *c == '_') || (line.get(end) == Some(&'.') && line.get(end + 1).is_some_and(|c| c.is_ascii_digit())) {
        return None;
    }
    if line.get(end) == Some(&':') {
        match digits(end + 1) {
            Some(e) if e - end - 1 <= 5 && !line.get(e).is_some_and(|c| c.is_alphanumeric() || *c == '.' && line.get(e + 1).is_some_and(|c| c.is_ascii_digit())) => end = e,
            _ if needs_port => return None,
            _ => {}
        }
    } else if needs_port {
        return None;
    }
    // A path after it, as a URL's goes (its last full stop or unopened
    // bracket not its own).
    if line.get(end) == Some(&'/') {
        let start = end;
        while end < line.len() && !line[end].is_whitespace() && !"<>\"'`|".contains(line[end]) {
            end += 1;
        }
        while end > start + 1 && ".,;:!?)]}".contains(line[end - 1]) {
            end -= 1;
        }
    }
    Some(end)
}

/// The folder a listing command (`ls media`, `eza -l src`, `ll ~/x`)
/// lists, when it names one: the names it prints are in it.
pub fn listing_dir(command: &str, cwd: &std::path::Path) -> Option<std::path::PathBuf> {
    listing_dir_on(command, cwd, &Disk::here())
}

/// A command's words as its shell reads them, up to where another command
/// begins (|, ;, &&, ||, &): quotes and a backslash keep spaces in one
/// word (`ls -l "Trip 2026" | cut -c30-` is ls, -l, Trip 2026).
fn shell_words(command: &str) -> Vec<String> {
    let (mut out, mut word, mut any) = (Vec::new(), String::new(), false);
    let mut quote: Option<char> = None;
    let mut chars = command.chars().peekable();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some('"'), '\\') if chars.peek().is_some_and(|n| matches!(n, '"' | '\\' | '$' | '`')) => word.extend(chars.next()),
            (Some(_), c) => word.push(c),
            (None, '\'' | '"') => {
                quote = Some(c);
                any = true;
            }
            (None, '\\') => word.extend(chars.next()),
            (None, '|' | ';' | '&') => break,
            (None, c) if c.is_whitespace() => {
                if any || !word.is_empty() {
                    out.push(std::mem::take(&mut word));
                }
                any = false;
            }
            (None, c) => word.push(c),
        }
    }
    if any || !word.is_empty() {
        out.push(word);
    }
    out
}

/// The same, on a disk that may be another machine's.
pub fn listing_dir_on(command: &str, cwd: &std::path::Path, disk: &Disk) -> Option<std::path::PathBuf> {
    let words = shell_words(command);
    let mut words = words.iter();
    let program = words.next()?.rsplit('/').next()?;
    if !["ls", "ll", "la", "l", "lsd", "exa", "eza", "dir", "tree"].contains(&program) {
        return None;
    }
    let dir = words.filter(|w| !w.starts_with('-')).last()?;
    let dir = dir.as_str();
    let path = match dir.strip_prefix("~/") {
        Some(rest) => disk.home.join(rest),
        None if dir == "~" => disk.home.clone(),
        None => cwd.join(dir),
    };
    ((disk.meta)(&path) == crate::fsprobe::Meta::Dir).then_some(path)
}

/// The line of text a cell (`x`, `y`) is in, its rows joined: those of a
/// line the terminal wrapped, and those a program wrapped itself (agy's
/// sign-in URL, broken a column or two short of the edge). A row goes on
/// in the next when its text reaches within two columns of the edge and
/// the next one's begins where its own does, or at the left edge. The
/// text, where the cell is in it, and each character's (row, column).
fn joined_line(rows: &[Vec<char>], cols: usize, y: usize, x: usize) -> Option<(Vec<char>, usize, Vec<(usize, usize)>)> {
    let row = |y: usize| rows.get(y).map(|r| &r[..r.len().min(cols)]).unwrap_or(&[]);
    let blank = |c: &char| c.is_whitespace() || *c == '\0';
    let first = |y: usize| row(y).iter().position(|c| !blank(c));
    let end = |y: usize| row(y).iter().rposition(|c| !blank(c)).map(|i| i + 1).unwrap_or(0);
    // A program wraps its text at a width of its own, an indent in and some
    // columns short of the edge (agy's sign-in URL): the width the rows of
    // a run at one indent (no blank row between) reach at most.
    let width_of_run = |y: usize| {
        let Some(indent) = first(y) else { return 0 };
        let same = |r: usize| first(r) == Some(indent);
        let (mut a, mut b) = (y, y);
        while a > 0 && same(a - 1) {
            a -= 1;
        }
        while b + 1 < rows.len() && same(b + 1) {
            b += 1;
        }
        (a..=b).map(end).max().unwrap_or(0)
    };
    let goes_on = |y: usize| {
        let (Some(from), Some(next)) = (first(y), first(y + 1)) else { return false };
        if next != from && next != 0 {
            return false;
        }
        // Wrapped by the terminal, at its edge.
        if end(y) + 2 >= cols {
            return true;
        }
        // Wrapped by the program: the row as wide as its run is, the run wide,
        // and the next row not a link of its own (a list of URLs stays apart).
        let next_text: String = row(y + 1)[next..].iter().take(8).collect();
        let wide = width_of_run(y);
        let new_link = ["http:", "https:", "file:", "ftp:"].iter().any(|s| next_text.starts_with(s));
        end(y) >= wide && wide * 10 >= cols * 6 && !new_link
    };
    let mut top = y;
    while top > 0 && goes_on(top - 1) {
        top -= 1;
    }
    let mut bottom = y;
    while bottom + 1 < rows.len() && goes_on(bottom) {
        bottom += 1;
    }
    let (mut text, mut cells, mut at) = (Vec::new(), Vec::new(), None);
    for r in top..=bottom {
        // A row the line goes on from: its text up to where it ends (the
        // columns after are not the line's); the next from where it begins.
        let from = if r == top { 0 } else { first(r).unwrap_or(0) };
        let to = if r == bottom { row(r).len().max(x + 1) } else { end(r) };
        for c in from..to {
            if r == y && c == x {
                at = Some(text.len());
            }
            text.push(row(r).get(c).copied().filter(|c| *c != '\0').unwrap_or(' '));
            cells.push((r, c));
        }
    }
    Some((text, at?, cells))
}

/// Row `y` alone, not joined to the rows around it: its text, where cell
/// `x` is in it, and each character's (row, column). None when the
/// terminal wrapped it at its edge (then it is one line with the next).
fn alone_row(rows: &[Vec<char>], cols: usize, y: usize, x: usize) -> Option<(Vec<char>, usize, Vec<(usize, usize)>)> {
    let row = rows.get(y)?;
    let row = &row[..row.len().min(cols)];
    if x >= row.len() {
        return None;
    }
    let text: Vec<char> = row.iter().map(|c| if *c == '\0' { ' ' } else { *c }).collect();
    let end = text.iter().rposition(|c| !c.is_whitespace()).map_or(0, |i| i + 1);
    if end + 2 >= cols {
        return None;
    }
    Some((text, x, (0..row.len()).map(|c| (y, c)).collect()))
}

impl App {
    /// The link under a cell of a pane, if there is one.
    /// (`y`: its row, as Span has it.)
    pub(super) fn link_at(&self, id: PaneId, x: u16, y: i32) -> Option<Link> {
        let p = self.panes.get(&id)?;
        let row = p.term.scrollbar().1.checked_add_signed(y as i64)?;
        // A link the program put on its text (OSC 8: "Click here", the URL
        // hidden): all the cells of the row that have it.
        if let Some(uri) = p.term.hyperlink((x, row)) {
            let same = |c: u16| p.term.hyperlink((c, row)).as_deref() == Some(uri.as_str());
            let (mut x0, mut x1) = (x, x);
            while x0 > 0 && same(x0 - 1) {
                x0 -= 1;
            }
            while x1 + 1 < p.cols && same(x1 + 1) {
                x1 += 1;
            }
            let place = self.place_at(id, Some(row));
            return Some(Link { pane: id, spans: vec![Span { y, x0, x1 }], target: Target::Url(uri), machine: place.machine, on: place.on, cwd: None });
        }
        // With the rows over its top: a line may go on from one to the other.
        let over = p.above.len() as i32;
        let rows: std::borrow::Cow<[Vec<char>]> = if over == 0 { (&p.lines).into() } else { p.above.iter().chain(&p.lines).cloned().collect::<Vec<_>>().into() };
        let yy = usize::try_from(y + over).ok()?;
        let (joined, at, cells) = joined_line(&rows, p.cols as usize, yy, x as usize)?;
        // The machine this row is on, and its folder there (away.rs).
        let place = self.place_at(id, Some(row));
        // The line as joined, then, when it was joined to rows after it, the
        // row alone: a path at the end of a wide row is not one with the next
        // row's words run onto it (…/notes.txt, then "and/or").
        let mut tries = vec![(joined, at, cells)];
        if let Some(alone) = alone_row(&rows, p.cols as usize, yy, x as usize).filter(|a| a.2.len() < tries[0].2.len()) {
            tries.push(alone);
        }
        let mut found = None;
        for (i, (text, at, _)) in tries.iter().enumerate() {
            let url = urls(text).into_iter().find(|(s, e)| *at >= *s && *at < *e).map(|(s, e)| (s, e, Target::Url(text[s..e].iter().collect::<String>())));
            // Else an address a server printed, with no scheme (opened over http).
            let url = url.or_else(|| hosts(text).into_iter().find(|(s, e, _)| *at >= *s && *at < *e).map(|(s, e, u)| (s, e, Target::Url(u))));
            if let Some(f) = url.or_else(|| self.path_in(p, &place, row, text, *at)) {
                found = Some((i, f));
                break;
            }
        }
        // Else a thing to copy: a size, a hash, a UUID...
        let (which, (start, end, target)) = match found {
            Some(f) => f,
            None => {
                let (text, at, _) = &tries[0];
                (0, tokens(text).into_iter().find(|(s, e, _)| *at >= *s && *at < *e).map(|(s, e, kind)| (s, e, Target::Text(text[s..e].iter().collect(), kind)))?)
            }
        };
        let cells = &tries[which].2;
        // Its cells, row by row: an underline a row.
        let mut spans: Vec<Span> = Vec::new();
        for &(ry, rx) in &cells[start..end] {
            match spans.last_mut() {
                Some(s) if s.y == ry as i32 - over && s.x1 as usize + 1 == rx => s.x1 = rx as u16,
                _ => spans.push(Span { y: ry as i32 - over, x0: rx as u16, x1: rx as u16 }),
            }
        }
        Some(Link { pane: id, spans, target, machine: place.machine, on: place.on, cwd: place.cwd })
    }

    /// The command whose output row `row` is in: as the shell's marks say,
    /// else as the screen says, for a shell that does not mark its prompts
    /// (another machine's, over ssh): the nearest line above with a prompt's
    /// end (`$ `, `% `, `# `, `❯ `, `> `) and a command after it. Only a
    /// listing's is any use (listing_dir), so the search stops at the first
    /// command found, whatever it is.
    fn listing_of(p: &Pane, row: u64) -> Option<String> {
        if let Some(b) = p.shell.blocks.iter().rev().find(|b| b.row < row && row <= b.end) {
            return Some(b.command.clone());
        }
        let mut chars = Vec::new();
        for r in (row.saturating_sub(200)..row).rev() {
            p.term.screen_row_chars(r, p.cols, &mut chars);
            let line: String = chars.iter().map(|c| if *c == '\0' { ' ' } else { *c }).collect();
            let after = ["$ ", "% ", "# ", "❯ ", "> "].iter().filter_map(|m| line.find(m).map(|i| i + m.len())).min();
            if let Some(cmd) = after.map(|i| line[i..].trim()).filter(|c| !c.is_empty()) {
                return Some(cmd.to_string());
            }
        }
        None
    }

    /// The path at character `at` of `text`, on the machine `place` is:
    /// this computer's disk here; asked of that machine elsewhere; taken as
    /// written where it cannot be asked.
    fn path_in(&self, p: &Pane, place: &away::Place, row: u64, text: &[char], at: usize) -> Option<(usize, usize, Target)> {
        let block = p.shell.blocks.iter().rev().find(|b| b.row < row && row <= b.end);
        // (On another machine, its shell unmarked: the command read off the
        // screen, above.)
        let listing = if place.far.is_some() { Self::listing_of(p, row) } else { None };
        match &place.far {
            None => {
                let cwd = place.cwd.as_ref()?;
                // A name in what `ls media` printed is in media: looked for
                // there first, then in the pane's folder.
                let listed = block.and_then(|b| listing_dir(&b.command, cwd));
                listed.and_then(|dir| path_at(text, at, &dir)).or_else(|| path_at(text, at, cwd))
            }
            // Not to be asked (mosh, ssh within ssh), or not answering: a word
            // with a slash in it is taken for a path there, as written, to be
            // copied; nothing is opened or shown of it.
            Some(far) if far.blind() => remote_path_at(text, at, place.cwd.as_deref().unwrap_or(std::path::Path::new(""))),
            Some(far) => {
                let disk = Disk { home: PathBuf::from("~"), meta: &|path| far.meta(path) };
                let cwd = place.cwd.clone().unwrap_or_default();
                let listed = listing.as_deref().filter(|_| place.cwd.is_some()).and_then(|c| listing_dir_on(c, &cwd, &disk));
                listed.and_then(|dir| path_on(text, at, &dir, &disk)).or_else(|| path_on(text, at, &cwd, &disk))
            }
        }
    }

    /// What is selected in pane `id`, when it names a file or a folder on the
    /// machine row `row` is on ("jot: remote panes", board 13): taken whole,
    /// as written (spaces and all), from the folder a listing it is in
    /// lists, else the pane's folder there. None when it names nothing there,
    /// or nothing is known yet (asked; fsprobe's answer redraws).
    pub(super) fn selection_link(&self, id: PaneId, row: u64) -> Option<Link> {
        let p = self.panes.get(&id)?;
        let raw = p.term.selection_text()?;
        let text = raw.trim().trim_matches(|c| c == '"' || c == '\'').trim_end_matches([':', ',', ';']);
        if text.is_empty() || text.contains('\n') || text.len() > 4096 {
            return None;
        }
        let place = self.place_at(id, Some(row));
        let listing = Self::listing_of(p, row);
        let far = place.far.clone();
        if far.as_ref().is_some_and(|f| f.blind()) {
            return None;
        }
        let meta = |path: &std::path::Path| match &far {
            Some(f) => f.meta(path),
            None => crate::fsprobe::meta(path),
        };
        let disk = Disk { home: if far.is_some() { PathBuf::from("~") } else { crate::pty::home() }, meta: &meta };
        let cwd = place.cwd.clone();
        let candidates: Vec<PathBuf> = if text == "~" {
            vec![disk.home.clone()]
        } else if let Some(rest) = text.strip_prefix("~/") {
            vec![disk.home.join(rest)]
        } else if text.starts_with('/') {
            vec![PathBuf::from(text)]
        } else {
            let listed = cwd.as_ref().and_then(|c| listing.as_deref().and_then(|l| listing_dir_on(l, c, &disk)));
            listed.into_iter().chain(cwd.clone()).map(|d| d.join(text)).collect()
        };
        let target = candidates.into_iter().find_map(|path| match (disk.meta)(&path) {
            crate::fsprobe::Meta::Dir => Some(Target::Folder(path)),
            crate::fsprobe::Meta::File => Some(Target::File(path, None)),
            _ => None,
        })?;
        Some(Link { pane: id, spans: Vec::new(), target, machine: place.machine, on: place.on, cwd })
    }

    /// The link or path at a point of the window, if any.
    pub(super) fn link_at_point(&self, (x, y): (i32, i32)) -> Option<Link> {
        // On its text only: pane_at takes the header (and the edges) to the
        // nearest cell, and the pencil there lit the first row's path.
        let (id, (cx, row)) = self.text_at((x, y))?;
        let p = self.panes.get(&id)?;
        // (Over its top, rows from the scrollback: see App::place.)
        let text = Rect { y: p.content.y.min(p.view.y), h: p.content.h + (p.content.y - p.view.y).max(0), ..p.content };
        let at = (row as i64 - p.term.scrollbar().1 as i64) as i32;
        if text.contains(x, y) { self.link_at(id, cx, at) } else { None }
    }

    /// The link under the pointer is the one lit: a chip behind it as the
    /// pointer is on it, and the hand: a click copies it, two open it.
    pub(super) fn update_link(&mut self) {
        // On the link's card (card.rs): the link is that one still, whatever
        // asks again (a modifier said changed as the window takes a click).
        if self.card.as_ref().is_some_and(|c| c.contains(self.pointer.0, self.pointer.1)) {
            return;
        }
        let free =self.palette.is_none() && self.settings.is_none() && self.menu.is_none() && self.drag.is_none() && self.mouse_held.is_none();
        let found = if free { self.link_at_point(self.pointer) } else { None };
        let same = match (&self.link, &found) {
            (None, None) => true,
            (Some(a), Some(b)) => a.pane == b.pane && a.spans == b.spans,
            _ => false,
        };
        if !same {
            let prev_pane = self.link.as_ref().map(|l| l.pane);
            let next_pane = found.as_ref().map(|l| l.pane);
            for id in [prev_pane, next_pane].into_iter().flatten() {
                if let Some(p) = self.panes.get_mut(&id) {
                    p.full = true;
                }
            }
            // Another link (or none): its card, if one was open, goes; the
            // new one's opens once the pointer rests on it (card.rs).
            if self.card.is_some() {
                self.close_card();
            }
            self.card_due = found.as_ref().map(|_| Instant::now() + super::card::CARD_AFTER);
            self.link = found;
            self.redraw();
        }
        if let (Some(w), Some(_)) = (&self.window, &self.link) {
            w.set_cursor(CursorIcon::Pointer);
        }
    }

    /// Whether a click is the link's (copies it): one is lit. A click
    /// on it is the link's even in a program that takes the mouse (Claude
    /// Code, an editor, a pager): the chip and the hand say so.
    pub(super) fn link_clicks(&self) -> bool {
        self.link.is_some()
    }

    /// A link clicked once: copied (the URL, the path with its line, the
    /// hash as it reads), "Copied" over the pointer a moment, the link lit
    /// still. A colour's card ticks the row it was written as.
    pub(super) fn copy_link(&mut self, link: Link) {
        let text = link.target.text();
        self.clip_set(text.clone(), false);
        self.link = Some(link);
        // Its card as it was (the press, starting a selection, put it out):
        // a colour's, its row ticked.
        if self.card.is_none() {
            self.card_due = None;
            self.card = self.make_card();
        }
        // Its strip's Copy says so; over the pointer where there is none.
        match self.card.as_mut() {
            Some(c) => c.copied = Some((super::card::Do::Copy(text), Instant::now())),
            None => self.copied_flash = Some((self.pointer, Instant::now())),
        }
        self.full = true;
        self.redraw();
    }

    /// Opens the link lit, in the browser. True when there was one.
    pub(super) fn open_link(&mut self) -> bool {
        let Some(link) = self.link.take() else { return false };
        // A size, a hash...: nothing to open; copied, as a click does. So
        // too a path on another machine, which is not here to open.
        if matches!(link.target, Target::Text(..)) || (link.machine != 0 && matches!(link.target, Target::File(..) | Target::Folder(_))) {
            self.copy_link(link);
            return true;
        }
        match link.target {
            Target::Url(url) => {
                let _ = std::process::Command::new("xdg-open").arg(&url).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn();
            }
            // A file opens in your editor in a pane to the right, at its line.
            // A picture or a video opens in jog (the desktop's viewer without it).
            Target::File(path, _) if super::card::media_of(&path).is_some() => {
                if super::card::jog() {
                    super::card::open_in_jog(&path);
                } else {
                    let _ = std::process::Command::new("xdg-open").arg(&path).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn();
                }
            }
            Target::File(path, line) => {
                let editor =std::env::var("VISUAL").or_else(|_| std::env::var("EDITOR")).ok().filter(|e| !e.is_empty()).unwrap_or_else(|| "vi".into());
                let at = line.map(|n| format!(" +{n}")).unwrap_or_default();
                let cwd = path.parent().map(|p| p.to_path_buf()).unwrap_or_else(pty::home);
                let quoted = format!("'{}'", path.display().to_string().replace('\'', "'\\''"));
                self.split_with(Dir::Across, Start { cmd: format!("{editor}{at} {quoted}"), cwd, pane: None, host: None, key: None });
            }
            Target::Folder(path) => self.split_with(Dir::Across, Start { cmd: String::new(), cwd: path, pane: None, host: None, key: None }),
            Target::Text(..) => {}
        }
        if let Some(p) = self.panes.get_mut(&link.pane) {
            p.full = true;
        }
        true
    }

    /// The link's underline in pane `id`, if it has the lit one.
    pub(super) fn link_spans(&self, id: PaneId) -> Vec<Span> {
        self.link.as_ref().filter(|l| l.pane == id).map(|l| l.spans.clone()).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::{hosts, joined_line, urls};

    /// The addresses in a line, as their text and the URL each opens.
    fn addrs(line: &str) -> Vec<(String, String)> {
        let c: Vec<char> = line.chars().collect();
        hosts(&c).into_iter().map(|(s, e, u)| (c[s..e].iter().collect(), u)).collect()
    }

    /// The tokens in a line, as their text and kind.
    fn toks(line: &str) -> Vec<(String, super::Token)> {
        let c: Vec<char> = line.chars().collect();
        super::tokens(&c).into_iter().map(|(s, e, k)| (c[s..e].iter().collect(), k)).collect()
    }

    #[test]
    fn sizes_hashes_and_more_are_things_to_copy() {
        use super::Token::*;
        let one = |line: &str, text: &str, kind| assert_eq!(toks(line), vec![(text.to_string(), kind)], "{line}");
        one("disk: 5.7GiB free", "5.7GiB", Size);
        one("total 6.7 GB,", "6.7 GB", Size);
        one("-rw-r--r-- 1 me me 4.0K Dec  7 notes", "4.0K", Size);
        one("wrote 512 bytes", "512 bytes", Size);
        one("1.2MB/s", "1.2MB", Size);
        one("HEAD is now at a077468 Shift Insert", "a077468", Hash);
        one("commit 3b23408f9a1c2d7e5b6a8c9d0e1f2a3b4c5d6e7f", "3b23408f9a1c2d7e5b6a8c9d0e1f2a3b4c5d6e7f", Hash);
        one("id=550e8400-e29b-41d4-a716-446655440000;", "550e8400-e29b-41d4-a716-446655440000", Uuid);
        one("mail jeff@example.com now", "jeff@example.com", Email);
        one("winit v0.30.5 compiled", "v0.30.5", Version);
        one("Compiling jot 0.9.0-beta.2 (", "0.9.0-beta.2", Version);
        one("accent #3E63DD.", "#3E63DD", Color);
    }

    #[test]
    fn colours_in_any_form_are_found_and_read() {
        use super::{color_forms, color_of, Token::Color};
        for (line, text) in [("a{color:#3E63DD;fill:#E5484D}", "#3E63DD"), ("bg=rgb(229,72,77)", "rgb(229,72,77)"), ("  --ok: hsl(151 55% 42%);", "hsl(151 55% 42%)"), ("scrim: rgba(0, 0, 0, 0.5);", "rgba(0, 0, 0, 0.5)"), ("fill=\"#fff8\"", "#fff8")] {
            assert_eq!(toks(line).first(), Some(&(text.to_string(), Color)), "{line}");
        }
        assert_eq!(color_of("#3E63DD"), Some((0x3E63DD, 255)));
        assert_eq!(color_of("#fff8"), Some((0xFFFFFF, 0x88)));
        assert_eq!(color_of("rgb(229, 72, 77)"), Some((0xE5484D, 255)));
        assert_eq!(color_of("rgba(0 0 0 / 50%)"), Some((0, 128)));
        assert_eq!(color_of("hsl(151 55% 42%)"), Some((0x30A66D, 255)));
        assert_eq!(color_of("rgb(300, 0, 0)"), None);
        assert_eq!(color_forms(0x3E63DD, 255), ["#3E63DD".to_string(), "rgb(62, 99, 221)".into(), "hsl(226 70% 55%)".into()]);
    }

    #[test]
    fn durations_and_timestamps_are_things_to_copy() {
        use super::Token::{Duration, Time};
        let one = |line: &str, text: &str, kind| assert_eq!(toks(line), vec![(text.to_string(), kind)], "{line}");
        one("Finished dev in 3.4s", "3.4s", Duration);
        one("took 12ms.", "12ms", Duration);
        one("ping 250µs", "250µs", Duration);
        one("elapsed 2m30s total", "2m30s", Duration);
        one("uptime 1h30m", "1h30m", Duration);
        one("expires in 3d", "3d", Duration);
        one("[23:47:05] done", "23:47:05", Time);
        one("at 2026-12-07 then", "2026-12-07", Time);
        one("ts=2026-12-07T22:45:00Z ok", "2026-12-07T22:45:00Z", Time);
        one("2026-12-07 22:45:05.123+05:30 INFO", "2026-12-07 22:45:05.123+05:30", Time);
        for line in ["localhost:8080", "16:9", "12:30 lunch", "12M", "3dmodel", "5 s", "a1s"] {
            assert!(toks(line).iter().all(|(_, k)| *k != Duration && *k != Time), "{line}: {:?}", toks(line));
        }
    }

    #[test]
    fn what_only_looks_like_a_token_is_not() {
        for line in ["deadbeef", "added 12 files", "1.5", "page 3 of 8", "abcdefabcdef", "12345678", "v1.2", "issue #12", "3G network", "a.b@c", "build-a077468x"] {
            assert!(toks(line).is_empty(), "{line}: {:?}", toks(line));
        }
    }

    #[test]
    fn an_ip_address_a_server_prints_is_a_link() {
        assert_eq!(addrs("listening on 192.168.1.20:8080, ok"), [("192.168.1.20:8080".into(), "http://192.168.1.20:8080".into())]);
        assert_eq!(addrs("ping 10.0.0.1."), [("10.0.0.1".into(), "http://10.0.0.1".into())]);
        assert_eq!(addrs("(127.0.0.1:3000/api/v1)"), [("127.0.0.1:3000/api/v1".into(), "http://127.0.0.1:3000/api/v1".into())]);
        assert_eq!(addrs("Local: localhost:5173/"), [("localhost:5173/".into(), "http://localhost:5173/".into())]);
        assert_eq!(addrs("bound [::1]:8080"), [("[::1]:8080".into(), "http://[::1]:8080".into())]);
    }

    #[test]
    fn what_only_looks_like_an_address_is_not() {
        for line in ["v1.2.3.4", "build 10.0.19041.1", "999.1.1.1", "1.2.3", "on localhost here", "a1.2.3.4", "1.2.3.4a", "x/1.2.3.4", "see https://10.0.0.1:80/x"] {
            assert!(addrs(line).is_empty(), "{line}: {:?}", addrs(line));
        }
    }

    /// Rows as a screen 237 wide has them, each `cols` wide.
    fn screen(lines: &[&str], cols: usize) -> Vec<Vec<char>> {
        lines.iter().map(|l| { let mut c: Vec<char> = l.chars().collect(); c.resize(cols, ' '); c }).collect()
    }

    const AGY: [&str; 4] = [
        "https://accounts.google.com/o/oauth2/auth?access_type=offline&client_id=1071006060591-tmhssin2h21lcre235vtolojh4g403ep.apps.googleusercontent.com&code_challenge=Wsku3vH2b8hWI2K57nYexUfrrk4fzIySQQhQn2cD7KE&code_challenge_method=S256&prom",
        "pt=consent&redirect_uri=https%3A%2F%2Fantigravity.google%2Foauth-callback&response_type=code&scope=https%3A%2F%2Fwww.googleapis.com%2Fauth%2Fcloud-platform+https%3A%2F%2Fwww.googleapis.com%2Fauth%2Fuserinfo.email+https%3A%2F%2Fwww.googl",
        "eapis.com%2Fauth%2Fuserinfo.profile+https%3A%2F%2Fwww.googleapis.com%2Fauth%2Fcclog+https%3A%2F%2Fwww.googleapis.com%2Fauth%2Fexperimentsandconfigs+https%3A%2F%2Fwww.googleapis.com%2Fauth%2Faicode+openid&state=QIhBRUB8xh3S9zLKFA_G7Q",
        "Copy and paste the URL or click on the link below:",
    ];

    #[test]
    fn a_url_a_program_wrapped_short_of_the_edge_is_one_link() {
        // agy's sign-in URL: its rows 236 wide on a screen 237 wide.
        let rows = screen(&AGY, 237);
        for (y, x) in [(0, 5), (1, 40), (2, 100)] {
            let (text, at, cells) = joined_line(&rows, 237, y, x).unwrap();
            let found: Vec<String> = urls(&text).into_iter().filter(|(s, e)| at >= *s && at < *e).map(|(s, e)| text[s..e].iter().collect()).collect();
            assert_eq!(found, vec![format!("{}{}{}", AGY[0], AGY[1], AGY[2])], "from row {y}");
            assert_eq!(cells[text.len() - 1].0, 2, "the link ends on the third row");
        }
    }

    #[test]
    fn a_url_a_program_wrapped_an_indent_in_and_short_of_the_edge_is_one_link() {
        // agy's sign-in, as it came: one column in, its rows 131 wide on a
        // screen 140 wide, a blank row and a rule after.
        let lines = [
            " Your browser should open automatically. If not:",
            "",
            " https://accounts.google.com/o/oauth2/auth?access_type=offline&client_id=1071006060591-tmhssin2h21lcre235vtolojh4g403ep.apps.googleu",
            " sercontent.com&code_challenge=Wsku3vH2b8hWI2K57nYexUfrrk4fzIySQQhQn2cD7KE&code_challenge_method=S256&prompt=consent&redirect_uri=ht",
            " tps%3A%2F%2Fantigravity.google%2Foauth-callback&response_type=code&scope=https%3A%2F%2Fwww.googleapis.com%2Fauth%2Fcloud-platform+h",
            " auth%2Faicode+openid&state=QIhBRUB8xh3S9zLKFA_G7Q",
            "",
            " Copy and paste the URL or click on the link below:",
        ];
        let rows = screen(&lines, 140);
        let whole: String = lines[2..6].iter().map(|l| l.trim()).collect();
        for (y, x) in [(2, 10), (4, 60), (5, 5)] {
            let (text, at, _) = joined_line(&rows, 140, y, x).unwrap();
            let found: Vec<String> = urls(&text).into_iter().filter(|(s, e)| at >= *s && at < *e).map(|(s, e)| text[s..e].iter().collect()).collect();
            assert_eq!(found, vec![whole.clone()], "from row {y}");
        }
    }

    #[test]
    fn a_list_of_urls_stays_apart() {
        let lines = [
            " https://example.com/a-very-long-path/that/goes/on/and/on/for/a/while/here/and/there/some/more",
            " https://example.com/b",
        ];
        let rows = screen(&lines, 140);
        let (text, _, _) = joined_line(&rows, 140, 0, 5).unwrap();
        assert!(!text.iter().collect::<String>().contains("/morehttps"), "{}", text.iter().collect::<String>());
    }

    #[test]
    fn a_short_row_does_not_go_on_in_the_next() {
        let rows = screen(&["see https://example.com/a", "and more"], 80);
        let (text, _, _) = joined_line(&rows, 80, 0, 6).unwrap();
        assert_eq!(text.iter().collect::<String>().trim_end(), "see https://example.com/a");
    }

    fn found(s: &str) -> Vec<String> {
        let c: Vec<char> = s.chars().collect();
        urls(&c).into_iter().map(|(a, b)| c[a..b].iter().collect()).collect()
    }

    #[test]
    fn finds_urls() {
        assert_eq!(found("see https://example.com/a?b=1."), vec!["https://example.com/a?b=1"]);
        assert_eq!(found("(https://en.wikipedia.org/wiki/Rust_(language))"), vec!["https://en.wikipedia.org/wiki/Rust_(language)"]);
        assert_eq!(found("a http://x.io/1 and https://y.io/2"), vec!["http://x.io/1", "https://y.io/2"]);
        assert!(found("no links here").is_empty());
    }
}

/// The path around character `at` of a line, if there is one on disk:
/// a word with a slash or a dot in it, `~` for home, relative to `cwd`,
/// with a `:line` (and `:column`) after it kept for a file.
/// A path in a pane on another machine: a word with a slash in it (and
/// more than slashes), relative ones taken from `cwd` (that machine's).
pub fn remote_path_at(line: &[char], at: usize, cwd: &std::path::Path) -> Option<(usize, usize, Target)> {
    let stop = |c: char| c.is_whitespace() || "\"'`<>()[]{}|,;".contains(c);
    if at >= line.len() || stop(line[at]) {
        return None;
    }
    let (mut start, mut end) = (at, at);
    while start > 0 && !stop(line[start - 1]) {
        start -= 1;
    }
    while end < line.len() && !stop(line[end]) {
        end += 1;
    }
    while end > start && ".:".contains(line[end - 1]) {
        end -= 1;
    }
    let word: String = line[start..end].iter().collect();
    if !word.contains('/') || word.chars().all(|c| c == '/' || c == '.') || word.contains("://") {
        return None;
    }
    let mut parts: Vec<&str> = word.split(':').collect();
    let mut numbers = Vec::new();
    while parts.len() > 1 && parts.last().is_some_and(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit())) {
        numbers.insert(0, parts.pop().unwrap().parse::<u32>().ok()?);
    }
    let name = parts.join(":");
    let path = if name.starts_with('/') || name.starts_with("~/") { std::path::PathBuf::from(&name) } else { cwd.join(&name) };
    let target = if name.ends_with('/') { Target::Folder(path) } else { Target::File(path, numbers.first().copied()) };
    Some((start, end, target))
}

pub fn path_at(line: &[char], at: usize, cwd: &std::path::Path) -> Option<(usize, usize, Target)> {
    path_on(line, at, cwd, &Disk::here())
}

/// Where paths are looked at: this computer's disk, or another machine's
/// (far.rs), with its home, `~` there.
pub struct Disk<'a> {
    pub home: PathBuf,
    pub meta: &'a dyn Fn(&std::path::Path) -> crate::fsprobe::Meta,
}

impl Disk<'static> {
    pub fn here() -> Disk<'static> {
        Disk { home: crate::pty::home(), meta: &crate::fsprobe::meta }
    }
}

/// The path around character `at`, if it is there on `disk`.
pub fn path_on(line: &[char], at: usize, cwd: &std::path::Path, disk: &Disk) -> Option<(usize, usize, Target)> {
    if at >= line.len() {
        return None;
    }
    // Inside quotes, as ls and shells write a name with spaces
    // ('/home/jj/European Trip 2026.pdf'): the whole of what they hold.
    if let Some(found) = quoted_path_at(line, at, cwd, disk) {
        return Some(found);
    }
    // A space with a backslash before it is part of the word
    // (European\ Trip\ 2026.pdf).
    let stop_at = |i: usize| {
        let c = line[i];
        (c.is_whitespace() && !(i > 0 && line[i - 1] == '\\')) || "\"'`<>()[]{}|,;".contains(c)
    };
    if stop_at(at) {
        return None;
    }
    let mut start = at;
    while start > 0 && !stop_at(start - 1) {
        start -= 1;
    }
    let mut end = at;
    while end < line.len() && !stop_at(end) {
        end += 1;
    }
    // A full stop or a colon at the end belongs to the sentence.
    while end > start && ".:".contains(line[end - 1]) {
        end -= 1;
    }
    let mut word = String::new();
    let mut chars = line[start..end].iter().peekable();
    while let Some(&c) = chars.next() {
        match (c, chars.peek()) {
            ('\\', Some(&&n)) if n == ' ' || "'\"()&;$!".contains(n) => {}
            _ => word.push(c),
        }
    }
    // A bare word (ls's `src`, `Makefile`) only when it is a file or
    // folder in the pane's own folder; one with a slash or a dot anywhere.
    if !word.contains('/') && !word.contains('.') && (word.chars().count() < 2 || !matches!((disk.meta)(&cwd.join(&word)), crate::fsprobe::Meta::Dir | crate::fsprobe::Meta::File)) {
        return None;
    }
    // `path:line:col`, the numbers taken off.
    let mut parts: Vec<&str> = word.split(':').collect();
    let mut numbers = Vec::new();
    while parts.len() > 1 && parts.last().is_some_and(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit())) {
        numbers.insert(0, parts.pop().unwrap().parse::<u32>().ok()?);
    }
    let name = parts.join(":");
    let name = name.strip_prefix("a/").or_else(|| name.strip_prefix("b/")).filter(|_| !matches!((disk.meta)(&cwd.join(&name)), crate::fsprobe::Meta::Dir | crate::fsprobe::Meta::File)).unwrap_or(&name);
    let path = if let Some(rest) = name.strip_prefix("~/") {
        disk.home.join(rest)
    } else {
        cwd.join(name)
    };
    // (A network share's path looked at apart from the window: not a link
    // until it has been, fsprobe.rs.)
    let target = match (disk.meta)(&path) {
        crate::fsprobe::Meta::Dir => Target::Folder(path),
        crate::fsprobe::Meta::File => Target::File(path, numbers.first().copied()),
        _ => return None,
    };
    Some((start, end, target))
}

/// The path in the quotes `at` is in, when it is one there on disk: the
/// quotes paired from the line's start, ' and " alike.
fn quoted_path_at(line: &[char], at: usize, cwd: &std::path::Path, disk: &Disk) -> Option<(usize, usize, Target)> {
    let mut open: Option<(usize, char)> = None;
    for (i, &c) in line.iter().enumerate() {
        match open {
            None if (c == '\'' || c == '"') && !(i > 0 && line[i - 1] == '\\') => open = Some((i, c)),
            Some((s, q)) if c == q => {
                if s < at && at <= i {
                    let inside: String = line[s + 1..i].iter().collect();
                    if inside.trim().is_empty() || !inside.contains(['/', '.', ' ']) {
                        return None;
                    }
                    let path = match inside.strip_prefix("~/") {
                        Some(rest) => disk.home.join(rest),
                        None => cwd.join(&inside),
                    };
                    let target = match (disk.meta)(&path) {
                        crate::fsprobe::Meta::Dir => Target::Folder(path),
                        crate::fsprobe::Meta::File => Target::File(path, None),
                        _ => return None,
                    };
                    return Some((s + 1, i, target));
                }
                open = None;
            }
            _ => {}
        }
        if i >= at && open.is_none() {
            return None;
        }
    }
    None
}

#[cfg(test)]
mod bare_tests {
    use super::{path_at, Target};

    #[test]
    fn a_bare_name_in_the_folder_is_a_path() {
        let dir = std::env::temp_dir().join(format!("jot-bare-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("notes.txt"), "x").unwrap();
        let line: Vec<char> = "media  notes.txt  src".chars().collect();
        let got = path_at(&line, 19, &dir);
        assert!(matches!(got, Some((18, 21, Target::Folder(_)))), "{got:?}");
        assert!(path_at(&line, 1, &dir).is_none(), "media is not there");
        // What `ls media` prints is in media.
        std::fs::create_dir_all(dir.join("media")).unwrap();
        std::fs::write(dir.join("media/red.png"), "x").unwrap();
        let media = super::listing_dir("ls --color=auto media", &dir).unwrap();
        assert_eq!(media, dir.join("media"));
        assert!(super::listing_dir("ls", &dir).is_none());
        assert!(super::listing_dir("cat media", &dir).is_none());
        // A folder with a space, quoted or escaped, and the rest of a pipe.
        std::fs::create_dir_all(dir.join("Trip 2026")).unwrap();
        assert_eq!(super::listing_dir("ls -l 'Trip 2026' | cut -c30-", &dir), Some(dir.join("Trip 2026")));
        assert_eq!(super::listing_dir("ls \"Trip 2026\"; echo done", &dir), Some(dir.join("Trip 2026")));
        assert_eq!(super::listing_dir("ls Trip\\ 2026 && pwd", &dir), Some(dir.join("Trip 2026")));
        assert_eq!(super::shell_words("ls -l \"a b\" c\\ d | x"), ["ls", "-l", "a b", "c d"]);
        let line: Vec<char> = "green.mp4  red.png  shots".chars().collect();
        assert!(matches!(path_at(&line, 12, &media), Some((11, 18, Target::File(..)))));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A name with spaces, in quotes as ls writes it, or its spaces
    /// escaped as typed: the whole of it.
    #[test]
    fn a_name_with_spaces_is_one_path() {
        let dir = std::env::temp_dir().join(format!("jot-spaces-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("European Trip 2026.pdf"), "x").unwrap();
        let full = dir.join("European Trip 2026.pdf").display().to_string();
        let ls = format!("-rw-rw-r-- 1 jj 749K Feb 22  2026 '{full}'");
        let line: Vec<char> = ls.chars().collect();
        let q = ls.find('\'').unwrap();
        let n = full.chars().count();
        for at in [q + 2, q + n - 3] {
            let got = path_at(&line, at, &dir);
            assert!(matches!(&got, Some((s, e, Target::File(p, None))) if *s == q + 1 && *e == q + 1 + n && *p == dir.join("European Trip 2026.pdf")), "{got:?}");
        }
        let typed: Vec<char> = "ll European\\ Trip\\ 2026.pdf -l".chars().collect();
        let got = path_at(&typed, 15, &dir);
        assert!(matches!(&got, Some((3, 27, Target::File(..)))), "{got:?}");
        // Quotes round words that are no path.
        let said: Vec<char> = "echo 'hello there' done".chars().collect();
        assert!(path_at(&said, 8, &dir).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod remote_path_tests {
    use super::{remote_path_at, Target};
    use std::path::{Path, PathBuf};

    fn at(line: &str, word: &str) -> Option<Target> {
        let c: Vec<char> = line.chars().collect();
        let i = line.find(word)?;
        remote_path_at(&c, line[..i].chars().count(), Path::new("/home/jj/proj")).map(|(_, _, t)| t)
    }

    #[test]
    fn a_path_on_another_machine_is_taken_as_written() {
        assert_eq!(at("saved /tmp/out/report.pdf.", "/tmp"), Some(Target::File(PathBuf::from("/tmp/out/report.pdf"), None)));
        assert_eq!(at("see ~/Downloads/shot.png", "~/"), Some(Target::File(PathBuf::from("~/Downloads/shot.png"), None)));
        assert_eq!(at("src/main.rs:12:4 error", "src"), Some(Target::File(PathBuf::from("/home/jj/proj/src/main.rs"), Some(12))));
        assert_eq!(at("into build/ now", "build"), Some(Target::Folder(PathBuf::from("/home/jj/proj/build/"))));
        assert_eq!(at("just words here", "words"), None);
        assert_eq!(at("https://x.io/a", "https"), None);
    }
}
