//! Ctrl K, as the "jot: Ctrl K and > rework" canvas has it (P1 to P5):
//! one palette that, opened with nothing typed, is a map of where to go
//! (what waits on you, the panes you were in last, the workspaces,
//! terminals no pane shows, folders not open yet), the window behind going
//! to what the arrows pick (behind.rs). Typed, it finds in all of that, in
//! what ran and was printed in the panes, in the clipboard and in the
//! commands, each in its section, the word lit where each row has it. A
//! first `>` `@` `#` or `$` (or Tab on a section) narrows it to one, its
//! chip in the field: Commands, Workspaces, Output, Run; Backspace on an
//! empty field takes the chip off.

use super::roamer::ROAMER;
use super::*;
use crate::canvas::{icons, mix, on};
use crate::palette::{self, Action, Item, Look, Mark, Scope, Step};
use crate::themes::{self, From};

/// A section shows its first few until opened (▸ N more), or narrowed to.
const FEW: usize = 5;
/// The most lines of output listed, all panes together, and from one.
const OUTPUT_MAX: usize = 60;
const OUTPUT_FEW: usize = 3;

/// Where a click in Ctrl K lands.
#[derive(Clone, Debug, PartialEq)]
pub enum PalHit {
    Row(usize),
    Scope(Scope),
    Panel,
}

/// The rows of Ctrl K as they are made: each match with its look.
#[derive(Default)]
struct Rows {
    items: Vec<Item>,
    looks: Vec<Look>,
}

impl Rows {
    fn push(&mut self, group: &str, label: impl Into<String>, hint: impl Into<String>, action: Action, mut look: Look) {
        look.group = group.to_string();
        self.items.push(Item { label: label.into(), hint: hint.into(), action });
        self.looks.push(look);
    }

    /// The section's first `few`, and a row to open the rest.
    fn fold(&mut self, group: &str, from: usize, few: usize, open: bool, what: &str) {
        let n = self.items.len() - from;
        if open || n <= few + 1 {
            return;
        }
        self.items.truncate(from + few);
        self.looks.truncate(from + few);
        self.push(group, format!("{} more {what}", n - few), "", Action::Unfold(group.to_string()), Look { mark: Mark::Icon(icons::CHEVRON_RIGHT), ..Default::default() });
    }

    fn note(&mut self, from: usize, note: String) {
        if let Some(l) = self.looks.get_mut(from) {
            l.note = note;
        }
    }
}

/// The section a scope's chip names, as the rows have it.
fn scope_of_group(group: &str) -> Option<Scope> {
    Some(match group {
        "Commands" | "This pane" | "Switches" | "Look" | "Panes" | "Workspace" | "Window" | "Session" => Scope::Commands,
        "Output" => Scope::Output,
        "Run" | "History" => Scope::Run,
        "Ran" => Scope::Ran,
        "Folders" => Scope::Folders,
        "Recent" | "Waiting" | "Workspaces" | "Open" => Scope::Places,
        _ => Scope::Places,
    })
}

/// A line without the signs around its words, to tell a title by.
fn plain_words(s: &str) -> &str {
    s.trim_matches(|c: char| !c.is_alphanumeric())
}

/// `q` lit where it is in `text`, about to be drawn at `x` up to `end`.
#[allow(clippy::too_many_arguments)]
fn light(canvas: &mut crate::canvas::Canvas, font: &mut crate::font::UiFont, text: &str, q: &str, x: i32, y: i32, end: i32, tone: u32, unit: i32) {
    let Some((a, b)) = find_in(text, q).filter(|_| !q.is_empty()) else { return };
    let (Some(pre), Some(hit)) = (text.get(..a), text.get(a..b)) else { return };
    let hx = x + font.width(pre);
    if hx < end {
        let h = font.height;
        canvas.round_fill(Rect { x: hx - unit, y: y - unit, w: (font.width(hit) + 2 * unit).min(end - hx), h: h + 2 * unit }, 3 * unit, tone, 255);
    }
}

/// Where each command is listed under `>`.
fn command_group(a: &Action) -> &'static str {
    match a {
        Action::Split(_) | Action::SplitBefore(_) | Action::NewPane | Action::Close | Action::EndPane | Action::PickTerminal | Action::NewTerminalHere | Action::NextTerminal | Action::PrevTerminal | Action::PopOut | Action::Promote | Action::Reopen | Action::Zoom | Action::Minimize | Action::Equalize | Action::Only | Action::Clear | Action::CommandLine | Action::Broadcast => "Panes",
        Action::NewWorkspace | Action::Rename | Action::WorkspaceSave(_) | Action::WorkspaceRevert(_) | Action::WorkspaceUndo(_) | Action::CloseWorkspace | Action::ReopenWorkspace | Action::Roam => "Workspace",
        Action::NewWindow | Action::FontLarger | Action::FontSmaller | Action::FontReset | Action::StatusLine | Action::Sidebar | Action::Panel(_) | Action::Settings | Action::Copy | Action::Paste | Action::ClipboardHistory | Action::Palette => "Window",
        _ => "Session",
    }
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

/// Fast AVX2 single-byte scan (`memchr`-equivalent) with scalar fallback.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn find_byte_avx2(haystack: &[u8], needle: u8) -> Option<usize> {
    use std::arch::x86_64::*;
    let len = haystack.len();
    let ptr = haystack.as_ptr();
    let vn = _mm256_set1_epi8(needle as i8);
    let mut i = 0usize;
    while i + 32 <= len {
        let v = _mm256_loadu_si256(ptr.add(i) as *const __m256i);
        let m = _mm256_movemask_epi8(_mm256_cmpeq_epi8(v, vn)) as u32;
        if m != 0 {
            return Some(i + m.trailing_zeros() as usize);
        }
        i += 32;
    }
    if i < len {
        // Overlapping final 32-byte load (safe since caller ensures len >= 32).
        let tail = len - 32;
        let v = _mm256_loadu_si256(ptr.add(tail) as *const __m256i);
        let m = _mm256_movemask_epi8(_mm256_cmpeq_epi8(v, vn)) as u32;
        if m != 0 {
            return Some(tail + m.trailing_zeros() as usize);
        }
    }
    None
}

#[cfg(target_arch = "aarch64")]
#[inline]
unsafe fn find_byte_neon(haystack: &[u8], needle: u8) -> Option<usize> {
    use std::arch::aarch64::*;
    let len = haystack.len();
    let ptr = haystack.as_ptr();
    let vn = vdupq_n_u8(needle);
    let mut i = 0usize;
    while i + 16 <= len {
        let v = vld1q_u8(ptr.add(i));
        let eq = vceqq_u8(v, vn);
        if vmaxvq_u8(eq) != 0 {
            for k in 0..16 {
                if *ptr.add(i + k) == needle {
                    return Some(i + k);
                }
            }
        }
        i += 16;
    }
    while i < len {
        if *ptr.add(i) == needle {
            return Some(i);
        }
        i += 1;
    }
    None
}

#[inline]
pub(crate) fn find_byte_fast(haystack: &[u8], needle: u8) -> Option<usize> {
    #[cfg(target_arch = "x86_64")]
    {
        if haystack.len() >= 32 && has_avx2() {
            return unsafe { find_byte_avx2(haystack, needle) };
        }
    }
    #[cfg(target_arch = "aarch64")]
    {
        if haystack.len() >= 16 {
            return unsafe { find_byte_neon(haystack, needle) };
        }
    }
    haystack.iter().position(|&b| b == needle)
}

/// Branchless AVX2 ASCII case-insensitive substring search with overlapping final
/// 32-byte load (zero scalar tail loop!). Safe on UTF-8 haystacks whenever `needle`
/// is ASCII, because `(b | 0x20)` for `b >= 0x80` always keeps bit 7 set.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn find_ascii_ci_avx2(haystack: &[u8], needle: &[u8], first: u8, first_alpha: bool) -> Option<usize> {
    use std::arch::x86_64::*;
    let nlen = needle.len();
    let end = haystack.len() - nlen;
    let ptr = haystack.as_ptr();
    let vfirst = _mm256_set1_epi8(first as i8);
    let vmask_f = _mm256_set1_epi8(if first_alpha { 0x20 } else { 0x00 });
    let last_off = nlen - 1;
    let last = needle[last_off].to_ascii_lowercase();
    let vlast = _mm256_set1_epi8(last as i8);
    let vmask_l = _mm256_set1_epi8(if last.is_ascii_lowercase() { 0x20 } else { 0x00 });

    macro_rules! check_block {
        ($pos:expr) => {{
            let pos = $pos;
            let cf = _mm256_cmpeq_epi8(
                _mm256_or_si256(_mm256_loadu_si256(ptr.add(pos) as *const __m256i), vmask_f),
                vfirst,
            );
            let cl = _mm256_cmpeq_epi8(
                _mm256_or_si256(_mm256_loadu_si256(ptr.add(pos + last_off) as *const __m256i), vmask_l),
                vlast,
            );
            let mut mask = _mm256_movemask_epi8(_mm256_and_si256(cf, cl)) as u32;
            while mask != 0 {
                let bit = mask.trailing_zeros() as usize;
                let at = pos + bit;
                if nlen <= 2 || haystack[at + 1..at + last_off].eq_ignore_ascii_case(&needle[1..last_off]) {
                    return Some(at);
                }
                mask &= mask - 1;
            }
        }};
    }

    let mut i = 0usize;
    while i + 32 <= end + 1 {
        check_block!(i);
        i += 32;
    }
    if i <= end {
        // Overlapping tail load — no scalar fallback needed since end + 1 >= 32.
        check_block!(end + 1 - 32);
    }
    None
}

/// Dedicated single-entry AVX2 ASCII case-insensitive non-overlapping match counter.
/// Uses 2x/3x OR-combined `vptest` fast-reject so non-matching lines execute a single
/// branch with zero `vpmovmskb` stalls on port 0.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn count_ascii_ci_avx2(haystack: &[u8], needle: &[u8], first: u8, first_alpha: bool) -> usize {
    use std::arch::x86_64::*;
    let nlen = needle.len();
    let end = haystack.len() - nlen;
    let span = end + 1;
    let ptr = haystack.as_ptr();
    let vfirst = _mm256_set1_epi8(first as i8);
    let vmask_f = _mm256_set1_epi8(if first_alpha { 0x20 } else { 0x00 });
    let last_off = nlen - 1;
    let last = needle[last_off].to_ascii_lowercase();
    let vlast = _mm256_set1_epi8(last as i8);
    let vmask_l = _mm256_set1_epi8(if last.is_ascii_lowercase() { 0x20 } else { 0x00 });

    #[inline(always)]
    unsafe fn match_vec(ptr: *const u8, pos: usize, last_off: usize, vfirst: __m256i, vmask_f: __m256i, vlast: __m256i, vmask_l: __m256i) -> __m256i {
        let cf = _mm256_cmpeq_epi8(_mm256_or_si256(_mm256_loadu_si256(ptr.add(pos) as *const __m256i), vmask_f), vfirst);
        let cl = _mm256_cmpeq_epi8(_mm256_or_si256(_mm256_loadu_si256(ptr.add(pos + last_off) as *const __m256i), vmask_l), vlast);
        _mm256_and_si256(cf, cl)
    }

    // Fast path for typical terminal lines (32..=96 searchable positions):
    // combine up to 3 blocks with VPOR and check with a single VPTEST!
    if span <= 96 {
        let m0 = match_vec(ptr, 0, last_off, vfirst, vmask_f, vlast, vmask_l);
        if span <= 64 {
            let tail = span - 32;
            let m1 = match_vec(ptr, tail, last_off, vfirst, vmask_f, vlast, vmask_l);
            let any = _mm256_or_si256(m0, m1);
            if _mm256_testz_si256(any, any) != 0 {
                return 0;
            }
        } else {
            let m1 = match_vec(ptr, 32, last_off, vfirst, vmask_f, vlast, vmask_l);
            let tail = span - 32;
            let m2 = match_vec(ptr, tail, last_off, vfirst, vmask_f, vlast, vmask_l);
            let any = _mm256_or_si256(_mm256_or_si256(m0, m1), m2);
            if _mm256_testz_si256(any, any) != 0 {
                return 0;
            }
        }
    }

    let mut count = 0usize;
    let mut min_next = 0usize;

    macro_rules! scan_block {
        ($pos:expr) => {{
            let pos = $pos;
            let v = match_vec(ptr, pos, last_off, vfirst, vmask_f, vlast, vmask_l);
            let mut mask = _mm256_movemask_epi8(v) as u32;
            while mask != 0 {
                let bit = mask.trailing_zeros() as usize;
                let at = pos + bit;
                if at >= min_next && (nlen <= 2 || haystack[at + 1..at + last_off].eq_ignore_ascii_case(&needle[1..last_off])) {
                    count += 1;
                    min_next = at + nlen;
                }
                mask &= mask - 1;
            }
        }};
    }

    let mut i = 0usize;
    while i + 64 <= span {
        let v0 = match_vec(ptr, i, last_off, vfirst, vmask_f, vlast, vmask_l);
        let v1 = match_vec(ptr, i + 32, last_off, vfirst, vmask_f, vlast, vmask_l);
        let any = _mm256_or_si256(v0, v1);
        if _mm256_testz_si256(any, any) == 0 {
            let mut m0 = _mm256_movemask_epi8(v0) as u32;
            while m0 != 0 {
                let at = i + m0.trailing_zeros() as usize;
                if at >= min_next && (nlen <= 2 || haystack[at + 1..at + last_off].eq_ignore_ascii_case(&needle[1..last_off])) {
                    count += 1;
                    min_next = at + nlen;
                }
                m0 &= m0 - 1;
            }
            let mut m1 = _mm256_movemask_epi8(v1) as u32;
            while m1 != 0 {
                let at = i + 32 + m1.trailing_zeros() as usize;
                if at >= min_next && (nlen <= 2 || haystack[at + 1..at + last_off].eq_ignore_ascii_case(&needle[1..last_off])) {
                    count += 1;
                    min_next = at + nlen;
                }
                m1 &= m1 - 1;
            }
        }
        i += 64;
    }
    while i + 32 <= span {
        scan_block!(i);
        i += 32;
    }
    if i < span {
        if min_next < i {
            min_next = i;
        }
        scan_block!(span - 32);
    }
    count
}

