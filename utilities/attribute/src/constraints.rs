use std::ops::{Range, RangeFrom, RangeFull, RangeInclusive, RangeTo, RangeToInclusive};

use crate::dimension::Dimension;

/// Limits above this are the "no bound" sentinel (`f32::MAX`), not a size.
const LARGEST_LIMIT: f32 = 1_000_000.0;

/// The smallest and largest extent along one axis, where [`Dimension::Auto`]
/// leaves that end open.
///
/// It is what a `width` or `height` method takes, and is rarely named: pass a
/// size, which is both ends, or a range of sizes. A size is a [`Dimension`] or a
/// number of pixels. A box can be exactly as large as its limit, so `a..b` and
/// `a..=b` mean the same.
///
/// ```
/// use aimer_attribute::{Dimension, DimensionRange};
///
/// let exact = DimensionRange::from(40);
/// assert_eq!((exact.min, exact.max), (Dimension::Px(40.0), Dimension::Px(40.0)));
///
/// let capped = DimensionRange::from(..Dimension::Percent(50.0));
/// assert_eq!((capped.min, capped.max), (Dimension::Auto, Dimension::Percent(50.0)));
/// ```
#[derive(Clone, Copy, Debug, Default, PartialEq, Hash)]
pub struct DimensionRange {
    pub min: Dimension,
    pub max: Dimension,
}

impl DimensionRange {
    #[inline]
    fn new(min: impl Into<Dimension>, max: impl Into<Dimension>) -> Self {
        Self {
            min: min.into(),
            max: max.into(),
        }
    }
}

impl<D: Into<Dimension>> From<D> for DimensionRange {
    #[inline]
    fn from(size: D) -> Self {
        let size = size.into();
        Self::new(size, size)
    }
}

impl<D: Into<Dimension>> From<Range<D>> for DimensionRange {
    #[inline]
    fn from(range: Range<D>) -> Self {
        Self::new(range.start, range.end)
    }
}

impl<D: Into<Dimension>> From<RangeInclusive<D>> for DimensionRange {
    #[inline]
    fn from(range: RangeInclusive<D>) -> Self {
        let (start, end) = range.into_inner();
        Self::new(start, end)
    }
}

impl<D: Into<Dimension>> From<RangeFrom<D>> for DimensionRange {
    #[inline]
    fn from(range: RangeFrom<D>) -> Self {
        Self::new(range.start, Dimension::Auto)
    }
}

impl<D: Into<Dimension>> From<RangeTo<D>> for DimensionRange {
    #[inline]
    fn from(range: RangeTo<D>) -> Self {
        Self::new(Dimension::Auto, range.end)
    }
}

impl<D: Into<Dimension>> From<RangeToInclusive<D>> for DimensionRange {
    #[inline]
    fn from(range: RangeToInclusive<D>) -> Self {
        Self::new(Dimension::Auto, range.end)
    }
}

impl From<RangeFull> for DimensionRange {
    #[inline]
    fn from(_: RangeFull) -> Self {
        Self::default()
    }
}

/// The smallest and largest size a box may take.
///
/// [`BoxConstraint::new`] puts no limit on either axis, which is where a
/// builder starts. [`BoxConstraint::default`] is all zeros: a box with no room,
/// as a build context holds before it is given any.
///
/// The struct carries no unit. The constraints a build context carries during
/// layout are in physical pixels; the ones given to `ConstrainedBox` are in
/// logical pixels.
#[derive(Default, Clone, Copy, PartialEq, Debug)]
pub struct BoxConstraint {
    pub min_width: f32,
    pub min_height: f32,
    pub max_width: f32,
    pub max_height: f32,
}

impl BoxConstraint {
    /// Creates a constraint that limits nothing: no minimum, and
    /// [`f32::MAX`] for both maximums.
    #[inline]
    pub fn new() -> Self {
        Self {
            min_width: 0.0,
            min_height: 0.0,
            max_width: f32::MAX,
            max_height: f32::MAX,
        }
    }

    pub fn min_width(mut self, min_width: f32) -> Self {
        self.min_width = min_width;
        self
    }

    pub fn min_height(mut self, min_height: f32) -> Self {
        self.min_height = min_height;
        self
    }

    pub fn max_width(mut self, max_width: f32) -> Self {
        self.max_width = max_width;
        self
    }

    pub fn max_height(mut self, max_height: f32) -> Self {
        self.max_height = max_height;
        self
    }

