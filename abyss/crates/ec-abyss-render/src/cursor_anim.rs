// SPDX-License-Identifier: AGPL-3.0-only
//! The built-in pointer's motion (COMP-02 §2): which [`Pose`] a shape is in at a
//! given instant. Pure: the compositor owns one [`CursorAnim`] and passes the
//! time in.
//!
//! Every value a pose can take comes from a short table, so the rasters are a
//! small fixed set that [`crate::cursor::Fallback`] caches. Nothing here
//! allocates.

use std::time::Duration;

use crate::nib::Shape;

/// How far a shape is from its resting art. `Pose::default()` is at rest, and is
/// pixel for pixel the static pointer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Pose {
    /// Percent of the way back to the partner shape: arrow and clickable, grab
    /// and grabbing. 0 is the shape itself.
    pub tween: u8,
    /// Press squish in percent of [`SQUISH`]; negative is the rebound.
    pub press: i8,
    /// Busy star rotation, `0..SPIN_STEPS` steps over half a turn.
    pub spin: u8,
    /// Horizontal draw offset in grid units (the not-allowed shake). It moves
    /// the image only, never the hotspot the client is told about.
    pub shake: i8,
}

impl Pose {
    pub const REST: Pose = Pose {
        tween: 0,
        press: 0,
        spin: 0,
        shake: 0,
    };

    /// The part of the pose that changes pixels (not where they are drawn).
    pub fn raster(self) -> Pose {
        Pose { shake: 0, ..self }
    }
}

/// How much the pointer shrinks at full press.
pub const SQUISH: f32 = 0.06;
/// Frames in half a turn of the busy star, which looks the same after 180
/// degrees.
pub const SPIN_STEPS: u8 = 12;
/// Time per busy frame: a full turn takes 1.08 s.
pub const SPIN_STEP_MS: u32 = 45;

/// A keyframe table and the time each entry is held.
struct Track<T: 'static> {
    keys: &'static [T],
    step_ms: u32,
}

/// Arrow to clickable: percent remaining.
const MORPH: Track<u8> = Track {
    keys: &[100, 80, 55, 30, 10],
    step_ms: 24,
};
/// Grab to grabbing: percent remaining.
const GRIP: Track<u8> = Track {
    keys: &[100, 75, 45, 15],
    step_ms: 30,
};
const PRESS: Track<i8> = Track {
    keys: &[60, 100, -50, -15],
    step_ms: 32,
};
const SHAKE: Track<i8> = Track {
    keys: &[-3, 3, -2, 1],
    step_ms: 36,
};

impl<T: Copy> Track<T> {
    /// The key `since` after the start, `None` once the track has finished.
    fn at(&self, since: Duration) -> Option<T> {
        let i = since.as_millis() / u128::from(self.step_ms);
        usize::try_from(i).ok().and_then(|i| self.keys.get(i)).copied()
    }

    /// Time until the value next changes, `None` once finished.
    fn until_next(&self, since: Duration) -> Option<Duration> {
        self.at(since).map(|_| until_boundary(since, self.step_ms))
    }
}

fn until_boundary(since: Duration, step_ms: u32) -> Duration {
    let step = u128::from(step_ms) * 1_000_000;
    // Below one step, so it fits.
    Duration::from_nanos((step - since.as_nanos() % step) as u64)
}

fn partners(a: Shape, b: Shape) -> Option<&'static Track<u8>> {
    use Shape::*;
    match (a, b) {
        (Default, Clickable) | (Clickable, Default) => Some(&MORPH),
        (Grab, Grabbing) | (Grabbing, Grab) => Some(&GRIP),
        _ => None,
    }
}

struct Tween {
    track: &'static Track<u8>,
    /// Percent remaining at the start: below 100 when a transition is reversed
    /// part way.
    from: u8,
    at: Duration,
}

impl Tween {
    fn remaining(&self, now: Duration) -> u8 {
        self.track.at(now.saturating_sub(self.at)).map_or(0, |k| {
            // Nearest multiple of five, so reversals stay a small frame set.
            let v = u32::from(k) * u32::from(self.from) / 100;
            ((v + 2) / 5 * 5) as u8
        })
    }
}

/// The animation state of the human pointer.
#[derive(Default)]
pub struct CursorAnim {
    shape: Option<Shape>,
    /// False under reduce-motion (and the like): everything rests.
    moving: bool,
    tween: Option<Tween>,
    pressed: Option<Duration>,
    shaken: Option<Duration>,
    spun: Duration,
    /// Whether the compositor has a timer armed for the next frame.
    pub ticking: bool,
}

impl CursorAnim {
    /// Note what is about to be drawn. `shape` is `None` when it is not a
    /// built-in one (hidden, a client surface, a theme image). `moving` false
    /// rests everything.
    pub fn observe(&mut self, shape: Option<Shape>, moving: bool, now: Duration) {
        self.moving = moving;
        if !moving {
            self.tween = None;
            self.pressed = None;
            self.shaken = None;
        }
        if shape == self.shape {
            return;
        }
        let remaining = self.tween.as_ref().map_or(0, |t| t.remaining(now));
        self.tween = match (self.shape, shape) {
            (Some(a), Some(b)) if moving => partners(a, b).map(|track| Tween {
                track,
                from: 100 - remaining,
                at: now,
            }),
            _ => None,
        };
        self.shaken = (moving && shape == Some(Shape::NotAllowed)).then_some(now);
        if shape == Some(Shape::Busy) {
            self.spun = now;
        }
        self.shape = shape;
    }

    /// A pointer button went down. Stores a time and nothing about the input.
    pub fn press(&mut self, now: Duration) {
        self.pressed = Some(now);
    }

