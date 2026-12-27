//! Scrolling while a drag is held at the edge of a viewport.
//!
//! A finger adjusting a selection cannot also scroll: the drag has claimed the
//! pointer. What it is reaching for is often just past the fold, so holding it
//! near an edge scrolls the content under it, as every touch platform does.
//!
//! The drag and the scrollable find each other the way a caret and its scrollable
//! do, through the scopes of [`caret_reveal`]:
//!
//! 1. The drag [`track`]s the finger, naming the innermost scope of the content it
//!    is over ([`innermost_scope`], read while that content updates).
//! 2. On its next `update` that scrollable asks [`pending_for`], moves by
//!    [`edge_velocity`] and reports it with [`scrolled`].
//! 3. A scrollable that has nothing to do on an axis (the finger is not at its
//!    edge, it is at its end, or it does not scroll that way) [`hand_over`]s the
//!    axis to the scope around it. A code block that scrolls sideways therefore
//!    leaves the page it is in free to scroll down.
//!
//! The content then moves under a finger that is not moving, so the drag compares
//! [`generation`] once per frame to know that it has to look again at what it is
//! over.
//!
//! One drag is tracked at a time, and nothing is read or requested on a frame
//! without one.

use std::cell::Cell;

use aimer_attribute::Vec2d;

pub use crate::caret_reveal::innermost_scope;

/// How far from an edge a finger starts to scroll, in logical pixels.
pub const EDGE_EXTENT: f32 = 48.0;

/// The speed at the edge itself and beyond it, in logical pixels per second.
pub const MAX_VELOCITY: f32 = 720.0;

/// The part of a viewport one edge may take, so that a short one keeps a middle
/// in which a finger can rest.
const MAX_EDGE_SHARE: f32 = 0.25;

/// What a scrollable is asked to do about the drag.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EdgeDrag {
    /// Where the finger is, in logical window pixels.
    pub at: Vec2d,
    /// Whether this scope is to answer for the vertical axis.
    pub vertical: bool,
    /// Whether this scope is to answer for the horizontal axis.
    pub horizontal: bool,
}

#[derive(Clone, Copy)]
struct Tracked {
    at: Vec2d,
    vertical: Option<usize>,
    horizontal: Option<usize>,
    calm: Calm,
}

/// Where a finger is clear of the edges of every scrollable that was asked.
///
/// A finger moves far more often than it reaches an edge, and asking the scrollables
/// takes a frame. While it stays in here, over the same scope, they are not asked.
#[derive(Clone, Copy)]
struct Calm {
    scope: Option<usize>,
    vertical: (f32, f32),
    horizontal: (f32, f32),
}

impl Calm {
    fn around(scope: Option<usize>) -> Self {
        let anywhere = (f32::NEG_INFINITY, f32::INFINITY);
        Self {
            scope,
            vertical: anywhere,
            horizontal: anywhere,
        }
    }

    fn holds(&self, scope: Option<usize>, at: Vec2d) -> bool {
        let within = |(start, end): (f32, f32), at: f32| at >= start && at <= end;
        self.scope == scope && within(self.vertical, at.y) && within(self.horizontal, at.x)
    }
}

aimer_tls::thread_local! {
    static TRACKED: Cell<Option<Tracked>> = const { Cell::new(None) };
    static HELD: Cell<Option<usize>> = const { Cell::new(None) };
    static GENERATION: Cell<u64> = const { Cell::new(0) };
    static CALM: Cell<Option<Calm>> = const { Cell::new(None) };
}

/// Notes that the drag is at `at`, over content whose innermost scrollable is
/// `scope`. Without one there is nothing to scroll.
pub fn track(scope: Option<usize>, at: Vec2d) {
    if scope.is_none() || !at.x.is_finite() || !at.y.is_finite() {
        end();
        return;
    }
    HELD.set(scope);
    if CALM.get().is_some_and(|calm| calm.holds(scope, at)) {
        TRACKED.set(None);
        return;
    }
    TRACKED.set(Some(Tracked {
        at,
        vertical: scope,
        horizontal: scope,
        calm: Calm::around(scope),
    }));
    aimer_events::window::request_animation_frame();
}

