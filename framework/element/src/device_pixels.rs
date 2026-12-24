//! Placing logical lengths on whole device pixels.
//!
//! Layout is done in logical pixels, and the renderer multiplies by the device
//! scale. Only what must not land between two device pixels, such as an edge
//! shared by two boxes or the baseline of a line of text, is rounded, and it is
//! rounded here so that every caller does it the same way.

/// The device scale to round with: `1.0` for one that is not usable.
#[inline]
fn usable(device_scale: f32) -> f32 {
    if device_scale.is_finite() && device_scale > 0.0 {
        device_scale
    } else {
        1.0
    }
}

/// Moves the logical `value` to the nearest whole device pixel.
///
/// A `device_scale` that is not positive and finite counts as `1.0`, and a
/// `value` that is not finite is returned as it is.
///
/// # Examples
///
/// ```
/// use aimer_element::snap_to_device_pixel;
///
/// assert_eq!(snap_to_device_pixel(10.4, 1.0), 10.0);
/// assert_eq!(snap_to_device_pixel(10.4, 2.0), 10.5);
/// ```
#[inline]
pub fn snap_to_device_pixel(value: f32, device_scale: f32) -> f32 {
    let scale = usable(device_scale);
    (value * scale).round() / scale
}

/// Grows the logical `value` to the next whole device pixel.
///
/// Treats an unusable `device_scale` as [`snap_to_device_pixel`] does.
///
/// # Examples
///
/// ```
/// use aimer_element::ceil_to_device_pixel;
///
/// assert_eq!(ceil_to_device_pixel(10.1, 1.0), 11.0);
/// assert_eq!(ceil_to_device_pixel(10.1, 2.0), 10.5);
/// ```
#[inline]
pub fn ceil_to_device_pixel(value: f32, device_scale: f32) -> f32 {
    let scale = usable(device_scale);
    (value * scale).ceil() / scale
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_snapped_value_is_a_whole_number_of_device_pixels() {
        for scale in [1.0, 1.25, 1.5, 2.0, 3.0] {
            for step in 0..200 {
                let value = step as f32 * 0.37 - 20.0;
                let device = snap_to_device_pixel(value, scale) * scale;
                assert!(
                    (device - device.round()).abs() < 1e-3,
                    "{value} at {scale} is {device} device pixels"
                );
                assert!(
                    (device - value * scale).abs() <= 0.5 + 1e-3,
                    "{value} at {scale} moved too far"
                );
                assert!(
                    ceil_to_device_pixel(value, scale) >= value - 1e-4,
                    "{value} at {scale} shrank"
                );
            }
        }
    }

    #[test]
    fn an_unusable_scale_counts_as_one() {
        for scale in [0.0, -2.0, f32::NAN, f32::INFINITY] {
            assert_eq!(snap_to_device_pixel(10.4, scale), 10.0);
            assert_eq!(ceil_to_device_pixel(10.4, scale), 11.0);
        }
    }

    #[test]
    fn a_value_that_is_not_finite_is_kept() {
        assert_eq!(snap_to_device_pixel(f32::INFINITY, 2.0), f32::INFINITY);
        assert!(snap_to_device_pixel(f32::NAN, 2.0).is_nan());
    }
}
