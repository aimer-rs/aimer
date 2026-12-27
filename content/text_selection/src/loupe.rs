//! The magnifier over a finger that drags an end of a selection.
//!
//! The finger covers the very characters it chooses between, so they are shown again,
//! enlarged, clear of the hand. The loupe follows the finger smoothly along the line that
//! the dragged end is on, while the end itself goes from one character to the next: that
//! is what shows how far the finger is from the next one.
//!
//! It is one [`ShaderEffect`] that samples the frame behind it, drawn in the overlay
//! layer the knobs are in. A renderer that cannot sample the frame draws none.

use std::cell::Cell;
use std::sync::OnceLock;
use std::time::Duration;

use aimer_attribute::{Bounds, Vec2d};
use aimer_cupid::effects::{EffectCommand, ParamWriter, ShaderEffect, register};
use aimer_events::window::request_animation_frame;
use aimer_utils::AnimInstant;

/// How much larger the text is in the loupe.
const ZOOM: f32 = 1.35;
/// The size of the loupe, for text of an ordinary size.
const WIDTH: f32 = 124.0;
const MIN_HEIGHT: f32 = 46.0;
/// The most a large text makes of it.
const MAX_HEIGHT: f32 = 96.0;
/// Between the enlarged line and the rim, together above and below.
const AIR: f32 = 16.0;
/// How far it keeps from the line, from the middle of the fingertip above and below it,
/// and from the edges of the window. A finger covers more below its middle than above.
const FROM_LINE: f32 = 12.0;
const ABOVE_FINGER: f32 = 30.0;
const BELOW_FINGER: f32 = 44.0;
const FROM_WINDOW: f32 = 8.0;
/// How far the shadow reaches, which the shader draws.
const SHADOW: f32 = 16.0;
/// How long the loupe takes to grow out of the text, and to go back into it.
const APPEAR: Duration = Duration::from_millis(180);
const VANISH: Duration = Duration::from_millis(130);
/// The size it grows from. With less than `1.0 / ZOOM` it never shows more of the window
/// than when it is all there, of which [`Loupe::over`] made sure that it exists.
const GROWS_FROM: f32 = 0.4;

/// A loupe in its place, in logical window pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Loupe {
    /// Where the lens is.
    pub lens: Bounds,
    /// What its middle shows.
    pub focus: Vec2d,
    /// How much larger the text is in it.
    zoom: f32,
    /// From `0.0`, where it is not seen, to `1.0`.
    opacity: f32,
}

impl Loupe {
    /// The loupe for a finger at `finger` that drags an end to `caret`, in a window of the
    /// size `window`. The dragged end itself, between two characters, would be at `x`.
    ///
    /// It is above the finger and the line, or below them where there is no room above.
    pub fn over(caret: Bounds, x: f32, finger: Vec2d, window: Vec2d) -> Option<Self> {
        let height = (caret.height * ZOOM + AIR).clamp(MIN_HEIGHT, MAX_HEIGHT);
        let width = WIDTH.min(window.x - 2.0 * FROM_WINDOW);
        let room = [caret.x, caret.y, caret.height, x, finger.x, finger.y]
            .iter()
            .all(|value| value.is_finite())
            && width > height
            && window.y > height + 2.0 * FROM_WINDOW;
        if !room {
            return None;
        }
        let above = (caret.y - FROM_LINE).min(finger.y - ABOVE_FINGER) - height;
        let below = (caret.y + caret.height + FROM_LINE).max(finger.y + BELOW_FINGER);
        let lowest = window.y - height - FROM_WINDOW;
        let y = if above >= FROM_WINDOW || below > lowest { above } else { below };
        let lens = Bounds::new(
            (x - width * 0.5).clamp(FROM_WINDOW, window.x - width - FROM_WINDOW),
            y.clamp(FROM_WINDOW, lowest),
            width,
            height,
        );
        // Nothing is outside of the window to be shown.
        let (half_w, half_h) = (width * 0.5 / ZOOM, height * 0.5 / ZOOM);
        let focus = Vec2d {
            x: x.clamp(half_w, window.x - half_w),
            y: (caret.y + caret.height * 0.5).clamp(half_h, window.y - half_h),
        };
        Some(Self {
            lens,
            focus,
            zoom: ZOOM,
            opacity: 1.0,
        })
    }