/// Forgets the drag, because the finger lifted or the gesture was cancelled.
#[inline]
pub fn end() {
    HELD.set(None);
    TRACKED.set(None);
    CALM.set(None);
}

/// The scope of the content a drag is over, from the first [`track`] of the drag to its
/// [`end`], whether or not that scope is the one asked to scroll.
#[inline]
pub fn held_scope() -> Option<usize> {
    HELD.get()
}

/// What the scope `id` is asked to do, if anything.
#[inline]
pub fn pending_for(id: usize) -> Option<EdgeDrag> {
    let tracked = TRACKED.get()?;
    let (vertical, horizontal) = (tracked.vertical == Some(id), tracked.horizontal == Some(id));
    (vertical || horizontal).then_some(EdgeDrag {
        at: tracked.at,
        vertical,
        horizontal,
    })
}

/// Leaves the vertical (`vertical`) or the horizontal axis to the scope around the
/// caller, which must not have opened its own scope yet.
///
/// `view` is where the viewport of the caller starts and ends on that axis, if it
/// scrolls that way at all. A finger that then stays clear of its edges is not asked
/// about again until it comes near one.
pub fn hand_over(vertical: bool, view: Option<(f32, f32)>) {
    let Some(mut tracked) = TRACKED.get() else {
        return;
    };
    let around = innermost_scope();
    if let Some((start, end)) = view {
        let edge = edge_extent(start, end);
        let calm = if vertical { &mut tracked.calm.vertical } else { &mut tracked.calm.horizontal };
        *calm = (calm.0.max(start + edge), calm.1.min(end - edge));
    }
    if vertical {
        tracked.vertical = around;
    } else {
        tracked.horizontal = around;
    }
    if tracked.vertical.is_some() || tracked.horizontal.is_some() {
        TRACKED.set(Some(tracked));
    } else {
        TRACKED.set(None);
        // A finger at the edge of content that is at its end is not in here.
        let calm = tracked.calm;
        CALM.set(calm.holds(calm.scope, tracked.at).then_some(calm));
    }
    if around.is_some() {
        // The scrollable around this one updated before it.
        aimer_events::window::request_animation_frame();
    }
}

/// Reports that content moved under the drag.
#[inline]
pub fn scrolled() {
    GENERATION.set(GENERATION.get().wrapping_add(1));
}

/// Changes whenever content moved under a drag.
#[inline]
pub fn generation() -> u64 {
    GENERATION.get()
}

/// How much of a view from `start` to `end` each of its edges takes.
#[inline]
fn edge_extent(start: f32, end: f32) -> f32 {
    EDGE_EXTENT.min((end - start) * MAX_EDGE_SHARE)
}

