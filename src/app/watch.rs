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
    // Precomputed pattern tables + reusable scratch buffers (computed once per filter,
    // not rebuilt on every 4 KB chunk).
    case_sensitive: bool,
    ascii: bool,
    needle_lower: String,
    prefix_lut: [bool; 128],
    #[cfg(target_arch = "x86_64")]
    prefix_mask: [u64; 128],
    #[cfg(target_arch = "x86_64")]
    simd_ok: bool,
    #[cfg(target_arch = "x86_64")]
    simd_delta: usize,
    #[cfg(target_arch = "x86_64")]
    simd_first: u8,
    #[cfg(target_arch = "x86_64")]
    simd_second: u8,
    plain_buf: String,
    plain_raw: Vec<u8>,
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

/// Single-entry streaming AVX2 line filter for ASCII needles (length 1..=64 without
/// `\n`/`\r`/`0x1b`/`0x08`): fuses `\n` line splitting, 2-byte rarest-anchor needle search,
/// `0x1b`/`0x08`/`\r` escape-split detection (via 64-bit `prefix_mask`), and optional
/// `\x1b]133;D` command-end detection into ONE single pass over memory.
/// Returns `(consumed_bytes, optional_end_mark_offset)`.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
#[allow(clippy::too_many_arguments)]
unsafe fn filter_lines_ascii_avx2(
    data: &[u8],
    needle: &[u8],
    case_sensitive: bool,
    delta: usize,
    first: u8,
    second: u8,
    prefix_mask: &[u64; 128],
    check_end_mark: bool,
    out: &mut Vec<u8>,
    hidden: &mut usize,
    plain_raw: &mut Vec<u8>,
) -> (usize, Option<usize>) {
    use std::arch::x86_64::*;
    let len = data.len();
    let base = data.as_ptr();
    let nlen = needle.len();
    let v_nl = _mm256_set1_epi8(b'\n' as i8);
    let v_esc = _mm256_set1_epi8(0x1b);
    let v_bs = _mm256_set1_epi8(0x08);
    let v_cr = _mm256_set1_epi8(b'\r' as i8);
    let v_rb = _mm256_set1_epi8(b']' as i8);
    let v_first = _mm256_set1_epi8(first as i8);
    let v_second = _mm256_set1_epi8(second as i8);
    let v_mask_f = _mm256_set1_epi8(if !case_sensitive && first.is_ascii_lowercase() { 0x20 } else { 0x00 });
    let v_mask_s = _mm256_set1_epi8(if !case_sensitive && second.is_ascii_lowercase() { 0x20 } else { 0x00 });

    #[inline(always)]
    unsafe fn verify_hits(
        data: &[u8],
        base_i: usize,
        mut bits: u32,
        needle: &[u8],
        nlen: usize,
        case_sensitive: bool,
    ) -> bool {
        if nlen <= 2 {
            return bits != 0;
        }
        while bits != 0 {
            let at = base_i + bits.trailing_zeros() as usize;
            let ok = if case_sensitive {
                &data[at + 1..at + nlen] == &needle[1..nlen]
            } else {
                data[at + 1..at + nlen].eq_ignore_ascii_case(&needle[1..nlen])
            };
            if ok {
                return true;
            }
            bits &= bits - 1;
        }
        false
    }

    #[inline(always)]
    unsafe fn check_split_er(
        base: *const u8,
        line_start: usize,
        base_i: usize,
        mut bits: u32,
        nlen: usize,
        prefix_mask: &[u64; 128],
    ) -> bool {
        if nlen <= 1 {
            return false;
        }
        while bits != 0 {
            let at = base_i + bits.trailing_zeros() as usize;
            if ends_with_needle_prefix_mask(base, line_start, at, nlen, prefix_mask) {
                return true;
            }
            bits &= bits - 1;
        }
        false
    }

    let mut line_start = 0usize;
    let mut line_raw_hit = false;
    let mut line_has_spec = false;
    let mut line_may_split = false;
    let mut prev_esc: u32 = 0;
    // Bit 0 = whether the byte immediately before `i` was `\n` (or start-of-buffer).
    let mut prev_nl: u32 = 1;

    let mut i = 0usize;
    let limit = len.saturating_sub(nlen - 1);
    while i + 32 <= limit {
        let v = _mm256_loadu_si256(base.add(i) as *const __m256i);
        let eq_nl = _mm256_cmpeq_epi8(v, v_nl);
        let eq_esc = _mm256_cmpeq_epi8(v, v_esc);
        let eq_bs = _mm256_cmpeq_epi8(v, v_bs);
        let eq_cr = _mm256_cmpeq_epi8(v, v_cr);
        let cf = _mm256_cmpeq_epi8(_mm256_or_si256(v, v_mask_f), v_first);
        let eq_hit = if delta == 0 {
            cf
        } else {
            let v2 = _mm256_loadu_si256(base.add(i + delta) as *const __m256i);
            let cs = _mm256_cmpeq_epi8(_mm256_or_si256(v2, v_mask_s), v_second);
            _mm256_and_si256(cf, cs)
        };

        let m_nl = _mm256_movemask_epi8(eq_nl) as u32;
        let m_esc = _mm256_movemask_epi8(eq_esc) as u32;
        if check_end_mark {
            let m_rb = _mm256_movemask_epi8(_mm256_cmpeq_epi8(v, v_rb)) as u32;
            let osc_any = (m_esc & (m_rb >> 1)) | (prev_esc & (m_rb & 1));
            if osc_any != 0 {
                if prev_esc != 0 && (m_rb & 1) != 0 {
                    let at = i - 1;
                    if at + 7 <= len && &data[at..at + 7] == b"\x1b]133;D" {
                        return (line_start, Some(at));
                    }
                }
                let mut osc = m_esc & (m_rb >> 1);
                while osc != 0 {
                    let at = i + osc.trailing_zeros() as usize;
                    if at + 7 <= len && &data[at..at + 7] == b"\x1b]133;D" {
                        return (line_start, Some(at));
                    }
                    osc &= osc - 1;
                }
            }
            prev_esc = m_esc >> 31;
        }

        // Combine rare events (needle candidate, backspace, CR) into ONE highly-predictable vptest:
        // skips 3 vpmovmskb instructions on ~98% of chunks with zero branch mispredictions!
        let eq_rare = _mm256_or_si256(_mm256_or_si256(eq_hit, eq_bs), eq_cr);
        let (m_hit, m_bs, m_er) = if _mm256_testz_si256(eq_rare, eq_rare) != 0 {
            (0u32, 0u32, m_esc)
        } else {
            let mh = _mm256_movemask_epi8(eq_hit) as u32;
            let mb = _mm256_movemask_epi8(eq_bs) as u32;
            let mc = _mm256_movemask_epi8(eq_cr) as u32;
            (mh, mb, m_esc | mc)
        };

        // Escapes/CRs at column 0 (immediately after `\n` or buffer start) can never split a needle.
        let m_er_split = m_er & !((m_nl << 1) | prev_nl);

        if m_nl == 0 {
            if (m_er | m_bs) != 0 {
                line_has_spec = true;
            }
            if !line_raw_hit && m_hit != 0 && verify_hits(data, i, m_hit, needle, nlen, case_sensitive) {
                line_raw_hit = true;
            }
            if !line_raw_hit && !line_may_split {
                if m_bs != 0 || (m_er_split != 0 && check_split_er(base, line_start, i, m_er_split, nlen, prefix_mask)) {
                    line_may_split = true;
                }
            }
            prev_nl = 0;
            i += 32;
            continue;
        }

        // Bulk non-matching chunk fast path: when neither the ongoing line nor this chunk
        // can possibly match, count all completed lines via `popcnt` and skip per-line splitting!
        if !line_raw_hit
            && !line_may_split
            && m_hit == 0
            && m_bs == 0
            && (m_er_split == 0 || !check_split_er(base, line_start, i, m_er_split, nlen, prefix_mask))
        {
            *hidden += m_nl.count_ones() as usize;
            let last_nl = 31 - m_nl.leading_zeros() as usize;
            line_start = i + last_nl + 1;
            let tail_mask = u32::MAX.checked_shl((last_nl + 1) as u32).unwrap_or(0);
            line_has_spec = (m_er & tail_mask) != 0;
            prev_nl = m_nl >> 31;
            i += 32;
            continue;
        }

        // One or more '\n' line endings inside a potentially matching 32-byte chunk.
        let mut sub = 0usize;
        let mut nl_rem = m_nl;
        while nl_rem != 0 {
            let nl_bit = nl_rem.trailing_zeros() as usize;
            let seg_mask = (u32::MAX >> (31 - nl_bit)) & (u32::MAX << sub);
            let seg_er = m_er & seg_mask;
            let seg_er_split = m_er_split & seg_mask;
            let seg_bs = m_bs & seg_mask;
            if (seg_er | seg_bs) != 0 {
                line_has_spec = true;
            }
            if !line_raw_hit {
                let seg_hit = m_hit & seg_mask;
                if seg_hit != 0 && verify_hits(data, i, seg_hit, needle, nlen, case_sensitive) {
                    line_raw_hit = true;
                }
            }
            if !line_raw_hit && !line_may_split {
                if seg_bs != 0 || (seg_er_split != 0 && check_split_er(base, line_start, i, seg_er_split, nlen, prefix_mask)) {
                    line_may_split = true;
                }
            }

            let line_end = i + nl_bit + 1;
            let line = &data[line_start..line_end];
            let matched = if line_raw_hit {
                if !line_has_spec {
                    true
                } else {
                    plain_bytes_into(line, plain_raw);
                    if case_sensitive {
                        contains_bytes_exact(plain_raw, needle)
                    } else {
                        super::finder::find_ascii_ci(plain_raw, needle).is_some()
                    }
                }
            } else if line_may_split {
                plain_bytes_into(line, plain_raw);
                if case_sensitive {
                    contains_bytes_exact(plain_raw, needle)
                } else {
                    super::finder::find_ascii_ci(plain_raw, needle).is_some()
                }
            } else {
                false
            };

            if matched {
                out.extend_from_slice(line);
            } else {
                *hidden += 1;
            }

            line_start = line_end;
            line_raw_hit = false;
            line_has_spec = false;
            line_may_split = false;
            sub = nl_bit + 1;
            nl_rem &= nl_rem - 1;
        }

        if sub < 32 {
            let seg_mask = u32::MAX << sub;
            let seg_er = m_er & seg_mask;
            let seg_er_split = m_er_split & seg_mask;
            let seg_bs = m_bs & seg_mask;
            if (seg_er | seg_bs) != 0 {
                line_has_spec = true;
            }
            let seg_hit = m_hit & seg_mask;
            if seg_hit != 0 && verify_hits(data, i, seg_hit, needle, nlen, case_sensitive) {
                line_raw_hit = true;
            }
            if !line_raw_hit {
                if seg_bs != 0 || (seg_er_split != 0 && check_split_er(base, line_start, i, seg_er_split, nlen, prefix_mask)) {
                    line_may_split = true;
                }
            }
        }

        prev_nl = m_nl >> 31;
        i += 32;
    }

    if check_end_mark {
        let tail_start = i.saturating_sub(1);
        if let Some(rel) = mark(&data[tail_start..], b"\x1b]133;D") {
            return (line_start, Some(tail_start + rel));
        }
    }
    (line_start, None)
}