    /// This loupe on its way out of the text it shows: on that text, small and of its size, at
    /// `0.0`, and in its place at `1.0`.
    pub(crate) fn grown(self, progress: f32) -> Self {
        let mix = |from: f32, to: f32| from + (to - from) * progress;
        let (lens, size) = (self.lens, mix(GROWS_FROM, 1.0));
        let (width, height) = (lens.width * size, lens.height * size);
        Self {
            lens: Bounds::new(
                mix(self.focus.x, lens.x + lens.width * 0.5) - width * 0.5,
                mix(self.focus.y, lens.y + lens.height * 0.5) - height * 0.5,
                width,
                height,
            ),
            focus: self.focus,
            zoom: mix(1.0, self.zoom),
            opacity: self.opacity * progress,
        }
    }

    /// The part of the window that is seen in the lens.
    fn source(&self) -> Bounds {
        let (width, height) = (self.lens.width / self.zoom, self.lens.height / self.zoom);
        Bounds::new(self.focus.x - width * 0.5, self.focus.y - height * 0.5, width, height)
    }

    /// The part of the window the effect needs: the lens with its shadow, and its source.
    fn area(&self) -> Bounds {
        let (lens, source) = (self.lens, self.source());
        let (x, y) = ((lens.x - SHADOW).min(source.x), (lens.y - SHADOW).min(source.y));
        let right = (lens.x + lens.width + SHADOW).max(source.x + source.width);
        let bottom = (lens.y + lens.height + SHADOW).max(source.y + source.height);
        Bounds::new(x, y, right - x, bottom - y)
    }

    /// Draws the loupe over what `canvas`, which covers the window, is painted above.
    pub(crate) fn paint(&self, canvas: &aimer_canvas::Canvas) {
        static REGISTERED: OnceLock<bool> = OnceLock::new();
        let registered = *REGISTERED.get_or_init(|| match register::<LoupeEffect>() {
            Ok(()) => true,
            Err(error) => {
                aimer_utils::error!("the text loupe is not available: {error}");
                false
            }
        });
        if !registered {
            return;
        }
        let area = self.area();
        let effect = LoupeEffect {
            lens: Bounds::new(
                self.lens.x - area.x,
                self.lens.y - area.y,
                self.lens.width,
                self.lens.height,
            ),
            focus: [self.focus.x - area.x, self.focus.y - area.y],
            zoom: self.zoom,
            width: area.width,
            opacity: self.opacity,
        };
        if let Ok(command) = EffectCommand::new(&effect, [area.x, area.y, area.width, area.height]) {
            canvas.draw_custom(command.name, command.payload);
        }
    }
}

/// How far a loupe is out of the text, over the frames that it takes.
///
/// `T` is what it is over, which is kept for the way back: by then the finger is gone.
pub(crate) struct LoupeMotion<T> {
    over: Cell<Option<T>>,
    /// Linear in time, from `0.0` to `1.0`; what is seen is eased.
    progress: Cell<f32>,
    /// When the last frame was, while it moves.
    ticked: Cell<Option<AnimInstant>>,
}

impl<T> Default for LoupeMotion<T> {
    fn default() -> Self {
        Self {
            over: Cell::new(None),
            progress: Cell::new(0.0),
            ticked: Cell::new(None),
        }
    }
}

