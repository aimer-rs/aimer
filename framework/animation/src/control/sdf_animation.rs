//! [`SdfAnimation`]: a shape that morphs into other shapes by blending their
//! signed distance fields.
//!
//! The values an animation produces, [`SdfFrame`] and what it holds, are plain
//! data in `aimer_shape`, so a decoration can draw one without depending on
//! this crate.

use std::time::Duration;

#[cfg(test)]
use aimer_shape::SDF_SPREAD;
use aimer_shape::ShapePreset;
pub use aimer_shape::{SdfFrame, SdfLook, SdfShape};

use crate::control::controller::AnimationController;
use crate::control::playback::controller_playback;
use crate::primitives::animatable::Animatable;
use crate::primitives::curve::{AnyCurve, Curve, curves};
use crate::primitives::time::AnimInstant;

impl Animatable for SdfLook {
    fn lerp(&self, other: &Self, t: f32) -> Self {
        Self {
            softness: self.softness.lerp(&other.softness, t),
            outline: self.outline.lerp(&other.outline, t),
            glow: self.glow.lerp(&other.glow, t),
        }
    }
}

#[derive(Clone, Debug)]
struct Stop {
    shape: SdfShape,
    look: SdfLook,
}

/// A shape that morphs into one or more others by blending signed distance
/// fields, with a controller that plays it.
///
/// Two outlines are blended where a renderer can do it cheaply: per pixel, in
/// distance, rather than by matching up their points. That makes any two
/// outlines morphable — a circle into a nine-sided cookie into a heart — whatever
/// their commands, and it is what lets a [`SdfLook`] soften, outline or glow the
/// edge for free.
///
/// The animation owns a controller that plays the whole sequence, and an
/// [`SdfFrame`] says what to draw. A chain of `n` shapes has `n - 1` hops of the
/// same duration; the curve eases each hop on its own, so a chain pauses and
/// restarts at every shape instead of easing across all of them.
///
/// Clones are handles to the same playback, like the controller they wrap.
///
/// # Example
///
/// ```rust
/// use std::time::Duration;
///
/// use aimer_animation::{AnimInstant, SdfAnimation, curves};
/// use aimer_shape::ShapePreset;
///
/// let morph = SdfAnimation::new(
///     ShapePreset::Circle,
///     ShapePreset::Cookie9,
///     Duration::from_millis(400),
///     curves::LINEAR,
/// )
/// .then(ShapePreset::Heart);
/// morph.forward_from_first_tick();
///
/// let start = AnimInstant::now();
/// morph.tick(start);
/// // Half of the first hop of two.
/// let frame = morph.tick(start + Duration::from_millis(200));
/// assert_eq!(frame.mix, 0.5);
/// assert_eq!(frame.to, ShapePreset::Cookie9.into());
/// ```
#[derive(Clone, Debug)]
pub struct SdfAnimation {
    stops: Vec<Stop>,
    hop: Duration,
    curve: AnyCurve,
    controller: AnimationController,
}

impl SdfAnimation {
    /// Creates a morph from `from` to `to` over `duration`, eased by `curve`.
    ///
    /// It starts stopped at `from`; call [`forward`](Self::forward) to play it.
    pub fn new(from: impl Into<SdfShape>, to: impl Into<SdfShape>, duration: Duration, curve: impl Curve) -> Self {
        Self {
            stops: vec![
                Stop {
                    shape: from.into(),
                    look: SdfLook::CRISP,
                },
                Stop {
                    shape: to.into(),
                    look: SdfLook::CRISP,
                },
            ],
            hop: duration,
            curve: curve.into_any(),
            // The controller runs the whole sequence in a straight line; the
            // curve eases each hop.
            controller: AnimationController::new(duration, curves::LINEAR),
        }
    }

    /// Adds a shape to morph into after the current last one, taking another
    /// hop's worth of time.
    pub fn then(mut self, shape: impl Into<SdfShape>) -> Self {
        self.stops.push(Stop {
            shape: shape.into(),
            look: SdfLook::CRISP,
        });
        self.controller.set_duration(self.total());
        self
    }