/// Bit-parallel prefix suffix check for `1 < nlen <= 64`: returns true iff
/// `data[line_start..at]` ends with a non-empty prefix `needle[..k]` (`1 <= k < nlen`).
/// Rejects non-matching bytes (like `'O'` in `"INFO\x1b[0m"` for `"error"`) in 1-2 table lookups.
#[cfg(target_arch = "x86_64")]
#[inline(always)]
unsafe fn ends_with_needle_prefix_mask(
    base: *const u8,
    line_start: usize,
    at: usize,
    nlen: usize,
    prefix_mask: &[u64; 128],
) -> bool {
    let rel = at - line_start;
    if rel == 0 {
        return false;
    }
    let b1 = *base.add(at - 1);
    if b1 >= 128 {
        return false;
    }
    let mut m = *prefix_mask.get_unchecked(b1 as usize);
    if m == 0 {
        return false;
    }
    if (m & 1) != 0 {
        return true;
    }
    let max_step = rel.min(nlen - 1);
    let mut step = 2usize;
    while step <= max_step {
        let bp = *base.add(at - step);
        if bp >= 128 {
            return false;
        }
        m &= *prefix_mask.get_unchecked(bp as usize) << (step - 1);
        if m == 0 {
            return false;
        }
        if (m & (1u64 << (step - 1))) != 0 {
            return true;
        }
        step += 1;
    }
    false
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
    pub(crate) fn new(text: &str, armed: bool) -> Self {
        let case_sensitive = text.chars().any(char::is_uppercase);
        let ascii = text.is_ascii();
        let needle_lower = if case_sensitive { String::new() } else { text.to_lowercase() };
        let needle_bytes = if case_sensitive { text.as_bytes() } else { needle_lower.as_bytes() };
        let mut prefix_lut = [false; 128];
        #[cfg(target_arch = "x86_64")]
        let mut prefix_mask = [0u64; 128];
        if ascii && needle_bytes.len() > 1 {
            for (idx, &b) in needle_bytes[..needle_bytes.len() - 1].iter().enumerate() {
                // Only the x86_64 mask needs where it is (an ARM build, a phone).
                #[cfg(not(target_arch = "x86_64"))]
                let _ = idx;
                if case_sensitive {
                    prefix_lut[b as usize] = true;
                    #[cfg(target_arch = "x86_64")]
                    if idx < 64 {
                        prefix_mask[b as usize] |= 1u64 << idx;
                    }
                } else {
                    let lo = b.to_ascii_lowercase() as usize;
                    let up = b.to_ascii_uppercase() as usize;
                    prefix_lut[lo] = true;
                    prefix_lut[up] = true;
                    #[cfg(target_arch = "x86_64")]
                    if idx < 64 {
                        let bit = 1u64 << idx;
                        prefix_mask[lo] |= bit;
                        prefix_mask[up] |= bit;
                    }
                }
            }
        }
        #[cfg(target_arch = "x86_64")]
        let simd_ok = ascii
            && !needle_bytes.is_empty()
            && needle_bytes.len() <= 64
            && !needle_bytes.iter().any(|&b| b == b'\n' || b == 0x1b || b == 0x08 || b == b'\r')
            && has_avx2();
        #[cfg(target_arch = "x86_64")]
        let (simd_delta, simd_first, simd_second) = if simd_ok {
            let nlen = needle_bytes.len();
            let delta = if nlen <= 1 {
                0usize
            } else {
                const RANK: [u8; 26] = [
                    2, 16, 12, 10, 0, 15, 14, 7, 4, 24, 19, 11, 13, 5, 3, 17, 25, 8, 6, 1, 9, 21, 18, 22, 20, 23,
                ];
                let byte_rarity = |b: u8| -> u8 {
                    let lb = b.to_ascii_lowercase();
                    if lb.is_ascii_lowercase() {
                        RANK[(lb - b'a') as usize]
                    } else if lb == b' ' {
                        0
                    } else if lb.is_ascii_digit() {
                        12
                    } else {
                        26
                    }
                };
                let mut best_idx = nlen - 1;
                let mut best_score = byte_rarity(needle_bytes[best_idx]);
                for idx in 1..nlen - 1 {
                    let s = byte_rarity(needle_bytes[idx]);
                    if s > best_score {
                        best_score = s;
                        best_idx = idx;
                    }
                }
                best_idx
            };
            let f = if case_sensitive { needle_bytes[0] } else { needle_bytes[0].to_ascii_lowercase() };
            let s = if case_sensitive { needle_bytes[delta] } else { needle_bytes[delta].to_ascii_lowercase() };
            (delta, f, s)
        } else {
            (0, 0, 0)
        };
        Self {
            text: text.to_string(),
            armed,
            partial: Vec::new(),
            hidden: 0,
            case_sensitive,
            ascii,
            needle_lower,
            prefix_lut,
            #[cfg(target_arch = "x86_64")]
            prefix_mask,
            #[cfg(target_arch = "x86_64")]
            simd_ok,
            #[cfg(target_arch = "x86_64")]
            simd_delta,
            #[cfg(target_arch = "x86_64")]
            simd_first,
            #[cfg(target_arch = "x86_64")]
            simd_second,
            plain_buf: String::new(),
            plain_raw: Vec::new(),
        }
    }

    #[cfg(test)]
    pub(crate) fn new_active(text: &str) -> Self {
        Self::new(text, false)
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
        let case_sensitive = self.case_sensitive;
        let ascii = self.ascii;
        let needle_bytes = if case_sensitive { self.text.as_bytes() } else { self.needle_lower.as_bytes() };
        let prefix_lut = &self.prefix_lut;
        #[cfg(target_arch = "x86_64")]
        let prefix_mask = &self.prefix_mask;
        #[cfg(target_arch = "x86_64")]
        let simd_ok = self.simd_ok;
        #[cfg(target_arch = "x86_64")]
        let (simd_delta, simd_first, simd_second) = (self.simd_delta, self.simd_first, self.simd_second);
        let text_ref = &self.text;
        let needle_lower_ref = &self.needle_lower;
        let plain_buf = &mut self.plain_buf;
        let plain_raw = &mut self.plain_raw;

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
                            if b == 0x08 || ((b == 0x1b || b == b'\r') && ends_with_needle_prefix(line, idx, needle_bytes, case_sensitive, prefix_lut)) {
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
                        Self::keeps_prepared(s, text_ref, needle_lower_ref, case_sensitive, false)
                    } else {
                        plain_into(line, plain_buf);
                        Self::keeps_prepared(plain_buf, text_ref, needle_lower_ref, case_sensitive, false)
                    }
                } else {
                    plain_into(line, plain_buf);
                    Self::keeps_prepared(plain_buf, text_ref, needle_lower_ref, case_sensitive, false)
                }
            };
            if matched {
                out.extend_from_slice(line);
            } else {
                *hidden += 1;
            }
        };

        // Zero-copy single-pass fast path when no partial line is buffered: fuses
        // `\x1b]133;D` detection, `\n` splitting, needle matching, and escape-split checking!
        let tail = if self.partial.is_empty() {
            #[cfg(target_arch = "x86_64")]
            let (body, tail, mut pos) = if simd_ok && rest.len() >= 64 {
                let (consumed, end_at) = unsafe {
                    filter_lines_ascii_avx2(rest, needle_bytes, case_sensitive, simd_delta, simd_first, simd_second, prefix_mask, true, &mut out, &mut self.hidden, plain_raw)
                };
                match end_at {
                    Some(at) => (&rest[..at], Some(&rest[at..]), consumed),
                    None => (rest, None, consumed),
                }
            } else {
                match mark(rest, b"\x1b]133;D") {
                    Some(at) => (&rest[..at], Some(&rest[at..]), 0),
                    None => (rest, None, 0),
                }
            };
            #[cfg(not(target_arch = "x86_64"))]
            let (body, tail, mut pos) = match mark(rest, b"\x1b]133;D") {
                Some(at) => (&rest[..at], Some(&rest[at..]), 0),
                None => (rest, None, 0),
            };
            while let Some(rel) = super::finder::find_byte_fast(&body[pos..], b'\n') {
                let end = pos + rel + 1;
                check_line(&body[pos..end], &mut out, &mut self.hidden, plain_raw);
                pos = end;
            }
            if pos < body.len() {
                self.partial.extend_from_slice(&body[pos..]);
            }
            tail
        } else {
            let (body, tail) = match mark(rest, b"\x1b]133;D") {
                Some(at) => (&rest[..at], Some(&rest[at..])),
                None => (rest, None),
            };
            self.partial.extend_from_slice(body);
            #[cfg(target_arch = "x86_64")]
            let mut pos = if simd_ok && self.partial.len() >= 64 {
                unsafe {
                    filter_lines_ascii_avx2(&self.partial, needle_bytes, case_sensitive, simd_delta, simd_first, simd_second, prefix_mask, false, &mut out, &mut self.hidden, plain_raw).0
                }
            } else {
                0
            };
            #[cfg(not(target_arch = "x86_64"))]
            let mut pos = 0;
            while let Some(rel) = super::finder::find_byte_fast(&self.partial[pos..], b'\n') {
                let end = pos + rel + 1;
                check_line(&self.partial[pos..end], &mut out, &mut self.hidden, plain_raw);
                pos = end;
            }
            if pos > 0 {
                self.partial.drain(..pos);
            }
            tail
        };
        match tail {
            Some(tail) => {
                let held = std::mem::take(&mut self.partial);
                if !held.is_empty() {
                    let mut dummy_hidden = 0;
                    check_line(&held, &mut out, &mut dummy_hidden, plain_raw);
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
            p.filter = Some(Filter::new(text, !running));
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
    /// The roamer's pin: its sides, Float, Put away.
    Pin,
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
    /// Its own text size (+2), not the window's: a click gives it the
    /// window's again (textsize.rs).
    TextSize,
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