/// How fast the content moves toward its end for a finger at `at` over a view from
/// `view_start` to `view_end`, in logical pixels per second.
///
/// Negative is back toward the start, and `0.0` is a finger clear of both edges.
/// The speed grows with the depth into the edge, up to [`MAX_VELOCITY`] at the edge
/// and past it.
///
/// # Examples
///
/// ```
/// use aimer_element::edge_scroll::{MAX_VELOCITY, edge_velocity};
///
/// assert_eq!(edge_velocity(0.0, 400.0, 200.0), 0.0);
/// assert_eq!(edge_velocity(0.0, 400.0, 400.0), MAX_VELOCITY);
/// assert_eq!(edge_velocity(0.0, 400.0, 24.0), -MAX_VELOCITY / 2.0);
/// ```
pub fn edge_velocity(view_start: f32, view_end: f32, at: f32) -> f32 {
    let extent = view_end - view_start;
    if !extent.is_finite() || !at.is_finite() || extent <= 0.0 {
        return 0.0;
    }
    let edge = edge_extent(view_start, view_end);
    let into_start = edge - (at - view_start);
    let into_end = edge - (view_end - at);
    let depth = if into_end > 0.0 {
        into_end
    } else if into_start > 0.0 {
        -into_start
    } else {
        return 0.0;
    };
    (depth / edge).clamp(-1.0, 1.0) * MAX_VELOCITY
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::caret_reveal::enter_scope;

    const AT: Vec2d = Vec2d { x: 5.0, y: 7.0 };

    #[test]
    fn the_speed_grows_with_the_depth_into_the_edge_and_stops_growing_past_it() {
        assert_eq!(edge_velocity(100.0, 500.0, 300.0), 0.0);
        assert_eq!(edge_velocity(100.0, 500.0, 500.0 - EDGE_EXTENT), 0.0);
        assert_eq!(edge_velocity(100.0, 500.0, 476.0), MAX_VELOCITY / 2.0);
        assert_eq!(edge_velocity(100.0, 500.0, 900.0), MAX_VELOCITY);
        assert_eq!(edge_velocity(100.0, 500.0, 124.0), -MAX_VELOCITY / 2.0);
        assert_eq!(edge_velocity(100.0, 500.0, -50.0), -MAX_VELOCITY);
    }

    #[test]
    fn a_short_view_keeps_a_middle_that_does_not_scroll() {
        assert_eq!(edge_velocity(0.0, 40.0, 20.0), 0.0);
        assert_eq!(edge_velocity(0.0, 40.0, 40.0), MAX_VELOCITY);
    }

    #[test]
    fn nonsense_does_not_scroll() {
        assert_eq!(edge_velocity(0.0, 400.0, f32::NAN), 0.0);
        assert_eq!(edge_velocity(0.0, f32::INFINITY, 10.0), 0.0);
        assert_eq!(edge_velocity(400.0, 0.0, 10.0), 0.0);
        track(Some(1), Vec2d { x: f32::NAN, y: 0.0 });
        assert_eq!(pending_for(1), None);
    }

    #[test]
    fn only_the_innermost_scope_is_asked_until_it_hands_an_axis_over() {
        track(Some(2), AT);
        assert_eq!(pending_for(1), None);
        assert_eq!(pending_for(2), Some(EdgeDrag { at: AT, vertical: true, horizontal: true }));

        {
            let _outer = enter_scope(1);
            hand_over(true, None);
        }
        assert_eq!(pending_for(1), Some(EdgeDrag { at: AT, vertical: true, horizontal: false }));
        assert_eq!(pending_for(2), Some(EdgeDrag { at: AT, vertical: false, horizontal: true }));

        hand_over(true, None);
        hand_over(false, None);
        assert_eq!(pending_for(1), None, "nobody is left to ask");
        assert_eq!(pending_for(2), None);
    }

    #[test]
    fn a_finger_clear_of_every_edge_is_not_asked_about_until_it_reaches_one() {
        end();
        let at = |y: f32| Vec2d { x: 5.0, y };
        track(Some(2), at(200.0));
        hand_over(true, Some((0.0, 400.0)));
        hand_over(false, None);

        track(Some(2), at(220.0));
        assert_eq!(pending_for(2), None, "still in the middle");
        track(Some(2), at(390.0));
        assert!(pending_for(2).is_some(), "at the edge");

        // At the end of the content the edge moves nothing, and may again later.
        hand_over(true, Some((0.0, 400.0)));
        hand_over(false, None);
        track(Some(2), at(391.0));
        assert!(pending_for(2).is_some());

        hand_over(true, Some((0.0, 400.0)));
        hand_over(false, None);
        track(Some(3), at(220.0));
        assert!(pending_for(3).is_some(), "another scrollable has other edges");
        end();
    }

    #[test]
    fn a_drag_that_ended_or_is_in_no_scrollable_asks_nobody() {
        track(Some(3), AT);
        end();
        assert_eq!(pending_for(3), None);
        track(Some(3), AT);
        track(None, AT);
        assert_eq!(pending_for(3), None);
    }
}
