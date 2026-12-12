//! What a pane prints, watched as it comes: /tee writes it to a file as
//! well, from whenever it is asked, until stopped; /filter shows only the
//! lines of the running command with some text in them, until it ends.
//! Each is shown by a tag on the pane's caption, which a click stops.

use super::*;

/// A pane's output written to a file too, as plain text: by the session,
/// so that it goes on with no window. This is what the caption shows.
pub struct Tee {
    pub path: PathBuf,
    pub lines: usize,
    /// Not yet on: waiting for the next command to start.
    pub armed: bool,
}

/// A pane's command's lines, only those with `text` in them shown.
pub struct Filter {
    pub text: String,
    /// Not yet on: waiting for the next command to start.
    pub armed: bool,
    /// A line not ended yet, held until it is.
    partial: Vec<u8>,
    pub hidden: usize,
}

/// Where in `bytes` a shell mark starts, if it is there.
/// Anchored on the rarest byte (`]` in `\x1b]133;C/D`, avoiding CSI `\x1b[`) using AVX2 scan.
fn mark(bytes: &[u8], which: &[u8]) -> Option<usize> {
    let wlen = which.len();
    if wlen == 0 || bytes.len() < wlen {
        return None;
    }
    // Prefer byte index 1 (']' in "\x1b]133;C/D") so CSI "\x1b[" sequences don't false-trigger.
    let anchor_off = if wlen >= 2 && which[0] == 0x1b { 1 } else { 0 };
    let anchor = which[anchor_off];
    let mut i = anchor_off;
    let limit = bytes.len() - (wlen - 1 - anchor_off);
    while i < limit {
        let Some(rel) = super::finder::find_byte_fast(&bytes[i..limit], anchor) else {
            return None;
        };
        let at = i + rel - anchor_off;
        if &bytes[at..at + wlen] == which {
            return Some(at);
        }
        i = i + rel + 1;
    }
    None
}

/// Fast ASCII case-sensitive substring search using AVX2 first-byte scan.
#[inline]
fn contains_bytes_exact(haystack: &[u8], needle: &[u8]) -> bool {
    let nlen = needle.len();
    if nlen == 0 {
        return true;
    }
    if haystack.len() < nlen {
        return false;
    }
    let first = needle[0];
    let limit = haystack.len() - nlen + 1;
    let mut i = 0;
    while i < limit {
        let Some(rel) = super::finder::find_byte_fast(&haystack[i..limit], first) else {
            return false;
        };
        let at = i + rel;
        if nlen == 1 || &haystack[at + 1..at + nlen] == &needle[1..] {
            return true;
        }
        i = at + 1;
    }
    false
}