/// Baseline SSE2 16-byte ASCII case-insensitive search (always available on x86_64,
/// handles 16..159-byte spans and non-AVX2 CPUs with zero runtime feature checks
/// and zero `vzeroupper` transition overhead).
#[cfg(target_arch = "x86_64")]
#[inline(always)]
unsafe fn find_ascii_ci_sse2(haystack: &[u8], needle: &[u8], first: u8, first_alpha: bool) -> Option<usize> {
    use std::arch::x86_64::*;
    let nlen = needle.len();
    let end = haystack.len() - nlen;
    let span = end + 1;
    let ptr = haystack.as_ptr();
    let vfirst = _mm_set1_epi8(first as i8);
    let vmask_f = _mm_set1_epi8(if first_alpha { 0x20 } else { 0x00 });
    let last_off = nlen - 1;
    let last = needle[last_off].to_ascii_lowercase();
    let vlast = _mm_set1_epi8(last as i8);
    let vmask_l = _mm_set1_epi8(if last.is_ascii_lowercase() { 0x20 } else { 0x00 });

    macro_rules! check16 {
        ($pos:expr) => {{
            let pos = $pos;
            let cf = _mm_cmpeq_epi8(_mm_or_si128(_mm_loadu_si128(ptr.add(pos) as *const __m128i), vmask_f), vfirst);
            let cl = _mm_cmpeq_epi8(_mm_or_si128(_mm_loadu_si128(ptr.add(pos + last_off) as *const __m128i), vmask_l), vlast);
            let mut mask = _mm_movemask_epi8(_mm_and_si128(cf, cl)) as u32;
            while mask != 0 {
                let bit = mask.trailing_zeros() as usize;
                let at = pos + bit;
                if nlen <= 2 || haystack[at + 1..at + last_off].eq_ignore_ascii_case(&needle[1..last_off]) {
                    return Some(at);
                }
                mask &= mask - 1;
            }
        }};
    }

    let mut i = 0usize;
    while i + 32 <= span {
        let cf0 = _mm_cmpeq_epi8(_mm_or_si128(_mm_loadu_si128(ptr.add(i) as *const __m128i), vmask_f), vfirst);
        let cl0 = _mm_cmpeq_epi8(_mm_or_si128(_mm_loadu_si128(ptr.add(i + last_off) as *const __m128i), vmask_l), vlast);
        let m0 = _mm_and_si128(cf0, cl0);
        let cf1 = _mm_cmpeq_epi8(_mm_or_si128(_mm_loadu_si128(ptr.add(i + 16) as *const __m128i), vmask_f), vfirst);
        let cl1 = _mm_cmpeq_epi8(_mm_or_si128(_mm_loadu_si128(ptr.add(i + 16 + last_off) as *const __m128i), vmask_l), vlast);
        let m1 = _mm_and_si128(cf1, cl1);
        if _mm_movemask_epi8(_mm_or_si128(m0, m1)) != 0 {
            let mut mask0 = _mm_movemask_epi8(m0) as u32;
            while mask0 != 0 {
                let at = i + mask0.trailing_zeros() as usize;
                if nlen <= 2 || haystack[at + 1..at + last_off].eq_ignore_ascii_case(&needle[1..last_off]) {
                    return Some(at);
                }
                mask0 &= mask0 - 1;
            }
            let mut mask1 = _mm_movemask_epi8(m1) as u32;
            while mask1 != 0 {
                let at = i + 16 + mask1.trailing_zeros() as usize;
                if nlen <= 2 || haystack[at + 1..at + last_off].eq_ignore_ascii_case(&needle[1..last_off]) {
                    return Some(at);
                }
                mask1 &= mask1 - 1;
            }
        }
        i += 32;
    }
    while i + 16 <= span {
        check16!(i);
        i += 16;
    }
    if i < span {
        check16!(span - 16);
    }
    None
}

