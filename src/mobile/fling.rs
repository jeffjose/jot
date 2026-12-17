//! A flick, as Android's (the user, 2026-12-16: "is it the same curve as
//! android native?"). Its speed is taken as VelocityTracker takes it, over
//! the finger's last 100 ms; how far and how long it glides is
//! OverScroller's spline (frameworks/base OverScroller.SplineOverScroller),
//! with Android's constants: ViewConfiguration's scroll friction 0.015,
//! the deceleration rate ln(0.78)/ln(0.9), gravity, the screen's density;
//! fast flicks go far and long, slow ones short; flicks under 50 dp/s are
//! none, over 8000 dp/s are held there.

use super::*;
use std::sync::OnceLock;

const INFLEXION: f32 = 0.35;
const START_TENSION: f32 = 0.5;
const END_TENSION: f32 = 1.0;
const SAMPLES: usize = 100;
const SCROLL_FRICTION: f32 = 0.015;
const MIN_FLING_DP: f32 = 50.0;
const MAX_FLING_DP: f32 = 8000.0;

/// OverScroller's SPLINE_POSITION: how far along (0 to 1) a fling is at a
/// time through it (0 to 1), in 100 steps.
fn spline() -> &'static [f32; SAMPLES + 1] {
    static TABLE: OnceLock<[f32; SAMPLES + 1]> = OnceLock::new();
    TABLE.get_or_init(|| {
        let p1 = START_TENSION * INFLEXION;
        let p2 = 1.0 - END_TENSION * (1.0 - INFLEXION);
        let mut out = [0.0f32; SAMPLES + 1];
        let mut x_min = 0.0f32;
        for (i, slot) in out.iter_mut().enumerate().take(SAMPLES) {
            let alpha = i as f32 / SAMPLES as f32;
            let mut x_max = 1.0f32;
            let (mut x, mut coef);
            loop {
                x = x_min + (x_max - x_min) / 2.0;
                coef = 3.0 * x * (1.0 - x);
                let tx = coef * ((1.0 - x) * p1 + x * p2) + x * x * x;
                if (tx - alpha).abs() < 1e-5 {
                    break;
                }
                if tx > alpha {
                    x_max = x;
                } else {
                    x_min = x;
                }
            }
            *slot = coef * ((1.0 - x) * START_TENSION + x) + x * x * x;
        }
        out[SAMPLES] = 1.0;
        out
    })
}

/// Along the spline at `u` (0 to 1).
#[inline]
fn along(u: f32) -> f32 {
    let t = spline();
    let f = u.clamp(0.0, 1.0) * SAMPLES as f32;
    let i = (f as usize).min(SAMPLES - 1);
    let frac = f - i as f32;
    t[i] + frac * (t[i + 1] - t[i])
}

/// A flick going on: begun when, for how long, how far (pixels, signed:
/// positive shows what is below), and how far it has gone.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Flick {
    pub at: Instant,
    pub secs: f32,
    pub dist: f32,
    pub done: f32,
}

impl Flick {
    /// The flick a speed (pixels a second) makes on a screen of `scale`
    /// (pixels a dp), as OverScroller.fling does; none under the least.
    pub fn new(v: f32, scale: f32) -> Option<Flick> {
        let v = v.clamp(-MAX_FLING_DP * scale, MAX_FLING_DP * scale);
        if v.abs() < MIN_FLING_DP * scale {
            return None;
        }
        // ln(0.78) / ln(0.9)
        const DECEL: f32 = 2.358_201_7;
        const DECEL_MINUS_1_INV: f32 = 1.0 / (DECEL - 1.0);
        const DECEL_RATIO: f32 = DECEL / (DECEL - 1.0);
        let ppi = 160.0 * scale;
        let physical = 9.806_65 * 39.37 * ppi * 0.84;
        let c = SCROLL_FRICTION * physical;
        let l = (INFLEXION * v.abs() / c).ln();
        let secs = (l * DECEL_MINUS_1_INV).exp();
        let dist = c * (DECEL_RATIO * l).exp();
        Some(Flick { at: Instant::now(), secs, dist: dist * v.signum(), done: 0.0 })
    }

    /// How many pixels further since last asked; None once it is over.
    pub fn step(&mut self) -> Option<f32> {
        let u = self.at.elapsed().as_secs_f32() / self.secs.max(0.001);
        let now = self.dist * along(u);
        let d = now - self.done;
        self.done = now;
        (u < 1.0).then_some(d)
    }
}

impl Mobile {
    /// A finger's place, kept for its speed at the end (the last 100 ms).
    pub(super) fn track_y(&mut self, y: f32) {
        let now = Instant::now();
        self.samples.push((now, y));
        self.samples.retain(|s| now.duration_since(s.0) < Duration::from_millis(100));
    }