    /// Sets the look at the shape in position `index` (`0` is the first); the
    /// look blends between neighbours as the shapes do.
    ///
    /// An `index` past the last shape is ignored.
    pub fn look_at(mut self, index: usize, look: SdfLook) -> Self {
        if let Some(stop) = self.stops.get_mut(index) {
            stop.look = look.clamped();
        }
        self
    }

    /// The number of shapes in the sequence, at least two.
    #[inline]
    pub fn shape_count(&self) -> usize {
        self.stops.len()
    }

    /// The time the whole sequence takes.
    #[inline]
    pub fn total(&self) -> Duration {
        self.hop * (self.stops.len() as u32 - 1)
    }

    /// What to draw when the sequence is `progress` of the way through, `0..=1`.
    ///
    /// Progress outside that range, and `NaN`, is clamped. This does not touch
    /// the controller.
    pub fn frame_at(&self, progress: f32) -> SdfFrame {
        let progress = if progress.is_nan() {
            0.0
        } else {
            progress.clamp(0.0, 1.0)
        };
        let hops = self.stops.len() - 1;
        let scaled = progress * hops as f32;
        let index = (scaled as usize).min(hops - 1);
        let mix = self.curve.transform(scaled - index as f32);
        let (from, to) = (&self.stops[index], &self.stops[index + 1]);
        SdfFrame {
            from: from.shape.clone(),
            to: to.shape.clone(),
            mix,
            look: from.look.lerp(&to.look, mix).clamped(),
        }
    }

    /// What to draw now, without advancing time.
    pub fn frame(&self) -> SdfFrame {
        self.frame_at(self.controller.value())
    }

    /// Advances to `now` and returns what to draw.
    ///
    /// Call it once per frame while [`is_animating`](Self::is_animating).
    pub fn tick(&self, now: AnimInstant) -> SdfFrame {
        self.frame_at(self.controller.tick(now))
    }

    controller_playback!();
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: fn(u64) -> Duration = Duration::from_millis;

    fn circle_to_cookie() -> SdfAnimation {
        SdfAnimation::new(ShapePreset::Circle, ShapePreset::Cookie9, MS(400), curves::LINEAR)
    }

    #[test]
    fn a_two_shape_morph_runs_from_the_first_shape_to_the_second() {
        let morph = circle_to_cookie();
        let start = morph.frame_at(0.0);
        assert_eq!(start.from, ShapePreset::Circle.into());
        assert_eq!(start.to, ShapePreset::Cookie9.into());
        assert_eq!(start.mix, 0.0);
        assert_eq!(morph.frame_at(0.5).mix, 0.5);
        assert_eq!(morph.frame_at(1.0).mix, 1.0);
        assert_eq!(morph.shape_count(), 2);
        assert_eq!(morph.total(), MS(400));
    }

    #[test]
    fn a_chain_morphs_hop_by_hop_and_the_curve_eases_each_hop() {
        let morph = SdfAnimation::new(ShapePreset::Circle, ShapePreset::Cookie9, MS(100), curves::EASE_IN)
            .then(ShapePreset::Heart)
            .then(ShapePreset::Pill);
        assert_eq!(morph.shape_count(), 4);
        assert_eq!(morph.total(), MS(300));
        assert_eq!(morph.controller().duration(), MS(300));

        let middle = morph.frame_at(0.5);
        assert_eq!(middle.from, ShapePreset::Cookie9.into());
        assert_eq!(middle.to, ShapePreset::Heart.into());
        assert!((middle.mix - curves::EASE_IN.transform(0.5)).abs() < 1e-6);

        // The end of a hop is exactly the next shape, then the next hop starts.
        let boundary = morph.frame_at(1.0 / 3.0);
        assert_eq!(boundary.from, ShapePreset::Cookie9.into());
        assert!(boundary.mix.abs() < 1e-5);
        let last = morph.frame_at(1.0);
        assert_eq!(last.from, ShapePreset::Heart.into());
        assert_eq!(last.to, ShapePreset::Pill.into());
        assert_eq!(last.mix, 1.0);
    }