/// Strips ANSI CSI/OSC escapes, `\r`, and `\x08` into raw `buf` bytes without
/// UTF-8 validation (safe when matching an ASCII needle; preserves UTF-8 codepoint
/// boundaries on `\x08` backspace).
fn plain_bytes_into(bytes: &[u8], buf: &mut Vec<u8>) {
    buf.clear();
    let n = bytes.len();
    let mut i = 0;
    while i < n {
        let c = bytes[i];
        if c == 0x1b {
            i += 1;
            if i < n {
                match bytes[i] {
                    b'[' => {
                        i += 1;
                        while i < n {
                            let ch = bytes[i];
                            i += 1;
                            if (b'@'..=b'~').contains(&ch) {
                                break;
                            }
                        }
                    }
                    b']' => {
                        i += 1;
                        while i < n {
                            let ch = bytes[i];
                            i += 1;
                            if ch == 0x07 || (ch == 0x1b && bytes.get(i) == Some(&b'\\')) {
                                break;
                            }
                        }
                    }
                    _ => {
                        i += 1;
                    }
                }
            }
        } else if c == 0x08 {
            if buf.last().is_some_and(|&b| b != b'\n') {
                while let Some(b) = buf.pop() {
                    if (b & 0xC0) != 0x80 {
                        break;
                    }
                }
            }
            i += 1;
        } else if c == b'\r' {
            i += 1;
        } else {
            let start = i;
            i += 1;
            while i < n && bytes[i] != 0x1b && bytes[i] != 0x08 && bytes[i] != b'\r' {
                i += 1;
            }
            buf.extend_from_slice(&bytes[start..i]);
        }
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

/// Single-entry AVX2 streaming line filter for ASCII needles: finds `\n`, checks
/// raw needle matches with `vptest` fast-reject, and checks `0x1b`/`0x08`/`\r`
/// split conditions without leaving AVX2 mode or re-broadcasting vector constants.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn filter_lines_ascii_avx2(
    data: &[u8],
    needle: &[u8],
    case_sensitive: bool,
    prefix_lut: &[bool; 128],
    out: &mut Vec<u8>,
    hidden: &mut usize,
    plain_raw: &mut Vec<u8>,
) -> usize {
    use std::arch::x86_64::*;
    let len = data.len();
    let base = data.as_ptr();
    let nlen = needle.len();
    let last_off = nlen - 1;
    let first = if case_sensitive { needle[0] } else { needle[0].to_ascii_lowercase() };
    let last = if case_sensitive { needle[last_off] } else { needle[last_off].to_ascii_lowercase() };
    let v_nl = _mm256_set1_epi8(b'\n' as i8);
    let v_esc = _mm256_set1_epi8(0x1b);
    let v_bs = _mm256_set1_epi8(0x08);
    let v_cr = _mm256_set1_epi8(b'\r' as i8);
    let v_first = _mm256_set1_epi8(first as i8);
    let v_last = _mm256_set1_epi8(last as i8);
    let v_mask_f = _mm256_set1_epi8(if !case_sensitive && first.is_ascii_lowercase() { 0x20 } else { 0x00 });
    let v_mask_l = _mm256_set1_epi8(if !case_sensitive && last.is_ascii_lowercase() { 0x20 } else { 0x00 });

    let mut pos = 0usize;
    while pos < len {
        // 1. Find next '\n' using preloaded v_nl.
        let mut scan = pos;
        let line_end = loop {
            if scan + 32 <= len {
                let v = _mm256_loadu_si256(base.add(scan) as *const __m256i);
                let m = _mm256_movemask_epi8(_mm256_cmpeq_epi8(v, v_nl)) as u32;
                if m != 0 {
                    break scan + m.trailing_zeros() as usize + 1;
                }
                scan += 32;
            } else {
                let mut found = None;
                while scan < len {
                    if *base.add(scan) == b'\n' {
                        found = Some(scan + 1);
                        break;
                    }
                    scan += 1;
                }
                match found {
                    Some(e) => break e,
                    None => return pos,
                }
            }
        };

        let line = &data[pos..line_end];
        let llen = line.len();
        let lptr = base.add(pos);

        // 2. Fast AVX2 needle search on raw line + simultaneous escape-split check!
        let mut raw_hit = false;
        if llen >= nlen {
            let span = llen - nlen + 1;
            if span >= 32 {
                let mut j = 0usize;
                let mut any_cand = false;
                while j + 32 <= span {
                    let cf = _mm256_cmpeq_epi8(_mm256_or_si256(_mm256_loadu_si256(lptr.add(j) as *const __m256i), v_mask_f), v_first);
                    let cl = _mm256_cmpeq_epi8(_mm256_or_si256(_mm256_loadu_si256(lptr.add(j + last_off) as *const __m256i), v_mask_l), v_last);
                    let m = _mm256_and_si256(cf, cl);
                    if _mm256_testz_si256(m, m) == 0 {
                        any_cand = true;
                        let mut bits = _mm256_movemask_epi8(m) as u32;
                        while bits != 0 {
                            let at = j + bits.trailing_zeros() as usize;
                            let ok = if nlen <= 2 {
                                true
                            } else if case_sensitive {
                                &line[at + 1..at + last_off] == &needle[1..last_off]
                            } else {
                                line[at + 1..at + last_off].eq_ignore_ascii_case(&needle[1..last_off])
                            };
                            if ok {
                                raw_hit = true;
                                break;
                            }
                            bits &= bits - 1;
                        }
                        if raw_hit {
                            break;
                        }
                    }
                    j += 32;
                }
                if !raw_hit && j < span {
                    let tail = span - 32;
                    let cf = _mm256_cmpeq_epi8(_mm256_or_si256(_mm256_loadu_si256(lptr.add(tail) as *const __m256i), v_mask_f), v_first);
                    let cl = _mm256_cmpeq_epi8(_mm256_or_si256(_mm256_loadu_si256(lptr.add(tail + last_off) as *const __m256i), v_mask_l), v_last);
                    let m = _mm256_and_si256(cf, cl);
                    if _mm256_testz_si256(m, m) == 0 {
                        let _ = any_cand;
                        let mut bits = _mm256_movemask_epi8(m) as u32;
                        while bits != 0 {
                            let at = tail + bits.trailing_zeros() as usize;
                            let ok = if nlen <= 2 {
                                true
                            } else if case_sensitive {
                                &line[at + 1..at + last_off] == &needle[1..last_off]
                            } else {
                                line[at + 1..at + last_off].eq_ignore_ascii_case(&needle[1..last_off])
                            };
                            if ok {
                                raw_hit = true;
                                break;
                            }
                            bits &= bits - 1;
                        }
                    }
                }
                let _ = any_cand;
            } else {
                raw_hit = if case_sensitive {
                    contains_bytes_exact(line, needle)
                } else {
                    super::finder::find_ascii_ci(line, needle).is_some()
                };
            }
        }

        // 3. Check if line needs ANSI stripping (either raw_hit with escapes, or potential split).
        let matched = if raw_hit {
            // Check for any 0x1b / 0x08 / 0x0d in line using AVX2.
            let mut has_spec = false;
            let mut k = 0usize;
            while k + 32 <= llen {
                let v = _mm256_loadu_si256(lptr.add(k) as *const __m256i);
                let s = _mm256_or_si256(_mm256_or_si256(_mm256_cmpeq_epi8(v, v_esc), _mm256_cmpeq_epi8(v, v_bs)), _mm256_cmpeq_epi8(v, v_cr));
                if _mm256_testz_si256(s, s) == 0 {
                    has_spec = true;
                    break;
                }
                k += 32;
            }
            if !has_spec {
                while k < llen {
                    let b = *lptr.add(k);
                    if b == 0x1b || b == 0x08 || b == b'\r' {
                        has_spec = true;
                        break;
                    }
                    k += 1;
                }
            }
            if !has_spec {
                true
            } else {
                plain_bytes_into(line, plain_raw);
                if case_sensitive {
                    contains_bytes_exact(plain_raw, needle)
                } else {
                    super::finder::find_ascii_ci(plain_raw, needle).is_some()
                }
            }
        } else {
            // AVX2 check for 0x08 (always triggers strip) or (0x1b / \r preceded by a needle prefix char).
            let mut may_split = false;
            let mut k = 0usize;
            while k + 32 <= llen {
                let v = _mm256_loadu_si256(lptr.add(k) as *const __m256i);
                let s_bs = _mm256_cmpeq_epi8(v, v_bs);
                let s_er = _mm256_or_si256(_mm256_cmpeq_epi8(v, v_esc), _mm256_cmpeq_epi8(v, v_cr));
                let both = _mm256_or_si256(s_bs, s_er);
                if _mm256_testz_si256(both, both) == 0 {
                    if _mm256_testz_si256(s_bs, s_bs) == 0 {
                        may_split = true;
                        break;
                    }
                    let mut bits = _mm256_movemask_epi8(s_er) as u32;
                    while bits != 0 {
                        let at = k + bits.trailing_zeros() as usize;
                        if ends_with_needle_prefix(line, at, needle, case_sensitive, prefix_lut) {
                            may_split = true;
                            break;
                        }
                        bits &= bits - 1;
                    }
                    if may_split {
                        break;
                    }
                }
                k += 32;
            }
            if !may_split {
                while k < llen {
                    let b = *lptr.add(k);
                    if b == 0x08 {
                        may_split = true;
                        break;
                    }
                    if (b == 0x1b || b == b'\r') && ends_with_needle_prefix(line, k, needle, case_sensitive, prefix_lut) {
                        may_split = true;
                        break;
                    }
                    k += 1;
                }
            }
            if may_split {
                plain_bytes_into(line, plain_raw);
                if case_sensitive {
                    contains_bytes_exact(plain_raw, needle)
                } else {
                    super::finder::find_ascii_ci(plain_raw, needle).is_some()
                }
            } else {
                false
            }
        };

        if matched {
            out.extend_from_slice(line);
        } else {
            *hidden += 1;
        }
        pos = line_end;
    }
    pos
}

/// Returns true only if `line[..at]` ends with a non-empty prefix `needle[..k]`
/// (for some `1 <= k < needle.len()`), which is the ONLY way stripping an escape
/// or `\r` at `at` can concatenate two halves into a match of `needle`.
#[inline]
fn ends_with_needle_prefix(line: &[u8], at: usize, needle: &[u8], case_sensitive: bool, prefix_lut: &[bool; 128]) -> bool {
    if at == 0 {
        return false;
    }
    let prev = line[at - 1];
    if prev >= 128 || !prefix_lut[prev as usize] {
        return false;
    }
    let nlen = needle.len();
    let max_k = at.min(nlen - 1);
    for k in 1..=max_k {
        let want = needle[k - 1];
        let last_ok = if case_sensitive { prev == want } else { prev.to_ascii_lowercase() == want };
        if last_ok {
            let ok = if k == 1 {
                true
            } else if case_sensitive {
                &line[at - k..at - 1] == &needle[..k - 1]
            } else {
                line[at - k..at - 1].eq_ignore_ascii_case(&needle[..k - 1])
            };
            if ok {
                return true;
            }
        }
    }
    false
}

/// Strips ANSI CSI/OSC escapes, `\r`, and `\x08` into `buf` without allocating.
fn plain_into(bytes: &[u8], buf: &mut String) {
    buf.clear();
    let text = String::from_utf8_lossy(bytes);
    let b = text.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c == 0x1b {
            i += 1;
            if i < b.len() {
                match b[i] {
                    b'[' => {
                        i += 1;
                        while i < b.len() {
                            let n = b[i];
                            i += 1;
                            if (b'@'..=b'~').contains(&n) {
                                break;
                            }
                        }
                    }
                    b']' => {
                        i += 1;
                        while i < b.len() {
                            let n = b[i];
                            i += 1;
                            if n == 0x07 || (n == 0x1b && b.get(i) == Some(&b'\\')) {
                                break;
                            }
                        }
                    }
                    _ => {
                        i += 1;
                    }
                }
            }
        } else if c == 0x08 {
            if !buf.ends_with('\n') {
                buf.pop();
            }
            i += 1;
        } else if c == b'\r' {
            i += 1;
        } else {
            // Copy contiguous run of plain bytes at once (UTF-8 safe since all
            // special bytes 0x1b, 0x08, 0x0d are < 0x80).
            let start = i;
            i += 1;
            while i < b.len() && b[i] != 0x1b && b[i] != 0x08 && b[i] != b'\r' {
                i += 1;
            }
            buf.push_str(&text[start..i]);
        }
    }
}

