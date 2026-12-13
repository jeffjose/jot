//! The window's pixels, kept between frames so a frame only draws what
//! changed: 0x00RRGGBB, a row after another. Drawing can be kept inside a
//! rectangle, as a page that scrolls is.

use crate::font::{Glyph, UiFont};
use crate::layout::Rect;

const SOLID_CACHE_SETS: usize = 2048;
const SOLID_CACHE_MASK: usize = SOLID_CACHE_SETS - 1;
/// Maximum flat pixel arena capacity (2M u32 = 8 MB) before resetting the slab.
const SOLID_SLAB_MAX: usize = 2 * 1024 * 1024;

#[derive(Clone, Copy, Default)]
struct SolidGlyphSlot {
    cov_ptr: usize,
    fg_bg: u64,
    offset: u32,
    cov_len: u32,
}

#[derive(Clone, Copy, Default)]
struct SolidGlyphSet {
    ways: [SolidGlyphSlot; 2],
    victim: u8,
}

struct SolidGlyphCache {
    font_gen: u32,
    sets: Box<[SolidGlyphSet]>,
    slab: Vec<u32>,
}

impl SolidGlyphCache {
    fn new(font_gen: u32) -> Self {
        Self {
            font_gen,
            sets: vec![SolidGlyphSet::default(); SOLID_CACHE_SETS].into_boxed_slice(),
            slab: Vec::with_capacity(64 * 1024),
        }
    }

