//! Where a sticky box ends up: the arithmetic, apart from any element.
//!
//! Everything is in the box's own local space with its natural slot at the
//! origin, in logical pixels, so the answer is how far the box is shifted from
//! where layout put it.

use aimer_attribute::dimension::Dimension;

/// Which of an axis's two edges a box sticks to, and how far from them.
///
/// `start` is the top or left edge of the viewport, `end` the bottom or right.
/// `None` is CSS's `auto`: that edge does not make the box stick.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(super) struct AxisInsets {
    pub(super) start: Option<f32>,
    pub(super) end: Option<f32>,
}

impl AxisInsets {
    /// Resolves the two insets against the viewport's extent along the axis.
    /// A percentage is a share of the viewport, as in CSS.
    #[inline]
    pub(super) fn resolve(start: Dimension, end: Dimension, viewport: f32) -> Self {
        let inset = |dimension: Dimension| match dimension {
            Dimension::Auto => None,
            dimension => Some(dimension.resolve_inset(viewport)),
        };
        Self {
            start: inset(start),
            end: inset(end),
        }
    }

    /// Whether neither edge sticks.
    #[inline]
    pub(super) fn is_inert(&self) -> bool {
        self.start.is_none() && self.end.is_none()
    }
}

/// An interval on one axis: where it starts and how long it is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Span {
    pub(super) start: f32,
    pub(super) len: f32,
}

impl Span {
    #[inline]
    fn end(self) -> f32 {
        self.start + self.len
    }
}

/// How far a box of `extent`, whose natural slot starts at `0`, is shifted along
/// one axis so that it sticks to `viewport` within `container`.
///
/// The box keeps `insets.start` from the viewport's start while it can, and
/// `insets.end` from the viewport's end; with both, the start wins if the box is
/// longer than the viewport. It never leaves `container`: the shift is bounded
/// so the box stays inside, and a box longer than its container stays at the
/// container's start. A non-finite input leaves the box where layout put it.
#[inline]
pub(super) fn shift(extent: f32, insets: AxisInsets, viewport: Span, container: Span) -> f32 {
    if insets.is_inert()
        || !(extent.is_finite()
            && viewport.start.is_finite()
            && viewport.len.is_finite()
            && container.start.is_finite()
            && container.len.is_finite())
    {
        return 0.0;
    }
    let mut at = 0.0_f32;
    if let Some(end) = insets.end {
        at = at.min(viewport.end() - end - extent);
    }
    if let Some(start) = insets.start {
        at = at.max(viewport.start + start);
    }
    at.min(container.end() - extent).max(container.start)
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn span(start: f32, len: f32) -> Span {
        Span { start, len }
    }

    fn top(inset: f32) -> AxisInsets {
        AxisInsets {
            start: Some(inset),
            end: None,
        }
    }

    fn bottom(inset: f32) -> AxisInsets {
        AxisInsets {
            start: None,
            end: Some(inset),
        }
    }

    /// A 40 long box at the start of a 1000 long container, so natural 0.
    const CONTAINER: Span = span(0.0, 1000.0);

    #[test]
    fn a_box_inside_the_viewport_stays_put() {
        // The viewport starts above the box.
        assert_eq!(shift(40.0, top(0.0), span(-100.0, 300.0), CONTAINER), 0.0);
    }

    #[test]
    fn a_box_above_the_viewport_sticks_to_its_start() {
        // Scrolled 250 past the box; the viewport now starts at 250 in local space.
        assert_eq!(shift(40.0, top(0.0), span(250.0, 300.0), CONTAINER), 250.0);
        assert_eq!(shift(40.0, top(12.0), span(250.0, 300.0), CONTAINER), 262.0);
    }

    #[test]
    fn a_box_below_the_viewport_sticks_to_its_end() {
        // The box is at 500 in a viewport of 0..300: it is moved up to sit at
        // the bottom edge. In local space the natural slot is the origin, so
        // the viewport is -500..-200.
        assert_eq!(
            shift(40.0, bottom(0.0), span(-500.0, 300.0), span(-500.0, 1000.0)),
            -240.0
        );
        assert_eq!(
            shift(40.0, bottom(8.0), span(-500.0, 300.0), span(-500.0, 1000.0)),
            -248.0
        );
    }

    #[test]
    fn a_bottom_box_already_inside_the_viewport_stays_put() {
        assert_eq!(shift(40.0, bottom(0.0), span(-100.0, 300.0), CONTAINER), 0.0);
    }

    #[test]
    fn the_box_stops_at_the_end_of_its_container() {
        // Scrolled so far that the viewport starts at 980: the container ends at
        // 1000, so a 40 box can be shifted to 960 at most.
        assert_eq!(shift(40.0, top(0.0), span(980.0, 300.0), CONTAINER), 960.0);
    }

    #[test]
    fn a_bottom_box_stops_at_the_start_of_its_container() {
        // The container starts at 0 but the viewport ends far above it.
        assert_eq!(shift(40.0, bottom(0.0), span(-900.0, 300.0), CONTAINER), 0.0);
    }

    #[test]
    fn a_box_longer_than_its_container_stays_at_the_container_start() {
        assert_eq!(shift(120.0, top(0.0), span(50.0, 300.0), span(0.0, 100.0)), 0.0);
    }

    #[test]
    fn with_both_edges_the_start_wins_in_a_viewport_too_short_for_the_box() {
        let both = AxisInsets {
            start: Some(0.0),
            end: Some(0.0),
        };
        assert_eq!(shift(200.0, both, span(30.0, 100.0), CONTAINER), 30.0);
    }

    #[test]
    fn an_axis_without_insets_never_moves() {
        assert_eq!(shift(40.0, AxisInsets::default(), span(250.0, 300.0), CONTAINER), 0.0);
    }

    #[test]
    fn non_finite_input_leaves_the_box_where_layout_put_it() {
        assert_eq!(shift(40.0, top(0.0), span(f32::NAN, 300.0), CONTAINER), 0.0);
        assert_eq!(shift(f32::INFINITY, top(0.0), span(250.0, 300.0), CONTAINER), 0.0);
        assert_eq!(shift(40.0, top(0.0), span(250.0, 300.0), span(0.0, f32::NAN)), 0.0);
    }

    #[test]
    fn insets_resolve_against_the_viewport() {
        let resolved = AxisInsets::resolve(Dimension::Px(10.0), Dimension::Percent(50.0), 200.0);
        assert_eq!(resolved.start, Some(10.0));
        assert_eq!(resolved.end, Some(100.0));
        assert!(AxisInsets::resolve(Dimension::Auto, Dimension::Auto, 200.0).is_inert());
    }
}