impl Filter {
    #[cfg(test)]
    pub(crate) fn new_active(text: &str) -> Self {
        Self { text: text.to_string(), armed: false, partial: Vec::new(), hidden: 0 }
    }

    #[inline]
    fn keeps_prepared(line: &str, needle: &str, needle_lower: &str, case_sensitive: bool, ascii: bool) -> bool {
        if case_sensitive {
            line.contains(needle)
        } else if ascii && line.is_ascii() {
            super::finder::find_ascii_ci(line.as_bytes(), needle_lower.as_bytes()).is_some()
        } else {
            line.to_lowercase().contains(needle_lower)
        }
    }

    /// The bytes to show of those that came: the command's lines that
    /// match, whole; what is before it starts and after it ends, as it is.
    /// The second is true once the command ended, the filter with it.
    pub fn pass(&mut self, bytes: &[u8]) -> (Vec<u8>, bool) {
        let mut out = Vec::new();
        let mut rest = bytes;
        if self.armed {
            // Before the command starts, all as it is (the line typed).
            match mark(rest, b"\x1b]133;C") {
                Some(at) => {
                    let end = rest[at..].iter().position(|b| *b == 0x07).map_or(rest.len(), |e| at + e + 1);
                    out.extend_from_slice(&rest[..end]);
                    rest = &rest[end..];
                    self.armed = false;
                }
                None => return (rest.to_vec(), false),
            }
        }
        // The command ended (its status mark, before the next prompt): the
        // line held goes, and all from there is shown.
        let (body, tail) = match mark(rest, b"\x1b]133;D") {
            Some(at) => (&rest[..at], Some(&rest[at..])),
            None => (rest, None),
        };
        let case_sensitive = self.text.chars().any(char::is_uppercase);
        let ascii = self.text.is_ascii();
        let needle_lower = if case_sensitive { String::new() } else { self.text.to_lowercase() };
        let needle_bytes = if case_sensitive { self.text.as_bytes() } else { needle_lower.as_bytes() };
        // Lookup table of bytes that appear in `needle[..nlen-1]`: only if one of these
        // sits immediately before `0x1b` or `\r` could stripping join a split match.
        let mut prefix_lut = [false; 128];
        if ascii && needle_bytes.len() > 1 {
            for &b in &needle_bytes[..needle_bytes.len() - 1] {
                if case_sensitive {
                    prefix_lut[b as usize] = true;
                } else {
                    prefix_lut[b.to_ascii_lowercase() as usize] = true;
                    prefix_lut[b.to_ascii_uppercase() as usize] = true;
                }
            }
        }
        let mut plain_buf = String::with_capacity(256);
        let mut plain_raw = Vec::with_capacity(256);

        let mut check_line = |line: &[u8], out: &mut Vec<u8>, hidden: &mut usize, plain_raw: &mut Vec<u8>| {
            let matched = if ascii {
                if needle_bytes.is_empty() {
                    true
                } else {
                    // Fast SIMD search directly on raw bytes first!
                    let raw_hit = if case_sensitive {
                        contains_bytes_exact(line, needle_bytes)
                    } else {
                        super::finder::find_ascii_ci(line, needle_bytes).is_some()
                    };
                    if raw_hit {
                        // Verify match isn't inside an ANSI escape sequence or altered by BS/CR.
                        let has_spec = line.iter().any(|&b| b == 0x1b || b == 0x08 || b == b'\r');
                        if !has_spec {
                            true
                        } else {
                            plain_bytes_into(line, plain_raw);
                            if case_sensitive {
                                contains_bytes_exact(plain_raw, needle_bytes)
                            } else {
                                super::finder::find_ascii_ci(plain_raw, needle_bytes).is_some()
                            }
                        }
                    } else if {
                        let mut may_split = false;
                        for (idx, &b) in line.iter().enumerate() {
                            if b == 0x08 || ((b == 0x1b || b == b'\r') && ends_with_needle_prefix(line, idx, needle_bytes, case_sensitive, &prefix_lut)) {
                                may_split = true;
                                break;
                            }
                        }
                        may_split
                    } {
                        // Rare case: backspace or an escape right after a needle prefix char.
                        plain_bytes_into(line, plain_raw);
                        if case_sensitive {
                            contains_bytes_exact(plain_raw, needle_bytes)
                        } else {
                            super::finder::find_ascii_ci(plain_raw, needle_bytes).is_some()
                        }
                    } else {
                        false
                    }
                }
            } else {
                let needs_strip = line.iter().any(|&b| b == 0x1b || b == 0x08 || b == b'\r');
                if !needs_strip {
                    if let Ok(s) = std::str::from_utf8(line) {
                        Self::keeps_prepared(s, &self.text, &needle_lower, case_sensitive, false)
                    } else {
                        plain_into(line, &mut plain_buf);
                        Self::keeps_prepared(&plain_buf, &self.text, &needle_lower, case_sensitive, false)
                    }
                } else {
                    plain_into(line, &mut plain_buf);
                    Self::keeps_prepared(&plain_buf, &self.text, &needle_lower, case_sensitive, false)
                }
            };
            if matched {
                out.extend_from_slice(line);
            } else {
                *hidden += 1;
            }
        };

        // Zero-copy fast path when no partial line is buffered from the previous chunk:
        // scan `body` directly and only copy the trailing incomplete line into `self.partial`.
        if self.partial.is_empty() {
            #[cfg(target_arch = "x86_64")]
            let pos = if ascii && !needle_bytes.is_empty() && body.len() >= 64 && has_avx2() {
                unsafe { filter_lines_ascii_avx2(body, needle_bytes, case_sensitive, &prefix_lut, &mut out, &mut self.hidden, &mut plain_raw) }
            } else {
                let mut pos = 0usize;
                while let Some(rel) = super::finder::find_byte_fast(&body[pos..], b'\n') {
                    let end = pos + rel + 1;
                    check_line(&body[pos..end], &mut out, &mut self.hidden, &mut plain_raw);
                    pos = end;
                }
                pos
            };
            #[cfg(not(target_arch = "x86_64"))]
            let pos = {
                let mut pos = 0usize;
                while let Some(rel) = super::finder::find_byte_fast(&body[pos..], b'\n') {
                    let end = pos + rel + 1;
                    check_line(&body[pos..end], &mut out, &mut self.hidden, &mut plain_raw);
                    pos = end;
                }
                pos
            };
            if pos < body.len() {
                self.partial.extend_from_slice(&body[pos..]);
            }
        } else {
            self.partial.extend_from_slice(body);
            #[cfg(target_arch = "x86_64")]
            let pos = if ascii && !needle_bytes.is_empty() && self.partial.len() >= 64 && has_avx2() {
                unsafe { filter_lines_ascii_avx2(&self.partial, needle_bytes, case_sensitive, &prefix_lut, &mut out, &mut self.hidden, &mut plain_raw) }
            } else {
                let mut pos = 0usize;
                while let Some(rel) = super::finder::find_byte_fast(&self.partial[pos..], b'\n') {
                    let end = pos + rel + 1;
                    check_line(&self.partial[pos..end], &mut out, &mut self.hidden, &mut plain_raw);
                    pos = end;
                }
                pos
            };
            #[cfg(not(target_arch = "x86_64"))]
            let pos = {
                let mut pos = 0usize;
                while let Some(rel) = super::finder::find_byte_fast(&self.partial[pos..], b'\n') {
                    let end = pos + rel + 1;
                    check_line(&self.partial[pos..end], &mut out, &mut self.hidden, &mut plain_raw);
                    pos = end;
                }
                pos
            };
            if pos > 0 {
                self.partial.drain(..pos);
            }
        }
        match tail {
            Some(tail) => {
                let held = std::mem::take(&mut self.partial);
                if !held.is_empty() {
                    let mut dummy_hidden = 0;
                    check_line(&held, &mut out, &mut dummy_hidden, &mut plain_raw);
                }
                out.extend_from_slice(tail);
                (out, true)
            }
            None => (out, false),
        }
    }
}