    #[test]
    fn progress_is_clamped_and_nan_is_the_start() {
        let morph = circle_to_cookie();
        assert_eq!(morph.frame_at(-3.0).mix, 0.0);
        assert_eq!(morph.frame_at(7.0).mix, 1.0);
        assert_eq!(morph.frame_at(f32::NAN).mix, 0.0);
    }

    struct Overshoot;
    impl Curve for Overshoot {
        fn transform(&self, t: f32) -> f32 {
            // 0 at 0, 1.25 at 0.5, 1 at 1.
            if t < 0.5 { t * 2.5 } else { 1.25 - (t - 0.5) * 0.5 }
        }
    }

    #[test]
    fn a_curve_that_overshoots_makes_the_morph_overshoot() {
        let morph = SdfAnimation::new(ShapePreset::Circle, ShapePreset::Heart, MS(100), Overshoot);
        assert!((morph.frame_at(0.5).mix - 1.25).abs() < 1e-6);
        assert_eq!(morph.frame_at(1.0).mix, 1.0);
    }

    #[test]
    fn the_look_blends_between_shapes_and_stays_inside_the_spread() {
        let glow = SdfLook {
            softness: 0.0,
            outline: 0.0,
            glow: 0.1,
        };
        let morph = circle_to_cookie().look_at(1, glow).look_at(9, glow);
        assert_eq!(morph.frame_at(0.0).look, SdfLook::CRISP);
        assert!((morph.frame_at(0.5).look.glow - 0.05).abs() < 1e-6);
        assert_eq!(morph.frame_at(1.0).look, glow);

        let wild = SdfLook {
            softness: f32::NAN,
            outline: -1.0,
            glow: 9.0,
        };
        assert_eq!(
            wild.clamped(),
            SdfLook {
                softness: 0.0,
                outline: 0.0,
                glow: SDF_SPREAD
            }
        );
        // An overshooting curve cannot push a look out of range.
        let spring = SdfAnimation::new(ShapePreset::Circle, ShapePreset::Heart, MS(100), Overshoot).look_at(
            1,
            SdfLook {
                softness: SDF_SPREAD,
                outline: 0.0,
                glow: 0.0,
            },
        );
        assert!(spring.frame_at(0.5).look.softness <= SDF_SPREAD);
    }

    #[test]
    fn the_controller_plays_the_whole_sequence() {
        let morph = circle_to_cookie().then(ShapePreset::Heart);
        morph.forward_from_first_tick();
        let start = AnimInstant::now();
        assert_eq!(morph.tick(start).mix, 0.0);
        assert!(morph.is_animating());

        let quarter = morph.tick(start + MS(200));
        assert_eq!(quarter.from, ShapePreset::Circle.into());
        assert_eq!(quarter.mix, 0.5);
        let three_quarters = morph.tick(start + MS(600));
        assert_eq!(three_quarters.from, ShapePreset::Cookie9.into());
        assert_eq!(three_quarters.mix, 0.5);

        let end = morph.tick(start + MS(2000));
        assert_eq!(end.to, ShapePreset::Heart.into());
        assert_eq!(end.mix, 1.0);
        assert!(!morph.is_animating());

        // `reverse` stamps the real clock, so measure from after it.
        morph.reverse();
        let back = morph.tick(AnimInstant::now() + MS(2000));
        assert_eq!(back.from, ShapePreset::Circle.into());
        assert_eq!(back.mix, 0.0);
        assert_eq!(morph.status(), crate::AnimationStatus::Dismissed);
    }

    #[test]
    fn clones_share_one_playback() {
        let morph = circle_to_cookie();
        let other = morph.clone();
        morph.forward_from_first_tick();
        assert!(other.is_animating());
        other.reset();
        assert!(!morph.is_animating());
        assert_eq!(morph.frame().mix, 0.0);
    }

    #[test]
    fn shapes_compare_by_outline_not_by_allocation() {
        let a = SdfShape::from(ShapePreset::Heart);
        let b = SdfShape::from(ShapePreset::Heart.path());
        assert_eq!(a, b);
        assert_ne!(a, SdfShape::from(ShapePreset::Circle));
    }
}