impl<T: Copy> LoupeMotion<T> {
    /// Goes on to the frame at `now`, with what a finger holds, and returns what the loupe is
    /// over and its [progress](Loupe::grown) while it is seen. Asks for the next frame while
    /// it moves, and turns back from where it is when the finger does.
    pub(crate) fn frame(&self, held: Option<T>, now: AnimInstant) -> Option<(T, f32)> {
        if held.is_some() {
            self.over.set(held);
        }
        let over = self.over.get()?;
        let (target, time) = if held.is_some() { (1.0, APPEAR) } else { (0.0, VANISH) };
        let mut progress = self.progress.get();
        if progress != target {
            // Nothing has passed on the first frame, however long the last loupe is ago.
            let passed = self.ticked.get().map_or(0.0, |last| now.duration_since(last).as_secs_f32());
            let step = passed / time.as_secs_f32();
            progress = if target > progress { (progress + step).min(1.0) } else { (progress - step).max(0.0) };
            self.progress.set(progress);
        }
        if progress != target {
            self.ticked.set(Some(now));
            request_animation_frame();
        } else {
            self.ticked.set(None);
            if held.is_none() {
                self.over.set(None);
                return None;
            }
        }
        let left = 1.0 - progress;
        (progress > 0.0).then_some((over, 1.0 - left * left * left))
    }

    /// Forgets a loupe whose layer was taken down.
    pub(crate) fn reset(&self) {
        self.over.set(None);
        self.progress.set(0.0);
        self.ticked.set(None);
    }
}

/// See `shaders/loupe.aimer`, whose parameters these are.
struct LoupeEffect {
    lens: Bounds,
    focus: [f32; 2],
    zoom: f32,
    width: f32,
    opacity: f32,
}

impl ShaderEffect for LoupeEffect {
    const NAME: &'static str = "aimer-text-loupe";
    const SOURCE: &'static str = include_str!("shaders/loupe.aimer");
    const SAMPLES_BACKDROP: bool = true;

