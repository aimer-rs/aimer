//! Keeping the field a person types in above the on-screen keyboard, where nothing in the
//! page does.
//!
//! The keyboard slides over the window. A scrollable scrolls the focused field clear of it
//! and a `KeyboardAvoiding` leaves room for it; a page or a dialog with neither is moved up
//! as a whole, by no more than the field needs, together with the keyboard. It is moved and
//! not laid out again, and what is seen, pressed and measured moves together.

use std::cell::Cell;

use aimer_animation::{AnimInstant, Curve, curves};
use aimer_events::window::request_animation_frame;
use aimer_widget::base::BuildContext;
use aimer_widget::caret_reveal::{AroundGuard, CaretRegion, LayerCaret, caret_in_layer, enter_layer};
use aimer_widget::{KeyboardInsets, keyboard_insets, safe_area_insets};

/// Between the field and the keyboard.
const MARGIN: f32 = 12.0;
/// How long the page takes when it moves without the keyboard, to another field or line.
const FOLLOW: std::time::Duration = std::time::Duration::from_millis(200);

/// How far one page or dialog is lifted, over the frames that it takes.
///
/// Costs a few reads of a [`Cell`] on a frame without a keyboard.
#[derive(Default)]
pub(crate) struct KeyboardLift {
    now: Cell<f32>,
    from: Cell<f32>,
    to: Cell<f32>,
    /// When it began to move, and how long it takes.
    started: Cell<Option<AnimInstant>>,
    duration: Cell<std::time::Duration>,
    /// The height of the keyboard that `to` is for.
    keyboard: Cell<f32>,
}

impl KeyboardLift {
    /// Goes on to this frame, before the content is drawn. Returns the lift in logical
    /// pixels, on a physical one so that text stays sharp, and whether it changed.
    pub(crate) fn tick(&self, device_scale: f32) -> (f32, bool) {
        let before = self.lift();
        if self.now.get() != self.to.get() {
            let time = AnimInstant::now();
            let duration = self.duration.get();
            let passed = self.started.get().map_or(duration, |started| time.duration_since(started));
            if passed >= duration {
                self.now.set(self.to.get());
            } else {
                let eased = curves::KEYBOARD.transform(passed.as_secs_f32() / duration.as_secs_f32());
                let exact = self.from.get() + (self.to.get() - self.from.get()) * eased;
                self.now.set((exact * device_scale).round() / device_scale);
                request_animation_frame();
            }
        }
        (self.lift(), self.lift() != before)
    }

    /// How far the content is lifted in this frame.
    #[inline]
    pub(crate) fn lift(&self) -> f32 {
        self.now.get()
    }

    /// Opened around the update of the content, so that a field in it knows its layer.
    #[inline]
    pub(crate) fn enter(&self) -> AroundGuard {
        enter_layer(self.id(), self.lift())
    }

    #[inline]
    fn id(&self) -> usize {
        std::ptr::from_ref(self) as usize
    }

    /// Looks where the field is, after the content was updated, and moves toward the lift that
    /// it needs from the next frame on. `resting` answers for a content that fits in the room
    /// over the keyboard, whose height it is given: where it goes as a whole, if it does.
    pub(crate) fn follow(&self, ctx: &BuildContext, resting: impl FnOnce(f32) -> Option<f32>) {
        let keyboard = keyboard_insets();
        if !keyboard.is_visible() && self.to.get() == 0.0 {
            self.keyboard.set(0.0);
            return;
        }
        let to = self.wanted(ctx.parent_size.height, keyboard, resting);
        let to = (to * ctx.device_scale).ceil() / ctx.device_scale;
        let moved = self.keyboard.replace(keyboard.bottom) != keyboard.bottom;
        if !to.is_finite() || to == self.to.get() {
            return;
        }
        self.from.set(self.now.get());
        self.to.set(to);
        // From now and not from the next frame: the keyboard is on its way.
        self.started.set(Some(AnimInstant::now()));
        // A keyboard that reports each step of its animation has no duration, and is followed
        // step by step.
        self.duration.set(if moved { keyboard.duration } else { FOLLOW });
        request_animation_frame();
    }

    fn wanted(&self, window: f32, keyboard: KeyboardInsets, resting: impl FnOnce(f32) -> Option<f32>) -> f32 {
        if !keyboard.is_visible() {
            return 0.0;
        }
        let caret = caret_in_layer(self.id());
        // Between two fields there is none for a moment.
        if caret == LayerCaret::Elsewhere {
            return self.to.get().min(keyboard.bottom);
        }
        let top = safe_area_insets().top;
        if let Some(lift) = resting(window - keyboard.bottom - top) {
            return lift;
        }
        match caret {
            LayerCaret::Exposed { caret, field } => {
                // By more than its height, there would be a gap between the two.
                needed(top, window - keyboard.bottom, caret, field).min(keyboard.bottom)
            }
            _ => 0.0,
        }
    }
}

/// How far to lift what shows between `top` and `bottom` for all of `field` to be there, or
/// at least its `caret`.
fn needed(top: f32, bottom: f32, caret: CaretRegion, field: CaretRegion) -> f32 {
    let fits = field.bottom - field.top + MARGIN <= bottom - top;
    let target = if fits { field } else { caret };
    if target.bottom <= bottom {
        // It shows already, if only just.
        return 0.0;
    }
    target.bottom + MARGIN - bottom
}

#[cfg(test)]
mod tests {
    use super::*;

    fn region(top: f32, bottom: f32) -> CaretRegion {
        CaretRegion::new(0.0, top, 10.0, bottom)
    }

    #[test]
    fn a_field_is_lifted_by_what_is_covered_and_the_margin() {
        assert_eq!(needed(50.0, 400.0, region(510.0, 530.0), region(500.0, 540.0)), 140.0 + MARGIN);
        assert_eq!(needed(50.0, 400.0, region(310.0, 330.0), region(300.0, 400.0)), 0.0);
    }

    #[test]
    fn of_a_field_that_does_not_fit_the_caret_is_shown() {
        let field = region(100.0, 700.0);
        assert_eq!(needed(50.0, 400.0, region(110.0, 130.0), field), 0.0);
        assert_eq!(needed(50.0, 400.0, region(600.0, 620.0), field), 220.0 + MARGIN);
    }
}
