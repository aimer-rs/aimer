//! What each platform says about the keyboard, reduced to the strip it covers.
//!
//! UIKit states the keyboard's frame, the browser states how much of the layout
//! viewport is still visible, and Android's Kotlin side states the overlap
//! itself. The first two need a little arithmetic before they mean "this many
//! logical pixels of the window's bottom are covered", and it is the part that
//! can be stated exactly, so it is kept apart from the FFI that fetches the
//! numbers and tested on any host.

use std::time::Duration;

use aimer_widget::KeyboardInsets;

/// The longest animation a platform may ask for. A keyboard animates for a
/// quarter of a second; anything near this is a platform reporting nonsense.
const LONGEST_ANIMATION: Duration = Duration::from_secs(2);

/// A frame this close to the window's bottom edge counts as touching it, in
/// logical pixels. UIKit's frames are fractional.
const TOUCHES_BOTTOM_TOLERANCE: f64 = 1.0;

/// How much of the bottom of a window of `window_height` the keyboard covers,
/// given the keyboard's top and bottom edges in the window's own coordinates.
///
/// Only a keyboard docked at the bottom covers anything the layout has to
/// avoid. One that floats (an iPad's undocked keyboard) ends above the edge,
/// and one that is on its way off screen starts at or below it; both cover
/// nothing. The answer is never negative and never more than the window.
///
/// # Examples
///
/// ```ignore
/// // 336 pt keyboard docked under an 844 pt window.
/// assert_eq!(bottom_overlap(844.0, 508.0, 844.0), 336.0);
/// ```
pub(crate) fn bottom_overlap(window_height: f64, keyboard_top: f64, keyboard_bottom: f64) -> f32 {
    let usable = window_height.is_finite()
        && window_height > 0.0
        && keyboard_top.is_finite()
        && keyboard_bottom.is_finite();
    if !usable
        || keyboard_bottom < window_height - TOUCHES_BOTTOM_TOLERANCE
        || keyboard_top >= window_height
    {
        return 0.0;
    }
    // A frame that starts above the window covers all of it, not more.
    (window_height - keyboard_top.max(0.0)) as f32
}

/// How long the platform takes to move the keyboard, from the seconds it
/// reports. Nonsense — negative, not a number, absurdly long — is "instant".
pub(crate) fn animation_duration(seconds: f64) -> Duration {
    if seconds.is_finite() && (0.0..=LONGEST_ANIMATION.as_secs_f64()).contains(&seconds) {
        Duration::from_secs_f64(seconds)
    } else {
        Duration::ZERO
    }
}

/// How much of the page's bottom the browser's keyboard covers.
///
/// `layout_height` is the layout viewport (`window.innerHeight`), which the
/// keyboard does not shrink on a phone; `visual_height` and `visual_offset_top`
/// are the visual viewport's (`visualViewport.height`, `.offsetTop`), which it
/// does. A page the user has pinch-zoomed has a visual viewport smaller than
/// the layout one for a reason that has nothing to do with a keyboard, so a
/// `scale` other than 1 reports nothing rather than a guess.
pub(crate) fn viewport_overlap(
    layout_height: f64,
    visual_height: f64,
    visual_offset_top: f64,
    scale: f64,
) -> f32 {
    let usable = layout_height.is_finite()
        && layout_height > 0.0
        && visual_height.is_finite()
        && visual_offset_top.is_finite()
        && scale.is_finite()
        && (scale - 1.0).abs() < 0.01;
    if !usable {
        return 0.0;
    }
    (layout_height - (visual_height + visual_offset_top)).max(0.0) as f32
}

/// The insets for a covered strip of `bottom` logical pixels (`f64` so a
/// platform's own number goes straight in) over `duration`.
pub(crate) fn insets(bottom: f64, duration: Duration) -> KeyboardInsets {
    KeyboardInsets::new(bottom as f32, duration)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_docked_keyboard_covers_the_strip_from_its_top_to_the_bottom() {
        assert_eq!(bottom_overlap(844.0, 508.0, 844.0), 336.0);
    }

    #[test]
    fn a_keyboard_below_the_window_covers_nothing() {
        // The end frame of a keyboard that is going away.
        assert_eq!(bottom_overlap(844.0, 844.0, 1180.0), 0.0);
        assert_eq!(bottom_overlap(844.0, 900.0, 1236.0), 0.0);
    }

    #[test]
    fn a_floating_keyboard_covers_nothing_the_layout_must_avoid() {
        // An undocked iPad keyboard hovers above the bottom edge.
        assert_eq!(bottom_overlap(1180.0, 700.0, 1000.0), 0.0);
    }

    #[test]
    fn a_frame_a_fraction_above_the_edge_still_touches_it() {
        assert_eq!(bottom_overlap(844.0, 508.0, 843.6), 336.0);
    }

    #[test]
    fn a_keyboard_that_starts_above_the_window_covers_all_of_it_and_no_more() {
        assert_eq!(bottom_overlap(300.0, -50.0, 400.0), 300.0);
    }

    #[test]
    fn nonsense_frames_cover_nothing() {
        assert_eq!(bottom_overlap(844.0, f64::NAN, 844.0), 0.0);
        assert_eq!(bottom_overlap(844.0, 508.0, f64::INFINITY), 0.0);
        assert_eq!(bottom_overlap(0.0, 0.0, 0.0), 0.0);
        assert_eq!(bottom_overlap(-5.0, 0.0, 10.0), 0.0);
    }

    #[test]
    fn a_quarter_of_a_second_is_two_hundred_fifty_milliseconds() {
        assert_eq!(animation_duration(0.25), Duration::from_millis(250));
    }

    #[test]
    fn nonsense_animation_lengths_are_instant() {
        assert_eq!(animation_duration(-1.0), Duration::ZERO);
        assert_eq!(animation_duration(f64::NAN), Duration::ZERO);
        assert_eq!(animation_duration(f64::INFINITY), Duration::ZERO);
        assert_eq!(animation_duration(3600.0), Duration::ZERO);
    }

    #[test]
    fn a_visual_viewport_shorter_than_the_layout_one_is_the_keyboard() {
        assert_eq!(viewport_overlap(800.0, 460.0, 0.0, 1.0), 340.0);
    }

    #[test]
    fn a_scrolled_visual_viewport_is_measured_from_its_own_bottom() {
        // The page is scrolled 40 px inside the visual viewport.
        assert_eq!(viewport_overlap(800.0, 460.0, 40.0, 1.0), 300.0);
    }

    #[test]
    fn a_full_height_visual_viewport_has_no_keyboard() {
        assert_eq!(viewport_overlap(800.0, 800.0, 0.0, 1.0), 0.0);
        assert_eq!(viewport_overlap(800.0, 805.0, 0.0, 1.0), 0.0);
    }

    #[test]
    fn a_pinch_zoomed_page_is_not_a_keyboard() {
        assert_eq!(viewport_overlap(800.0, 400.0, 0.0, 2.0), 0.0);
    }

    #[test]
    fn nonsense_viewports_cover_nothing() {
        assert_eq!(viewport_overlap(f64::NAN, 460.0, 0.0, 1.0), 0.0);
        assert_eq!(viewport_overlap(800.0, f64::NAN, 0.0, 1.0), 0.0);
        assert_eq!(viewport_overlap(800.0, 460.0, 0.0, f64::NAN), 0.0);
    }

    #[test]
    fn the_insets_keep_the_height_and_the_duration() {
        let keyboard = insets(336.0, Duration::from_millis(250));

        assert_eq!(keyboard.bottom, 336.0);
        assert_eq!(keyboard.duration, Duration::from_millis(250));
    }
}