impl App {
    /// What a pane printed, through its filter and to its tee, before its
    /// terminal has it.
    pub(super) fn watch_output(&mut self, id: PaneId, bytes: Vec<u8>) -> Vec<u8> {
        let Some(p) = self.panes.get_mut(&id) else { return bytes };
        let Some(f) = &mut p.filter else { return bytes };
        let (shown, ended) = f.pass(&bytes);
        if ended {
            p.filter = None;
            p.full = true;
        }
        shown
    }

    /// /tee FILE: the running command's output written to the file as
    /// well, until it ends; at a prompt, the next command's. With --all,
    /// everything the pane prints, until stopped. With no file, a new one
    /// in /tmp/jot named for the command; with one going, it stops.
    #[allow(dead_code)] // parked with /tee
    pub(super) fn tee(&mut self, id: PaneId, arg: &str) {
        let mut words: Vec<&str> = arg.split_whitespace().collect();
        let all = words.iter().any(|w| *w == "--all");
        words.retain(|w| *w != "--all");
        let file = words.join(" ");
        if file.is_empty() && !all && self.panes.get(&id).is_some_and(|p| p.tee.is_some()) {
            return self.stop_tee(id);
        }
        let running = self.panes.get(&id).is_some_and(|p| !p.shell.at_prompt);
        let cwd = self.panes.get(&id).and_then(|p| p.pty.cwd()).unwrap_or_else(pty::home);
        let path = if file.is_empty() {
            self.tee_file(id)
        } else {
            let p = persist::expand(&file);
            if p.is_absolute() { p } else { cwd.join(p) }
        };
        // The session writes it; a file it cannot open comes back as an end.
        let armed = !all && !running;
        if let Some(p) = self.panes.get_mut(&id) {
            p.pty.mux.tee(p.pty.pane, crate::mux::TeeState { path: path.display().to_string(), lines: 0, all, armed });
            p.tee = Some(Tee { path, lines: 0, armed });
            p.full = true;
        }
        self.full = true;
        self.redraw();
    }

