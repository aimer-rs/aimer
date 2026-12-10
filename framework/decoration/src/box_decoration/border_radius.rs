//! [`BorderRadius`], per-corner rounding for boxes.

use aimer_attribute::Dimension;

use crate::border::resolve_dim;

/// The shape of a rounded corner.
///
/// # Examples
///
/// ```
/// use aimer_decoration::{BorderRadius, CornerStyle};
///
/// let squircle = BorderRadius::all(16).style(CornerStyle::Continuous);
/// ```
#[derive(Default, Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum CornerStyle {
    /// A quarter circle that starts one radius from the corner.
    #[default]
    Circular,
    /// The corner Apple platforms call continuous, following the path of
    /// SwiftUI's `RoundedRectangle(style: .continuous)`: it starts about 1.53
    /// radii from the corner and eases into the curve, so there is no visible
    /// join with the straight edge. A side without that much room shortens the
    /// curve along that side only. With the radius at half the box the result
    /// is close to a circle but not one; use [`CornerStyle::Circular`] for a
    /// true circle.
    ///
    /// Corners of different sizes lay out as in SwiftUI's
    /// `UnevenRoundedRectangle`. A corner may be larger than half a side if the
    /// corner next to it leaves room, up to the whole side next to a square
    /// one. When two corners cannot both fit, they are limited along the top and
    /// bottom first, then along the left and right, and a side too short for
    /// both curves is split in proportion to their radii. [`CornerStyle::Circular`]
    /// instead stops every corner at half the shorter side.
    Continuous,
}

impl CornerStyle {
    /// A resolved radius as the renderer reads it: negative for continuous.
    /// A negative input is square in either style.
    #[inline(always)]
    fn encode(self, radius: f32) -> f32 {
        if radius < 0.0 {
            0.0
        } else if matches!(self, Self::Continuous) && radius > 0.0 {
            -radius
        } else {
            radius
        }
    }
}

/// Per-corner radii usable directly as a [`crate::Decoration`].
/// Containers clip children to these radii and round their fallback background.
/// Without a background this paints nothing; paint-only decoration wrappers
/// do not apply child clipping. Zero radii still declare a rectangular clip.
#[derive(Default, Clone, Copy, PartialEq, Debug, Hash)]
pub struct BorderRadius {
    /// Radius of the top-left corner.
    pub top_left: Dimension,
    /// Radius of the top-right corner.
    pub top_right: Dimension,
    /// Radius of the bottom-right corner.
    pub bottom_right: Dimension,
    /// Radius of the bottom-left corner.
    pub bottom_left: Dimension,
    /// The shape of all four corners.
    pub style: CornerStyle,
}

impl BorderRadius {

    /// Applies the same radius to all four corners.
    #[inline]
    pub fn all(radius: impl Into<Dimension>) -> Self {
        let radius = radius.into();
        Self {
            bottom_left: radius,
            bottom_right:radius,
            top_left: radius,
            top_right: radius,
            style: CornerStyle::Circular,
        }

    }

    /// Creates a radius with all corners square.
    #[inline]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the top-left radius.
    #[inline]
    pub fn top_left(mut self, top_left: impl Into<Dimension>) -> Self {
        self.top_left = top_left.into();
        self
    }

    /// Sets the top-right radius.
    #[inline]
    pub fn top_right(mut self, top_right: impl Into<Dimension>) -> Self {
        self.top_right = top_right.into();
        self
    }

    /// Sets the bottom-right radius.
    #[inline]
    pub fn bottom_right(mut self, bottom_right: impl Into<Dimension>) -> Self {
        self.bottom_right = bottom_right.into();
        self
    }

    /// Sets the bottom-left radius.
    #[inline]
    pub fn bottom_left(mut self, bottom_left: impl Into<Dimension>) -> Self {
        self.bottom_left = bottom_left.into();
        self
    }

    /// Sets the shape of all four corners.
    #[inline]
    pub fn style(mut self, style: CornerStyle) -> Self {
        self.style = style;
        self
    }

