//! The window's pixels, kept between frames so a frame only draws what
//! changed: 0x00RRGGBB, a row after another. Drawing can be kept inside a
//! rectangle, as a page that scrolls is.

use crate::font::{Glyph, UiFont};
use crate::layout::Rect;

const SOLID_CACHE_SIZE: usize = 2048;
const SOLID_CACHE_MASK: usize = SOLID_CACHE_SIZE - 1;

#[derive(Default)]
struct SolidGlyphEntry {
    cov_ptr: usize,
    cov_len: usize,
    fg: u32,
    bg: u32,
    font_gen: u32,
    lcd: bool,
    pixels: Vec<u32>,
}

#[inline(always)]
fn solid_glyph_slot(cov_ptr: usize, fg: u32, bg: u32, font_gen: u32, lcd: bool) -> usize {
    let mut h = (cov_ptr as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    h ^= ((fg as u64) << 24) ^ (bg as u64) ^ ((font_gen as u64) << 48) ^ (lcd as u64);
    h ^= h >> 33;
    h = h.wrapping_mul(0xFF51_AFD7_ED55_8CCD);
    ((h >> 32) as usize) & SOLID_CACHE_MASK
}

pub struct Canvas {
    pub pixels: Vec<u32>,
    pub width: i32,
    pub height: i32,
    /// Nothing is drawn outside this, when set.
    pub clip: Option<Rect>,
    /// Last `(fg, bg, text_l, is_light)` luminance check cached across adjacent glyphs.
    last_luma: (u32, u32, f32, bool),
    /// Direct-mapped cache of pre-blended solid-background terminal glyphs.
    solid_cache: Option<Box<[SolidGlyphEntry]>>,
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
    let zero = _mm256_setzero_si256();
    let vsrc = _mm256_set1_epi32((color & 0x00FF_FFFF) as i32);
    let vsrc16 = _mm256_unpacklo_epi8(vsrc, zero);
    let va = _mm256_set1_epi16(alpha as i16);
    let vinv = _mm256_set1_epi16((255 - alpha) as i16);
    let v128 = _mm256_set1_epi16(128);
    let vsrc_mul_a = _mm256_add_epi16(_mm256_mullo_epi16(vsrc16, va), v128);
    let len = dst.len();
    let ptr = dst.as_mut_ptr();
    let mut i = 0usize;
    while i + 8 <= len {
        let d8 = _mm256_loadu_si256(ptr.add(i) as *const __m256i);
        let d_lo = _mm256_unpacklo_epi8(d8, zero);
        let d_hi = _mm256_unpackhi_epi8(d8, zero);
        let p_lo = _mm256_add_epi16(vsrc_mul_a, _mm256_mullo_epi16(d_lo, vinv));
        let p_hi = _mm256_add_epi16(vsrc_mul_a, _mm256_mullo_epi16(d_hi, vinv));
        let r_lo = _mm256_srli_epi16(_mm256_add_epi16(p_lo, _mm256_srli_epi16(p_lo, 8)), 8);
        let r_hi = _mm256_srli_epi16(_mm256_add_epi16(p_hi, _mm256_srli_epi16(p_hi, 8)), 8);
        let out = _mm256_packus_epi16(r_lo, r_hi);
        _mm256_storeu_si256(ptr.add(i) as *mut __m256i, out);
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
        (x0, y0, x1, y1)
    }

    pub fn fill(&mut self, r: Rect, color: u32) {
        let (x0, y0, x1, y1) = self.bounds(r);
        if x0 >= x1 {
            return;
        }
        for y in y0..y1 {
            let row = (y * self.width) as usize;
            self.pixels[row + x0 as usize..row + x1 as usize].fill(color);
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
            for x in (x0..left).chain(right..x1) {
                let dx = if x < r.x + radius { (r.x + radius) as f32 - (x as f32 + 0.5) } else { (x as f32 + 0.5) - (r.x + r.w - radius) as f32 };
                let cover = if dx > 0.0 { (rad + 0.5 - (dx * dx + dy * dy).sqrt()).clamp(0.0, 1.0) } else { 1.0 };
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
        let mut out = Vec::with_capacity((width * height) as usize);
        for y in 0..height {
            let sy = (r.y + y * r.h / height).clamp(0, self.height - 1);
            for x in 0..width {
                let sx = (r.x + x * r.w / width).clamp(0, self.width - 1);
                out.push(self.pixels[(sy * self.width + sx) as usize]);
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
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let (sw, sh) = (src.2.max(1) as i64, src.3.max(1) as i64);
        let (dw, dh) = (dest.w.max(1) as i64, dest.h.max(1) as i64);
        // Precompute x->sx lookup table once per call (eliminates W*H 64-bit divisions).
        let span_w = (x1 - x0) as usize;
        let mut sx_lut: Vec<usize> = Vec::with_capacity(span_w);
        for x in x0..x1 {
            sx_lut.push((src.0 as i64 + (x - dest.x) as i64 * sw / dw) as usize);
        }
        let pw_usize = pw as usize;
        for y in y0..y1 {
            let sy = (src.1 as i64 + (y - dest.y) as i64 * sh / dh) as usize;
            let srow = sy * pw_usize;
            if srow >= pixels.len() {
                continue;
            }
            let src_slice = &pixels[srow..pixels.len().min(srow + pw_usize)];
            let drow = (y * self.width + x0) as usize;
            let dst_slice = &mut self.pixels[drow..drow + span_w];
            for (dst, &sx) in dst_slice.iter_mut().zip(&sx_lut) {
                if sx >= src_slice.len() {
                    continue;
                }
                let s = src_slice[sx];
                let a = s >> 24;
                if a >= 255 {
                    *dst = s & 0xFFFFFF;
                } else if a > 0 {
                    *dst = blend(*dst, s & 0xFFFFFF, a);
                }
            }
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
        self.round_fill(r, radius, edge, 255);
        self.round_fill(Rect { x: r.x + 1, y: r.y + 1, w: r.w - 2, h: r.h - 2 }, radius - 1, fill, 255);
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
        let gy0 = (cy0 - gy).max(0) as usize;
        let gy1 = (cy1 - gy).min(h as i32).max(0) as usize;
        let gx0 = (cx0 - gx).max(0) as usize;
        let gx1 = (cx1 - gx).min(w as i32).max(0) as usize;
        if gy0 >= gy1 || gx0 >= gx1 {
            return;
        }
        let fg = fg & 0x00FF_FFFF;
        let bg = bg & 0x00FF_FFFF;
        let cov_ptr = g.coverage.as_ptr() as usize;
        let cov_len = g.coverage.len();
        let slot = solid_glyph_slot(cov_ptr, fg, bg, font_gen, g.lcd);
        let cache = self.solid_cache.get_or_insert_with(|| (0..SOLID_CACHE_SIZE).map(|_| SolidGlyphEntry::default()).collect::<Vec<_>>().into_boxed_slice());
        let entry = &mut cache[slot];
        if entry.cov_ptr != cov_ptr || entry.cov_len != cov_len || entry.fg != fg || entry.bg != bg || entry.font_gen != font_gen || entry.lcd != g.lcd {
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
            let total = w * h;
            entry.pixels.resize(total, bg);
            render_solid_glyph(&mut entry.pixels, fast_cov, fg, bg, g.lcd);
            entry.cov_ptr = cov_ptr;
            entry.cov_len = cov_len;
            entry.fg = fg;
            entry.bg = bg;
            entry.font_gen = font_gen;
            entry.lcd = g.lcd;
        }
        let width = self.width as usize;
        let span = gx1 - gx0;
        let src_ptr = entry.pixels.as_ptr();
        let dst_ptr = self.pixels.as_mut_ptr();
        let rows = gy1 - gy0;
        // SAFETY: `gy0..gy1` is clamped within `[0, h)` and `[cy0 - gy, cy1 - gy)`,
        // and `gx0..gx1` is clamped within `[0, w)` and `[cx0 - gx, cx1 - gx)`,
        // where `cx0..cx1` and `cy0..cy1` are within `[0, self.width]` and `[0, self.height]`.
        unsafe {
            let mut d = dst_ptr.add((gy + gy0 as i32) as usize * width + (gx + gx0 as i32) as usize);
            let mut s = src_ptr.add(gy0 * w + gx0);
            for _ in 0..rows {
                std::ptr::copy_nonoverlapping(s, d, span);
                d = d.add(width);
                s = s.add(w);
            }
        }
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
        let bg0 = self.pixels[(y + gy0 as i32) as usize * width + (x + gx0 as i32) as usize];
        let (text_l, is_light0) = if self.last_luma.0 == color && self.last_luma.1 == bg0 {
            (self.last_luma.2, self.last_luma.3)
        } else {
            let tl = if self.last_luma.0 == color { self.last_luma.2 } else { luminance_fast(lin, color) };
            let light = tl > luminance_fast(lin, bg0);
            self.last_luma = (color, bg0, tl, light);
            (tl, light)
        };
        let lift = text_lift_fast();
        self.coverage_clipped(cov, cov_lifted, w, x, y, gx0, gy0, gy1, gx1 - gx0, color, bg0, is_light0, text_l, lin, lift, lcd);
    }

    #[allow(clippy::too_many_arguments)]
    fn coverage_precomputed_bounds(
        &mut self,
        cov: &[u8],
        cov_lifted: &[u8],
        w: usize,
        h: usize,
        x: i32,
        y: i32,
        color: u32,
        text_l: f32,
        lin: &[u16; 256],
        lift: &[u8; 256],
        (cx0, cy0, cx1, cy1): (i32, i32, i32, i32),
        lcd: bool,
    ) {
        if w == 0 || h == 0 {
            return;
        }
        let gy0 = (cy0 - y).max(0) as usize;
        let gy1 = (cy1 - y).min(h as i32).max(0) as usize;
        let gx0 = (cx0 - x).max(0) as usize;
        let gx1 = (cx1 - x).min(w as i32).max(0) as usize;
        if gy0 >= gy1 || gx0 >= gx1 {
            return;
        }
        let width = self.width as usize;
        let bg0 = self.pixels[(y + gy0 as i32) as usize * width + (x + gx0 as i32) as usize];
        let is_light0 = if self.last_luma.0 == color && self.last_luma.1 == bg0 {
            self.last_luma.3
        } else {
            let light = text_l > luminance_fast(lin, bg0);
            self.last_luma = (color, bg0, text_l, light);
            light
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
        if have_lifted && count >= 4 && has_avx2() {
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
                if lcd {
                    blend_lcd_avx2(&mut self.pixels, cov, fast_cov, &ctx);
                } else {
                    blend_gray_avx2(&mut self.pixels, cov, fast_cov, &ctx);
                }
            }
            return;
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
        for c in text.chars() {
            let g = font.glyph(c);
            let m = g.metrics;
            if m.width > 0 && m.height > 0 {
                let (gx, gy) = (x.round() as i32 + m.xmin, y + ascent - (m.height as i32 + m.ymin));
                self.coverage_precomputed_bounds(&g.coverage, &g.lifted, m.width, m.height, gx, gy, color, text_l, lin, lift, bounds, lcd);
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
        for &c in chars {
            let g = font.glyph(c);
            let m = g.metrics;
            if m.width > 0 && m.height > 0 {
                let (gx, gy) = (x.round() as i32 + m.xmin, y + ascent - (m.height as i32 + m.ymin));
                self.coverage_precomputed_bounds(&g.coverage, &g.lifted, m.width, m.height, gx, gy, color, text_l, lin, lift, bounds, lcd);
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
unsafe fn blend_lcd_avx2(pixels: &mut [u32], cov: &[u8], fast_cov: &[u8], c: &AvxGlyphCtx<'_>) {
    use std::arch::x86_64::*;
    let zero = _mm256_setzero_si256();
    let v255 = _mm256_set1_epi16(255);
    let v128 = _mm256_set1_epi16(128);
    let vsrc = _mm256_set1_epi32(c.color as i32);
    let vsrc16 = _mm256_unpacklo_epi8(vsrc, zero);
    let vbg0 = _mm256_set1_epi32(c.bg0 as i32);
    let vbg16 = _mm256_unpacklo_epi8(vbg0, zero);
    let vbg0_128 = _mm_set1_epi32(c.bg0 as i32);
    // Algebraic simplification: s*a + d*(255 - a) + 128 == (s - d)*a + (255*d + 128) (mod 65536).
    // Cuts 2 multiplies + 1 sub per vector down to 1 multiply + 1 add!
    let vdiff = _mm256_sub_epi16(vsrc16, vbg16);
    let vbase = _mm256_add_epi16(_mm256_mullo_epi16(vbg16, v255), v128);
    let (sr, sg, sb) = ((c.color >> 16) & 0xFF, (c.color >> 8) & 0xFF, c.color & 0xFF);
    let mut ground = (c.bg0, c.is_light0);

    let base_dst = pixels.as_mut_ptr();
    let base_fcov = fast_cov.as_ptr();
    let base_rcov = cov.as_ptr();
    let count = c.count;
    let w = c.w;
    let gx0 = c.gx0;
    let width = c.width;
    let x_off = (c.x + gx0 as i32) as usize;

    for gy in c.gy0..c.gy1 {
        let dst_ptr = base_dst.add((c.y + gy as i32) as usize * width + x_off);
        let row_off = (gy * w + gx0) * 4;
        let fcov_ptr = base_fcov.add(row_off);
        let rcov_ptr = base_rcov.add(row_off);
        let mut i = 0usize;

        while i + 8 <= count {
            let d8 = _mm256_loadu_si256(dst_ptr.add(i) as *const __m256i);
            let same = _mm256_movemask_epi8(_mm256_cmpeq_epi32(d8, vbg0)) == -1;
            if same {
                let c8 = _mm256_loadu_si256(fcov_ptr.add(i * 4) as *const __m256i);
                if _mm256_testz_si256(c8, c8) == 0 {
                    let a_lo = _mm256_unpacklo_epi8(c8, zero);
                    let a_hi = _mm256_unpackhi_epi8(c8, zero);
                    let p_lo = _mm256_add_epi16(_mm256_mullo_epi16(vdiff, a_lo), vbase);
                    let p_hi = _mm256_add_epi16(_mm256_mullo_epi16(vdiff, a_hi), vbase);
                    let r_lo = _mm256_srli_epi16(_mm256_add_epi16(p_lo, _mm256_srli_epi16(p_lo, 8)), 8);
                    let r_hi = _mm256_srli_epi16(_mm256_add_epi16(p_hi, _mm256_srli_epi16(p_hi, 8)), 8);
                    let out = _mm256_packus_epi16(r_lo, r_hi);
                    _mm256_storeu_si256(dst_ptr.add(i) as *mut __m256i, out);
                }
                i += 8;
                continue;
            }
            for k in 0..8 {
                let o = (i + k) * 4;
                let (ab, ag, ar) = (*rcov_ptr.add(o), *rcov_ptr.add(o + 1), *rcov_ptr.add(o + 2));
                if (ab | ag | ar) == 0 {
                    continue;
                }
                let p = dst_ptr.add(i + k);
                if (ab & ag & ar) == 255 {
                    *p = c.color;
                    continue;
                }
                let d = *p;
                if ground.0 != d {
                    ground = (d, c.text_l > luminance_fast(c.lin, d));
                }
                let (kb, kg, kr) = if ground.1 {
                    (c.lift[ab as usize] as u32, c.lift[ag as usize] as u32, c.lift[ar as usize] as u32)
                } else {
                    (ab as u32, ag as u32, ar as u32)
                };
                let r = div255(sr * kr + ((d >> 16) & 0xFF) * (255 - kr));
                let g = div255(sg * kg + ((d >> 8) & 0xFF) * (255 - kg));
                let b = div255(sb * kb + (d & 0xFF) * (255 - kb));
                *p = (r << 16) | (g << 8) | b;
            }
            i += 8;
        }

        if i + 4 <= count {
            let d4 = _mm_loadu_si128(dst_ptr.add(i) as *const __m128i);
            let same = _mm_movemask_epi8(_mm_cmpeq_epi32(d4, vbg0_128)) == 0xFFFF;
            if same {
                let c4 = _mm_loadu_si128(fcov_ptr.add(i * 4) as *const __m128i);
                if _mm_testz_si128(c4, c4) == 0 {
                    let a16 = _mm256_cvtepu8_epi16(c4);
                    let p = _mm256_add_epi16(_mm256_mullo_epi16(vdiff, a16), vbase);
                    let r = _mm256_srli_epi16(_mm256_add_epi16(p, _mm256_srli_epi16(p, 8)), 8);
                    let lo = _mm256_castsi256_si128(r);
                    let hi = _mm256_extracti128_si256(r, 1);
                    _mm_storeu_si128(dst_ptr.add(i) as *mut __m128i, _mm_packus_epi16(lo, hi));
                }
                i += 4;
            }
        }

        while i < count {
            let o = i * 4;
            let (ab, ag, ar) = (*rcov_ptr.add(o), *rcov_ptr.add(o + 1), *rcov_ptr.add(o + 2));
            if (ab | ag | ar) != 0 {
                let p = dst_ptr.add(i);
                if (ab & ag & ar) == 255 {
                    *p = c.color;
                } else {
                    let d = *p;
                    if ground.0 != d {
                        ground = (d, c.text_l > luminance_fast(c.lin, d));
                    }
                    let (kb, kg, kr) = if ground.1 {
                        (c.lift[ab as usize] as u32, c.lift[ag as usize] as u32, c.lift[ar as usize] as u32)
                    } else {
                        (ab as u32, ag as u32, ar as u32)
                    };
                    let r = div255(sr * kr + ((d >> 16) & 0xFF) * (255 - kr));
                    let g = div255(sg * kg + ((d >> 8) & 0xFF) * (255 - kg));
                    let b = div255(sb * kb + (d & 0xFF) * (255 - kb));
                    *p = (r << 16) | (g << 8) | b;
                }
            }
            i += 1;
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn blend_gray_avx2(pixels: &mut [u32], cov: &[u8], fast_cov: &[u8], c: &AvxGlyphCtx<'_>) {
    use std::arch::x86_64::*;
    let zero = _mm256_setzero_si256();
    let v255 = _mm256_set1_epi16(255);
    let v128 = _mm256_set1_epi16(128);
    let vsrc = _mm256_set1_epi32(c.color as i32);
    let vsrc16 = _mm256_unpacklo_epi8(vsrc, zero);
    let vbg0 = _mm256_set1_epi32(c.bg0 as i32);
    let vbg16 = _mm256_unpacklo_epi8(vbg0, zero);
    let vbg0_128 = _mm_set1_epi32(c.bg0 as i32);
    let vdiff = _mm256_sub_epi16(vsrc16, vbg16);
    let vbase = _mm256_add_epi16(_mm256_mullo_epi16(vbg16, v255), v128);
    let shuf_gray_128 = _mm_setr_epi8(0, 0, 0, -1, 1, 1, 1, -1, 2, 2, 2, -1, 3, 3, 3, -1);
    let shuf_gray_256 = _mm256_broadcastsi128_si256(shuf_gray_128);
    let mut ground = (c.bg0, c.is_light0);

    let base_dst = pixels.as_mut_ptr();
    let base_fcov = fast_cov.as_ptr();
    let base_rcov = cov.as_ptr();
    let count = c.count;
    let w = c.w;
    let gx0 = c.gx0;
    let width = c.width;
    let x_off = (c.x + gx0 as i32) as usize;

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
                    let lo = _mm_cvtsi32_si128(raw8 as i32);
                    let hi = _mm_cvtsi32_si128((raw8 >> 32) as i32);
                    let c8 = _mm256_shuffle_epi8(_mm256_set_m128i(hi, lo), shuf_gray_256);
                    let a_lo = _mm256_unpacklo_epi8(c8, zero);
                    let a_hi = _mm256_unpackhi_epi8(c8, zero);
                    let p_lo = _mm256_add_epi16(_mm256_mullo_epi16(vdiff, a_lo), vbase);
                    let p_hi = _mm256_add_epi16(_mm256_mullo_epi16(vdiff, a_hi), vbase);
                    let r_lo = _mm256_srli_epi16(_mm256_add_epi16(p_lo, _mm256_srli_epi16(p_lo, 8)), 8);
                    let r_hi = _mm256_srli_epi16(_mm256_add_epi16(p_hi, _mm256_srli_epi16(p_hi, 8)), 8);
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
                    let r = _mm256_srli_epi16(_mm256_add_epi16(p, _mm256_srli_epi16(p, 8)), 8);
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
pub fn readable(fg: u32, bg: u32, min: f32) -> u32 {
    if min <= 1.0 || contrast(fg, bg) >= min {
        return fg;
    }
    let toward = if luminance(bg) > 0.5 { 0x000000 } else { 0xFFFFFF };
    let mut share = 16;
    while share < 256 {
        let c = blend(fg, toward, share);
        if contrast(c, bg) >= min {
            return c;
        }
        share += 16;
    }
    toward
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
}
