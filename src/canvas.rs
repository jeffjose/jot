//! The window's pixels, kept between frames so a frame only draws what
//! changed: 0x00RRGGBB, a row after another. Drawing can be kept inside a
//! rectangle, as a page that scrolls is.

use crate::font::{Glyph, UiFont};
use crate::layout::Rect;

const SOLID_CACHE_SETS: usize = 2048;
const SOLID_CACHE_MASK: usize = SOLID_CACHE_SETS - 1;
/// Maximum flat pixel arena capacity (2M u32 = 8 MB) before resetting the slab.
const SOLID_SLAB_MAX: usize = 2 * 1024 * 1024;

#[derive(Clone, Copy, Default, Debug)]
struct SolidGlyphSlot {
    cov_ptr: usize,
    /// `[0..24] fg`, `[24..48] bg`, `[48] lcd`, `[49..64] font_gen & 0x7FFF`.
    /// Packs `font_gen` into the unused top 15 bits so mixed per-pane font sizes
    /// coexist in the cache with zero resets and zero extra comparisons/hashing.
    fg_bg: u64,
    /// `[0..31]` slab offset; bit 31 on `ways[0]` holds the 2-way LRU victim bit.
    offset: u32,
    cov_len: u32,
}

/// 64-byte cache-line-aligned 2-way set (fits cleanly in 1 cache line, zero split loads).
#[repr(C, align(64))]
#[derive(Clone, Copy, Default, Debug)]
struct SolidGlyphSet {
    ways: [SolidGlyphSlot; 2],
}

struct SolidGlyphCache {
    sets: Box<[SolidGlyphSet; SOLID_CACHE_SETS]>,
    slab: Vec<u32>,
}

impl SolidGlyphCache {
    fn new() -> Self {
        let sets: Box<[SolidGlyphSet; SOLID_CACHE_SETS]> = vec![SolidGlyphSet::default(); SOLID_CACHE_SETS]
            .into_boxed_slice()
            .try_into()
            .unwrap();
        Self {
            sets,
            slab: Vec::with_capacity(64 * 1024),
        }
    }

    fn reset(&mut self) {
        self.sets.fill(SolidGlyphSet::default());
        self.slab.clear();
    }
}

#[inline(always)]
fn solid_glyph_set(cov_ptr: usize, fg_bg: u64) -> usize {
    let h = (cov_ptr as u64).wrapping_mul(0x517C_C1B7_2722_0A95) ^ fg_bg.rotate_left(19);
    let h = h.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    ((h >> 53) as usize) & SOLID_CACHE_MASK
}

pub struct Canvas {
    pub pixels: Vec<u32>,
    pub width: i32,
    pub height: i32,
    /// Nothing is drawn outside this, when set.
    pub clip: Option<Rect>,
    /// Last `(fg, bg, text_l, is_light)` luminance check cached across adjacent glyphs.
    last_luma: (u32, u32, f32, bool),
    /// Direct-mapped flat-slab cache of pre-blended solid-background terminal glyphs.
    solid_cache: Option<Box<SolidGlyphCache>>,
}

#[inline(always)]
fn div255(x: u32) -> u32 {
    let t = x + 128;
    (t + (t >> 8)) >> 8
}

#[inline(always)]
fn blend(dst: u32, src: u32, a: u32) -> u32 {
    if a >= 255 {
        return src;
    }
    if a == 0 {
        return dst;
    }
    let inv = 255 - a;
    let rb = (src & 0x00FF_00FF) * a + (dst & 0x00FF_00FF) * inv + 0x0080_0080;
    let rb = ((rb + ((rb >> 8) & 0x00FF_00FF)) >> 8) & 0x00FF_00FF;
    let g = ((src >> 8) & 0xFF) * a + ((dst >> 8) & 0xFF) * inv + 128;
    let g = ((g + (g >> 8)) >> 8) << 8;
    rb | g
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

/// Fast integer luminance approximation? No — exact cached WCAG luminance using
/// a static LUT initialized once. Avoids OnceLock overhead in hot glyph loops.
#[inline(always)]
fn text_lift_fast() -> &'static [u8; 256] {
    text_lift()
}

/// Fast luminance without extra closures.
#[inline(always)]
fn luminance_fast(lin: &[u16; 256], c: u32) -> f32 {
    let r = lin[((c >> 16) & 0xff) as usize] as f32;
    let g = lin[((c >> 8) & 0xff) as usize] as f32;
    let b = lin[(c & 0xff) as usize] as f32;
    // Scaled by 4095.0; comparisons `text_l > luminance_fast(lin, bg)` are invariant.
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

/// Fast AVX2 fill for contiguous `u32` spans. When `stream` is true (huge 4K
/// buffers exceeding L3 cache), uses non-temporal streaming stores (`vmovntdq`)
/// to avoid DRAM Read-For-Ownership traffic and L3 cache eviction.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn fill_u32_avx2(dst: &mut [u32], color: u32, stream: bool) {
    use std::arch::x86_64::*;
    let len = dst.len();
    let ptr = dst.as_mut_ptr();
    let v = _mm256_set1_epi32(color as i32);
    let mut i = 0usize;

    if stream {
        while i < len && ((ptr.add(i) as usize) & 31) != 0 {
            *ptr.add(i) = color;
            i += 1;
        }
        while i + 32 <= len {
            _mm256_stream_si256(ptr.add(i) as *mut __m256i, v);
            _mm256_stream_si256(ptr.add(i + 8) as *mut __m256i, v);
            _mm256_stream_si256(ptr.add(i + 16) as *mut __m256i, v);
            _mm256_stream_si256(ptr.add(i + 24) as *mut __m256i, v);
            i += 32;
        }
        while i + 8 <= len {
            _mm256_stream_si256(ptr.add(i) as *mut __m256i, v);
            i += 8;
        }
        _mm_sfence();
        while i < len {
            *ptr.add(i) = color;
            i += 1;
        }
        return;
    }

    while i + 32 <= len {
        _mm256_storeu_si256(ptr.add(i) as *mut __m256i, v);
        _mm256_storeu_si256(ptr.add(i + 8) as *mut __m256i, v);
        _mm256_storeu_si256(ptr.add(i + 16) as *mut __m256i, v);
        _mm256_storeu_si256(ptr.add(i + 24) as *mut __m256i, v);
        i += 32;
    }
    while i + 8 <= len {
        _mm256_storeu_si256(ptr.add(i) as *mut __m256i, v);
        i += 8;
    }
    while i < len {
        *ptr.add(i) = color;
        i += 1;
    }
}

#[cfg(target_arch = "aarch64")]
#[inline]
unsafe fn fill_u32_neon(dst: &mut [u32], color: u32) {
    use std::arch::aarch64::*;
    let len = dst.len();
    let ptr = dst.as_mut_ptr();
    let v = vdupq_n_u32(color);
    let mut i = 0usize;
    while i + 16 <= len {
        vst1q_u32(ptr.add(i), v);
        vst1q_u32(ptr.add(i + 4), v);
        vst1q_u32(ptr.add(i + 8), v);
        vst1q_u32(ptr.add(i + 12), v);
        i += 16;
    }
    while i + 4 <= len {
        vst1q_u32(ptr.add(i), v);
        i += 4;
    }
    while i < len {
        *ptr.add(i) = color;
        i += 1;
    }
}

#[inline(always)]
fn fill_u32_single(dst: &mut [u32], color: u32, stream: bool) {
    #[cfg(target_arch = "x86_64")]
    if dst.len() >= 32 && has_avx2() {
        unsafe { fill_u32_avx2(dst, color, stream) };
        return;
    }
    #[cfg(target_arch = "aarch64")]
    if dst.len() >= 16 {
        let _ = stream;
        unsafe { fill_u32_neon(dst, color) };
        return;
    }
    let _ = stream;
    dst.fill(color);
}

/// Lightweight lazily-spawned worker pool for multi-megapixel full-screen canvas
/// clears and vertical scrolls (>= 2–4 MB). Workers spin briefly (~250 us) for
/// back-to-back frames, then sleep on a `Condvar` (0% idle CPU). 100% portable std Rust.
#[derive(Clone, Copy)]
enum PoolJob {
    Fill {
        ptr: usize,
        len: usize,
        color: u32,
        stream: bool,
        n_threads: usize,
    },
    /// Parallel row-striped rectangle fill for partial-width multi-megapixel clears
    /// (e.g. 4K pane with sidebar open or split panes).
    FillRect {
        ptr: usize,
        stride: usize,
        x0: usize,
        span: usize,
        y0: usize,
        y1: usize,
        color: u32,
        stream: bool,
        n_threads: usize,
    },
    /// Column-striped vertical scroll: each thread owns a disjoint horizontal
    /// slice of columns `[col0..col1)` across all rows, making parallel in-place
    /// scrolling 100% race-free for ANY vertical shift `dy` (even `dy = ±1`).
    Scroll {
        ptr: usize,
        stride: usize,
        x0: usize,
        w: usize,
        y0: usize,
        y1: usize,
        dy: i32,
        stream: bool,
        n_threads: usize,
    },
    /// Batch of disjoint rectangles filled in parallel (e.g. `fill_except` on 4K multi-pane layouts).
    FillRects {
        ptr: usize,
        stride: usize,
        rects_ptr: usize,
        rects_len: usize,
        color: u32,
        stream: bool,
        n_threads: usize,
    },
    /// Parallel row-striped scaled picture blit (`Canvas::picture` >= 500k px).
    #[cfg(target_arch = "x86_64")]
    PictureScaled {
        dst_ptr: usize,
        dst_len: usize,
        width: usize,
        src_ptr: usize,
        src_len: usize,
        pw_usize: usize,
        src_y: u32,
        dest_y: i32,
        sh: i64,
        dh: i64,
        x0: i32,
        y0: i32,
        y1: i32,
        sx_ptr: usize,
        sx_len: usize,
        rel_ptr: usize,
        rel_len: usize,
        upscaling: bool,
        n_threads: usize,
    },
}

/// Single-entry AVX2 2D rectangle fill (1 AVX2 entry / 1 `vzeroupper` for all rows).
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
#[allow(clippy::too_many_arguments)]
unsafe fn fill_rect_avx2(base: *mut u32, stride: usize, x0: usize, span: usize, y0: usize, y1: usize, color: u32, stream: bool) {
    use std::arch::x86_64::*;
    let v = _mm256_set1_epi32(color as i32);
    for y in y0..y1 {
        let ptr = base.add(y * stride + x0);
        let mut i = 0usize;
        if stream {
            while i < span && ((ptr.add(i) as usize) & 31) != 0 {
                *ptr.add(i) = color;
                i += 1;
            }
            while i + 32 <= span {
                _mm256_stream_si256(ptr.add(i) as *mut __m256i, v);
                _mm256_stream_si256(ptr.add(i + 8) as *mut __m256i, v);
                _mm256_stream_si256(ptr.add(i + 16) as *mut __m256i, v);
                _mm256_stream_si256(ptr.add(i + 24) as *mut __m256i, v);
                i += 32;
            }
            while i + 8 <= span {
                _mm256_stream_si256(ptr.add(i) as *mut __m256i, v);
                i += 8;
            }
            while i < span {
                *ptr.add(i) = color;
                i += 1;
            }
        } else {
            while i + 32 <= span {
                _mm256_storeu_si256(ptr.add(i) as *mut __m256i, v);
                _mm256_storeu_si256(ptr.add(i + 8) as *mut __m256i, v);
                _mm256_storeu_si256(ptr.add(i + 16) as *mut __m256i, v);
                _mm256_storeu_si256(ptr.add(i + 24) as *mut __m256i, v);
                i += 32;
            }
            while i + 8 <= span {
                _mm256_storeu_si256(ptr.add(i) as *mut __m256i, v);
                i += 8;
            }
            while i < span {
                *ptr.add(i) = color;
                i += 1;
            }
        }
    }
    if stream {
        _mm_sfence();
    }
}

/// Fast AVX2 copy for a single horizontal row segment (uses non-temporal stores
/// when `stream` is true on huge 4K scrolls to avoid DRAM RFO write-allocate).
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn copy_u32_span_avx2(src: *const u32, dst: *mut u32, len: usize, stream: bool) {
    use std::arch::x86_64::*;
    let mut i = 0usize;
    if stream {
        while i < len && ((dst.add(i) as usize) & 31) != 0 {
            *dst.add(i) = *src.add(i);
            i += 1;
        }
        while i + 32 <= len {
            let v0 = _mm256_loadu_si256(src.add(i) as *const __m256i);
            let v1 = _mm256_loadu_si256(src.add(i + 8) as *const __m256i);
            let v2 = _mm256_loadu_si256(src.add(i + 16) as *const __m256i);
            let v3 = _mm256_loadu_si256(src.add(i + 24) as *const __m256i);
            _mm256_stream_si256(dst.add(i) as *mut __m256i, v0);
            _mm256_stream_si256(dst.add(i + 8) as *mut __m256i, v1);
            _mm256_stream_si256(dst.add(i + 16) as *mut __m256i, v2);
            _mm256_stream_si256(dst.add(i + 24) as *mut __m256i, v3);
            i += 32;
        }
        while i + 8 <= len {
            let v = _mm256_loadu_si256(src.add(i) as *const __m256i);
            _mm256_stream_si256(dst.add(i) as *mut __m256i, v);
            i += 8;
        }
        while i < len {
            *dst.add(i) = *src.add(i);
            i += 1;
        }
        return;
    }
    while i + 32 <= len {
        let v0 = _mm256_loadu_si256(src.add(i) as *const __m256i);
        let v1 = _mm256_loadu_si256(src.add(i + 8) as *const __m256i);
        let v2 = _mm256_loadu_si256(src.add(i + 16) as *const __m256i);
        let v3 = _mm256_loadu_si256(src.add(i + 24) as *const __m256i);
        _mm256_storeu_si256(dst.add(i) as *mut __m256i, v0);
        _mm256_storeu_si256(dst.add(i + 8) as *mut __m256i, v1);
        _mm256_storeu_si256(dst.add(i + 16) as *mut __m256i, v2);
        _mm256_storeu_si256(dst.add(i + 24) as *mut __m256i, v3);
        i += 32;
    }
    while i + 8 <= len {
        let v = _mm256_loadu_si256(src.add(i) as *const __m256i);
        _mm256_storeu_si256(dst.add(i) as *mut __m256i, v);
        i += 8;
    }
    while i < len {
        *dst.add(i) = *src.add(i);
        i += 1;
    }
}

/// Single-entry AVX2 vertical scroll for one column band (eliminates per-row `vzeroupper`).
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
#[allow(clippy::too_many_arguments)]
unsafe fn scroll_band_avx2(base: *mut u32, stride: usize, col0: usize, band_w: usize, y0: usize, y1: usize, dy: i32, stream: bool) {
    let shift = dy.unsigned_abs() as usize;
    if dy < 0 {
        for y in y0..(y1 - shift) {
            let s = base.add((y + shift) * stride + col0);
            let d = base.add(y * stride + col0);
            copy_u32_span_avx2(s, d, band_w, stream);
        }
    } else {
        for y in ((y0 + shift)..y1).rev() {
            let s = base.add((y - shift) * stride + col0);
            let d = base.add(y * stride + col0);
            copy_u32_span_avx2(s, d, band_w, stream);
        }
    }
    if stream {
        std::arch::x86_64::_mm_sfence();
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn scroll_band(base: *mut u32, stride: usize, col0: usize, band_w: usize, y0: usize, y1: usize, dy: i32, stream: bool) {
    #[cfg(target_arch = "x86_64")]
    if band_w >= 32 && has_avx2() {
        scroll_band_avx2(base, stride, col0, band_w, y0, y1, dy, stream);
        return;
    }
    let _ = stream;
    let shift = dy.unsigned_abs() as usize;
    if dy < 0 {
        for y in y0..(y1 - shift) {
            let s = base.add((y + shift) * stride + col0);
            let d = base.add(y * stride + col0);
            std::ptr::copy_nonoverlapping(s, d, band_w);
        }
    } else {
        for y in ((y0 + shift)..y1).rev() {
            let s = base.add((y - shift) * stride + col0);
            let d = base.add(y * stride + col0);
            std::ptr::copy_nonoverlapping(s, d, band_w);
        }
    }
}

#[repr(align(64))]
struct CachePadded<T>(T);

struct FillPool {
    caller: std::sync::Mutex<()>,
    n_threads: usize,
    /// Workers actually running (tids `1..=workers`). A spawn that fails stops
    /// the spawning there, so `dispatch` never waits on a worker that is not.
    workers: std::sync::atomic::AtomicUsize,
    job: std::cell::UnsafeCell<PoolJob>,
    gen: CachePadded<std::sync::atomic::AtomicU64>,
    done: CachePadded<std::sync::atomic::AtomicUsize>,
    parked: CachePadded<std::sync::atomic::AtomicUsize>,
    park_lock: std::sync::Mutex<u64>,
    park_cv: std::sync::Condvar,
}

// SAFETY: `job` is written ONLY while `caller` is held and `gen` has not yet been
// published (Release), and read by workers ONLY after observing the new `gen`
// (Acquire) and before incrementing `done` (Release). Main thread waits until
// all workers finish before releasing `caller` or returning.
unsafe impl Sync for FillPool {}

impl FillPool {
    fn global() -> &'static Self {
        static POOL: std::sync::OnceLock<FillPool> = std::sync::OnceLock::new();
        POOL.get_or_init(|| {
            let max_t = if cfg!(target_os = "android") { 4 } else { 8 };
            let n_threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1).clamp(1, max_t);
            FillPool {
                caller: std::sync::Mutex::new(()),
                n_threads,
                workers: std::sync::atomic::AtomicUsize::new(0),
                job: std::cell::UnsafeCell::new(PoolJob::Fill { ptr: 0, len: 0, color: 0, stream: false, n_threads }),
                gen: CachePadded(std::sync::atomic::AtomicU64::new(0)),
                done: CachePadded(std::sync::atomic::AtomicUsize::new(0)),
                parked: CachePadded(std::sync::atomic::AtomicUsize::new(0)),
                park_lock: std::sync::Mutex::new(0),
                park_cv: std::sync::Condvar::new(),
            }
        })
    }

    fn run_slice(job: PoolJob, tid: usize) {
        match job {
            PoolJob::Fill { ptr, len, color, stream, n_threads } => {
                if tid < n_threads {
                    let chunk = ((len / n_threads) + 31) & !31;
                    let start = (tid * chunk).min(len);
                    let end = if tid + 1 == n_threads { len } else { ((tid + 1) * chunk).min(len) };
                    if start < end {
                        let slice = unsafe { std::slice::from_raw_parts_mut((ptr as *mut u32).add(start), end - start) };
                        // Hybrid L3-preserving strategy on huge 4K buffers (>= 16 MB):
                        // keep the first ~16 MB warm in L3 for upcoming top-down glyph
                        // writes while streaming the remainder directly to DRAM so it
                        // neither RFOs nor evicts the top half from L3.
                        let chunk_stream = stream;
                        fill_u32_single(slice, color, chunk_stream);
                    }
                }
            }
            PoolJob::FillRect { ptr, stride, x0, span, y0, y1, color, stream, n_threads } => {
                if tid < n_threads {
                    let rows = y1 - y0;
                    let chunk = (rows + n_threads - 1) / n_threads;
                    let r0 = y0 + (tid * chunk).min(rows);
                    let r1 = y0 + ((tid + 1) * chunk).min(rows);
                    if r0 < r1 {
                        let chunk_stream = stream;
                        #[cfg(target_arch = "x86_64")]
                        if span >= 8 && has_avx2() {
                            unsafe { fill_rect_avx2(ptr as *mut u32, stride, x0, span, r0, r1, color, chunk_stream) };
                            return;
                        }
                        let _ = chunk_stream;
                        let base = ptr as *mut u32;
                        for y in r0..r1 {
                            let s = unsafe { std::slice::from_raw_parts_mut(base.add(y * stride + x0), span) };
                            s.fill(color);
                        }
                    }
                }
            }
            PoolJob::FillRects { ptr, stride, rects_ptr, rects_len, color, stream, n_threads } => {
                if tid < n_threads {
                    let rects = unsafe { std::slice::from_raw_parts(rects_ptr as *const (usize, usize, usize, usize), rects_len) };
                    let base = ptr as *mut u32;
                    for &(x0, span, y0, y1) in rects {
                        let rows = y1 - y0;
                        let chunk = (rows + n_threads - 1) / n_threads;
                        let r0 = y0 + (tid * chunk).min(rows);
                        let r1 = y0 + ((tid + 1) * chunk).min(rows);
                        if r0 < r1 {
                            let chunk_stream = stream;
                            #[cfg(target_arch = "x86_64")]
                            if span >= 8 && has_avx2() {
                                unsafe { fill_rect_avx2(base, stride, x0, span, r0, r1, color, chunk_stream) };
                                continue;
                            }
                            let _ = chunk_stream;
                            for y in r0..r1 {
                                let s = unsafe { std::slice::from_raw_parts_mut(base.add(y * stride + x0), span) };
                                s.fill(color);
                            }
                        }
                    }
                }
            }
            #[cfg(target_arch = "x86_64")]
            PoolJob::PictureScaled {
                dst_ptr,
                dst_len,
                width,
                src_ptr,
                src_len,
                pw_usize,
                src_y,
                dest_y,
                sh,
                dh,
                x0,
                y0,
                y1,
                sx_ptr,
                sx_len,
                rel_ptr,
                rel_len,
                upscaling,
                n_threads,
            } => {
                if tid < n_threads {
                    let rows = (y1 - y0) as usize;
                    let chunk = (rows + n_threads - 1) / n_threads;
                    let r0 = y0 + (tid * chunk).min(rows) as i32;
                    let r1 = y0 + ((tid + 1) * chunk).min(rows) as i32;
                    if r0 < r1 {
                        unsafe {
                            let dst_pixels = std::slice::from_raw_parts_mut(dst_ptr as *mut u32, dst_len);
                            let src_pixels = std::slice::from_raw_parts(src_ptr as *const u32, src_len);
                            let sx_lut = std::slice::from_raw_parts(sx_ptr as *const i32, sx_len);
                            let rel_lut = std::slice::from_raw_parts(rel_ptr as *const i32, rel_len);
                            picture_scaled_avx2(dst_pixels, width, src_pixels, pw_usize, src_y, dest_y, sh, dh, x0, r0, r1, sx_lut, rel_lut, upscaling);
                        }
                    }
                }
            }
            PoolJob::Scroll { ptr, stride, x0, w, y0, y1, dy, stream, n_threads } => {
                if tid < n_threads {
                    // Align column band boundaries to 32 pixels (128 bytes = 2 cache lines)
                    // to eliminate false sharing between threads.
                    let band = ((w / n_threads) + 31) & !31;
                    let c0 = (tid * band).min(w);
                    let c1 = if tid + 1 == n_threads { w } else { ((tid + 1) * band).min(w) };
                    if c0 < c1 {
                        unsafe {
                            scroll_band(ptr as *mut u32, stride, x0 + c0, c1 - c0, y0, y1, dy, stream);
                        }
                    }
                }
            }
        }
    }

    /// Threads a job can be split over: the caller and the workers that started.
    fn threads(&'static self) -> usize {
        self.ensure_started();
        self.workers.load(std::sync::atomic::Ordering::Acquire) + 1
    }

    fn ensure_started(&'static self) {
        static STARTED: std::sync::Once = std::sync::Once::new();
        STARTED.call_once(|| {
            for tid in 1..self.n_threads {
                let spawned = std::thread::Builder::new().name(format!("canvas-fill-{tid}")).spawn(move || {
                    use std::sync::atomic::Ordering;
                    let mut last_gen = 0u64;
                    loop {
                        let mut g = self.gen.0.load(Ordering::Acquire);
                        if g == last_gen {
                            for _ in 0..16_000 {
                                std::hint::spin_loop();
                                g = self.gen.0.load(Ordering::Acquire);
                                if g != last_gen {
                                    break;
                                }
                            }
                        }
                        if g == last_gen {
                            let mut guard = self.park_lock.lock().unwrap();
                            self.parked.0.fetch_add(1, Ordering::SeqCst);
                            loop {
                                g = self.gen.0.load(Ordering::SeqCst);
                                if g != last_gen {
                                    break;
                                }
                                guard = self.park_cv.wait(guard).unwrap();
                            }
                            self.parked.0.fetch_sub(1, Ordering::Relaxed);
                        }
                        last_gen = g;
                        // SAFETY: `job` is immutable while `gen == g` until all workers increment `done`.
                        let job = unsafe { *self.job.get() };
                        Self::run_slice(job, tid);
                        self.done.0.fetch_add(1, Ordering::Release);
                    }
                });
                // A worker that did not start would never count itself done, and
                // `dispatch` would spin forever waiting on it: stop at the first
                // failure and split jobs over the workers that are running.
                if spawned.is_err() {
                    break;
                }
                self.workers.store(tid, std::sync::atomic::Ordering::Release);
            }
        });
    }

    /// Runs `job` on the caller and every running worker; `job`'s `n_threads`
    /// must be at most `threads()` (workers past it count themselves done).
    fn dispatch(&'static self, job: PoolJob) {
        use std::sync::atomic::Ordering;
        let n_workers = self.threads() - 1;
        let _caller_guard = self.caller.lock().unwrap();
        // SAFETY: `caller` lock guarantees exclusive access and no workers are running.
        unsafe {
            *self.job.get() = job;
        }
        self.done.0.store(0, Ordering::Relaxed);
        let next_gen = self.gen.0.load(Ordering::Relaxed).wrapping_add(1);
        self.gen.0.store(next_gen, Ordering::SeqCst);
        if self.parked.0.load(Ordering::SeqCst) > 0 {
            let mut g = self.park_lock.lock().unwrap();
            *g = next_gen;
            self.park_cv.notify_all();
        }
        Self::run_slice(job, 0);
        while self.done.0.load(Ordering::Acquire) < n_workers {
            std::hint::spin_loop();
        }
    }

    fn fill(&'static self, dst: &mut [u32], color: u32, stream: bool) {
        let n_threads = self.threads();
        if n_threads <= 1 {
            fill_u32_single(dst, color, stream);
            return;
        }
        self.dispatch(PoolJob::Fill { ptr: dst.as_mut_ptr() as usize, len: dst.len(), color, stream, n_threads });
    }

    #[allow(clippy::too_many_arguments)]
    fn fill_rect(&'static self, pixels: &mut [u32], stride: usize, x0: usize, span: usize, y0: usize, y1: usize, color: u32, stream: bool) {
        let total = span * (y1 - y0);
        let n_threads = if total >= 4_000_000 { self.threads() } else { self.threads().min(4) };
        if n_threads <= 1 || (y1 - y0) < n_threads {
            #[cfg(target_arch = "x86_64")]
            if span >= 8 && has_avx2() {
                unsafe { fill_rect_avx2(pixels.as_mut_ptr(), stride, x0, span, y0, y1, color, stream) };
                return;
            }
            for y in y0..y1 {
                let row = y * stride;
                pixels[row + x0..row + x0 + span].fill(color);
            }
            return;
        }
        self.dispatch(PoolJob::FillRect { ptr: pixels.as_mut_ptr() as usize, stride, x0, span, y0, y1, color, stream, n_threads });
    }

    fn fill_rects(&'static self, pixels: &mut [u32], stride: usize, rects: &[(usize, usize, usize, usize)], color: u32, stream: bool) {
        let n_threads = self.threads();
        if n_threads <= 1 {
            #[cfg(target_arch = "x86_64")]
            let base = pixels.as_mut_ptr();
            for &(x0, span, y0, y1) in rects {
                #[cfg(target_arch = "x86_64")]
                if span >= 8 && has_avx2() {
                    unsafe { fill_rect_avx2(base, stride, x0, span, y0, y1, color, stream) };
                    continue;
                }
                for y in y0..y1 {
                    fill_u32_single(&mut pixels[y * stride + x0..y * stride + x0 + span], color, stream);
                }
            }
            return;
        }
        self.dispatch(PoolJob::FillRects {
            ptr: pixels.as_mut_ptr() as usize,
            stride,
            rects_ptr: rects.as_ptr() as usize,
            rects_len: rects.len(),
            color,
            stream,
            n_threads,
        });
    }

    #[cfg(target_arch = "x86_64")]
    #[allow(clippy::too_many_arguments)]
    fn picture_scaled(
        &'static self,
        dst_pixels: &mut [u32],
        width: usize,
        src_pixels: &[u32],
        pw_usize: usize,
        src_y: u32,
        dest_y: i32,
        sh: i64,
        dh: i64,
        x0: i32,
        y0: i32,
        y1: i32,
        sx_lut: &[i32],
        rel_lut: &[i32],
        upscaling: bool,
    ) {
        let n_threads = self.threads().min(4);
        if n_threads <= 1 || (y1 - y0) < (n_threads as i32) * 8 {
            unsafe {
                picture_scaled_avx2(dst_pixels, width, src_pixels, pw_usize, src_y, dest_y, sh, dh, x0, y0, y1, sx_lut, rel_lut, upscaling);
            }
            return;
        }
        self.dispatch(PoolJob::PictureScaled {
            dst_ptr: dst_pixels.as_mut_ptr() as usize,
            dst_len: dst_pixels.len(),
            width,
            src_ptr: src_pixels.as_ptr() as usize,
            src_len: src_pixels.len(),
            pw_usize,
            src_y,
            dest_y,
            sh,
            dh,
            x0,
            y0,
            y1,
            sx_ptr: sx_lut.as_ptr() as usize,
            sx_len: sx_lut.len(),
            rel_ptr: rel_lut.as_ptr() as usize,
            rel_len: rel_lut.len(),
            upscaling,
            n_threads,
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn scroll(&'static self, pixels: &mut [u32], stride: usize, x0: usize, w: usize, y0: usize, y1: usize, dy: i32, stream: bool) {
        let n_threads = self.threads();
        let active_threads = if w * (y1 - y0) >= 1_500_000 { n_threads } else { n_threads.min(4) };
        if active_threads <= 1 || w < 128 {
            unsafe { scroll_band(pixels.as_mut_ptr(), stride, x0, w, y0, y1, dy, stream) };
            return;
        }
        self.dispatch(PoolJob::Scroll { ptr: pixels.as_mut_ptr() as usize, stride, x0, w, y0, y1, dy, stream, n_threads: active_threads });
    }
}

#[inline(always)]
fn fill_u32_fast(dst: &mut [u32], color: u32) {
    let len = dst.len();
    if len >= 1_000_000 {
        let stream = len >= 4_000_000;
        FillPool::global().fill(dst, color, stream);
        return;
    }
    fill_u32_single(dst, color, false);
}

/// Fast 256-bit AVX2 rectangle blit for `span` in `9..=16` pixels (2 overlapping
/// 32-byte loads+stores per row, 4x unrolled rows). Ideal for 4K HiDPI glyphs.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn blit_rect_9_16_avx2(mut s: *const u32, src_stride: usize, mut d: *mut u32, dst_stride: usize, span: usize, rows: usize) {
    use std::arch::x86_64::*;
    let tail = span - 8;
    let mut r = rows;
    while r >= 4 {
        let s1 = s.add(src_stride);
        let s2 = s.add(src_stride * 2);
        let s3 = s.add(src_stride * 3);
        let d1 = d.add(dst_stride);
        let d2 = d.add(dst_stride * 2);
        let d3 = d.add(dst_stride * 3);
        let a0 = _mm256_loadu_si256(s as *const __m256i);
        let a1 = _mm256_loadu_si256(s.add(tail) as *const __m256i);
        let b0 = _mm256_loadu_si256(s1 as *const __m256i);
        let b1 = _mm256_loadu_si256(s1.add(tail) as *const __m256i);
        let c0 = _mm256_loadu_si256(s2 as *const __m256i);
        let c1 = _mm256_loadu_si256(s2.add(tail) as *const __m256i);
        let e0 = _mm256_loadu_si256(s3 as *const __m256i);
        let e1 = _mm256_loadu_si256(s3.add(tail) as *const __m256i);
        _mm256_storeu_si256(d as *mut __m256i, a0);
        _mm256_storeu_si256(d.add(tail) as *mut __m256i, a1);
        _mm256_storeu_si256(d1 as *mut __m256i, b0);
        _mm256_storeu_si256(d1.add(tail) as *mut __m256i, b1);
        _mm256_storeu_si256(d2 as *mut __m256i, c0);
        _mm256_storeu_si256(d2.add(tail) as *mut __m256i, c1);
        _mm256_storeu_si256(d3 as *mut __m256i, e0);
        _mm256_storeu_si256(d3.add(tail) as *mut __m256i, e1);
        s = s.add(src_stride * 4);
        d = d.add(dst_stride * 4);
        r -= 4;
    }
    while r > 0 {
        let a0 = _mm256_loadu_si256(s as *const __m256i);
        let a1 = _mm256_loadu_si256(s.add(tail) as *const __m256i);
        _mm256_storeu_si256(d as *mut __m256i, a0);
        _mm256_storeu_si256(d.add(tail) as *mut __m256i, a1);
        s = s.add(src_stride);
        d = d.add(dst_stride);
        r -= 1;
    }
}

/// Fast 256-bit AVX2 rectangle blit for `span` in `17..=24` pixels (3 overlapping
/// 32-byte loads+stores per row, 2x unrolled). Ideal for wide 4K HiDPI / ligature glyphs.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn blit_rect_17_24_avx2(mut s: *const u32, src_stride: usize, mut d: *mut u32, dst_stride: usize, span: usize, rows: usize) {
    use std::arch::x86_64::*;
    let tail = span - 8;
    let mut r = rows;
    while r >= 2 {
        let s1 = s.add(src_stride);
        let d1 = d.add(dst_stride);
        let a0 = _mm256_loadu_si256(s as *const __m256i);
        let a1 = _mm256_loadu_si256(s.add(8) as *const __m256i);
        let a2 = _mm256_loadu_si256(s.add(tail) as *const __m256i);
        let b0 = _mm256_loadu_si256(s1 as *const __m256i);
        let b1 = _mm256_loadu_si256(s1.add(8) as *const __m256i);
        let b2 = _mm256_loadu_si256(s1.add(tail) as *const __m256i);
        _mm256_storeu_si256(d as *mut __m256i, a0);
        _mm256_storeu_si256(d.add(8) as *mut __m256i, a1);
        _mm256_storeu_si256(d.add(tail) as *mut __m256i, a2);
        _mm256_storeu_si256(d1 as *mut __m256i, b0);
        _mm256_storeu_si256(d1.add(8) as *mut __m256i, b1);
        _mm256_storeu_si256(d1.add(tail) as *mut __m256i, b2);
        s = s.add(src_stride * 2);
        d = d.add(dst_stride * 2);
        r -= 2;
    }
    if r == 1 {
        let a0 = _mm256_loadu_si256(s as *const __m256i);
        let a1 = _mm256_loadu_si256(s.add(8) as *const __m256i);
        let a2 = _mm256_loadu_si256(s.add(tail) as *const __m256i);
        _mm256_storeu_si256(d as *mut __m256i, a0);
        _mm256_storeu_si256(d.add(8) as *mut __m256i, a1);
        _mm256_storeu_si256(d.add(tail) as *mut __m256i, a2);
    }
}

/// Fast 2D rectangle blit hoisting the `span` dispatch outside the row loop.
/// Keeps a SINGLE branchless SSE2 path for all `4..=8` px widths (eliminating
/// per-character branch mispredictions across variable glyph widths 4, 5, 6, 7, 8)
/// and keeps `glyph_solid` compact in L1i cache.
#[inline(always)]
unsafe fn blit_u32_rect(mut s: *const u32, src_stride: usize, mut d: *mut u32, dst_stride: usize, span: usize, rows: usize) {
    #[cfg(target_arch = "aarch64")]
    {
        use std::arch::aarch64::*;
        if span >= 4 && span <= 8 {
            let tail = span - 4;
            let mut r = rows;
            while r >= 2 {
                let s1 = s.add(src_stride);
                let d1 = d.add(dst_stride);
                let a0 = vld1q_u32(s);
                let a1 = vld1q_u32(s.add(tail));
                let b0 = vld1q_u32(s1);
                let b1 = vld1q_u32(s1.add(tail));
                vst1q_u32(d, a0);
                vst1q_u32(d.add(tail), a1);
                vst1q_u32(d1, b0);
                vst1q_u32(d1.add(tail), b1);
                s = s.add(src_stride * 2);
                d = d.add(dst_stride * 2);
                r -= 2;
            }
            if r == 1 {
                let a0 = vld1q_u32(s);
                let a1 = vld1q_u32(s.add(tail));
                vst1q_u32(d, a0);
                vst1q_u32(d.add(tail), a1);
            }
            return;
        }
        if span >= 9 && span <= 16 {
            let t2 = span - 8;
            let t3 = span - 4;
            for _ in 0..rows {
                let v0 = vld1q_u32(s);
                let v1 = vld1q_u32(s.add(4));
                let v2 = vld1q_u32(s.add(t2));
                let v3 = vld1q_u32(s.add(t3));
                vst1q_u32(d, v0);
                vst1q_u32(d.add(4), v1);
                vst1q_u32(d.add(t2), v2);
                vst1q_u32(d.add(t3), v3);
                s = s.add(src_stride);
                d = d.add(dst_stride);
            }
            return;
        }
    }
    #[cfg(target_arch = "x86_64")]
    {
        use std::arch::x86_64::*;
        if span <= 8 {
            if span >= 4 {
                let tail = span - 4;
                let mut r = rows;
                while r >= 2 {
                    let s1 = s.add(src_stride);
                    let d1 = d.add(dst_stride);
                    let a0 = _mm_loadu_si128(s as *const __m128i);
                    let a1 = _mm_loadu_si128(s.add(tail) as *const __m128i);
                    let b0 = _mm_loadu_si128(s1 as *const __m128i);
                    let b1 = _mm_loadu_si128(s1.add(tail) as *const __m128i);
                    _mm_storeu_si128(d as *mut __m128i, a0);
                    _mm_storeu_si128(d.add(tail) as *mut __m128i, a1);
                    _mm_storeu_si128(d1 as *mut __m128i, b0);
                    _mm_storeu_si128(d1.add(tail) as *mut __m128i, b1);
                    s = s.add(src_stride * 2);
                    d = d.add(dst_stride * 2);
                    r -= 2;
                }
                if r == 1 {
                    let a0 = _mm_loadu_si128(s as *const __m128i);
                    let a1 = _mm_loadu_si128(s.add(tail) as *const __m128i);
                    _mm_storeu_si128(d as *mut __m128i, a0);
                    _mm_storeu_si128(d.add(tail) as *mut __m128i, a1);
                }
                return;
            }
            for _ in 0..rows {
                for k in 0..span {
                    *d.add(k) = *s.add(k);
                }
                s = s.add(src_stride);
                d = d.add(dst_stride);
            }
            return;
        }
        if span <= 16 {
            if has_avx2() {
                blit_rect_9_16_avx2(s, src_stride, d, dst_stride, span, rows);
                return;
            }
            let t2 = span - 8;
            let t3 = span - 4;
            for _ in 0..rows {
                let v0 = _mm_loadu_si128(s as *const __m128i);
                let v1 = _mm_loadu_si128(s.add(4) as *const __m128i);
                let v2 = _mm_loadu_si128(s.add(t2) as *const __m128i);
                let v3 = _mm_loadu_si128(s.add(t3) as *const __m128i);
                _mm_storeu_si128(d as *mut __m128i, v0);
                _mm_storeu_si128(d.add(4) as *mut __m128i, v1);
                _mm_storeu_si128(d.add(t2) as *mut __m128i, v2);
                _mm_storeu_si128(d.add(t3) as *mut __m128i, v3);
                s = s.add(src_stride);
                d = d.add(dst_stride);
            }
            return;
        }
        if span <= 24 && has_avx2() {
            blit_rect_17_24_avx2(s, src_stride, d, dst_stride, span, rows);
            return;
        }
    }
    for _ in 0..rows {
        std::ptr::copy_nonoverlapping(s, d, span);
        s = s.add(src_stride);
        d = d.add(dst_stride);
    }
}

/// Whole-string AVX2 LCD glyph blender: enters AVX2 once per `Canvas::text` /
/// `Canvas::text_chars` call (amortizing `vzeroupper` and hoisting all vector
/// constants across all glyphs in the string), using 8-pixel AVX2 + 4-pixel +
/// 2-pixel VEX-encoded arbitrary-destination blending via exact component-wise
/// luminance monotonicity.
///
/// Trick: setting the unused alpha byte of `vsrc_le` to `0xFF` and `vsrc_ge` to `0x00`
/// makes `_mm256_max_epu8(d, vsrc_le) == vsrc_le` and `_mm256_min_epu8(d, vsrc_ge) == vsrc_ge`
/// ignore the top byte completely with ZERO `vpand` instructions!
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
#[inline]
#[allow(clippy::too_many_arguments)]
unsafe fn blend_ui_glyph_avx2<const PREFER_LIFTED: bool>(
    pixels: &mut [u32],
    width: usize,
    cov: &[u8],
    cov_lifted: &[u8],
    w: usize,
    gx: i32,
    gy: i32,
    gx0: usize,
    gy0: usize,
    gy1: usize,
    count: usize,
    color: u32,
    text_l: f32,
    lin: &[u16; 256],
    lift: &[u8; 256],
) {
    use std::arch::x86_64::*;
    let zero256 = _mm256_setzero_si256();
    let v128_256 = _mm256_set1_epi16(128);
    let v257_256 = _mm256_set1_epi16(257);
    let vsrc_ge256 = _mm256_set1_epi32(color as i32);
    let vsrc_le256 = _mm256_set1_epi32((color | 0xFF00_0000) as i32);
    let vsrc16_256 = _mm256_unpacklo_epi8(vsrc_ge256, zero256);
    let (sr, sg, sb) = ((color >> 16) & 0xFF, (color >> 8) & 0xFF, color & 0xFF);

    let base_dst = pixels.as_mut_ptr();
    let base_rcov = cov.as_ptr();
    let base_lcov = cov_lifted.as_ptr();
    let x_off = (gx + gx0 as i32) as usize;
    let has_pad = cov.len() >= gy1 * w * 4 + 32 && cov_lifted.len() >= gy1 * w * 4 + 32;

    // Ultra-fast 1-vector (`1..=8` px) and 2-vector (`9..=16` px) masked paths for
    // UI/terminal glyphs: hoists uniform background `vbg0/vdiff/vbase` per glyph
    // (skipping `d8` unpack/scale + monotonic min/max checks on >99% of rows),
    // with exact arbitrary-background fallback.
    if count <= 16 && x_off + (if count <= 8 { 8 } else { 16 }) <= width && has_pad {
        const LANE_MASKS: [[i32; 8]; 9] = [
            [0, 0, 0, 0, 0, 0, 0, 0],
            [-1, 0, 0, 0, 0, 0, 0, 0],
            [-1, -1, 0, 0, 0, 0, 0, 0],
            [-1, -1, -1, 0, 0, 0, 0, 0],
            [-1, -1, -1, -1, 0, 0, 0, 0],
            [-1, -1, -1, -1, -1, 0, 0, 0],
            [-1, -1, -1, -1, -1, -1, 0, 0],
            [-1, -1, -1, -1, -1, -1, -1, 0],
            [-1, -1, -1, -1, -1, -1, -1, -1],
        ];
        let bg0 = *base_dst.add((gy + gy0 as i32) as usize * width + x_off) & 0x00FF_FFFF;
        let (dr0, dg0, db0) = ((bg0 >> 16) & 0xFF, (bg0 >> 8) & 0xFF, bg0 & 0xFF);
        let is_light0 = if dr0 <= sr && dg0 <= sg && db0 <= sb {
            true
        } else if dr0 >= sr && dg0 >= sg && db0 >= sb {
            false
        } else {
            text_l > luminance_fast(lin, bg0)
        };
        let vbg0 = _mm256_set1_epi32(bg0 as i32);
        let vbg16 = _mm256_unpacklo_epi8(vbg0, zero256);
        let vdiff = _mm256_sub_epi16(vsrc16_256, vbg16);
        let vbase = _mm256_add_epi16(_mm256_sub_epi16(_mm256_slli_epi16(vbg16, 8), vbg16), v128_256);
        let fast_cov = if is_light0 { base_lcov } else { base_rcov };

        if count <= 8 {
            let lane_mask = _mm256_loadu_si256(LANE_MASKS[count].as_ptr() as *const __m256i);
            let inv_mask = _mm256_xor_si256(lane_mask, _mm256_set1_epi32(-1));
            let row_step = w * 4;
            let mut dst_ptr = base_dst.add((gy + gy0 as i32) as usize * width + x_off);
            let mut row_off = (gy0 * w + gx0) * 4;
            let mut rem = gy1 - gy0;
            while rem >= 2 {
                let dst_ptr1 = dst_ptr.add(width);
                let d0 = _mm256_loadu_si256(dst_ptr as *const __m256i);
                let d1 = _mm256_loadu_si256(dst_ptr1 as *const __m256i);
                let u_diff = _mm256_or_si256(_mm256_xor_si256(d0, vbg0), _mm256_xor_si256(d1, vbg0));
                if _mm256_testz_si256(u_diff, lane_mask) != 0 {
                    let a0 = _mm256_loadu_si256(fast_cov.add(row_off) as *const __m256i);
                    let a1 = _mm256_loadu_si256(fast_cov.add(row_off + row_step) as *const __m256i);
                    let a0_lo = _mm256_unpacklo_epi8(a0, zero256);
                    let a0_hi = _mm256_unpackhi_epi8(a0, zero256);
                    let a1_lo = _mm256_unpacklo_epi8(a1, zero256);
                    let a1_hi = _mm256_unpackhi_epi8(a1, zero256);
                    let r0_lo = _mm256_mulhi_epu16(_mm256_add_epi16(vbase, _mm256_mullo_epi16(vdiff, a0_lo)), v257_256);
                    let r0_hi = _mm256_mulhi_epu16(_mm256_add_epi16(vbase, _mm256_mullo_epi16(vdiff, a0_hi)), v257_256);
                    let r1_lo = _mm256_mulhi_epu16(_mm256_add_epi16(vbase, _mm256_mullo_epi16(vdiff, a1_lo)), v257_256);
                    let r1_hi = _mm256_mulhi_epu16(_mm256_add_epi16(vbase, _mm256_mullo_epi16(vdiff, a1_hi)), v257_256);
                    _mm256_storeu_si256(dst_ptr as *mut __m256i, _mm256_blendv_epi8(d0, _mm256_packus_epi16(r0_lo, r0_hi), lane_mask));
                    _mm256_storeu_si256(dst_ptr1 as *mut __m256i, _mm256_blendv_epi8(d1, _mm256_packus_epi16(r1_lo, r1_hi), lane_mask));
                } else {
                    for (dp, ro) in [(dst_ptr, row_off), (dst_ptr1, row_off + row_step)] {
                        let rcov_ptr = base_rcov.add(ro);
                        let lcov_ptr = base_lcov.add(ro);
                        let d8 = _mm256_loadu_si256(dp as *const __m256i);
                        if _mm256_testz_si256(_mm256_xor_si256(d8, vbg0), lane_mask) != 0 {
                            let a8 = _mm256_loadu_si256(fast_cov.add(ro) as *const __m256i);
                            let r_lo = _mm256_mulhi_epu16(_mm256_add_epi16(vbase, _mm256_mullo_epi16(vdiff, _mm256_unpacklo_epi8(a8, zero256))), v257_256);
                            let r_hi = _mm256_mulhi_epu16(_mm256_add_epi16(vbase, _mm256_mullo_epi16(vdiff, _mm256_unpackhi_epi8(a8, zero256))), v257_256);
                            _mm256_storeu_si256(dp as *mut __m256i, _mm256_blendv_epi8(d8, _mm256_packus_epi16(r_lo, r_hi), lane_mask));
                        } else {
                            let d_le = _mm256_and_si256(d8, lane_mask);
                            let a8 = if PREFER_LIFTED {
                                if _mm256_movemask_epi8(_mm256_cmpeq_epi8(_mm256_max_epu8(d_le, vsrc_le256), vsrc_le256)) == -1 {
                                    Some(_mm256_and_si256(_mm256_loadu_si256(lcov_ptr as *const __m256i), lane_mask))
                                } else {
                                    let d_ge = _mm256_or_si256(d8, inv_mask);
                                    if _mm256_movemask_epi8(_mm256_cmpeq_epi8(_mm256_min_epu8(d_ge, vsrc_ge256), vsrc_ge256)) == -1 {
                                        Some(_mm256_and_si256(_mm256_loadu_si256(rcov_ptr as *const __m256i), lane_mask))
                                    } else {
                                        None
                                    }
                                }
                            } else {
                                let d_ge = _mm256_or_si256(d8, inv_mask);
                                if _mm256_movemask_epi8(_mm256_cmpeq_epi8(_mm256_min_epu8(d_ge, vsrc_ge256), vsrc_ge256)) == -1 {
                                    Some(_mm256_and_si256(_mm256_loadu_si256(rcov_ptr as *const __m256i), lane_mask))
                                } else if _mm256_movemask_epi8(_mm256_cmpeq_epi8(_mm256_max_epu8(d_le, vsrc_le256), vsrc_le256)) == -1 {
                                    Some(_mm256_and_si256(_mm256_loadu_si256(lcov_ptr as *const __m256i), lane_mask))
                                } else {
                                    None
                                }
                            };
                            if let Some(a8) = a8 {
                                let d_lo = _mm256_unpacklo_epi8(d8, zero256);
                                let d_hi = _mm256_unpackhi_epi8(d8, zero256);
                                let a_lo = _mm256_unpacklo_epi8(a8, zero256);
                                let a_hi = _mm256_unpackhi_epi8(a8, zero256);
                                let base_lo = _mm256_add_epi16(_mm256_sub_epi16(_mm256_slli_epi16(d_lo, 8), d_lo), v128_256);
                                let base_hi = _mm256_add_epi16(_mm256_sub_epi16(_mm256_slli_epi16(d_hi, 8), d_hi), v128_256);
                                let p_lo = _mm256_add_epi16(base_lo, _mm256_mullo_epi16(_mm256_sub_epi16(vsrc16_256, d_lo), a_lo));
                                let p_hi = _mm256_add_epi16(base_hi, _mm256_mullo_epi16(_mm256_sub_epi16(vsrc16_256, d_hi), a_hi));
                                let r_lo = _mm256_mulhi_epu16(p_lo, v257_256);
                                let r_hi = _mm256_mulhi_epu16(p_hi, v257_256);
                                _mm256_storeu_si256(dp as *mut __m256i, _mm256_packus_epi16(r_lo, r_hi));
                            } else {
                                for k in 0..count {
                                    blend_lcd_scalar_pixel(dp.add(k), rcov_ptr.add(k * 4), color, sr, sg, sb, text_l, lin, lift);
                                }
                            }
                        }
                    }
                }
                dst_ptr = dst_ptr.add(width * 2);
                row_off += row_step * 2;
                rem -= 2;
            }
            if rem == 1 {
                let rcov_ptr = base_rcov.add(row_off);
                let lcov_ptr = base_lcov.add(row_off);
                let d8 = _mm256_loadu_si256(dst_ptr as *const __m256i);
                if _mm256_testz_si256(_mm256_xor_si256(d8, vbg0), lane_mask) != 0 {
                    let a8 = _mm256_loadu_si256(fast_cov.add(row_off) as *const __m256i);
                    let r_lo = _mm256_mulhi_epu16(_mm256_add_epi16(vbase, _mm256_mullo_epi16(vdiff, _mm256_unpacklo_epi8(a8, zero256))), v257_256);
                    let r_hi = _mm256_mulhi_epu16(_mm256_add_epi16(vbase, _mm256_mullo_epi16(vdiff, _mm256_unpackhi_epi8(a8, zero256))), v257_256);
                    _mm256_storeu_si256(dst_ptr as *mut __m256i, _mm256_blendv_epi8(d8, _mm256_packus_epi16(r_lo, r_hi), lane_mask));
                } else {
                    let d_le = _mm256_and_si256(d8, lane_mask);
                    let a8 = if PREFER_LIFTED {
                        if _mm256_movemask_epi8(_mm256_cmpeq_epi8(_mm256_max_epu8(d_le, vsrc_le256), vsrc_le256)) == -1 {
                            Some(_mm256_and_si256(_mm256_loadu_si256(lcov_ptr as *const __m256i), lane_mask))
                        } else {
                            let d_ge = _mm256_or_si256(d8, inv_mask);
                            if _mm256_movemask_epi8(_mm256_cmpeq_epi8(_mm256_min_epu8(d_ge, vsrc_ge256), vsrc_ge256)) == -1 {
                                Some(_mm256_and_si256(_mm256_loadu_si256(rcov_ptr as *const __m256i), lane_mask))
                            } else {
                                None
                            }
                        }
                    } else {
                        let d_ge = _mm256_or_si256(d8, inv_mask);
                        if _mm256_movemask_epi8(_mm256_cmpeq_epi8(_mm256_min_epu8(d_ge, vsrc_ge256), vsrc_ge256)) == -1 {
                            Some(_mm256_and_si256(_mm256_loadu_si256(rcov_ptr as *const __m256i), lane_mask))
                        } else if _mm256_movemask_epi8(_mm256_cmpeq_epi8(_mm256_max_epu8(d_le, vsrc_le256), vsrc_le256)) == -1 {
                            Some(_mm256_and_si256(_mm256_loadu_si256(lcov_ptr as *const __m256i), lane_mask))
                        } else {
                            None
                        }
                    };
                    if let Some(a8) = a8 {
                        let d_lo = _mm256_unpacklo_epi8(d8, zero256);
                        let d_hi = _mm256_unpackhi_epi8(d8, zero256);
                        let a_lo = _mm256_unpacklo_epi8(a8, zero256);
                        let a_hi = _mm256_unpackhi_epi8(a8, zero256);
                        let base_lo = _mm256_add_epi16(_mm256_sub_epi16(_mm256_slli_epi16(d_lo, 8), d_lo), v128_256);
                        let base_hi = _mm256_add_epi16(_mm256_sub_epi16(_mm256_slli_epi16(d_hi, 8), d_hi), v128_256);
                        let p_lo = _mm256_add_epi16(base_lo, _mm256_mullo_epi16(_mm256_sub_epi16(vsrc16_256, d_lo), a_lo));
                        let p_hi = _mm256_add_epi16(base_hi, _mm256_mullo_epi16(_mm256_sub_epi16(vsrc16_256, d_hi), a_hi));
                        let r_lo = _mm256_mulhi_epu16(p_lo, v257_256);
                        let r_hi = _mm256_mulhi_epu16(p_hi, v257_256);
                        _mm256_storeu_si256(dst_ptr as *mut __m256i, _mm256_packus_epi16(r_lo, r_hi));
                    } else {
                        for k in 0..count {
                            blend_lcd_scalar_pixel(dst_ptr.add(k), rcov_ptr.add(k * 4), color, sr, sg, sb, text_l, lin, lift);
                        }
                    }
                }
            }
            return;
        }
        // `9..=16` px wide (4K HiDPI glyphs): 1 full 8-px vector + 1 masked 8-px vector, uniform-bg fast path.
        let lane_mask = _mm256_loadu_si256(LANE_MASKS[count - 8].as_ptr() as *const __m256i);
        let inv_mask = _mm256_xor_si256(lane_mask, _mm256_set1_epi32(-1));
        let row_step = w * 4;
        let mut dst_ptr = base_dst.add((gy + gy0 as i32) as usize * width + x_off);
        let mut row_off = (gy0 * w + gx0) * 4;
        for _ in gy0..gy1 {
            let d0 = _mm256_loadu_si256(dst_ptr as *const __m256i);
            let d1 = _mm256_loadu_si256(dst_ptr.add(8) as *const __m256i);
            let u_diff = _mm256_or_si256(_mm256_xor_si256(d0, vbg0), _mm256_and_si256(_mm256_xor_si256(d1, vbg0), lane_mask));
            if _mm256_testz_si256(u_diff, u_diff) != 0 {
                let fptr = fast_cov.add(row_off);
                let a0 = _mm256_loadu_si256(fptr as *const __m256i);
                let a1 = _mm256_loadu_si256(fptr.add(32) as *const __m256i);
                let r0_lo = _mm256_mulhi_epu16(_mm256_add_epi16(vbase, _mm256_mullo_epi16(vdiff, _mm256_unpacklo_epi8(a0, zero256))), v257_256);
                let r0_hi = _mm256_mulhi_epu16(_mm256_add_epi16(vbase, _mm256_mullo_epi16(vdiff, _mm256_unpackhi_epi8(a0, zero256))), v257_256);
                let r1_lo = _mm256_mulhi_epu16(_mm256_add_epi16(vbase, _mm256_mullo_epi16(vdiff, _mm256_unpacklo_epi8(a1, zero256))), v257_256);
                let r1_hi = _mm256_mulhi_epu16(_mm256_add_epi16(vbase, _mm256_mullo_epi16(vdiff, _mm256_unpackhi_epi8(a1, zero256))), v257_256);
                _mm256_storeu_si256(dst_ptr as *mut __m256i, _mm256_packus_epi16(r0_lo, r0_hi));
                _mm256_storeu_si256(dst_ptr.add(8) as *mut __m256i, _mm256_blendv_epi8(d1, _mm256_packus_epi16(r1_lo, r1_hi), lane_mask));
            } else {
                let rcov_ptr = base_rcov.add(row_off);
                let lcov_ptr = base_lcov.add(row_off);
                let d1_le = _mm256_and_si256(d1, lane_mask);
                let ok_le = PREFER_LIFTED
                    && _mm256_movemask_epi8(_mm256_and_si256(
                        _mm256_cmpeq_epi8(_mm256_max_epu8(d0, vsrc_le256), vsrc_le256),
                        _mm256_cmpeq_epi8(_mm256_max_epu8(d1_le, vsrc_le256), vsrc_le256),
                    )) == -1;
                let ok_ge = !ok_le
                    && _mm256_movemask_epi8(_mm256_and_si256(
                        _mm256_cmpeq_epi8(_mm256_min_epu8(d0, vsrc_ge256), vsrc_ge256),
                        _mm256_cmpeq_epi8(_mm256_min_epu8(_mm256_or_si256(d1, inv_mask), vsrc_ge256), vsrc_ge256),
                    )) == -1;
                let ok_le2 = !ok_le
                    && !ok_ge
                    && !PREFER_LIFTED
                    && _mm256_movemask_epi8(_mm256_and_si256(
                        _mm256_cmpeq_epi8(_mm256_max_epu8(d0, vsrc_le256), vsrc_le256),
                        _mm256_cmpeq_epi8(_mm256_max_epu8(d1_le, vsrc_le256), vsrc_le256),
                    )) == -1;
                if ok_le || ok_ge || ok_le2 {
                    let src_cov = if ok_le || ok_le2 { lcov_ptr } else { rcov_ptr };
                    let a0 = _mm256_loadu_si256(src_cov as *const __m256i);
                    let a1 = _mm256_and_si256(_mm256_loadu_si256(src_cov.add(32) as *const __m256i), lane_mask);
                    for (d8, a8, off) in [(d0, a0, 0usize), (d1, a1, 8usize)] {
                        let d_lo = _mm256_unpacklo_epi8(d8, zero256);
                        let d_hi = _mm256_unpackhi_epi8(d8, zero256);
                        let a_lo = _mm256_unpacklo_epi8(a8, zero256);
                        let a_hi = _mm256_unpackhi_epi8(a8, zero256);
                        let base_lo = _mm256_add_epi16(_mm256_sub_epi16(_mm256_slli_epi16(d_lo, 8), d_lo), v128_256);
                        let base_hi = _mm256_add_epi16(_mm256_sub_epi16(_mm256_slli_epi16(d_hi, 8), d_hi), v128_256);
                        let p_lo = _mm256_add_epi16(base_lo, _mm256_mullo_epi16(_mm256_sub_epi16(vsrc16_256, d_lo), a_lo));
                        let p_hi = _mm256_add_epi16(base_hi, _mm256_mullo_epi16(_mm256_sub_epi16(vsrc16_256, d_hi), a_hi));
                        let r_lo = _mm256_mulhi_epu16(p_lo, v257_256);
                        let r_hi = _mm256_mulhi_epu16(p_hi, v257_256);
                        _mm256_storeu_si256(dst_ptr.add(off) as *mut __m256i, _mm256_packus_epi16(r_lo, r_hi));
                    }
                } else {
                    for k in 0..count {
                        blend_lcd_scalar_pixel(dst_ptr.add(k), rcov_ptr.add(k * 4), color, sr, sg, sb, text_l, lin, lift);
                    }
                }
            }
            dst_ptr = dst_ptr.add(width);
            row_off += row_step;
        }
        return;
    }

    let zero = _mm_setzero_si128();
    let v128 = _mm_set1_epi16(128);
    let vsrc_ge = _mm_set1_epi32(color as i32);
    let vsrc_le = _mm_set1_epi32((color | 0xFF00_0000) as i32);
    let vsrc16 = _mm_unpacklo_epi8(vsrc_ge, zero);

    for row in gy0..gy1 {
        let dst_ptr = base_dst.add((gy + row as i32) as usize * width + x_off);
        let row_off = (row * w + gx0) * 4;
        let rcov_ptr = base_rcov.add(row_off);
        let lcov_ptr = base_lcov.add(row_off);
        let mut i = 0usize;

        while i + 8 <= count {
            let d8 = _mm256_loadu_si256(dst_ptr.add(i) as *const __m256i);
            let a8 = if PREFER_LIFTED {
                if _mm256_movemask_epi8(_mm256_cmpeq_epi8(_mm256_max_epu8(d8, vsrc_le256), vsrc_le256)) == -1 {
                    Some(_mm256_loadu_si256(lcov_ptr.add(i * 4) as *const __m256i))
                } else if _mm256_movemask_epi8(_mm256_cmpeq_epi8(_mm256_min_epu8(d8, vsrc_ge256), vsrc_ge256)) == -1 {
                    Some(_mm256_loadu_si256(rcov_ptr.add(i * 4) as *const __m256i))
                } else {
                    None
                }
            } else if _mm256_movemask_epi8(_mm256_cmpeq_epi8(_mm256_min_epu8(d8, vsrc_ge256), vsrc_ge256)) == -1 {
                Some(_mm256_loadu_si256(rcov_ptr.add(i * 4) as *const __m256i))
            } else if _mm256_movemask_epi8(_mm256_cmpeq_epi8(_mm256_max_epu8(d8, vsrc_le256), vsrc_le256)) == -1 {
                Some(_mm256_loadu_si256(lcov_ptr.add(i * 4) as *const __m256i))
            } else {
                None
            };
            if let Some(a8) = a8 {
                let d_lo = _mm256_unpacklo_epi8(d8, zero256);
                let d_hi = _mm256_unpackhi_epi8(d8, zero256);
                let a_lo = _mm256_unpacklo_epi8(a8, zero256);
                let a_hi = _mm256_unpackhi_epi8(a8, zero256);
                let base_lo = _mm256_add_epi16(_mm256_sub_epi16(_mm256_slli_epi16(d_lo, 8), d_lo), v128_256);
                let base_hi = _mm256_add_epi16(_mm256_sub_epi16(_mm256_slli_epi16(d_hi, 8), d_hi), v128_256);
                let p_lo = _mm256_add_epi16(base_lo, _mm256_mullo_epi16(_mm256_sub_epi16(vsrc16_256, d_lo), a_lo));
                let p_hi = _mm256_add_epi16(base_hi, _mm256_mullo_epi16(_mm256_sub_epi16(vsrc16_256, d_hi), a_hi));
                let r_lo = _mm256_mulhi_epu16(p_lo, v257_256);
                let r_hi = _mm256_mulhi_epu16(p_hi, v257_256);
                _mm256_storeu_si256(dst_ptr.add(i) as *mut __m256i, _mm256_packus_epi16(r_lo, r_hi));
            } else {
                for k in 0..8 {
                    blend_lcd_scalar_pixel(dst_ptr.add(i + k), rcov_ptr.add((i + k) * 4), color, sr, sg, sb, text_l, lin, lift);
                }
            }
            i += 8;
        }

        if i + 4 <= count {
            let d4 = _mm_loadu_si128(dst_ptr.add(i) as *const __m128i);
            let a4 = if PREFER_LIFTED {
                if _mm_movemask_epi8(_mm_cmpeq_epi8(_mm_max_epu8(d4, vsrc_le), vsrc_le)) == 0xFFFF {
                    Some(_mm_loadu_si128(lcov_ptr.add(i * 4) as *const __m128i))
                } else if _mm_movemask_epi8(_mm_cmpeq_epi8(_mm_min_epu8(d4, vsrc_ge), vsrc_ge)) == 0xFFFF {
                    Some(_mm_loadu_si128(rcov_ptr.add(i * 4) as *const __m128i))
                } else {
                    None
                }
            } else if _mm_movemask_epi8(_mm_cmpeq_epi8(_mm_min_epu8(d4, vsrc_ge), vsrc_ge)) == 0xFFFF {
                Some(_mm_loadu_si128(rcov_ptr.add(i * 4) as *const __m128i))
            } else if _mm_movemask_epi8(_mm_cmpeq_epi8(_mm_max_epu8(d4, vsrc_le), vsrc_le)) == 0xFFFF {
                Some(_mm_loadu_si128(lcov_ptr.add(i * 4) as *const __m128i))
            } else {
                None
            };
            if let Some(a4) = a4 {
                let d_lo = _mm_unpacklo_epi8(d4, zero);
                let d_hi = _mm_unpackhi_epi8(d4, zero);
                let a_lo = _mm_unpacklo_epi8(a4, zero);
                let a_hi = _mm_unpackhi_epi8(a4, zero);
                let base_lo = _mm_add_epi16(_mm_sub_epi16(_mm_slli_epi16(d_lo, 8), d_lo), v128);
                let base_hi = _mm_add_epi16(_mm_sub_epi16(_mm_slli_epi16(d_hi, 8), d_hi), v128);
                let p_lo = _mm_add_epi16(base_lo, _mm_mullo_epi16(_mm_sub_epi16(vsrc16, d_lo), a_lo));
                let p_hi = _mm_add_epi16(base_hi, _mm_mullo_epi16(_mm_sub_epi16(vsrc16, d_hi), a_hi));
                let r_lo = _mm_srli_epi16(_mm_add_epi16(p_lo, _mm_srli_epi16(p_lo, 8)), 8);
                let r_hi = _mm_srli_epi16(_mm_add_epi16(p_hi, _mm_srli_epi16(p_hi, 8)), 8);
                _mm_storeu_si128(dst_ptr.add(i) as *mut __m128i, _mm_packus_epi16(r_lo, r_hi));
            } else {
                for k in 0..4 {
                    blend_lcd_scalar_pixel(dst_ptr.add(i + k), rcov_ptr.add((i + k) * 4), color, sr, sg, sb, text_l, lin, lift);
                }
            }
            i += 4;
        }

        if i + 2 <= count {
            let d2 = _mm_loadl_epi64(dst_ptr.add(i) as *const __m128i);
            let a2 = if PREFER_LIFTED {
                if (_mm_movemask_epi8(_mm_cmpeq_epi8(_mm_max_epu8(d2, vsrc_le), vsrc_le)) & 0xFF) == 0xFF {
                    Some(_mm_loadl_epi64(lcov_ptr.add(i * 4) as *const __m128i))
                } else if (_mm_movemask_epi8(_mm_cmpeq_epi8(_mm_min_epu8(d2, vsrc_ge), vsrc_ge)) & 0xFF) == 0xFF {
                    Some(_mm_loadl_epi64(rcov_ptr.add(i * 4) as *const __m128i))
                } else {
                    None
                }
            } else if (_mm_movemask_epi8(_mm_cmpeq_epi8(_mm_min_epu8(d2, vsrc_ge), vsrc_ge)) & 0xFF) == 0xFF {
                Some(_mm_loadl_epi64(rcov_ptr.add(i * 4) as *const __m128i))
            } else if (_mm_movemask_epi8(_mm_cmpeq_epi8(_mm_max_epu8(d2, vsrc_le), vsrc_le)) & 0xFF) == 0xFF {
                Some(_mm_loadl_epi64(lcov_ptr.add(i * 4) as *const __m128i))
            } else {
                None
            };
            if let Some(a2) = a2 {
                let d_lo = _mm_unpacklo_epi8(d2, zero);
                let a_lo = _mm_unpacklo_epi8(a2, zero);
                let base_lo = _mm_add_epi16(_mm_sub_epi16(_mm_slli_epi16(d_lo, 8), d_lo), v128);
                let p_lo = _mm_add_epi16(base_lo, _mm_mullo_epi16(_mm_sub_epi16(vsrc16, d_lo), a_lo));
                let r_lo = _mm_srli_epi16(_mm_add_epi16(p_lo, _mm_srli_epi16(p_lo, 8)), 8);
                _mm_storel_epi64(dst_ptr.add(i) as *mut __m128i, _mm_packus_epi16(r_lo, zero));
            } else {
                blend_lcd_scalar_pixel(dst_ptr.add(i), rcov_ptr.add(i * 4), color, sr, sg, sb, text_l, lin, lift);
                blend_lcd_scalar_pixel(dst_ptr.add(i + 1), rcov_ptr.add((i + 1) * 4), color, sr, sg, sb, text_l, lin, lift);
            }
            i += 2;
        }

        if i < count {
            let o = i * 4;
            let (ab, ag, ar) = (*rcov_ptr.add(o), *rcov_ptr.add(o + 1), *rcov_ptr.add(o + 2));
            if (ab | ag | ar) != 0 {
                let p = dst_ptr.add(i);
                if (ab & ag & ar) == 255 {
                    *p = color;
                } else {
                    let d = *p;
                    let (dr, dg, db) = ((d >> 16) & 0xFF, (d >> 8) & 0xFF, d & 0xFF);
                    let is_light = if dr <= sr && dg <= sg && db <= sb {
                        true
                    } else if dr >= sr && dg >= sg && db >= sb {
                        false
                    } else {
                        text_l > luminance_fast(lin, d)
                    };
                    let (kb, kg, kr) = if is_light {
                        (*lcov_ptr.add(o) as u32, *lcov_ptr.add(o + 1) as u32, *lcov_ptr.add(o + 2) as u32)
                    } else {
                        (ab as u32, ag as u32, ar as u32)
                    };
                    let r = div255(sr * kr + dr * (255 - kr));
                    let g = div255(sg * kg + dg * (255 - kg));
                    let b = div255(sb * kb + db * (255 - kb));
                    *p = (r << 16) | (g << 8) | b;
                }
            }
        }
    }
}

/// Whole-string AVX2 text renderer for any `Iterator<Item = char>` (`&str` or `&[char]`):
/// single AVX2 entry / single `vzeroupper` per label, with all vector constants hoisted
/// across every glyph in the string and the `count <= 8` 1-vector masked loop directly inlined.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
#[allow(clippy::too_many_arguments)]
unsafe fn text_iter_lcd_avx2<const PREFER_LIFTED: bool>(
    pixels: &mut [u32],
    width: usize,
    font: &mut UiFont,
    chars: impl Iterator<Item = char>,
    mut x: f32,
    y: i32,
    color: u32,
    text_l: f32,
    lin: &[u16; 256],
    lift: &[u8; 256],
    (cx0, cy0, cx1, cy1): (i32, i32, i32, i32),
) -> i32 {
    use std::arch::x86_64::*;
    const LANE_MASKS: [[i32; 8]; 9] = [
        [0, 0, 0, 0, 0, 0, 0, 0],
        [-1, 0, 0, 0, 0, 0, 0, 0],
        [-1, -1, 0, 0, 0, 0, 0, 0],
        [-1, -1, -1, 0, 0, 0, 0, 0],
        [-1, -1, -1, -1, 0, 0, 0, 0],
        [-1, -1, -1, -1, -1, 0, 0, 0],
        [-1, -1, -1, -1, -1, -1, 0, 0],
        [-1, -1, -1, -1, -1, -1, -1, 0],
        [-1, -1, -1, -1, -1, -1, -1, -1],
    ];
    let zero256 = _mm256_setzero_si256();
    let v128_256 = _mm256_set1_epi16(128);
    let v257_256 = _mm256_set1_epi16(257);
    let vsrc_ge256 = _mm256_set1_epi32(color as i32);
    let vsrc_le256 = _mm256_set1_epi32((color | 0xFF00_0000) as i32);
    let vsrc16_256 = _mm256_unpacklo_epi8(vsrc_ge256, zero256);
    let all_ones = _mm256_set1_epi32(-1);
    let (sr, sg, sb) = ((color >> 16) & 0xFF, (color >> 8) & 0xFF, color & 0xFF);
    let base_dst = pixels.as_mut_ptr();
    let ascent = font.ascent;

    for c in chars {
        let g = font.glyph(c);
        let m = g.metrics;
        let gcov = g.cov();
        let glift = g.lifted();
        if m.width > 0 && m.height > 0 && glift.len() == gcov.len() {
            let gx = x.round() as i32 + m.xmin as i32;
            let gy = y + ascent - (m.height as i32 + m.ymin as i32);
            let gy0 = (cy0 - gy).max(0) as usize;
            let gy1 = (cy1 - gy).min(m.height as i32).max(0) as usize;
            let gx0 = (cx0 - gx).max(0) as usize;
            let gx1 = (cx1 - gx).min(m.width as i32).max(0) as usize;
            if gy0 < gy1 && gx0 < gx1 {
                let count = gx1 - gx0;
                let x_off = (gx + gx0 as i32) as usize;
                let w = m.width as usize;
                if count <= 8 && x_off + 8 <= width && gcov.len() >= gy1 * w * 4 + 32 {
                    let lane_mask = _mm256_loadu_si256(LANE_MASKS[count].as_ptr() as *const __m256i);
                    let inv_mask = _mm256_xor_si256(lane_mask, all_ones);
                    let base_rcov = gcov.as_ptr();
                    let base_lcov = glift.as_ptr();
                    let mut dst_ptr = base_dst.add((gy + gy0 as i32) as usize * width + x_off);
                    let mut row_off = (gy0 * w + gx0) * 4;
                    let row_step = w * 4;
                    let mut rem = gy1 - gy0;
                    while rem >= 2 {
                        let dst_ptr1 = dst_ptr.add(width);
                        let d0 = _mm256_loadu_si256(dst_ptr as *const __m256i);
                        let d1 = _mm256_loadu_si256(dst_ptr1 as *const __m256i);
                        let fast_pair = if PREFER_LIFTED {
                            let c0 = _mm256_cmpeq_epi8(_mm256_max_epu8(_mm256_and_si256(d0, lane_mask), vsrc_le256), vsrc_le256);
                            let c1 = _mm256_cmpeq_epi8(_mm256_max_epu8(_mm256_and_si256(d1, lane_mask), vsrc_le256), vsrc_le256);
                            _mm256_movemask_epi8(_mm256_and_si256(c0, c1)) == -1
                        } else {
                            let c0 = _mm256_cmpeq_epi8(_mm256_min_epu8(_mm256_or_si256(d0, inv_mask), vsrc_ge256), vsrc_ge256);
                            let c1 = _mm256_cmpeq_epi8(_mm256_min_epu8(_mm256_or_si256(d1, inv_mask), vsrc_ge256), vsrc_ge256);
                            _mm256_movemask_epi8(_mm256_and_si256(c0, c1)) == -1
                        };
                        if fast_pair {
                            // Sequential row-0 then row-1 cuts live YMMs from 19 to 12 (zero stack spills).
                            let cptr = if PREFER_LIFTED { base_lcov } else { base_rcov };
                            let a0 = _mm256_and_si256(_mm256_loadu_si256(cptr.add(row_off) as *const __m256i), lane_mask);
                            let d0_lo = _mm256_unpacklo_epi8(d0, zero256);
                            let d0_hi = _mm256_unpackhi_epi8(d0, zero256);
                            let a0_lo = _mm256_unpacklo_epi8(a0, zero256);
                            let a0_hi = _mm256_unpackhi_epi8(a0, zero256);
                            let b0_lo = _mm256_add_epi16(_mm256_sub_epi16(_mm256_slli_epi16(d0_lo, 8), d0_lo), v128_256);
                            let b0_hi = _mm256_add_epi16(_mm256_sub_epi16(_mm256_slli_epi16(d0_hi, 8), d0_hi), v128_256);
                            let r0_lo = _mm256_mulhi_epu16(_mm256_add_epi16(b0_lo, _mm256_mullo_epi16(_mm256_sub_epi16(vsrc16_256, d0_lo), a0_lo)), v257_256);
                            let r0_hi = _mm256_mulhi_epu16(_mm256_add_epi16(b0_hi, _mm256_mullo_epi16(_mm256_sub_epi16(vsrc16_256, d0_hi), a0_hi)), v257_256);
                            _mm256_storeu_si256(dst_ptr as *mut __m256i, _mm256_packus_epi16(r0_lo, r0_hi));

                            let a1 = _mm256_and_si256(_mm256_loadu_si256(cptr.add(row_off + row_step) as *const __m256i), lane_mask);
                            let d1_lo = _mm256_unpacklo_epi8(d1, zero256);
                            let d1_hi = _mm256_unpackhi_epi8(d1, zero256);
                            let a1_lo = _mm256_unpacklo_epi8(a1, zero256);
                            let a1_hi = _mm256_unpackhi_epi8(a1, zero256);
                            let b1_lo = _mm256_add_epi16(_mm256_sub_epi16(_mm256_slli_epi16(d1_lo, 8), d1_lo), v128_256);
                            let b1_hi = _mm256_add_epi16(_mm256_sub_epi16(_mm256_slli_epi16(d1_hi, 8), d1_hi), v128_256);
                            let r1_lo = _mm256_mulhi_epu16(_mm256_add_epi16(b1_lo, _mm256_mullo_epi16(_mm256_sub_epi16(vsrc16_256, d1_lo), a1_lo)), v257_256);
                            let r1_hi = _mm256_mulhi_epu16(_mm256_add_epi16(b1_hi, _mm256_mullo_epi16(_mm256_sub_epi16(vsrc16_256, d1_hi), a1_hi)), v257_256);
                            _mm256_storeu_si256(dst_ptr1 as *mut __m256i, _mm256_packus_epi16(r1_lo, r1_hi));
                        } else {
                            for (dp, d8, ro) in [(dst_ptr, d0, row_off), (dst_ptr1, d1, row_off + row_step)] {
                                let rcov_ptr = base_rcov.add(ro);
                                let lcov_ptr = base_lcov.add(ro);
                                let d_le = _mm256_and_si256(d8, lane_mask);
                                let a8 = if PREFER_LIFTED {
                                    if _mm256_movemask_epi8(_mm256_cmpeq_epi8(_mm256_max_epu8(d_le, vsrc_le256), vsrc_le256)) == -1 {
                                        Some(_mm256_and_si256(_mm256_loadu_si256(lcov_ptr as *const __m256i), lane_mask))
                                    } else {
                                        let d_ge = _mm256_or_si256(d8, inv_mask);
                                        if _mm256_movemask_epi8(_mm256_cmpeq_epi8(_mm256_min_epu8(d_ge, vsrc_ge256), vsrc_ge256)) == -1 {
                                            Some(_mm256_and_si256(_mm256_loadu_si256(rcov_ptr as *const __m256i), lane_mask))
                                        } else {
                                            None
                                        }
                                    }
                                } else {
                                    let d_ge = _mm256_or_si256(d8, inv_mask);
                                    if _mm256_movemask_epi8(_mm256_cmpeq_epi8(_mm256_min_epu8(d_ge, vsrc_ge256), vsrc_ge256)) == -1 {
                                        Some(_mm256_and_si256(_mm256_loadu_si256(rcov_ptr as *const __m256i), lane_mask))
                                    } else if _mm256_movemask_epi8(_mm256_cmpeq_epi8(_mm256_max_epu8(d_le, vsrc_le256), vsrc_le256)) == -1 {
                                        Some(_mm256_and_si256(_mm256_loadu_si256(lcov_ptr as *const __m256i), lane_mask))
                                    } else {
                                        None
                                    }
                                };
                                if let Some(a8) = a8 {
                                    let d_lo = _mm256_unpacklo_epi8(d8, zero256);
                                    let d_hi = _mm256_unpackhi_epi8(d8, zero256);
                                    let a_lo = _mm256_unpacklo_epi8(a8, zero256);
                                    let a_hi = _mm256_unpackhi_epi8(a8, zero256);
                                    let base_lo = _mm256_add_epi16(_mm256_sub_epi16(_mm256_slli_epi16(d_lo, 8), d_lo), v128_256);
                                    let base_hi = _mm256_add_epi16(_mm256_sub_epi16(_mm256_slli_epi16(d_hi, 8), d_hi), v128_256);
                                    let r_lo = _mm256_mulhi_epu16(_mm256_add_epi16(base_lo, _mm256_mullo_epi16(_mm256_sub_epi16(vsrc16_256, d_lo), a_lo)), v257_256);
                                    let r_hi = _mm256_mulhi_epu16(_mm256_add_epi16(base_hi, _mm256_mullo_epi16(_mm256_sub_epi16(vsrc16_256, d_hi), a_hi)), v257_256);
                                    _mm256_storeu_si256(dp as *mut __m256i, _mm256_packus_epi16(r_lo, r_hi));
                                } else {
                                    for k in 0..count {
                                        blend_lcd_scalar_pixel(dp.add(k), rcov_ptr.add(k * 4), color, sr, sg, sb, text_l, lin, lift);
                                    }
                                }
                            }
                        }
                        dst_ptr = dst_ptr.add(width * 2);
                        row_off += row_step * 2;
                        rem -= 2;
                    }
                    if rem == 1 {
                        let rcov_ptr = base_rcov.add(row_off);
                        let lcov_ptr = base_lcov.add(row_off);
                        let d8 = _mm256_loadu_si256(dst_ptr as *const __m256i);
                        let d_le = _mm256_and_si256(d8, lane_mask);
                        let a8 = if PREFER_LIFTED {
                            if _mm256_movemask_epi8(_mm256_cmpeq_epi8(_mm256_max_epu8(d_le, vsrc_le256), vsrc_le256)) == -1 {
                                Some(_mm256_and_si256(_mm256_loadu_si256(lcov_ptr as *const __m256i), lane_mask))
                            } else {
                                let d_ge = _mm256_or_si256(d8, inv_mask);
                                if _mm256_movemask_epi8(_mm256_cmpeq_epi8(_mm256_min_epu8(d_ge, vsrc_ge256), vsrc_ge256)) == -1 {
                                    Some(_mm256_and_si256(_mm256_loadu_si256(rcov_ptr as *const __m256i), lane_mask))
                                } else {
                                    None
                                }
                            }
                        } else {
                            let d_ge = _mm256_or_si256(d8, inv_mask);
                            if _mm256_movemask_epi8(_mm256_cmpeq_epi8(_mm256_min_epu8(d_ge, vsrc_ge256), vsrc_ge256)) == -1 {
                                Some(_mm256_and_si256(_mm256_loadu_si256(rcov_ptr as *const __m256i), lane_mask))
                            } else if _mm256_movemask_epi8(_mm256_cmpeq_epi8(_mm256_max_epu8(d_le, vsrc_le256), vsrc_le256)) == -1 {
                                Some(_mm256_and_si256(_mm256_loadu_si256(lcov_ptr as *const __m256i), lane_mask))
                            } else {
                                None
                            }
                        };
                        if let Some(a8) = a8 {
                            let d_lo = _mm256_unpacklo_epi8(d8, zero256);
                            let d_hi = _mm256_unpackhi_epi8(d8, zero256);
                            let a_lo = _mm256_unpacklo_epi8(a8, zero256);
                            let a_hi = _mm256_unpackhi_epi8(a8, zero256);
                            let base_lo = _mm256_add_epi16(_mm256_sub_epi16(_mm256_slli_epi16(d_lo, 8), d_lo), v128_256);
                            let base_hi = _mm256_add_epi16(_mm256_sub_epi16(_mm256_slli_epi16(d_hi, 8), d_hi), v128_256);
                            let r_lo = _mm256_mulhi_epu16(_mm256_add_epi16(base_lo, _mm256_mullo_epi16(_mm256_sub_epi16(vsrc16_256, d_lo), a_lo)), v257_256);
                            let r_hi = _mm256_mulhi_epu16(_mm256_add_epi16(base_hi, _mm256_mullo_epi16(_mm256_sub_epi16(vsrc16_256, d_hi), a_hi)), v257_256);
                            _mm256_storeu_si256(dst_ptr as *mut __m256i, _mm256_packus_epi16(r_lo, r_hi));
                        } else {
                            for k in 0..count {
                                blend_lcd_scalar_pixel(dst_ptr.add(k), rcov_ptr.add(k * 4), color, sr, sg, sb, text_l, lin, lift);
                            }
                        }
                    }
                } else {
                    blend_ui_glyph_avx2::<PREFER_LIFTED>(pixels, width, gcov, glift, w, gx, gy, gx0, gy0, gy1, count, color, text_l, lin, lift);
                }
            }
        }
        x += m.advance_width;
    }
    x.round() as i32
}

/// Whole-string AVX2 grayscale glyph blender (Android/mobile & non-LCD UI):
/// enters AVX2 once per `Canvas::text` / `Canvas::text_chars` / `Canvas::text_fit`
/// call and blends 1..=8, 9..=16, and >16 px glyphs inline with zero out-of-line
/// fallback calls (handles both uniform and monotone non-uniform backgrounds in AVX2).
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
#[inline]
#[allow(clippy::too_many_arguments)]
unsafe fn text_iter_gray_avx2<const PREFER_LIFTED: bool>(
    pixels: &mut [u32],
    width: usize,
    font: &mut UiFont,
    chars: impl Iterator<Item = char>,
    mut x: f32,
    y: i32,
    color: u32,
    text_l: f32,
    lin: &[u16; 256],
    lift: &[u8; 256],
    (cx0, cy0, cx1, cy1): (i32, i32, i32, i32),
) -> i32 {
    use std::arch::x86_64::*;
    const LANE_MASKS: [[i32; 8]; 9] = [
        [0, 0, 0, 0, 0, 0, 0, 0],
        [-1, 0, 0, 0, 0, 0, 0, 0],
        [-1, -1, 0, 0, 0, 0, 0, 0],
        [-1, -1, -1, 0, 0, 0, 0, 0],
        [-1, -1, -1, -1, 0, 0, 0, 0],
        [-1, -1, -1, -1, -1, 0, 0, 0],
        [-1, -1, -1, -1, -1, -1, 0, 0],
        [-1, -1, -1, -1, -1, -1, -1, 0],
        [-1, -1, -1, -1, -1, -1, -1, -1],
    ];
    let zero = _mm256_setzero_si256();
    let v128 = _mm256_set1_epi16(128);
    let v257 = _mm256_set1_epi16(257);
    let vsrc_ge = _mm256_set1_epi32((color & 0x00FF_FFFF) as i32);
    let vsrc_le = _mm256_set1_epi32(((color & 0x00FF_FFFF) | 0xFF00_0000) as i32);
    let vsrc16 = _mm256_unpacklo_epi8(vsrc_ge, zero);
    let all_ones = _mm256_set1_epi32(-1);
    let shuf_lo = _mm256_setr_epi8(
        0, 0, 0, -1, 1, 1, 1, -1, 2, 2, 2, -1, 3, 3, 3, -1,
        4, 4, 4, -1, 5, 5, 5, -1, 6, 6, 6, -1, 7, 7, 7, -1,
    );
    let base_dst = pixels.as_mut_ptr();
    let ascent = font.ascent;
    let mut ground = (u32::MAX, PREFER_LIFTED);

    macro_rules! blend_gray_8 {
        ($d8:expr, $c8:expr) => {{
            let d_lo = _mm256_unpacklo_epi8($d8, zero);
            let d_hi = _mm256_unpackhi_epi8($d8, zero);
            let b_lo = _mm256_add_epi16(_mm256_sub_epi16(_mm256_slli_epi16(d_lo, 8), d_lo), v128);
            let b_hi = _mm256_add_epi16(_mm256_sub_epi16(_mm256_slli_epi16(d_hi, 8), d_hi), v128);
            let r_lo = _mm256_mulhi_epu16(_mm256_add_epi16(b_lo, _mm256_mullo_epi16(_mm256_sub_epi16(vsrc16, d_lo), _mm256_unpacklo_epi8($c8, zero))), v257);
            let r_hi = _mm256_mulhi_epu16(_mm256_add_epi16(b_hi, _mm256_mullo_epi16(_mm256_sub_epi16(vsrc16, d_hi), _mm256_unpackhi_epi8($c8, zero))), v257);
            _mm256_packus_epi16(r_lo, r_hi)
        }};
    }

    for c in chars {
        let g = font.glyph(c);
        let m = g.metrics;
        let gcov = g.cov();
        let glift = g.lifted();
        if m.width > 0 && m.height > 0 && glift.len() == gcov.len() {
            let gx = x.round() as i32 + m.xmin as i32;
            let gy = y + ascent - (m.height as i32 + m.ymin as i32);
            let gy0 = (cy0 - gy).max(0) as usize;
            let gy1 = (cy1 - gy).min(m.height as i32).max(0) as usize;
            let gx0 = (cx0 - gx).max(0) as usize;
            let gx1 = (cx1 - gx).min(m.width as i32).max(0) as usize;
            if gy0 < gy1 && gx0 < gx1 {
                let count = gx1 - gx0;
                let x_off = (gx + gx0 as i32) as usize;
                let w = m.width as usize;
                let base_rcov = gcov.as_ptr();
                let base_lcov = glift.as_ptr();
                let pref_cov = if PREFER_LIFTED { base_lcov } else { base_rcov };
                let alt_cov = if PREFER_LIFTED { base_rcov } else { base_lcov };
                let mut dst_ptr = base_dst.add((gy + gy0 as i32) as usize * width + x_off);
                let mut row_off = gy0 * w + gx0;

                if count <= 8 && x_off + 8 <= width && (gy1 - 1) * w + gx0 + 8 <= gcov.len() {
                    let lane_mask = _mm256_loadu_si256(LANE_MASKS[count].as_ptr() as *const __m256i);
                    let inv_mask = _mm256_xor_si256(lane_mask, all_ones);
                    let mut rem = gy1 - gy0;
                    while rem >= 2 {
                        let dst_ptr1 = dst_ptr.add(width);
                        let d0 = _mm256_loadu_si256(dst_ptr as *const __m256i);
                        let d1 = _mm256_loadu_si256(dst_ptr1 as *const __m256i);
                        let fast_pair = if PREFER_LIFTED {
                            let c0 = _mm256_cmpeq_epi8(_mm256_max_epu8(_mm256_and_si256(d0, lane_mask), vsrc_le), vsrc_le);
                            let c1 = _mm256_cmpeq_epi8(_mm256_max_epu8(_mm256_and_si256(d1, lane_mask), vsrc_le), vsrc_le);
                            _mm256_movemask_epi8(_mm256_and_si256(c0, c1)) == -1
                        } else {
                            let c0 = _mm256_cmpeq_epi8(_mm256_min_epu8(_mm256_or_si256(d0, inv_mask), vsrc_ge), vsrc_ge);
                            let c1 = _mm256_cmpeq_epi8(_mm256_min_epu8(_mm256_or_si256(d1, inv_mask), vsrc_ge), vsrc_ge);
                            _mm256_movemask_epi8(_mm256_and_si256(c0, c1)) == -1
                        };
                        if fast_pair {
                            let a0 = _mm256_and_si256(_mm256_shuffle_epi8(_mm256_broadcastq_epi64(_mm_loadl_epi64(pref_cov.add(row_off) as *const __m128i)), shuf_lo), lane_mask);
                            _mm256_storeu_si256(dst_ptr as *mut __m256i, blend_gray_8!(d0, a0));
                            let a1 = _mm256_and_si256(_mm256_shuffle_epi8(_mm256_broadcastq_epi64(_mm_loadl_epi64(pref_cov.add(row_off + w) as *const __m128i)), shuf_lo), lane_mask);
                            _mm256_storeu_si256(dst_ptr1 as *mut __m256i, blend_gray_8!(d1, a1));
                        } else {
                            for (dp, ro) in [(dst_ptr, row_off), (dst_ptr1, row_off + w)] {
                                let d8 = _mm256_loadu_si256(dp as *const __m256i);
                                let d_le = _mm256_and_si256(d8, lane_mask);
                                let d_ge = _mm256_or_si256(d8, inv_mask);
                                let cptr = if PREFER_LIFTED {
                                    if _mm256_movemask_epi8(_mm256_cmpeq_epi8(_mm256_max_epu8(d_le, vsrc_le), vsrc_le)) == -1 {
                                        Some(pref_cov)
                                    } else if _mm256_movemask_epi8(_mm256_cmpeq_epi8(_mm256_min_epu8(d_ge, vsrc_ge), vsrc_ge)) == -1 {
                                        Some(alt_cov)
                                    } else {
                                        None
                                    }
                                } else if _mm256_movemask_epi8(_mm256_cmpeq_epi8(_mm256_min_epu8(d_ge, vsrc_ge), vsrc_ge)) == -1 {
                                    Some(pref_cov)
                                } else if _mm256_movemask_epi8(_mm256_cmpeq_epi8(_mm256_max_epu8(d_le, vsrc_le), vsrc_le)) == -1 {
                                    Some(alt_cov)
                                } else {
                                    None
                                };
                                if let Some(cp) = cptr {
                                    let a8 = _mm256_and_si256(_mm256_shuffle_epi8(_mm256_broadcastq_epi64(_mm_loadl_epi64(cp.add(ro) as *const __m128i)), shuf_lo), lane_mask);
                                    _mm256_storeu_si256(dp as *mut __m256i, blend_gray_8!(d8, a8));
                                } else {
                                    let rp = base_rcov.add(ro);
                                    for k in 0..count {
                                        let a = *rp.add(k);
                                        if a == 0 { continue; }
                                        let p = dp.add(k);
                                        if a == 255 { *p = color; continue; }
                                        let d = *p;
                                        if ground.0 != d { ground = (d, text_l > luminance_fast(lin, d)); }
                                        let val = if ground.1 { lift[a as usize] as u32 } else { a as u32 };
                                        *p = blend(d, color, val);
                                    }
                                }
                            }
                        }
                        dst_ptr = dst_ptr.add(width * 2);
                        row_off += w * 2;
                        rem -= 2;
                    }
                    if rem == 1 {
                        let d8 = _mm256_loadu_si256(dst_ptr as *const __m256i);
                        let d_le = _mm256_and_si256(d8, lane_mask);
                        let d_ge = _mm256_or_si256(d8, inv_mask);
                        let cptr = if PREFER_LIFTED {
                            if _mm256_movemask_epi8(_mm256_cmpeq_epi8(_mm256_max_epu8(d_le, vsrc_le), vsrc_le)) == -1 {
                                Some(pref_cov)
                            } else if _mm256_movemask_epi8(_mm256_cmpeq_epi8(_mm256_min_epu8(d_ge, vsrc_ge), vsrc_ge)) == -1 {
                                Some(alt_cov)
                            } else {
                                None
                            }
                        } else if _mm256_movemask_epi8(_mm256_cmpeq_epi8(_mm256_min_epu8(d_ge, vsrc_ge), vsrc_ge)) == -1 {
                            Some(pref_cov)
                        } else if _mm256_movemask_epi8(_mm256_cmpeq_epi8(_mm256_max_epu8(d_le, vsrc_le), vsrc_le)) == -1 {
                            Some(alt_cov)
                        } else {
                            None
                        };
                        if let Some(cp) = cptr {
                            let a8 = _mm256_and_si256(_mm256_shuffle_epi8(_mm256_broadcastq_epi64(_mm_loadl_epi64(cp.add(row_off) as *const __m128i)), shuf_lo), lane_mask);
                            _mm256_storeu_si256(dst_ptr as *mut __m256i, blend_gray_8!(d8, a8));
                        } else {
                            let rp = base_rcov.add(row_off);
                            for k in 0..count {
                                let a = *rp.add(k);
                                if a == 0 { continue; }
                                let p = dst_ptr.add(k);
                                if a == 255 { *p = color; continue; }
                                let d = *p;
                                if ground.0 != d { ground = (d, text_l > luminance_fast(lin, d)); }
                                let val = if ground.1 { lift[a as usize] as u32 } else { a as u32 };
                                *p = blend(d, color, val);
                            }
                        }
                    }
                } else if count >= 9 && count <= 16 && x_off + 16 <= width && (gy1 - 1) * w + gx0 + count <= gcov.len() {
                    // 3x HiDPI / mobile UI glyphs (9..=16 px wide): 2-vector overlapping or masked inline AVX2.
                    let rem_w = count - 8;
                    let lane_mask = _mm256_loadu_si256(LANE_MASKS[rem_w].as_ptr() as *const __m256i);
                    let inv_mask = _mm256_xor_si256(lane_mask, all_ones);
                    let safe16 = (gy1 - 1) * w + gx0 + 16 <= gcov.len();
                    for _ in gy0..gy1 {
                        let d0 = _mm256_loadu_si256(dst_ptr as *const __m256i);
                        let d1 = _mm256_loadu_si256(dst_ptr.add(8) as *const __m256i);
                        let mono_pref = if PREFER_LIFTED {
                            let ok0 = _mm256_cmpeq_epi8(_mm256_max_epu8(d0, vsrc_le), vsrc_le);
                            let ok1 = _mm256_cmpeq_epi8(_mm256_max_epu8(_mm256_and_si256(d1, lane_mask), vsrc_le), vsrc_le);
                            _mm256_movemask_epi8(_mm256_and_si256(ok0, ok1)) == -1
                        } else {
                            let ok0 = _mm256_cmpeq_epi8(_mm256_min_epu8(d0, vsrc_ge), vsrc_ge);
                            let ok1 = _mm256_cmpeq_epi8(_mm256_min_epu8(_mm256_or_si256(d1, inv_mask), vsrc_ge), vsrc_ge);
                            _mm256_movemask_epi8(_mm256_and_si256(ok0, ok1)) == -1
                        };
                        let cptr = if mono_pref {
                            Some(pref_cov)
                        } else {
                            let mono_alt = if PREFER_LIFTED {
                                let ok0 = _mm256_cmpeq_epi8(_mm256_min_epu8(d0, vsrc_ge), vsrc_ge);
                                let ok1 = _mm256_cmpeq_epi8(_mm256_min_epu8(_mm256_or_si256(d1, inv_mask), vsrc_ge), vsrc_ge);
                                _mm256_movemask_epi8(_mm256_and_si256(ok0, ok1)) == -1
                            } else {
                                let ok0 = _mm256_cmpeq_epi8(_mm256_max_epu8(d0, vsrc_le), vsrc_le);
                                let ok1 = _mm256_cmpeq_epi8(_mm256_max_epu8(_mm256_and_si256(d1, lane_mask), vsrc_le), vsrc_le);
                                _mm256_movemask_epi8(_mm256_and_si256(ok0, ok1)) == -1
                            };
                            if mono_alt { Some(alt_cov) } else { None }
                        };
                        if let Some(cp) = cptr {
                            let a0 = _mm256_shuffle_epi8(_mm256_broadcastq_epi64(_mm_loadl_epi64(cp.add(row_off) as *const __m128i)), shuf_lo);
                            _mm256_storeu_si256(dst_ptr as *mut __m256i, blend_gray_8!(d0, a0));
                            let raw_tail = if safe16 {
                                _mm_loadl_epi64(cp.add(row_off + 8) as *const __m128i)
                            } else {
                                // Shift down overlapping [count-8..count) load so low `rem_w` bytes hold [8..count).
                                let v = std::ptr::read_unaligned(cp.add(row_off + count - 8) as *const u64) >> ((8 - rem_w) * 8);
                                _mm_cvtsi64_si128(v as i64)
                            };
                            let a1 = _mm256_and_si256(_mm256_shuffle_epi8(_mm256_broadcastq_epi64(raw_tail), shuf_lo), lane_mask);
                            _mm256_storeu_si256(dst_ptr.add(8) as *mut __m256i, blend_gray_8!(d1, a1));
                        } else {
                            let rp = base_rcov.add(row_off);
                            for k in 0..count {
                                let a = *rp.add(k);
                                if a == 0 { continue; }
                                let p = dst_ptr.add(k);
                                if a == 255 { *p = color; continue; }
                                let d = *p;
                                if ground.0 != d { ground = (d, text_l > luminance_fast(lin, d)); }
                                let val = if ground.1 { lift[a as usize] as u32 } else { a as u32 };
                                *p = blend(d, color, val);
                            }
                        }
                        dst_ptr = dst_ptr.add(width);
                        row_off += w;
                    }
                } else {
                    for _ in gy0..gy1 {
                        let rp = base_rcov.add(row_off);
                        let mut k = 0usize;
                        while k + 8 <= count {
                            let d8 = _mm256_loadu_si256(dst_ptr.add(k) as *const __m256i);
                            let cptr = if PREFER_LIFTED {
                                if _mm256_movemask_epi8(_mm256_cmpeq_epi8(_mm256_max_epu8(d8, vsrc_le), vsrc_le)) == -1 {
                                    Some(pref_cov)
                                } else if _mm256_movemask_epi8(_mm256_cmpeq_epi8(_mm256_min_epu8(d8, vsrc_ge), vsrc_ge)) == -1 {
                                    Some(alt_cov)
                                } else {
                                    None
                                }
                            } else if _mm256_movemask_epi8(_mm256_cmpeq_epi8(_mm256_min_epu8(d8, vsrc_ge), vsrc_ge)) == -1 {
                                Some(pref_cov)
                            } else if _mm256_movemask_epi8(_mm256_cmpeq_epi8(_mm256_max_epu8(d8, vsrc_le), vsrc_le)) == -1 {
                                Some(alt_cov)
                            } else {
                                None
                            };
                            if let Some(cp) = cptr {
                                let a8 = _mm256_shuffle_epi8(_mm256_broadcastq_epi64(_mm_loadl_epi64(cp.add(row_off + k) as *const __m128i)), shuf_lo);
                                _mm256_storeu_si256(dst_ptr.add(k) as *mut __m256i, blend_gray_8!(d8, a8));
                            } else {
                                for j in 0..8 {
                                    let a = *rp.add(k + j);
                                    if a == 0 { continue; }
                                    let p = dst_ptr.add(k + j);
                                    if a == 255 { *p = color; continue; }
                                    let d = *p;
                                    if ground.0 != d { ground = (d, text_l > luminance_fast(lin, d)); }
                                    let val = if ground.1 { lift[a as usize] as u32 } else { a as u32 };
                                    *p = blend(d, color, val);
                                }
                            }
                            k += 8;
                        }
                        while k < count {
                            let a = *rp.add(k);
                            if a != 0 {
                                let p = dst_ptr.add(k);
                                if a == 255 {
                                    *p = color;
                                } else {
                                    let d = *p;
                                    if ground.0 != d { ground = (d, text_l > luminance_fast(lin, d)); }
                                    let val = if ground.1 { lift[a as usize] as u32 } else { a as u32 };
                                    *p = blend(d, color, val);
                                }
                            }
                            k += 1;
                        }
                        dst_ptr = dst_ptr.add(width);
                        row_off += w;
                    }
                }
            }
        }
        x += m.advance_width;
    }
    x.round() as i32
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
#[allow(clippy::too_many_arguments)]
unsafe fn text_str_gray_avx2<const PREFER_LIFTED: bool>(
    pixels: &mut [u32],
    width: usize,
    font: &mut UiFont,
    text: &str,
    x: f32,
    y: i32,
    color: u32,
    text_l: f32,
    lin: &[u16; 256],
    lift: &[u8; 256],
    bounds: (i32, i32, i32, i32),
) -> i32 {
    text_iter_gray_avx2::<PREFER_LIFTED>(pixels, width, font, text.chars(), x, y, color, text_l, lin, lift, bounds)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
#[allow(clippy::too_many_arguments)]
unsafe fn text_chars_gray_avx2<const PREFER_LIFTED: bool>(
    pixels: &mut [u32],
    width: usize,
    font: &mut UiFont,
    chars: &[char],
    x: f32,
    y: i32,
    color: u32,
    text_l: f32,
    lin: &[u16; 256],
    lift: &[u8; 256],
    bounds: (i32, i32, i32, i32),
) -> i32 {
    text_iter_gray_avx2::<PREFER_LIFTED>(pixels, width, font, chars.iter().copied(), x, y, color, text_l, lin, lift, bounds)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
#[allow(clippy::too_many_arguments)]
unsafe fn text_str_lcd_avx2<const PREFER_LIFTED: bool>(
    pixels: &mut [u32],
    width: usize,
    font: &mut UiFont,
    text: &str,
    x: f32,
    y: i32,
    color: u32,
    text_l: f32,
    lin: &[u16; 256],
    lift: &[u8; 256],
    bounds: (i32, i32, i32, i32),
) -> i32 {
    text_iter_lcd_avx2::<PREFER_LIFTED>(pixels, width, font, text.chars(), x, y, color, text_l, lin, lift, bounds)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
#[allow(clippy::too_many_arguments)]
unsafe fn text_chars_lcd_avx2<const PREFER_LIFTED: bool>(
    pixels: &mut [u32],
    width: usize,
    font: &mut UiFont,
    chars: &[char],
    x: f32,
    y: i32,
    color: u32,
    text_l: f32,
    lin: &[u16; 256],
    lift: &[u8; 256],
    bounds: (i32, i32, i32, i32),
) -> i32 {
    text_iter_lcd_avx2::<PREFER_LIFTED>(pixels, width, font, chars.iter().copied(), x, y, color, text_l, lin, lift, bounds)
}

/// Fast inline SSE2 arbitrary-destination LCD glyph blender (always available on
/// x86_64, zero `vzeroupper` overhead, inlines directly into `Canvas::text` / `text_chars`).
///
/// Uses an exact component-wise monotonicity theorem:
/// - If every channel of `d` satisfies `d_c <= fg_c`: either `d == fg` (where any alpha
///   blends `fg` to `fg`) or `luminance(d) < luminance(fg)`, so `cov_lifted` is exact.
/// - If every channel of `d` satisfies `d_c >= fg_c`: either `d == fg` or
///   `luminance(d) > luminance(fg)`, so `cov` is exact.
/// - Otherwise falls back to exact scalar WCAG luminance per pixel.
///
/// Loads only the predicted coverage buffer (`lcov` for light text, `rcov` for dark text)
/// and runs branchlessly on 4-pixel and 2-pixel chunks (no unpredictable `cov == 0` branches!).
#[cfg(target_arch = "x86_64")]
#[inline(always)]
#[allow(clippy::too_many_arguments)]
unsafe fn blend_lcd_sse2_inline(
    pixels: &mut [u32],
    width: usize,
    cov: &[u8],
    cov_lifted: &[u8],
    w: usize,
    gx: i32,
    gy: i32,
    gx0: usize,
    gy0: usize,
    gy1: usize,
    count: usize,
    color: u32,
    text_l: f32,
    prefer_lifted: bool,
    lin: &[u16; 256],
    lift: &[u8; 256],
) {
    use std::arch::x86_64::*;
    let zero = _mm_setzero_si128();
    let v128 = _mm_set1_epi16(128);
    let vsrc = _mm_set1_epi32(color as i32);
    let vsrc16 = _mm_unpacklo_epi8(vsrc, zero);
    let vmask = _mm_set1_epi32(0x00FF_FFFF);
    let (sr, sg, sb) = ((color >> 16) & 0xFF, (color >> 8) & 0xFF, color & 0xFF);

    let base_dst = pixels.as_mut_ptr();
    let base_rcov = cov.as_ptr();
    let base_lcov = cov_lifted.as_ptr();
    let x_off = (gx + gx0 as i32) as usize;

    for row in gy0..gy1 {
        let dst_ptr = base_dst.add((gy + row as i32) as usize * width + x_off);
        let row_off = (row * w + gx0) * 4;
        let rcov_ptr = base_rcov.add(row_off);
        let lcov_ptr = base_lcov.add(row_off);
        let mut i = 0usize;

        while i + 4 <= count {
            let d4 = _mm_and_si128(_mm_loadu_si128(dst_ptr.add(i) as *const __m128i), vmask);
            let a4 = if prefer_lifted {
                if _mm_movemask_epi8(_mm_cmpeq_epi8(_mm_max_epu8(d4, vsrc), vsrc)) == 0xFFFF {
                    Some(_mm_loadu_si128(lcov_ptr.add(i * 4) as *const __m128i))
                } else if _mm_movemask_epi8(_mm_cmpeq_epi8(_mm_min_epu8(d4, vsrc), vsrc)) == 0xFFFF {
                    Some(_mm_loadu_si128(rcov_ptr.add(i * 4) as *const __m128i))
                } else {
                    None
                }
            } else if _mm_movemask_epi8(_mm_cmpeq_epi8(_mm_min_epu8(d4, vsrc), vsrc)) == 0xFFFF {
                Some(_mm_loadu_si128(rcov_ptr.add(i * 4) as *const __m128i))
            } else if _mm_movemask_epi8(_mm_cmpeq_epi8(_mm_max_epu8(d4, vsrc), vsrc)) == 0xFFFF {
                Some(_mm_loadu_si128(lcov_ptr.add(i * 4) as *const __m128i))
            } else {
                None
            };
            if let Some(a4) = a4 {
                let d_lo = _mm_unpacklo_epi8(d4, zero);
                let d_hi = _mm_unpackhi_epi8(d4, zero);
                let a_lo = _mm_unpacklo_epi8(a4, zero);
                let a_hi = _mm_unpackhi_epi8(a4, zero);
                // Exact mod-65536 1-multiply blend: (255*d + 128) + (s - d)*a
                let base_lo = _mm_add_epi16(_mm_sub_epi16(_mm_slli_epi16(d_lo, 8), d_lo), v128);
                let base_hi = _mm_add_epi16(_mm_sub_epi16(_mm_slli_epi16(d_hi, 8), d_hi), v128);
                let p_lo = _mm_add_epi16(base_lo, _mm_mullo_epi16(_mm_sub_epi16(vsrc16, d_lo), a_lo));
                let p_hi = _mm_add_epi16(base_hi, _mm_mullo_epi16(_mm_sub_epi16(vsrc16, d_hi), a_hi));
                let r_lo = _mm_srli_epi16(_mm_add_epi16(p_lo, _mm_srli_epi16(p_lo, 8)), 8);
                let r_hi = _mm_srli_epi16(_mm_add_epi16(p_hi, _mm_srli_epi16(p_hi, 8)), 8);
                _mm_storeu_si128(dst_ptr.add(i) as *mut __m128i, _mm_packus_epi16(r_lo, r_hi));
            } else {
                for k in 0..4 {
                    blend_lcd_scalar_pixel(dst_ptr.add(i + k), rcov_ptr.add((i + k) * 4), color, sr, sg, sb, text_l, lin, lift);
                }
            }
            i += 4;
        }

        if i + 2 <= count {
            let d2 = _mm_and_si128(_mm_loadl_epi64(dst_ptr.add(i) as *const __m128i), vmask);
            let a2 = if prefer_lifted {
                if (_mm_movemask_epi8(_mm_cmpeq_epi8(_mm_max_epu8(d2, vsrc), vsrc)) & 0xFF) == 0xFF {
                    Some(_mm_loadl_epi64(lcov_ptr.add(i * 4) as *const __m128i))
                } else if (_mm_movemask_epi8(_mm_cmpeq_epi8(_mm_min_epu8(d2, vsrc), vsrc)) & 0xFF) == 0xFF {
                    Some(_mm_loadl_epi64(rcov_ptr.add(i * 4) as *const __m128i))
                } else {
                    None
                }
            } else if (_mm_movemask_epi8(_mm_cmpeq_epi8(_mm_min_epu8(d2, vsrc), vsrc)) & 0xFF) == 0xFF {
                Some(_mm_loadl_epi64(rcov_ptr.add(i * 4) as *const __m128i))
            } else if (_mm_movemask_epi8(_mm_cmpeq_epi8(_mm_max_epu8(d2, vsrc), vsrc)) & 0xFF) == 0xFF {
                Some(_mm_loadl_epi64(lcov_ptr.add(i * 4) as *const __m128i))
            } else {
                None
            };
            if let Some(a2) = a2 {
                let d_lo = _mm_unpacklo_epi8(d2, zero);
                let a_lo = _mm_unpacklo_epi8(a2, zero);
                let base_lo = _mm_add_epi16(_mm_sub_epi16(_mm_slli_epi16(d_lo, 8), d_lo), v128);
                let p_lo = _mm_add_epi16(base_lo, _mm_mullo_epi16(_mm_sub_epi16(vsrc16, d_lo), a_lo));
                let r_lo = _mm_srli_epi16(_mm_add_epi16(p_lo, _mm_srli_epi16(p_lo, 8)), 8);
                _mm_storel_epi64(dst_ptr.add(i) as *mut __m128i, _mm_packus_epi16(r_lo, zero));
            } else {
                blend_lcd_scalar_pixel(dst_ptr.add(i), rcov_ptr.add(i * 4), color, sr, sg, sb, text_l, lin, lift);
                blend_lcd_scalar_pixel(dst_ptr.add(i + 1), rcov_ptr.add((i + 1) * 4), color, sr, sg, sb, text_l, lin, lift);
            }
            i += 2;
        }

        if i < count {
            let o = i * 4;
            let (ab, ag, ar) = (*rcov_ptr.add(o), *rcov_ptr.add(o + 1), *rcov_ptr.add(o + 2));
            if (ab | ag | ar) != 0 {
                let p = dst_ptr.add(i);
                if (ab & ag & ar) == 255 {
                    *p = color;
                } else {
                    let d = *p;
                    let (dr, dg, db) = ((d >> 16) & 0xFF, (d >> 8) & 0xFF, d & 0xFF);
                    let is_light = if dr <= sr && dg <= sg && db <= sb {
                        true
                    } else if dr >= sr && dg >= sg && db >= sb {
                        false
                    } else {
                        text_l > luminance_fast(lin, d)
                    };
                    let (kb, kg, kr) = if is_light {
                        (*lcov_ptr.add(o) as u32, *lcov_ptr.add(o + 1) as u32, *lcov_ptr.add(o + 2) as u32)
                    } else {
                        (ab as u32, ag as u32, ar as u32)
                    };
                    let r = div255(sr * kr + dr * (255 - kr));
                    let g = div255(sg * kg + dg * (255 - kg));
                    let b = div255(sb * kb + db * (255 - kb));
                    *p = (r << 16) | (g << 8) | b;
                }
            }
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[inline(always)]
#[allow(clippy::too_many_arguments)]
unsafe fn blend_lcd_scalar_pixel(
    p: *mut u32,
    rcov: *const u8,
    color: u32,
    sr: u32,
    sg: u32,
    sb: u32,
    text_l: f32,
    lin: &[u16; 256],
    lift: &[u8; 256],
) {
    let (ab, ag, ar) = (*rcov, *rcov.add(1), *rcov.add(2));
    if (ab | ag | ar) == 0 {
        return;
    }
    if (ab & ag & ar) == 255 {
        *p = color;
        return;
    }
    let d = *p;
    let is_light = text_l > luminance_fast(lin, d);
    let (kb, kg, kr) = if is_light {
        (lift[ab as usize] as u32, lift[ag as usize] as u32, lift[ar as usize] as u32)
    } else {
        (ab as u32, ag as u32, ar as u32)
    };
    let r = div255(sr * kr + ((d >> 16) & 0xFF) * (255 - kr));
    let g = div255(sg * kg + ((d >> 8) & 0xFF) * (255 - kg));
    let b = div255(sb * kb + (d & 0xFF) * (255 - kb));
    *p = (r << 16) | (g << 8) | b;
}

#[cfg(target_arch = "aarch64")]
#[inline(always)]
unsafe fn neon_div255_pair(lo: std::arch::aarch64::uint16x8_t, hi: std::arch::aarch64::uint16x8_t) -> std::arch::aarch64::uint8x16_t {
    use std::arch::aarch64::*;
    let v128 = vdupq_n_u16(128);
    let p_lo = vaddq_u16(lo, v128);
    let p_hi = vaddq_u16(hi, v128);
    let r_lo = vshrn_n_u16::<8>(vaddq_u16(p_lo, vshrq_n_u16::<8>(p_lo)));
    let r_hi = vshrn_n_u16::<8>(vaddq_u16(p_hi, vshrq_n_u16::<8>(p_hi)));
    vcombine_u8(r_lo, r_hi)
}

#[cfg(target_arch = "aarch64")]
#[inline]
unsafe fn blend_span_alpha_neon(dst: &mut [u32], color: u32, alpha: u32) {
    use std::arch::aarch64::*;
    let len = dst.len();
    let ptr = dst.as_mut_ptr();
    let a8 = alpha as u8;
    let inv8 = (255 - alpha) as u8;
    let sb = (color & 0xFF) as u16;
    let sg = ((color >> 8) & 0xFF) as u16;
    let sr = ((color >> 16) & 0xFF) as u16;
    let v_sb = vdupq_n_u16(sb * alpha as u16);
    let v_sg = vdupq_n_u16(sg * alpha as u16);
    let v_sr = vdupq_n_u16(sr * alpha as u16);
    let v_inv = vdup_n_u8(inv8);
    let v_zero = vdupq_n_u8(0);
    let _ = a8;
    let mut i = 0usize;
    while i + 16 <= len {
        let d = vld4q_u8(ptr.add(i) as *const u8);
        let b_lo = vmlal_u8(v_sb, vget_low_u8(d.0), v_inv);
        let b_hi = vmlal_u8(v_sb, vget_high_u8(d.0), v_inv);
        let g_lo = vmlal_u8(v_sg, vget_low_u8(d.1), v_inv);
        let g_hi = vmlal_u8(v_sg, vget_high_u8(d.1), v_inv);
        let r_lo = vmlal_u8(v_sr, vget_low_u8(d.2), v_inv);
        let r_hi = vmlal_u8(v_sr, vget_high_u8(d.2), v_inv);
        let out = uint8x16x4_t(
            neon_div255_pair(b_lo, b_hi),
            neon_div255_pair(g_lo, g_hi),
            neon_div255_pair(r_lo, r_hi),
            v_zero,
        );
        vst4q_u8(ptr.add(i) as *mut u8, out);
        i += 16;
    }
    while i < len {
        let p = ptr.add(i);
        *p = blend(*p, color, alpha);
        i += 1;
    }
}

#[cfg(target_arch = "aarch64")]
#[inline]
unsafe fn blend_blit_rect_neon(
    mut dst: *mut u32,
    dst_stride: usize,
    mut src: *const u32,
    src_stride: usize,
    span_w: usize,
    rows: usize,
    alpha: u32,
) {
    use std::arch::aarch64::*;
    let v_a = vdup_n_u8(alpha as u8);
    let v_inv = vdup_n_u8((255 - alpha) as u8);
    let v_zero = vdupq_n_u8(0);
    for _ in 0..rows {
        let mut i = 0usize;
        while i + 16 <= span_w {
            let d = vld4q_u8(dst.add(i) as *const u8);
            let s = vld4q_u8(src.add(i) as *const u8);
            let b_lo = vmlal_u8(vmull_u8(vget_low_u8(s.0), v_a), vget_low_u8(d.0), v_inv);
            let b_hi = vmlal_u8(vmull_u8(vget_high_u8(s.0), v_a), vget_high_u8(d.0), v_inv);
            let g_lo = vmlal_u8(vmull_u8(vget_low_u8(s.1), v_a), vget_low_u8(d.1), v_inv);
            let g_hi = vmlal_u8(vmull_u8(vget_high_u8(s.1), v_a), vget_high_u8(d.1), v_inv);
            let r_lo = vmlal_u8(vmull_u8(vget_low_u8(s.2), v_a), vget_low_u8(d.2), v_inv);
            let r_hi = vmlal_u8(vmull_u8(vget_high_u8(s.2), v_a), vget_high_u8(d.2), v_inv);
            let out = uint8x16x4_t(
                neon_div255_pair(b_lo, b_hi),
                neon_div255_pair(g_lo, g_hi),
                neon_div255_pair(r_lo, r_hi),
                v_zero,
            );
            vst4q_u8(dst.add(i) as *mut u8, out);
            i += 16;
        }
        while i < span_w {
            let p = dst.add(i);
            *p = blend(*p, *src.add(i), alpha);
            i += 1;
        }
        dst = dst.add(dst_stride);
        src = src.add(src_stride);
    }
}

#[cfg(target_arch = "aarch64")]
#[inline]
unsafe fn blend_argb_row_neon(dst: *mut u32, src: *const u32, len: usize) {
    use std::arch::aarch64::*;
    let v_255 = vdupq_n_u8(255);
    let v_zero = vdupq_n_u8(0);
    let mut i = 0usize;
    while i + 16 <= len {
        let s = vld4q_u8(src.add(i) as *const u8);
        if vminvq_u8(s.3) == 255 {
            vst4q_u8(dst.add(i) as *mut u8, uint8x16x4_t(s.0, s.1, s.2, v_zero));
        } else if vmaxvq_u8(s.3) != 0 {
            let d = vld4q_u8(dst.add(i) as *const u8);
            let inv = vsubq_u8(v_255, s.3);
            let a_lo = vget_low_u8(s.3);
            let a_hi = vget_high_u8(s.3);
            let i_lo = vget_low_u8(inv);
            let i_hi = vget_high_u8(inv);
            let b_lo = vmlal_u8(vmull_u8(vget_low_u8(s.0), a_lo), vget_low_u8(d.0), i_lo);
            let b_hi = vmlal_u8(vmull_u8(vget_high_u8(s.0), a_hi), vget_high_u8(d.0), i_hi);
            let g_lo = vmlal_u8(vmull_u8(vget_low_u8(s.1), a_lo), vget_low_u8(d.1), i_lo);
            let g_hi = vmlal_u8(vmull_u8(vget_high_u8(s.1), a_hi), vget_high_u8(d.1), i_hi);
            let r_lo = vmlal_u8(vmull_u8(vget_low_u8(s.2), a_lo), vget_low_u8(d.2), i_lo);
            let r_hi = vmlal_u8(vmull_u8(vget_high_u8(s.2), a_hi), vget_high_u8(d.2), i_hi);
            let out = uint8x16x4_t(
                neon_div255_pair(b_lo, b_hi),
                neon_div255_pair(g_lo, g_hi),
                neon_div255_pair(r_lo, r_hi),
                v_zero,
            );
            vst4q_u8(dst.add(i) as *mut u8, out);
        }
        i += 16;
    }
    while i < len {
        let s = *src.add(i);
        let a = s >> 24;
        if a >= 255 {
            *dst.add(i) = s & 0x00FF_FFFF;
        } else if a > 0 {
            *dst.add(i) = blend(*dst.add(i), s & 0x00FF_FFFF, a);
        }
        i += 1;
    }
}

#[cfg(target_arch = "aarch64")]
#[inline]
unsafe fn render_solid_gray_neon(out: &mut [u32], fast_cov: &[u8], fg: u32, bg: u32) {
    use std::arch::aarch64::*;
    let n = out.len().min(fast_cov.len());
    let dst = out.as_mut_ptr();
    let src = fast_cov.as_ptr();
    let v_255 = vdupq_n_u8(255);
    let v_zero = vdupq_n_u8(0);
    let v_sb = vdup_n_u8((fg & 0xFF) as u8);
    let v_sg = vdup_n_u8(((fg >> 8) & 0xFF) as u8);
    let v_sr = vdup_n_u8(((fg >> 16) & 0xFF) as u8);
    let v_db = vdup_n_u8((bg & 0xFF) as u8);
    let v_dg = vdup_n_u8(((bg >> 8) & 0xFF) as u8);
    let v_dr = vdup_n_u8(((bg >> 16) & 0xFF) as u8);
    let mut i = 0usize;
    while i + 16 <= n {
        let k = vld1q_u8(src.add(i));
        let inv = vsubq_u8(v_255, k);
        let k_lo = vget_low_u8(k);
        let k_hi = vget_high_u8(k);
        let i_lo = vget_low_u8(inv);
        let i_hi = vget_high_u8(inv);
        let b_lo = vmlal_u8(vmull_u8(v_sb, k_lo), v_db, i_lo);
        let b_hi = vmlal_u8(vmull_u8(v_sb, k_hi), v_db, i_hi);
        let g_lo = vmlal_u8(vmull_u8(v_sg, k_lo), v_dg, i_lo);
        let g_hi = vmlal_u8(vmull_u8(v_sg, k_hi), v_dg, i_hi);
        let r_lo = vmlal_u8(vmull_u8(v_sr, k_lo), v_dr, i_lo);
        let r_hi = vmlal_u8(vmull_u8(v_sr, k_hi), v_dr, i_hi);
        vst4q_u8(
            dst.add(i) as *mut u8,
            uint8x16x4_t(
                neon_div255_pair(b_lo, b_hi),
                neon_div255_pair(g_lo, g_hi),
                neon_div255_pair(r_lo, r_hi),
                v_zero,
            ),
        );
        i += 16;
    }
    while i < n {
        let k = *src.add(i) as u32;
        *dst.add(i) = if k == 0 { bg } else if k == 255 { fg } else { blend(bg, fg, k) };
        i += 1;
    }
}

#[cfg(target_arch = "aarch64")]
#[inline]
unsafe fn render_solid_lcd_neon(out: &mut [u32], fast_cov: &[u8], fg: u32, bg: u32) {
    use std::arch::aarch64::*;
    let n = out.len().min(fast_cov.len() / 4);
    let dst = out.as_mut_ptr();
    let src = fast_cov.as_ptr();
    let v_255 = vdupq_n_u8(255);
    let v_zero = vdupq_n_u8(0);
    let v_sb = vdup_n_u8((fg & 0xFF) as u8);
    let v_sg = vdup_n_u8(((fg >> 8) & 0xFF) as u8);
    let v_sr = vdup_n_u8(((fg >> 16) & 0xFF) as u8);
    let v_db = vdup_n_u8((bg & 0xFF) as u8);
    let v_dg = vdup_n_u8(((bg >> 8) & 0xFF) as u8);
    let v_dr = vdup_n_u8(((bg >> 16) & 0xFF) as u8);
    let mut i = 0usize;
    while i + 16 <= n {
        let cov = vld4q_u8(src.add(i * 4));
        let inv_b = vsubq_u8(v_255, cov.0);
        let inv_g = vsubq_u8(v_255, cov.1);
        let inv_r = vsubq_u8(v_255, cov.2);
        let b_lo = vmlal_u8(vmull_u8(v_sb, vget_low_u8(cov.0)), v_db, vget_low_u8(inv_b));
        let b_hi = vmlal_u8(vmull_u8(v_sb, vget_high_u8(cov.0)), v_db, vget_high_u8(inv_b));
        let g_lo = vmlal_u8(vmull_u8(v_sg, vget_low_u8(cov.1)), v_dg, vget_low_u8(inv_g));
        let g_hi = vmlal_u8(vmull_u8(v_sg, vget_high_u8(cov.1)), v_dg, vget_high_u8(inv_g));
        let r_lo = vmlal_u8(vmull_u8(v_sr, vget_low_u8(cov.2)), v_dr, vget_low_u8(inv_r));
        let r_hi = vmlal_u8(vmull_u8(v_sr, vget_high_u8(cov.2)), v_dr, vget_high_u8(inv_r));
        vst4q_u8(
            dst.add(i) as *mut u8,
            uint8x16x4_t(
                neon_div255_pair(b_lo, b_hi),
                neon_div255_pair(g_lo, g_hi),
                neon_div255_pair(r_lo, r_hi),
                v_zero,
            ),
        );
        i += 16;
    }
    let (sr, sg, sb) = ((fg >> 16) & 0xFF, (fg >> 8) & 0xFF, fg & 0xFF);
    let (dr, dg, db) = ((bg >> 16) & 0xFF, (bg >> 8) & 0xFF, bg & 0xFF);
    while i < n {
        let o = i * 4;
        let (kb, kg, kr) = (*src.add(o) as u32, *src.add(o + 1) as u32, *src.add(o + 2) as u32);
        *dst.add(i) = if (kb | kg | kr) == 0 {
            bg
        } else if (kb & kg & kr) == 255 {
            fg
        } else {
            let r = div255(sr * kr + dr * (255 - kr));
            let g = div255(sg * kg + dg * (255 - kg));
            let b = div255(sb * kb + db * (255 - kb));
            (r << 16) | (g << 8) | b
        };
        i += 1;
    }
}

#[inline(always)]
pub(crate) fn blend_span_alpha(dst: &mut [u32], color: u32, alpha: u32) {
    if alpha >= 255 {
        dst.fill(color);
        return;
    }
    if alpha == 0 || dst.is_empty() {
        return;
    }
    #[cfg(target_arch = "x86_64")]
    {
        if dst.len() >= 8 && has_avx2() {
            unsafe {
                blend_span_alpha_avx2(dst, color, alpha);
            }
            return;
        }
    }
    #[cfg(target_arch = "aarch64")]
    {
        if dst.len() >= 16 {
            unsafe {
                blend_span_alpha_neon(dst, color, alpha);
            }
            return;
        }
    }
    for p in dst {
        *p = blend(*p, color, alpha);
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn blend_span_alpha_avx2(dst: &mut [u32], color: u32, alpha: u32) {
    use std::arch::x86_64::*;
    let color = color & 0x00FF_FFFF;
    let vinv = _mm256_set1_epi16((255 - alpha) as i16);
    let v257 = _mm256_set1_epi16(257);
    let mask_rb = _mm256_set1_epi16(0x00FF);
    let mask_g = _mm256_set1_epi32(0x0000_00FF);
    let vsrc_rb = _mm256_set1_epi32((color & 0x00FF_00FF) as i32);
    let vsrc_g = _mm256_set1_epi32(((color >> 8) & 0xFF) as i32);
    let va = _mm256_set1_epi16(alpha as i16);
    let v128 = _mm256_set1_epi16(128);
    let vadd_rb = _mm256_add_epi16(_mm256_mullo_epi16(vsrc_rb, va), v128);
    let vadd_g = _mm256_add_epi16(_mm256_mullo_epi16(vsrc_g, va), v128);
    let len = dst.len();
    let ptr = dst.as_mut_ptr();
    let mut i = 0usize;
    while i + 16 <= len {
        let d0 = _mm256_loadu_si256(ptr.add(i) as *const __m256i);
        let d1 = _mm256_loadu_si256(ptr.add(i + 8) as *const __m256i);
        let d0_rb = _mm256_and_si256(d0, mask_rb);
        let d0_g = _mm256_and_si256(_mm256_srli_epi16(d0, 8), mask_g);
        let d1_rb = _mm256_and_si256(d1, mask_rb);
        let d1_g = _mm256_and_si256(_mm256_srli_epi16(d1, 8), mask_g);
        let r0_rb = _mm256_mulhi_epu16(_mm256_add_epi16(vadd_rb, _mm256_mullo_epi16(d0_rb, vinv)), v257);
        let r0_g = _mm256_slli_epi16(_mm256_mulhi_epu16(_mm256_add_epi16(vadd_g, _mm256_mullo_epi16(d0_g, vinv)), v257), 8);
        let r1_rb = _mm256_mulhi_epu16(_mm256_add_epi16(vadd_rb, _mm256_mullo_epi16(d1_rb, vinv)), v257);
        let r1_g = _mm256_slli_epi16(_mm256_mulhi_epu16(_mm256_add_epi16(vadd_g, _mm256_mullo_epi16(d1_g, vinv)), v257), 8);
        _mm256_storeu_si256(ptr.add(i) as *mut __m256i, _mm256_or_si256(r0_rb, r0_g));
        _mm256_storeu_si256(ptr.add(i + 8) as *mut __m256i, _mm256_or_si256(r1_rb, r1_g));
        i += 16;
    }
    while i + 8 <= len {
        let d0 = _mm256_loadu_si256(ptr.add(i) as *const __m256i);
        let d0_rb = _mm256_and_si256(d0, mask_rb);
        let d0_g = _mm256_and_si256(_mm256_srli_epi16(d0, 8), mask_g);
        let r0_rb = _mm256_mulhi_epu16(_mm256_add_epi16(vadd_rb, _mm256_mullo_epi16(d0_rb, vinv)), v257);
        let r0_g = _mm256_slli_epi16(_mm256_mulhi_epu16(_mm256_add_epi16(vadd_g, _mm256_mullo_epi16(d0_g, vinv)), v257), 8);
        _mm256_storeu_si256(ptr.add(i) as *mut __m256i, _mm256_or_si256(r0_rb, r0_g));
        i += 8;
    }
    while i < len {
        let p = ptr.add(i);
        *p = blend(*p, color, alpha);
        i += 1;
    }
}

/// `a` taken a share of the way to `b`, 0 to 255.
#[inline]
pub fn mix(a: u32, b: u32, share: u32) -> u32 {
    blend(a, b, share)
}

/// The color for words on `color`: white, or near black on one light
/// enough that white would be lost on it.
#[inline]
pub fn on(color: u32) -> u32 {
    let c = |shift: u32| f64::from(color >> shift & 0xFF);
    if 0.299 * c(16) + 0.587 * c(8) + 0.114 * c(0) > 160.0 {
        0x161616
    } else {
        0xFFFFFF
    }
}

impl Canvas {
    pub fn new() -> Canvas {
        Canvas { pixels: Vec::new(), width: 0, height: 0, clip: None, last_luma: (u32::MAX, u32::MAX, 0.0, false), solid_cache: None }
    }

    pub fn resize(&mut self, width: i32, height: i32) {
        self.width = width.max(1);
        self.height = height.max(1);
        // The memory kept from one size to the next: a drag goes through
        // many, and a fresh 33 MB at each (at 4K) is a page fault for every
        // 4 KB of it. Nor is it cleared: what it held is drawn over whole by
        // the full frame a new size brings.
        self.pixels.resize((self.width * self.height) as usize, 0);
    }

    /// The part of `r` that may be drawn in: on the canvas, inside the clip.
    fn bounds(&self, r: Rect) -> (i32, i32, i32, i32) {
        let (mut x0, mut y0, mut x1, mut y1) = (r.x.max(0), r.y.max(0), (r.x + r.w).min(self.width), (r.y + r.h).min(self.height));
        if let Some(c) = self.clip {
            x0 = x0.max(c.x);
            y0 = y0.max(c.y);
            x1 = x1.min(c.x + c.w);
            y1 = y1.min(c.y + c.h);
        }
        // Wholly outside: an empty range, never one turned inside out.
        (x0, y0, x1.max(x0), y1.max(y0))
    }

    pub fn fill(&mut self, r: Rect, color: u32) {
        let (x0, y0, x1, y1) = self.bounds(r);
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let width = self.width as usize;
        if x0 == 0 && x1 == self.width {
            let start = y0 as usize * width;
            let end = y1 as usize * width;
            fill_u32_fast(&mut self.pixels[start..end], color);
            return;
        }
        let x0u = x0 as usize;
        let span = (x1 - x0) as usize;
        let y0u = y0 as usize;
        let y1u = y1 as usize;
        let total = span * (y1u - y0u);
        if total >= 1_000_000 {
            let stream = total >= 4_000_000;
            FillPool::global().fill_rect(&mut self.pixels, width, x0u, span, y0u, y1u, color, stream);
            return;
        }
        #[cfg(target_arch = "x86_64")]
        if span >= 32 && has_avx2() {
            unsafe { fill_rect_avx2(self.pixels.as_mut_ptr(), width, x0u, span, y0u, y1u, color, false) };
            return;
        }
        for y in y0u..y1u {
            let row = y * width;
            self.pixels[row + x0u..row + x0u + span].fill(color);
        }
    }

    /// Shifts pixels inside `r` vertically by `dy` pixels (`dy < 0` moves content
    /// up, `dy > 0` moves content down). Uncovered edge rows are left untouched
    /// for the caller to paint.
    pub fn scroll_rect(&mut self, r: Rect, dy: i32) {
        if dy == 0 {
            return;
        }
        let (x0, y0, x1, y1) = self.bounds(r);
        let w = x1 - x0;
        let h = y1 - y0;
        let shift = dy.abs();
        if w <= 0 || h <= 0 || shift >= h {
            return;
        }
        let stride = self.width as usize;
        let x0u = x0 as usize;
        let x1u = x1 as usize;
        let wu = w as usize;
        let moved_px = wu * (h - shift) as usize;
        // Parallel column-striped AVX2 scroll for large panes (>= 500k px):
        // every thread owns a disjoint vertical column band, so in-place vertical
        // shifts are 100% race-free for any `dy`. Temporal stores (`stream = false`)
        // keep rows warm in L3 across consecutive scroll frames instead of evicting
        // them to DRAM via WC buffers.
        if moved_px >= 500_000 && wu >= 128 && self.pixels.len() >= y1 as usize * stride {
            FillPool::global().scroll(&mut self.pixels, stride, x0u, wu, y0 as usize, y1 as usize, dy, false);
            return;
        }
        if x0 == 0 && x1 == self.width {
            // Contiguous block — single memmove.
            let rows = (h - shift) as usize;
            if dy < 0 {
                let src = (y0 + shift) as usize * stride;
                let dst = y0 as usize * stride;
                self.pixels.copy_within(src..src + rows * stride, dst);
            } else {
                let src = y0 as usize * stride;
                let dst = (y0 + shift) as usize * stride;
                self.pixels.copy_within(src..src + rows * stride, dst);
            }
        } else if dy < 0 {
            for y in y0..(y1 - shift) {
                let src = (y + shift) as usize * stride;
                let dst = y as usize * stride;
                self.pixels.copy_within(src + x0u..src + x1u, dst + x0u);
            }
        } else {
            for y in ((y0 + shift)..y1).rev() {
                let src = (y - shift) as usize * stride;
                let dst = y as usize * stride;
                self.pixels.copy_within(src + x0u..src + x1u, dst + x0u);
            }
        }
    }

    /// What `r` holds now, kept to be put back with `restore`.
    pub fn save(&self, r: Rect) -> (Rect, Vec<u32>) {
        let (x0, y0, x1, y1) = (r.x.max(0), r.y.max(0), (r.x + r.w).min(self.width), (r.y + r.h).min(self.height));
        let r = Rect { x: x0, y: y0, w: (x1 - x0).max(0), h: (y1 - y0).max(0) };
        let mut px = Vec::with_capacity((r.w * r.h) as usize);
        for y in y0..y1 {
            let row = (y * self.width) as usize;
            px.extend_from_slice(&self.pixels[row + x0 as usize..row + x1 as usize]);
        }
        (r, px)
    }

    /// What `save` kept, put back where it was.
    pub fn restore(&mut self, (r, px): &(Rect, Vec<u32>)) {
        if r.x + r.w > self.width || r.y + r.h > self.height || px.len() != (r.w * r.h) as usize {
            return;
        }
        for y in 0..r.h {
            let row = ((r.y + y) * self.width + r.x) as usize;
            self.pixels[row..row + r.w as usize].copy_from_slice(&px[(y * r.w) as usize..((y + 1) * r.w) as usize]);
        }
    }

    /// `r` filled but for the holes in it (which are filled by what is
    /// drawn there): at 4K the whole canvas is 33 MB written for nothing
    /// where panes paint their own. Partitions `y0..y1` into horizontal bands
    /// at unique hole Y-edges so cuts are sorted once per band instead of once
    /// per scanline, and fills each band with AVX2 / `FillPool`.
    pub fn fill_except(&mut self, r: Rect, holes: &[Rect], color: u32) {
        let (x0, y0, x1, y1) = self.bounds(r);
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        if holes.is_empty() {
            self.fill(Rect { x: x0, y: y0, w: x1 - x0, h: y1 - y0 }, color);
            return;
        }
        let mut stack_ys = [0i32; 66];
        let mut heap_ys: Vec<i32> = Vec::new();
        let ys_slice: &[i32] = if holes.len() <= 32 {
            let mut n = 0usize;
            stack_ys[n] = y0;
            n += 1;
            stack_ys[n] = y1;
            n += 1;
            for h in holes {
                let hy0 = h.y.clamp(y0, y1);
                let hy1 = (h.y + h.h).clamp(y0, y1);
                if hy0 < hy1 {
                    stack_ys[n] = hy0;
                    n += 1;
                    stack_ys[n] = hy1;
                    n += 1;
                }
            }
            stack_ys[..n].sort_unstable();
            let mut u = 1usize;
            for i in 1..n {
                if stack_ys[i] != stack_ys[u - 1] {
                    stack_ys[u] = stack_ys[i];
                    u += 1;
                }
            }
            &stack_ys[..u]
        } else {
            heap_ys.reserve(holes.len() * 2 + 2);
            heap_ys.push(y0);
            heap_ys.push(y1);
            for h in holes {
                let hy0 = h.y.clamp(y0, y1);
                let hy1 = (h.y + h.h).clamp(y0, y1);
                if hy0 < hy1 {
                    heap_ys.push(hy0);
                    heap_ys.push(hy1);
                }
            }
            heap_ys.sort_unstable();
            heap_ys.dedup();
            &heap_ys
        };
        let mut stack_cuts = [(0i32, 0i32); 32];
        let mut heap_cuts: Vec<(i32, i32)> = Vec::new();
        let mut stack_rects = [(0usize, 0usize, 0usize, 0usize); 64];
        let mut heap_rects: Vec<(usize, usize, usize, usize)> = Vec::new();
        let mut n_rects = 0usize;
        let mut total_px = 0usize;
        for w in ys_slice.windows(2) {
            let (by0, by1) = (w[0], w[1]);
            if by0 >= by1 {
                continue;
            }
            let cuts: &[(i32, i32)] = if holes.len() <= 32 {
                let mut nc = 0usize;
                for h in holes {
                    if h.y <= by0 && by0 < h.y + h.h {
                        let a = h.x.max(x0);
                        let b = (h.x + h.w).min(x1);
                        if a < b {
                            stack_cuts[nc] = (a, b);
                            nc += 1;
                        }
                    }
                }
                stack_cuts[..nc].sort_unstable();
                &stack_cuts[..nc]
            } else {
                heap_cuts.clear();
                for h in holes {
                    if h.y <= by0 && by0 < h.y + h.h {
                        let a = h.x.max(x0);
                        let b = (h.x + h.w).min(x1);
                        if a < b {
                            heap_cuts.push((a, b));
                        }
                    }
                }
                heap_cuts.sort_unstable();
                &heap_cuts
            };
            let mut x = x0;
            let bh = (by1 - by0) as usize;
            let mut push_rect = |rx: i32, span: usize| {
                let rect = (rx as usize, span, by0 as usize, by1 as usize);
                total_px += span * bh;
                if heap_rects.is_empty() && n_rects < stack_rects.len() {
                    stack_rects[n_rects] = rect;
                    n_rects += 1;
                } else {
                    if heap_rects.is_empty() {
                        heap_rects.extend_from_slice(&stack_rects[..n_rects]);
                    }
                    heap_rects.push(rect);
                }
            };
            for &(a, b) in cuts {
                if a > x {
                    push_rect(x, (a - x) as usize);
                }
                x = x.max(b);
            }
            if x < x1 {
                push_rect(x, (x1 - x) as usize);
            }
        }
        let rects = if !heap_rects.is_empty() { &heap_rects[..] } else { &stack_rects[..n_rects] };
        if rects.is_empty() {
            return;
        }
        let width = self.width as usize;
        if total_px >= 2_500_000 {
            FillPool::global().fill_rects(&mut self.pixels, width, rects, color, total_px >= 4_000_000);
            return;
        }
        #[cfg(target_arch = "x86_64")]
        let base = self.pixels.as_mut_ptr();
        for &(rx, span, ry0, ry1) in rects {
            #[cfg(target_arch = "x86_64")]
            if span >= 8 && has_avx2() {
                unsafe { fill_rect_avx2(base, width, rx, span, ry0, ry1, color, false) };
                continue;
            }
            for y in ry0..ry1 {
                let row = y * width;
                fill_u32_single(&mut self.pixels[row + rx..row + rx + span], color, false);
            }
        }
    }

    /// A rectangle with rounded corners, its edges smoothed, laid over
    /// what is there at `alpha` (0 to 255).
    pub fn round_fill(&mut self, r: Rect, radius: i32, color: u32, alpha: u32) {
        self.round_fill_except(r, radius, color, alpha, None);
    }

    /// `round_fill`, but for `hole` (with rounded corners of `hole_radius`
    /// as a panel's): left as it is, as what is drawn there next covers it
    /// (a panel over its shadow), so its pixels are not blended for nothing.
    /// Only the pixels in a corner's curve are worked out one by one; the
    /// rest of each row is one span, filled at once.
    fn round_fill_except(&mut self, r: Rect, radius: i32, color: u32, alpha: u32, hole: Option<(Rect, i32)>) {
        if alpha == 0 {
            return;
        }
        let radius = radius.min(r.w / 2).min(r.h / 2).max(0);
        let rad = radius as f32;
        let (x0, y0, x1, y1) = self.bounds(r);
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        #[cfg(target_arch = "x86_64")]
        if alpha < 255 && has_avx2() {
            unsafe {
                round_fill_except_avx2(&mut self.pixels, self.width as usize, r, radius, color, alpha, hole, x0, y0, x1, y1);
            }
            return;
        }
        // Opaque straight middle band with no hole: fill in one fast AVX2/FillPool rect call
        // instead of per-row closure calls + per-row `vzeroupper`.
        let mid_y0 = (r.y + radius).clamp(y0, y1);
        let mid_y1 = (r.y + r.h - radius).clamp(mid_y0, y1);
        if alpha >= 255 && hole.is_none() && mid_y0 < mid_y1 {
            self.fill(Rect { x: x0, y: mid_y0, w: x1 - x0, h: mid_y1 - mid_y0 }, color);
        }
        // Where the hole covers a row whole: inside it, and clear of its
        // corners' curves.
        let covered = |y: i32| -> Option<(i32, i32)> {
            let (h, hr) = hole?;
            if y < h.y || y >= h.y + h.h {
                return None;
            }
            let inset = if y < h.y + hr || y >= h.y + h.h - hr { hr } else { 0 };
            Some((h.x + inset, h.x + h.w - inset))
        };
        #[inline(always)]
        fn fill_span_inline(pixels: &mut [u32], row: usize, a: i32, b: i32, color: u32, alpha: u32) {
            if a >= b {
                return;
            }
            let s = &mut pixels[row + a as usize..row + b as usize];
            if alpha >= 255 {
                s.fill(color);
            } else {
                blend_span_alpha(s, color, alpha);
            }
        }
        let outer2 = (rad + 0.5) * (rad + 0.5);
        let inner2 = (rad - 0.5).max(0.0) * (rad - 0.5).max(0.0);
        let skip_mid = alpha >= 255 && hole.is_none() && mid_y0 < mid_y1;
        for y in y0..y1 {
            if skip_mid && y >= mid_y0 && y < mid_y1 {
                continue;
            }
            let row = (y * self.width) as usize;
            let cov_y = covered(y);
            let dy = if y < r.y + radius { (r.y + radius) as f32 - (y as f32 + 0.5) } else if y >= r.y + r.h - radius { (y as f32 + 0.5) - (r.y + r.h - radius) as f32 } else { 0.0 };
            let (left, right) = if dy > 0.0 {
                let dy2 = dy * dy;
                let dx_out = (outer2 - dy2).max(0.0).sqrt();
                let dx_in = (inner2 - dy2).max(0.0).sqrt();
                let l_cx = (r.x + radius) as f32;
                let r_cx = (r.x + r.w - radius) as f32;
                let l_out = ((l_cx - 0.5 - dx_out).floor() as i32).clamp(x0, x1);
                let l_in = ((l_cx - 0.5 - dx_in).ceil() as i32 + 1).min(r.x + radius).clamp(l_out, x1);
                let r_in = ((r_cx - 0.5 + dx_in).floor() as i32).max(r.x + r.w - radius).clamp(l_in, x1);
                let r_out = ((r_cx - 0.5 + dx_out).ceil() as i32 + 1).clamp(r_in, x1);
                for x in (l_out..l_in).chain(r_in..r_out) {
                    let dx = if x < r.x + radius { l_cx - (x as f32 + 0.5) } else { (x as f32 + 0.5) - r_cx };
                    let cover = if dx > 0.0 {
                        let d2 = dx * dx + dy2;
                        if d2 >= outer2 {
                            continue;
                        } else if d2 <= inner2 {
                            1.0
                        } else {
                            (rad + 0.5 - d2.sqrt()).clamp(0.0, 1.0)
                        }
                    } else {
                        1.0
                    };
                    let a = (cover * alpha as f32) as u32;
                    if a > 0 && !cov_y.is_some_and(|(a0, b0)| x >= a0 && x < b0) {
                        let p = &mut self.pixels[row + x as usize];
                        *p = blend(*p, color, a);
                    }
                }
                (l_in, r_in)
            } else {
                (x0, x1)
            };
            match cov_y {
                Some((a0, b0)) => {
                    fill_span_inline(&mut self.pixels, row, left, a0.clamp(left, right), color, alpha);
                    fill_span_inline(&mut self.pixels, row, b0.clamp(left, right), right, color, alpha);
                }
                None => fill_span_inline(&mut self.pixels, row, left, right, color, alpha),
            }
        }
    }

    /// A rectangle with rounded corners in a gradient, `top` down to
    /// `bottom`, its edges smoothed; with `sheen`, a white light across its
    /// top half, strongest at the top and gone at the middle ("Glass" on the
    /// "jot: refresh, with Rex" canvas).
    pub fn round_gradient(&mut self, r: Rect, radius: i32, top: u32, bottom: u32, sheen: bool) {
        if r.w <= 0 || r.h <= 0 {
            return;
        }
        let radius = radius.min(r.w / 2).min(r.h / 2).max(0);
        let rad = radius as f32;
        let outer2 = (rad + 0.5) * (rad + 0.5);
        let inner2 = (rad - 0.5).max(0.0) * (rad - 0.5).max(0.0);
        let (x0, y0, x1, y1) = self.bounds(r);
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let l_cx = (r.x + radius) as f32;
        let r_cx = (r.x + r.w - radius) as f32;
        for y in y0..y1 {
            let t = ((y - r.y) as f32 + 0.5) / r.h as f32;
            let mut color = blend(top, bottom, (t * 255.0) as u32);
            if sheen {
                // 0.38 at the top easing to 0.08 by 48%, then off by 52%.
                let a = if t < 0.48 { 0.38 - 0.30 * t / 0.48 } else if t < 0.52 { 0.08 * (0.52 - t) / 0.04 } else { 0.0 };
                color = blend(color, 0xFFFFFF, (a * 255.0) as u32);
            }
            let dy = if y < r.y + radius { (r.y + radius) as f32 - (y as f32 + 0.5) } else if y >= r.y + r.h - radius { (y as f32 + 0.5) - (r.y + r.h - radius) as f32 } else { 0.0 };
            let row = (y * self.width) as usize;
            if dy > 0.0 {
                let dy2 = dy * dy;
                let dx_out = (outer2 - dy2).max(0.0).sqrt();
                let dx_in = (inner2 - dy2).max(0.0).sqrt();
                let l_out = ((l_cx - 0.5 - dx_out).floor() as i32).clamp(x0, x1);
                let l_in = ((l_cx - 0.5 - dx_in).ceil() as i32 + 1).min(r.x + radius).clamp(l_out, x1);
                let r_in = ((r_cx - 0.5 + dx_in).floor() as i32).max(r.x + r.w - radius).clamp(l_in, x1);
                let r_out = ((r_cx - 0.5 + dx_out).ceil() as i32 + 1).clamp(r_in, x1);
                for x in (l_out..l_in).chain(r_in..r_out) {
                    let dx = if x < r.x + radius { l_cx - (x as f32 + 0.5) } else { (x as f32 + 0.5) - r_cx };
                    let cover = if dx > 0.0 {
                        let d2 = dx * dx + dy2;
                        if d2 >= outer2 {
                            continue;
                        } else if d2 <= inner2 {
                            1.0
                        } else {
                            (rad + 0.5 - d2.sqrt()).clamp(0.0, 1.0)
                        }
                    } else {
                        1.0
                    };
                    let a = (cover * 255.0) as u32;
                    if a > 0 {
                        let p = &mut self.pixels[row + x as usize];
                        *p = blend(*p, color, a);
                    }
                }
                if l_in < r_in {
                    self.pixels[row + l_in as usize..row + r_in as usize].fill(color);
                }
            } else {
                self.pixels[row + x0 as usize..row + x1 as usize].fill(color);
            }
        }
    }

    /// A round dot centred on (cx, cy), `r` across half, its edge smoothed
    /// by how much of each pixel it covers: the same at any size, unlike a
    /// rounded square, which is flat at odd sizes.
    pub fn disc(&mut self, cx: f32, cy: f32, r: f32, color: u32) {
        self.annulus(cx, cy, 0.0, r, color);
    }

    /// A round ring centred on (cx, cy), from radius `inner` out to `outer`,
    /// its edges smoothed.
    pub fn annulus(&mut self, cx: f32, cy: f32, inner: f32, outer: f32, color: u32) {
        let reach = outer.ceil() as i32 + 1;
        let r = Rect { x: cx.floor() as i32 - reach, y: cy.floor() as i32 - reach, w: 2 * reach + 1, h: 2 * reach + 1 };
        let (x0, y0, x1, y1) = self.bounds(r);
        let outer2 = (outer + 0.5) * (outer + 0.5);
        let hole_r = (inner - 0.5).max(0.0);
        let hole2 = if inner > 0.0 { hole_r * hole_r } else { -1.0 };
        for y in y0..y1 {
            let row = (y * self.width) as usize;
            let dy = y as f32 + 0.5 - cy;
            let dy2 = dy * dy;
            for x in x0..x1 {
                let dx = x as f32 + 0.5 - cx;
                let d2 = dx * dx + dy2;
                if d2 >= outer2 || (inner > 0.0 && d2 <= hole2) {
                    continue;
                }
                let d = d2.sqrt();
                let cover = (outer + 0.5 - d).clamp(0.0, 1.0) * if inner > 0.0 { (d - inner + 0.5).clamp(0.0, 1.0) } else { 1.0 };
                let a = (cover * 255.0) as u32;
                if a > 0 {
                    let p = &mut self.pixels[row + x as usize];
                    *p = blend(*p, color, a);
                }
            }
        }
    }

    /// A card's outline over what is drawn in `r`: outside its rounded
    /// corners `ground` again, and a line of `edge` 1 px wide along its
    /// sides and round its corners, smoothed. Only the four corners and
    /// the four sides are touched, so it is cheap after every redraw.
    pub fn card(&mut self, r: Rect, radius: i32, ground: u32, edge: u32) {
        if r.w <= 2 || r.h <= 2 {
            return;
        }
        let radius = radius.min(r.w / 2).min(r.h / 2).max(1);
        self.fill(Rect { x: r.x + radius, y: r.y, w: r.w - 2 * radius, h: 1 }, edge);
        self.fill(Rect { x: r.x + radius, y: r.y + r.h - 1, w: r.w - 2 * radius, h: 1 }, edge);
        self.fill(Rect { x: r.x, y: r.y + radius, w: 1, h: r.h - 2 * radius }, edge);
        self.fill(Rect { x: r.x + r.w - 1, y: r.y + radius, w: 1, h: r.h - 2 * radius }, edge);
        let rad = radius as f32;
        let outer2 = (rad + 0.5) * (rad + 0.5);
        let inner_r = (rad - 1.5).max(0.0);
        let inner2 = inner_r * inner_r;
        // Each corner's square, and the center of its curve.
        let corners = [
            (r.x, r.y, (r.x + radius) as f32, (r.y + radius) as f32),
            (r.x + r.w - radius, r.y, (r.x + r.w - radius) as f32, (r.y + radius) as f32),
            (r.x, r.y + r.h - radius, (r.x + radius) as f32, (r.y + r.h - radius) as f32),
            (r.x + r.w - radius, r.y + r.h - radius, (r.x + r.w - radius) as f32, (r.y + r.h - radius) as f32),
        ];
        for (sx, sy, cx, cy) in corners {
            for y in sy.max(0)..(sy + radius).min(self.height) {
                let row = (y * self.width) as usize;
                let dy = (y as f32 + 0.5) - cy;
                let dy2 = dy * dy;
                for x in sx.max(0)..(sx + radius).min(self.width) {
                    let dx = (x as f32 + 0.5) - cx;
                    let d2 = dx * dx + dy2;
                    if d2 <= inner2 {
                        continue;
                    }
                    let p = &mut self.pixels[row + x as usize];
                    if d2 >= outer2 {
                        *p = ground;
                        continue;
                    }
                    let d = d2.sqrt();
                    let on = (rad + 0.5 - d).clamp(0.0, 1.0);
                    let inside = (rad - 0.5 - d).clamp(0.0, 1.0);
                    *p = blend(*p, edge, ((1.0 - inside) * 255.0) as u32);
                    *p = blend(*p, ground, ((1.0 - on) * 255.0) as u32);
                }
            }
        }
    }

    /// A rounded outline `width` thick, the inside left as it is.
    /// Draws only the 4 straight border strips and 4 corner squares, skipping
    /// the empty interior completely.
    pub fn ring(&mut self, r: Rect, radius: i32, width: i32, color: u32) {
        if width <= 0 || r.w <= 0 || r.h <= 0 {
            return;
        }
        let inner = Rect { x: r.x + width, y: r.y + width, w: r.w - 2 * width, h: r.h - 2 * width };
        if inner.w <= 0 || inner.h <= 0 {
            self.round_fill(r, radius, color, 255);
            return;
        }
        let orad = radius.min(r.w / 2).min(r.h / 2).max(0);
        let irad = (radius - width).min(inner.w / 2).min(inner.h / 2).max(0);
        // Because `irad <= inner.w / 2 = (r.w - 2*width) / 2`, `width + irad <= r.w / 2` always.
        let corner = orad.max(width + irad);
        // Four straight border edges (solid color, outside the 4 corner squares).
        if r.w > 2 * corner {
            self.fill(Rect { x: r.x + corner, y: r.y, w: r.w - 2 * corner, h: width }, color);
            self.fill(Rect { x: r.x + corner, y: r.y + r.h - width, w: r.w - 2 * corner, h: width }, color);
        }
        if r.h > 2 * corner {
            self.fill(Rect { x: r.x, y: r.y + corner, w: width, h: r.h - 2 * corner }, color);
            self.fill(Rect { x: r.x + r.w - width, y: r.y + corner, w: width, h: r.h - 2 * corner }, color);
        }
        if corner == 0 {
            return;
        }
        let orad_f = orad as f32;
        let o_out2 = (orad_f + 0.5) * (orad_f + 0.5);
        let o_in2 = (orad_f - 0.5).max(0.0) * (orad_f - 0.5).max(0.0);
        let irad_f = irad as f32;
        let i_out2 = (irad_f + 0.5) * (irad_f + 0.5);
        let i_in2 = (irad_f - 0.5).max(0.0) * (irad_f - 0.5).max(0.0);
        let inside = |x: i32, y: i32, q: Rect, rad: i32, rad_f: f32, out2: f32, in2: f32| -> f32 {
            if x < q.x || x >= q.x + q.w || y < q.y || y >= q.y + q.h {
                return 0.0;
            }
            let dx = if x < q.x + rad { (q.x + rad) as f32 - (x as f32 + 0.5) } else if x >= q.x + q.w - rad { (x as f32 + 0.5) - (q.x + q.w - rad) as f32 } else { 0.0 };
            let dy = if y < q.y + rad { (q.y + rad) as f32 - (y as f32 + 0.5) } else if y >= q.y + q.h - rad { (y as f32 + 0.5) - (q.y + q.h - rad) as f32 } else { 0.0 };
            if dx > 0.0 && dy > 0.0 {
                let d2 = dx * dx + dy * dy;
                if d2 >= out2 {
                    0.0
                } else if d2 <= in2 {
                    1.0
                } else {
                    (rad_f + 0.5 - d2.sqrt()).clamp(0.0, 1.0)
                }
            } else {
                1.0
            }
        };
        let corners = [
            Rect { x: r.x, y: r.y, w: corner, h: corner },
            Rect { x: r.x + r.w - corner, y: r.y, w: corner, h: corner },
            Rect { x: r.x, y: r.y + r.h - corner, w: corner, h: corner },
            Rect { x: r.x + r.w - corner, y: r.y + r.h - corner, w: corner, h: corner },
        ];
        for c in corners {
            let (cx0, cy0, cx1, cy1) = self.bounds(c);
            for y in cy0..cy1 {
                let row = (y * self.width) as usize;
                for x in cx0..cx1 {
                    let o = inside(x, y, r, orad, orad_f, o_out2, o_in2);
                    if o == 0.0 {
                        continue;
                    }
                    let a = (o - inside(x, y, inner, irad, irad_f, i_out2, i_in2)).clamp(0.0, 1.0);
                    if a > 0.0 {
                        let p = &mut self.pixels[row + x as usize];
                        *p = blend(*p, color, (a * 255.0) as u32);
                    }
                }
            }
        }
    }

    /// A copy of `r`'s pixels, scaled down to `width` wide.
    pub fn snapshot(&self, r: Rect, width: i32) -> (Vec<u32>, i32, i32) {
        let width = width.min(r.w).max(1);
        let height = (r.h * width / r.w.max(1)).max(1);
        let wu = width as usize;
        let hu = height as usize;
        let total = wu * hu;
        if self.width <= 0 || self.height <= 0 || self.pixels.len() < (self.width as usize * self.height as usize) {
            return (vec![0u32; total], width, height);
        }
        let max_x = self.width - 1;
        let max_y = self.height - 1;
        let stride = self.width as usize;

        // Precompute `x -> sx` via exact integer Bresenham stepping (zero `idiv`).
        let mut stack_sx = [std::mem::MaybeUninit::<i32>::uninit(); 1024];
        let mut heap_sx: Vec<i32> = Vec::new();
        let step_q = r.w / width;
        let step_r = r.w % width;
        let sx_lut: &[i32] = if wu <= stack_sx.len() {
            let mut cur = r.x;
            let mut rem = 0i32;
            for x in 0..wu {
                stack_sx[x].write(cur.clamp(0, max_x));
                cur += step_q;
                rem += step_r;
                if rem >= width {
                    cur += 1;
                    rem -= width;
                }
            }
            unsafe { std::slice::from_raw_parts(stack_sx.as_ptr() as *const i32, wu) }
        } else {
            heap_sx.reserve(wu);
            let mut cur = r.x;
            let mut rem = 0i32;
            for _ in 0..wu {
                heap_sx.push(cur.clamp(0, max_x));
                cur += step_q;
                rem += step_r;
                if rem >= width {
                    cur += 1;
                    rem -= width;
                }
            }
            &heap_sx
        };

        let mut out: Vec<u32> = Vec::with_capacity(total);
        // SAFETY: `sx_lut[x] in [0, self.width)` and `sy in [0, self.height)`, so
        // `sy * stride + sx < self.pixels.len()`. Every element `0..total` is written.
        unsafe {
            out.set_len(total);
            #[cfg(target_arch = "x86_64")]
            if wu >= 8 && has_avx2() {
                snapshot_gather_avx2(self.pixels.as_ptr(), stride, out.as_mut_ptr(), sx_lut.as_ptr(), wu, hu, r.y, r.h, height, max_y);
                return (out, width, height);
            }
            let src_base = self.pixels.as_ptr();
            let dst_base = out.as_mut_ptr();
            let sx_ptr = sx_lut.as_ptr();
            for y in 0..hu {
                let sy = (r.y + y as i32 * r.h / height).clamp(0, max_y) as usize;
                let srow = src_base.add(sy * stride);
                let drow = dst_base.add(y * wu);
                let mut x = 0usize;
                while x + 4 <= wu {
                    *drow.add(x) = *srow.add(*sx_ptr.add(x) as usize);
                    *drow.add(x + 1) = *srow.add(*sx_ptr.add(x + 1) as usize);
                    *drow.add(x + 2) = *srow.add(*sx_ptr.add(x + 2) as usize);
                    *drow.add(x + 3) = *srow.add(*sx_ptr.add(x + 3) as usize);
                    x += 4;
                }
                while x < wu {
                    *drow.add(x) = *srow.add(*sx_ptr.add(x) as usize);
                    x += 1;
                }
            }
        }
        (out, width, height)
    }

    /// Pixels laid over the canvas at `(x, y)`, `alpha` of the way.
    pub fn blit(&mut self, pixels: &[u32], w: i32, h: i32, x: i32, y: i32, alpha: u32) {
        if alpha == 0 {
            return;
        }
        let (x0, y0, x1, y1) = self.bounds(Rect { x, y, w, h });
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let span_w = (x1 - x0) as usize;
        if alpha >= 255 {
            for py in y0..y1 {
                let dst_start = (py * self.width + x0) as usize;
                let src_start = ((py - y) * w + (x0 - x)) as usize;
                self.pixels[dst_start..dst_start + span_w].copy_from_slice(&pixels[src_start..src_start + span_w]);
            }
            return;
        }
        #[cfg(target_arch = "aarch64")]
        if span_w >= 16 {
            let dst_stride = self.width as usize;
            let src_stride = w as usize;
            let src_x0 = (x0 - x) as usize;
            let dst_x0 = x0 as usize;
            let rows = (y1 - y0) as usize;
            let src_off0 = (y0 - y) as usize * src_stride + src_x0;
            let dst_off0 = y0 as usize * dst_stride + dst_x0;
            if src_off0 + (rows - 1) * src_stride + span_w <= pixels.len() && dst_off0 + (rows - 1) * dst_stride + span_w <= self.pixels.len() {
                unsafe {
                    blend_blit_rect_neon(
                        self.pixels.as_mut_ptr().add(dst_off0),
                        dst_stride,
                        pixels.as_ptr().add(src_off0),
                        src_stride,
                        span_w,
                        rows,
                        alpha,
                    );
                }
                return;
            }
        }
        #[cfg(target_arch = "x86_64")]
        if span_w >= 8 && has_avx2() {
            let dst_stride = self.width as usize;
            let src_stride = w as usize;
            let src_x0 = (x0 - x) as usize;
            let dst_x0 = x0 as usize;
            let rows = (y1 - y0) as usize;
            let src_off0 = (y0 - y) as usize * src_stride + src_x0;
            let dst_off0 = y0 as usize * dst_stride + dst_x0;
            if src_off0 + (rows - 1) * src_stride + span_w <= pixels.len() && dst_off0 + (rows - 1) * dst_stride + span_w <= self.pixels.len() {
                unsafe {
                    blend_blit_rect_avx2(
                        self.pixels.as_mut_ptr().add(dst_off0),
                        dst_stride,
                        pixels.as_ptr().add(src_off0),
                        src_stride,
                        span_w,
                        rows,
                        alpha,
                    );
                }
                return;
            }
        }
        for py in y0..y1 {
            let row = (py * self.width) as usize;
            let src_row = ((py - y) * w - x) as usize;
            for px in x0..x1 {
                let src = pixels[src_row.wrapping_add(px as usize)];
                let p = &mut self.pixels[row + px as usize];
                *p = blend(*p, src, alpha);
            }
        }
    }

    /// Part of a picture (`src` x, y, w, h in its pixels) scaled into `dest`,
    /// each pixel laid over by its own alpha, 0xAARRGGBB, kept in `clip`.
    pub fn picture(&mut self, pixels: &[u32], pw: u32, src: (u32, u32, u32, u32), dest: Rect, clip: Rect) {
        let (x0, y0, x1, y1) = self.bounds(Rect {
            x: dest.x.max(clip.x),
            y: dest.y.max(clip.y),
            w: (dest.x + dest.w).min(clip.x + clip.w) - dest.x.max(clip.x),
            h: (dest.y + dest.h).min(clip.y + clip.h) - dest.y.max(clip.y),
        });
        if x0 >= x1 || y0 >= y1 || pw == 0 {
            return;
        }
        let (sw, sh) = (src.2.max(1) as i64, src.3.max(1) as i64);
        let (dw, dh) = (dest.w.max(1) as i64, dest.h.max(1) as i64);
        let span_w = (x1 - x0) as usize;
        let pw_usize = pw as usize;
        let width = self.width as usize;

        // 1:1 unscaled fast path (single AVX2 entry for the entire rectangle).
        if sw == dw && sh == dh {
            let sx0 = (src.0 as i64 + (x0 - dest.x) as i64) as usize;
            let sy0 = (src.1 as i64 + (y0 - dest.y) as i64) as usize;
            let rows = (y1 - y0) as usize;
            if sx0 < pw_usize {
                let avail = (pw_usize - sx0).min(span_w);
                let max_rows = if sy0 * pw_usize < pixels.len() {
                    ((pixels.len() - sy0 * pw_usize) / pw_usize).min(rows)
                } else {
                    0
                };
                // Only the x86_64 path needs them (an ARM build, a phone).
                #[cfg(not(target_arch = "x86_64"))]
                let _ = (avail, max_rows);
                #[cfg(target_arch = "x86_64")]
                if max_rows > 0 && avail >= 8 && has_avx2() {
                    unsafe {
                        blend_argb_rect_avx2(
                            self.pixels.as_mut_ptr().add(y0 as usize * width + x0 as usize),
                            width,
                            pixels.as_ptr().add(sy0 * pw_usize + sx0),
                            pw_usize,
                            avail,
                            max_rows,
                        );
                    }
                    if max_rows == rows {
                        return;
                    }
                    for y in (y0 + max_rows as i32)..y1 {
                        let sy = (src.1 as i64 + (y - dest.y) as i64) as usize;
                        let srow = sy * pw_usize;
                        if srow >= pixels.len() { continue; }
                        let src_row_end = pixels.len().min(srow + pw_usize);
                        if sx0 >= src_row_end - srow { continue; }
                        let av = (src_row_end - srow - sx0).min(span_w);
                        let drow = y as usize * width + x0 as usize;
                        blend_argb_row_fast(&mut self.pixels[drow..drow + av], &pixels[srow + sx0..srow + sx0 + av]);
                    }
                    return;
                }
            }
            for y in y0..y1 {
                let sy = (src.1 as i64 + (y - dest.y) as i64) as usize;
                let srow = sy * pw_usize;
                if srow >= pixels.len() {
                    continue;
                }
                let src_row_end = pixels.len().min(srow + pw_usize);
                if sx0 >= src_row_end - srow {
                    continue;
                }
                let avail = (src_row_end - srow - sx0).min(span_w);
                let src_slice = &pixels[srow + sx0..srow + sx0 + avail];
                let drow = y as usize * width + x0 as usize;
                let dst_slice = &mut self.pixels[drow..drow + avail];
                blend_argb_row_fast(dst_slice, src_slice);
            }
            return;
        }

        // Precompute `x -> sx` via exact integer Bresenham stepping (zero `idiv`).
        let mut stack_sx = [std::mem::MaybeUninit::<i32>::uninit(); 4096];
        let mut heap_sx: Vec<i32> = Vec::new();
        let mut valid_w = 0usize;
        let x_start_num = (x0 - dest.x) as i64 * sw;
        let mut sx_cur = src.0 as i64 + x_start_num / dw;
        let mut sx_rem = x_start_num % dw;
        if sx_rem < 0 {
            sx_cur -= 1;
            sx_rem += dw;
        }
        let sx_step_q = sw / dw;
        let sx_step_r = sw % dw;
        let sx_lut: &[i32] = if span_w <= stack_sx.len() {
            for i in 0..span_w {
                if sx_cur >= 0 && (sx_cur as usize) < pw_usize {
                    stack_sx[i].write(sx_cur as i32);
                    valid_w = i + 1;
                } else {
                    break;
                }
                sx_cur += sx_step_q;
                sx_rem += sx_step_r;
                if sx_rem >= dw {
                    sx_cur += 1;
                    sx_rem -= dw;
                }
            }
            unsafe { std::slice::from_raw_parts(stack_sx.as_ptr() as *const i32, valid_w) }
        } else {
            heap_sx.reserve(span_w);
            for _ in 0..span_w {
                if sx_cur >= 0 && (sx_cur as usize) < pw_usize {
                    heap_sx.push(sx_cur as i32);
                    valid_w += 1;
                } else {
                    break;
                }
                sx_cur += sx_step_q;
                sx_rem += sx_step_r;
                if sx_rem >= dw {
                    sx_cur += 1;
                    sx_rem -= dw;
                }
            }
            &heap_sx
        };
        if valid_w == 0 {
            return;
        }

        // Single-pass AVX2 scaled blit path (parallelized via `FillPool` >= 500k px,
        // precomputed `vpermd` relative shuffle indices for upscaling, 2x-unrolled).
        #[cfg(target_arch = "x86_64")]
        if valid_w >= 8 && has_avx2() {
            let mut stack_rel = [std::mem::MaybeUninit::<i32>::uninit(); 4096];
            let mut heap_rel: Vec<i32> = Vec::new();
            let upscaling = sw <= dw;
            let rel_lut: &[i32] = if upscaling {
                let aligned_w = valid_w & !7;
                if valid_w <= stack_rel.len() {
                    let mut i = 0usize;
                    while i < aligned_w {
                        let b = sx_lut[i];
                        for k in 0..8 {
                            stack_rel[i + k].write(sx_lut[i + k] - b);
                        }
                        i += 8;
                    }
                    unsafe { std::slice::from_raw_parts(stack_rel.as_ptr() as *const i32, aligned_w) }
                } else {
                    heap_rel.resize(aligned_w, 0);
                    let mut i = 0usize;
                    while i < aligned_w {
                        let b = sx_lut[i];
                        for k in 0..8 {
                            heap_rel[i + k] = sx_lut[i + k] - b;
                        }
                        i += 8;
                    }
                    &heap_rel
                }
            } else {
                &[]
            };
            let total_px = valid_w * (y1 - y0) as usize;
            if total_px >= 500_000 {
                FillPool::global().picture_scaled(&mut self.pixels, width, pixels, pw_usize, src.1, dest.y, sh, dh, x0, y0, y1, sx_lut, rel_lut, upscaling);
            } else {
                unsafe {
                    picture_scaled_avx2(&mut self.pixels, width, pixels, pw_usize, src.1, dest.y, sh, dh, x0, y0, y1, sx_lut, rel_lut, upscaling);
                }
            }
            return;
        }

        // Portable scalar fallback with upscaling opaque row-repeat cache.
        let mut prev_sy = usize::MAX;
        let mut prev_all_opaque = false;
        let mut prev_drow = 0usize;
        for y in y0..y1 {
            let sy = (src.1 as i64 + (y - dest.y) as i64 * sh / dh) as usize;
            let srow = sy * pw_usize;
            if srow >= pixels.len() {
                continue;
            }
            let src_slice = &pixels[srow..pixels.len().min(srow + pw_usize)];
            let row_valid = if src_slice.len() == pw_usize {
                valid_w
            } else {
                sx_lut.partition_point(|&sx| (sx as usize) < src_slice.len())
            };
            if row_valid == 0 {
                continue;
            }
            let drow = y as usize * width + x0 as usize;
            if sy == prev_sy && prev_all_opaque && row_valid == valid_w {
                self.pixels.copy_within(prev_drow..prev_drow + row_valid, drow);
                continue;
            }
            let dst_slice = &mut self.pixels[drow..drow + row_valid];
            let mut all_a = 0xFF00_0000u32;
            for (dst, &sx) in dst_slice.iter_mut().zip(&sx_lut[..row_valid]) {
                let s = src_slice[sx as usize];
                all_a &= s;
                let a = s >> 24;
                if a >= 255 {
                    *dst = s & 0x00FF_FFFF;
                } else if a > 0 {
                    *dst = blend(*dst, s & 0x00FF_FFFF, a);
                }
            }
            prev_sy = sy;
            prev_all_opaque = (all_a >> 24) == 0xFF;
            prev_drow = drow;
        }
    }

    /// A floating panel, as jog draws its menus: a soft shadow, a thin
    /// edge, and a faint light along the top.
    /// Uses a 1-pass bit-exact composed shadow LUT (touching every shadow pixel
    /// once instead of 8 sequential RMW passes).
    pub fn panel(&mut self, r: Rect, radius: i32, fill: u32, edge: u32) {
        let spread = (radius * 3 / 2).clamp(6, 16);
        let drop_y = spread / 3;
        if radius >= 0 && radius <= r.w / 2 && radius <= r.h / 2 {
            self.panel_shadow_fast(r, radius, spread, drop_y);
        } else {
            for i in (1..=spread).step_by(2) {
                let s = Rect { x: r.x - i, y: r.y - i + drop_y, w: r.w + 2 * i, h: r.h + 2 * i };
                // Not under the panel itself, which covers it whole.
                self.round_fill_except(s, radius + i, 0x000000, (28 * (spread - i + 1) / spread) as u32, Some((r, radius)));
            }
        }
        let inner = Rect { x: r.x + 1, y: r.y + 1, w: r.w - 2, h: r.h - 2 };
        if inner.w > 0 && inner.h > 0 && radius > 1 {
            self.round_fill_except(r, radius, edge, 255, Some((inner, radius - 1)));
        } else {
            self.round_fill(r, radius, edge, 255);
        }
        self.round_fill(inner, radius - 1, fill, 255);
        self.round_fill(Rect { x: r.x + radius, y: r.y + 1, w: r.w - 2 * radius, h: 1 }, 0, 0xFFFFFF, 18);
    }

    /// 1-pass bit-exact panel drop shadow: composes all `<= 8` sequential
    /// `blend(dst, 0x000000, alpha_k)` passes into exact per-channel LUTs
    /// (preserving every intermediate `div255` rounding step), visiting each
    /// shadow pixel once instead of up to 8 times.
    fn panel_shadow_fast(&mut self, r: Rect, radius: i32, spread: i32, drop_y: i32) {
        let mut alphas = [0u32; 8];
        let mut rads = [0.0f32; 8];
        let mut outer2s = [0.0f32; 8];
        let mut inner2s = [0.0f32; 8];
        let mut n = 0usize;
        let mut max_i = 0i32;
        for i in (1..=spread).step_by(2) {
            alphas[n] = (28 * (spread - i + 1) / spread) as u32;
            let rad = (radius + i) as f32;
            rads[n] = rad;
            outer2s[n] = (rad + 0.5) * (rad + 0.5);
            let ir = (rad - 0.5).max(0.0);
            inner2s[n] = ir * ir;
            max_i = i;
            n += 1;
        }
        if n == 0 {
            return;
        }
        let outer = Rect { x: r.x - max_i, y: r.y - max_i + drop_y, w: r.w + 2 * max_i, h: r.h + 2 * max_i };
        let (sx0, sy0, sx1, sy1) = self.bounds(outer);
        if sx0 >= sx1 || sy0 >= sy1 {
            return;
        }
        // Cache composed shadow LUTs per `spread` (eliminates 2,048 `div255` ops per panel draw).
        static SHADOW_LUTS: std::sync::OnceLock<[[[u8; 256]; 8]; 17]> = std::sync::OnceLock::new();
        let cached_table = SHADOW_LUTS.get_or_init(|| {
            let mut all = [[[0u8; 256]; 8]; 17];
            for sp in 1..=16i32 {
                let mut a = [0u32; 8];
                let mut cnt = 0usize;
                for i in (1..=sp).step_by(2) {
                    a[cnt] = (28 * (sp - i + 1) / sp) as u32;
                    cnt += 1;
                }
                let inv = 255 - a[cnt - 1];
                for c in 0..256 {
                    all[sp as usize][cnt - 1][c] = div255(c as u32 * inv) as u8;
                }
                for k in (0..cnt - 1).rev() {
                    let inv = 255 - a[k];
                    for c in 0..256 {
                        let v = div255(c as u32 * inv) as usize;
                        all[sp as usize][k][c] = all[sp as usize][k + 1][v];
                    }
                }
            }
            all
        });
        let luts: &[[u8; 256]; 8] = &cached_table[spread as usize];
        #[inline(always)]
        fn apply_lut(px: u32, lut: &[u8; 256]) -> u32 {
            unsafe {
                let r = *lut.get_unchecked(((px >> 16) & 0xFF) as usize) as u32;
                let g = *lut.get_unchecked(((px >> 8) & 0xFF) as usize) as u32;
                let b = *lut.get_unchecked((px & 0xFF) as usize) as u32;
                (r << 16) | (g << 8) | b
            }
        }
        #[inline(always)]
        fn apply_lut_span(pixels: &mut [u32], lut: &[u8; 256]) {
            let len = pixels.len();
            if len == 0 {
                return;
            }
            let ptr = pixels.as_mut_ptr();
            let mut i = 0usize;
            unsafe {
                let mut last_in = *ptr;
                let mut last_out = apply_lut(last_in, lut);
                while i + 4 <= len {
                    let p0 = *ptr.add(i);
                    let p1 = *ptr.add(i + 1);
                    let p2 = *ptr.add(i + 2);
                    let p3 = *ptr.add(i + 3);
                    if ((p0 ^ last_in) | (p1 ^ last_in) | (p2 ^ last_in) | (p3 ^ last_in)) == 0 {
                        *ptr.add(i) = last_out;
                        *ptr.add(i + 1) = last_out;
                        *ptr.add(i + 2) = last_out;
                        *ptr.add(i + 3) = last_out;
                    } else {
                        let o0 = if p0 == last_in { last_out } else { apply_lut(p0, lut) };
                        let o1 = if p1 == p0 { o0 } else { apply_lut(p1, lut) };
                        let o2 = if p2 == p1 { o1 } else { apply_lut(p2, lut) };
                        let o3 = if p3 == p2 { o2 } else { apply_lut(p3, lut) };
                        *ptr.add(i) = o0;
                        *ptr.add(i + 1) = o1;
                        *ptr.add(i + 2) = o2;
                        *ptr.add(i + 3) = o3;
                        last_in = p3;
                        last_out = o3;
                    }
                    i += 4;
                }
                while i < len {
                    let p = *ptr.add(i);
                    if p != last_in {
                        last_in = p;
                        last_out = apply_lut(p, lut);
                    }
                    *ptr.add(i) = last_out;
                    i += 1;
                }
            }
        }
        #[inline(always)]
        fn apply_x_range_inline(pixels: &mut [u32], row: usize, a: i32, b: i32, rx: i32, rw: i32, n: usize, luts: &[[u8; 256]; 8]) {
            if a >= b {
                return;
            }
            let lo_end = b.min(rx);
            for x in a..lo_end {
                let k = ((rx - x) as usize) >> 1;
                if k < n {
                    let p = &mut pixels[row + x as usize];
                    *p = apply_lut(*p, &luts[k]);
                }
            }
            let mid_a = a.max(rx);
            let mid_b = b.min(rx + rw);
            if mid_a < mid_b {
                apply_lut_span(&mut pixels[row + mid_a as usize..row + mid_b as usize], &luts[0]);
            }
            let hi_start = a.max(rx + rw);
            for x in hi_start..b {
                let k = ((x - (rx + rw) + 1) as usize) >> 1;
                if k < n {
                    let p = &mut pixels[row + x as usize];
                    *p = apply_lut(*p, &luts[k]);
                }
            }
        }

        let width = self.width as usize;
        let l_cx = (r.x + radius) as f32;
        let r_cx = (r.x + r.w - radius) as f32;
        let t_cy = (r.y + drop_y + radius) as f32;
        let b_cy = (r.y + r.h + drop_y - radius) as f32;
        let left = (r.x + radius).clamp(sx0, sx1);
        let right = (r.x + r.w - radius).clamp(sx0, sx1);
        let max_outer2 = outer2s[n - 1];

        for y in sy0..sy1 {
            let row = y as usize * width;
            let cov_y = if y >= r.y && y < r.y + r.h {
                let inset = if y < r.y + radius || y >= r.y + r.h - radius { radius } else { 0 };
                Some((r.x + inset, r.x + r.w - inset))
            } else {
                None
            };
            let dy = if y < r.y + drop_y + radius {
                t_cy - (y as f32 + 0.5)
            } else if y >= r.y + r.h + drop_y - radius {
                (y as f32 + 0.5) - b_cy
            } else {
                0.0
            };

            if dy == 0.0 {
                match cov_y {
                    Some((a0, b0)) => {
                        apply_x_range_inline(&mut self.pixels, row, sx0, a0.clamp(sx0, sx1), r.x, r.w, n, luts);
                        apply_x_range_inline(&mut self.pixels, row, b0.clamp(sx0, sx1), sx1, r.x, r.w, n, luts);
                    }
                    None => apply_x_range_inline(&mut self.pixels, row, sx0, sx1, r.x, r.w, n, luts),
                }
                continue;
            }

            let d_y = if y < r.y + drop_y {
                r.y + drop_y - y
            } else if y >= r.y + r.h + drop_y {
                y - (r.y + r.h + drop_y) + 1
            } else {
                0
            };
            let k_row = if d_y <= 0 { 0 } else { (d_y as usize) >> 1 };
            if k_row < n {
                let lut = &luts[k_row];
                match cov_y {
                    Some((a0, b0)) => {
                        let e1 = a0.clamp(left, right);
                        if left < e1 {
                            apply_lut_span(&mut self.pixels[row + left as usize..row + e1 as usize], lut);
                        }
                        let s2 = b0.clamp(left, right);
                        if s2 < right {
                            apply_lut_span(&mut self.pixels[row + s2 as usize..row + right as usize], lut);
                        }
                    }
                    None => {
                        if left < right {
                            apply_lut_span(&mut self.pixels[row + left as usize..row + right as usize], lut);
                        }
                    }
                }
            }

            let dy2 = dy * dy;
            if dy2 >= max_outer2 {
                continue;
            }
            let dx_out = (max_outer2 - dy2).sqrt();
            let l_out = ((l_cx - 0.5 - dx_out).floor() as i32).clamp(sx0, left);
            let r_out = ((r_cx - 0.5 + dx_out).ceil() as i32 + 1).clamp(right, sx1);
            for x in (l_out..left).chain(right..r_out) {
                if cov_y.is_some_and(|(a0, b0)| x >= a0 && x < b0) {
                    continue;
                }
                let dx = if x < r.x + radius { l_cx - (x as f32 + 0.5) } else { (x as f32 + 0.5) - r_cx };
                let d2 = dx * dx + dy2;
                if d2 >= max_outer2 {
                    continue;
                }
                let mut k = 0usize;
                while k < n && d2 >= outer2s[k] {
                    k += 1;
                }
                if k >= n {
                    continue;
                }
                let p = &mut self.pixels[row + x as usize];
                let mut px = *p;
                if d2 > inner2s[k] {
                    let d = d2.sqrt();
                    let a = ((rads[k] + 0.5 - d).clamp(0.0, 1.0) * alphas[k] as f32) as u32;
                    if a > 0 {
                        px = blend(px, 0x000000, a);
                    }
                    k += 1;
                }
                if k < n {
                    px = apply_lut(px, &luts[k]);
                }
                *p = px;
            }
        }
    }

    /// A glyph's coverage laid over the canvas in `color`, its cell's top
    /// left at `(x, y)`, kept inside `clip`.
    pub fn glyph(&mut self, g: &Glyph, x: i32, y: i32, color: u32, clip: Rect) {
        if let Some(px) = &g.color {
            // An emoji: its own colors, laid over by their alpha.
            let (x0, y0, x1, y1) = self.bounds(clip);
            let (gx, gy) = (x + g.left, y + g.top);
            let py0 = gy.max(y0);
            let py1 = (gy + g.height as i32).min(y1);
            let qx0 = gx.max(x0);
            let qx1 = (gx + g.width as i32).min(x1);
            if py0 < py1 && qx0 < qx1 {
                let gw = g.width as usize;
                let span = (qx1 - qx0) as usize;
                let rows = (py1 - py0) as usize;
                let width = self.width as usize;
                #[cfg(not(target_arch = "x86_64"))]
                let _ = rows;
                #[cfg(target_arch = "x86_64")]
                if span >= 8 && has_avx2() {
                    unsafe {
                        blend_argb_rect_avx2(
                            self.pixels.as_mut_ptr().add(py0 as usize * width + qx0 as usize),
                            width,
                            px.as_ptr().add((py0 - gy) as usize * gw + (qx0 - gx) as usize),
                            gw,
                            span,
                            rows,
                        );
                    }
                    return;
                }
                for py in py0..py1 {
                    let srow = (py - gy) as usize * gw + (qx0 - gx) as usize;
                    let drow = py as usize * width + qx0 as usize;
                    blend_argb_row_fast(&mut self.pixels[drow..drow + span], &px[srow..srow + span]);
                }
            }
            return;
        }
        self.coverage_pair(g.cov(), g.cov_lifted(), g.width as usize, g.height as usize, x + g.left, y + g.top, color, clip, g.lcd);
    }

    /// Fast pre-blended blit for a glyph known to sit cleanly on a uniform solid
    /// background `bg` (no overlapping neighbor glyph, chip, or color mark).
    /// Bit-for-bit identical to `Canvas::glyph`, avoiding destination reads,
    /// luminance comparisons, and SIMD blending on cache hits (>97% of cells).
    #[allow(clippy::too_many_arguments)]
    #[inline(always)]
    pub fn glyph_solid(&mut self, g: &Glyph, x: i32, y: i32, fg: u32, bg: u32, font_gen: u32, clip: Rect) {
        if g.color.is_some() {
            self.glyph(g, x, y, fg, clip);
            return;
        }
        let gcov = g.cov();
        let (w, h) = (g.width as usize, g.height as usize);
        if w == 0 || h == 0 {
            return;
        }
        let gx = x + g.left;
        let gy = y + g.top;
        let (cx0, cy0, cx1, cy1) = self.bounds(clip);
        let (gx0, gy0, span, rows) = if gx >= cx0 && gx + w as i32 <= cx1 && gy >= cy0 && gy + h as i32 <= cy1 {
            (0usize, 0usize, w, h)
        } else {
            let gy0 = (cy0 - gy).max(0) as usize;
            let gy1 = (cy1 - gy).min(h as i32).max(0) as usize;
            let gx0 = (cx0 - gx).max(0) as usize;
            let gx1 = (cx1 - gx).min(w as i32).max(0) as usize;
            if gy0 >= gy1 || gx0 >= gx1 {
                return;
            }
            (gx0, gy0, gx1 - gx0, gy1 - gy0)
        };
        let fg = fg & 0x00FF_FFFF;
        let bg = bg & 0x00FF_FFFF;
        let cov_ptr = gcov.as_ptr() as usize;
        let cov_len = gcov.len() as u32;
        let fg_bg = (fg as u64) | ((bg as u64) << 24) | ((g.lcd as u64) << 48) | (((font_gen as u64) & 0x7FFF) << 49);
        let set_idx = solid_glyph_set(cov_ptr, fg_bg);

        let (cache_slab_ptr, offset) = if let Some(ref cache) = self.solid_cache {
            let set = &cache.sets[set_idx];
            let e0 = set.ways[0];
            if e0.cov_ptr == cov_ptr && e0.fg_bg == fg_bg && e0.cov_len == cov_len {
                (cache.slab.as_ptr(), (e0.offset & 0x7FFF_FFFF) as usize)
            } else {
                let e1 = set.ways[1];
                if e1.cov_ptr == cov_ptr && e1.fg_bg == fg_bg && e1.cov_len == cov_len {
                    (cache.slab.as_ptr(), e1.offset as usize)
                } else {
                    let off = self.populate_solid_slot(g, fg, bg, fg_bg, cov_ptr, cov_len, set_idx);
                    (self.solid_cache.as_ref().unwrap().slab.as_ptr(), off)
                }
            }
        } else {
            let off = self.populate_solid_slot(g, fg, bg, fg_bg, cov_ptr, cov_len, set_idx);
            (self.solid_cache.as_ref().unwrap().slab.as_ptr(), off)
        };

        let width = self.width as usize;
        // SAFETY: `offset + w * h <= cache.slab.len()`, `gy0..gy0+rows` is within `[0, h)`
        // and `[cy0 - gy, cy1 - gy)`, `gx0..gx0+span` is within `[0, w)` and `[cx0 - gx, cx1 - gx)`,
        // where `cx0..cx1` and `cy0..cy1` are within `[0, self.width]` and `[0, self.height]`.
        unsafe {
            let s = cache_slab_ptr.add(offset + gy0 * w + gx0);
            let d = self.pixels.as_mut_ptr().add((gy + gy0 as i32) as usize * width + (gx + gx0 as i32) as usize);
            blit_u32_rect(s, w, d, width, span, rows);
        }
    }

    #[cold]
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn populate_solid_slot(&mut self, g: &Glyph, fg: u32, bg: u32, fg_bg: u64, cov_ptr: usize, cov_len: u32, set_idx: usize) -> usize {
        let (lin, _) = tables();
        let is_light = if self.last_luma.0 == fg && self.last_luma.1 == bg {
            self.last_luma.3
        } else {
            let tl = if self.last_luma.0 == fg { self.last_luma.2 } else { luminance_fast(lin, fg) };
            let light = tl > luminance_fast(lin, bg);
            self.last_luma = (fg, bg, tl, light);
            light
        };
        let fast_cov = if is_light { g.cov_lifted() } else { g.cov() };
        let total = g.width as usize * g.height as usize;
        let cache = self.solid_cache.get_or_insert_with(|| Box::new(SolidGlyphCache::new()));
        if cache.slab.len() + total > SOLID_SLAB_MAX {
            cache.reset();
        }
        let offset = cache.slab.len();
        cache.slab.reserve(total);
        // SAFETY: `render_solid_glyph` overwrites every element in `0..total` before `set_len`.
        unsafe {
            let dst = std::slice::from_raw_parts_mut(cache.slab.as_mut_ptr().add(offset), total);
            render_solid_glyph(dst, fast_cov, fg, bg, g.lcd);
            cache.slab.set_len(offset + total);
        }
        let set = &mut cache.sets[set_idx];
        let mut victim_bit = set.ways[0].offset & 0x8000_0000;
        let way = if set.ways[0].cov_ptr == 0 {
            0
        } else if set.ways[1].cov_ptr == 0 {
            1
        } else {
            let w = (victim_bit != 0) as usize;
            victim_bit ^= 0x8000_0000;
            w
        };
        set.ways[way] = SolidGlyphSlot {
            cov_ptr,
            fg_bg,
            offset: (offset as u32) | if way == 0 { victim_bit } else { 0 },
            cov_len,
        };
        if way == 1 {
            set.ways[0].offset = (set.ways[0].offset & 0x7FFF_FFFF) | victim_bit;
        }
        offset
    }

    /// Grayscale coverage laid on in `color` (1 byte/pixel).
    #[allow(dead_code, clippy::too_many_arguments)]
    fn coverage(&mut self, cov: &[u8], w: usize, h: usize, x: i32, y: i32, color: u32, clip: Rect, lcd: bool) {
        self.coverage_pair(cov, &[], w, h, x, y, color, clip, lcd);
    }

    /// Text's coverage laid on in `color`: 1 byte/pixel for gray, or 4 bytes/pixel
    /// `[B, G, R, 0]` when `lcd` is true. Uses pre-lifted `cov_lifted` + AVX2 SIMD
    /// when available, falling back to exact scalar SWAR blending.
    #[allow(clippy::too_many_arguments)]
    fn coverage_pair(&mut self, cov: &[u8], cov_lifted: &[u8], w: usize, h: usize, x: i32, y: i32, color: u32, clip: Rect, lcd: bool) {
        if w == 0 || h == 0 {
            return;
        }
        let (cx0, cy0, cx1, cy1) = self.bounds(clip);
        let gy0 = (cy0 - y).max(0) as usize;
        let gy1 = (cy1 - y).min(h as i32).max(0) as usize;
        let gx0 = (cx0 - x).max(0) as usize;
        let gx1 = (cx1 - x).min(w as i32).max(0) as usize;
        if gy0 >= gy1 || gx0 >= gx1 {
            return;
        }
        let (lin, _) = tables();
        let color = color & 0x00FF_FFFF;
        let width = self.width as usize;
        let lift = text_lift_fast();
        // Fast path for AVX2 LCD glyphs: `blend_ui_glyph_avx2` handles both
        // uniform and arbitrary/overlapping backgrounds without needing an
        // initial `bg0` pixel read or `luminance_fast(bg0)`.
        #[cfg(target_arch = "x86_64")]
        if lcd && cov_lifted.len() == cov.len() && has_avx2() {
            let text_l = if self.last_luma.0 == color {
                self.last_luma.2
            } else {
                let tl = luminance_fast(lin, color);
                self.last_luma.0 = color;
                self.last_luma.1 = u32::MAX;
                self.last_luma.2 = tl;
                tl
            };
            unsafe {
                if text_l > 1024.0 {
                    blend_ui_glyph_avx2::<true>(&mut self.pixels, width, cov, cov_lifted, w, x, y, gx0, gy0, gy1, gx1 - gx0, color, text_l, lin, lift);
                } else {
                    blend_ui_glyph_avx2::<false>(&mut self.pixels, width, cov, cov_lifted, w, x, y, gx0, gy0, gy1, gx1 - gx0, color, text_l, lin, lift);
                }
            }
            return;
        }
        let bg0 = self.pixels[(y + gy0 as i32) as usize * width + (x + gx0 as i32) as usize];
        let (text_l, is_light0) = if self.last_luma.0 == color && self.last_luma.1 == bg0 {
            (self.last_luma.2, self.last_luma.3)
        } else {
            let tl = if self.last_luma.0 == color { self.last_luma.2 } else { luminance_fast(lin, color) };
            let light = tl > luminance_fast(lin, bg0);
            self.last_luma = (color, bg0, tl, light);
            (tl, light)
        };
        self.coverage_clipped(cov, cov_lifted, w, x, y, gx0, gy0, gy1, gx1 - gx0, color, bg0, is_light0, text_l, lin, lift, lcd);
    }

    #[allow(clippy::too_many_arguments)]
    fn coverage_clipped(
        &mut self,
        cov: &[u8],
        cov_lifted: &[u8],
        w: usize,
        x: i32,
        y: i32,
        gx0: usize,
        gy0: usize,
        gy1: usize,
        count: usize,
        color: u32,
        bg0: u32,
        is_light0: bool,
        text_l: f32,
        lin: &[u16; 256],
        lift: &[u8; 256],
        lcd: bool,
    ) {
        let width = self.width as usize;
        let have_lifted = cov_lifted.len() == cov.len();

        #[cfg(target_arch = "x86_64")]
        if have_lifted && has_avx2() {
            if lcd {
                unsafe {
                    if is_light0 {
                        blend_ui_glyph_avx2::<true>(&mut self.pixels, width, cov, cov_lifted, w, x, y, gx0, gy0, gy1, count, color, text_l, lin, lift);
                    } else {
                        blend_ui_glyph_avx2::<false>(&mut self.pixels, width, cov, cov_lifted, w, x, y, gx0, gy0, gy1, count, color, text_l, lin, lift);
                    }
                }
                return;
            }
            if count >= 1 {
                let fast_cov = if is_light0 { cov_lifted } else { cov };
                let ctx = AvxGlyphCtx {
                    width,
                    w,
                    x,
                    y,
                    gx0,
                    gy0,
                    gy1,
                    count,
                    color,
                    bg0,
                    is_light0,
                    text_l,
                    lin,
                    lift,
                };
                unsafe {
                    blend_gray_avx2(&mut self.pixels, cov, fast_cov, &ctx);
                }
                return;
            }
        }

        let mut ground = (bg0, is_light0);
        if lcd {
            let (sr, sg, sb) = ((color >> 16) & 0xFF, (color >> 8) & 0xFF, color & 0xFF);
            for gy in gy0..gy1 {
                let dst_row = (y + gy as i32) as usize * width + (x + gx0 as i32) as usize;
                let dst_slice = &mut self.pixels[dst_row..dst_row + count];
                let cov_row = (gy * w + gx0) * 4;
                let cov_slice = &cov[cov_row..cov_row + count * 4];
                if have_lifted {
                    let lifted_slice = &cov_lifted[cov_row..cov_row + count * 4];
                    for i in 0..count {
                        let o = i * 4;
                        let (ab, ag, ar) = (cov_slice[o], cov_slice[o + 1], cov_slice[o + 2]);
                        if (ab | ag | ar) == 0 {
                            continue;
                        }
                        let p = &mut dst_slice[i];
                        if (ab & ag & ar) == 255 {
                            *p = color;
                            continue;
                        }
                        if ground.0 != *p {
                            ground = (*p, text_l > luminance_fast(lin, *p));
                        }
                        let (kb, kg, kr) = if ground.1 {
                            (lifted_slice[o] as u32, lifted_slice[o + 1] as u32, lifted_slice[o + 2] as u32)
                        } else {
                            (ab as u32, ag as u32, ar as u32)
                        };
                        let d = *p;
                        let r = div255(sr * kr + ((d >> 16) & 0xFF) * (255 - kr));
                        let g = div255(sg * kg + ((d >> 8) & 0xFF) * (255 - kg));
                        let b = div255(sb * kb + (d & 0xFF) * (255 - kb));
                        *p = (r << 16) | (g << 8) | b;
                    }
                } else {
                    for i in 0..count {
                        let o = i * 4;
                        let (ab, ag, ar) = (cov_slice[o], cov_slice[o + 1], cov_slice[o + 2]);
                        if (ab | ag | ar) == 0 {
                            continue;
                        }
                        let p = &mut dst_slice[i];
                        if (ab & ag & ar) == 255 {
                            *p = color;
                            continue;
                        }
                        if ground.0 != *p {
                            ground = (*p, text_l > luminance_fast(lin, *p));
                        }
                        let (kb, kg, kr) = if ground.1 {
                            (lift[ab as usize] as u32, lift[ag as usize] as u32, lift[ar as usize] as u32)
                        } else {
                            (ab as u32, ag as u32, ar as u32)
                        };
                        let d = *p;
                        let r = div255(sr * kr + ((d >> 16) & 0xFF) * (255 - kr));
                        let g = div255(sg * kg + ((d >> 8) & 0xFF) * (255 - kg));
                        let b = div255(sb * kb + (d & 0xFF) * (255 - kb));
                        *p = (r << 16) | (g << 8) | b;
                    }
                }
            }
        } else {
            for gy in gy0..gy1 {
                let dst_row = (y + gy as i32) as usize * width + (x + gx0 as i32) as usize;
                let dst_slice = &mut self.pixels[dst_row..dst_row + count];
                let cov_row = gy * w + gx0;
                let cov_slice = &cov[cov_row..cov_row + count];
                for i in 0..count {
                    let a = cov_slice[i];
                    if a == 0 {
                        continue;
                    }
                    let p = &mut dst_slice[i];
                    if a == 255 {
                        *p = color;
                        continue;
                    }
                    if ground.0 != *p {
                        ground = (*p, text_l > luminance_fast(lin, *p));
                    }
                    let k = if ground.1 { lift[a as usize] as u32 } else { a as u32 };
                    *p = blend(*p, color, k);
                }
            }
        }
    }

    /// Draws a single UI glyph using inline SSE2 arbitrary-destination LCD blending
    /// (zero `vzeroupper`, zero per-pixel luminance on monotonic colors, handles both
    /// uniform and arbitrary/overlapping backgrounds seamlessly).
    #[allow(clippy::too_many_arguments)]
    #[inline(always)]
    fn draw_ui_glyph(
        &mut self,
        cov: &[u8],
        lifted: &[u8],
        w: usize,
        h: usize,
        gx: i32,
        gy: i32,
        color: u32,
        text_l: f32,
        lin: &[u16; 256],
        lift: &[u8; 256],
        (cx0, cy0, cx1, cy1): (i32, i32, i32, i32),
        lcd: bool,
    ) {
        let gy0 = (cy0 - gy).max(0) as usize;
        let gy1 = (cy1 - gy).min(h as i32).max(0) as usize;
        let gx0 = (cx0 - gx).max(0) as usize;
        let gx1 = (cx1 - gx).min(w as i32).max(0) as usize;
        if gy0 >= gy1 || gx0 >= gx1 {
            return;
        }
        let span = gx1 - gx0;
        let width = self.width as usize;
        #[cfg(target_arch = "x86_64")]
        if lcd && lifted.len() == cov.len() {
            let prefer_lifted = text_l > 1024.0;
            unsafe {
                blend_lcd_sse2_inline(&mut self.pixels, width, cov, lifted, w, gx, gy, gx0, gy0, gy1, span, color, text_l, prefer_lifted, lin, lift);
            }
            return;
        }
        let bg0 = self.pixels[(gy + gy0 as i32) as usize * width + (gx + gx0 as i32) as usize];
        let is_light0 = if self.last_luma.0 == color && self.last_luma.1 == bg0 {
            self.last_luma.3
        } else {
            let light = text_l > luminance_fast(lin, bg0);
            self.last_luma = (color, bg0, text_l, light);
            light
        };
        self.coverage_clipped(cov, lifted, w, gx, gy, gx0, gy0, gy1, span, color, bg0, is_light0, text_l, lin, lift, lcd);
    }

    /// Text in an interface font, its top at `y`. Returns where it ends.
    pub fn text(&mut self, font: &mut UiFont, text: &str, mut x: f32, y: i32, color: u32, clip: Rect) -> i32 {
        let (ascent, lcd) = (font.ascent, font.lcd.is_some());
        let (lin, _) = tables();
        let color = color & 0x00FF_FFFF;
        let text_l = luminance_fast(lin, color);
        let lift = text_lift_fast();
        let bounds = self.bounds(clip);
        if bounds.0 >= bounds.2 || bounds.1 >= bounds.3 {
            for c in text.chars() {
                x += font.glyph(c).metrics.advance_width;
            }
            return x.round() as i32;
        }
        #[cfg(target_arch = "x86_64")]
        if has_avx2() {
            let width = self.width as usize;
            return unsafe {
                if lcd {
                    if text_l > 1024.0 {
                        text_str_lcd_avx2::<true>(&mut self.pixels, width, font, text, x, y, color, text_l, lin, lift, bounds)
                    } else {
                        text_str_lcd_avx2::<false>(&mut self.pixels, width, font, text, x, y, color, text_l, lin, lift, bounds)
                    }
                } else if text_l > 1024.0 {
                    text_str_gray_avx2::<true>(&mut self.pixels, width, font, text, x, y, color, text_l, lin, lift, bounds)
                } else {
                    text_str_gray_avx2::<false>(&mut self.pixels, width, font, text, x, y, color, text_l, lin, lift, bounds)
                }
            };
        }
        for c in text.chars() {
            let g = font.glyph(c);
            let m = g.metrics;
            if m.width > 0 && m.height > 0 {
                let (gx, gy) = (x.round() as i32 + m.xmin as i32, y + ascent - (m.height as i32 + m.ymin as i32));
                self.draw_ui_glyph(g.cov(), g.lifted(), m.width as usize, m.height as usize, gx, gy, color, text_l, lin, lift, bounds, lcd);
            }
            x += m.advance_width;
        }
        x.round() as i32
    }

    /// Zero-alloc text drawing for a `&[char]` slice (e.g. `TextField`).
    pub fn text_chars(&mut self, font: &mut UiFont, chars: &[char], mut x: f32, y: i32, color: u32, clip: Rect) -> i32 {
        let (ascent, lcd) = (font.ascent, font.lcd.is_some());
        let (lin, _) = tables();
        let color = color & 0x00FF_FFFF;
        let text_l = luminance_fast(lin, color);
        let lift = text_lift_fast();
        let bounds = self.bounds(clip);
        if bounds.0 >= bounds.2 || bounds.1 >= bounds.3 {
            for &c in chars {
                x += font.glyph(c).metrics.advance_width;
            }
            return x.round() as i32;
        }
        #[cfg(target_arch = "x86_64")]
        if has_avx2() {
            let width = self.width as usize;
            return unsafe {
                if lcd {
                    if text_l > 1024.0 {
                        text_chars_lcd_avx2::<true>(&mut self.pixels, width, font, chars, x, y, color, text_l, lin, lift, bounds)
                    } else {
                        text_chars_lcd_avx2::<false>(&mut self.pixels, width, font, chars, x, y, color, text_l, lin, lift, bounds)
                    }
                } else if text_l > 1024.0 {
                    text_chars_gray_avx2::<true>(&mut self.pixels, width, font, chars, x, y, color, text_l, lin, lift, bounds)
                } else {
                    text_chars_gray_avx2::<false>(&mut self.pixels, width, font, chars, x, y, color, text_l, lin, lift, bounds)
                }
            };
        }
        for &c in chars {
            let g = font.glyph(c);
            let m = g.metrics;
            if m.width > 0 && m.height > 0 {
                let (gx, gy) = (x.round() as i32 + m.xmin as i32, y + ascent - (m.height as i32 + m.ymin as i32));
                self.draw_ui_glyph(g.cov(), g.lifted(), m.width as usize, m.height as usize, gx, gy, color, text_l, lin, lift, bounds, lcd);
            }
            x += m.advance_width;
        }
        x.round() as i32
    }

    /// Zero-alloc text drawing for a `&[char]` slice that also returns the x
    /// coordinate after character `cursor_idx` in one single pass (used by `TextField`).
    #[allow(clippy::too_many_arguments)]
    pub fn text_chars_with_cursor_x(&mut self, font: &mut UiFont, chars: &[char], x0: i32, y: i32, color: u32, clip: Rect, cursor_idx: usize) -> (i32, i32) {
        if cursor_idx == 0 {
            let end = self.text_chars(font, chars, x0 as f32, y, color, clip);
            return (end, x0);
        }
        if cursor_idx >= chars.len() {
            let end = self.text_chars(font, chars, x0 as f32, y, color, clip);
            return (end, end);
        }
        let mut acc = 0.0f32;
        for &c in &chars[..cursor_idx] {
            acc += font.glyph(c).metrics.advance_width;
        }
        let cx = x0 + acc.round() as i32;
        let end = self.text_chars(font, chars, x0 as f32, y, color, clip);
        (end, cx)
    }

    /// Text cut to `room` pixels wide, with … where it was cut.
    /// Single-pass width measurement with early exit + zero heap allocation when truncated.
    pub fn text_fit(&mut self, font: &mut UiFont, text: &str, x: i32, y: i32, room: i32, color: u32, clip: Rect) -> i32 {
        let ell_w = font.glyph('…').metrics.advance_width;
        let mut total = 0.0f32;
        let mut cut_end = 0usize;
        let mut cutting = false;
        for (idx, c) in text.char_indices() {
            let w = font.glyph(c).metrics.advance_width;
            total += w;
            if !cutting {
                if (total + ell_w).round() as i32 <= room {
                    cut_end = idx + c.len_utf8();
                } else {
                    cutting = true;
                    if (total.round() as i32) > room {
                        break;
                    }
                }
            } else if (total.round() as i32) > room {
                break;
            }
        }
        if (total.round() as i32) <= room {
            return self.text(font, text, x as f32, y, color, clip);
        }
        let (ascent, lcd) = (font.ascent, font.lcd.is_some());
        let (lin, _) = tables();
        let color = color & 0x00FF_FFFF;
        let text_l = luminance_fast(lin, color);
        let lift = text_lift_fast();
        let bounds = self.bounds(clip);
        let mut xf = x as f32;
        if bounds.0 >= bounds.2 || bounds.1 >= bounds.3 {
            for c in text[..cut_end].chars().chain(std::iter::once('…')) {
                xf += font.glyph(c).metrics.advance_width;
            }
            return xf.round() as i32;
        }
        #[cfg(target_arch = "x86_64")]
        if has_avx2() {
            let width = self.width as usize;
            let iter = text[..cut_end].chars().chain(std::iter::once('…'));
            return unsafe {
                if lcd {
                    if text_l > 1024.0 {
                        text_iter_lcd_avx2::<true>(&mut self.pixels, width, font, iter, xf, y, color, text_l, lin, lift, bounds)
                    } else {
                        text_iter_lcd_avx2::<false>(&mut self.pixels, width, font, iter, xf, y, color, text_l, lin, lift, bounds)
                    }
                } else if text_l > 1024.0 {
                    text_iter_gray_avx2::<true>(&mut self.pixels, width, font, iter, xf, y, color, text_l, lin, lift, bounds)
                } else {
                    text_iter_gray_avx2::<false>(&mut self.pixels, width, font, iter, xf, y, color, text_l, lin, lift, bounds)
                }
            };
        }
        for c in text[..cut_end].chars().chain(std::iter::once('…')) {
            let g = font.glyph(c);
            let m = g.metrics;
            if m.width > 0 && m.height > 0 {
                let (gx, gy) = (xf.round() as i32 + m.xmin as i32, y + ascent - (m.height as i32 + m.ymin as i32));
                self.draw_ui_glyph(g.cov(), g.lifted(), m.width as usize, m.height as usize, gx, gy, color, text_l, lin, lift, bounds, lcd);
            }
            xf += m.advance_width;
        }
        xf.round() as i32
    }
}

/// AVX2 2x-unrolled gather downscaler for `Canvas::snapshot` with exact Bresenham
/// row stepping (zero `idiv`).
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
#[allow(clippy::too_many_arguments)]
unsafe fn snapshot_gather_avx2(src_base: *const u32, stride: usize, dst_base: *mut u32, sx_ptr: *const i32, wu: usize, hu: usize, ry: i32, rh: i32, height: i32, max_y: i32) {
    use std::arch::x86_64::*;
    let step_q = rh / height;
    let step_r = rh % height;
    let mut sy_cur = ry;
    let mut sy_rem = 0i32;
    for y in 0..hu {
        let sy = sy_cur.clamp(0, max_y) as usize;
        sy_cur += step_q;
        sy_rem += step_r;
        if sy_rem >= height {
            sy_cur += 1;
            sy_rem -= height;
        }
        let srow = src_base.add(sy * stride) as *const i32;
        let drow = dst_base.add(y * wu);
        let mut x = 0usize;
        while x + 16 <= wu {
            let idx0 = _mm256_loadu_si256(sx_ptr.add(x) as *const __m256i);
            let idx1 = _mm256_loadu_si256(sx_ptr.add(x + 8) as *const __m256i);
            let p0 = _mm256_i32gather_epi32::<4>(srow, idx0);
            let p1 = _mm256_i32gather_epi32::<4>(srow, idx1);
            _mm256_storeu_si256(drow.add(x) as *mut __m256i, p0);
            _mm256_storeu_si256(drow.add(x + 8) as *mut __m256i, p1);
            x += 16;
        }
        while x + 8 <= wu {
            let idx0 = _mm256_loadu_si256(sx_ptr.add(x) as *const __m256i);
            let p0 = _mm256_i32gather_epi32::<4>(srow, idx0);
            _mm256_storeu_si256(drow.add(x) as *mut __m256i, p0);
            x += 8;
        }
        while x < wu {
            *drow.add(x) = *(srow.add(*sx_ptr.add(x) as usize) as *const u32);
            x += 1;
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
#[inline]
#[allow(clippy::too_many_arguments)]
unsafe fn blend_span_const_avx2(
    row_ptr: *mut u32,
    a: i32,
    b: i32,
    color: u32,
    alpha: u32,
    vinv: std::arch::x86_64::__m256i,
    v257: std::arch::x86_64::__m256i,
    mask_rb: std::arch::x86_64::__m256i,
    mask_g: std::arch::x86_64::__m256i,
    vadd_rb: std::arch::x86_64::__m256i,
    vadd_g: std::arch::x86_64::__m256i,
) {
    use std::arch::x86_64::*;
    if a >= b {
        return;
    }
    let len = (b - a) as usize;
    let ptr = row_ptr.add(a as usize);
    let mut i = 0usize;
    while i + 16 <= len {
        let d0 = _mm256_loadu_si256(ptr.add(i) as *const __m256i);
        let d1 = _mm256_loadu_si256(ptr.add(i + 8) as *const __m256i);
        let r0_rb = _mm256_mulhi_epu16(_mm256_add_epi16(vadd_rb, _mm256_mullo_epi16(_mm256_and_si256(d0, mask_rb), vinv)), v257);
        let r0_g = _mm256_slli_epi16(_mm256_mulhi_epu16(_mm256_add_epi16(vadd_g, _mm256_mullo_epi16(_mm256_and_si256(_mm256_srli_epi16(d0, 8), mask_g), vinv)), v257), 8);
        let r1_rb = _mm256_mulhi_epu16(_mm256_add_epi16(vadd_rb, _mm256_mullo_epi16(_mm256_and_si256(d1, mask_rb), vinv)), v257);
        let r1_g = _mm256_slli_epi16(_mm256_mulhi_epu16(_mm256_add_epi16(vadd_g, _mm256_mullo_epi16(_mm256_and_si256(_mm256_srli_epi16(d1, 8), mask_g), vinv)), v257), 8);
        _mm256_storeu_si256(ptr.add(i) as *mut __m256i, _mm256_or_si256(r0_rb, r0_g));
        _mm256_storeu_si256(ptr.add(i + 8) as *mut __m256i, _mm256_or_si256(r1_rb, r1_g));
        i += 16;
    }
    if i + 8 <= len {
        let d0 = _mm256_loadu_si256(ptr.add(i) as *const __m256i);
        let r0_rb = _mm256_mulhi_epu16(_mm256_add_epi16(vadd_rb, _mm256_mullo_epi16(_mm256_and_si256(d0, mask_rb), vinv)), v257);
        let r0_g = _mm256_slli_epi16(_mm256_mulhi_epu16(_mm256_add_epi16(vadd_g, _mm256_mullo_epi16(_mm256_and_si256(_mm256_srli_epi16(d0, 8), mask_g), vinv)), v257), 8);
        _mm256_storeu_si256(ptr.add(i) as *mut __m256i, _mm256_or_si256(r0_rb, r0_g));
        i += 8;
    }
    if i + 4 <= len {
        let vinv128 = _mm256_castsi256_si128(vinv);
        let v257_128 = _mm256_castsi256_si128(v257);
        let mask_rb128 = _mm256_castsi256_si128(mask_rb);
        let mask_g128 = _mm256_castsi256_si128(mask_g);
        let vadd_rb128 = _mm256_castsi256_si128(vadd_rb);
        let vadd_g128 = _mm256_castsi256_si128(vadd_g);
        let d0 = _mm_loadu_si128(ptr.add(i) as *const __m128i);
        let r0_rb = _mm_mulhi_epu16(_mm_add_epi16(vadd_rb128, _mm_mullo_epi16(_mm_and_si128(d0, mask_rb128), vinv128)), v257_128);
        let r0_g = _mm_slli_epi16(_mm_mulhi_epu16(_mm_add_epi16(vadd_g128, _mm_mullo_epi16(_mm_and_si128(_mm_srli_epi16(d0, 8), mask_g128), vinv128)), v257_128), 8);
        _mm_storeu_si128(ptr.add(i) as *mut __m128i, _mm_or_si128(r0_rb, r0_g));
        i += 4;
    }
    while i < len {
        let p = ptr.add(i);
        *p = blend(*p, color, alpha);
        i += 1;
    }
}

/// Single-entry AVX2 `round_fill_except` for translucent fills and panel shadows:
/// eliminates per-row AVX2 entry/`vzeroupper` and keeps all 6 YMM constants live in registers.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
#[allow(clippy::too_many_arguments)]
unsafe fn round_fill_except_avx2(
    pixels: &mut [u32],
    width: usize,
    r: Rect,
    radius: i32,
    color: u32,
    alpha: u32,
    hole: Option<(Rect, i32)>,
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
) {
    use std::arch::x86_64::*;
    let color = color & 0x00FF_FFFF;
    let rad = radius as f32;
    let outer2 = (rad + 0.5) * (rad + 0.5);
    let inner2 = (rad - 0.5).max(0.0) * (rad - 0.5).max(0.0);

    let vinv = _mm256_set1_epi16((255 - alpha) as i16);
    let v257 = _mm256_set1_epi16(257);
    let mask_rb = _mm256_set1_epi16(0x00FF);
    let mask_g = _mm256_set1_epi32(0x0000_00FF);
    let vsrc_rb = _mm256_set1_epi32((color & 0x00FF_00FF) as i32);
    let vsrc_g = _mm256_set1_epi32(((color >> 8) & 0xFF) as i32);
    let va = _mm256_set1_epi16(alpha as i16);
    let v128 = _mm256_set1_epi16(128);
    let vadd_rb = _mm256_add_epi16(_mm256_mullo_epi16(vsrc_rb, va), v128);
    let vadd_g = _mm256_add_epi16(_mm256_mullo_epi16(vsrc_g, va), v128);

    let base_ptr = pixels.as_mut_ptr();

    for y in y0..y1 {
        let row_ptr = base_ptr.add(y as usize * width);
        let cov_y = hole.and_then(|(h, hr)| {
            if y < h.y || y >= h.y + h.h {
                return None;
            }
            let inset = if y < h.y + hr || y >= h.y + h.h - hr { hr } else { 0 };
            Some((h.x + inset, h.x + h.w - inset))
        });
        let dy = if y < r.y + radius {
            (r.y + radius) as f32 - (y as f32 + 0.5)
        } else if y >= r.y + r.h - radius {
            (y as f32 + 0.5) - (r.y + r.h - radius) as f32
        } else {
            0.0
        };
        let (left, right) = if dy > 0.0 {
            let dy2 = dy * dy;
            let dx_out = (outer2 - dy2).max(0.0).sqrt();
            let dx_in = (inner2 - dy2).max(0.0).sqrt();
            let l_cx = (r.x + radius) as f32;
            let r_cx = (r.x + r.w - radius) as f32;
            let l_out = ((l_cx - 0.5 - dx_out).floor() as i32).clamp(x0, x1);
            let l_in = ((l_cx - 0.5 - dx_in).ceil() as i32 + 1).min(r.x + radius).clamp(l_out, x1);
            let r_in = ((r_cx - 0.5 + dx_in).floor() as i32).max(r.x + r.w - radius).clamp(l_in, x1);
            let r_out = ((r_cx - 0.5 + dx_out).ceil() as i32 + 1).clamp(r_in, x1);
            for x in (l_out..l_in).chain(r_in..r_out) {
                if cov_y.is_some_and(|(a0, b0)| x >= a0 && x < b0) {
                    continue;
                }
                let dx = if x < r.x + radius { l_cx - (x as f32 + 0.5) } else { (x as f32 + 0.5) - r_cx };
                let cover = if dx > 0.0 {
                    let d2 = dx * dx + dy2;
                    if d2 >= outer2 {
                        continue;
                    } else if d2 <= inner2 {
                        1.0
                    } else {
                        (rad + 0.5 - d2.sqrt()).clamp(0.0, 1.0)
                    }
                } else {
                    1.0
                };
                let a = (cover * alpha as f32) as u32;
                if a > 0 {
                    let p = row_ptr.add(x as usize);
                    *p = blend(*p, color, a);
                }
            }
            (l_in, r_in)
        } else {
            (x0, x1)
        };
        match cov_y {
            Some((a0, b0)) => {
                blend_span_const_avx2(row_ptr, left, a0.clamp(left, right), color, alpha, vinv, v257, mask_rb, mask_g, vadd_rb, vadd_g);
                blend_span_const_avx2(row_ptr, b0.clamp(left, right), right, color, alpha, vinv, v257, mask_rb, mask_g, vadd_rb, vadd_g);
            }
            None => blend_span_const_avx2(row_ptr, left, right, color, alpha, vinv, v257, mask_rb, mask_g, vadd_rb, vadd_g),
        }
    }
}

/// Whole-image AVX2 scaled picture blit with exact Bresenham row stepping
/// (zero `idiv`), 3-op opaque check, and 2x-unrolled upscaling.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
#[allow(clippy::too_many_arguments)]
unsafe fn picture_scaled_avx2(
    dst_pixels: &mut [u32],
    width: usize,
    pixels: &[u32],
    pw_usize: usize,
    src_y: u32,
    dest_y: i32,
    sh: i64,
    dh: i64,
    x0: i32,
    y0: i32,
    y1: i32,
    sx_lut: &[i32],
    rel_lut: &[i32],
    upscaling: bool,
) {
    use std::arch::x86_64::*;
    let zero = _mm256_setzero_si256();
    let v128 = _mm256_set1_epi16(128);
    let v257 = _mm256_set1_epi16(257);
    let rgb_mask = _mm256_set1_epi32(0x00FF_FFFF);
    let alpha_mask = _mm256_set1_epi32(0xFF00_0000u32 as i32);
    let shuf_alpha = _mm256_setr_epi8(
        3, 3, 3, -1, 7, 7, 7, -1, 11, 11, 11, -1, 15, 15, 15, -1,
        3, 3, 3, -1, 7, 7, 7, -1, 11, 11, 11, -1, 15, 15, 15, -1,
    );
    let valid_w = sx_lut.len();
    let sx_ptr = sx_lut.as_ptr();
    let rel_ptr = rel_lut.as_ptr();
    let dst_base = dst_pixels.as_mut_ptr();
    let mut prev_sy = usize::MAX;
    let mut prev_all_opaque = false;
    let mut prev_drow = 0usize;

    let y_start_num = (y0 - dest_y) as i64 * sh;
    let mut sy_cur = src_y as i64 + y_start_num / dh;
    let mut sy_rem = y_start_num % dh;
    if sy_rem < 0 {
        sy_cur -= 1;
        sy_rem += dh;
    }
    let sy_step_q = sh / dh;
    let sy_step_r = sh % dh;

    for y in y0..y1 {
        let sy = sy_cur as usize;
        sy_cur += sy_step_q;
        sy_rem += sy_step_r;
        if sy_rem >= dh {
            sy_cur += 1;
            sy_rem -= dh;
        }
        let srow = sy * pw_usize;
        if srow >= pixels.len() {
            continue;
        }
        let src_slice = &pixels[srow..pixels.len().min(srow + pw_usize)];
        let row_valid = if src_slice.len() == pw_usize {
            valid_w
        } else {
            sx_lut.partition_point(|&sx| (sx as usize) < src_slice.len())
        };
        if row_valid == 0 {
            continue;
        }
        let drow = y as usize * width + x0 as usize;
        if sy == prev_sy && prev_all_opaque && row_valid == valid_w {
            copy_u32_span_avx2(dst_base.add(prev_drow), dst_base.add(drow), row_valid, false);
            continue;
        }
        let dst = dst_base.add(drow);
        let src_p = src_slice.as_ptr();
        let src_i32 = src_p as *const i32;
        let src_len = src_slice.len();
        let mut all_opaque = true;
        let mut i = 0usize;

        if upscaling {
            let mut fast_end = row_valid & !7;
            while fast_end > 0 && (*sx_ptr.add(fast_end - 8) as usize) + 8 > src_len {
                fast_end -= 8;
            }
            while i + 16 <= fast_end {
                let b0 = *sx_ptr.add(i) as usize;
                let b1 = *sx_ptr.add(i + 8) as usize;
                let s0 = _mm256_permutevar8x32_epi32(
                    _mm256_loadu_si256(src_p.add(b0) as *const __m256i),
                    _mm256_loadu_si256(rel_ptr.add(i) as *const __m256i),
                );
                let s1 = _mm256_permutevar8x32_epi32(
                    _mm256_loadu_si256(src_p.add(b1) as *const __m256i),
                    _mm256_loadu_si256(rel_ptr.add(i + 8) as *const __m256i),
                );
                let both_a = _mm256_and_si256(_mm256_and_si256(s0, s1), alpha_mask);
                if _mm256_movemask_epi8(_mm256_cmpeq_epi32(both_a, alpha_mask)) == -1 {
                    _mm256_storeu_si256(dst.add(i) as *mut __m256i, _mm256_and_si256(s0, rgb_mask));
                    _mm256_storeu_si256(dst.add(i + 8) as *mut __m256i, _mm256_and_si256(s1, rgb_mask));
                } else {
                    for (s8, off) in [(s0, i), (s1, i + 8)] {
                        let a_bytes = _mm256_and_si256(s8, alpha_mask);
                        if _mm256_movemask_epi8(_mm256_cmpeq_epi32(a_bytes, alpha_mask)) == -1 {
                            _mm256_storeu_si256(dst.add(off) as *mut __m256i, _mm256_and_si256(s8, rgb_mask));
                        } else {
                            all_opaque = false;
                            if _mm256_testz_si256(a_bytes, a_bytes) == 0 {
                                let d8 = _mm256_and_si256(_mm256_loadu_si256(dst.add(off) as *const __m256i), rgb_mask);
                                let a8 = _mm256_shuffle_epi8(s8, shuf_alpha);
                                let d_lo = _mm256_unpacklo_epi8(d8, zero);
                                let d_hi = _mm256_unpackhi_epi8(d8, zero);
                                let s_lo = _mm256_unpacklo_epi8(s8, zero);
                                let s_hi = _mm256_unpackhi_epi8(s8, zero);
                                let a_lo = _mm256_unpacklo_epi8(a8, zero);
                                let a_hi = _mm256_unpackhi_epi8(a8, zero);
                                let base_lo = _mm256_add_epi16(_mm256_sub_epi16(_mm256_slli_epi16(d_lo, 8), d_lo), v128);
                                let base_hi = _mm256_add_epi16(_mm256_sub_epi16(_mm256_slli_epi16(d_hi, 8), d_hi), v128);
                                let p_lo = _mm256_add_epi16(base_lo, _mm256_mullo_epi16(_mm256_sub_epi16(s_lo, d_lo), a_lo));
                                let p_hi = _mm256_add_epi16(base_hi, _mm256_mullo_epi16(_mm256_sub_epi16(s_hi, d_hi), a_hi));
                                let r_lo = _mm256_mulhi_epu16(p_lo, v257);
                                let r_hi = _mm256_mulhi_epu16(p_hi, v257);
                                _mm256_storeu_si256(dst.add(off) as *mut __m256i, _mm256_and_si256(_mm256_packus_epi16(r_lo, r_hi), rgb_mask));
                            }
                        }
                    }
                }
                i += 16;
            }
        }

        while i + 8 <= row_valid {
            let idx = _mm256_loadu_si256(sx_ptr.add(i) as *const __m256i);
            let s8 = _mm256_i32gather_epi32::<4>(src_i32, idx);
            let a_bytes = _mm256_and_si256(s8, alpha_mask);
            if _mm256_movemask_epi8(_mm256_cmpeq_epi32(a_bytes, alpha_mask)) == -1 {
                _mm256_storeu_si256(dst.add(i) as *mut __m256i, _mm256_and_si256(s8, rgb_mask));
            } else {
                all_opaque = false;
                if _mm256_testz_si256(a_bytes, a_bytes) == 0 {
                    let d8 = _mm256_and_si256(_mm256_loadu_si256(dst.add(i) as *const __m256i), rgb_mask);
                    let a8 = _mm256_shuffle_epi8(s8, shuf_alpha);
                    let d_lo = _mm256_unpacklo_epi8(d8, zero);
                    let d_hi = _mm256_unpackhi_epi8(d8, zero);
                    let s_lo = _mm256_unpacklo_epi8(s8, zero);
                    let s_hi = _mm256_unpackhi_epi8(s8, zero);
                    let a_lo = _mm256_unpacklo_epi8(a8, zero);
                    let a_hi = _mm256_unpackhi_epi8(a8, zero);
                    let base_lo = _mm256_add_epi16(_mm256_sub_epi16(_mm256_slli_epi16(d_lo, 8), d_lo), v128);
                    let base_hi = _mm256_add_epi16(_mm256_sub_epi16(_mm256_slli_epi16(d_hi, 8), d_hi), v128);
                    let p_lo = _mm256_add_epi16(base_lo, _mm256_mullo_epi16(_mm256_sub_epi16(s_lo, d_lo), a_lo));
                    let p_hi = _mm256_add_epi16(base_hi, _mm256_mullo_epi16(_mm256_sub_epi16(s_hi, d_hi), a_hi));
                    let r_lo = _mm256_mulhi_epu16(p_lo, v257);
                    let r_hi = _mm256_mulhi_epu16(p_hi, v257);
                    _mm256_storeu_si256(dst.add(i) as *mut __m256i, _mm256_and_si256(_mm256_packus_epi16(r_lo, r_hi), rgb_mask));
                }
            }
            i += 8;
        }
        while i < row_valid {
            let s = *src_p.add(*sx_ptr.add(i) as usize);
            let a = s >> 24;
            if a >= 255 {
                *dst.add(i) = s & 0x00FF_FFFF;
            } else {
                all_opaque = false;
                if a > 0 {
                    *dst.add(i) = blend(*dst.add(i), s & 0x00FF_FFFF, a);
                }
            }
            i += 1;
        }
        prev_sy = sy;
        prev_all_opaque = all_opaque;
        prev_drow = drow;
    }
}

/// AVX2 2x-unrolled constant-alpha 2D rectangle blender (`0 < alpha < 255`),
/// bit-for-bit identical to `blend(dst, src, alpha)`. Uses exact `vpmaddubsw`
/// identity (`4` live constant YMMs, zero register spills).
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn blend_blit_rect_avx2(mut d: *mut u32, dst_stride: usize, mut s: *const u32, src_stride: usize, span: usize, rows: usize, alpha: u32) {
    use std::arch::x86_64::*;
    let swap = alpha <= 127;
    let k = if swap { alpha as i8 } else { (255 - alpha) as i8 };
    let coef_pair = ((k as u8) as u16) | ((((-1i16 - k as i16) as i8) as u8 as u16) << 8);
    let vcoef = _mm256_set1_epi16(coef_pair as i16);
    let v128_u8 = _mm256_set1_epi8(128u8 as i8);
    let v257 = _mm256_set1_epi16(257);
    let rgb_mask = _mm256_set1_epi32(0x00FF_FFFF);

    macro_rules! blend8 {
        ($hi_vec:expr, $lo_vec:expr) => {{
            let b_lo = _mm256_unpacklo_epi8(v128_u8, $hi_vec);
            let b_hi = _mm256_unpackhi_epi8(v128_u8, $hi_vec);
            let diff_lo = _mm256_maddubs_epi16(_mm256_unpacklo_epi8($lo_vec, $hi_vec), vcoef);
            let diff_hi = _mm256_maddubs_epi16(_mm256_unpackhi_epi8($lo_vec, $hi_vec), vcoef);
            let r_lo = _mm256_mulhi_epu16(_mm256_add_epi16(b_lo, diff_lo), v257);
            let r_hi = _mm256_mulhi_epu16(_mm256_add_epi16(b_hi, diff_hi), v257);
            _mm256_and_si256(_mm256_packus_epi16(r_lo, r_hi), rgb_mask)
        }};
    }

    for _ in 0..rows {
        let mut i = 0usize;
        if swap {
            while i + 16 <= span {
                let d0 = _mm256_loadu_si256(d.add(i) as *const __m256i);
                let s0 = _mm256_loadu_si256(s.add(i) as *const __m256i);
                let d1 = _mm256_loadu_si256(d.add(i + 8) as *const __m256i);
                let s1 = _mm256_loadu_si256(s.add(i + 8) as *const __m256i);
                _mm256_storeu_si256(d.add(i) as *mut __m256i, blend8!(d0, s0));
                _mm256_storeu_si256(d.add(i + 8) as *mut __m256i, blend8!(d1, s1));
                i += 16;
            }
            while i + 8 <= span {
                let d0 = _mm256_loadu_si256(d.add(i) as *const __m256i);
                let s0 = _mm256_loadu_si256(s.add(i) as *const __m256i);
                _mm256_storeu_si256(d.add(i) as *mut __m256i, blend8!(d0, s0));
                i += 8;
            }
        } else {
            while i + 16 <= span {
                let d0 = _mm256_loadu_si256(d.add(i) as *const __m256i);
                let s0 = _mm256_loadu_si256(s.add(i) as *const __m256i);
                let d1 = _mm256_loadu_si256(d.add(i + 8) as *const __m256i);
                let s1 = _mm256_loadu_si256(s.add(i + 8) as *const __m256i);
                _mm256_storeu_si256(d.add(i) as *mut __m256i, blend8!(s0, d0));
                _mm256_storeu_si256(d.add(i + 8) as *mut __m256i, blend8!(s1, d1));
                i += 16;
            }
            while i + 8 <= span {
                let d0 = _mm256_loadu_si256(d.add(i) as *const __m256i);
                let s0 = _mm256_loadu_si256(s.add(i) as *const __m256i);
                _mm256_storeu_si256(d.add(i) as *mut __m256i, blend8!(s0, d0));
                i += 8;
            }
        }
        while i < span {
            *d.add(i) = blend(*d.add(i), *s.add(i), alpha);
            i += 1;
        }
        d = d.add(dst_stride);
        s = s.add(src_stride);
    }
}

/// Single-entry 2x-unrolled AVX2 ARGB rectangle blender (eliminates per-row `vzeroupper`
/// and uses 1-op `mulhi_epu16(p, 257)`). Used for 1:1 `Canvas::picture` and color emoji.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn blend_argb_rect_avx2(mut dst: *mut u32, dst_stride: usize, mut src: *const u32, src_stride: usize, len: usize, rows: usize) {
    use std::arch::x86_64::*;
    let zero = _mm256_setzero_si256();
    let v128 = _mm256_set1_epi16(128);
    let v257 = _mm256_set1_epi16(257);
    let rgb_mask = _mm256_set1_epi32(0x00FF_FFFF);
    let alpha_mask = _mm256_set1_epi32(0xFF00_0000u32 as i32);
    let shuf_alpha = _mm256_setr_epi8(
        3, 3, 3, -1, 7, 7, 7, -1, 11, 11, 11, -1, 15, 15, 15, -1,
        3, 3, 3, -1, 7, 7, 7, -1, 11, 11, 11, -1, 15, 15, 15, -1,
    );
    for _ in 0..rows {
        let mut i = 0usize;
        while i + 16 <= len {
            let s0 = _mm256_loadu_si256(src.add(i) as *const __m256i);
            let s1 = _mm256_loadu_si256(src.add(i + 8) as *const __m256i);
            let a0_b = _mm256_and_si256(s0, alpha_mask);
            let a1_b = _mm256_and_si256(s1, alpha_mask);
            let both_op = _mm256_and_si256(_mm256_cmpeq_epi32(a0_b, alpha_mask), _mm256_cmpeq_epi32(a1_b, alpha_mask));
            if _mm256_movemask_epi8(both_op) == -1 {
                _mm256_storeu_si256(dst.add(i) as *mut __m256i, _mm256_and_si256(s0, rgb_mask));
                _mm256_storeu_si256(dst.add(i + 8) as *mut __m256i, _mm256_and_si256(s1, rgb_mask));
            } else {
                for (s8, a_bytes, off) in [(s0, a0_b, i), (s1, a1_b, i + 8)] {
                    if _mm256_movemask_epi8(_mm256_cmpeq_epi32(a_bytes, alpha_mask)) == -1 {
                        _mm256_storeu_si256(dst.add(off) as *mut __m256i, _mm256_and_si256(s8, rgb_mask));
                    } else if _mm256_testz_si256(a_bytes, a_bytes) == 0 {
                        let d8 = _mm256_and_si256(_mm256_loadu_si256(dst.add(off) as *const __m256i), rgb_mask);
                        let s_rgb = _mm256_and_si256(s8, rgb_mask);
                        let a8 = _mm256_shuffle_epi8(s8, shuf_alpha);
                        let d_lo = _mm256_unpacklo_epi8(d8, zero);
                        let d_hi = _mm256_unpackhi_epi8(d8, zero);
                        let s_lo = _mm256_unpacklo_epi8(s_rgb, zero);
                        let s_hi = _mm256_unpackhi_epi8(s_rgb, zero);
                        let a_lo = _mm256_unpacklo_epi8(a8, zero);
                        let a_hi = _mm256_unpackhi_epi8(a8, zero);
                        let base_lo = _mm256_add_epi16(_mm256_sub_epi16(_mm256_slli_epi16(d_lo, 8), d_lo), v128);
                        let base_hi = _mm256_add_epi16(_mm256_sub_epi16(_mm256_slli_epi16(d_hi, 8), d_hi), v128);
                        let p_lo = _mm256_add_epi16(base_lo, _mm256_mullo_epi16(_mm256_sub_epi16(s_lo, d_lo), a_lo));
                        let p_hi = _mm256_add_epi16(base_hi, _mm256_mullo_epi16(_mm256_sub_epi16(s_hi, d_hi), a_hi));
                        let r_lo = _mm256_mulhi_epu16(p_lo, v257);
                        let r_hi = _mm256_mulhi_epu16(p_hi, v257);
                        _mm256_storeu_si256(dst.add(off) as *mut __m256i, _mm256_packus_epi16(r_lo, r_hi));
                    }
                }
            }
            i += 16;
        }
        while i + 8 <= len {
            let s8 = _mm256_loadu_si256(src.add(i) as *const __m256i);
            let a_bytes = _mm256_and_si256(s8, alpha_mask);
            if _mm256_movemask_epi8(_mm256_cmpeq_epi32(a_bytes, alpha_mask)) == -1 {
                _mm256_storeu_si256(dst.add(i) as *mut __m256i, _mm256_and_si256(s8, rgb_mask));
            } else if _mm256_testz_si256(a_bytes, a_bytes) == 0 {
                let d8 = _mm256_and_si256(_mm256_loadu_si256(dst.add(i) as *const __m256i), rgb_mask);
                let s_rgb = _mm256_and_si256(s8, rgb_mask);
                let a8 = _mm256_shuffle_epi8(s8, shuf_alpha);
                let d_lo = _mm256_unpacklo_epi8(d8, zero);
                let d_hi = _mm256_unpackhi_epi8(d8, zero);
                let s_lo = _mm256_unpacklo_epi8(s_rgb, zero);
                let s_hi = _mm256_unpackhi_epi8(s_rgb, zero);
                let a_lo = _mm256_unpacklo_epi8(a8, zero);
                let a_hi = _mm256_unpackhi_epi8(a8, zero);
                let base_lo = _mm256_add_epi16(_mm256_sub_epi16(_mm256_slli_epi16(d_lo, 8), d_lo), v128);
                let base_hi = _mm256_add_epi16(_mm256_sub_epi16(_mm256_slli_epi16(d_hi, 8), d_hi), v128);
                let p_lo = _mm256_add_epi16(base_lo, _mm256_mullo_epi16(_mm256_sub_epi16(s_lo, d_lo), a_lo));
                let p_hi = _mm256_add_epi16(base_hi, _mm256_mullo_epi16(_mm256_sub_epi16(s_hi, d_hi), a_hi));
                let r_lo = _mm256_mulhi_epu16(p_lo, v257);
                let r_hi = _mm256_mulhi_epu16(p_hi, v257);
                _mm256_storeu_si256(dst.add(i) as *mut __m256i, _mm256_packus_epi16(r_lo, r_hi));
            }
            i += 8;
        }
        while i < len {
            let s = *src.add(i);
            let a = s >> 24;
            if a >= 255 {
                *dst.add(i) = s & 0x00FF_FFFF;
            } else if a > 0 {
                *dst.add(i) = blend(*dst.add(i), s & 0x00FF_FFFF, a);
            }
            i += 1;
        }
        dst = dst.add(dst_stride);
        src = src.add(src_stride);
    }
}

/// Blends an ARGB (`0xAARRGGBB`) source row over `dst` (`0x00RRGGBB`) using
/// per-pixel alpha, with AVX2 fast paths for all-opaque, all-transparent, and
/// mixed-alpha 8-pixel chunks. Bit-for-bit identical to scalar `blend`.
#[inline(always)]
fn blend_argb_row_fast(dst: &mut [u32], src: &[u32]) {
    #[cfg(target_arch = "x86_64")]
    if dst.len() >= 8 && has_avx2() {
        unsafe { blend_argb_row_avx2(dst.as_mut_ptr(), src.as_ptr(), dst.len()) };
        return;
    }
    #[cfg(target_arch = "aarch64")]
    if dst.len() >= 16 {
        unsafe { blend_argb_row_neon(dst.as_mut_ptr(), src.as_ptr(), dst.len()) };
        return;
    }
    for (d, &s) in dst.iter_mut().zip(src) {
        let a = s >> 24;
        if a >= 255 {
            *d = s & 0x00FF_FFFF;
        } else if a > 0 {
            *d = blend(*d, s & 0x00FF_FFFF, a);
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn blend_argb_row_avx2(dst: *mut u32, src: *const u32, len: usize) {
    use std::arch::x86_64::*;
    let zero = _mm256_setzero_si256();
    let v128 = _mm256_set1_epi16(128);
    let rgb_mask = _mm256_set1_epi32(0x00FF_FFFF);
    let alpha_mask = _mm256_set1_epi32(0xFF00_0000u32 as i32);
    // Broadcast byte 3 (alpha) of each pixel into its B, G, R bytes; 0 in top byte.
    let shuf_alpha = _mm256_setr_epi8(
        3, 3, 3, -1, 7, 7, 7, -1, 11, 11, 11, -1, 15, 15, 15, -1,
        3, 3, 3, -1, 7, 7, 7, -1, 11, 11, 11, -1, 15, 15, 15, -1,
    );
    let mut i = 0usize;
    while i + 8 <= len {
        let s8 = _mm256_loadu_si256(src.add(i) as *const __m256i);
        let a_bytes = _mm256_and_si256(s8, alpha_mask);
        if _mm256_movemask_epi8(_mm256_cmpeq_epi32(a_bytes, alpha_mask)) == -1 {
            // All 8 pixels are fully opaque (`a == 255`).
            _mm256_storeu_si256(dst.add(i) as *mut __m256i, _mm256_and_si256(s8, rgb_mask));
        } else if _mm256_testz_si256(a_bytes, a_bytes) == 0 {
            // Mixed alpha: 8-pixel exact AVX2 per-pixel alpha blend.
            let d8 = _mm256_and_si256(_mm256_loadu_si256(dst.add(i) as *const __m256i), rgb_mask);
            let s_rgb = _mm256_and_si256(s8, rgb_mask);
            let a8 = _mm256_shuffle_epi8(s8, shuf_alpha);
            let d_lo = _mm256_unpacklo_epi8(d8, zero);
            let d_hi = _mm256_unpackhi_epi8(d8, zero);
            let s_lo = _mm256_unpacklo_epi8(s_rgb, zero);
            let s_hi = _mm256_unpackhi_epi8(s_rgb, zero);
            let a_lo = _mm256_unpacklo_epi8(a8, zero);
            let a_hi = _mm256_unpackhi_epi8(a8, zero);
            let base_lo = _mm256_add_epi16(_mm256_sub_epi16(_mm256_slli_epi16(d_lo, 8), d_lo), v128);
            let base_hi = _mm256_add_epi16(_mm256_sub_epi16(_mm256_slli_epi16(d_hi, 8), d_hi), v128);
            let p_lo = _mm256_add_epi16(base_lo, _mm256_mullo_epi16(_mm256_sub_epi16(s_lo, d_lo), a_lo));
            let p_hi = _mm256_add_epi16(base_hi, _mm256_mullo_epi16(_mm256_sub_epi16(s_hi, d_hi), a_hi));
            let r_lo = _mm256_srli_epi16(_mm256_add_epi16(p_lo, _mm256_srli_epi16(p_lo, 8)), 8);
            let r_hi = _mm256_srli_epi16(_mm256_add_epi16(p_hi, _mm256_srli_epi16(p_hi, 8)), 8);
            _mm256_storeu_si256(dst.add(i) as *mut __m256i, _mm256_packus_epi16(r_lo, r_hi));
        }
        i += 8;
    }
    while i < len {
        let s = *src.add(i);
        let a = s >> 24;
        if a >= 255 {
            *dst.add(i) = s & 0x00FF_FFFF;
        } else if a > 0 {
            *dst.add(i) = blend(*dst.add(i), s & 0x00FF_FFFF, a);
        }
        i += 1;
    }
}

/// Pre-blends a glyph's coverage (`fast_cov`, already lifted if `fg` is lighter
/// than `bg`) onto a uniform solid background `bg` into contiguous `out`.
fn render_solid_glyph(out: &mut [u32], fast_cov: &[u8], fg: u32, bg: u32, lcd: bool) {
    #[cfg(target_arch = "x86_64")]
    if out.len() >= 8 && has_avx2() {
        unsafe {
            if lcd {
                render_solid_lcd_avx2(out, fast_cov, fg, bg);
            } else {
                render_solid_gray_avx2(out, fast_cov, fg, bg);
            }
        }
        return;
    }
    #[cfg(target_arch = "aarch64")]
    if out.len() >= 16 {
        unsafe {
            if lcd {
                render_solid_lcd_neon(out, fast_cov, fg, bg);
            } else {
                render_solid_gray_neon(out, fast_cov, fg, bg);
            }
        }
        return;
    }
    if lcd {
        let (sr, sg, sb) = ((fg >> 16) & 0xFF, (fg >> 8) & 0xFF, fg & 0xFF);
        let (dr, dg, db) = ((bg >> 16) & 0xFF, (bg >> 8) & 0xFF, bg & 0xFF);
        for (i, p) in out.iter_mut().enumerate() {
            let o = i * 4;
            let (kb, kg, kr) = (fast_cov[o] as u32, fast_cov[o + 1] as u32, fast_cov[o + 2] as u32);
            if (kb | kg | kr) == 0 {
                *p = bg;
            } else if (kb & kg & kr) == 255 {
                *p = fg;
            } else {
                let r = div255(sr * kr + dr * (255 - kr));
                let g = div255(sg * kg + dg * (255 - kg));
                let b = div255(sb * kb + db * (255 - kb));
                *p = (r << 16) | (g << 8) | b;
            }
        }
    } else {
        for (p, &a) in out.iter_mut().zip(fast_cov) {
            *p = blend(bg, fg, a as u32);
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn render_solid_lcd_avx2(out: &mut [u32], fast_cov: &[u8], fg: u32, bg: u32) {
    use std::arch::x86_64::*;
    let zero = _mm256_setzero_si256();
    let v255 = _mm256_set1_epi16(255);
    let v128 = _mm256_set1_epi16(128);
    let v257 = _mm256_set1_epi16(257);
    let vsrc = _mm256_set1_epi32(fg as i32);
    let vsrc16 = _mm256_unpacklo_epi8(vsrc, zero);
    let vbg = _mm256_set1_epi32(bg as i32);
    let vbg16 = _mm256_unpacklo_epi8(vbg, zero);
    let vdiff = _mm256_sub_epi16(vsrc16, vbg16);
    let vbase = _mm256_add_epi16(_mm256_mullo_epi16(vbg16, v255), v128);
    let len = out.len();
    let dst_ptr = out.as_mut_ptr();
    let cov_ptr = fast_cov.as_ptr();
    let mut i = 0usize;
    while i + 8 <= len {
        let a8 = _mm256_loadu_si256(cov_ptr.add(i * 4) as *const __m256i);
        let a_lo = _mm256_unpacklo_epi8(a8, zero);
        let a_hi = _mm256_unpackhi_epi8(a8, zero);
        let p_lo = _mm256_add_epi16(vbase, _mm256_mullo_epi16(vdiff, a_lo));
        let p_hi = _mm256_add_epi16(vbase, _mm256_mullo_epi16(vdiff, a_hi));
        let r_lo = _mm256_mulhi_epu16(p_lo, v257);
        let r_hi = _mm256_mulhi_epu16(p_hi, v257);
        let packed = _mm256_packus_epi16(r_lo, r_hi);
        _mm256_storeu_si256(dst_ptr.add(i) as *mut __m256i, packed);
        i += 8;
    }
    let (sr, sg, sb) = ((fg >> 16) & 0xFF, (fg >> 8) & 0xFF, fg & 0xFF);
    let (dr, dg, db) = ((bg >> 16) & 0xFF, (bg >> 8) & 0xFF, bg & 0xFF);
    while i < len {
        let o = i * 4;
        let (kb, kg, kr) = (*cov_ptr.add(o) as u32, *cov_ptr.add(o + 1) as u32, *cov_ptr.add(o + 2) as u32);
        let r = div255(sr * kr + dr * (255 - kr));
        let g = div255(sg * kg + dg * (255 - kg));
        let b = div255(sb * kb + db * (255 - kb));
        *dst_ptr.add(i) = (r << 16) | (g << 8) | b;
        i += 1;
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn render_solid_gray_avx2(out: &mut [u32], fast_cov: &[u8], fg: u32, bg: u32) {
    use std::arch::x86_64::*;
    let zero = _mm256_setzero_si256();
    let v255 = _mm256_set1_epi16(255);
    let v128 = _mm256_set1_epi16(128);
    let v257 = _mm256_set1_epi16(257);
    let vsrc = _mm256_set1_epi32(fg as i32);
    let vsrc16 = _mm256_unpacklo_epi8(vsrc, zero);
    let vbg = _mm256_set1_epi32(bg as i32);
    let vbg16 = _mm256_unpacklo_epi8(vbg, zero);
    let vdiff = _mm256_sub_epi16(vsrc16, vbg16);
    let vbase = _mm256_add_epi16(_mm256_mullo_epi16(vbg16, v255), v128);
    let shuf_lo = _mm256_setr_epi8(0, 0, 0, -1, 1, 1, 1, -1, 2, 2, 2, -1, 3, 3, 3, -1, 4, 4, 4, -1, 5, 5, 5, -1, 6, 6, 6, -1, 7, 7, 7, -1);
    let len = out.len();
    let dst_ptr = out.as_mut_ptr();
    let cov_ptr = fast_cov.as_ptr();
    let mut i = 0usize;
    while i + 8 <= len {
        let a_rep = _mm256_broadcastq_epi64(_mm_loadl_epi64(cov_ptr.add(i) as *const __m128i));
        let a8 = _mm256_shuffle_epi8(a_rep, shuf_lo);
        let a_lo = _mm256_unpacklo_epi8(a8, zero);
        let a_hi = _mm256_unpackhi_epi8(a8, zero);
        let p_lo = _mm256_add_epi16(vbase, _mm256_mullo_epi16(vdiff, a_lo));
        let p_hi = _mm256_add_epi16(vbase, _mm256_mullo_epi16(vdiff, a_hi));
        let r_lo = _mm256_mulhi_epu16(p_lo, v257);
        let r_hi = _mm256_mulhi_epu16(p_hi, v257);
        let packed = _mm256_packus_epi16(r_lo, r_hi);
        _mm256_storeu_si256(dst_ptr.add(i) as *mut __m256i, packed);
        i += 8;
    }
    while i < len {
        *dst_ptr.add(i) = blend(bg, fg, *cov_ptr.add(i) as u32);
        i += 1;
    }
}

#[cfg(target_arch = "x86_64")]
struct AvxGlyphCtx<'a> {
    width: usize,
    w: usize,
    x: i32,
    y: i32,
    gx0: usize,
    gy0: usize,
    gy1: usize,
    count: usize,
    color: u32,
    bg0: u32,
    is_light0: bool,
    text_l: f32,
    lin: &'a [u16; 256],
    lift: &'a [u8; 256],
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn blend_gray_avx2(pixels: &mut [u32], cov: &[u8], fast_cov: &[u8], c: &AvxGlyphCtx<'_>) {
    use std::arch::x86_64::*;
    let zero = _mm256_setzero_si256();
    let v255 = _mm256_set1_epi16(255);
    let v128 = _mm256_set1_epi16(128);
    let v257 = _mm256_set1_epi16(257);
    let vsrc = _mm256_set1_epi32(c.color as i32);
    let vsrc16 = _mm256_unpacklo_epi8(vsrc, zero);
    let vbg0 = _mm256_set1_epi32(c.bg0 as i32);
    let vbg16 = _mm256_unpacklo_epi8(vbg0, zero);
    let vbg0_128 = _mm_set1_epi32(c.bg0 as i32);
    let vdiff = _mm256_sub_epi16(vsrc16, vbg16);
    let vbase = _mm256_add_epi16(_mm256_mullo_epi16(vbg16, v255), v128);
    let shuf_gray_128 = _mm_setr_epi8(0, 0, 0, -1, 1, 1, 1, -1, 2, 2, 2, -1, 3, 3, 3, -1);
    let shuf_lo = _mm256_setr_epi8(0, 0, 0, -1, 1, 1, 1, -1, 2, 2, 2, -1, 3, 3, 3, -1, 4, 4, 4, -1, 5, 5, 5, -1, 6, 6, 6, -1, 7, 7, 7, -1);
    let mut ground = (c.bg0, c.is_light0);
    let vsrc_ge = _mm256_set1_epi32((c.color & 0x00FF_FFFF) as i32);
    let vsrc_le = _mm256_set1_epi32(((c.color & 0x00FF_FFFF) | 0xFF00_0000) as i32);
    let all_ones = _mm256_set1_epi32(-1);
    let prefer_lifted = c.is_light0;

    let base_dst = pixels.as_mut_ptr();
    let base_fcov = fast_cov.as_ptr();
    let base_rcov = cov.as_ptr();
    let count = c.count;
    let w = c.w;
    let gx0 = c.gx0;
    let width = c.width;
    let x_off = (c.x + gx0 as i32) as usize;
    let has_pad = fast_cov.len() >= c.gy1 * w + 16;

    // Ultra-fast 1-vector (`1..=8` px) and 2-vector (`9..=16` px) masked AVX2 path
    // for grayscale glyphs: blends every row in 1 or 2 straight-line passes with zero tail loops!
    if count <= 16 && x_off + (if count <= 8 { 8 } else { 16 }) <= width && has_pad {
        const LANE_MASKS: [[i32; 8]; 9] = [
            [0, 0, 0, 0, 0, 0, 0, 0],
            [-1, 0, 0, 0, 0, 0, 0, 0],
            [-1, -1, 0, 0, 0, 0, 0, 0],
            [-1, -1, -1, 0, 0, 0, 0, 0],
            [-1, -1, -1, -1, 0, 0, 0, 0],
            [-1, -1, -1, -1, -1, 0, 0, 0],
            [-1, -1, -1, -1, -1, -1, 0, 0],
            [-1, -1, -1, -1, -1, -1, -1, 0],
            [-1, -1, -1, -1, -1, -1, -1, -1],
        ];
        if count <= 8 {
            let lane_mask = _mm256_loadu_si256(LANE_MASKS[count].as_ptr() as *const __m256i);
            let mut dst_ptr = base_dst.add((c.y + c.gy0 as i32) as usize * width + x_off);
            let mut row_off = c.gy0 * w + gx0;
            let mut rem = c.gy1 - c.gy0;
            while rem >= 2 {
                let dst_ptr1 = dst_ptr.add(width);
                let d0 = _mm256_loadu_si256(dst_ptr as *const __m256i);
                let d1 = _mm256_loadu_si256(dst_ptr1 as *const __m256i);
                let u_diff = _mm256_or_si256(_mm256_xor_si256(d0, vbg0), _mm256_xor_si256(d1, vbg0));
                if _mm256_testz_si256(u_diff, lane_mask) != 0 {
                    let c0 = _mm256_shuffle_epi8(_mm256_broadcastq_epi64(_mm_loadl_epi64(base_fcov.add(row_off) as *const __m128i)), shuf_lo);
                    let c1 = _mm256_shuffle_epi8(_mm256_broadcastq_epi64(_mm_loadl_epi64(base_fcov.add(row_off + w) as *const __m128i)), shuf_lo);
                    let r0_lo = _mm256_mulhi_epu16(_mm256_add_epi16(_mm256_mullo_epi16(vdiff, _mm256_unpacklo_epi8(c0, zero)), vbase), v257);
                    let r0_hi = _mm256_mulhi_epu16(_mm256_add_epi16(_mm256_mullo_epi16(vdiff, _mm256_unpackhi_epi8(c0, zero)), vbase), v257);
                    let r1_lo = _mm256_mulhi_epu16(_mm256_add_epi16(_mm256_mullo_epi16(vdiff, _mm256_unpacklo_epi8(c1, zero)), vbase), v257);
                    let r1_hi = _mm256_mulhi_epu16(_mm256_add_epi16(_mm256_mullo_epi16(vdiff, _mm256_unpackhi_epi8(c1, zero)), vbase), v257);
                    _mm256_storeu_si256(dst_ptr as *mut __m256i, _mm256_blendv_epi8(d0, _mm256_packus_epi16(r0_lo, r0_hi), lane_mask));
                    _mm256_storeu_si256(dst_ptr1 as *mut __m256i, _mm256_blendv_epi8(d1, _mm256_packus_epi16(r1_lo, r1_hi), lane_mask));
                } else {
                    for (dp, ro) in [(dst_ptr, row_off), (dst_ptr1, row_off + w)] {
                        let d8 = _mm256_loadu_si256(dp as *const __m256i);
                        if _mm256_testz_si256(_mm256_xor_si256(d8, vbg0), lane_mask) != 0 {
                            let raw8 = std::ptr::read_unaligned(base_fcov.add(ro) as *const i64);
                            let c8 = _mm256_shuffle_epi8(_mm256_set1_epi64x(raw8), shuf_lo);
                            let r_lo = _mm256_mulhi_epu16(_mm256_add_epi16(_mm256_mullo_epi16(vdiff, _mm256_unpacklo_epi8(c8, zero)), vbase), v257);
                            let r_hi = _mm256_mulhi_epu16(_mm256_add_epi16(_mm256_mullo_epi16(vdiff, _mm256_unpackhi_epi8(c8, zero)), vbase), v257);
                            _mm256_storeu_si256(dp as *mut __m256i, _mm256_blendv_epi8(d8, _mm256_packus_epi16(r_lo, r_hi), lane_mask));
                        } else {
                            let rcov_ptr = base_rcov.add(ro);
                            for k in 0..count {
                                let a = *rcov_ptr.add(k);
                                if a == 0 { continue; }
                                let p = dp.add(k);
                                if a == 255 { *p = c.color; continue; }
                                let d = *p;
                                if ground.0 != d { ground = (d, c.text_l > luminance_fast(c.lin, d)); }
                                let val = if ground.1 { c.lift[a as usize] as u32 } else { a as u32 };
                                *p = blend(d, c.color, val);
                            }
                        }
                    }
                }
                dst_ptr = dst_ptr.add(width * 2);
                row_off += w * 2;
                rem -= 2;
            }
            if rem == 1 {
                let d8 = _mm256_loadu_si256(dst_ptr as *const __m256i);
                if _mm256_testz_si256(_mm256_xor_si256(d8, vbg0), lane_mask) != 0 {
                    let raw8 = std::ptr::read_unaligned(base_fcov.add(row_off) as *const i64);
                    let c8 = _mm256_shuffle_epi8(_mm256_set1_epi64x(raw8), shuf_lo);
                    let r_lo = _mm256_mulhi_epu16(_mm256_add_epi16(_mm256_mullo_epi16(vdiff, _mm256_unpacklo_epi8(c8, zero)), vbase), v257);
                    let r_hi = _mm256_mulhi_epu16(_mm256_add_epi16(_mm256_mullo_epi16(vdiff, _mm256_unpackhi_epi8(c8, zero)), vbase), v257);
                    _mm256_storeu_si256(dst_ptr as *mut __m256i, _mm256_blendv_epi8(d8, _mm256_packus_epi16(r_lo, r_hi), lane_mask));
                } else {
                    let rcov_ptr = base_rcov.add(row_off);
                    for k in 0..count {
                        let a = *rcov_ptr.add(k);
                        if a == 0 { continue; }
                        let p = dst_ptr.add(k);
                        if a == 255 { *p = c.color; continue; }
                        let d = *p;
                        if ground.0 != d { ground = (d, c.text_l > luminance_fast(c.lin, d)); }
                        let val = if ground.1 { c.lift[a as usize] as u32 } else { a as u32 };
                        *p = blend(d, c.color, val);
                    }
                }
            }
            return;
        }
        // `9..=16` px wide grayscale glyph / 16px icon: 1 full + 1 masked 8-px vector.
        let lane_mask = _mm256_loadu_si256(LANE_MASKS[count - 8].as_ptr() as *const __m256i);
        let inv_mask = _mm256_xor_si256(lane_mask, all_ones);
        let mut dst_ptr = base_dst.add((c.y + c.gy0 as i32) as usize * width + x_off);
        let mut row_off = c.gy0 * w + gx0;
        for _ in c.gy0..c.gy1 {
            let d0 = _mm256_loadu_si256(dst_ptr as *const __m256i);
            let d1 = _mm256_loadu_si256(dst_ptr.add(8) as *const __m256i);
            let u_diff = _mm256_or_si256(_mm256_xor_si256(d0, vbg0), _mm256_and_si256(_mm256_xor_si256(d1, vbg0), lane_mask));
            if _mm256_testz_si256(u_diff, u_diff) != 0 {
                let c0 = _mm256_shuffle_epi8(_mm256_broadcastq_epi64(_mm_loadl_epi64(base_fcov.add(row_off) as *const __m128i)), shuf_lo);
                let c1 = _mm256_shuffle_epi8(_mm256_broadcastq_epi64(_mm_loadl_epi64(base_fcov.add(row_off + 8) as *const __m128i)), shuf_lo);
                let r0_lo = _mm256_mulhi_epu16(_mm256_add_epi16(_mm256_mullo_epi16(vdiff, _mm256_unpacklo_epi8(c0, zero)), vbase), v257);
                let r0_hi = _mm256_mulhi_epu16(_mm256_add_epi16(_mm256_mullo_epi16(vdiff, _mm256_unpackhi_epi8(c0, zero)), vbase), v257);
                let r1_lo = _mm256_mulhi_epu16(_mm256_add_epi16(_mm256_mullo_epi16(vdiff, _mm256_unpacklo_epi8(c1, zero)), vbase), v257);
                let r1_hi = _mm256_mulhi_epu16(_mm256_add_epi16(_mm256_mullo_epi16(vdiff, _mm256_unpackhi_epi8(c1, zero)), vbase), v257);
                _mm256_storeu_si256(dst_ptr as *mut __m256i, _mm256_packus_epi16(r0_lo, r0_hi));
                _mm256_storeu_si256(dst_ptr.add(8) as *mut __m256i, _mm256_blendv_epi8(d1, _mm256_packus_epi16(r1_lo, r1_hi), lane_mask));
            } else if {
                if prefer_lifted {
                    let ok0 = _mm256_cmpeq_epi8(_mm256_max_epu8(d0, vsrc_le), vsrc_le);
                    let ok1 = _mm256_cmpeq_epi8(_mm256_max_epu8(_mm256_and_si256(d1, lane_mask), vsrc_le), vsrc_le);
                    _mm256_movemask_epi8(_mm256_and_si256(ok0, ok1)) == -1
                } else {
                    let ok0 = _mm256_cmpeq_epi8(_mm256_min_epu8(d0, vsrc_ge), vsrc_ge);
                    let ok1 = _mm256_cmpeq_epi8(_mm256_min_epu8(_mm256_or_si256(d1, inv_mask), vsrc_ge), vsrc_ge);
                    _mm256_movemask_epi8(_mm256_and_si256(ok0, ok1)) == -1
                }
            } {
                // Non-uniform background with monotone luminance vs fg (exact AVX2 blend).
                let c0 = _mm256_shuffle_epi8(_mm256_broadcastq_epi64(_mm_loadl_epi64(base_fcov.add(row_off) as *const __m128i)), shuf_lo);
                let d0_lo = _mm256_unpacklo_epi8(d0, zero);
                let d0_hi = _mm256_unpackhi_epi8(d0, zero);
                let b0_lo = _mm256_add_epi16(_mm256_sub_epi16(_mm256_slli_epi16(d0_lo, 8), d0_lo), v128);
                let b0_hi = _mm256_add_epi16(_mm256_sub_epi16(_mm256_slli_epi16(d0_hi, 8), d0_hi), v128);
                let r0_lo = _mm256_mulhi_epu16(_mm256_add_epi16(b0_lo, _mm256_mullo_epi16(_mm256_sub_epi16(vsrc16, d0_lo), _mm256_unpacklo_epi8(c0, zero))), v257);
                let r0_hi = _mm256_mulhi_epu16(_mm256_add_epi16(b0_hi, _mm256_mullo_epi16(_mm256_sub_epi16(vsrc16, d0_hi), _mm256_unpackhi_epi8(c0, zero))), v257);
                _mm256_storeu_si256(dst_ptr as *mut __m256i, _mm256_packus_epi16(r0_lo, r0_hi));

                let c1 = _mm256_shuffle_epi8(_mm256_broadcastq_epi64(_mm_loadl_epi64(base_fcov.add(row_off + 8) as *const __m128i)), shuf_lo);
                let d1_lo = _mm256_unpacklo_epi8(d1, zero);
                let d1_hi = _mm256_unpackhi_epi8(d1, zero);
                let b1_lo = _mm256_add_epi16(_mm256_sub_epi16(_mm256_slli_epi16(d1_lo, 8), d1_lo), v128);
                let b1_hi = _mm256_add_epi16(_mm256_sub_epi16(_mm256_slli_epi16(d1_hi, 8), d1_hi), v128);
                let r1_lo = _mm256_mulhi_epu16(_mm256_add_epi16(b1_lo, _mm256_mullo_epi16(_mm256_sub_epi16(vsrc16, d1_lo), _mm256_unpacklo_epi8(c1, zero))), v257);
                let r1_hi = _mm256_mulhi_epu16(_mm256_add_epi16(b1_hi, _mm256_mullo_epi16(_mm256_sub_epi16(vsrc16, d1_hi), _mm256_unpackhi_epi8(c1, zero))), v257);
                _mm256_storeu_si256(dst_ptr.add(8) as *mut __m256i, _mm256_blendv_epi8(d1, _mm256_packus_epi16(r1_lo, r1_hi), lane_mask));
            } else {
                let rcov_ptr = base_rcov.add(row_off);
                for k in 0..count {
                    let a = *rcov_ptr.add(k);
                    if a == 0 { continue; }
                    let p = dst_ptr.add(k);
                    if a == 255 { *p = c.color; continue; }
                    let d = *p;
                    if ground.0 != d { ground = (d, c.text_l > luminance_fast(c.lin, d)); }
                    let val = if ground.1 { c.lift[a as usize] as u32 } else { a as u32 };
                    *p = blend(d, c.color, val);
                }
            }
            dst_ptr = dst_ptr.add(width);
            row_off += w;
        }
        return;
    }

    for gy in c.gy0..c.gy1 {
        let dst_ptr = base_dst.add((c.y + gy as i32) as usize * width + x_off);
        let row_off = gy * w + gx0;
        let fcov_ptr = base_fcov.add(row_off);
        let rcov_ptr = base_rcov.add(row_off);
        let mut i = 0usize;

        while i + 8 <= count {
            let d8 = _mm256_loadu_si256(dst_ptr.add(i) as *const __m256i);
            let same = _mm256_movemask_epi8(_mm256_cmpeq_epi32(d8, vbg0)) == -1;
            if same {
                let c8 = _mm256_shuffle_epi8(_mm256_broadcastq_epi64(_mm_loadl_epi64(fcov_ptr.add(i) as *const __m128i)), shuf_lo);
                let a_lo = _mm256_unpacklo_epi8(c8, zero);
                let a_hi = _mm256_unpackhi_epi8(c8, zero);
                let p_lo = _mm256_add_epi16(_mm256_mullo_epi16(vdiff, a_lo), vbase);
                let p_hi = _mm256_add_epi16(_mm256_mullo_epi16(vdiff, a_hi), vbase);
                let r_lo = _mm256_mulhi_epu16(p_lo, v257);
                let r_hi = _mm256_mulhi_epu16(p_hi, v257);
                let out = _mm256_packus_epi16(r_lo, r_hi);
                _mm256_storeu_si256(dst_ptr.add(i) as *mut __m256i, out);
                i += 8;
                continue;
            }
            let mono_ok = if prefer_lifted {
                _mm256_movemask_epi8(_mm256_cmpeq_epi8(_mm256_max_epu8(d8, vsrc_le), vsrc_le)) == -1
            } else {
                _mm256_movemask_epi8(_mm256_cmpeq_epi8(_mm256_min_epu8(d8, vsrc_ge), vsrc_ge)) == -1
            };
            if mono_ok {
                let c8 = _mm256_shuffle_epi8(_mm256_broadcastq_epi64(_mm_loadl_epi64(fcov_ptr.add(i) as *const __m128i)), shuf_lo);
                let d_lo = _mm256_unpacklo_epi8(d8, zero);
                let d_hi = _mm256_unpackhi_epi8(d8, zero);
                let b_lo = _mm256_add_epi16(_mm256_sub_epi16(_mm256_slli_epi16(d_lo, 8), d_lo), v128);
                let b_hi = _mm256_add_epi16(_mm256_sub_epi16(_mm256_slli_epi16(d_hi, 8), d_hi), v128);
                let r_lo = _mm256_mulhi_epu16(_mm256_add_epi16(b_lo, _mm256_mullo_epi16(_mm256_sub_epi16(vsrc16, d_lo), _mm256_unpacklo_epi8(c8, zero))), v257);
                let r_hi = _mm256_mulhi_epu16(_mm256_add_epi16(b_hi, _mm256_mullo_epi16(_mm256_sub_epi16(vsrc16, d_hi), _mm256_unpackhi_epi8(c8, zero))), v257);
                _mm256_storeu_si256(dst_ptr.add(i) as *mut __m256i, _mm256_packus_epi16(r_lo, r_hi));
                i += 8;
                continue;
            }
            for k in 0..8 {
                let a = *rcov_ptr.add(i + k);
                if a == 0 {
                    continue;
                }
                let p = dst_ptr.add(i + k);
                if a == 255 {
                    *p = c.color;
                    continue;
                }
                let d = *p;
                if ground.0 != d {
                    ground = (d, c.text_l > luminance_fast(c.lin, d));
                }
                let val = if ground.1 { c.lift[a as usize] as u32 } else { a as u32 };
                *p = blend(d, c.color, val);
            }
            i += 8;
        }

        if i + 4 <= count {
            let d4 = _mm_loadu_si128(dst_ptr.add(i) as *const __m128i);
            let same = _mm_movemask_epi8(_mm_cmpeq_epi32(d4, vbg0_128)) == 0xFFFF;
            if same {
                let raw4 = std::ptr::read_unaligned(fcov_ptr.add(i) as *const u32);
                if raw4 != 0 {
                    let c4 = _mm_shuffle_epi8(_mm_cvtsi32_si128(raw4 as i32), shuf_gray_128);
                    let a16 = _mm256_cvtepu8_epi16(c4);
                    let p = _mm256_add_epi16(_mm256_mullo_epi16(vdiff, a16), vbase);
                    let r = _mm256_mulhi_epu16(p, v257);
                    let lo = _mm256_castsi256_si128(r);
                    let hi = _mm256_extracti128_si256(r, 1);
                    _mm_storeu_si128(dst_ptr.add(i) as *mut __m128i, _mm_packus_epi16(lo, hi));
                }
                i += 4;
            }
        }

        while i < count {
            let a = *rcov_ptr.add(i);
            if a != 0 {
                let p = dst_ptr.add(i);
                if a == 255 {
                    *p = c.color;
                } else {
                    let d = *p;
                    if ground.0 != d {
                        ground = (d, c.text_l > luminance_fast(c.lin, d));
                    }
                    let val = if ground.1 { c.lift[a as usize] as u32 } else { a as u32 };
                    *p = blend(d, c.color, val);
                }
            }
            i += 1;
        }
    }
}

/// Compile-time sRGB to linear light LUT (0..=4095): zero startup `powf` work
/// and zero runtime `OnceLock` check in hot rendering paths.
const LIN_TABLE: [u16; 256] = [
       0,    1,    2,    4,    5,    6,    7,    9,   10,   11,   12,   14,   15,   16,   18,   20,
      21,   23,   25,   27,   29,   31,   33,   35,   37,   40,   42,   45,   48,   50,   53,   56,
      59,   62,   66,   69,   72,   76,   79,   83,   87,   91,   95,   99,  103,  107,  112,  116,
     121,  126,  131,  136,  141,  146,  151,  156,  162,  168,  173,  179,  185,  191,  197,  204,
     210,  216,  223,  230,  237,  244,  251,  258,  265,  273,  280,  288,  296,  304,  312,  320,
     329,  337,  346,  354,  363,  372,  381,  390,  400,  409,  419,  428,  438,  448,  458,  469,
     479,  490,  500,  511,  522,  533,  544,  555,  567,  578,  590,  602,  614,  626,  639,  651,
     664,  676,  689,  702,  715,  728,  742,  755,  769,  783,  797,  811,  825,  840,  854,  869,
     884,  899,  914,  929,  945,  960,  976,  992, 1008, 1024, 1041, 1057, 1074, 1091, 1108, 1125,
    1142, 1159, 1177, 1195, 1213, 1231, 1249, 1267, 1286, 1304, 1323, 1342, 1361, 1381, 1400, 1420,
    1440, 1459, 1480, 1500, 1520, 1541, 1562, 1582, 1603, 1625, 1646, 1668, 1689, 1711, 1733, 1755,
    1778, 1800, 1823, 1846, 1869, 1892, 1916, 1939, 1963, 1987, 2011, 2035, 2059, 2084, 2109, 2133,
    2159, 2184, 2209, 2235, 2260, 2286, 2312, 2339, 2365, 2392, 2419, 2446, 2473, 2500, 2527, 2555,
    2583, 2611, 2639, 2668, 2696, 2725, 2754, 2783, 2812, 2841, 2871, 2901, 2931, 2961, 2991, 3022,
    3052, 3083, 3114, 3146, 3177, 3209, 3240, 3272, 3304, 3337, 3369, 3402, 3435, 3468, 3501, 3535,
    3568, 3602, 3636, 3670, 3705, 3739, 3774, 3809, 3844, 3879, 3915, 3950, 3986, 4022, 4059, 4095,
];

#[inline(always)]
fn tables() -> (&'static [u16; 256], ()) {
    (&LIN_TABLE, ())
}


/// How light a color is to the eye, 0 to 1, as WCAG reckons it.
fn luminance(c: u32) -> f32 {
    let (lin, _) = tables();
    let l = |shift: u32| lin[(c >> shift & 0xff) as usize] as f32 / 4095.0;
    0.2126 * l(16) + 0.7152 * l(8) + 0.0722 * l(0)
}

/// The contrast between two colors, 1 to 21.
pub fn contrast(a: u32, b: u32) -> f32 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// `fg`, made darker or lighter, away from `bg`, until it has at least
/// `min` contrast with it, as VS Code's terminal does (its 4.5): bright
/// yellow on white is still read.
#[inline]
pub fn readable(fg: u32, bg: u32, min: f32) -> u32 {
    if min <= 1.0 {
        return fg;
    }
    let fg_bg = ((fg as u64) << 32) | (bg as u64);
    let min_bits = min.to_bits();
    let key = fg_bg ^ (min_bits as u64).rotate_left(17);
    let slot = (((key.wrapping_mul(0x9E37_79B9_7F4A_7C15)) >> 56) as usize) & 255;
    thread_local! {
        static CACHE: std::cell::UnsafeCell<[(u64, u32, u32); 256]> = const { std::cell::UnsafeCell::new([(u64::MAX, 0, 0); 256]) };
    }
    CACHE.with(|c| {
        // SAFETY: thread-local, non-reentrant single-slot read/write.
        let table = unsafe { &mut *c.get() };
        let e = table[slot];
        if e.0 == fg_bg && e.1 == min_bits {
            return e.2;
        }
        let lin = &LIN_TABLE;
        const OFFSET: f32 = 0.05 * 4095.0;
        let lf = luminance_fast(lin, fg);
        let lb = luminance_fast(lin, bg);
        let res = if (lf.max(lb) + OFFSET) / (lf.min(lb) + OFFSET) >= min {
            fg
        } else {
            let toward = if lb > 0.5 * 4095.0 { 0x000000 } else { 0xFFFFFF };
            let mut lo = 1u32;
            let mut hi = 16u32;
            let mut out = toward;
            while lo < hi {
                let mid = (lo + hi) >> 1;
                let col = blend(fg, toward, mid * 16);
                let lc = luminance_fast(lin, col);
                if (lc.max(lb) + OFFSET) / (lc.min(lb) + OFFSET) >= min {
                    out = col;
                    hi = mid;
                } else {
                    lo = mid + 1;
                }
            }
            out
        };
        table[slot] = (fg_bg, min_bits, res);
        res
    })
}

/// Pre-apply the text lift LUT to a coverage buffer once at rasterization time.
#[allow(dead_code)]
pub fn apply_text_lift(cov: &[u8]) -> Vec<u8> {
    let lift = text_lift();
    cov.iter().map(|&v| lift[v as usize]).collect()
}

/// Build a single contiguous `[cov + 32B pad, lifted + 32B pad]` allocation for a
/// glyph, cutting 4 allocations/reallocations per rasterized glyph down to 1.
pub fn make_cov_pair(cov: &[u8]) -> Box<[u8]> {
    if cov.is_empty() {
        return Box::new([]);
    }
    let lift = text_lift();
    let len = cov.len();
    let half = len + 32;
    let total = half * 2;
    let mut out = Vec::with_capacity(total);
    // SAFETY: we initialize every byte in `0..total` before `set_len(total)`.
    unsafe {
        let ptr = out.as_mut_ptr();
        std::ptr::copy_nonoverlapping(cov.as_ptr(), ptr, len);
        std::ptr::write_bytes(ptr.add(len), 0, 32);
        let lptr = ptr.add(half);
        for i in 0..len {
            *lptr.add(i) = *lift.get_unchecked(*cov.get_unchecked(i) as usize);
        }
        std::ptr::write_bytes(lptr.add(len), 0, 32);
        out.set_len(total);
    }
    out.into_boxed_slice()
}

/// Coverage for light text: partly covered pixels taken further on, as
/// a gamma of TEXT_LIFT would.
fn text_lift() -> &'static [u8; 256] {
    static T: std::sync::OnceLock<[u8; 256]> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        let g = std::env::var("JOT_TEXT_LIFT").ok().and_then(|v| v.parse::<f64>().ok()).unwrap_or(TEXT_LIFT);
        std::array::from_fn(|i| ((i as f64 / 255.0).powf(1.0 / g) * 255.0).round() as u8)
    })
}

const TEXT_LIFT: f64 = 1.3;

/// Icons jot carries: Solar's, in its line style at a heavier line, as jog
/// draws them, made into a font by `tools/solar_font.py`. Each is the
/// letter that font has it at.
pub mod icons {
    pub const FOCUS: char = '\u{e219}';
    pub const UNFOCUS: char = '\u{e21f}';
    pub const RESTART: char = '\u{e14a}';
    pub const PLAY: char = '\u{e13f}';
    pub const CLOSE: char = '\u{e1b1}';
    pub const MINUS: char = '\u{e2a4}';
    pub const CHEVRON_DOWN: char = '\u{e2a5}';
    pub const SIDEBAR: char = '\u{e300}';
    pub const PLUS: char = '\u{e301}';
    pub const MONITOR: char = '\u{e302}';
    #[allow(dead_code)]
    pub const CHEVRON_RIGHT: char = '\u{e304}';
    pub const SETTINGS: char = '\u{e305}';
    #[allow(dead_code)]
    pub const LAYERS: char = '\u{e306}';
    pub const CHEVRON_UP: char = '\u{e308}';
    /// The window's maximize and restore, in jot's own title bar.
    pub const WIN_MAX: char = '\u{e309}';
    pub const WIN_RESTORE: char = '\u{e30a}';
    /// A toast's mark: done, something to know, something wrong.
    pub const CHECK: char = '\u{e30b}';
    pub const INFO: char = '\u{e30c}';
    pub const DANGER: char = '\u{e30d}';
    /// Rename: on a pane's caption, beside its name.
    pub const PENCIL: char = '\u{e30e}';
    pub const MORE: char = '\u{e35d}';
    pub const SPLIT_RIGHT: char = '\u{e35e}';
    pub const SPLIT_DOWN: char = '\u{e35f}';
    pub const STOP: char = '\u{e360}';
    /// jot's panels, in the title bar (app::panel).
    pub const NOTES: char = '\u{e361}';
    pub const CLIPBOARD: char = '\u{e362}';
    pub const TODO: char = '\u{e363}';
    /// The quake window, as a workspace: Solar's panel-top-open, a window that
    /// comes down from the top.
    pub const QUAKE: char = '\u{e364}';
    /// Open in the jot window, from the quake window's bar: Solar's
    /// square-arrow-right-up.
    pub const WINDOW_OPEN: char = '\u{e365}';
    /// On a phone (app::phone): back to the list, and the key row's left.
    pub const CHEVRON_LEFT: char = '\u{e366}';
    /// On a phone: the keyboard, shown or put away.
    pub const KEYBOARD: char = '\u{e367}';
    pub const TEXT_SIZE: char = '\u{e368}';
    /// A path's card (app::card): what the path is, by its name.
    pub const FILE: char = '\u{e340}';
    pub const FOLDER: char = '\u{e341}';
    /// The title bar's Activity (what needs you) and Go to anything.
    pub const BELL: char = '\u{e345}';
    pub const SEARCH: char = '\u{e346}';
    /// A link's buttons at its end (app::card): copy it, open it, peek.
    pub const COPY: char = '\u{e347}';
    pub const OPEN: char = '\u{e348}';
    pub const EYE: char = '\u{e349}';
    /// A pane scrolled back: back to the bottom.
    pub const ARROW_DOWN: char = '\u{e34a}';
    pub const PIN: char = '\u{e34b}';
    pub const TRASH: char = '\u{e34d}';
    /// A shell at its prompt, in a pane's header.
    pub const TERMINAL: char = '\u{e34e}';
    /// The marks of programs a terminal runs, from Simple Icons (CC0):
    /// claude, cargo, git, nvim, vim, pytest, python, node, docker, go,
    /// codex, gemini, agy. See `program_mark`.
    pub const PROG_CLAUDE: char = '\u{e350}';
    pub const PROG_RUST: char = '\u{e351}';
    pub const PROG_GIT: char = '\u{e352}';
    pub const PROG_NVIM: char = '\u{e353}';
    pub const PROG_VIM: char = '\u{e354}';
    pub const PROG_PYTEST: char = '\u{e355}';
    pub const PROG_PYTHON: char = '\u{e356}';
    pub const PROG_NODE: char = '\u{e357}';
    pub const PROG_DOCKER: char = '\u{e358}';
    pub const PROG_GO: char = '\u{e359}';
    pub const PROG_OPENAI: char = '\u{e35a}';
    pub const PROG_GEMINI: char = '\u{e35b}';
    pub const PROG_AGY: char = '\u{e35c}';

    /// The mark of the program a command line runs (its first word, its
    /// path and an env's assignments left off), when jot carries one.
    pub fn program_mark(command: &str) -> Option<char> {
        let word = command.split_whitespace().find(|w| !w.contains('=') && *w != "env" && *w != "sudo" && *w != "exec")?;
        let name = word.rsplit('/').next().unwrap_or(word);
        Some(match name {
            "claude" | "opus" | "sonnet" | "haiku" => PROG_CLAUDE,
            "cargo" | "rustc" | "rustup" | "bacon" => PROG_RUST,
            "git" | "lazygit" | "tig" | "gitui" => PROG_GIT,
            "nvim" => PROG_NVIM,
            "vim" | "vi" | "gvim" => PROG_VIM,
            "pytest" | "py.test" => PROG_PYTEST,
            "python" | "python3" | "ipython" | "uv" | "pip" | "pip3" => PROG_PYTHON,
            "node" | "npm" | "npx" | "pnpm" | "yarn" | "bun" | "deno" => PROG_NODE,
            "docker" | "docker-compose" | "podman" => PROG_DOCKER,
            "go" | "gopls" => PROG_GO,
            "codex" => PROG_OPENAI,
            "gemini" => PROG_GEMINI,
            "agy" | "antigravity" => PROG_AGY,
            _ => return None,
        })
    }

    /// Projects' marks, one picked by the project's name (see app::projects).
    pub const PROJECT: [char; 16] = ['\u{e310}', '\u{e311}', '\u{e312}', '\u{e313}', '\u{e314}', '\u{e315}', '\u{e316}', '\u{e317}', '\u{e318}', '\u{e319}', '\u{e31a}', '\u{e31b}', '\u{e31c}', '\u{e31d}', '\u{e31e}', '\u{e31f}'];
    /// Workspaces' marks on the foot bar, one picked by the workspace's
    /// name: Solar's bold, plain shapes that hold at 13 pixels.
    pub const WORKSPACE: [char; 16] = ['\u{e320}', '\u{e321}', '\u{e322}', '\u{e323}', '\u{e324}', '\u{e325}', '\u{e326}', '\u{e327}', '\u{e328}', '\u{e329}', '\u{e32a}', '\u{e32b}', '\u{e32c}', '\u{e32d}', '\u{e32e}', '\u{e32f}'];
}

/// Cached pre-lifted & 32-byte zero-padded icon mask so `Canvas::icon` and
/// `Canvas::icon_gradient` hit `blend_gray_avx2` instead of falling back to scalar.
struct IconMask {
    cov_pair: Box<[u8]>,
    width: usize,
    height: usize,
    y_off: i32,
}

impl IconMask {
    #[inline(always)]
    fn cov(&self) -> &[u8] {
        let half = self.cov_pair.len() >> 1;
        unsafe { self.cov_pair.get_unchecked(..half) }
    }

    #[inline(always)]
    fn lifted(&self) -> &[u8] {
        let half = self.cov_pair.len() >> 1;
        unsafe { self.cov_pair.get_unchecked(half..) }
    }
}

/// An icon's mask at `size` pixels square: its letter drawn to fill the
/// square, as Solar's 24 fill theirs, kept once made.
fn icon_mask(icon: char, size: usize) -> std::rc::Rc<IconMask> {
    thread_local! {
        static FONT: Option<fontdue::Font> = fontdue::Font::from_bytes(&include_bytes!("../assets/solar.ttf")[..], fontdue::FontSettings::default()).ok();
        static FAST: std::cell::RefCell<[(u64, Option<std::rc::Rc<IconMask>>); 64]> = std::cell::RefCell::new([const { (0, None) }; 64]);
        static MADE: std::cell::RefCell<std::collections::HashMap<(char, usize), std::rc::Rc<IconMask>>> = Default::default();
    }
    let key = ((icon as u64) << 16) | ((size as u64) & 0xFFFF);
    let slot = ((key.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 58) as usize) & 63;
    if let Some(m) = FAST.with(|f| {
        let f = f.borrow();
        if f[slot].0 == key { f[slot].1.clone() } else { None }
    }) {
        return m;
    }
    if let Some(m) = MADE.with(|m| m.borrow().get(&(icon, size)).cloned()) {
        FAST.with(|f| f.borrow_mut()[slot] = (key, Some(m.clone())));
        return m;
    }
    let mut out = vec![0u8; size * size];
    FONT.with(|font| {
        let Some(font) = font else { return };
        // The em is the square, its baseline at the bottom.
        let (m, bits) = font.rasterize(icon, size as f32);
        let top = size as i32 - m.height as i32 - m.ymin;
        for gy in 0..m.height {
            for gx in 0..m.width {
                let (x, y) = (m.xmin + gx as i32, top + gy as i32);
                if x >= 0 && y >= 0 && (x as usize) < size && (y as usize) < size {
                    out[y as usize * size + x as usize] = bits[gy * m.width + gx];
                }
            }
        }
    });
    let mut y0 = 0usize;
    while y0 < size && out[y0 * size..(y0 + 1) * size].iter().all(|&b| b == 0) {
        y0 += 1;
    }
    let mut y1 = size;
    while y1 > y0 && out[(y1 - 1) * size..y1 * size].iter().all(|&b| b == 0) {
        y1 -= 1;
    }
    let (h, y_off, cov_pair) = if y0 >= y1 {
        (0, 0, Box::new([]) as Box<[u8]>)
    } else {
        (y1 - y0, y0 as i32, make_cov_pair(&out[y0 * size..y1 * size]))
    };
    let m = std::rc::Rc::new(IconMask { cov_pair, width: size, height: h, y_off });
    MADE.with(|made| made.borrow_mut().insert((icon, size), m.clone()));
    FAST.with(|f| f.borrow_mut()[slot] = (key, Some(m.clone())));
    m
}

impl Canvas {
    /// One of jot's icons, `size` pixels square, its top left at x, y,
    /// in `color`.
    #[allow(clippy::too_many_arguments)]
    pub fn icon(&mut self, icon: char, size: i32, x: i32, y: i32, color: u32, clip: crate::layout::Rect) {
        let size = size.max(1) as usize;
        let mask = icon_mask(icon, size);
        if mask.height == 0 {
            return;
        }
        self.coverage_pair(mask.cov(), mask.lifted(), mask.width, mask.height, x, y + mask.y_off, color, clip, false);
    }

    /// An icon in a gradient, `top` down to `bottom`, with `sheen` a white
    /// light across its top half ("Glass" on the "jot: refresh, with Rex"
    /// canvas): caches pre-blended solid-bg bitmaps in TLS for fast uniform-bg
    /// blits (`blit_u32_rect`), with bit-exact fallback for arbitrary backgrounds.
    #[allow(clippy::too_many_arguments)]
    pub fn icon_gradient(&mut self, icon: char, size: i32, x: i32, y: i32, top: u32, bottom: u32, sheen: bool, clip: crate::layout::Rect) {
        let size = size.max(1);
        let n = size as usize;
        let mask = icon_mask(icon, n);
        if mask.height == 0 || mask.width == 0 {
            return;
        }
        let cov = mask.cov();
        let lifted = mask.lifted();
        let by = y + mask.y_off;
        let cx0 = clip.x.max(0);
        let cy0 = clip.y.max(0);
        let cx1 = (clip.x + clip.w).min(self.width);
        let cy1 = (clip.y + clip.h).min(self.height);
        let gx0 = (cx0 - x).max(0) as usize;
        let gx1 = (cx1 - x).min(mask.width as i32).max(0) as usize;
        let gy0 = (cy0 - by).max(0) as usize;
        let gy1 = (cy1 - by).min(mask.height as i32).max(0) as usize;
        if gx0 >= gx1 || gy0 >= gy1 {
            return;
        }
        #[cfg(target_arch = "x86_64")]
        if has_avx2() {
            let width = self.width as usize;
            unsafe {
                icon_gradient_avx2(
                    &mut self.pixels,
                    width,
                    cov,
                    lifted,
                    mask.width,
                    mask.y_off,
                    size,
                    x,
                    by,
                    gx0,
                    gx1,
                    gy0,
                    gy1,
                    top,
                    bottom,
                    sheen,
                    &LIN_TABLE,
                    text_lift(),
                );
            }
            return;
        }
        for r in gy0..gy1 {
            let row = mask.y_off + r as i32;
            let ry = y + row;
            let t = (row as f32 + 0.5) / size as f32;
            let mut color = blend(top, bottom, (t * 255.0) as u32);
            if sheen {
                let a = if t < 0.48 { 0.38 - 0.30 * t / 0.48 } else if t < 0.52 { 0.08 * (0.52 - t) / 0.04 } else { 0.0 };
                color = blend(color, 0xFFFFFF, (a * 255.0) as u32);
            }
            self.coverage_pair(cov, lifted, mask.width, mask.height, x, by, color, crate::layout::Rect { x: clip.x, y: ry, w: clip.w, h: 1 }, false);
        }
    }

    /// An icon `size` pixels square in the middle of a button.
    pub fn icon_in(&mut self, icon: char, button: crate::layout::Rect, size: i32, color: u32) {
        self.icon(icon, size, button.x + (button.w - size) / 2, button.y + (button.h - size) / 2, color, button);
    }
}


/// Single-entry AVX2 gradient icon renderer: enters AVX2 once per icon instead of
/// once per row (eliminates 48..60x `coverage_pair` + `has_avx2` + `vzeroupper`
/// transitions per 3x icon), blending 8 pixels per step over both uniform and
/// monotone arbitrary backgrounds with bit-exact fallback for mixed luminance.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
#[allow(clippy::too_many_arguments)]
unsafe fn icon_gradient_avx2(
    pixels: &mut [u32],
    width: usize,
    cov: &[u8],
    lifted: &[u8],
    w: usize,
    y_off: i32,
    size: i32,
    x: i32,
    by: i32,
    gx0: usize,
    gx1: usize,
    gy0: usize,
    gy1: usize,
    top: u32,
    bottom: u32,
    sheen: bool,
    lin: &[u16; 256],
    lift: &[u8; 256],
) {
    use std::arch::x86_64::*;
    let zero = _mm256_setzero_si256();
    let v128 = _mm256_set1_epi16(128);
    let v257 = _mm256_set1_epi16(257);
    let shuf_lo = _mm256_setr_epi8(
        0, 0, 0, -1, 1, 1, 1, -1, 2, 2, 2, -1, 3, 3, 3, -1,
        4, 4, 4, -1, 5, 5, 5, -1, 6, 6, 6, -1, 7, 7, 7, -1,
    );
    let count = gx1 - gx0;
    let x_off = (x + gx0 as i32) as usize;
    let base_dst = pixels.as_mut_ptr();
    let base_rcov = cov.as_ptr();
    let base_lcov = lifted.as_ptr();
    let inv_size = 1.0f32 / size as f32;

    for r in gy0..gy1 {
        let row = y_off + r as i32;
        let t = (row as f32 + 0.5) * inv_size;
        let mut color = blend(top, bottom, (t * 255.0) as u32);
        if sheen {
            let a = if t < 0.48 { 0.38 - 0.30 * t / 0.48 } else if t < 0.52 { 0.08 * (0.52 - t) / 0.04 } else { 0.0 };
            color = blend(color, 0xFFFFFF, (a * 255.0) as u32);
        }
        let dst_ptr = base_dst.add((by + r as i32) as usize * width + x_off);
        let row_off = r * w + gx0;
        let rcov_ptr = base_rcov.add(row_off);
        let lcov_ptr = base_lcov.add(row_off);
        let bg0 = *dst_ptr & 0x00FF_FFFF;
        let text_l = luminance_fast(lin, color);
        let is_light0 = text_l > luminance_fast(lin, bg0);
        let fcov_ptr = if is_light0 { lcov_ptr } else { rcov_ptr };
        let vsrc_ge = _mm256_set1_epi32((color & 0x00FF_FFFF) as i32);
        let vsrc_le = _mm256_set1_epi32(((color & 0x00FF_FFFF) | 0xFF00_0000) as i32);
        let vsrc16 = _mm256_unpacklo_epi8(vsrc_ge, zero);
        let vbg0 = _mm256_set1_epi32(bg0 as i32);
        let vbg16 = _mm256_unpacklo_epi8(vbg0, zero);
        let vdiff = _mm256_sub_epi16(vsrc16, vbg16);
        let vbase = _mm256_add_epi16(_mm256_sub_epi16(_mm256_slli_epi16(vbg16, 8), vbg16), v128);
        let mut ground = (bg0, is_light0);

        let mut i = 0usize;
        while i + 8 <= count {
            let raw8 = std::ptr::read_unaligned(rcov_ptr.add(i) as *const u64);
            if raw8 == 0 {
                i += 8;
                continue;
            }
            let d8 = _mm256_loadu_si256(dst_ptr.add(i) as *const __m256i);
            if _mm256_movemask_epi8(_mm256_cmpeq_epi32(d8, vbg0)) == -1 {
                let c8 = _mm256_shuffle_epi8(_mm256_broadcastq_epi64(_mm_loadl_epi64(fcov_ptr.add(i) as *const __m128i)), shuf_lo);
                let r_lo = _mm256_mulhi_epu16(_mm256_add_epi16(_mm256_mullo_epi16(vdiff, _mm256_unpacklo_epi8(c8, zero)), vbase), v257);
                let r_hi = _mm256_mulhi_epu16(_mm256_add_epi16(_mm256_mullo_epi16(vdiff, _mm256_unpackhi_epi8(c8, zero)), vbase), v257);
                _mm256_storeu_si256(dst_ptr.add(i) as *mut __m256i, _mm256_packus_epi16(r_lo, r_hi));
                i += 8;
                continue;
            }
            let cptr = if is_light0 {
                if _mm256_movemask_epi8(_mm256_cmpeq_epi8(_mm256_max_epu8(d8, vsrc_le), vsrc_le)) == -1 {
                    Some(lcov_ptr)
                } else if _mm256_movemask_epi8(_mm256_cmpeq_epi8(_mm256_min_epu8(d8, vsrc_ge), vsrc_ge)) == -1 {
                    Some(rcov_ptr)
                } else {
                    None
                }
            } else if _mm256_movemask_epi8(_mm256_cmpeq_epi8(_mm256_min_epu8(d8, vsrc_ge), vsrc_ge)) == -1 {
                Some(rcov_ptr)
            } else if _mm256_movemask_epi8(_mm256_cmpeq_epi8(_mm256_max_epu8(d8, vsrc_le), vsrc_le)) == -1 {
                Some(lcov_ptr)
            } else {
                None
            };
            if let Some(cp) = cptr {
                let c8 = _mm256_shuffle_epi8(_mm256_broadcastq_epi64(_mm_loadl_epi64(cp.add(i) as *const __m128i)), shuf_lo);
                let d_lo = _mm256_unpacklo_epi8(d8, zero);
                let d_hi = _mm256_unpackhi_epi8(d8, zero);
                let b_lo = _mm256_add_epi16(_mm256_sub_epi16(_mm256_slli_epi16(d_lo, 8), d_lo), v128);
                let b_hi = _mm256_add_epi16(_mm256_sub_epi16(_mm256_slli_epi16(d_hi, 8), d_hi), v128);
                let r_lo = _mm256_mulhi_epu16(_mm256_add_epi16(b_lo, _mm256_mullo_epi16(_mm256_sub_epi16(vsrc16, d_lo), _mm256_unpacklo_epi8(c8, zero))), v257);
                let r_hi = _mm256_mulhi_epu16(_mm256_add_epi16(b_hi, _mm256_mullo_epi16(_mm256_sub_epi16(vsrc16, d_hi), _mm256_unpackhi_epi8(c8, zero))), v257);
                _mm256_storeu_si256(dst_ptr.add(i) as *mut __m256i, _mm256_packus_epi16(r_lo, r_hi));
            } else {
                for k in 0..8 {
                    let a = *rcov_ptr.add(i + k);
                    if a == 0 { continue; }
                    let p = dst_ptr.add(i + k);
                    if a == 255 { *p = color; continue; }
                    let d = *p;
                    if ground.0 != d { ground = (d, text_l > luminance_fast(lin, d)); }
                    let val = if ground.1 { lift[a as usize] as u32 } else { a as u32 };
                    *p = blend(d, color, val);
                }
            }
            i += 8;
        }
        while i < count {
            let a = *rcov_ptr.add(i);
            if a != 0 {
                let p = dst_ptr.add(i);
                if a == 255 {
                    *p = color;
                } else {
                    let d = *p;
                    if ground.0 != d { ground = (d, text_l > luminance_fast(lin, d)); }
                    let val = if ground.1 { lift[a as usize] as u32 } else { a as u32 };
                    *p = blend(d, color, val);
                }
            }
            i += 1;
        }
    }
}

#[cfg(test)]
mod program_mark_tests {
    use super::icons::*;

    #[test]
    fn a_command_is_known_by_its_program() {
        assert_eq!(program_mark("claude --resume abc"), Some(PROG_CLAUDE));
        assert_eq!(program_mark("cargo watch -x build"), Some(PROG_RUST));
        assert_eq!(program_mark("/usr/bin/git log --oneline"), Some(PROG_GIT));
        assert_eq!(program_mark("env RUST_LOG=debug nvim src/app.rs"), Some(PROG_NVIM));
        assert_eq!(program_mark("python3 -m http.server"), Some(PROG_PYTHON));
        assert_eq!(program_mark("codex"), Some(PROG_OPENAI));
        assert_eq!(program_mark("agy --continue"), Some(PROG_AGY));
        assert_eq!(program_mark("htop"), None);
        assert_eq!(program_mark(""), None);
    }

    #[test]
    fn simd_blend_matches_reference_bit_for_bit() {
        use super::*;
        let ref_blend = |dst: u32, src: u32, a: u32| -> u32 {
            if a >= 255 {
                return src;
            }
            let inv = 255 - a;
            let ch = |shift: u32| ((((src >> shift) & 0xff) * a + ((dst >> shift) & 0xff) * inv + 127) / 255) << shift;
            ch(16) | ch(8) | ch(0)
        };
        // Check blend() & blend_span_alpha()
        for &(dst, src) in &[(0x161618, 0xE6E6E8), (0xFFFFFF, 0x112233), (0x000000, 0xFF8800), (0x3E63DD, 0xABCDEF)] {
            for a in (0..=255u32).step_by(7) {
                assert_eq!(blend(dst, src, a), ref_blend(dst, src, a));
            }
            let mut span = vec![dst; 33];
            blend_span_alpha(&mut span, src, 85);
            let want = ref_blend(dst, src, 85);
            assert!(span.iter().all(|&p| p == want));
        }
        // Check LCD and Gray coverage_pair against reference for widths 1..25, uniform & mixed bg
        let lift = text_lift();
        for &(bg, fg) in &[(0x161618u32, 0xE6E6E8u32), (0xF8F8FAu32, 0x18181Bu32)] {
            for w in [1usize, 3, 4, 7, 8, 9, 12, 16, 19, 25] {
                let h = 5usize;
                // LCD 4-byte [B,G,R,0]
                let mut cov_lcd = vec![0u8; w * h * 4];
                for i in 0..w * h {
                    cov_lcd[i * 4] = ((i * 37) % 256) as u8;
                    cov_lcd[i * 4 + 1] = ((i * 73) % 256) as u8;
                    cov_lcd[i * 4 + 2] = ((i * 113) % 256) as u8;
                }
                let lifted_lcd = apply_text_lift(&cov_lcd);
                let mut c = Canvas::new();
                c.resize(40, 20);
                c.fill(Rect { x: 0, y: 0, w: 40, h: 20 }, bg);
                // Put a mixed-bg stripe in row 2
                c.fill(Rect { x: 5, y: 4, w: 3, h: 1 }, 0x808080);
                let mut expected = c.pixels.clone();
                let text_l = luminance(fg);
                for gy in 0..h {
                    for gx in 0..w {
                        let o = (gy * w + gx) * 4;
                        let (ab, ag, ar) = (cov_lcd[o], cov_lcd[o + 1], cov_lcd[o + 2]);
                        if (ab | ag | ar) == 0 {
                            continue;
                        }
                        let idx = (2 + gy) * 40 + (2 + gx);
                        if (ab & ag & ar) == 255 {
                            expected[idx] = fg;
                            continue;
                        }
                        let d = expected[idx];
                        let light = text_l > luminance(d);
                        let take = |v: u8| if light { lift[v as usize] as u32 } else { v as u32 };
                        let ch = |shift: u32, v: u8| {
                            let (s, dv, k) = ((fg >> shift) & 0xff, (d >> shift) & 0xff, take(v));
                            ((s * k + dv * (255 - k) + 127) / 255) << shift
                        };
                        expected[idx] = ch(16, ar) | ch(8, ag) | ch(0, ab);
                    }
                }
                c.coverage_pair(&cov_lcd, &lifted_lcd, w, h, 2, 2, fg, Rect { x: 0, y: 0, w: 40, h: 20 }, true);
                assert_eq!(c.pixels, expected, "LCD mismatch for w={w}, bg={bg:#x}, fg={fg:#x}");

                // Gray 1-byte
                let cov_g: Vec<u8> = (0..w * h).map(|i| ((i * 53) % 256) as u8).collect();
                let lifted_g = apply_text_lift(&cov_g);
                c.fill(Rect { x: 0, y: 0, w: 40, h: 20 }, bg);
                c.fill(Rect { x: 5, y: 4, w: 3, h: 1 }, 0x808080);
                let mut expected_g = c.pixels.clone();
                for gy in 0..h {
                    for gx in 0..w {
                        let a = cov_g[gy * w + gx];
                        if a == 0 {
                            continue;
                        }
                        let idx = (2 + gy) * 40 + (2 + gx);
                        if a == 255 {
                            expected_g[idx] = fg;
                            continue;
                        }
                        let d = expected_g[idx];
                        let light = text_l > luminance(d);
                        let k = if light { lift[a as usize] as u32 } else { a as u32 };
                        expected_g[idx] = ref_blend(d, fg, k);
                    }
                }
                c.coverage_pair(&cov_g, &lifted_g, w, h, 2, 2, fg, Rect { x: 0, y: 0, w: 40, h: 20 }, false);
                assert_eq!(c.pixels, expected_g, "Gray mismatch for w={w}, bg={bg:#x}, fg={fg:#x}");
            }
        }
    }

    #[test]
    fn fast_ring_matches_reference_bit_for_bit() {
        use super::Canvas;
        use crate::layout::Rect;
        let ref_ring = |canvas: &mut Canvas, r: Rect, radius: i32, width: i32, color: u32| {
            let inner = Rect { x: r.x + width, y: r.y + width, w: r.w - 2 * width, h: r.h - 2 * width };
            let (x0, y0, x1, y1) = canvas.bounds(r);
            let inside = |x: i32, y: i32, q: Rect, rad: i32| -> f32 {
                let rad = rad.min(q.w / 2).min(q.h / 2).max(0);
                if x < q.x || x >= q.x + q.w || y < q.y || y >= q.y + q.h {
                    return 0.0;
                }
                let dx = if x < q.x + rad { (q.x + rad) as f32 - (x as f32 + 0.5) } else if x >= q.x + q.w - rad { (x as f32 + 0.5) - (q.x + q.w - rad) as f32 } else { 0.0 };
                let dy = if y < q.y + rad { (q.y + rad) as f32 - (y as f32 + 0.5) } else if y >= q.y + q.h - rad { (y as f32 + 0.5) - (q.y + q.h - rad) as f32 } else { 0.0 };
                if dx > 0.0 && dy > 0.0 { (rad as f32 + 0.5 - (dx * dx + dy * dy).sqrt()).clamp(0.0, 1.0) } else { 1.0 }
            };
            for y in y0..y1 {
                let row = (y * canvas.width) as usize;
                for x in x0..x1 {
                    let a = (inside(x, y, r, radius) - inside(x, y, inner, radius - width)).clamp(0.0, 1.0);
                    if a > 0.0 {
                        let p = &mut canvas.pixels[row + x as usize];
                        *p = super::blend(*p, color, (a * 255.0) as u32);
                    }
                }
            }
        };
        for &(rw, rh, rad, w) in &[(100, 80, 10, 2), (101, 79, 12, 3), (20, 15, 8, 2), (11, 11, 5, 1), (30, 30, 0, 2), (10, 10, 4, 6)] {
            for clip in [None, Some(Rect { x: 8, y: 12, w: 60, h: 45 })] {
                let mut a = Canvas::new();
                a.resize(140, 120);
                a.fill(Rect { x: 0, y: 0, w: 140, h: 120 }, 0x161618);
                a.clip = clip;
                let mut b = Canvas::new();
                b.resize(140, 120);
                b.fill(Rect { x: 0, y: 0, w: 140, h: 120 }, 0x161618);
                b.clip = clip;
                let r = Rect { x: 10, y: 10, w: rw, h: rh };
                a.ring(r, rad, w, 0x3E63DD);
                ref_ring(&mut b, r, rad, w, 0x3E63DD);
                assert_eq!(a.pixels, b.pixels, "ring mismatch for {rw}x{rh} r={rad} w={w} clip={clip:?}");
            }
        }
    }

    #[test]
    fn solid_glyph_cache_matches_alpha_blend_bit_for_bit() {
        use super::Canvas;
        use crate::font::Glyph;
        use crate::layout::Rect;
        for &(w, h, lcd) in &[(7, 13, true), (16, 28, true), (9, 15, false), (15, 24, false)] {
            let cov: Vec<u8> = if lcd {
                (0..w * h)
                    .flat_map(|i| {
                        let b = ((i * 37) % 256) as u8;
                        let g = ((i * 73 + 11) % 256) as u8;
                        let r = ((i * 19 + 97) % 256) as u8;
                        [b, g, r, 0]
                    })
                    .collect()
            } else {
                (0..w * h).map(|i| ((i * 53) % 256) as u8).collect()
            };
            let g = Glyph::from_cov(1, 2, w, h, &cov, lcd);
            for &(bg, fg) in &[(0x161618u32, 0xE6E6E8u32), (0xF8F8FA, 0x1A1A1E), (0x1E293B, 0x8EC8F6)] {
                let mut c1 = Canvas::new();
                c1.resize(64, 48);
                c1.fill(Rect { x: 0, y: 0, w: 64, h: 48 }, bg);
                let mut c2 = Canvas::new();
                c2.resize(64, 48);
                c2.fill(Rect { x: 0, y: 0, w: 64, h: 48 }, bg);
                let clip = Rect { x: 0, y: 0, w: 64, h: 48 };
                // Draw twice to test both cache miss and cache hit!
                c1.glyph(&g, 4, 4, fg, clip);
                c1.glyph(&g, 24, 4, fg, clip);
                c2.glyph_solid(&g, 4, 4, fg, bg, 1, clip);
                c2.glyph_solid(&g, 24, 4, fg, bg, 1, clip);
                assert_eq!(c1.pixels, c2.pixels, "solid_glyph mismatch for {w}x{h} lcd={lcd} bg={bg:#x} fg={fg:#x}");
            }
        }
    }

    #[test]
    fn ui_text_simd_matches_scalar_reference_bit_for_bit() {
        use super::{div255, luminance_fast, tables, text_lift_fast, Canvas};
        use crate::font::{Choice, Fonts, Lcd, INTERFACE_DEFAULT, TERMINAL_DEFAULT};
        use crate::layout::Rect;
        let choice = Choice {
            family: TERMINAL_DEFAULT.to_string(),
            size: 13.0,
            ui_family: INTERFACE_DEFAULT.to_string(),
            ui_size: 13.0,
            ligatures: false,
            bold: false,
            lcd: Some(Lcd::Rgb),
            line_height: 1.2,
        };
        let mut fonts = Fonts::new(&choice, 1.0);
        let clip = Rect { x: 0, y: 0, w: 320, h: 80 };
        let (lin, _) = tables();
        let lift = text_lift_fast();
        let draw_ref = |canvas: &mut Canvas, font: &mut crate::font::UiFont, text: &str, mut x: f32, y: i32, color: u32| {
            let color = color & 0x00FF_FFFF;
            let text_l = luminance_fast(lin, color);
            let (sr, sg, sb) = ((color >> 16) & 0xFF, (color >> 8) & 0xFF, color & 0xFF);
            let ascent = font.ascent;
            let width = canvas.width as usize;
            for c in text.chars() {
                let g = font.glyph(c);
                let m = g.metrics;
                if m.width > 0 && m.height > 0 {
                    let gcov = g.cov();
                    let (gx, gy) = (x.round() as i32 + m.xmin as i32, y + ascent - (m.height as i32 + m.ymin as i32));
                    let mw = m.width as usize;
                    let mh = m.height as usize;
                    for row in 0..mh {
                        let py = gy + row as i32;
                        if py < 0 || py >= canvas.height {
                            continue;
                        }
                        for col in 0..mw {
                            let px = gx + col as i32;
                            if px < 0 || px >= canvas.width {
                                continue;
                            }
                            let o = (row * mw + col) * 4;
                            let (ab, ag, ar) = (gcov[o], gcov[o + 1], gcov[o + 2]);
                            if (ab | ag | ar) == 0 {
                                continue;
                            }
                            let p = &mut canvas.pixels[py as usize * width + px as usize];
                            if (ab & ag & ar) == 255 {
                                *p = color;
                                continue;
                            }
                            let d = *p;
                            let is_light = text_l > luminance_fast(lin, d);
                            let (kb, kg, kr) = if is_light {
                                (lift[ab as usize] as u32, lift[ag as usize] as u32, lift[ar as usize] as u32)
                            } else {
                                (ab as u32, ag as u32, ar as u32)
                            };
                            let r = div255(sr * kr + ((d >> 16) & 0xFF) * (255 - kr));
                            let gr = div255(sg * kg + ((d >> 8) & 0xFF) * (255 - kg));
                            let b = div255(sb * kb + (d & 0xFF) * (255 - kb));
                            *p = (r << 16) | (gr << 8) | b;
                        }
                    }
                }
                x += m.advance_width;
            }
        };
        let label = "woodwind: ~/scripts/jot — Cargo.toml 123";
        let chars: Vec<char> = label.chars().collect();
        for &(bg, fg) in &[(0x161618u32, 0xE6E6E8u32), (0xF5F5F7, 0x161618), (0x2020FF, 0xFF2020), (0x3E63DD, 0xE6E6E8)] {
            let mut c_fast = Canvas::new();
            c_fast.resize(320, 80);
            c_fast.fill(clip, bg);
            c_fast.round_fill(Rect { x: 40, y: 12, w: 120, h: 20 }, 3, 0x3E63DD, 255);
            let mut c_ref = Canvas::new();
            c_ref.resize(320, 80);
            c_ref.pixels.copy_from_slice(&c_fast.pixels);
            // Draw overlapping twice via both text() and text_chars()!
            c_fast.text(&mut fonts.ui, label, 10.0, 14, fg, clip);
            c_fast.text_chars(&mut fonts.ui, &chars, 12.0, 16, fg, clip);
            draw_ref(&mut c_ref, &mut fonts.ui, label, 10.0, 14, fg);
            draw_ref(&mut c_ref, &mut fonts.ui, label, 12.0, 16, fg);
            assert_eq!(c_fast.pixels, c_ref.pixels, "ui_text mismatch bg={bg:#x} fg={fg:#x}");
        }
    }

    #[test]
    fn parallel_fill_and_prev_right_solid_match_reference_bit_for_bit() {
        use super::{Canvas, readable};
        use crate::layout::Rect;
        // 1. Verify AVX2 / parallel / hybrid streaming Canvas::fill on small, 1080p, and 4K sizes.
        for &(w, h, color) in &[(17, 5, 0x112233u32), (1920, 600, 0x161618), (2200, 2000, 0x20242A)] {
            let mut c = Canvas::new();
            c.resize(w, h);
            c.fill(Rect { x: 0, y: 0, w, h }, color);
            assert!(c.pixels.iter().all(|&p| p == color), "fill mismatch on {w}x{h}");
            // Partial sub-rect fill
            let sub = Rect { x: 3, y: 2, w: (w - 6).max(1), h: (h - 4).min(7).max(1) };
            c.fill(sub, 0xABCDEF);
            assert_eq!(c.pixels[(sub.y * w + sub.x) as usize], 0xABCDEF);
            assert_eq!(c.pixels[0], color);
        }

        // 2. Verify `prev_right` + `glyph_solid` (including overhanging LCD & ligature glyphs,
        //    bold, italic, and multiple fg colors) matches pure `Canvas::glyph` bit-for-bit!
        let choice = crate::font::Choice {
            family: crate::font::TERMINAL_DEFAULT.into(),
            size: 13.0,
            ui_family: crate::font::INTERFACE_DEFAULT.into(),
            ui_size: 13.0,
            ligatures: true,
            bold: true,
            lcd: Some(crate::font::Lcd::Rgb),
            line_height: 1.25,
        };
        for &scale in &[1.0f32, 2.0] {
            let mut fonts = crate::font::Fonts::new(&choice, scale);
            let (cw, ch) = (fonts.cell_w, fonts.cell_h);
            let line_str = "pub fn render_frame(m: &mut W, w: u32) -> Result<(), E> { a != b && c >= d => ok }";
            let cols = line_str.chars().count();
            let w = (cols as i32 + 2) * cw;
            let h = ch * 2;
            let bg = 0x161618u32;
            let palette = [0xE6E6E8u32, 0x8EC8F6, 0x98C379, 0xE5C07B, 0xE06C75, 0xC678DD];
            let mut c_fast = Canvas::new();
            let mut c_ref = Canvas::new();
            c_fast.resize(w, h);
            c_ref.resize(w, h);
            c_fast.fill(Rect { x: 0, y: 0, w, h }, bg);
            c_ref.fill(Rect { x: 0, y: 0, w, h }, bg);
            let font_gen = fonts.cache_gen;
            for (row_idx, style) in [(0i32, 0u8), (1i32, 1u8)] {
                let top = row_idx * ch;
                let clip = Rect { x: 0, y: top, w, h: ch };
                let mut prev_right = i32::MIN;
                for (x, ch_c) in line_str.chars().enumerate() {
                    if ch_c == ' ' {
                        continue;
                    }
                    let fg = readable(palette[(x + row_idx as usize) % palette.len()], bg, 4.5);
                    let g = fonts.glyph(ch_c, style);
                    let left = (x as i32 + 1) * cw;
                    let gx = left + g.left;
                    let fits_vert = g.top >= 0 && g.top + g.height as i32 <= ch;
                    if fits_vert && gx >= prev_right && g.color.is_none() {
                        c_fast.glyph_solid(g, left, top, fg, bg, font_gen, clip);
                    } else {
                        c_fast.glyph(g, left, top, fg, clip);
                    }
                    if g.width > 0 {
                        prev_right = prev_right.max(gx + g.width as i32);
                    }
                    c_ref.glyph(g, left, top, fg, clip);
                }
            }
            assert_eq!(c_fast.pixels, c_ref.pixels, "prev_right glyph_solid mismatch at scale={scale}");
        }
    }

    #[test]
    fn snapshot_blit_and_picture_simd_match_scalar_bit_for_bit() {
        use super::{Canvas, blend};
        use crate::layout::Rect;
        let mut src_cv = Canvas::new();
        src_cv.resize(137, 83);
        for (i, p) in src_cv.pixels.iter_mut().enumerate() {
            *p = ((i * 2654435761) as u32) & 0x00FF_FFFF;
        }
        // 1. snapshot() bit-for-bit match
        let r = Rect { x: 5, y: 7, w: 121, h: 69 };
        let (got_px, gw, gh) = src_cv.snapshot(r, 43);
        let mut exp_px = Vec::with_capacity((gw * gh) as usize);
        for y in 0..gh {
            let sy = (r.y + y * r.h / gh).clamp(0, src_cv.height - 1);
            for x in 0..gw {
                let sx = (r.x + x * r.w / gw).clamp(0, src_cv.width - 1);
                exp_px.push(src_cv.pixels[(sy * src_cv.width + sx) as usize]);
            }
        }
        assert_eq!(got_px, exp_px, "snapshot mismatch");

        // 2. blit() alpha SIMD bit-for-bit match (odd width, clipped & unclipped)
        for &alpha in &[0u32, 1, 127, 190, 254, 255] {
            let mut c_fast = Canvas::new();
            let mut c_ref = Canvas::new();
            c_fast.resize(100, 60);
            c_ref.resize(100, 60);
            for i in 0..c_fast.pixels.len() {
                let v = ((i * 73 + 19) as u32) & 0x00FF_FFFF;
                c_fast.pixels[i] = v;
                c_ref.pixels[i] = v;
            }
            let overlay: Vec<u32> = (0..(47 * 33)).map(|i| ((i * 97 + 5) as u32) & 0x00FF_FFFF).collect();
            c_fast.blit(&overlay, 47, 33, 13, 11, alpha);
            if alpha > 0 {
                for py in 11..44 {
                    for px in 13..60 {
                        let s = overlay[(py - 11) * 47 + (px - 13)];
                        let p = &mut c_ref.pixels[py * 100 + px];
                        *p = if alpha >= 255 { s } else { blend(*p, s, alpha) };
                    }
                }
            }
            assert_eq!(c_fast.pixels, c_ref.pixels, "blit mismatch alpha={alpha}");
        }

        // 3. picture() 1:1 and scaled (opaque, transparent, mixed alpha) bit-for-bit match
        let pw = 45u32;
        let ph = 31u32;
        let pic: Vec<u32> = (0..(pw * ph) as usize)
            .map(|i| {
                let a = match i % 5 {
                    0 => 0u32,
                    1 | 2 => 255u32,
                    3 => 128u32,
                    _ => ((i * 37) & 0xFF) as u32,
                };
                (a << 24) | (((i * 11) & 0xFF) as u32) << 16 | (((i * 23) & 0xFF) as u32) << 8 | ((i * 41) & 0xFF) as u32
            })
            .collect();
        for dest in [Rect { x: 4, y: 5, w: pw as i32, h: ph as i32 }, Rect { x: 4, y: 5, w: 73, h: 51 }] {
            let mut c_fast = Canvas::new();
            let mut c_ref = Canvas::new();
            c_fast.resize(120, 90);
            c_ref.resize(120, 90);
            for i in 0..c_fast.pixels.len() {
                let v = ((i * 31 + 7) as u32) & 0x00FF_FFFF;
                c_fast.pixels[i] = v;
                c_ref.pixels[i] = v;
            }
            let clip = Rect { x: 2, y: 3, w: 110, h: 80 };
            c_fast.picture(&pic, pw, (0, 0, pw, ph), dest, clip);
            // Reference scalar picture()
            let (sw, sh) = (pw as i64, ph as i64);
            let (dw, dh) = (dest.w as i64, dest.h as i64);
            for y in dest.y.max(clip.y)..(dest.y + dest.h).min(clip.y + clip.h) {
                let sy = ((y - dest.y) as i64 * sh / dh) as usize;
                for x in dest.x.max(clip.x)..(dest.x + dest.w).min(clip.x + clip.w) {
                    let sx = ((x - dest.x) as i64 * sw / dw) as usize;
                    let s = pic[sy * pw as usize + sx];
                    let a = s >> 24;
                    let p = &mut c_ref.pixels[(y * 120 + x) as usize];
                    if a >= 255 {
                        *p = s & 0xFFFFFF;
                    } else if a > 0 {
                        *p = blend(*p, s & 0xFFFFFF, a);
                    }
                }
            }
            assert_eq!(c_fast.pixels, c_ref.pixels, "picture mismatch dest={dest:?}");
        }

        // 4. Parallel column-striped scroll_rect (up & down, full-width & sub-rect) matches reference.
        for &(dy, sub) in &[(-20i32, Rect { x: 0, y: 0, w: 1200, h: 600 }), (20, Rect { x: 0, y: 0, w: 1200, h: 600 }), (-1, Rect { x: 17, y: 11, w: 1100, h: 550 }), (7, Rect { x: 17, y: 11, w: 1100, h: 550 })] {
            let mut c_fast = Canvas::new();
            let mut c_ref = Canvas::new();
            c_fast.resize(1200, 600);
            c_ref.resize(1200, 600);
            for i in 0..c_fast.pixels.len() {
                let v = ((i * 2654435761) as u32) & 0x00FF_FFFF;
                c_fast.pixels[i] = v;
                c_ref.pixels[i] = v;
            }
            c_fast.scroll_rect(sub, dy);
            let shift = dy.abs();
            if dy < 0 {
                for y in sub.y..(sub.y + sub.h - shift) {
                    let s = ((y + shift) * 1200 + sub.x) as usize;
                    let d = (y * 1200 + sub.x) as usize;
                    c_ref.pixels.copy_within(s..s + sub.w as usize, d);
                }
            } else {
                for y in ((sub.y + shift)..(sub.y + sub.h)).rev() {
                    let s = ((y - shift) * 1200 + sub.x) as usize;
                    let d = (y * 1200 + sub.x) as usize;
                    c_ref.pixels.copy_within(s..s + sub.w as usize, d);
                }
            }
            assert_eq!(c_fast.pixels, c_ref.pixels, "scroll_rect mismatch dy={dy} sub={sub:?}");
        }
    }

    #[test]
    fn round9_panel_fill_except_and_readable_match_bit_for_bit() {
        use super::{blend, luminance_fast, readable, Canvas, LIN_TABLE};
        use crate::layout::Rect;

        // 1. 1-pass panel shadow matches original 8-pass round_fill_except bit-for-bit
        for &(radius, rx, ry, rw, rh) in &[(4, 40, 30, 120, 80), (10, 50, 40, 220, 160), (16, 30, 30, 140, 120), (0, 20, 20, 100, 70)] {
            let mut c_fast = Canvas::new();
            let mut c_ref = Canvas::new();
            c_fast.resize(320, 260);
            c_ref.resize(320, 260);
            for i in 0..c_fast.pixels.len() {
                let v = ((i * 2654435761) as u32) & 0x00FF_FFFF;
                c_fast.pixels[i] = v;
                c_ref.pixels[i] = v;
            }
            let r = Rect { x: rx, y: ry, w: rw, h: rh };
            let spread = (radius * 3 / 2).clamp(6, 16);
            c_fast.panel(r, radius, 0x222226, 0x3A3A40);
            for i in (1..=spread).step_by(2) {
                let s = Rect { x: r.x - i, y: r.y - i + spread / 3, w: r.w + 2 * i, h: r.h + 2 * i };
                c_ref.round_fill_except(s, radius + i, 0x000000, (28 * (spread - i + 1) / spread) as u32, Some((r, radius)));
            }
            let inner = Rect { x: r.x + 1, y: r.y + 1, w: r.w - 2, h: r.h - 2 };
            if inner.w > 0 && inner.h > 0 && radius > 1 {
                c_ref.round_fill_except(r, radius, 0x3A3A40, 255, Some((inner, radius - 1)));
            } else {
                c_ref.round_fill(r, radius, 0x3A3A40, 255);
            }
            c_ref.round_fill(inner, radius - 1, 0x222226, 255);
            c_ref.round_fill(Rect { x: r.x + radius, y: r.y + 1, w: r.w - 2 * radius, h: 1 }, 0, 0xFFFFFF, 18);
            assert_eq!(c_fast.pixels, c_ref.pixels, "panel shadow mismatch for radius={radius}");
        }

        // 2. Band-partitioned fill_except matches scanline reference bit-for-bit
        let mut c1 = Canvas::new();
        let mut c2 = Canvas::new();
        c1.resize(400, 300);
        c2.resize(400, 300);
        for i in 0..c1.pixels.len() {
            c1.pixels[i] = 0x112233;
            c2.pixels[i] = 0x112233;
        }
        let whole = Rect { x: 10, y: 15, w: 380, h: 270 };
        let holes = [
            Rect { x: 40, y: 30, w: 120, h: 100 },
            Rect { x: 100, y: 80, w: 150, h: 120 },
            Rect { x: 280, y: 50, w: 90, h: 180 },
        ];
        c1.fill_except(whole, &holes, 0xAABBCC);
        for y in 15..285 {
            for x in 10..390 {
                if !holes.iter().any(|h| x >= h.x && x < h.x + h.w && y >= h.y && y < h.y + h.h) {
                    c2.pixels[(y * 400 + x) as usize] = 0xAABBCC;
                }
            }
        }
        assert_eq!(c1.pixels, c2.pixels, "fill_except mismatch");

        // 3. Binary-search readable() matches linear-scan reference bit-for-bit
        const OFFSET: f32 = 0.05 * 4095.0;
        let bgs = [0x000000u32, 0x161618, 0x282C34, 0x808080, 0xE0E0E0, 0xFFFFFF];
        for &bg in &bgs {
            let lb = luminance_fast(&LIN_TABLE, bg);
            for i in 0..256u32 {
                let fg = ((i * 73) & 0xFF) << 16 | ((i * 151) & 0xFF) << 8 | ((i * 211) & 0xFF);
                for &min in &[3.0f32, 4.5, 7.0] {
                    let got = readable(fg, bg, min);
                    let lf = luminance_fast(&LIN_TABLE, fg);
                    let expected = if (lf.max(lb) + OFFSET) / (lf.min(lb) + OFFSET) >= min {
                        fg
                    } else {
                        let toward = if lb > 0.5 * 4095.0 { 0x000000 } else { 0xFFFFFF };
                        let mut share = 16;
                        let mut out = toward;
                        while share < 256 {
                            let c = blend(fg, toward, share);
                            let lc = luminance_fast(&LIN_TABLE, c);
                            if (lc.max(lb) + OFFSET) / (lc.min(lb) + OFFSET) >= min {
                                out = c;
                                break;
                            }
                            share += 16;
                        }
                        out
                    };
                    assert_eq!(got, expected, "readable mismatch fg={fg:#x} bg={bg:#x} min={min}");
                }
            }
        }
    }
}
