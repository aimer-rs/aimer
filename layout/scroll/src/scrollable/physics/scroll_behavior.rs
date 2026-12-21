use aimer_attribute::position::Vec2d;

#[derive(Clone, Copy)]
pub struct ScrollBehavior {
    pub max_scroll: Vec2d,
    pub min_scroll: Vec2d,
    pub velocity: Vec2d,
    pub scroll_offset: Vec2d,
    pub bouncy: bool,
    pub bouncy_resistance: f32,
    pub bouncy_recovery: f32,
    /// Per-120 Hz-frame velocity retention during a fling.
    ///
    /// Applied as `friction.powf(frame_ratio)` each momentum frame where
    /// `frame_ratio = dt / FRAME_REF_120`, matching UIScrollView's discrete
    /// per-frame deceleration model exactly.
    ///
    /// `0.999` per 120 fps frame ≈ UIScrollView.DecelerationRate.normal (0.998
    /// per 60 fps frame, since `0.999^2 = 0.998`).  At 60 fps this is applied
    /// as `0.999^2` per frame.
    /// Velocity at 1 s: 89 %, 2 s: 79 %, 5 s: 55 %, 10 s: 30 %.
    pub friction: f32,
}

impl ScrollBehavior {
    const DEFAULT_FRICTION: f32 = 0.999;
}

impl Default for ScrollBehavior {
    fn default() -> Self {
        // friction 0.999 per 120 fps ≈ UIScrollView.DecelerationRate.normal
        // (0.998 per 60 fps).  Applied as friction.powf(frame_ratio) each
        // frame (discrete, like UIScrollView), NOT as a continuous exponential.
        // Velocity at 1 s: 89 %, 5 s: 55 %, 10 s: 30 %.
        let defaults = (0.75, 0.045, ScrollBehavior::DEFAULT_FRICTION);

        Self {
            max_scroll: Vec2d {
                x: f32::MAX,
                y: f32::MAX,
            },
            min_scroll: Vec2d { x: 0.0, y: 0.0 },
            velocity: Vec2d { x: 0.0, y: 0.0 },
            scroll_offset: Vec2d { x: 0.0, y: 0.0 },
            bouncy: true,
            bouncy_resistance: defaults.0,
            bouncy_recovery: defaults.1,
            friction: defaults.2,
        }
    }
}

impl ScrollBehavior {
    pub fn no_bounce() -> Self {
        Self {
            bouncy: false,
            ..Default::default()
        }
    }
}

/// The axes along which a [`Scrollable`](crate::Scrollable) lets its content
/// overflow and scroll.
///
/// An axis that scrolls hands its child an unbounded constraint; an axis that
/// does not stays constrained to the viewport.
#[derive(Default, Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum ScrollAxis {
    /// Content scrolls up and down. This is the default.
    #[default]
    Vertical,
    /// Content scrolls left and right.
    Horizontal,
    /// Content scrolls freely in both directions, with one scroll bar per
    /// axis.
    ///
    /// Features that follow a single position ~ scroll anchoring for windowed
    /// lists, pinning a [`reverse`](crate::Scrollable::reverse) viewport to
    /// its end, the page keys, and Home/End ~ follow the vertical axis.
    Both,
}

impl ScrollAxis {
    /// Whether content can scroll up and down.
    ///
    /// True for [`Vertical`](Self::Vertical) and [`Both`](Self::Both).
    #[inline]
    pub const fn scrolls_vertically(self) -> bool {
        matches!(self, Self::Vertical | Self::Both)
    }

    /// Whether content can scroll left and right.
    ///
    /// True for [`Horizontal`](Self::Horizontal) and [`Both`](Self::Both).
    #[inline]
    pub const fn scrolls_horizontally(self) -> bool {
        matches!(self, Self::Horizontal | Self::Both)
    }

    /// Keeps the components of `value` this axis can scroll along and zeroes
    /// the rest.
    #[inline]
    pub(crate) fn mask(self, value: Vec2d) -> Vec2d {
        Vec2d {
            x: if self.scrolls_horizontally() { value.x } else { 0.0 },
            y: if self.scrolls_vertically() { value.y } else { 0.0 },
        }
    }

    /// Lifts the cap on every extent this axis scrolls along, so the child can
    /// be as large as its content needs.
    #[inline]
    pub(crate) fn unbound(self, constraint: &mut aimer_attribute::BoxConstraint) {
        if self.scrolls_vertically() {
            constraint.max_height = f32::MAX;
        }
        if self.scrolls_horizontally() {
            constraint.max_width = f32::MAX;
        }
    }
}

#[cfg(test)]
mod axis_tests {
    use super::ScrollAxis;
    use aimer_attribute::BoxConstraint;
    use aimer_attribute::position::Vec2d;

    const VALUE: Vec2d = Vec2d { x: 3.0, y: -7.0 };

    #[test]
    fn each_axis_reports_the_directions_it_scrolls() {
        assert!(ScrollAxis::Vertical.scrolls_vertically());
        assert!(!ScrollAxis::Vertical.scrolls_horizontally());
        assert!(!ScrollAxis::Horizontal.scrolls_vertically());
        assert!(ScrollAxis::Horizontal.scrolls_horizontally());
        assert!(ScrollAxis::Both.scrolls_vertically());
        assert!(ScrollAxis::Both.scrolls_horizontally());
    }

    #[test]
    fn mask_zeroes_only_the_components_the_axis_cannot_scroll() {
        assert_eq!(ScrollAxis::Vertical.mask(VALUE), Vec2d { x: 0.0, y: -7.0 });
        assert_eq!(ScrollAxis::Horizontal.mask(VALUE), Vec2d { x: 3.0, y: 0.0 });
        assert_eq!(ScrollAxis::Both.mask(VALUE), VALUE);
    }

    #[test]
    fn unbound_lifts_the_cap_on_scrolled_extents_only() {
        let bounded = BoxConstraint {
            max_width: 100.0,
            max_height: 200.0,
            ..Default::default()
        };
        let lifted = |axis: ScrollAxis| {
            let mut constraint = bounded;
            axis.unbound(&mut constraint);
            (constraint.max_width, constraint.max_height)
        };
        assert_eq!(lifted(ScrollAxis::Vertical), (100.0, f32::MAX));
        assert_eq!(lifted(ScrollAxis::Horizontal), (f32::MAX, 200.0));
        assert_eq!(lifted(ScrollAxis::Both), (f32::MAX, f32::MAX));
    }
}

impl std::hash::Hash for ScrollBehavior {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        use aimer_attribute::hash_f32;
        for vector in [self.max_scroll, self.min_scroll, self.velocity, self.scroll_offset] {
            hash_f32(vector.x, state);
            hash_f32(vector.y, state);
        }
        self.bouncy.hash(state);
        hash_f32(self.bouncy_resistance, state);
        hash_f32(self.bouncy_recovery, state);
        hash_f32(self.friction, state);
    }
}