    /// A new file for a tee with none named: /tmp/jot/COMMAND-TIME.log,
    /// the command as the line has it, its first word.
    #[allow(dead_code)] // parked with /tee
    fn tee_file(&self, id: PaneId) -> PathBuf {
        let word = self
            .panes
            .get(&id)
            .and_then(|p| p.shell.line.clone().or_else(|| p.shell.running.as_ref().map(|r| r.2.clone())))
            .and_then(|l| l.split_whitespace().next().map(str::to_string))
            .map(|w| w.rsplit('/').next().unwrap_or(&w).chars().filter(|c| c.is_alphanumeric() || *c == '-' || *c == '_').collect::<String>())
            .filter(|w| !w.is_empty())
            .unwrap_or_else(|| "output".into());
        let stamp = unsafe {
            let t = libc::time(std::ptr::null_mut());
            let mut tm: libc::tm = std::mem::zeroed();
            if !libc::localtime_r(&t, &mut tm).is_null() {
                format!("{:04}{:02}{:02}-{:02}{:02}{:02}", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday, tm.tm_hour, tm.tm_min, tm.tm_sec)
            } else {
                String::new()
            }
        };
        std::env::temp_dir().join("jot").join(format!("{word}-{stamp}.log"))
    }

    /// A tee stopped: the session told, which says where it went when it
    /// has.
    pub(super) fn stop_tee(&mut self, id: PaneId) {
        if let Some(p) = self.panes.get(&id).filter(|p| p.tee.is_some()) {
            p.pty.mux.tee_stop(p.pty.pane);
        }
    }