#[cfg(target_arch = "aarch64")]
#[inline]
unsafe fn find_ascii_ci_neon(haystack: &[u8], needle: &[u8], first: u8, first_alpha: bool) -> Option<usize> {
    use std::arch::aarch64::*;
    let nlen = needle.len();
    let span = haystack.len() - nlen + 1;
    let ptr = haystack.as_ptr();
    let vfirst = vdupq_n_u8(first);
    let vmask_f = vdupq_n_u8(if first_alpha { 0x20 } else { 0x00 });
    let last_off = nlen - 1;
    let last = needle[last_off].to_ascii_lowercase();
    let vlast = vdupq_n_u8(last);
    let vmask_l = vdupq_n_u8(if last.is_ascii_lowercase() { 0x20 } else { 0x00 });
    let first_mask = if first_alpha { 0x20u8 } else { 0x00u8 };
    let last_mask = if last.is_ascii_lowercase() { 0x20u8 } else { 0x00u8 };

    let mut i = 0usize;
    while i + 16 <= span {
        let cf = vceqq_u8(vorrq_u8(vld1q_u8(ptr.add(i)), vmask_f), vfirst);
        let cl = vceqq_u8(vorrq_u8(vld1q_u8(ptr.add(i + last_off)), vmask_l), vlast);
        let both = vandq_u8(cf, cl);
        if vmaxvq_u8(both) != 0 {
            for k in 0..16 {
                let at = i + k;
                if (*ptr.add(at) | first_mask) == first
                    && (*ptr.add(at + last_off) | last_mask) == last
                    && (nlen <= 2 || haystack[at + 1..at + last_off].eq_ignore_ascii_case(&needle[1..last_off]))
                {
                    return Some(at);
                }
            }
        }
        i += 16;
    }
    while i < span {
        if (*ptr.add(i) | first_mask) == first
            && (*ptr.add(i + last_off) | last_mask) == last
            && (nlen <= 2 || haystack[i + 1..i + last_off].eq_ignore_ascii_case(&needle[1..last_off]))
        {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// Zero-alloc ASCII case-insensitive substring search (safe on any UTF-8 haystack
/// when `needle` is ASCII).
#[inline]
pub(crate) fn find_ascii_ci(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    let nlen = needle.len();
    if nlen == 0 {
        return Some(0);
    }
    if haystack.len() < nlen {
        return None;
    }
    let first = needle[0].to_ascii_lowercase();
    let first_alpha = first.is_ascii_lowercase();
    let span = haystack.len() - nlen + 1;
    #[cfg(target_arch = "x86_64")]
    {
        if span >= 16 {
            if span < 48 || !has_avx2() {
                return unsafe { find_ascii_ci_sse2(haystack, needle, first, first_alpha) };
            }
            return unsafe { find_ascii_ci_avx2(haystack, needle, first, first_alpha) };
        }
    }
    #[cfg(target_arch = "aarch64")]
    {
        if span >= 16 {
            return unsafe { find_ascii_ci_neon(haystack, needle, first, first_alpha) };
        }
    }
    let _ = span;
    let end = haystack.len() - nlen;
    let first_mask = if first_alpha { 0x20u8 } else { 0x00u8 };
    let last_off = nlen - 1;
    let last = needle[last_off].to_ascii_lowercase();
    let last_mask = if last.is_ascii_lowercase() { 0x20u8 } else { 0x00u8 };
    let mut i = 0;
    while i <= end {
        if (haystack[i] | first_mask) == first
            && (nlen == 1
                || ((haystack[i + last_off] | last_mask) == last
                    && (nlen == 2 || haystack[i + 1..i + last_off].eq_ignore_ascii_case(&needle[1..last_off]))))
        {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// Where `q` is in `text`, case aside: its bytes.
pub(crate) fn find_in(text: &str, q: &str) -> Option<(usize, usize)> {
    if q.is_ascii() {
        return find_ascii_ci(text.as_bytes(), q.as_bytes()).map(|at| (at, at + q.len()));
    }
    let (t, q) = (text.to_lowercase(), q.to_lowercase());
    // Lowercasing keeps ASCII where it was; a match is lit only when it
    // keeps every byte where it was.
    if t.len() != text.len() {
        return text.find(&q).map(|at| (at, at + q.len()));
    }
    t.find(&q).map(|at| (at, at + q.len()))
}

/// Approximate English/code byte frequency rank table (lower = rarer, better SIMD anchor).
const FREQ_RANK: [u8; 256] = {
    let mut t = [70u8; 256];
    t[b' ' as usize] = 255;
    let mut d = b'0';
    while d <= b'9' {
        t[d as usize] = 135;
        d += 1;
    }
    let letters: &[(u8, u8)] = &[
        (b'e', 240), (b't', 220), (b'a', 210), (b'o', 205), (b'i', 200),
        (b'n', 195), (b's', 190), (b'r', 185), (b'h', 170), (b'l', 160),
        (b'd', 155), (b'c', 145), (b'u', 140), (b'm', 130), (b'p', 125),
        (b'f', 120), (b'g', 115), (b'w', 110), (b'y', 105), (b'b', 100),
        (b'v', 80),  (b'k', 60),  (b'x', 50),  (b'j', 40),  (b'q', 30),
        (b'z', 25),
    ];
    let mut k = 0;
    while k < letters.len() {
        let (ch, rank) = letters[k];
        t[ch as usize] = rank;
        t[(ch - 32) as usize] = rank;
        k += 1;
    }
    t
};

#[inline(always)]
const fn byte_freq_rank(b: u8) -> u8 {
    FREQ_RANK[b as usize]
}

/// Picks the rarest 2-byte adjacent pair `(off, off + 1)` in `needle` (for `nlen >= 2`)
/// using approximate English/code byte frequency ranks. Adjacent bytes share the same
/// cache line 15/16 of the time and eliminate single-char false positives (e.g. "ck" in "socket").
#[inline(always)]
fn rarest_pair_off(needle: &[u8]) -> usize {
    let mut best_off = 0usize;
    let mut best_score = byte_freq_rank(needle[0]) as u16 + byte_freq_rank(needle[1]) as u16;
    let mut i = 1;
    while i + 1 < needle.len() {
        let s = byte_freq_rank(needle[i]) as u16 + byte_freq_rank(needle[i + 1]) as u16;
        if s < best_score {
            best_score = s;
            best_off = i;
        }
        i += 1;
    }
    best_off
}

/// Cold verification helper when 2-byte rarest-pair SSE2 finds a candidate.
#[cfg(target_arch = "x86_64")]
#[cold]
#[inline(never)]
unsafe fn count_ascii_ci_sse2_verify(haystack: &[u8], needle: &[u8], p_off: usize, b0: u8, m0: u8, b1: u8, m1: u8) -> usize {
    use std::arch::x86_64::*;
    let nlen = needle.len();
    let span = haystack.len() - nlen + 1;
    let ptr = haystack.as_ptr().add(p_off);
    let vb0 = _mm_set1_epi8(b0 as i8);
    let vm0 = _mm_set1_epi8(m0 as i8);
    let vb1 = _mm_set1_epi8(b1 as i8);
    let vm1 = _mm_set1_epi8(m1 as i8);

    let mut count = 0usize;
    let mut min_next = 0usize;
    let mut j = 0usize;
    while j + 16 <= span {
        let c0 = _mm_cmpeq_epi8(_mm_or_si128(_mm_loadu_si128(ptr.add(j) as *const __m128i), vm0), vb0);
        let c1 = _mm_cmpeq_epi8(_mm_or_si128(_mm_loadu_si128(ptr.add(j + 1) as *const __m128i), vm1), vb1);
        let mut mask = _mm_movemask_epi8(_mm_and_si128(c0, c1)) as u32;
        while mask != 0 {
            let at = j + mask.trailing_zeros() as usize;
            if at >= min_next && haystack[at..at + nlen].eq_ignore_ascii_case(needle) {
                count += 1;
                min_next = at + nlen;
            }
            mask &= mask - 1;
        }
        j += 16;
    }
    if j < span {
        if min_next < j {
            min_next = j;
        }
        let tail = span - 16;
        let c0 = _mm_cmpeq_epi8(_mm_or_si128(_mm_loadu_si128(ptr.add(tail) as *const __m128i), vm0), vb0);
        let c1 = _mm_cmpeq_epi8(_mm_or_si128(_mm_loadu_si128(ptr.add(tail + 1) as *const __m128i), vm1), vb1);
        let mut mask = _mm_movemask_epi8(_mm_and_si128(c0, c1)) as u32;
        while mask != 0 {
            let at = tail + mask.trailing_zeros() as usize;
            if at >= min_next && haystack[at..at + nlen].eq_ignore_ascii_case(needle) {
                count += 1;
                min_next = at + nlen;
            }
            mask &= mask - 1;
        }
    }
    count
}

/// Baseline inline SSE2 non-overlapping match counter using rarest adjacent byte-pair
/// fast-reject (zero false positives on common code/logs, zero `vzeroupper`!).
#[cfg(target_arch = "x86_64")]
#[inline(always)]
unsafe fn count_ascii_ci_sse2_pair(haystack: &[u8], needle: &[u8], p_off: usize, b0: u8, m0: u8, b1: u8, m1: u8) -> usize {
    use std::arch::x86_64::*;
    let nlen = needle.len();
    let span = haystack.len() - nlen + 1;
    let ptr = haystack.as_ptr().add(p_off);
    let vb0 = _mm_set1_epi8(b0 as i8);
    let vm0 = _mm_set1_epi8(m0 as i8);
    let vb1 = _mm_set1_epi8(b1 as i8);
    let vm1 = _mm_set1_epi8(m1 as i8);

    let mut acc = _mm_setzero_si128();
    let mut i = 0usize;
    while i + 16 <= span {
        let c0 = _mm_cmpeq_epi8(_mm_or_si128(_mm_loadu_si128(ptr.add(i) as *const __m128i), vm0), vb0);
        let c1 = _mm_cmpeq_epi8(_mm_or_si128(_mm_loadu_si128(ptr.add(i + 1) as *const __m128i), vm1), vb1);
        acc = _mm_or_si128(acc, _mm_and_si128(c0, c1));
        i += 16;
    }
    if i < span {
        let tail = span - 16;
        let c0 = _mm_cmpeq_epi8(_mm_or_si128(_mm_loadu_si128(ptr.add(tail) as *const __m128i), vm0), vb0);
        let c1 = _mm_cmpeq_epi8(_mm_or_si128(_mm_loadu_si128(ptr.add(tail + 1) as *const __m128i), vm1), vb1);
        acc = _mm_or_si128(acc, _mm_and_si128(c0, c1));
    }
    if _mm_movemask_epi8(acc) == 0 {
        return 0;
    }
    count_ascii_ci_sse2_verify(haystack, needle, p_off, b0, m0, b1, m1)
}

#[cold]
#[inline(never)]
fn count_in_slow(text: &str, q: &str) -> usize {
    if q.is_ascii() {
        let hb = text.as_bytes();
        let nb = q.as_bytes();
        let nlen = nb.len();
        if nlen == 0 {
            return text.len() + 1;
        }
        let mut count = 0;
        let mut pos = 0;
        while pos + nlen <= hb.len() {
            let Some(rel) = find_ascii_ci(&hb[pos..], nb) else { break };
            count += 1;
            pos += rel + nlen;
        }
        return count;
    }
    text.to_lowercase().matches(&q.to_lowercase()).count()
}

/// How many times `q` is in `text`, case aside.
#[inline(always)]
pub(crate) fn count_in(text: &str, q: &str) -> usize {
    if q.is_ascii() {
        let hb = text.as_bytes();
        let nb = q.as_bytes();
        let nlen = nb.len();
        if nlen >= 2 && hb.len() >= nlen {
            let span = hb.len() - nlen + 1;
            #[cfg(target_arch = "x86_64")]
            {
                if span >= 16 {
                    if span < 160 {
                        let p_off = rarest_pair_off(nb);
                        let b0 = nb[p_off].to_ascii_lowercase();
                        let b1 = nb[p_off + 1].to_ascii_lowercase();
                        let m0 = if b0.is_ascii_lowercase() { 0x20 } else { 0x00 };
                        let m1 = if b1.is_ascii_lowercase() { 0x20 } else { 0x00 };
                        return unsafe { count_ascii_ci_sse2_pair(hb, nb, p_off, b0, m0, b1, m1) };
                    }
                    let first = nb[0].to_ascii_lowercase();
                    if has_avx2() {
                        return unsafe { count_ascii_ci_avx2(hb, nb, first, first.is_ascii_lowercase()) };
                    }
                    let p_off = rarest_pair_off(nb);
                    let b0 = nb[p_off].to_ascii_lowercase();
                    let b1 = nb[p_off + 1].to_ascii_lowercase();
                    let m0 = if b0.is_ascii_lowercase() { 0x20 } else { 0x00 };
                    let m1 = if b1.is_ascii_lowercase() { 0x20 } else { 0x00 };
                    return unsafe { count_ascii_ci_sse2_pair(hb, nb, p_off, b0, m0, b1, m1) };
                }
            }
            let _ = span;
        } else if nlen > 0 && hb.len() < nlen {
            return 0;
        }
    }
    count_in_slow(text, q)
}

impl App {
    /// The pane you are in noted, the last first: Ctrl K's Recent.
    pub(super) fn note_focus(&mut self) {
        let Some(f) = self.focused() else { return };
        if self.pane_recent.first() != Some(&f) {
            self.pane_recent.retain(|p| *p != f);
            self.pane_recent.insert(0, f);
            self.pane_recent.truncate(64);
        }
    }

    /// A terminal as the sidebar names it, and its folder where that is not
    /// its workspace's.
    fn said(&self, id: PaneId) -> (String, String) {
        let key = crate::mux::split_id(crate::mux::base_id(id));
        self.palette.as_ref().and_then(|p| p.names.as_ref()).and_then(|n| n.get(&key)).cloned().unwrap_or_else(|| (self.terminal_label(id), String::new()))
    }

    /// Where a pane is, for the right of its row: its workspace's mark and
    /// name, or the roamer's. None once that workspace is gone.
    fn whereabouts(&self, wi: usize) -> Option<(Option<(u32, Option<char>)>, String)> {
        if wi == ROAMER {
            return Some((Some((self.cur_theme.chrome().faint, Some(icons::PIN))), "Roamer".into()));
        }
        let ws = self.workspaces.get(wi)?;
        let color = self.ws_accents().get(wi).map_or(self.accent, |a| a.0);
        Some((Some((color, self.ws_mark(wi))), ws.name.clone()))
    }

    /// A pane's row: its program's mark (else its project's), its name as
    /// the sidebar has it, its folder, what it runs and for how long, its
    /// workspace's mark and name at the right.
    fn pane_row(&self, wi: usize, id: PaneId) -> Option<(String, Action, Look)> {
        let p = self.panes.get(&id)?;
        let project = self.badge_of(id).map(|(b, _)| b);
        let running = terminals::pane_running(p);
        let program = running.as_deref().and_then(icons::program_mark);
        let mark = match (program, &project) {
            (Some(m), _) => Mark::Icon(m),
            (None, Some(pr)) => Mark::Icon(pr.icon),
            _ => Mark::Text("$".into()),
        };
        let (name, mut detail) = self.said(id);
        if detail.is_empty() && running.is_none() {
            detail = p.pty.cwd().map(|c| persist::shorten(&c)).unwrap_or_default();
        }
        let since = p.shell.running.as_ref().filter(|_| running.is_some()).map(|(at, ..)| super::commands::short_time(at.elapsed())).unwrap_or_default();
        // Not what its mark or its name says already.
        let cmd = running.map(|r| commands::without_cd(&r).to_string()).filter(|r| program.is_none() && *r != name).unwrap_or_default();
        let (tile, place) = self.whereabouts(wi)?;
        let here = self.focused() == Some(id);
        let (k, sid) = crate::mux::split_id(id);
        let look = Look {
            mark,
            detail,
            run: cmd,
            since,
            tile,
            right: if here { format!("{place} · here") } else { place },
            ctrl: (wi != ROAMER).then_some(Action::SplitTerminal(k, sid)),
            alt: (!here && wi != ROAMER).then_some(Action::ShowTerminal(k, sid)),
            copy: p.pty.cwd().map(|c| c.display().to_string()),
            ..Default::default()
        };
        Some((name, Action::Pane(wi, id), look))
    }

    /// Every pane, a pane once though it shows in two workspaces: the ones
    /// you were in last first.
    fn all_panes(&self) -> Vec<(usize, PaneId)> {
        let mut all: Vec<(usize, PaneId)> = Vec::new();
        for (wi, ws) in self.workspaces.iter().enumerate().chain(self.roamer.ws.as_ref().map(|ws| (ROAMER, ws))) {
            let mut ids = Vec::new();
            ws.root.panes(&mut ids);
            for id in ids {
                if ws.spaces.contains(&id) || all.iter().any(|(_, o)| crate::mux::base_id(*o) == crate::mux::base_id(id)) {
                    continue;
                }
                all.push((wi, id));
            }
        }
        // (Since the window opened; before that, as kept: recent.rs.)
        let rank = |id: &PaneId| match self.pane_recent.iter().position(|r| r == id) {
            Some(i) => (i, 0),
            None => {
                let (k, sid) = crate::mux::split_id(crate::mux::base_id(*id));
                (usize::MAX, u64::MAX - self.recent_at(k, sid).unwrap_or(0))
            }
        };
        all.sort_by_cached_key(|(_, id)| rank(id));
        all
    }

    fn ws_row(&self, wi: usize) -> (String, Action, Look) {
        let ws = &self.workspaces[wi];
        let mut ids = Vec::new();
        ws.root.panes(&mut ids);
        let n = ids.len();
        let color = self.ws_accents().get(wi).map_or(self.accent, |a| a.0);
        let detail = format!("{n} pane{}{}", if n == 1 { "" } else { "s" }, if wi == self.current { " · here" } else { "" });
        let hint = if wi < 9 { format!("Alt {}", wi + 1) } else { String::new() };
        (ws.name.clone(), Action::GoTo(wi), Look { mark: Mark::Tile(color, self.ws_mark(wi)), detail, right: hint, ..Default::default() })
    }

    /// The project folders not open as a workspace.
    fn folders(&self) -> Vec<PathBuf> {
        let roots: Vec<PathBuf> = self.config.projects.iter().map(|p| persist::expand(p)).collect();
        let open: Vec<String> = self.workspaces.iter().map(|w| w.name.clone()).collect();
        palette::projects(&roots).into_iter().filter(|d| !open.contains(&super::folder_name(d))).collect()
    }

    fn folder_row(dir: &std::path::Path) -> (String, Action, Look) {
        let detail = dir.parent().map(persist::shorten).unwrap_or_default();
        let look = Look { mark: Mark::Icon(icons::FOLDER), detail, right: "open as a workspace".into(), ctrl: Some(Action::PaneAt(dir.to_path_buf())), copy: Some(dir.display().to_string()), ..Default::default() };
        (super::folder_name(dir), Action::Open(dir.to_path_buf()), look)
    }

    /// The commands, as `>` lists them: each named by what it does now,
    /// with its key.
    fn command_items(&self) -> Vec<Item> {
        palette::commands()
            .into_iter()
            .map(|mut i| {
                if let Some(label) = self.state_label(&i.action) {
                    i.label = label.into();
                }
                i
            })
            .collect()
    }

    /// The pane you are in's own commands, named for what it runs.
    fn this_pane(&self, rows: &mut Rows) {
        let Some(id) = self.focused() else { return };
        let Some(p) = self.panes.get(&id) else { return };
        let running = terminals::pane_running(p);
        let last = p.shell.blocks.iter().rev().find(|b| !b.command.trim().is_empty()).map(|b| b.command.clone());
        let cmd = running.clone().or(last.clone());
        if let Some(cmd) = &cmd {
            let short = commands::without_cd(cmd).to_string();
            rows.push("This pane", format!("Restart {short}"), "", Action::RestartPane(id), Look { mark: Mark::Icon(icons::RESTART), ..Default::default() });
        }
        if last.is_some() {
            rows.push("This pane", "Copy its last output", "", Action::CopyLastOutput(id), Look { mark: Mark::Icon(icons::COPY), ..Default::default() });
            if let Some(c) = &last {
                rows.push("This pane", "Copy the command", "", Action::CopyText(c.clone()), Look { mark: Mark::Icon(icons::COPY), ..Default::default() });
            }
        }
        if running.is_some() && !p.shell.notify {
            rows.push("This pane", "Tell me when it ends", "", Action::NotifyPane(id), Look { mark: Mark::Icon(icons::BELL), ..Default::default() });
        }
        let zoomed = self.ws().zoom.is_some();
        rows.push("This pane", if zoomed { "Restore" } else { "Maximize" }, "Alt Shift F", Action::Zoom, Look { mark: Mark::Icon(icons::FOCUS), ..Default::default() });
    }

    fn switches(&self, rows: &mut Rows) {
        let toggles = [
            ("Status line", self.config.status_line, Action::StatusLine),
            ("Sidebar", self.sidebar_open, Action::Sidebar),
            ("Type into all panes", self.ws().broadcast, Action::Broadcast),
        ];
        for (label, on, action) in toggles {
            rows.push("Switches", label, "", action, Look { toggle: Some(on), ..Default::default() });
        }
    }

    fn look_rows(&self, rows: &mut Rows) {
        rows.push("Look", "Theme", "", Action::ThemeStep, Look { detail: self.theme.name.to_string(), mark: Mark::None, right: "›".into(), ..Default::default() });
        rows.push("Look", "Font size", "Ctrl = −", Action::FontLarger, Look { detail: format!("{}", self.font_size), ..Default::default() });
    }

    /// Every pane's text, read once for this opening of Ctrl K.
    fn output_texts(&mut self) {
        if self.palette.as_ref().is_none_or(|p| p.texts.is_some()) {
            return;
        }
        let texts: Vec<(u64, Vec<String>)> = self.all_panes().into_iter().filter_map(|(_, id)| Some((id, self.panes.get(&id)?.term.plain_lines()))).collect();
        if let Some(p) = &mut self.palette {
            p.texts = Some(texts);
        }
    }

    /// The lines the panes printed with `q` in them, newest first, under
    /// each pane's name; `few` of a pane's unless it is opened.
    fn output_rows(&mut self, rows: &mut Rows, q: &str, group_each: bool, few: usize) {
        if q.chars().count() < 2 {
            return;
        }
        self.output_texts();
        let texts = self.palette.as_mut().and_then(|p| p.texts.take()).unwrap_or_default();
        let unfolded = self.palette.as_ref().map(|p| p.unfolded.clone()).unwrap_or_default();
        let from_all = rows.items.len();
        let (mut total, mut panes) = (0, 0);
        for (id, lines) in &texts {
            if !self.panes.contains_key(id) {
                continue;
            }
            let name = self.terminal_label(*id);
            let group = if group_each { name.clone() } else { "Output".to_string() };
            let said = self.said(*id).0;
            let told = [plain_words(&name), plain_words(&said)];
            let from = rows.items.len();
            // Counted from the newest: the n-th match the pane's find picks.
            let mut nth = 0;
            let mut found = 0;
            let typed: Vec<String> = self.panes.get(id).map(|p| p.shell.blocks.iter().map(|b| b.command.trim().to_string()).chain(p.shell.history.iter().map(|h| h.trim().to_string())).filter(|c| c.len() >= 3).collect()).unwrap_or_default();
            for line in lines.iter().rev() {
                let n = count_in(line, q);
                if n == 0 {
                    continue;
                }
                // A command line typed is not what the pane printed (its
                // matches still counted, as the pane's find counts them).
                let line_end = line.trim_end();
                if typed.iter().any(|t| line_end.ends_with(t.as_str())) {
                    nth += n;
                    continue;
                }
                // Its title printed again says nothing new among the rest.
                if !group_each && told.contains(&plain_words(line)) {
                    nth += n;
                    continue;
                }
                found += 1;
                if rows.items.len() - from_all < OUTPUT_MAX {
                    let text = line.trim_start();
                    let program = self.panes.get(id).and_then(terminals::pane_running).unwrap_or_default();
                    let mark = icons::program_mark(&program).map(Mark::Icon).unwrap_or(Mark::Text("$".into()));
                    let look = Look { mark, mono: true, right: if group_each { String::new() } else { self.said(*id).0 }, copy: Some(text.to_string()), ..Default::default() };
                    // The last match on the line is the nearest to the newest.
                    rows.push(&group, text.to_string(), "", Action::OutputAt(*id, q.to_string(), nth + n - 1), look);
                }
                nth += n;
            }
            if found > 0 {
                panes += 1;
                total += found;
                if group_each {
                    rows.note(from, format!("{found}"));
                    rows.fold(&group, from, few, unfolded.contains(&group), "lines");
                }
            }
        }
        if !group_each && rows.items.len() > from_all {
            rows.note(from_all, format!("{total} in {panes} pane{}", if panes == 1 { "" } else { "s" }));
            rows.items.truncate(from_all + few);
            rows.looks.truncate(from_all + few);
        }
        if let Some(p) = &mut self.palette {
            p.texts = Some(texts);
        }
    }

    /// Every command run in a pane, the newest once, with how it ended.
    fn history(&self) -> Vec<(String, Option<bool>, String)> {
        let mut all: Vec<(std::time::Instant, String, Option<bool>, String)> = Vec::new();
        let now = std::time::Instant::now();
        for (_, id) in self.all_panes() {
            let Some(p) = self.panes.get(&id) else { continue };
            let name = self.terminal_label(id);
            let n = p.shell.blocks.len();
            for (i, b) in p.shell.blocks.iter().enumerate() {
                let c = commands::without_cd(b.command.trim()).to_string();
                if c.is_empty() {
                    continue;
                }
                // Not when each ran: their order, the latest last.
                let at = now.checked_sub(Duration::from_millis((n - i) as u64)).unwrap_or(now);
                all.push((at, c, b.exit.map(|e| e == 0), name.clone()));
            }
            for h in &p.shell.history {
                if !all.iter().any(|a| a.1 == *h) {
                    all.push((now.checked_sub(Duration::from_secs(1)).unwrap_or(now), h.clone(), None, name.clone()));
                }
            }
        }
        all.sort_by_key(|a| std::cmp::Reverse(a.0));
        let mut out: Vec<(String, Option<bool>, String)> = Vec::new();
        for (_, c, ok, name) in all {
            if !out.iter().any(|o| o.0 == c) {
                out.push((c, ok, name));
            }
        }
        out
    }

    /// Every command run in any pane, the newest first, each once, up to
    /// `most`: where it ran, how long ago; Enter goes there, Ctrl Enter
    /// runs it again in the pane you are in (CK11).
    fn ran_rows(&self, rows: &mut Rows, q: &str, most: usize) {
        let mut all: Vec<(Duration, &str, bool, usize, PaneId, usize)> = Vec::new();
        for (wi, id) in self.all_panes() {
            let Some(p) = self.panes.get(&id) else { continue };
            for (i, b) in p.shell.blocks.iter().enumerate() {
                let cmd = commands::without_cd(b.command.trim());
                if cmd.is_empty() || (!q.is_empty() && palette::score(cmd, q, false).is_none()) {
                    continue;
                }
                all.push((b.at.elapsed(), cmd, b.exit.is_some_and(|e| e != 0), wi, id, i));
            }
        }
        all.sort_by_key(|a| a.0);
        let mut seen: Vec<&str> = Vec::new();
        let from = rows.items.len();
        for (ago, cmd, failed, wi, id, i) in all {
            if seen.contains(&cmd) {
                continue;
            }
            seen.push(cmd);
            if rows.items.len() - from >= most {
                continue;
            }
            let Some((tile, right)) = self.whereabouts(wi) else { continue };
            let mark = if failed { Mark::Icon(icons::CLOSE) } else { Mark::None };
            let look = Look { mono: true, mark, detail: commands::short_time(ago), tile, right, ctrl: Some(Action::RunHere(cmd.to_string())), copy: Some(cmd.to_string()), ..Default::default() };
            rows.push("Ran", cmd, "", Action::RanAt(wi, id, i), look);
        }
        if most < seen.len() {
            rows.note(from, format!("{}", seen.len()));
        }
    }

    /// Ctrl K's rows for what is typed and the chip it has.
    pub(super) fn finder_rows(&mut self) {
        if self.palette.as_ref().is_some_and(|p| p.mode == palette::Mode::Find && p.names.is_none()) {
            let names = self.said_names();
            if let Some(p) = &mut self.palette {
                p.names = Some(names);
            }
        }
        // The rows are of where you are, not of what was looked at.
        self.look_back();
        let Some(p) = &self.palette else { return };
        let (q, scope, step, unfolded) = (p.typed().trim().to_string(), p.scope, p.step.clone(), p.unfolded.clone());
        let mut rows = Rows::default();
        let open = |g: &str| unfolded.iter().any(|u| u == g) || !q.is_empty();
        match (step, scope) {
            (Some(Step::Theme { was, .. }), _) => {
                self.theme_rows(&mut rows, &q, &was, unfolded.iter().any(|u| u == "More"));
            }
            (Some(Step::Confirm(action, what)), _) => {
                let mut ids = Vec::new();
                self.ws().root.panes(&mut ids);
                rows.push("Closing", what, "Enter", Action::Confirmed(action), Look { mark: Mark::Icon(icons::DANGER), tone: Some(0xE5484D), ..Default::default() });
                for id in ids {
                    if let Some((name, _, mut look)) = self.pane_row(self.current, id) {
                        let busy = self.panes.get(&id).and_then(terminals::pane_running).is_some();
                        look.right = if busy { "running".into() } else { "idle".into() };
                        look.tone = busy.then_some(0xE5C07B);
                        look.tile = None;
                        look.ctrl = None;
                        look.alt = None;
                        rows.push("Closing", name, "", Action::Unfold(String::new()), look);
                    }
                }
            }
            (None, Some(Scope::Commands)) => {
                let mut all = Rows::default();
                self.this_pane(&mut all);
                self.switches(&mut all);
                self.look_rows(&mut all);
                let mine: Vec<Action> = all.items.iter().map(|i| i.action.clone()).collect();
                for i in self.command_items() {
                    if mine.contains(&i.action) {
                        continue;
                    }
                    let g = command_group(&i.action);
                    let mark = palette::command_mark(&i.action);
                    all.push(g, i.label, i.hint, i.action, Look { mark, ..Default::default() });
                }
                if q.is_empty() {
                    // The groups past the pane's own, each its first few.
                    let mut out = Rows::default();
                    let mut groups: Vec<String> = Vec::new();
                    for l in &all.looks {
                        if !groups.contains(&l.group) {
                            groups.push(l.group.clone());
                        }
                    }
                    for g in groups {
                        let from = out.items.len();
                        for (i, l) in all.items.iter().zip(&all.looks).filter(|(_, l)| l.group == g) {
                            out.push(&g, i.label.clone(), i.hint.clone(), i.action.clone(), l.clone());
                        }
                        if !matches!(g.as_str(), "This pane" | "Switches" | "Look") {
                            out.fold(&g, from, 0, open(&g), "commands");
                        }
                    }
                    rows = out;
                } else {
                    // The best first, each in its group: groups in the order
                    // of their best.
                    let mut scored: Vec<(i32, usize)> = Vec::new();
                    for loose in [false, true] {
                        scored = all.items.iter().enumerate().filter_map(|(n, i)| Some((palette::score(&i.label, &q, loose)?, n))).collect();
                        if !scored.is_empty() {
                            break;
                        }
                    }
                    scored.sort_by_key(|(s, n)| (-s, self.recent.iter().position(|r| *r == all.items[*n].label).unwrap_or(usize::MAX)));
                    let mut groups: Vec<String> = Vec::new();
                    for (_, n) in &scored {
                        if !groups.contains(&all.looks[*n].group) {
                            groups.push(all.looks[*n].group.clone());
                        }
                    }
                    for g in groups {
                        for (_, n) in scored.iter().filter(|(_, n)| all.looks[*n].group == g) {
                            let (i, l) = (&all.items[*n], &all.looks[*n]);
                            rows.push(&g, i.label.clone(), i.hint.clone(), i.action.clone(), l.clone());
                        }
                    }
                }
            }
            (None, Some(Scope::Places)) => {
                let fits = |label: &str, detail: &str| palette::score(label, &q, true).or_else(|| palette::score(detail, &q, false)).is_some();
                for wi in 0..self.workspaces.len() {
                    let (l, a, look) = self.ws_row(wi);
                    if fits(&l, "") {
                        rows.push("Workspaces", l, "", a, look);
                    }
                }
                let from = rows.items.len();
                for (wi, id) in self.all_panes() {
                    if let Some((l, a, mut look)) = self.pane_row(wi, id) {
                        if fits(&l, &format!("{} {}", look.detail, look.run)) {
                            rows.push("Panes", l, "", a, look);
                        } else if let Some((cmd, ago)) = self.ran_in(id, &q).filter(|_| !q.is_empty()) {
                            look.detail = format!("ran {cmd} · {}", commands::short_time(ago));
                            look.run.clear();
                            look.since.clear();
                            rows.push("Panes", l, "", a, look);
                        }
                    }
                }
                rows.fold("Panes", from, 8, open("Panes"), "panes");
                self.free_rows(&mut rows, &q);
                let from = rows.items.len();
                for dir in self.folders() {
                    let (l, a, look) = Self::folder_row(&dir);
                    if fits(&l, &look.detail) {
                        rows.push("Folders", l, "", a, look);
                    }
                }
                rows.fold("Folders", from, FEW, open("Folders"), "folders");
                if q.is_empty() {
                    rows.push("New", "Empty workspace", "Ctrl T", Action::NewWorkspace, Look { mark: Mark::Icon(icons::PLUS), ..Default::default() });
                }
            }
            (None, Some(Scope::Ran)) => self.ran_rows(&mut rows, &q, 200),
            (None, Some(Scope::Folders)) => {
                // A path typed (the ~ taken as its start): opened as Ctrl K
                // opens one; then the folders panes have been in.
                if q.starts_with('/') {
                    self.typed_rows(&mut rows, &format!("~{q}"));
                } else {
                    let from = rows.items.len();
                    for dir in self.folders() {
                        let (l, a, look) = Self::folder_row(&dir);
                        if q.is_empty() || palette::score(&l, &q, true).or_else(|| palette::score(&look.detail, &q, false)).is_some() {
                            rows.push("Folders", l, "", a, look);
                        }
                    }
                    rows.fold("Folders", from, 30, open("Folders"), "folders");
                }
            }
            (None, Some(Scope::Output)) => {
                self.output_rows(&mut rows, &q, true, OUTPUT_FEW * 2);
            }
            (None, Some(Scope::Run)) => {
                if !q.is_empty() {
                    let cwd = self.focused().and_then(|f| self.panes.get(&f)).and_then(|p| p.pty.cwd()).map(|c| persist::shorten(&c)).unwrap_or_default();
                    rows.push("Run", "In a new pane beside", "Enter", Action::RunBeside(q.clone()), Look { mark: Mark::Icon(icons::PLAY), detail: cwd, ctrl: Some(Action::RunHere(q.clone())), ..Default::default() });
                    let here = self.focused().and_then(|f| self.panes.get(&f).map(|p| (f, p)));
                    if let Some((f, p)) = here {
                        let busy = terminals::pane_running(p);
                        let full_screen = p.term.alt_screen();
                        let detail = match (&busy, full_screen) {
                            (Some(b), true) => format!("{} is open", commands::program_word(b).unwrap_or_default()),
                            (Some(b), false) if p.shell.marked => format!("after {}", commands::without_cd(b)),
                            (Some(_), false) => "while it runs".into(),
                            (None, _) => "at its prompt".into(),
                        };
                        let _ = f;
                        rows.push("Run", "In this pane", "Ctrl Enter", Action::RunHere(q.clone()), Look { mark: Mark::Icon(icons::PLAY), detail, off: full_screen && busy.is_some(), ..Default::default() });
                    }
                }
                let from = rows.items.len();
                for (c, ok, name) in self.history() {
                    if !q.is_empty() && palette::score(&c, &q, false).is_none() {
                        continue;
                    }
                    if c == q {
                        continue;
                    }
                    rows.push("History", c.clone(), "", Action::Fill(c.clone()), Look { mono: true, ok, right: name, copy: Some(c.clone()), ctrl: Some(Action::RunHere(c.clone())), ..Default::default() });
                }
                rows.fold("History", from, 12, open("History"), "commands");
            }
            (None, None) if q.is_empty() => {
                // Waiting on you.
                for d in self.activity().into_iter().filter(|d| d.state == 3) {
                    if let Some((l, a, mut look)) = self.pane_row(d.wi, d.id) {
                        look.detail = if d.what.is_empty() { "wants you".into() } else { d.what.clone() };
                        look.tone = Some(0xE5C07B);
                        look.run.clear();
                        rows.push("Waiting", l, "", a, look);
                    }
                }
                let from = rows.items.len();
                let me = self.focused();
                for (wi, id) in self.all_panes() {
                    if Some(id) == me {
                        continue;
                    }
                    if let Some((l, a, look)) = self.pane_row(wi, id) {
                        rows.push("Recent", l, "", a, look);
                    }
                }
                rows.fold("Recent", from, FEW, open("Recent"), "panes");
                let from = rows.items.len();
                for wi in 0..self.workspaces.len() {
                    let (l, a, look) = self.ws_row(wi);
                    rows.push("Workspaces", l, "", a, look);
                }
                rows.fold("Workspaces", from, FEW, open("Workspaces"), "workspaces");
                self.free_rows(&mut rows, "");
                let from = rows.items.len();
                for dir in self.folders() {
                    let (l, a, look) = Self::folder_row(&dir);
                    rows.push("Folders", l, "", a, look);
                }
                rows.fold("Folders", from, 3, open("Folders"), "folders");
            }
            (None, None) => {
                self.typed_rows(&mut rows, &q);
            }
        }
        if let Some(p) = &mut self.palette {
            p.matches = rows.items;
            p.looks = rows.looks;
            p.selected = p.matches.iter().position(|i| !matches!(i.action, Action::Unfold(ref g) if g.is_empty())).unwrap_or(0);
            if let Some(Step::Theme { was, .. }) = &p.step {
                if q.is_empty() {
                    p.selected = p.matches.iter().position(|i| i.label == *was).unwrap_or(0);
                }
            }
            p.scroll = 0;
            p.follow = true;
        }
    }

    /// The terminals no pane here shows, under their machine's name.
    fn free_rows(&self, rows: &mut Rows, q: &str) {
        let mut by_machine: Vec<(usize, Vec<terminals::Free>)> = Vec::new();
        for f in self.free_terminals() {
            if !q.is_empty() && palette::score(&f.label, q, true).is_none() {
                continue;
            }
            match by_machine.iter_mut().find(|(k, _)| *k == f.k) {
                Some((_, v)) => v.push(f),
                None => by_machine.push((f.k, vec![f])),
            }
        }
        for (k, frees) in by_machine {
            let up = self.machines.get(k).is_some_and(|m| m.client.connected());
            let group = if self.machines.get(k).is_some_and(|m| m.host.is_some()) { self.machine_name(k) } else { "Not shown".to_string() };
            let from = rows.items.len();
            for f in frees {
                let mark = icons::program_mark(&f.label).map(Mark::Icon).unwrap_or(Mark::Text("$".into()));
                // In the pane you are in, over what it showed (the user,
                // 2026-12-16: "we should replace it"); with Ctrl, beside it.
                let look = Look { mark, right: if up { "not shown".into() } else { "as it was".into() }, off: !up, ctrl: Some(Action::SplitTerminal(f.k, f.sid)), ..Default::default() };
                rows.push(&group, f.label, "", Action::ShowTerminal(f.k, f.sid), look);
            }
            if !up {
                rows.note(from, "offline".into());
                rows.push(&group, format!("Reconnect {}", self.machine_name(k)), "", Action::Reconnect(k), Look { mark: Mark::Icon(icons::RESTART), ..Default::default() });
            }
            rows.fold(&group, from, 4, false, "terminals");
        }
    }

    /// Words typed with no chip: what they are when they are something (a
    /// path, a link), then each section's best few.
    fn typed_rows(&mut self, rows: &mut Rows, q: &str) {
        // A folder or a file typed.
        let path = if q.starts_with('~') || q.starts_with('/') || q.starts_with("./") { Some(persist::expand(q)) } else { None };
        // (A network share's path looked at apart from the window: fsprobe.rs.)
        let kind = path.as_ref().map(|p| crate::fsprobe::meta(p));
        if let Some(path) = path.filter(|_| matches!(kind, Some(crate::fsprobe::Meta::Dir | crate::fsprobe::Meta::File))) {
            let is_dir = kind == Some(crate::fsprobe::Meta::Dir);
            let dir = if is_dir { path.clone() } else { path.parent().map(|p| p.to_path_buf()).unwrap_or_else(pty::home) };
            let icon = Mark::Icon(if is_dir { icons::FOLDER } else { icons::FILE });
            rows.push("Open", "In a new pane", "Enter", Action::PaneAt(dir.clone()), Look { mark: icon.clone(), copy: Some(path.display().to_string()), ..Default::default() });
            if is_dir {
                rows.push("Open", "As a workspace", "Ctrl Enter", Action::Open(dir), Look { mark: icon.clone(), ..Default::default() });
            } else {
                rows.push("Open", "With what opens it", "", Action::OpenUrl(path.display().to_string()), Look { mark: Mark::Icon(icons::OPEN), ..Default::default() });
            }
            rows.push("Open", "Copy the path", "Ctrl C", Action::CopyText(path.display().to_string()), Look { mark: Mark::Icon(icons::COPY), ..Default::default() });
        }
        if q.starts_with("http://") || q.starts_with("https://") {
            rows.push("Open", "Open the link", "Enter", Action::OpenUrl(q.to_string()), Look { mark: Mark::Icon(icons::OPEN), ..Default::default() });
            rows.push("Open", "Copy it", "Ctrl C", Action::CopyText(q.to_string()), Look { mark: Mark::Icon(icons::COPY), ..Default::default() });
        }
        // Places: panes, workspaces, folders, terminals no pane shows.
        let mut places: Vec<(i32, String, String, Action, Look)> = Vec::new();
        for (wi, id) in self.all_panes() {
            if let Some((l, a, look)) = self.pane_row(wi, id) {
                // By its name; else by its folder, its workspace or what it
                // runs. A command that ran in it is a row of its own (Ran).
                let s = palette::score(&l, q, false).or_else(|| palette::score(&format!("{} {} {}", look.detail, look.right, look.run), q, false).map(|s| s - 300));
                if let Some(s) = s {
                    places.push((s, "Panes".into(), l, a, look));
                }
            }
        }
        for wi in 0..self.workspaces.len() {
            let (l, a, look) = self.ws_row(wi);
            if let Some(s) = palette::score(&l, q, false) {
                places.push((s, "Workspaces".into(), l, a, look));
            }
        }
        for dir in self.folders() {
            let (l, a, look) = Self::folder_row(&dir);
            if let Some(s) = palette::score(&l, q, false) {
                places.push((s - 100, "Folders".into(), l, a, look));
            }
        }
        if places.is_empty() {
            for (wi, id) in self.all_panes() {
                if let Some((l, a, look)) = self.pane_row(wi, id) {
                    if let Some(s) = palette::score(&l, q, true) {
                        places.push((s, "Panes".into(), l, a, look));
                    }
                }
            }
        }
        places.sort_by_key(|p| -p.0);
        for (g, few) in [("Workspaces", 3), ("Panes", FEW), ("Folders", 3)] {
            for (_, _, l, a, look) in places.iter().filter(|p| p.1 == g).take(few) {
                rows.push(g, l.clone(), "", a.clone(), look.clone());
            }
        }
        self.free_rows(rows, q);
        self.ran_rows(rows, q, 3);
        // What the panes printed.
        let from = rows.items.len();
        self.output_rows(rows, q, false, OUTPUT_FEW);
        if rows.items.len() > from && rows.items.len() - from >= OUTPUT_FEW {
            rows.push("Output", "All of it", "Tab", Action::Scope(Scope::Output), Look { mark: Mark::Icon(icons::CHEVRON_RIGHT), ..Default::default() });
        }
        // The clipboard.
        let clips: Vec<String> = self.clips.as_ref().map(|s| s.clips.iter().filter(|c| find_in(&c.text, q).is_some()).take(2).map(|c| c.text.clone()).collect()).unwrap_or_default();
        for text in clips {
            let first = text.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim().to_string();
            let more = text.lines().count().saturating_sub(1);
            rows.push("Clipboard", first, "", Action::CopyText(text.clone()), Look { mark: Mark::Icon(icons::COPY), mono: true, right: if more > 0 { format!("+{more} lines") } else { String::new() }, copy: Some(text), ..Default::default() });
        }
        // Commands.
        let mut cmds: Vec<(i32, Item)> = self.command_items().into_iter().chain([Item { label: "Theme".into(), hint: String::new(), action: Action::ThemeStep }]).filter_map(|i| Some((palette::score(&i.label, q, false)?, i))).collect();
        cmds.sort_by_key(|c| -c.0);
        for (_, i) in cmds.into_iter().take(3) {
            let mark = palette::command_mark(&i.action);
            rows.push("Commands", i.label, i.hint, i.action, Look { mark, ..Default::default() });
        }
        if rows.items.is_empty() {
            rows.push("Nothing found", format!("Run {q}"), "Enter", Action::RunBeside(q.to_string()), Look { mark: Mark::Icon(icons::PLAY), detail: "in a new pane".into(), ..Default::default() });
            rows.push("Nothing found", "Search the output only", "", Action::Scope(Scope::Output), Look { mark: Mark::Text("#".into()), ..Default::default() });
        }
    }

    /// The scope set (or taken off), what is typed kept.
    pub(super) fn set_scope(&mut self, scope: Option<Scope>) {
        if let Some(p) = &mut self.palette {
            p.scope = scope;
            p.unfolded.clear();
        }
        self.finder_rows();
        self.full = true;
        self.redraw();
    }

    /// The themes: jot's dark and light, those kept, then the collection
    /// (themes.rs), folded until opened or typed into; or, not had yet, how
    /// to have it.
    fn theme_rows(&self, rows: &mut Rows, q: &str, was: &str, open: bool) {
        let there = themes::load();
        if there {
            themes::freshen();
        }
        let mut found: Vec<(i32, usize, &'static crate::theme::Theme, From)> = themes::all().into_iter().filter_map(|(i, t, f)| Some((palette::score(t.name, q, true)?, i, t, f))).collect();
        // Typed: the nearest first; else as they are listed.
        if !q.is_empty() {
            found.sort_by_key(|f| -f.0);
        }
        let group = |t: &crate::theme::Theme, f: From| match f {
            From::Jot if t.dark => "Dark",
            From::Jot => "Light",
            From::Kept => "Yours",
            From::More => "More",
        };
        for g in ["Yours", "Dark", "Light", "More"] {
            let of: Vec<_> = found.iter().filter(|(_, _, t, f)| group(t, *f) == g).collect();
            if g == "More" && q.is_empty() && !open && !of.is_empty() {
                let n = of.len();
                rows.push(g, format!("{n} more themes"), "", Action::Unfold(g.into()), Look { mark: Mark::Icon(icons::CHEVRON_RIGHT), detail: "or type to search them".into(), ..Default::default() });
                continue;
            }
            for (_, i, t, _) in of.into_iter().take(if q.is_empty() { usize::MAX } else { 60 }) {
                let look = Look { mark: Mark::Theme([t.bg, t.ansi[4], t.ansi[2], t.ansi[1]]), detail: if g == "Yours" || g == "More" { if t.dark { "dark" } else { "light" }.into() } else { String::new() }, right: if t.name == was { "now".into() } else { String::new() }, ..Default::default() };
                rows.push(g, t.name, "", Action::Theme(*i), look);
            }
        }
        if !there {
            let (label, detail, off) = match themes::getting() {
                themes::Getting::No => ("Get 1,200 more themes", "170 KB, once, from iTerm2-Color-Schemes on GitHub".to_string(), false),
                themes::Getting::Now => ("Getting them…", String::new(), true),
                themes::Getting::Failed(why) => ("Get 1,200 more themes", why, false),
            };
            rows.push("More", label, "", Action::MoreThemes, Look { mark: Mark::Icon(icons::ARROW_DOWN), detail, off, ..Default::default() });
        }
    }

    /// Ctrl K on the themes, for every pane or for one.
    pub(super) fn open_theme_step(&mut self, pane: Option<PaneId>) {
        if self.palette.as_ref().is_none_or(|p| p.mode != palette::Mode::Find) {
            self.open_palette();
        }
        let was = match pane {
            Some(id) => self.panes.get(&id).map_or("", |p| p.theme.name),
            None => self.theme.name,
        };
        if let Some(p) = &mut self.palette {
            p.step = Some(Step::Theme { was: was.to_string(), pane });
            p.field = crate::field::TextField::default();
            p.unfolded.clear();
        }
        self.finder_rows();
        self.finder_moved();
        self.full = true;
        self.redraw();
    }

    /// The collection asked for; the rows made again as it is there.
    pub(super) fn get_themes(&mut self) {
        let (tx, proxy) = (self.card_tx.clone(), self.proxy.clone());
        themes::get(move || {
            let _ = tx.send(super::card::Made::Themes);
            let _ = proxy.send_event(());
        });
        self.themes_came();
    }

    pub(super) fn themes_came(&mut self) {
        let Some(p) = &mut self.palette else { return };
        if !matches!(p.step, Some(Step::Theme { .. })) {
            return;
        }
        let sel = p.selected;
        if themes::load() {
            p.unfolded.push("More".into());
        }
        self.finder_rows();
        // Where the row asking for them was, the first of them.
        if let Some(p) = &mut self.palette {
            p.selected = sel.min(p.matches.len().saturating_sub(1));
        }
        self.finder_moved();
        self.full = true;
        self.redraw();
    }

    /// The pick moved: a theme picked shown at once.
    pub(super) fn finder_moved(&mut self) {
        let Some(p) = &self.palette else { return };
        let Some(Step::Theme { was, pane }) = &p.step else { return };
        let (pane, t) = match p.matches.get(p.selected).map(|i| &i.action) {
            Some(Action::Theme(i)) => (*pane, themes::at(*i)),
            // On a row that is none: as it was.
            _ => (*pane, Some(themes::by_name(was))),
        };
        let Some(t) = t else { return };
        match pane {
            Some(id) => self.theme_preview = Some((id, t)),
            None => self.theme = t,
        }
        self.retint();
        self.full = true;
    }

    /// A theme shown and not taken: what was there put back.
    pub(super) fn theme_back(&mut self) {
        let Some(Step::Theme { was, pane }) = self.palette.as_mut().and_then(|p| p.step.take_if(|s| matches!(s, Step::Theme { .. }))) else { return };
        match pane {
            Some(_) => self.theme_preview = None,
            None => self.theme = themes::by_name(&was),
        }
        self.retint();
        self.full = true;
    }

    /// The step taken off: a theme shown put back.
    pub(super) fn drop_step(&mut self) {
        self.theme_back();
        if let Some(p) = &mut self.palette {
            p.step = None;
            p.field = crate::field::TextField::default();
        }
        self.finder_rows();
        self.full = true;
        self.redraw();
    }

    /// Ctrl K's own keys, before the field has them: true when taken.
    pub(super) fn finder_key(&mut self, code: KeyCode, event_loop: &ActiveEventLoop) -> bool {
        let Some(p) = &self.palette else { return false };
        if p.mode != palette::Mode::Find {
            return false;
        }
        let (ctrl, alt, shift) = (self.mods.control_key(), self.mods.alt_key(), self.mods.shift_key());
        let empty = p.field.text.is_empty();
        let picked = p.matches.get(p.selected).cloned();
        let look = p.look(p.selected).cloned();
        match code {
            KeyCode::Escape => {
                if !empty {
                    if let Some(p) = &mut self.palette {
                        p.field = crate::field::TextField::default();
                    }
                    self.finder_rows();
                    self.full = true;
                    self.redraw();
                } else if self.settings_after && matches!(p.step, Some(Step::Theme { .. })) {
                    self.close_overlay();
                    self.settings_again();
                } else if p.step.is_some() {
                    self.drop_step();
                } else {
                    self.close_overlay();
                }
                true
            }
            KeyCode::Backspace if empty && !ctrl => {
                if p.step.is_some() {
                    self.drop_step();
                } else if p.scope.is_some() {
                    self.set_scope(None);
                }
                true
            }
            KeyCode::Tab if !shift && p.scope.is_none() && p.step.is_none() => {
                let scope = look.as_ref().and_then(|l| scope_of_group(&l.group)).unwrap_or(Scope::Commands);
                self.set_scope(Some(scope));
                true
            }
            KeyCode::Enter | KeyCode::NumpadEnter if ctrl || alt => {
                let action = look.and_then(|l| if ctrl { l.ctrl } else { l.alt });
                if let Some(a) = action {
                    if let Some(i) = picked {
                        self.remember(&i.label);
                    }
                    self.close_overlay();
                    self.run(a, event_loop);
                }
                true
            }
            KeyCode::KeyC if ctrl && !shift && p.field.anchor.is_none_or(|a| a == p.field.cursor) => {
                if let Some(text) = look.and_then(|l| l.copy).or_else(|| match picked.map(|i| i.action) {
                    Some(Action::CopyText(t)) => Some(t),
                    _ => None,
                }) {
                    self.clip_set(text, false);
                    self.close_overlay();
                    self.toast("Copied", "", None, None);
                }
                true
            }
            _ => false,
        }
    }

    /// What was typed went in: a first `>` `@` `#` or `$` is a chip.
    pub(super) fn finder_typed(&mut self) {
        let Some(p) = &mut self.palette else { return };
        if p.mode == palette::Mode::Find && p.scope.is_none() && p.step.is_none() {
            if let Some(scope) = p.field.text.first().copied().and_then(Scope::of) {
                let rest: String = p.field.text[1..].iter().collect();
                p.field = crate::field::TextField::new(rest.trim_start());
                p.scope = Some(scope);
            }
        }
        self.finder_rows();
        self.finder_moved();
    }

    /// Enter on Ctrl K's own rows: true when done here.
    pub(super) fn finder_enter(&mut self) -> bool {
        let Some(p) = &self.palette else { return false };
        if p.mode != palette::Mode::Find {
            return false;
        }
        let Some(item) = p.matches.get(p.selected).cloned() else { return true };
        if p.look(p.selected).is_some_and(|l| l.off) {
            return true;
        }
        match item.action {
            Action::Unfold(g) if g.is_empty() => {}
            Action::Unfold(g) => {
                // A fold in a section: the chip it belongs to, or it opened.
                if let Some(p) = &mut self.palette {
                    p.unfolded.push(g);
                }
                let sel = self.palette.as_ref().map_or(0, |p| p.selected);
                self.finder_rows();
                if let Some(p) = &mut self.palette {
                    p.selected = sel.min(p.matches.len().saturating_sub(1));
                }
                self.full = true;
                self.redraw();
            }
            Action::Scope(s) => self.set_scope(Some(s)),
            Action::Fill(cmd) => {
                if let Some(p) = &mut self.palette {
                    p.field = crate::field::TextField::new(&cmd);
                }
                self.finder_rows();
                self.full = true;
                self.redraw();
            }
            Action::ThemeStep => self.open_theme_step(None),
            Action::MoreThemes => self.get_themes(),
            Action::Theme(i) => {
                let pane = match self.palette.as_mut().and_then(|p| p.step.take()) {
                    Some(Step::Theme { pane, .. }) => pane,
                    _ => None,
                };
                match (pane, themes::at(i)) {
                    (Some(_), Some(t)) => {
                        themes::keep(t.name);
                        self.set_pane_look(|l| l.theme = Some(t.name.to_string()));
                    }
                    _ => self.set_theme(i),
                }
                self.theme_preview = None;
                self.retint();
                self.close_overlay();
                self.settings_again();
            }
            Action::QuitAll if self.at_stake(&item.action) => {
                // (Closing a workspace is not asked: its terminals run on.)
                let what = "End every pane and quit".to_string();
                if let Some(p) = &mut self.palette {
                    p.step = Some(Step::Confirm(Box::new(item.action.clone()), what));
                    p.field = crate::field::TextField::default();
                }
                self.finder_rows();
                self.full = true;
                self.redraw();
            }
            _ => return false,
        }
        true
    }

    /// Whether something runs that closing would end.
    fn at_stake(&self, action: &Action) -> bool {
        let ids: Vec<PaneId> = match action {
            Action::QuitAll => self.panes.keys().copied().collect(),
            _ => {
                let mut ids = Vec::new();
                self.ws().root.panes(&mut ids);
                ids
            }
        };
        ids.iter().any(|id| self.panes.get(id).and_then(terminals::pane_running).is_some())
    }

    /// Ctrl K's actions, as run() does them.
    pub(super) fn finder_run(&mut self, action: Action, event_loop: &ActiveEventLoop) {
        match action {
            Action::Scope(s) => {
                self.open_palette();
                self.set_scope(Some(s));
            }
            Action::Unfold(_) | Action::Fill(_) => {}
            Action::ThemeStep => self.open_theme_step(None),
            Action::PaneThemeStep(id) => self.open_theme_step(Some(id)),
            Action::MoreThemes => self.get_themes(),
            Action::Theme(i) => self.set_theme(i),
            Action::CopyText(t) => {
                self.clip_set(t, false);
                self.toast("Copied", "", None, None);
            }
            Action::PaneAt(dir) => {
                let start = Start { cmd: String::new(), cwd: dir, pane: None, host: None, key: None };
                self.split_with(Dir::Across, start);
            }
            Action::OpenUrl(u) => {
                automate::run_detached(&format!("xdg-open '{}'", u.replace('\'', "")), &pty::home(), &[]);
            }
            Action::RunBeside(cmd) => {
                let cwd = self.focused().and_then(|f| self.panes.get(&f)).and_then(|p| p.pty.cwd()).unwrap_or_else(pty::home);
                let start = Start { cmd: String::new(), cwd, pane: None, host: None, key: None };
                self.split_with(Dir::Across, start);
                // Its shell not started yet: typed ahead, it reads it once it is.
                if let Some(p) = self.focused().and_then(|id| self.panes.get_mut(&id)) {
                    p.pty.write(format!("{}\r", cmd.trim()).as_bytes());
                    p.shell.history.push(cmd.trim().to_string());
                }
            }
            Action::RunHere(cmd) => {
                if let Some(id) = self.focused() {
                    self.run_in(id, &cmd);
                }
            }
            Action::RestartPane(id) => self.restart(id),
            Action::NotifyPane(id) => self.set_notify(id, true),
            Action::CopyLastOutput(id) => self.copy_last_output(id),
            Action::OutputAt(id, q, nth) => {
                self.go_pane(id);
                self.find_text(id, &q);
                if let Some(f) = &mut self.find {
                    for _ in 0..nth {
                        f.search.step(true);
                    }
                }
            }
            Action::Confirmed(a) => self.run(*a, event_loop),
            _ => {}
        }
        self.full = true;
        self.redraw();
    }

    /// A command run in pane `id`: typed at its prompt, or queued behind
    /// what it runs.
    pub(super) fn run_in(&mut self, id: PaneId, cmd: &str) {
        let cmd = cmd.trim().to_string();
        if cmd.is_empty() {
            return;
        }
        let waiting = self.pane_waiting(id);
        let Some(p) = self.panes.get_mut(&id) else { return };
        p.shell.history.retain(|h| *h != cmd);
        p.shell.history.push(cmd.clone());
        if waiting || !p.shell.marked {
            // Whatever was half typed at the prompt goes first (Ctrl U).
            p.pty.write(format!("\x15{cmd}\r").as_bytes());
            p.shell.entered = Some(cmd);
        } else {
            // Busy: run once what it runs ends.
            p.shell.queue.push(cmd);
            self.sync_queue(id);
        }
        self.redraw();
    }

    /// The output of the last command a pane ran, copied.
    fn copy_last_output(&mut self, id: PaneId) {
        let Some(p) = self.panes.get_mut(&id) else { return };
        let Some(b) = p.shell.blocks.iter().rev().find(|b| b.end > b.row).cloned() else { return };
        p.term.select_rows((0, b.row + 1), (p.cols.saturating_sub(1), b.end));
        let text = p.term.selection_text().unwrap_or_default();
        p.term.clear_selection();
        p.full = true;
        if !text.trim().is_empty() {
            self.clip_set(text, false);
            self.toast("Copied", &format!("the output of {}", commands::without_cd(&b.command)), None, None);
        }
    }

    /// The panel's place.
    pub(super) fn finder_rect(&self) -> Rect {
        let w = self.px(720.0).min(self.canvas.width - self.px(32.0));
        // As tall as its rows need, up to 600; its top
        // stays where it is as it shrinks.
        let rows = self.palette.as_ref().map_or(0, |p| p.looks.len()) as i32;
        let groups = self.palette.as_ref().map_or(0, |p| p.looks.iter().enumerate().filter(|(i, l)| *i == 0 || p.looks[i - 1].group != l.group).count()) as i32;
        let need = self.px(48.0) + self.px(34.0) + self.px(12.0) + rows * self.px(32.0) + groups * self.px(28.0);
        let full = self.px(600.0).min(self.canvas.height - self.px(48.0));
        let h = need.clamp(self.px(240.0), self.px(600.0)).min(full);
        let top = (self.canvas.height / 8).min((self.canvas.height - full) / 2).max(self.px(8.0));
        Rect { x: (self.canvas.width - w) / 2, y: top, w, h }
    }

    /// Ctrl K drawn: the field with its chip, the list in its sections at
    /// the left, the chips at the foot. What is picked is shown by the
    /// window behind (behind.rs).
    pub(super) fn draw_finder(&mut self) {
        let r = self.finder_rect();
        let Some(mut pal) = self.palette.take() else { return };
        let c = self.cur_theme.chrome();
        let scale = self.scale;
        let px = move |v: f32| (v * scale).round() as i32;
        let (uh, sh, mh) = (self.fonts.ui.height, self.fonts.small.height, self.fonts.mono.height);
        let s = px(24.0);
        let area = Rect { x: r.x - s, y: r.y - s, w: r.w + 2 * s, h: r.h + 2 * s };
        let field = &pal.field;
        let scope = pal.scope;
        let step = &pal.step;
        let items = &pal.matches;
        let looks = &pal.looks;
        let (selected, mut scroll, follow) = (pal.selected, pal.scroll, pal.follow);
        self.float_save(area);
        self.canvas.panel(r, px(12.0), c.panel, c.edge);
        let mut hits: Vec<(Rect, PalHit)> = vec![(r, PalHit::Panel)];
        let pad = px(14.0);

        // The field: its chip, what is typed.
        let head_h = px(48.0);
        let mut x = r.x + pad;
        let mid = r.y + head_h / 2;
        let chip = |app: &mut App, x: i32, text: &str, key: Option<char>, tone: u32, ink: u32| -> i32 {
            let kw = key.map_or(0, |k| app.fonts.small.width(&k.to_string()) + px(6.0));
            let w = app.fonts.small.width(text) + kw + px(16.0);
            let ch = sh + px(8.0);
            let rr = Rect { x, y: mid - ch / 2, w, h: ch };
            app.canvas.round_fill(rr, px(6.0), tone, 255);
            let mut tx = x + px(8.0);
            if let Some(k) = key {
                tx = app.canvas.text(&mut app.fonts.small, &k.to_string(), tx as f32, rr.y + px(4.0), mix(tone, ink, 150), rr) + px(6.0);
            }
            app.canvas.text(&mut app.fonts.small, text, tx as f32, rr.y + px(4.0), ink, rr);
            x + w
        };
        let accent_chip = mix(c.panel, c.text, 30);
        match (step, scope) {
            (Some(Step::Theme { .. }), _) => x = chip(self, x, "Theme", None, accent_chip, c.text) + px(10.0),
            (Some(Step::Confirm(..)), _) => x = chip(self, x, "Close", None, mix(c.panel, 0xE5484D, 90), c.text) + px(10.0),
            (None, Some(sc)) => x = chip(self, x, sc.name(), Some(sc.key()), accent_chip, c.text) + px(10.0),
            (None, None) => {
                let ib = px(15.0);
                self.canvas.icon_in(icons::SEARCH, Rect { x, y: mid - ib / 2, w: ib, h: ib }, ib, c.faint);
                x += ib + px(10.0);
            }
        }
        if field.text.is_empty() {
            let hint = match (&step, scope) {
                (Some(Step::Theme { .. }), _) => "Moving shows it · Enter keeps it · Esc puts it back",
                (Some(Step::Confirm(..)), _) => "Enter to close · Esc to keep",
                (None, Some(Scope::Commands)) => "A command",
                (None, Some(Scope::Places)) => "A workspace, a pane, a folder",
                (None, Some(Scope::Output)) => "Words a pane printed",
                (None, Some(Scope::Run)) => "A command to run",
                (None, Some(Scope::Ran)) => "A command run in any pane",
                (None, Some(Scope::Folders)) => "A folder",
                (None, None) => "Go to anything",
            };
            self.canvas.text(&mut self.fonts.ui, hint, (x + px(2.0)) as f32, mid - uh / 2, c.faint, r);
        }
        let field_clip = Rect { x, y: r.y, w: r.x + r.w - pad - x, h: head_h };
        field.draw(&mut self.canvas, &mut self.fonts.ui, x, mid - uh / 2, c.text, mix(c.panel, c.text, 60), true, field_clip);
        self.canvas.fill(Rect { x: r.x + 1, y: r.y + head_h, w: r.w - 2, h: 1 }, c.edge);

        // The foot: what Enter does, in words, at the left; the scopes by
        // their characters at the right (> @ ! # ~ $), the one on lit.
        let foot_h = px(34.0);
        let fy = r.y + r.h - foot_h;
        self.canvas.fill(Rect { x: r.x + 1, y: fy, w: r.w - 2, h: 1 }, c.edge);
        let look = looks.get(selected).cloned().unwrap_or_default();
        let act = items.get(selected).map(|i| i.action.clone());
        let keys: String = match (&step, &act) {
            (Some(_), _) => String::new(),
            (None, Some(Action::Fill(_))) => "Enter edit · Ctrl Enter run here".into(),
            (None, Some(Action::RanAt(..))) => "Enter go to it · Ctrl Enter run here".into(),
            (None, Some(Action::Pane(..))) => {
                let mut k = String::from("Enter go");
                if look.ctrl.is_some() {
                    k += " · Ctrl Enter beside";
                }
                if look.alt.is_some() {
                    k += " · Alt Enter here";
                }
                k
            }
            (None, Some(Action::OutputAt(..))) => "Enter show it · Ctrl C copy".into(),
            (None, Some(Action::ShowTerminal(..))) => "Enter here · Ctrl Enter or Shift click beside".into(),
            (None, Some(Action::RunBeside(_))) => "Enter beside · Ctrl Enter here".into(),
            (None, Some(Action::PaneAt(_))) => "Enter new pane there · Ctrl Enter workspace".into(),
            (None, Some(Action::Open(_))) => "Enter open as a workspace".into(),
            (None, Some(_)) => "Enter".into(),
            _ => String::new(),
        };
        let mut fx = r.x + r.w - pad;
        let kb = px(22.0);
        for sc in Scope::ALL.iter().rev() {
            let b = Rect { x: fx - kb, y: fy + (foot_h - kb) / 2, w: kb, h: kb };
            let on_it = scope == Some(*sc);
            let lit = b.contains(self.pointer.0, self.pointer.1);
            if on_it || lit {
                self.canvas.round_fill(b, px(5.0), mix(c.panel, c.text, if on_it { 34 } else { 20 }), 255);
            }
            let k = sc.key().to_string();
            let kw2 = self.fonts.mono.width(&k);
            self.canvas.text(&mut self.fonts.mono, &k, (b.x + (kb - kw2) / 2) as f32, b.y + (kb - mh) / 2, if on_it { c.text } else { c.dim }, b);
            hits.push((b, PalHit::Scope(*sc)));
            fx = b.x - px(2.0);
        }
        self.canvas.text_fit(&mut self.fonts.small, &keys, r.x + pad, fy + (foot_h - sh) / 2, (fx - px(10.0) - r.x - pad).max(0), c.dim, r);

        // One column; what is picked is shown by the window behind (behind.rs).
        let list = Rect { x: r.x, y: r.y + head_h + 1, w: r.w, h: fy - (r.y + head_h + 1) };

        // What is typed, lit wherever a row has it (W1).
        let typed = if step.is_none() { field.string().trim().to_string() } else { String::new() };
        let glow = mix(c.panel, 0xFFC53D, 70);

        // The rows, each section under its name.
        let (row_h, grp_h) = (px(32.0), px(28.0));
        let mut lines: Vec<(i32, i32, Option<usize>, usize)> = Vec::new();
        let mut y = px(6.0);
        for (n, l) in looks.iter().enumerate() {
            if n == 0 || looks[n - 1].group != l.group {
                lines.push((y, grp_h, None, n));
                y += grp_h;
            }
            lines.push((y, row_h, Some(n), n));
            y += row_h;
        }
        let content = y + px(6.0);
        if follow {
            if let Some(&(sy, sh2, _, _)) = lines.iter().find(|(_, _, i, _)| *i == Some(selected)) {
                // Its section's name in view with it, at the top.
                let top = lines.iter().find(|(_, _, i, n)| i.is_none() && *n == selected).map_or(sy, |g| g.0);
                if top < scroll {
                    scroll = top - px(6.0);
                } else if sy + sh2 > scroll + list.h {
                    scroll = sy + sh2 - list.h + px(6.0);
                }
            }
        }
        scroll = scroll.clamp(0, (content - list.h).max(0));
        pal.scroll = scroll;
        pal.follow = false;
        for (ly, lh, item, n) in lines {
            let top = list.y + ly - scroll;
            // Only the rows whole in the list: one cut off would be drawn
            // over the field or the chips at the foot.
            // A section's name only with its first row under it.
            let need = if item.is_none() { lh + row_h } else { lh };
            if top < list.y || top + need > list.y + list.h {
                continue;
            }
            let l = &looks[n];
            match item {
                None => {
                    let ty = top + lh - sh - px(6.0);
                    let end = self.canvas.text(&mut self.fonts.small, &l.group.to_uppercase(), (list.x + pad) as f32, ty, c.dim, list);
                    if !l.note.is_empty() {
                        let tone = if l.note == "offline" { 0xE5C07B } else { c.dim };
                        self.canvas.text(&mut self.fonts.small, &l.note, (end + px(8.0)) as f32, ty, tone, list);
                    }
                }
                Some(i) => {
                    let it = &items[i];
                    let row = Rect { x: list.x + px(6.0), y: top, w: list.w - px(12.0), h: lh };
                    let picked = i == selected;
                    if picked {
                        self.canvas.round_fill(row, px(6.0), mix(c.panel, c.text, 26), 255);
                    }
                    hits.push((row, PalHit::Row(i)));
                    let ink = if l.off { c.faint } else if picked { c.text } else { c.text };
                    let mut x = row.x + px(10.0);
                    let ib = px(16.0);
                    let mr = Rect { x, y: top + (lh - ib) / 2, w: ib, h: ib };
                    match &l.mark {
                        Mark::None => {}
                        Mark::Icon(m) => self.canvas.icon_in(*m, mr, px(16.0), if l.off { c.faint } else { c.dim }),
                        Mark::Text(t) => {
                            self.canvas.round_fill(mr, px(3.0), mix(c.panel, c.text, 22), 255);
                            let tw = self.fonts.small.width(t);
                            self.canvas.text(&mut self.fonts.small, t, (mr.x + (ib - tw) / 2) as f32, mr.y + (ib - sh) / 2, c.dim, row);
                        }
                        Mark::Tile(color, m) => self.glass_tile(mr, *color, *m),
                        Mark::Split(across) => {
                            // As the pane header shows it (Solar's columns-2, rows-2).
                            let glyph = if *across { icons::SPLIT_RIGHT } else { icons::SPLIT_DOWN };
                            self.canvas.icon_in(glyph, mr, px(16.0), if l.off { c.faint } else { c.dim });
                        }
                        Mark::Theme(cols) => {
                            let sw = px(8.0);
                            for (k, col) in cols.iter().enumerate() {
                                self.canvas.round_fill(Rect { x: x + k as i32 * (sw + px(2.0)), y: top + (lh - px(14.0)) / 2, w: sw, h: px(14.0) }, px(2.0), *col, 255);
                            }
                            x += 3 * (sw + px(2.0));
                        }
                    }
                    if l.mark != Mark::None {
                        x += ib + px(10.0);
                    }
                    // At the right: the switch, ✓ ✗, the key, the workspace.
                    let mut right = row.x + row.w - px(10.0);
                    if let Some(on_) = l.toggle {
                        let (tw, th) = (px(28.0), px(16.0));
                        let tr = Rect { x: right - tw, y: top + (lh - th) / 2, w: tw, h: th };
                        self.canvas.round_fill(tr, th / 2, if on_ { self.cur_accent } else { mix(c.panel, c.text, 50) }, 255);
                        let k = th - px(4.0);
                        let kx = if on_ { tr.x + tw - k - px(2.0) } else { tr.x + px(2.0) };
                        self.canvas.round_fill(Rect { x: kx, y: tr.y + px(2.0), w: k, h: k }, k / 2, if on_ { on(self.cur_accent) } else { c.dim }, 255);
                        right = tr.x - px(10.0);
                    }
                    if !it.hint.is_empty() {
                        let hw = self.fonts.small.width(&it.hint) + px(10.0);
                        let hr = Rect { x: right - hw, y: top + (lh - sh - px(4.0)) / 2, w: hw, h: sh + px(4.0) };
                        self.canvas.ring(hr, px(4.0), 1, mix(c.panel, c.text, 50));
                        self.canvas.text(&mut self.fonts.small, &it.hint, (hr.x + px(5.0)) as f32, hr.y + px(2.0), c.dim, row);
                        right = hr.x - px(10.0);
                    }
                    if !l.right.is_empty() {
                        let rw = self.fonts.small.width(&l.right).min(px(180.0));
                        let tone = l.tone.filter(|_| l.right == "running").unwrap_or(c.dim);
                        if l.tile.is_some() {
                            light(&mut self.canvas, &mut self.fonts.small, &l.right, &typed, right - rw, top + (lh - sh) / 2, right, glow, px(1.0));
                        }
                        self.canvas.text_fit(&mut self.fonts.small, &l.right, right - rw, top + (lh - sh) / 2, rw, tone, row);
                        right -= rw + px(6.0);
                    }
                    if let Some((color, m)) = l.tile {
                        let t = px(11.0);
                        self.glass_tile(Rect { x: right - t, y: top + (lh - t) / 2, w: t, h: t }, color, m);
                        right -= t + px(10.0);
                    }
                    if let Some(ok) = l.ok {
                        let (g, col) = if ok { (crate::canvas::icons::CHECK, 0x30A66D) } else { (crate::canvas::icons::DANGER, 0xE5484D) };
                        let gw = px(12.0);
                        self.canvas.icon_in(g, Rect { x: right - gw, y: top + (lh - gw) / 2, w: gw, h: gw }, gw, col);
                        right -= gw + px(10.0);
                    }
                    // The label (a match lit), then the detail, the command.
                    let room = (right - x).max(0);
                    let (font_h, label) = (if l.mono { mh } else { uh }, it.label.clone());
                    let ly = top + (lh - font_h) / 2;
                    let font = if l.mono { &mut self.fonts.mono } else { &mut self.fonts.ui };
                    light(&mut self.canvas, font, &label, &typed, x, ly, x + room, glow, px(1.0));
                    let lwid = font.width(&label).min(room);
                    let after = self.canvas.text_fit(font, &label, x, ly, lwid, ink, row);
                    let mut dx = after + px(8.0);
                    if !l.detail.is_empty() && dx < right {
                        let tone = l.tone.filter(|_| l.right != "running").unwrap_or(c.dim);
                        light(&mut self.canvas, &mut self.fonts.small, &l.detail, &typed, dx, top + (lh - sh) / 2, right, glow, px(1.0));
                        dx = self.canvas.text_fit(&mut self.fonts.small, &l.detail, dx, top + (lh - sh) / 2, (right - dx).max(0), tone, row) + px(8.0);
                    }
                    if !l.run.is_empty() && dx + px(30.0) < right {
                        let rw = (self.fonts.mono.width(&l.run) + px(10.0)).min(right - dx - px(40.0)).max(px(20.0));
                        let rr = Rect { x: dx, y: top + (lh - mh - px(4.0)) / 2, w: rw, h: mh + px(4.0) };
                        self.canvas.round_fill(rr, px(4.0), mix(c.panel, c.text, 16), 255);
                        light(&mut self.canvas, &mut self.fonts.mono, &l.run, &typed, rr.x + px(5.0), rr.y + px(2.0), rr.x + rw - px(5.0), glow, px(1.0));
                        self.canvas.text_fit(&mut self.fonts.mono, &l.run, rr.x + px(5.0), rr.y + px(2.0), rw - px(10.0), c.dim, row);
                        dx = rr.x + rr.w + px(6.0);
                        if !l.since.is_empty() && dx < right {
                            self.canvas.text_fit(&mut self.fonts.small, &l.since, dx, top + (lh - sh) / 2, (right - dx).max(0), c.dim, row);
                        }
                    }
                }
            }
        }
        if items.is_empty() {
            let msg = match (scope, field.text.is_empty()) {
                (Some(Scope::Output), true) => "Type to search what every pane printed",
                (Some(Scope::Run), true) => "Type a command; Enter runs it beside",
                _ => "Nothing found",
            };
            self.canvas.text(&mut self.fonts.ui, msg, (list.x + pad) as f32, list.y + px(18.0), c.faint, list);
        }
        self.pal_hits = hits;
        self.palette = Some(pal);
        self.damage.push(area);
        // In from 8 px above, fading (appear.rs).
        self.appear_float("palette", area, 0, -8);
    }

    /// A click in Ctrl K.
    pub(super) fn finder_click(&mut self, event_loop: &ActiveEventLoop) {
        let (x, y) = self.pointer;
        let hit = self.pal_hits.iter().rev().find(|(r, _)| r.contains(x, y)).map(|(_, h)| h.clone());
        match hit {
            Some(PalHit::Row(i)) => {
                if let Some(p) = &mut self.palette {
                    p.selected = i;
                }
                // Ctrl or Shift: what Ctrl Enter does (a terminal beside the
                // pane you are in, not in it).
                let other = (self.mods.control_key() || self.mods.shift_key()).then(|| self.palette.as_ref().and_then(|p| p.look(i).and_then(|l| l.ctrl.clone()))).flatten();
                match other {
                    Some(a) => {
                        if let Some(label) = self.palette.as_ref().and_then(|p| p.matches.get(i)).map(|m| m.label.clone()) {
                            self.remember(&label);
                        }
                        self.close_overlay();
                        self.run(a, event_loop);
                    }
                    None => self.palette_run(event_loop),
                }
            }
            Some(PalHit::Scope(s)) => {
                let now = self.palette.as_ref().and_then(|p| p.scope);
                self.set_scope(if now == Some(s) { None } else { Some(s) });
            }
            Some(PalHit::Panel) => {}
            None => self.close_overlay(),
        }
    }

    /// The pointer over Ctrl K: the row under it picked.
    pub(super) fn finder_hover(&mut self, x: i32, y: i32) {
        let hit = self.pal_hits.iter().rev().find(|(r, _)| r.contains(x, y)).map(|(_, h)| h.clone());
        let lit_was = self.pal_lit.clone();
        self.pal_lit = hit.clone().filter(|h| matches!(h, PalHit::Scope(_)));
        if let Some(PalHit::Row(i)) = hit {
            if let Some(p) = &mut self.palette {
                if p.selected != i {
                    p.selected = i;
                    self.finder_moved();
                    self.look_back();
                    self.full = true;
                    return self.redraw();
                }
            }
        }
        if lit_was != self.pal_lit {
            self.full = true;
            self.redraw();
        }
    }

    /// The wheel over Ctrl K: its list scrolled. True when it was over it.
    pub(super) fn finder_wheel(&mut self, lines: isize) -> bool {
        let in_find = self.palette.as_ref().is_some_and(|p| p.mode == palette::Mode::Find);
        if !in_find || !self.finder_rect().contains(self.pointer.0, self.pointer.1) {
            return in_find;
        }
        let step = self.px(32.0);
        if let Some(p) = &mut self.palette {
            p.scroll = (p.scroll + lines as i32 * step / 2).max(0);
            p.follow = false;
        }
        self.full = true;
        self.redraw();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_word_is_lit_where_it_is_case_aside() {
        assert_eq!(find_in("Error[E0308]: mismatched", "error"), Some((0, 5)));
        assert_eq!(find_in("could not compile, 1 ERROR", "error"), Some((21, 26)));
        assert_eq!(find_in("nothing here", "error"), None);
        assert_eq!(count_in("error error Error", "error"), 3);
        // Verify SIMD paths (short, SSE2 16..159, AVX2 >= 160, overlaps, boundary hits)
        for pad in [0usize, 1, 7, 15, 16, 31, 32, 63, 64, 95, 159, 160, 200] {
            let s = format!("{}SoCkEt{}socket{}SOCKET{}", "a".repeat(pad), "b".repeat(pad), "c".repeat(pad), "d".repeat(pad));
            assert_eq!(count_in(&s, "socket"), 3, "pad={pad}");
            assert_eq!(find_in(&s, "socket"), Some((pad, pad + 6)), "pad={pad}");
            assert_eq!(count_in(&s, "sOcKeT"), 3, "pad={pad}");
            let no_hit = format!("{}worker-{} ok status=200{}", "x".repeat(pad), pad, "y".repeat(pad));
            assert_eq!(count_in(&no_hit, "socket"), 0, "pad={pad}");
            assert_eq!(find_in(&no_hit, "socket"), None, "pad={pad}");
        }
        // Non-overlapping count check ("aaa" in "aaaaa" -> 1, in "aaaaaa" -> 2)
        assert_eq!(count_in(&format!("{}aaaaa{}", "z".repeat(40), "z".repeat(40)), "aaa"), 1);
        assert_eq!(count_in(&format!("{}aaaaaa{}", "z".repeat(40), "z".repeat(40)), "aaa"), 2);
    }

    #[test]
    fn a_section_names_its_chip() {
        assert_eq!(scope_of_group("Output"), Some(Scope::Output));
        assert_eq!(scope_of_group("History"), Some(Scope::Run));
        assert_eq!(scope_of_group("Recent"), Some(Scope::Places));
        assert_eq!(scope_of_group("This pane"), Some(Scope::Commands));
    }

    #[test]
    fn a_long_section_shows_its_first_few_and_a_fold() {
        let mut rows = Rows::default();
        for i in 0..9 {
            rows.push("Recent", format!("p{i}"), "", Action::GoTo(i), Look::default());
        }
        rows.fold("Recent", 0, 5, false, "panes");
        assert_eq!(rows.items.len(), 6);
        assert_eq!(rows.items[5].label, "4 more panes");
        assert_eq!(rows.items[5].action, Action::Unfold("Recent".into()));
        // One more than the few is shown whole, not folded.
        let mut rows = Rows::default();
        for i in 0..6 {
            rows.push("Recent", format!("p{i}"), "", Action::GoTo(i), Look::default());
        }
        rows.fold("Recent", 0, 5, false, "panes");
        assert_eq!(rows.items.len(), 6);
    }
}

impl App {
    /// The newest command run in pane `id` that holds `q` (any case), and
    /// how long ago it ran.
    pub(super) fn ran_in(&self, id: PaneId, q: &str) -> Option<(String, Duration)> {
        let p = self.panes.get(&id)?;
        p.shell.blocks.iter().rev().find_map(|b| {
            let cmd = commands::without_cd(b.command.trim());
            find_in(cmd, q).map(|_| (cmd.to_string(), b.at.elapsed()))
        })
    }
}