    /// The pose at `now`.
    pub fn pose(&self, now: Duration) -> Pose {
        if !self.moving || self.shape.is_none() {
            return Pose::REST;
        }
        let since = |at: Duration| now.saturating_sub(at);
        Pose {
            tween: self.tween.as_ref().map_or(0, |t| t.remaining(now)),
            press: self.pressed.and_then(|at| PRESS.at(since(at))).unwrap_or(0),
            spin: if self.shape == Some(Shape::Busy) {
                (since(self.spun).as_millis() / u128::from(SPIN_STEP_MS) % u128::from(SPIN_STEPS)) as u8
            } else {
                0
            },
            shake: self.shaken.and_then(|at| SHAKE.at(since(at))).unwrap_or(0),
        }
    }

    /// How long until the pose next changes; `None` at rest, so no timer.
    pub fn next_change(&self, now: Duration) -> Option<Duration> {
        if !self.moving || self.shape.is_none() {
            return None;
        }
        let since = |at: Duration| now.saturating_sub(at);
        [
            self.tween.as_ref().and_then(|t| t.track.until_next(since(t.at))),
            self.pressed.and_then(|at| PRESS.until_next(since(at))),
            self.shaken.and_then(|at| SHAKE.until_next(since(at))),
            (self.shape == Some(Shape::Busy)).then(|| until_boundary(since(self.spun), SPIN_STEP_MS)),
        ]
        .into_iter()
        .flatten()
        .min()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    fn on(shape: Shape) -> CursorAnim {
        let mut a = CursorAnim::default();
        a.observe(Some(shape), true, ms(0));
        a
    }

    /// Step through the animation as the timer would, collecting each pose.
    fn run(a: &CursorAnim, mut now: Duration) -> Vec<Pose> {
        let mut out = vec![a.pose(now)];
        while let Some(wait) = a.next_change(now) {
            assert!(!wait.is_zero());
            now += wait;
            out.push(a.pose(now));
            assert!(out.len() < 100, "never comes to rest");
        }
        out
    }

    #[test]
    fn a_still_shape_wants_no_timer() {
        for shape in Shape::ALL {
            let a = on(shape);
            if matches!(shape, Shape::Busy | Shape::NotAllowed) {
                continue;
            }
            assert_eq!(a.pose(ms(10)), Pose::REST, "{shape:?}");
            assert_eq!(a.next_change(ms(10)), None, "{shape:?}");
        }
    }

    #[test]
    fn the_morph_runs_both_ways_and_reverses_from_where_it_is() {
        let mut a = on(Shape::Default);
        a.observe(Some(Shape::Clickable), true, ms(1000));
        let tweens: Vec<u8> = run(&a, ms(1000)).iter().map(|p| p.tween).collect();
        assert_eq!(tweens, [100, 80, 55, 30, 10, 0]);
        a.observe(Some(Shape::Default), true, ms(2000));
        assert_eq!(a.pose(ms(2000)).tween, 100);
        // Reversed at 55% remaining (45% open): it closes from 45% open.
        a.observe(Some(Shape::Clickable), true, ms(2048));
        assert_eq!(a.pose(ms(2048)).tween, 45);
        assert_eq!(a.pose(ms(3000)), Pose::REST);
    }

    #[test]
    fn grab_closes_and_unrelated_shapes_cut() {
        let mut a = on(Shape::Grab);
        a.observe(Some(Shape::Grabbing), true, ms(100));
        let tweens: Vec<u8> = run(&a, ms(100)).iter().map(|p| p.tween).collect();
        assert_eq!(tweens, [100, 75, 45, 15, 0]);
        a.observe(Some(Shape::Beam), true, ms(1000));
        assert_eq!(a.next_change(ms(1000)), None);
    }

    #[test]
    fn a_press_squishes_rebounds_and_rests() {
        let mut a = on(Shape::Default);
        a.press(ms(500));
        let press: Vec<i8> = run(&a, ms(500)).iter().map(|p| p.press).collect();
        assert_eq!(press, [60, 100, -50, -15, 0]);
    }

    #[test]
    fn not_allowed_shakes_once_on_entering() {
        let mut a = on(Shape::Default);
        a.observe(Some(Shape::NotAllowed), true, ms(10));
        let shake: Vec<i8> = run(&a, ms(10)).iter().map(|p| p.shake).collect();
        assert_eq!(shake, [-3, 3, -2, 1, 0]);
        a.observe(Some(Shape::NotAllowed), true, ms(5000));
        assert_eq!(a.next_change(ms(5000)), None, "staying does not shake again");
    }

    #[test]
    fn busy_spins_until_the_shape_changes() {
        let mut a = on(Shape::Busy);
        for k in 0..30u64 {
            let at = ms(k * u64::from(SPIN_STEP_MS));
            assert_eq!(a.pose(at).spin, (k % u64::from(SPIN_STEPS)) as u8);
            assert_eq!(a.next_change(at), Some(ms(u64::from(SPIN_STEP_MS))));
        }
        for other in [Some(Shape::Default), None] {
            a.observe(other, true, ms(5000));
            assert_eq!(a.next_change(ms(5000)), None);
            a.observe(Some(Shape::Busy), true, ms(6000));
            assert_eq!(a.pose(ms(6000)).spin, 0);
        }
    }

    #[test]
    fn reduce_motion_rests_everything_with_no_timer() {
        let mut a = on(Shape::Default);
        for shape in [Shape::Clickable, Shape::Busy, Shape::NotAllowed] {
            a.observe(Some(shape), false, ms(100));
            a.press(ms(100));
            a.observe(Some(shape), false, ms(101));
            assert_eq!(a.pose(ms(101)), Pose::REST, "{shape:?}");
            assert_eq!(a.next_change(ms(101)), None, "{shape:?}");
        }
    }
}