    /// Resolves the radii to physical pixels as `[top_left, top_right, bottom_right,
    /// bottom_left]`.
    ///
    /// The sign carries the [`CornerStyle`] to the renderer: continuous corners
    /// resolve to negative values. A negative radius resolves to `0.0`.
    ///
    /// `Px` values are multiplied by `scale`. `Percent` values are taken from
    /// `box_width` for the top corners and from `box_height` for the bottom corners.
    #[inline]
    pub fn resolve(&self, box_width: f32, box_height: f32, scale: f32) -> [f32; 4] {
        let style = self.style;
        [
            style.encode(resolve_dim(self.top_left, box_width, scale)),
            style.encode(resolve_dim(self.top_right, box_width, scale)),
            style.encode(resolve_dim(self.bottom_right, box_height, scale)),
            style.encode(resolve_dim(self.bottom_left, box_height, scale)),
        ]
    }
}

impl From<i32> for BorderRadius {
    fn from(value: i32) -> Self {
        BorderRadius {
            top_left: value.into(),
            top_right: value.into(),
            bottom_right: value.into(),
            bottom_left: value.into(),
            style: CornerStyle::Circular,
        }
    }
}

impl From<f32> for BorderRadius {
    fn from(value: f32) -> Self {
        BorderRadius {
            top_left: value.into(),
            top_right: value.into(),
            bottom_right: value.into(),
            bottom_left: value.into(),
            style: CornerStyle::Circular,
        }
    }
}

impl From<(f32, f32, f32, f32)> for BorderRadius {
    fn from((tl, tr, br, bl): (f32, f32, f32, f32)) -> Self {
        BorderRadius {
            top_left: tl.into(),
            top_right: tr.into(),
            bottom_right: br.into(),
            bottom_left: bl.into(),
            style: CornerStyle::Circular,
        }
    }
}

impl From<(i32, i32, i32, i32)> for BorderRadius {
    fn from((tl, tr, br, bl): (i32, i32, i32, i32)) -> Self {
        BorderRadius {
            top_left: tl.into(),
            top_right: tr.into(),
            bottom_right: br.into(),
            bottom_left: bl.into(),
            style: CornerStyle::Circular,
        }
    }
}

#[cfg(test)]
mod tests {
    use aimer_attribute::ResolvedSize;

    use super::*;
    use crate::{BoxDecoration, Decoration};
    use crate::border::{BorderSlice, BoxBorder};

    const SIZE: ResolvedSize = ResolvedSize { width: 100.0, height: 100.0 };

    #[test]
    fn corners_are_circular_unless_asked_otherwise() {
        assert_eq!(BorderRadius::all(8.0).style, CornerStyle::Circular);
        assert_eq!(BorderRadius::from(8.0).resolve(100.0, 100.0, 2.0), [16.0; 4]);
    }

    #[test]
    fn a_continuous_corner_resolves_to_a_negative_radius() {
        let radius = BorderRadius::new().top_left(8.0).bottom_right(4.0).style(CornerStyle::Continuous);
        assert_eq!(radius.resolve(100.0, 100.0, 2.0), [-16.0, 0.0, -8.0, 0.0]);
        assert_eq!(radius.child_clip_radius(SIZE, 2.0), Some([-8.0, 0.0, -4.0, 0.0]));
    }

    #[test]
    fn a_negative_radius_is_square_in_either_style() {
        for style in [CornerStyle::Circular, CornerStyle::Continuous] {
            let radius = BorderRadius::all(-4.0).style(style);
            assert_eq!(radius.resolve(100.0, 100.0, 1.0), [0.0; 4], "{style:?}");
        }
    }

    #[test]
    fn the_style_is_part_of_equality() {
        let circular = BorderRadius::all(8.0);
        assert_ne!(circular, circular.style(CornerStyle::Continuous));
    }

    #[test]
    fn a_border_shrinks_the_child_clip_and_keeps_its_style() {
        let decoration = BoxDecoration::new()
            .border(BoxBorder::all(BorderSlice::new().stroke(3.0)))
            .border_radius(BorderRadius::all(10.0).style(CornerStyle::Continuous));
        assert_eq!(decoration.child_clip_radius(SIZE, 1.0), Some([-7.0; 4]));
        let thick = BoxDecoration::new()
            .border(BoxBorder::all(BorderSlice::new().stroke(30.0)))
            .border_radius(BorderRadius::all(10.0).style(CornerStyle::Continuous));
        assert_eq!(thick.child_clip_radius(SIZE, 1.0), Some([0.0; 4]));
    }
}