    /// The speed the content had as the finger left (pixels a second,
    /// positive showing what is below): VelocityTracker's least squares
    /// over the last 100 ms; none if the finger had stopped.
    pub(super) fn release_speed(&self) -> f32 {
        let Some(last) = self.samples.last() else { return 0.0 };
        if last.0.elapsed() > Duration::from_millis(60) || self.samples.len() < 2 {
            return 0.0;
        }
        let t0 = self.samples[0].0;
        let n = self.samples.len() as f32;
        let (mut st, mut sy) = (0.0f32, 0.0f32);
        for s in &self.samples {
            st += s.0.duration_since(t0).as_secs_f32();
            sy += s.1;
        }
        let (mt, my) = (st / n, sy / n);
        let (mut num, mut den) = (0.0f32, 0.0f32);
        for s in &self.samples {
            let dt = s.0.duration_since(t0).as_secs_f32() - mt;
            num += dt * (s.1 - my);
            den += dt * dt;
        }
        if den <= f32::EPSILON {
            return 0.0;
        }
        // The finger going up shows what is below.
        -(num / den)
    }

    /// A flick begun as the finger left, if it was quick enough.
    pub(super) fn fling_start(&mut self) {
        self.flick = Flick::new(self.release_speed(), self.scale);
        self.fling_carry = 0.0;
        // Marks a touch or a jump clears to stop it.
        if self.flick.is_some() {
            if self.overlay_open() {
                self.over_v = 1.0;
            } else if self.home {
                self.list_v = 1.0;
            } else if let Some(t) = self.current.and_then(|c| self.terms.get_mut(&c)) {
                t.fling = 1.0;
            }
        }
        self.dirty = true;
    }

    /// The flick going on, a frame of it: the list in pixels, the terminal
    /// in rows (the part of a row kept for the next).
    pub(super) fn flow(&mut self) {
        let Some(mut f) = self.flick else { return };
        let step = f.step();
        self.flick = step.map(|_| f);
        let d = step.unwrap_or(0.0);
        if self.overlay_open() {
            // Ctrl K, This terminal or Settings: their list.
            if self.over_v == 0.0 {
                self.flick = None;
                return;
            }
            self.over_y += d;
            if self.over_y <= 0.0 || self.over_y >= self.over_most {
                self.flick = None;
                self.over_v = 0.0;
            }
            return;
        }
        if self.home {
            // Stopped by a touch, or at an end.
            if self.list_v == 0.0 {
                self.flick = None;
                return;
            }
            self.list_y += d;
            if self.list_y <= 0.0 || self.list_y >= self.list_most {
                self.flick = None;
            }
        } else if let Some(t) = self.current.and_then(|c| self.terms.get_mut(&c)) {
            if t.fling == 0.0 {
                self.flick = None;
                return;
            }
            let line = self.tfont.cell_h.max(1) as f32;
            self.fling_carry += d / line;
            let n = self.fling_carry.trunc();
            if n != 0.0 {
                self.fling_carry -= n;
                t.vt.scroll(n as isize);
            }
        }
        if self.flick.is_none() {
            self.list_v = 0.0;
            if let Some(t) = self.current.and_then(|c| self.terms.get_mut(&c)) {
                t.fling = 0.0;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_spline_runs_from_none_to_all() {
        assert!(along(0.0).abs() < 1e-3);
        assert!((along(1.0) - 1.0).abs() < 1e-3);
        assert!(along(0.5) > 0.7, "quick first: {}", along(0.5));
    }

    #[test]
    fn a_fast_flick_goes_further_and_longer_than_a_slow_one() {
        let slow = Flick::new(1500.0, 3.0).unwrap();
        let fast = Flick::new(12000.0, 3.0).unwrap();
        assert!(fast.dist > slow.dist * 3.0 && fast.secs > slow.secs);
        assert!(Flick::new(100.0, 3.0).is_none());
    }
}

impl Mobile {
    /// Ctrl K, This terminal or Settings open: their list scrolls.
    pub(super) fn overlay_open(&self) -> bool {
        self.finder.open() || self.page.open() || self.right.open()
    }

    /// Their scroll back to the top (a new list).
    pub(super) fn over_reset(&mut self) {
        self.over_y = 0.0;
        self.over_v = 0.0;
    }

    /// A list of an overlay drawn: how far it may scroll (content below
    /// the room it has), its scroll held there.
    pub(super) fn over_fit(&mut self, content: i32, room: i32) {
        self.over_most = (content - room).max(0) as f32;
        self.over_y = self.over_y.clamp(0.0, self.over_most);
    }
}