    /// The session ended a tee: stopped, its command done, or the file
    /// failed. Where it went said, or why not.
    pub(super) fn tee_ended(&mut self, id: PaneId, lines: u64, error: String) {
        let Some(t) = self.panes.get_mut(&id).and_then(|p| p.tee.take()) else { return };
        if let Some(p) = self.panes.get_mut(&id) {
            p.full = true;
        }
        let path = persist::shorten(&t.path);
        if error.is_empty() {
            self.toast("Saved", &format!("{lines} lines · {path}"), None, Some(id));
        } else {
            self.toast("Tee stopped", &format!("{path}: {error}"), Some(0xE5484D), Some(id));
        }
        self.full = true;
        self.redraw();
    }

    /// How many lines a tee has written, as the session counts them.
    pub(super) fn tee_lines(&mut self, id: PaneId, lines: u64) {
        if let Some(p) = self.panes.get_mut(&id) {
            if let Some(t) = &mut p.tee {
                t.lines = lines as usize;
                t.armed = false;
                p.full = true;
                self.full = true;
                self.redraw();
            }
        }
    }

    /// /filter TEXT: only the running command's lines with the text in
    /// them shown, until it ends; at a prompt, the next command's.
    /// /filter alone: stopped.
    #[allow(dead_code)] // parked with /filter
    pub(super) fn filter(&mut self, id: PaneId, arg: &str) {
        let text = arg.trim();
        if text.is_empty() {
            return self.stop_filter(id);
        }
        let running = self.panes.get(&id).is_some_and(|p| !p.shell.at_prompt);
        if let Some(p) = self.panes.get_mut(&id) {
            p.filter = Some(Filter { text: text.to_string(), armed: !running, partial: Vec::new(), hidden: 0 });
            p.full = true;
        }
        self.full = true;
        self.redraw();
    }