    fn write_params(&self, params: &mut ParamWriter) {
        params
            .vec4([self.lens.x, self.lens.y, self.lens.width, self.lens.height])
            .vec2(self.focus)
            .f32(self.zoom)
            .f32(self.width)
            .f32(self.opacity)
            .pad(12);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WINDOW: Vec2d = Vec2d { x: 390.0, y: 844.0 };

    fn at(caret_x: f32, caret_y: f32, finger_y: f32) -> Loupe {
        let finger = Vec2d {
            x: caret_x,
            y: finger_y,
        };
        Loupe::over(Bounds::new(caret_x, caret_y, 2.0, 18.0), caret_x, finger, WINDOW).expect("there is room")
    }

    #[test]
    fn the_loupe_is_above_the_line_and_the_finger() {
        // On the knob below the line, and on the one above it.
        for finger_y in [424.0, 394.0] {
            let loupe = at(200.0, 400.0, finger_y);
            let bottom = loupe.lens.y + loupe.lens.height;
            assert!(bottom <= 400.0 - FROM_LINE && bottom <= finger_y - ABOVE_FINGER, "{loupe:?}");
            assert_eq!(loupe.lens.x + loupe.lens.width * 0.5, 200.0);
            assert_eq!((loupe.focus.x, loupe.focus.y), (200.0, 409.0));
        }
    }

    #[test]
    fn without_room_above_it_is_below() {
        let loupe = at(200.0, 30.0, 54.0);
        assert!(loupe.lens.y >= 54.0 + BELOW_FINGER, "{loupe:?}");
    }

    #[test]
    fn anywhere_the_finger_goes_the_loupe_and_what_it_shows_are_in_the_window() {
        for x in [-50.0, 0.0, 3.0, 200.0, 389.0, 500.0] {
            for y in [-40.0, 0.0, 60.0, 400.0, 830.0, 900.0] {
                let loupe = at(x, y, y + 20.0);
                for bounds in [loupe.lens, loupe.source()] {
                    assert!(bounds.x >= -0.01 && bounds.x + bounds.width <= WINDOW.x + 0.01, "{x},{y}: {bounds:?}");
                    assert!(bounds.y >= -0.01 && bounds.y + bounds.height <= WINDOW.y + 0.01, "{x},{y}: {bounds:?}");
                }
            }
        }
    }

    #[test]
    fn it_grows_from_the_text_it_shows_into_its_place_and_shows_nothing_outside_the_window() {
        for (x, y) in [(200.0, 400.0), (0.0, 0.0), (389.0, 830.0)] {
            let loupe = at(x, y, y + 20.0);
            assert_eq!(loupe.grown(1.0), loupe);
            let small = loupe.grown(0.0);
            // Of the size of the text and on it, so that nothing jumps when it comes.
            assert_eq!((small.zoom, small.opacity), (1.0, 0.0));
            assert!((small.lens.x + small.lens.width * 0.5 - loupe.focus.x).abs() < 0.01);
            assert!((small.lens.y + small.lens.height * 0.5 - loupe.focus.y).abs() < 0.01);
            for step in 0..=20 {
                let bounds = loupe.grown(step as f32 / 20.0).source();
                assert!(bounds.x >= -0.01 && bounds.x + bounds.width <= WINDOW.x + 0.01, "{step}: {bounds:?}");
                assert!(bounds.y >= -0.01 && bounds.y + bounds.height <= WINDOW.y + 0.01, "{step}: {bounds:?}");
            }
        }
    }

    #[test]
    fn a_loupe_comes_turns_back_where_it_is_and_goes_from_where_the_finger_was() {
        let (motion, start) = (LoupeMotion::<u8>::default(), AnimInstant::now());
        let at = |millis| start + Duration::from_millis(millis);
        assert_eq!(motion.frame(None, at(0)), None);
        assert_eq!(motion.frame(Some(1), at(0)), None, "nothing of it is seen yet");
        let (_, early) = motion.frame(Some(1), at(60)).expect("it is coming");
        let (over, later) = motion.frame(Some(2), at(120)).expect("it is coming");
        assert!(over == 2 && 0.0 < early && early < later && later < 1.0, "{early} {later}");
        // The finger lifts for a moment, half way.
        let (over, back) = motion.frame(None, at(130)).expect("it is going");
        assert!(over == 2 && 0.0 < back && back < later, "{back}");
        assert_eq!(motion.frame(Some(3), at(900)), Some((3, 1.0)));
        assert_eq!(motion.frame(Some(3), at(5000)), Some((3, 1.0)));

        // It rested for long, and still does not vanish at once.
        assert_eq!(motion.frame(None, at(9000)), Some((3, 1.0)));
        assert!(motion.frame(None, at(9050)).is_some_and(|(over, progress)| over == 3 && progress < 1.0));
        assert_eq!(motion.frame(None, at(9200)), None);
        assert_eq!(motion.frame(None, at(9201)), None);
    }

    #[test]
    fn a_window_with_no_room_or_a_place_that_is_no_number_has_none() {
        let caret = Bounds::new(10.0, 10.0, 2.0, 18.0);
        let finger = Vec2d { x: 10.0, y: 30.0 };
        assert_eq!(Loupe::over(caret, 10.0, finger, Vec2d { x: 60.0, y: 60.0 }), None);
        assert_eq!(Loupe::over(caret, 10.0, finger, Vec2d::ZERO), None);
        assert_eq!(Loupe::over(caret, f32::NAN, finger, WINDOW), None);
    }

    #[test]
    fn the_shader_keeps_the_contract_of_an_effect() {
        register::<LoupeEffect>().expect("the shader is accepted");
        let effect = LoupeEffect {
            lens: Bounds::new(0.0, 0.0, 10.0, 10.0),
            focus: [0.0; 2],
            zoom: ZOOM,
            width: 10.0,
            opacity: 1.0,
        };
        EffectCommand::new(&effect, [0.0, 0.0, 10.0, 10.0]).expect("the parameters are aligned");
    }
}