    fn reset(&mut self, font_gen: u32) {
        self.font_gen = font_gen;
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

#[inline(always)]
fn fill_u32_single(dst: &mut [u32], color: u32, stream: bool) {
    #[cfg(target_arch = "x86_64")]
    if dst.len() >= 32 && has_avx2() {
        unsafe { fill_u32_avx2(dst, color, stream) };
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

#[allow(clippy::too_many_arguments)]
unsafe fn scroll_band(base: *mut u32, stride: usize, col0: usize, band_w: usize, y0: usize, y1: usize, dy: i32, stream: bool) {
    let shift = dy.unsigned_abs() as usize;
    #[cfg(target_arch = "x86_64")]
    let avx2 = band_w >= 32 && has_avx2();
    if dy < 0 {
        for y in y0..(y1 - shift) {
            let s = base.add((y + shift) * stride + col0);
            let d = base.add(y * stride + col0);
            #[cfg(target_arch = "x86_64")]
            if avx2 {
                copy_u32_span_avx2(s, d, band_w, stream);
                continue;
            }
            let _ = stream;
            std::ptr::copy_nonoverlapping(s, d, band_w);
        }
    } else {
        for y in ((y0 + shift)..y1).rev() {
            let s = base.add((y - shift) * stride + col0);
            let d = base.add(y * stride + col0);
            #[cfg(target_arch = "x86_64")]
            if avx2 {
                copy_u32_span_avx2(s, d, band_w, stream);
                continue;
            }
            let _ = stream;
            std::ptr::copy_nonoverlapping(s, d, band_w);
        }
    }
    #[cfg(target_arch = "x86_64")]
    if avx2 && stream {
        std::arch::x86_64::_mm_sfence();
    }
}

struct FillPool {
    caller: std::sync::Mutex<()>,
    n_threads: usize,
    /// Workers actually running (tids `1..=workers`). A spawn that fails stops
    /// the spawning there, so `dispatch` never waits on a worker that is not.
    workers: std::sync::atomic::AtomicUsize,
    job: std::cell::UnsafeCell<PoolJob>,
    gen: std::sync::atomic::AtomicU64,
    done: std::sync::atomic::AtomicUsize,
    parked: std::sync::atomic::AtomicUsize,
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
            let n_threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1).clamp(1, 8);
            FillPool {
                caller: std::sync::Mutex::new(()),
                n_threads,
                workers: std::sync::atomic::AtomicUsize::new(0),
                job: std::cell::UnsafeCell::new(PoolJob::Fill { ptr: 0, len: 0, color: 0, stream: false, n_threads }),
                gen: std::sync::atomic::AtomicU64::new(0),
                done: std::sync::atomic::AtomicUsize::new(0),
                parked: std::sync::atomic::AtomicUsize::new(0),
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
                        let chunk_stream = stream && start >= 4_000_000;
                        fill_u32_single(slice, color, chunk_stream);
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
                        let mut g = self.gen.load(Ordering::Acquire);
                        if g == last_gen {
                            for _ in 0..16_000 {
                                std::hint::spin_loop();
                                g = self.gen.load(Ordering::Acquire);
                                if g != last_gen {
                                    break;
                                }
                            }
                        }
                        if g == last_gen {
                            let mut guard = self.park_lock.lock().unwrap();
                            self.parked.fetch_add(1, Ordering::SeqCst);
                            loop {
                                g = self.gen.load(Ordering::SeqCst);
                                if g != last_gen {
                                    break;
                                }
                                guard = self.park_cv.wait(guard).unwrap();
                            }
                            self.parked.fetch_sub(1, Ordering::Relaxed);
                        }
                        last_gen = g;
                        // SAFETY: `job` is immutable while `gen == g` until all workers increment `done`.
                        let job = unsafe { *self.job.get() };
                        Self::run_slice(job, tid);
                        self.done.fetch_add(1, Ordering::Release);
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
        self.done.store(0, Ordering::Relaxed);
        let next_gen = self.gen.load(Ordering::Relaxed).wrapping_add(1);
        self.gen.store(next_gen, Ordering::SeqCst);
        if self.parked.load(Ordering::SeqCst) > 0 {
            let mut g = self.park_lock.lock().unwrap();
            *g = next_gen;
            self.park_cv.notify_all();
        }
        Self::run_slice(job, 0);
        while self.done.load(Ordering::Acquire) < n_workers {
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
    fn scroll(&'static self, pixels: &mut [u32], stride: usize, x0: usize, w: usize, y0: usize, y1: usize, dy: i32, stream: bool) {
        let n_threads = self.threads();
        let active_threads = if w * (y1 - y0) >= 4_000_000 { n_threads } else { n_threads.min(4) };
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
/// 32-byte loads+stores per row). Ideal for wide 4K HiDPI / ligature glyphs.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn blit_rect_17_24_avx2(mut s: *const u32, src_stride: usize, mut d: *mut u32, dst_stride: usize, span: usize, rows: usize) {
    use std::arch::x86_64::*;
    let tail = span - 8;
    for _ in 0..rows {
        let a0 = _mm256_loadu_si256(s as *const __m256i);
        let a1 = _mm256_loadu_si256(s.add(8) as *const __m256i);
        let a2 = _mm256_loadu_si256(s.add(tail) as *const __m256i);
        _mm256_storeu_si256(d as *mut __m256i, a0);
        _mm256_storeu_si256(d.add(8) as *mut __m256i, a1);
        _mm256_storeu_si256(d.add(tail) as *mut __m256i, a2);
        s = s.add(src_stride);
        d = d.add(dst_stride);
    }
}

/// Fast 2D rectangle blit hoisting the `span` dispatch outside the row loop.
/// Uses inline SSE2 for `4..=8` px (zero `vzeroupper`, 2x unrolled rows),
/// 256-bit AVX2 for `9..=24` px (with SSE2 fallback), and `copy_nonoverlapping`
/// for wider spans.
#[inline(always)]
unsafe fn blit_u32_rect(mut s: *const u32, src_stride: usize, mut d: *mut u32, dst_stride: usize, span: usize, rows: usize) {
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
        if m.width > 0 && m.height > 0 && g.lifted.len() == g.coverage.len() {
            let gx = x.round() as i32 + m.xmin;
            let gy = y + ascent - (m.height as i32 + m.ymin);
            let gy0 = (cy0 - gy).max(0) as usize;
            let gy1 = (cy1 - gy).min(m.height as i32).max(0) as usize;
            let gx0 = (cx0 - gx).max(0) as usize;
            let gx1 = (cx1 - gx).min(m.width as i32).max(0) as usize;
            if gy0 < gy1 && gx0 < gx1 {
                let count = gx1 - gx0;
                let x_off = (gx + gx0 as i32) as usize;
                let w = m.width;
                if count <= 8 && x_off + 8 <= width && g.coverage.len() >= gy1 * w * 4 + 32 {
                    let lane_mask = _mm256_loadu_si256(LANE_MASKS[count].as_ptr() as *const __m256i);
                    let inv_mask = _mm256_xor_si256(lane_mask, all_ones);
                    let base_rcov = g.coverage.as_ptr();
                    let base_lcov = g.lifted.as_ptr();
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
                            let cptr = if PREFER_LIFTED { base_lcov } else { base_rcov };
                            let a0 = _mm256_and_si256(_mm256_loadu_si256(cptr.add(row_off) as *const __m256i), lane_mask);
                            let a1 = _mm256_and_si256(_mm256_loadu_si256(cptr.add(row_off + row_step) as *const __m256i), lane_mask);
                            let d0_lo = _mm256_unpacklo_epi8(d0, zero256);
                            let d0_hi = _mm256_unpackhi_epi8(d0, zero256);
                            let a0_lo = _mm256_unpacklo_epi8(a0, zero256);
                            let a0_hi = _mm256_unpackhi_epi8(a0, zero256);
                            let d1_lo = _mm256_unpacklo_epi8(d1, zero256);
                            let d1_hi = _mm256_unpackhi_epi8(d1, zero256);
                            let a1_lo = _mm256_unpacklo_epi8(a1, zero256);
                            let a1_hi = _mm256_unpackhi_epi8(a1, zero256);
                            let b0_lo = _mm256_add_epi16(_mm256_sub_epi16(_mm256_slli_epi16(d0_lo, 8), d0_lo), v128_256);
                            let b0_hi = _mm256_add_epi16(_mm256_sub_epi16(_mm256_slli_epi16(d0_hi, 8), d0_hi), v128_256);
                            let b1_lo = _mm256_add_epi16(_mm256_sub_epi16(_mm256_slli_epi16(d1_lo, 8), d1_lo), v128_256);
                            let b1_hi = _mm256_add_epi16(_mm256_sub_epi16(_mm256_slli_epi16(d1_hi, 8), d1_hi), v128_256);
                            let r0_lo = _mm256_mulhi_epu16(_mm256_add_epi16(b0_lo, _mm256_mullo_epi16(_mm256_sub_epi16(vsrc16_256, d0_lo), a0_lo)), v257_256);
                            let r0_hi = _mm256_mulhi_epu16(_mm256_add_epi16(b0_hi, _mm256_mullo_epi16(_mm256_sub_epi16(vsrc16_256, d0_hi), a0_hi)), v257_256);
                            let r1_lo = _mm256_mulhi_epu16(_mm256_add_epi16(b1_lo, _mm256_mullo_epi16(_mm256_sub_epi16(vsrc16_256, d1_lo), a1_lo)), v257_256);
                            let r1_hi = _mm256_mulhi_epu16(_mm256_add_epi16(b1_hi, _mm256_mullo_epi16(_mm256_sub_epi16(vsrc16_256, d1_hi), a1_hi)), v257_256);
                            _mm256_storeu_si256(dst_ptr as *mut __m256i, _mm256_packus_epi16(r0_lo, r0_hi));
                            _mm256_storeu_si256(dst_ptr1 as *mut __m256i, _mm256_packus_epi16(r1_lo, r1_hi));
                        } else {
                            for (dp, ro) in [(dst_ptr, row_off), (dst_ptr1, row_off + row_step)] {
                                let rcov_ptr = base_rcov.add(ro);
                                let lcov_ptr = base_lcov.add(ro);
                                let d8 = _mm256_loadu_si256(dp as *const __m256i);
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
                } else {
                    blend_ui_glyph_avx2::<PREFER_LIFTED>(pixels, width, &g.coverage, &g.lifted, w, gx, gy, gx0, gy0, gy1, count, color, text_l, lin, lift);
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

#[inline(always)]
fn blend_span_alpha(dst: &mut [u32], color: u32, alpha: u32) {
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
pub fn mix(a: u32, b: u32, share: u32) -> u32 {
    blend(a, b, share)
}

/// The color for words on `color`: white, or near black on one light
/// enough that white would be lost on it.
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
        let x1u = x1 as usize;
        for y in y0..y1 {
            let row = y as usize * width;
            fill_u32_fast(&mut self.pixels[row + x0u..row + x1u], color);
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
    /// where panes paint their own.
    pub fn fill_except(&mut self, r: Rect, holes: &[Rect], color: u32) {
        let (x0, y0, x1, y1) = self.bounds(r);
        let mut cuts: Vec<(i32, i32)> = Vec::with_capacity(holes.len());
        for y in y0..y1 {
            cuts.clear();
            cuts.extend(holes.iter().filter(|h| h.y <= y && y < h.y + h.h).map(|h| (h.x.max(x0), (h.x + h.w).min(x1))));
            cuts.sort_unstable();
            let row = (y * self.width) as usize;
            let mut x = x0;
            for &(a, b) in &cuts {
                if a > x {
                    self.pixels[row + x as usize..row + a as usize].fill(color);
                }
                x = x.max(b);
            }
            if x < x1 {
                self.pixels[row + x as usize..row + x1 as usize].fill(color);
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
        let span = |canvas: &mut Canvas, row: usize, a: i32, b: i32| {
            if a >= b {
                return;
            }
            let s = &mut canvas.pixels[row + a as usize..row + b as usize];
            blend_span_alpha(s, color, alpha);
        };
        for y in y0..y1 {
            let row = (y * self.width) as usize;
            let cov_y = covered(y);
            let dy = if y < r.y + radius { (r.y + radius) as f32 - (y as f32 + 0.5) } else if y >= r.y + r.h - radius { (y as f32 + 0.5) - (r.y + r.h - radius) as f32 } else { 0.0 };
            // In a corner's rows, the pixels left and right of the straight
            // stretch one by one; else the row is straight end to end.
            let (left, right) = if dy > 0.0 { ((r.x + radius).clamp(x0, x1), (r.x + r.w - radius).clamp(x0, x1)) } else { (x0, x1) };
            let outer2 = (rad + 0.5) * (rad + 0.5);
            let inner2 = (rad - 0.5).max(0.0) * (rad - 0.5).max(0.0);
            for x in (x0..left).chain(right..x1) {
                let dx = if x < r.x + radius { (r.x + radius) as f32 - (x as f32 + 0.5) } else { (x as f32 + 0.5) - (r.x + r.w - radius) as f32 };
                let cover = if dx > 0.0 {
                    let d2 = dx * dx + dy * dy;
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
            match cov_y {
                Some((a0, b0)) => {
                    span(self, row, left, a0.clamp(left, right));
                    span(self, row, b0.clamp(left, right), right);
                }
                None => span(self, row, left, right),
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
        let (x0, y0, x1, y1) = self.bounds(r);
        if x0 >= x1 || y0 >= y1 {
            return;
        }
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
                let left = (r.x + radius).clamp(x0, x1);
                let right = (r.x + r.w - radius).clamp(x0, x1);
                for x in (x0..left).chain(right..x1) {
                    let dx = if x < r.x + radius { (r.x + radius) as f32 - (x as f32 + 0.5) } else { (x as f32 + 0.5) - (r.x + r.w - radius) as f32 };
                    let cover = if dx > 0.0 { (rad + 0.5 - (dx * dx + dy * dy).sqrt()).clamp(0.0, 1.0) } else { 1.0 };
                    let a = (cover * 255.0) as u32;
                    if a > 0 {
                        let p = &mut self.pixels[row + x as usize];
                        *p = blend(*p, color, a);
                    }
                }
                if left < right {
                    self.pixels[row + left as usize..row + right as usize].fill(color);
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
        for y in y0..y1 {
            let row = (y * self.width) as usize;
            for x in x0..x1 {
                let d = ((x as f32 + 0.5 - cx).powi(2) + (y as f32 + 0.5 - cy).powi(2)).sqrt();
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
                for x in sx.max(0)..(sx + radius).min(self.width) {
                    let (dx, dy) = ((x as f32 + 0.5) - cx, (y as f32 + 0.5) - cy);
                    let d = (dx * dx + dy * dy).sqrt();
                    // How much of the pixel is on the card, and how much
                    // inside its edge line.
                    let on = (rad + 0.5 - d).clamp(0.0, 1.0);
                    let inside = (rad - 0.5 - d).clamp(0.0, 1.0);
                    let p = &mut self.pixels[row + x as usize];
                    *p = blend(*p, edge, ((1.0 - inside) * 255.0) as u32);
                    *p = blend(*p, ground, ((1.0 - on) * 255.0) as u32);
                }
            }
        }
    }

    /// The four `radius`-square corners of `r`, as they are now: to put back
    /// what lies outside a round corner after something square covers it.
    pub fn save_corners(&self, r: Rect, radius: i32) -> Vec<u32> {
        let mut out = Vec::with_capacity((4 * radius * radius).max(0) as usize);
        for (cx, cy) in [(r.x, r.y), (r.x + r.w - radius, r.y), (r.x, r.y + r.h - radius), (r.x + r.w - radius, r.y + r.h - radius)] {
            for y in cy..cy + radius {
                for x in cx..cx + radius {
                    let inside = x >= 0 && y >= 0 && x < self.width && y < self.height;
                    out.push(if inside { self.pixels[(y * self.width + x) as usize] } else { 0 });
                }
            }
        }
        out
    }

    /// What `save_corners` kept, put back outside the round corners of `r`.
    pub fn restore_corners(&mut self, r: Rect, radius: i32, saved: &[u32]) {
        if radius <= 0 || saved.len() < (4 * radius * radius) as usize {
            return;
        }
        let rf = radius as f32;
        let mut i = 0;
        // Each corner's arc centre, relative to its square.
        for (k, (cx, cy)) in [(r.x, r.y), (r.x + r.w - radius, r.y), (r.x, r.y + r.h - radius), (r.x + r.w - radius, r.y + r.h - radius)].into_iter().enumerate() {
            let (ax, ay) = (if k % 2 == 0 { rf } else { 0.0 }, if k < 2 { rf } else { 0.0 });
            for y in 0..radius {
                for x in 0..radius {
                    let (dx, dy) = (x as f32 + 0.5 - ax, y as f32 + 0.5 - ay);
                    let (px, py) = (cx + x, cy + y);
                    if dx * dx + dy * dy > rf * rf && px >= 0 && py >= 0 && px < self.width && py < self.height {
                        self.pixels[(py * self.width + px) as usize] = saved[i];
                    }
                    i += 1;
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
        let inside = |x: i32, y: i32, q: Rect, rad: i32| -> f32 {
            if x < q.x || x >= q.x + q.w || y < q.y || y >= q.y + q.h {
                return 0.0;
            }
            let dx = if x < q.x + rad { (q.x + rad) as f32 - (x as f32 + 0.5) } else if x >= q.x + q.w - rad { (x as f32 + 0.5) - (q.x + q.w - rad) as f32 } else { 0.0 };
            let dy = if y < q.y + rad { (q.y + rad) as f32 - (y as f32 + 0.5) } else if y >= q.y + q.h - rad { (y as f32 + 0.5) - (q.y + q.h - rad) as f32 } else { 0.0 };
            if dx > 0.0 && dy > 0.0 { (rad as f32 + 0.5 - (dx * dx + dy * dy).sqrt()).clamp(0.0, 1.0) } else { 1.0 }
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
                    let a = (inside(x, y, r, orad) - inside(x, y, inner, irad)).clamp(0.0, 1.0);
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

        // Precompute `x -> sx` lookup table once (eliminates W*H divisions & clamps).
        let mut stack_sx = [0i32; 1024];
        let mut heap_sx: Vec<i32> = Vec::new();
        let sx_lut: &mut [i32] = if wu <= stack_sx.len() {
            &mut stack_sx[..wu]
        } else {
            heap_sx.resize(wu, 0);
            &mut heap_sx
        };
        for x in 0..wu {
            sx_lut[x] = (r.x + x as i32 * r.w / width).clamp(0, max_x);
        }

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

        // 1:1 unscaled fast path (no gather or LUT needed).
        if sw == dw && sh == dh {
            let sx0 = (src.0 as i64 + (x0 - dest.x) as i64) as usize;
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

        // Precompute `x -> sx` lookup table on stack (zero heap alloc for <= 4096 px wide).
        let mut stack_sx = [0i32; 4096];
        let mut heap_sx: Vec<i32> = Vec::new();
        let sx_lut: &mut [i32] = if span_w <= stack_sx.len() {
            &mut stack_sx[..span_w]
        } else {
            heap_sx.resize(span_w, 0);
            &mut heap_sx
        };
        let mut valid_w = 0usize;
        for (i, x) in (x0..x1).enumerate() {
            let sx = (src.0 as i64 + (x - dest.x) as i64 * sw / dw) as usize;
            if sx < pw_usize {
                sx_lut[i] = sx as i32;
                valid_w = i + 1;
            } else {
                break;
            }
        }
        if valid_w == 0 {
            return;
        }
        let sx_lut = &sx_lut[..valid_w];

        // Single-pass AVX2 scaled blit path (single AVX2 entry for the entire image,
        // precomputed `vpermd` relative shuffle indices for upscaling, 2x-unrolled).
        #[cfg(target_arch = "x86_64")]
        if valid_w >= 8 && has_avx2() {
            let mut stack_rel = [0i32; 4096];
            let mut heap_rel: Vec<i32> = Vec::new();
            let upscaling = sw <= dw;
            let rel_lut: &[i32] = if upscaling {
                let rel_buf: &mut [i32] = if valid_w <= stack_rel.len() {
                    &mut stack_rel[..valid_w]
                } else {
                    heap_rel.resize(valid_w, 0);
                    &mut heap_rel
                };
                let mut i = 0usize;
                while i + 8 <= valid_w {
                    let b = sx_lut[i];
                    for k in 0..8 {
                        rel_buf[i + k] = sx_lut[i + k] - b;
                    }
                    i += 8;
                }
                rel_buf
            } else {
                &[]
            };
            unsafe {
                picture_scaled_avx2(
                    &mut self.pixels,
                    width,
                    pixels,
                    pw_usize,
                    src,
                    dest,
                    sh,
                    dh,
                    x0,
                    y0,
                    y1,
                    sx_lut,
                    rel_lut,
                    upscaling,
                );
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
    pub fn panel(&mut self, r: Rect, radius: i32, fill: u32, edge: u32) {
        let spread = (radius * 3 / 2).clamp(6, 16);
        for i in (1..=spread).step_by(2) {
            let s = Rect { x: r.x - i, y: r.y - i + spread / 3, w: r.w + 2 * i, h: r.h + 2 * i };
            // Not under the panel itself, which covers it whole.
            self.round_fill_except(s, radius + i, 0x000000, (28 * (spread - i + 1) / spread) as u32, Some((r, radius)));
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

    /// A glyph's coverage laid over the canvas in `color`, its cell's top
    /// left at `(x, y)`, kept inside `clip`.
    pub fn glyph(&mut self, g: &Glyph, x: i32, y: i32, color: u32, clip: Rect) {
        if let Some(px) = &g.color {
            // An emoji: its own colors, laid over by their alpha.
            let (x0, y0, x1, y1) = self.bounds(clip);
            let (gx, gy) = (x + g.left, y + g.top);
            for py in gy.max(y0)..(gy + g.height as i32).min(y1) {
                for qx in gx.max(x0)..(gx + g.width as i32).min(x1) {
                    let s = px[((py - gy) * g.width as i32 + (qx - gx)) as usize];
                    let a = s >> 24;
                    if a > 0 {
                        let p = &mut self.pixels[(py * self.width + qx) as usize];
                        *p = blend(*p, s & 0xFFFFFF, a);
                    }
                }
            }
            return;
        }
        self.coverage_pair(&g.coverage, &g.coverage_lifted, g.width, g.height, x + g.left, y + g.top, color, clip, g.lcd);
    }

    /// Fast pre-blended blit for a glyph known to sit cleanly on a uniform solid
    /// background `bg` (no overlapping neighbor glyph, chip, or color mark).
    /// Bit-for-bit identical to `Canvas::glyph`, avoiding destination reads,
    /// luminance comparisons, and SIMD blending on cache hits (>97% of cells).
    #[allow(clippy::too_many_arguments)]
    #[inline(always)]
    pub fn glyph_solid(&mut self, g: &Glyph, x: i32, y: i32, fg: u32, bg: u32, font_gen: u32, clip: Rect) {
        if g.color.is_some() || g.coverage_lifted.len() != g.coverage.len() {
            self.glyph(g, x, y, fg, clip);
            return;
        }
        let (w, h) = (g.width, g.height);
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
        let cov_ptr = g.coverage.as_ptr() as usize;
        let cov_len = g.coverage.len() as u32;
        let fg_bg = (fg as u64) | ((bg as u64) << 24) | ((g.lcd as u64) << 48);
        let set_idx = solid_glyph_set(cov_ptr, fg_bg);

        let (cache_slab_ptr, offset) = if let Some(ref cache) = self.solid_cache {
            if cache.font_gen == font_gen {
                let set = &cache.sets[set_idx];
                let e0 = set.ways[0];
                if e0.cov_ptr == cov_ptr && e0.fg_bg == fg_bg && e0.cov_len == cov_len {
                    (cache.slab.as_ptr(), e0.offset as usize)
                } else {
                    let e1 = set.ways[1];
                    if e1.cov_ptr == cov_ptr && e1.fg_bg == fg_bg && e1.cov_len == cov_len {
                        (cache.slab.as_ptr(), e1.offset as usize)
                    } else {
                        let off = self.populate_solid_slot(g, fg, bg, fg_bg, cov_ptr, cov_len, font_gen, set_idx);
                        (self.solid_cache.as_ref().unwrap().slab.as_ptr(), off)
                    }
                }
            } else {
                let off = self.populate_solid_slot(g, fg, bg, fg_bg, cov_ptr, cov_len, font_gen, set_idx);
                (self.solid_cache.as_ref().unwrap().slab.as_ptr(), off)
            }
        } else {
            let off = self.populate_solid_slot(g, fg, bg, fg_bg, cov_ptr, cov_len, font_gen, set_idx);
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
    fn populate_solid_slot(&mut self, g: &Glyph, fg: u32, bg: u32, fg_bg: u64, cov_ptr: usize, cov_len: u32, font_gen: u32, set_idx: usize) -> usize {
        let (lin, _) = tables();
        let is_light = if self.last_luma.0 == fg && self.last_luma.1 == bg {
            self.last_luma.3
        } else {
            let tl = if self.last_luma.0 == fg { self.last_luma.2 } else { luminance_fast(lin, fg) };
            let light = tl > luminance_fast(lin, bg);
            self.last_luma = (fg, bg, tl, light);
            light
        };
        let fast_cov = if is_light { &g.coverage_lifted } else { &g.coverage };
        let total = g.width * g.height;
        let cache = self.solid_cache.get_or_insert_with(|| Box::new(SolidGlyphCache::new(font_gen)));
        if cache.font_gen != font_gen || cache.slab.len() + total > SOLID_SLAB_MAX {
            cache.reset(font_gen);
        }
        let offset = cache.slab.len();
        cache.slab.resize(offset + total, bg);
        render_solid_glyph(&mut cache.slab[offset..offset + total], fast_cov, fg, bg, g.lcd);
        let set = &mut cache.sets[set_idx];
        let way = if set.ways[0].cov_ptr == 0 {
            0
        } else if set.ways[1].cov_ptr == 0 {
            1
        } else {
            let w = (set.victim & 1) as usize;
            set.victim ^= 1;
            w
        };
        set.ways[way] = SolidGlyphSlot { cov_ptr, fg_bg, offset: offset as u32, cov_len };
        offset
    }

    /// Grayscale coverage laid on in `color` (used by icons, 1 byte/pixel).
    #[allow(clippy::too_many_arguments)]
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
        if lcd && has_avx2() {
            let width = self.width as usize;
            return unsafe {
                if text_l > 1024.0 {
                    text_str_lcd_avx2::<true>(&mut self.pixels, width, font, text, x, y, color, text_l, lin, lift, bounds)
                } else {
                    text_str_lcd_avx2::<false>(&mut self.pixels, width, font, text, x, y, color, text_l, lin, lift, bounds)
                }
            };
        }
        for c in text.chars() {
            let g = font.glyph(c);
            let m = g.metrics;
            if m.width > 0 && m.height > 0 {
                let (gx, gy) = (x.round() as i32 + m.xmin, y + ascent - (m.height as i32 + m.ymin));
                self.draw_ui_glyph(&g.coverage, &g.lifted, m.width, m.height, gx, gy, color, text_l, lin, lift, bounds, lcd);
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
        if lcd && has_avx2() {
            let width = self.width as usize;
            return unsafe {
                if text_l > 1024.0 {
                    text_chars_lcd_avx2::<true>(&mut self.pixels, width, font, chars, x, y, color, text_l, lin, lift, bounds)
                } else {
                    text_chars_lcd_avx2::<false>(&mut self.pixels, width, font, chars, x, y, color, text_l, lin, lift, bounds)
                }
            };
        }
        for &c in chars {
            let g = font.glyph(c);
            let m = g.metrics;
            if m.width > 0 && m.height > 0 {
                let (gx, gy) = (x.round() as i32 + m.xmin, y + ascent - (m.height as i32 + m.ymin));
                self.draw_ui_glyph(&g.coverage, &g.lifted, m.width, m.height, gx, gy, color, text_l, lin, lift, bounds, lcd);
            }
            x += m.advance_width;
        }
        x.round() as i32
    }

    /// Text cut to `room` pixels wide, with … where it was cut.
    pub fn text_fit(&mut self, font: &mut UiFont, text: &str, x: i32, y: i32, room: i32, color: u32, clip: Rect) -> i32 {
        let mut total = 0.0f32;
        for c in text.chars() {
            total += font.glyph(c).metrics.advance_width;
        }
        if (total.round() as i32) <= room {
            return self.text(font, text, x as f32, y, color, clip);
        }
        let ell_w = font.glyph('…').metrics.advance_width;
        let mut acc = 0.0f32;
        let mut end = 0usize;
        for (idx, c) in text.char_indices() {
            let w = font.glyph(c).metrics.advance_width;
            if ((acc + w + ell_w).round() as i32) > room {
                break;
            }
            acc += w;
            end = idx + c.len_utf8();
        }
        let mut out = String::with_capacity(end + '…'.len_utf8());
        out.push_str(&text[..end]);
        out.push('…');
        self.text(font, &out, x as f32, y, color, clip)
    }
}

/// AVX2 2x-unrolled gather downscaler for `Canvas::snapshot` (16 parallel
/// cache-line loads in flight per iteration to saturate memory-level parallelism).
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
#[allow(clippy::too_many_arguments)]
unsafe fn snapshot_gather_avx2(src_base: *const u32, stride: usize, dst_base: *mut u32, sx_ptr: *const i32, wu: usize, hu: usize, ry: i32, rh: i32, height: i32, max_y: i32) {
    use std::arch::x86_64::*;
    for y in 0..hu {
        let sy = (ry + y as i32 * rh / height).clamp(0, max_y) as usize;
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

/// Single-entry AVX2 `round_fill_except` for translucent fills and panel shadows:
/// eliminates per-row AVX2 entry/`vzeroupper`, handles 16-px, 8-px, AND 4-px
/// spans with RB/G `mulhi_epu16`, and skips corner sqrt on interior shadow strips.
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

    let vinv128 = _mm256_castsi256_si128(vinv);
    let v257_128 = _mm256_castsi256_si128(v257);
    let mask_rb128 = _mm256_castsi256_si128(mask_rb);
    let mask_g128 = _mm256_castsi256_si128(mask_g);
    let vadd_rb128 = _mm256_castsi256_si128(vadd_rb);
    let vadd_g128 = _mm256_castsi256_si128(vadd_g);

    let base_ptr = pixels.as_mut_ptr();
    let blend_span = |row_ptr: *mut u32, a: i32, b: i32| {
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
    };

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
            let left = (r.x + radius).clamp(x0, x1);
            let right = (r.x + r.w - radius).clamp(x0, x1);
            let dy2 = dy * dy;
            for x in (x0..left).chain(right..x1) {
                if cov_y.is_some_and(|(a0, b0)| x >= a0 && x < b0) {
                    continue;
                }
                let dx = if x < r.x + radius { (r.x + radius) as f32 - (x as f32 + 0.5) } else { (x as f32 + 0.5) - (r.x + r.w - radius) as f32 };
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
            (left, right)
        } else {
            (x0, x1)
        };
        match cov_y {
            Some((a0, b0)) => {
                blend_span(row_ptr, left, a0.clamp(left, right));
                blend_span(row_ptr, b0.clamp(left, right), right);
            }
            None => blend_span(row_ptr, left, right),
        }
    }
}

/// Whole-image AVX2 scaled picture blit: enters AVX2 once for all rows, uses
/// branchless 2x-unrolled `vmovdqu + vpermd` when upscaling (`sw <= dw`) and
/// 2x-unrolled `vpgatherdd` when downscaling, plus opaque row-repeat `copy_within`.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
#[allow(clippy::too_many_arguments)]
unsafe fn picture_scaled_avx2(
    dst_pixels: &mut [u32],
    width: usize,
    pixels: &[u32],
    pw_usize: usize,
    src: (u32, u32, u32, u32),
    dest: Rect,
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
            // Compute safe limit where `sx_lut[i] + 8 <= src_len` so `vmovdqu` never reads OOB.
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
                        } else {
                            all_opaque = false;
                            if _mm256_testz_si256(a_bytes, a_bytes) == 0 {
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
/// bit-for-bit identical to `blend(dst, src, alpha)`. Uses parallel dual-port
/// `vpmullw` RB/G split with exact `mulhi_epu16(p, 257)` (zero `packus` and
/// zero output mask since `mulhi_epu16(128, 257) == 0`).
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn blend_blit_rect_avx2(mut d: *mut u32, dst_stride: usize, mut s: *const u32, src_stride: usize, span: usize, rows: usize, alpha: u32) {
    use std::arch::x86_64::*;
    let v128 = _mm256_set1_epi16(128);
    let v257 = _mm256_set1_epi16(257);
    let va = _mm256_set1_epi16(alpha as i16);
    let vinv = _mm256_set1_epi16((255 - alpha) as i16);
    let mask_rb = _mm256_set1_epi16(0x00FF);
    let mask_g = _mm256_set1_epi32(0x0000_00FF);
    for _ in 0..rows {
        let mut i = 0usize;
        while i + 16 <= span {
            let d0 = _mm256_loadu_si256(d.add(i) as *const __m256i);
            let s0 = _mm256_loadu_si256(s.add(i) as *const __m256i);
            let d1 = _mm256_loadu_si256(d.add(i + 8) as *const __m256i);
            let s1 = _mm256_loadu_si256(s.add(i + 8) as *const __m256i);

            let d0_rb = _mm256_and_si256(d0, mask_rb);
            let s0_rb = _mm256_and_si256(s0, mask_rb);
            let d0_g = _mm256_and_si256(_mm256_srli_epi16(d0, 8), mask_g);
            let s0_g = _mm256_and_si256(_mm256_srli_epi16(s0, 8), mask_g);

            let d1_rb = _mm256_and_si256(d1, mask_rb);
            let s1_rb = _mm256_and_si256(s1, mask_rb);
            let d1_g = _mm256_and_si256(_mm256_srli_epi16(d1, 8), mask_g);
            let s1_g = _mm256_and_si256(_mm256_srli_epi16(s1, 8), mask_g);

            let p0_rb = _mm256_add_epi16(_mm256_add_epi16(_mm256_mullo_epi16(s0_rb, va), _mm256_mullo_epi16(d0_rb, vinv)), v128);
            let p0_g = _mm256_add_epi16(_mm256_add_epi16(_mm256_mullo_epi16(s0_g, va), _mm256_mullo_epi16(d0_g, vinv)), v128);
            let p1_rb = _mm256_add_epi16(_mm256_add_epi16(_mm256_mullo_epi16(s1_rb, va), _mm256_mullo_epi16(d1_rb, vinv)), v128);
            let p1_g = _mm256_add_epi16(_mm256_add_epi16(_mm256_mullo_epi16(s1_g, va), _mm256_mullo_epi16(d1_g, vinv)), v128);

            let r0_rb = _mm256_mulhi_epu16(p0_rb, v257);
            let r0_g = _mm256_slli_epi16(_mm256_mulhi_epu16(p0_g, v257), 8);
            let r1_rb = _mm256_mulhi_epu16(p1_rb, v257);
            let r1_g = _mm256_slli_epi16(_mm256_mulhi_epu16(p1_g, v257), 8);

            _mm256_storeu_si256(d.add(i) as *mut __m256i, _mm256_or_si256(r0_rb, r0_g));
            _mm256_storeu_si256(d.add(i + 8) as *mut __m256i, _mm256_or_si256(r1_rb, r1_g));
            i += 16;
        }
        while i + 8 <= span {
            let d0 = _mm256_loadu_si256(d.add(i) as *const __m256i);
            let s0 = _mm256_loadu_si256(s.add(i) as *const __m256i);
            let d0_rb = _mm256_and_si256(d0, mask_rb);
            let s0_rb = _mm256_and_si256(s0, mask_rb);
            let d0_g = _mm256_and_si256(_mm256_srli_epi16(d0, 8), mask_g);
            let s0_g = _mm256_and_si256(_mm256_srli_epi16(s0, 8), mask_g);
            let p0_rb = _mm256_add_epi16(_mm256_add_epi16(_mm256_mullo_epi16(s0_rb, va), _mm256_mullo_epi16(d0_rb, vinv)), v128);
            let p0_g = _mm256_add_epi16(_mm256_add_epi16(_mm256_mullo_epi16(s0_g, va), _mm256_mullo_epi16(d0_g, vinv)), v128);
            let r0_rb = _mm256_mulhi_epu16(p0_rb, v257);
            let r0_g = _mm256_slli_epi16(_mm256_mulhi_epu16(p0_g, v257), 8);
            _mm256_storeu_si256(d.add(i) as *mut __m256i, _mm256_or_si256(r0_rb, r0_g));
            i += 8;
        }
        while i < span {
            *d.add(i) = blend(*d.add(i), *s.add(i), alpha);
            i += 1;
        }
        d = d.add(dst_stride);
        s = s.add(src_stride);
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
        let r_lo = _mm256_srli_epi16(_mm256_add_epi16(p_lo, _mm256_srli_epi16(p_lo, 8)), 8);
        let r_hi = _mm256_srli_epi16(_mm256_add_epi16(p_hi, _mm256_srli_epi16(p_hi, 8)), 8);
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
        let a64 = (cov_ptr.add(i) as *const i64).read_unaligned();
        let a_rep = _mm256_set1_epi64x(a64);
        let a8 = _mm256_shuffle_epi8(a_rep, shuf_lo);
        let a_lo = _mm256_unpacklo_epi8(a8, zero);
        let a_hi = _mm256_unpackhi_epi8(a8, zero);
        let p_lo = _mm256_add_epi16(vbase, _mm256_mullo_epi16(vdiff, a_lo));
        let p_hi = _mm256_add_epi16(vbase, _mm256_mullo_epi16(vdiff, a_hi));
        let r_lo = _mm256_srli_epi16(_mm256_add_epi16(p_lo, _mm256_srli_epi16(p_lo, 8)), 8);
        let r_hi = _mm256_srli_epi16(_mm256_add_epi16(p_hi, _mm256_srli_epi16(p_hi, 8)), 8);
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
                    let raw0 = std::ptr::read_unaligned(base_fcov.add(row_off) as *const i64);
                    let raw1 = std::ptr::read_unaligned(base_fcov.add(row_off + w) as *const i64);
                    let c0 = _mm256_shuffle_epi8(_mm256_set1_epi64x(raw0), shuf_lo);
                    let c1 = _mm256_shuffle_epi8(_mm256_set1_epi64x(raw1), shuf_lo);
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
        // `9..=16` px wide grayscale glyph (4K HiDPI): 1 full + 1 masked 8-px vector.
        let lane_mask = _mm256_loadu_si256(LANE_MASKS[count - 8].as_ptr() as *const __m256i);
        let mut dst_ptr = base_dst.add((c.y + c.gy0 as i32) as usize * width + x_off);
        let mut row_off = c.gy0 * w + gx0;
        for _ in c.gy0..c.gy1 {
            let d0 = _mm256_loadu_si256(dst_ptr as *const __m256i);
            let d1 = _mm256_loadu_si256(dst_ptr.add(8) as *const __m256i);
            let u_diff = _mm256_or_si256(_mm256_xor_si256(d0, vbg0), _mm256_and_si256(_mm256_xor_si256(d1, vbg0), lane_mask));
            if _mm256_testz_si256(u_diff, u_diff) != 0 {
                let raw0 = std::ptr::read_unaligned(base_fcov.add(row_off) as *const i64);
                let raw1 = std::ptr::read_unaligned(base_fcov.add(row_off + 8) as *const i64);
                let c0 = _mm256_shuffle_epi8(_mm256_set1_epi64x(raw0), shuf_lo);
                let c1 = _mm256_shuffle_epi8(_mm256_set1_epi64x(raw1), shuf_lo);
                let r0_lo = _mm256_mulhi_epu16(_mm256_add_epi16(_mm256_mullo_epi16(vdiff, _mm256_unpacklo_epi8(c0, zero)), vbase), v257);
                let r0_hi = _mm256_mulhi_epu16(_mm256_add_epi16(_mm256_mullo_epi16(vdiff, _mm256_unpackhi_epi8(c0, zero)), vbase), v257);
                let r1_lo = _mm256_mulhi_epu16(_mm256_add_epi16(_mm256_mullo_epi16(vdiff, _mm256_unpacklo_epi8(c1, zero)), vbase), v257);
                let r1_hi = _mm256_mulhi_epu16(_mm256_add_epi16(_mm256_mullo_epi16(vdiff, _mm256_unpackhi_epi8(c1, zero)), vbase), v257);
                _mm256_storeu_si256(dst_ptr as *mut __m256i, _mm256_packus_epi16(r0_lo, r0_hi));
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
                let raw8 = std::ptr::read_unaligned(fcov_ptr.add(i) as *const u64);
                if raw8 != 0 {
                    let c8 = _mm256_shuffle_epi8(_mm256_set1_epi64x(raw8 as i64), shuf_lo);
                    let a_lo = _mm256_unpacklo_epi8(c8, zero);
                    let a_hi = _mm256_unpackhi_epi8(c8, zero);
                    let p_lo = _mm256_add_epi16(_mm256_mullo_epi16(vdiff, a_lo), vbase);
                    let p_hi = _mm256_add_epi16(_mm256_mullo_epi16(vdiff, a_hi), vbase);
                    let r_lo = _mm256_mulhi_epu16(p_lo, v257);
                    let r_hi = _mm256_mulhi_epu16(p_hi, v257);
                    let out = _mm256_packus_epi16(r_lo, r_hi);
                    _mm256_storeu_si256(dst_ptr.add(i) as *mut __m256i, out);
                }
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

/// sRGB to linear light, 0 to 4095, and back: text is laid over its
/// ground in linear light, as browsers and VS Code draw it, so light text
/// on a dark ground keeps the weight its font gives it.
fn tables() -> &'static ([u16; 256], [u8; 4096]) {
    static T: std::sync::OnceLock<([u16; 256], [u8; 4096])> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        let to_lin = |c: f64| if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) };
        let to_srgb = |l: f64| if l <= 0.0031308 { l * 12.92 } else { 1.055 * l.powf(1.0 / 2.4) - 0.055 };
        let mut lin = [0u16; 256];
        for (i, v) in lin.iter_mut().enumerate() {
            *v = (to_lin(i as f64 / 255.0) * 4095.0).round() as u16;
        }
        let mut srgb = [0u8; 4096];
        for (i, v) in srgb.iter_mut().enumerate() {
            *v = (to_srgb(i as f64 / 4095.0) * 255.0).round() as u8;
        }
        (lin, srgb)
    })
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
    let slot = (((key.wrapping_mul(0x9E37_79B9_7F4A_7C15)) >> 58) as usize) & 63;
    thread_local! {
        static CACHE: std::cell::UnsafeCell<[(u64, u32, u32); 64]> = const { std::cell::UnsafeCell::new([(u64::MAX, 0, 0); 64]) };
    }
    let hit = CACHE.with(|c| {
        // SAFETY: thread-local, non-reentrant single-slot read (avoids copying the 1 KB table).
        let e = unsafe { (*c.get())[slot] };
        if e.0 == fg_bg && e.1 == min_bits { Some(e.2) } else { None }
    });
    if let Some(res) = hit {
        return res;
    }
    let (lin, _) = tables();
    const OFFSET: f32 = 0.05 * 4095.0;
    let lf = luminance_fast(lin, fg);
    let lb = luminance_fast(lin, bg);
    let res = if (lf.max(lb) + OFFSET) / (lf.min(lb) + OFFSET) >= min {
        fg
    } else {
        let toward = if lb > 0.5 * 4095.0 { 0x000000 } else { 0xFFFFFF };
        let mut share = 16;
        let mut out = toward;
        while share < 256 {
            let c = blend(fg, toward, share);
            let lc = luminance_fast(lin, c);
            if (lc.max(lb) + OFFSET) / (lc.min(lb) + OFFSET) >= min {
                out = c;
                break;
            }
            share += 16;
        }
        out
    };
    CACHE.with(|c| {
        // SAFETY: thread-local, non-reentrant single-slot write.
        unsafe { (*c.get())[slot] = (fg_bg, min_bits, res) };
    });
    res
}

/// Pre-apply the text lift LUT to a coverage buffer once at rasterization time.
pub fn apply_text_lift(cov: &[u8]) -> Vec<u8> {
    let lift = text_lift();
    cov.iter().map(|&v| lift[v as usize]).collect()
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
    pub const ARROW_RIGHT: char = '\u{e04d}';
    pub const SIDEBAR: char = '\u{e300}';
    pub const PLUS: char = '\u{e301}';
    pub const MONITOR: char = '\u{e302}';
    pub const SERVER: char = '\u{e303}';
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
            "claude" => PROG_CLAUDE,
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

/// An icon's mask at `size` pixels square: its letter drawn to fill the
/// square, as Solar's 24 fill theirs, kept once made.
fn icon_mask(icon: char, size: usize) -> std::rc::Rc<Vec<u8>> {
    thread_local! {
        static FONT: Option<fontdue::Font> = fontdue::Font::from_bytes(&include_bytes!("../assets/solar.ttf")[..], fontdue::FontSettings::default()).ok();
        static MADE: std::cell::RefCell<std::collections::HashMap<(char, usize), std::rc::Rc<Vec<u8>>>> = Default::default();
    }
    if let Some(m) = MADE.with(|m| m.borrow().get(&(icon, size)).cloned()) {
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
    let m = std::rc::Rc::new(out);
    MADE.with(|made| made.borrow_mut().insert((icon, size), m.clone()));
    m
}

impl Canvas {
    /// One of jot's icons, `size` pixels square, its top left at x, y,
    /// in `color`.
    #[allow(clippy::too_many_arguments)]
    pub fn icon(&mut self, icon: char, size: i32, x: i32, y: i32, color: u32, clip: crate::layout::Rect) {
        let size = size.max(1) as usize;
        let mask = icon_mask(icon, size);
        self.coverage(&mask, size, size, x, y, color, clip, false);
    }

    /// An icon in a gradient, `top` down to `bottom`, with `sheen` a white
    /// light across its top half ("Glass" on the "jot: refresh, with Rex"
    /// canvas): drawn a row at a time, each row its own color.
    #[allow(clippy::too_many_arguments)]
    pub fn icon_gradient(&mut self, icon: char, size: i32, x: i32, y: i32, top: u32, bottom: u32, sheen: bool, clip: crate::layout::Rect) {
        let n = size.max(1) as usize;
        let mask = icon_mask(icon, n);
        for row in 0..size.max(1) {
            let t = (row as f32 + 0.5) / size.max(1) as f32;
            let mut color = blend(top, bottom, (t * 255.0) as u32);
            if sheen {
                let a = if t < 0.48 { 0.38 - 0.30 * t / 0.48 } else if t < 0.52 { 0.08 * (0.52 - t) / 0.04 } else { 0.0 };
                color = blend(color, 0xFFFFFF, (a * 255.0) as u32);
            }
            let ry = y + row;
            if ry < clip.y || ry >= clip.y + clip.h {
                continue;
            }
            self.coverage(&mask, n, n, x, y, color, crate::layout::Rect { x: clip.x, y: ry, w: clip.w, h: 1 }, false);
        }
    }

    /// An icon `size` pixels square in the middle of a button.
    pub fn icon_in(&mut self, icon: char, button: crate::layout::Rect, size: i32, color: u32) {
        self.icon(icon, size, button.x + (button.w - size) / 2, button.y + (button.h - size) / 2, color, button);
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
        use super::{apply_text_lift, Canvas};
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
            let coverage_lifted = apply_text_lift(&cov);
            let g = Glyph { left: 1, top: 2, width: w, height: h, coverage: cov, coverage_lifted, lcd, color: None };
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
                    let (gx, gy) = (x.round() as i32 + m.xmin, y + ascent - (m.height as i32 + m.ymin));
                    for row in 0..m.height {
                        let py = gy + row as i32;
                        if py < 0 || py >= canvas.height {
                            continue;
                        }
                        for col in 0..m.width {
                            let px = gx + col as i32;
                            if px < 0 || px >= canvas.width {
                                continue;
                            }
                            let o = (row * m.width + col) * 4;
                            let (ab, ag, ar) = (g.coverage[o], g.coverage[o + 1], g.coverage[o + 2]);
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
}
