//! The sign of a corner radius is its style.
//!
//! Radii travel as plain `[f32; 4]` from widgets to shaders. A positive radius
//! is a circular arc and a negative one is a continuous (Apple style) corner of
//! that size, so the style reaches every shape and clip without widening any
//! instance. Code that changes the size of a radius has to keep its sign, which
//! is what these functions do.

/// Bounds the size of `radius` to `0.0..=max`, keeping its style.
///
/// A nonfinite radius becomes square, and so does every radius when `max` is
/// not positive.
#[inline]
pub fn clamp_radius(radius: f32, max: f32) -> f32 {
    if !radius.is_finite() || !(max > 0.0) {
        0.0
    } else if radius < 0.0 {
        radius.max(-max)
    } else {
        radius.min(max)
    }
}

/// Bounds `radius` to what a `width` by `height` box can show, keeping its
/// style. An empty or NaN box makes it square.
///
/// A circular corner reaches at most half the shorter side. A continuous one may
/// pass that when its neighbours leave room, which the shaders work out from all
/// four, so it is only bounded to the longer side: anything larger draws the
/// same.
#[inline]
pub fn clamp_radius_to_box(radius: f32, width: f32, height: f32) -> f32 {
    if !(width > 0.0 && height > 0.0) {
        return 0.0;
    }
    clamp_radius(
        radius,
        if radius < 0.0 {
            width.max(height)
        } else {
            width.min(height) * 0.5
        },
    )
}

/// Shrinks the size of `radius` by `inset`, stopping at square and keeping its
/// style. A NaN radius becomes square.
///
/// This is the radius of the edge `inset` inside a rounded edge.
#[inline(always)]
pub fn inset_radius(radius: f32, inset: f32) -> f32 {
    // Written without `abs`, `max` and `copysign`: containers ask for this on
    // every geometry query, and a debug build calls each of those.
    if radius >= 0.0 {
        let shrunk = radius - inset;
        if shrunk > 0.0 { shrunk } else { 0.0 }
    } else {
        let shrunk = radius + inset;
        if shrunk < 0.0 { shrunk } else { 0.0 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamping_bounds_the_size_of_either_style() {
        assert_eq!(clamp_radius(40.0, 16.0), 16.0);
        assert_eq!(clamp_radius(-40.0, 16.0), -16.0);
        assert_eq!(clamp_radius(-8.0, 16.0), -8.0);
        for radius in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert_eq!(clamp_radius(radius, 16.0), 0.0, "{radius}");
        }
        for max in [0.0, -1.0, f32::NAN] {
            assert_eq!(clamp_radius(-8.0, max), 0.0, "{max}");
        }
    }

    #[test]
    fn a_box_bounds_a_continuous_corner_by_its_longer_side() {
        assert_eq!(clamp_radius_to_box(100.0, 300.0, 80.0), 40.0);
        assert_eq!(clamp_radius_to_box(-100.0, 300.0, 80.0), -100.0);
        assert_eq!(clamp_radius_to_box(-500.0, 80.0, 300.0), -300.0);
        for (width, height) in [(0.0, 80.0), (80.0, -1.0), (f32::NAN, 80.0)] {
            assert_eq!(clamp_radius_to_box(-8.0, width, height), 0.0, "{width}x{height}");
        }
        assert_eq!(clamp_radius_to_box(f32::NAN, 80.0, 80.0), 0.0);
    }

    #[test]
    fn insetting_shrinks_either_style_down_to_square() {
        assert_eq!(inset_radius(10.0, 3.0), 7.0);
        assert_eq!(inset_radius(-10.0, 3.0), -7.0);
        assert_eq!(inset_radius(2.0, 3.0), 0.0);
        assert_eq!(inset_radius(-2.0, 3.0), 0.0);
        assert_eq!(inset_radius(f32::NAN, 3.0), 0.0);
    }
}
