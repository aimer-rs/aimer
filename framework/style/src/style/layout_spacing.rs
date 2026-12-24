use aimer_attribute::Dimension;

pub type Padding = LayoutSpacing;
pub type Margin = LayoutSpacing;

/// The four insets of a padding, margin or gap.
///
/// Every side starts at zero pixels. A side set to [`Dimension::Auto`] takes no
/// room either; resolve sides with [`Dimension::resolve_inset`].
#[derive(Clone, Copy, Debug, PartialEq, Hash)]
pub struct LayoutSpacing {
    pub top: Dimension,
    pub bottom: Dimension,
    pub left: Dimension,
    pub right: Dimension,
}

impl Default for LayoutSpacing {
    // Not derived: `Dimension::default()` is `Auto`, which means "fill the
    // parent" to everything but an inset.
    #[inline]
    fn default() -> Self {
        Self::all(ZERO)
    }
}

const ZERO: Dimension = Dimension::Px(0.0);

impl LayoutSpacing {
    #[inline]
    pub fn new() -> Self {
        Self::default()
    }

    #[inline]
    pub fn top(mut self, top: impl Into<Dimension>) -> Self {
        self.top = top.into();
        self
    }

    #[inline]
    pub fn bottom(mut self, bottom: impl Into<Dimension>) -> Self {
        self.bottom = bottom.into();
        self
    }

    #[inline]
    pub fn left(mut self, left: impl Into<Dimension>) -> Self {
        self.left = left.into();
        self
    }

    #[inline]
    pub fn right(mut self, right: impl Into<Dimension>) -> Self {
        self.right = right.into();
        self
    }

    /// For Top and Bottom
    #[inline]
    pub fn vertical(space: impl Into<Dimension>) -> Self {
        let space = space.into();
        Self {
            top: space,
            bottom: space,
            left: ZERO,
            right: ZERO,
        }
    }

    /// For Left and right
    #[inline]
    pub fn horizontal(space: impl Into<Dimension>) -> Self {
        let space = space.into();
        Self {
            left: space,
            right: space,
            top: ZERO,
            bottom: ZERO,
        }
    }

    #[inline]
    pub fn all(space: impl Into<Dimension>) -> Self {
        let space = space.into();
        Self {
            left: space,
            right: space,
            top: space,
            bottom: space,
        }
    }

    #[inline]
    pub fn only_left(space: impl Into<Dimension>) -> Self {
        Self {
            left: space.into(),
            ..Default::default()
        }
    }

    #[inline]
    pub fn only_right(space: impl Into<Dimension>) -> Self {
        Self {
            right: space.into(),
            ..Default::default()
        }
    }

    #[inline]
    pub fn only_top(space: impl Into<Dimension>) -> Self {
        Self {
            top: space.into(),
            ..Default::default()
        }
    }

    #[inline]
    pub fn only_bot(space: impl Into<Dimension>) -> Self {
        Self {
            bottom: space.into(),
            ..Default::default()
        }
    }
}

/// A number sets every side, in pixels. An array lists sides in the CSS order:
/// `[vertical, horizontal]` or `[top, right, bottom, left]`.
macro_rules! impl_from_number_for_layout_spacing {
    ($($t:ty),* $(,)?) => {
        $(
            impl From<$t> for LayoutSpacing {
                #[inline]
                fn from(value: $t) -> Self {
                    Self::all(Dimension::Px(value as f32))
                }
            }

            impl From<[$t; 2]> for LayoutSpacing {
                #[inline]
                fn from(value: [$t; 2]) -> Self {
                    value.map(|side| Dimension::Px(side as f32)).into()
                }
            }

            impl From<[$t; 4]> for LayoutSpacing {
                #[inline]
                fn from(value: [$t; 4]) -> Self {
                    value.map(|side| Dimension::Px(side as f32)).into()
                }
            }
        )*
    };
}

impl_from_number_for_layout_spacing!(u8, u16, u32, u64, u128, usize, i8, i16, i32, i64, i128, isize, f32, f64);

/// `[vertical, horizontal]`, as in CSS.
impl From<[Dimension; 2]> for LayoutSpacing {
    #[inline]
    fn from([vertical, horizontal]: [Dimension; 2]) -> Self {
        LayoutSpacing {
            top: vertical,
            bottom: vertical,
            left: horizontal,
            right: horizontal,
        }
    }
}

/// `[top, right, bottom, left]`, as in CSS.
impl From<[Dimension; 4]> for LayoutSpacing {
    #[inline]
    fn from([top, right, bottom, left]: [Dimension; 4]) -> Self {
        LayoutSpacing {
            top,
            bottom,
            left,
            right,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sides(spacing: LayoutSpacing) -> [Dimension; 4] {
        [spacing.top, spacing.right, spacing.bottom, spacing.left]
    }

    fn px(values: [f32; 4]) -> [Dimension; 4] {
        values.map(Dimension::Px)
    }

    #[test]
    fn unset_sides_are_zero_pixels_not_auto() {
        assert_eq!(sides(LayoutSpacing::new()), px([0.0; 4]));
        assert_eq!(sides(LayoutSpacing::vertical(2)), px([2.0, 0.0, 2.0, 0.0]));
        assert_eq!(sides(LayoutSpacing::horizontal(3)), px([0.0, 3.0, 0.0, 3.0]));
    }

    #[test]
    fn numbers_convert_to_every_side() {
        assert_eq!(sides(LayoutSpacing::from(4u8)), px([4.0; 4]));
        assert_eq!(sides(LayoutSpacing::from(1.5f32)), px([1.5; 4]));
        assert_eq!(sides(LayoutSpacing::from(2.5f64)), px([2.5; 4]));
    }

    #[test]
    fn arrays_follow_the_css_side_order() {
        assert_eq!(sides(LayoutSpacing::from([1, 2])), px([1.0, 2.0, 1.0, 2.0]));
        assert_eq!(sides(LayoutSpacing::from([1, 2, 3, 4])), px([1.0, 2.0, 3.0, 4.0]));
    }

    #[test]
    fn arrays_of_every_primitive_number_convert() {
        macro_rules! check {
            ($($t:ty),*) => {$(
                assert_eq!(
                    sides(LayoutSpacing::from([1 as $t, 2 as $t])),
                    px([1.0, 2.0, 1.0, 2.0]),
                );
                assert_eq!(
                    sides(LayoutSpacing::from([1 as $t, 2 as $t, 3 as $t, 4 as $t])),
                    px([1.0, 2.0, 3.0, 4.0]),
                );
            )*};
        }
        check!(u8, u16, u32, u64, u128, usize, i8, i16, i32, i64, i128, isize, f32, f64);
    }

    #[test]
    fn arrays_keep_negative_and_fractional_sides() {
        assert_eq!(sides(LayoutSpacing::from([-1.5, 0.5])), px([-1.5, 0.5, -1.5, 0.5]));
    }

    #[test]
    fn arrays_of_dimensions_keep_their_units() {
        let (a, b, c, d) = (
            Dimension::Px(1.0),
            Dimension::Percent(2.0),
            Dimension::Auto,
            Dimension::Px(4.0),
        );
        assert_eq!(sides(LayoutSpacing::from([a, b])), [a, b, a, b]);
        assert_eq!(sides(LayoutSpacing::from([a, b, c, d])), [a, b, c, d]);
    }
}