    /// Sets both width limits at once, replacing any set before.
    ///
    /// A single size is both the minimum and the maximum, a range gives one
    /// each, and [`Dimension::Auto`] or an open end of a range is no limit. See
    /// [`DimensionRange`] for what is accepted.
    ///
    /// A percentage is of the maximum width the constraint has at the time of
    /// the call. A constraint with no maximum, as [`BoxConstraint::new`] has,
    /// gives it nothing to be a part of, so it limits nothing; give
    /// `ConstrainedBox::width` the percentage to take it of the parent.
    ///
    /// ```
    /// use aimer_attribute::BoxConstraint;
    /// use aimer_attribute::dimension::NumberExt;
    ///
    /// let column = BoxConstraint::new().width(320..720);
    /// assert_eq!((column.min_width, column.max_width), (320.0, 720.0));
    ///
    /// let half = column.width(..50.pc());
    /// assert_eq!((half.min_width, half.max_width), (0.0, 360.0));
    /// ```
    #[inline]
    pub fn width(mut self, width: impl Into<DimensionRange>) -> Self {
        (self.min_width, self.max_width) = pixels(width.into(), self.max_width);
        self
    }

    /// Sets both height limits at once, replacing any set before.
    ///
    /// Values are read as by [`BoxConstraint::width`].
    #[inline]
    pub fn height(mut self, height: impl Into<DimensionRange>) -> Self {
        (self.min_height, self.max_height) = pixels(height.into(), self.max_height);
        self
    }
}

/// The minimum and maximum a range stands for within `room`.
#[inline]
fn pixels(range: DimensionRange, room: f32) -> (f32, f32) {
    let value = |size: Dimension, open: f32| match size {
        Dimension::Px(value) => value,
        Dimension::Percent(percent) if room <= LARGEST_LIMIT => room * (percent / 100.0),
        Dimension::Percent(_) | Dimension::Auto => open,
    };
    (value(range.min, 0.0), value(range.max, f32::MAX))
}

#[cfg(test)]
mod tests {
    use super::{BoxConstraint, DimensionRange};
    use crate::dimension::{Dimension, NumberExt};

    #[test]
    fn new_has_no_upper_limit_and_a_minimum_does_not_close_the_box() {
        let constraint = BoxConstraint::new().min_width(100.0);

        assert_eq!(constraint.min_width, 100.0);
        assert_eq!(constraint.min_height, 0.0);
        assert_eq!((constraint.max_width, constraint.max_height), (f32::MAX, f32::MAX));
    }

    #[test]
    fn a_range_sets_both_limits_of_its_axis_only() {
        let constraint = BoxConstraint::new().width(10.0..20.0).height(30.0..=40.0);

        assert_eq!((constraint.min_width, constraint.max_width), (10.0, 20.0));
        assert_eq!((constraint.min_height, constraint.max_height), (30.0, 40.0));
    }

    #[test]
    fn an_open_side_of_a_range_replaces_the_earlier_limit_with_none() {
        let constraint = BoxConstraint::new().min_width(5.0).max_width(9.0);

        let capped = constraint.width(..20.0);
        assert_eq!((capped.min_width, capped.max_width), (0.0, 20.0));
        let floored = constraint.width(10.0..);
        assert_eq!((floored.min_width, floored.max_width), (10.0, f32::MAX));
        let open = constraint.width(..);
        assert_eq!((open.min_width, open.max_width), (0.0, f32::MAX));
    }

    #[test]
    fn a_single_dimension_is_both_limits() {
        let limits = |constraint: BoxConstraint| (constraint.min_width, constraint.max_width);

        assert_eq!(limits(BoxConstraint::new().width(300)), (300.0, 300.0));
        assert_eq!(limits(BoxConstraint::new().width(300.5)), (300.5, 300.5));
        assert_eq!(limits(BoxConstraint::new().width(Dimension::Px(40.0))), (40.0, 40.0));
        assert_eq!(limits(BoxConstraint::new().width(9).width(Dimension::Auto)), (0.0, f32::MAX));
    }

    #[test]
    fn a_percentage_is_of_the_maximum_already_there() {
        let room = BoxConstraint::new().max_width(800.0);

        let narrowed = room.width(25.pc()..50.pc());
        assert_eq!((narrowed.min_width, narrowed.max_width), (200.0, 400.0));
        let unbounded = BoxConstraint::new().width(50.pc());
        assert_eq!((unbounded.min_width, unbounded.max_width), (0.0, f32::MAX));
    }

    #[test]
    fn every_kind_of_range_says_which_ends_are_open() {
        let ends = |range: DimensionRange| (range.min, range.max);
        let (a, b, auto) = (Dimension::Px(1.0), Dimension::Px(2.0), Dimension::Auto);

        assert_eq!(ends((a..b).into()), (a, b));
        assert_eq!(ends((a..=b).into()), (a, b));
        assert_eq!(ends((a..).into()), (a, auto));
        assert_eq!(ends((..b).into()), (auto, b));
        assert_eq!(ends((..=b).into()), (auto, b));
        assert_eq!(ends((..).into()), (auto, auto));
        assert_eq!(ends((1..2).into()), (a, b));
        assert_eq!(ends(a.into()), (a, a));
    }

    #[test]
    fn default_stays_all_zero() {
        let constraint = BoxConstraint::default();

        assert_eq!((constraint.max_width, constraint.max_height), (0.0, 0.0));
    }
}