    pub(super) fn stop_filter(&mut self, id: PaneId) {
        let Some(p) = self.panes.get_mut(&id) else { return };
        let Some(mut f) = p.filter.take() else { return };
        // What was held of a line goes on, matching or not, as the
        // filter is no more.
        let held = std::mem::take(&mut f.partial);
        if !held.is_empty() {
            p.term.write(&held);
        }
        p.full = true;
        self.full = true;
        self.redraw();
    }
}

/// A tag on a pane's caption that can be clicked.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tag {
    /// Typing into several panes: takes this one in or out.
    Multi,
    /// Writing to a file: stops it.
    Tee,
    /// The × on a TEE tag: stops it.
    TeeStop,
    /// Lines filtered: stops it.
    Filter,
    /// To be told when the command ends: no longer.
    Notify,
    /// The minimize button: the pane shrunk to a row.
    Minimize,
    /// A port its programs listen on, in its header: a click opens it.
    Port(u16),
    /// The one split button: along the pane's longer side; rested on, the
    /// rest (splitpop.rs).
    Split,
    /// The focus button: this pane alone, or all of them again.
    Focus,
    /// The close button: the pane closed, its terminal running on.
    Close,
    /// Its project's badge: the projects, to put the pane in another.
    Project,
    /// By its ×: the pane's ⋮ menu, all it can do (G1).
    PaneCog,
    /// Beside the running command (not part of it): the pane's commands
    /// listed (histpop.rs).
    History,
    /// A pane shown for a look (draft.rs): kept, its workspace saved so.
    Keep,
    /// The command running, in its header: its command line opened, or
    /// its hidden row shown again (jobrow.rs).
    Job,
    /// The bell beside a running command's clock, on the pointer or while
    /// armed: told when it ends (one click), or no longer.
    Bell,
    /// Beside the running command's clock: Ctrl C to it (Shift: killed), the
    /// job row's Stop now in the header.
    Stop,
}

