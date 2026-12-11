//! jot's motion, one feel everywhere: Claude Code's (claude.ai/code), read
//! off its sidebar's reveal. 180 ms; what moves on SNAP, a quick start and
//! a hair past the end before it settles; what fades on FADE, a soft ease
//! out. CSS's cubic-bezier, solved here.

use std::time::Duration;

/// A CSS cubic-bezier(x1, y1, x2, y2): from (0, 0) to (1, 1).
#[derive(Clone, Copy, Debug)]
pub struct Bezier(pub f32, pub f32, pub f32, pub f32);

/// What moves: cubic-bezier(0.1, 1.18, 0, 1).
pub const SNAP: Bezier = Bezier(0.1, 1.18, 0.0, 1.0);
/// What fades: cubic-bezier(0.32, 0.72, 0, 1).
pub const FADE: Bezier = Bezier(0.32, 0.72, 0.0, 1.0);
/// How long either takes.
pub const QUICK: Duration = Duration::from_millis(180);

impl Bezier {
    /// Where it is at `x` of the way through its time (0 to 1): the curve's
    /// y there; SNAP's goes a little past 1 before it comes back.
    pub fn at(&self, x: f32) -> f32 {
        let x = x.clamp(0.0, 1.0);
        if x <= 0.0 || x >= 1.0 {
            return x;
        }
        let Bezier(x1, y1, x2, y2) = *self;
        let curve = |a: f32, b: f32, t: f32| 3.0 * a * t * (1.0 - t) * (1.0 - t) + 3.0 * b * t * t * (1.0 - t) + t * t * t;
        let slope = |a: f32, b: f32, t: f32| 3.0 * a * (1.0 - t) * (1.0 - t) + 6.0 * (b - a) * t * (1.0 - t) + 3.0 * (1.0 - b) * t * t;
        // The t whose x is `x`: Newton's way, else halving.
        let mut t = x;
        for _ in 0..8 {
            let d = slope(x1, x2, t);
            if d.abs() < 1e-6 {
                break;
            }
            let next = (t - (curve(x1, x2, t) - x) / d).clamp(0.0, 1.0);
            if (next - t).abs() < 1e-6 {
                t = next;
                break;
            }
            t = next;
        }
        if (curve(x1, x2, t) - x).abs() > 1e-4 {
            let (mut lo, mut hi) = (0.0f32, 1.0f32);
            for _ in 0..40 {
                t = (lo + hi) / 2.0;
                if curve(x1, x2, t) < x {
                    lo = t;
                } else {
                    hi = t;
                }
            }
        }
        curve(y1, y2, t)
    }
}

/// How far through `QUICK` something begun `since` ago is (0 to 1).
pub fn through(since: Duration) -> f32 {
    (since.as_secs_f32() / QUICK.as_secs_f32()).min(1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_curves_start_and_end_where_they_should_and_snap_overshoots() {
        for b in [SNAP, FADE] {
            assert_eq!(b.at(0.0), 0.0);
            assert_eq!(b.at(1.0), 1.0);
        }
        // Most of the way there early, as the sidebar is.
        assert!(SNAP.at(0.25) > 0.75, "{}", SNAP.at(0.25));
        assert!(FADE.at(0.25) > 0.5, "{}", FADE.at(0.25));
        // A hair past the end before it settles.
        assert!((0..100).map(|i| SNAP.at(i as f32 / 100.0)).fold(0.0f32, f32::max) > 1.0);
        // Never past the end for what fades.
        assert!((0..100).all(|i| FADE.at(i as f32 / 100.0) <= 1.0));
    }
}