impl App {
    /// /notify: told when the pane's command ends, or its next one if none
    /// is running; or not, any more.
    pub(super) fn set_notify(&mut self, id: PaneId, on: bool) {
        if let Some(p) = self.panes.get_mut(&id) {
            p.shell.notify = on;
            p.full = true;
        }
        self.full = true;
        self.redraw();
    }
}

#[cfg(test)]
mod filter_tests {
    use super::*;

    #[test]
    fn avx2_filter_matches_split_ansi_backspaces_and_escape_false_positives() {
        let mut input = Vec::new();
        // Normal match
        input.extend_from_slice(b"\x1b[31mERROR\x1b[0m: disk full on /dev/nvme0n1p1 with lots of extra padding text here\n");
        // Non-match whose word before ESC ends with 'O' (which is inside "error")
        input.extend_from_slice(b"\x1b[32mINFO\x1b[0m  normal heartbeat ok latency=0.4ms seq=123456789012345678901234\n");
        // Match split right across an ANSI SGR sequence!
        input.extend_from_slice(b"\x1b[33mERR\x1b[0m\x1b[1mOR\x1b[0m split across escape sequence with padding to exceed 64 bytes!!\n");
        // Match created by backspace deleting a typo
        input.extend_from_slice(b"line with erx\x08ror created via backspace and extra padding to exceed 64 bytes!!\n");
        // False positive inside ANSI escape sequence (needle "31m" must NOT match \x1b[31m)
        input.extend_from_slice(b"\x1b[31mhello world without the code in visible text and extra padding bytes\x1b[0m\n");

        let mut f = Filter::new_active("error");
        let (out, ended) = f.pass(&input);
        assert!(!ended);
        let text = String::from_utf8_lossy(&out);
        assert_eq!(text.lines().count(), 3, "got:\n{text}");
        assert_eq!(f.hidden, 2);

        let mut f2 = Filter::new_active("31m");
        let (out2, _) = f2.pass(&input);
        assert!(out2.is_empty(), "must not match ANSI code 31m inside escape: {:?}", String::from_utf8_lossy(&out2));
    }
}
