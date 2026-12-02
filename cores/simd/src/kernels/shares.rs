#[cfg(all(
    not(feature = "force-scalar"),
    any(target_arch = "aarch64", target_arch = "x86_64")
))]
use crate::simd_traits::{Simd, SimdCompare, SimdDiv, SimdMul, SimdSelect};

/// Sums the positive entries of `values`; zeros, negatives and NaN are skipped.
///
/// This is the `total` that [`distribute_shares_f32`] expects.
///
/// It is a scalar loop on every target: entries are added one at a time in
/// slice order, so the rounding does not depend on a lane width. Like that
/// function, it is neither generic nor `#[inline]` so that debug builds run it
/// optimized.
///
/// ```
/// assert_eq!(aimer_simd::kernels::positive_sum_f32(&[1.0, -1.0, 3.0]), 4.0);
/// ```
pub fn positive_sum_f32(values: &[f32]) -> f32 {
    let mut total = 0.0;
    for &value in values {
        if value > 0.0 {
            total += value;
        }
    }
    total
}

/// Splits `amount` among the positive entries of `values`, in place.
///
/// `total` is the sum of the positive weights, usually from
/// [`positive_sum_f32`]. Each entry is rewritten as follows:
///
/// - positive: `amount * (value / total)`;
/// - zero (either sign) or NaN: `-0.0`;
/// - negative: left unchanged.
///
/// Uses NEON on AArch64, SSE2 on x86_64, and scalar arithmetic elsewhere or
/// with `force-scalar`. Partial vectors use scalar arithmetic. No allocation or
/// vector alignment is required.
///
/// This function is deliberately neither generic nor `#[inline]`: it must be
/// compiled in this crate, which is optimized even in debug builds.
///
/// ```
/// let mut weights = [1.0, -1.0, 3.0];
/// aimer_simd::kernels::distribute_shares_f32(&mut weights, 200.0, 4.0);
/// assert_eq!(weights, [50.0, -1.0, 150.0]);
/// ```
pub fn distribute_shares_f32(values: &mut [f32], amount: f32, total: f32) {
    #[cfg(all(not(feature = "force-scalar"), target_arch = "aarch64"))]
    {
        distribute_with::<crate::backend::Neon>(values, amount, total);
    }
    #[cfg(all(not(feature = "force-scalar"), target_arch = "x86_64"))]
    {
        distribute_with::<crate::backend::Sse2>(values, amount, total);
    }
    #[cfg(any(
        feature = "force-scalar",
        not(any(target_arch = "aarch64", target_arch = "x86_64"))
    ))]
    {
        distribute_scalar(values, amount, total);
    }
}

#[cfg(all(
    not(feature = "force-scalar"),
    any(target_arch = "aarch64", target_arch = "x86_64")
))]
#[inline]
fn distribute_with<K>(values: &mut [f32], amount: f32, total: f32)
where
    K: Simd<f32, 4>
        + SimdMul<f32, 4>
        + SimdDiv<f32, 4>
        + SimdCompare<f32, 4>
        + SimdSelect<f32, 4>,
{
    let (blocks, tail) = values.as_chunks_mut::<4>();
    // Short rows never fill a vector, so they skip the splats too.
    if !blocks.is_empty() {
        let amount_lanes = K::splat(amount);
        let total_lanes = K::splat(total);
        let zero = K::splat(0.0);
        let negative_zero = K::splat(-0.0);
        for block in blocks {
            let weights = K::load(block);
            let shares = K::mul(amount_lanes, K::div(weights, total_lanes));
            // NaN compares false both ways, so it joins the zeros.
            let rest = K::select(K::gt(zero, weights), weights, negative_zero);
            K::store(K::select(K::gt(weights, zero), shares, rest), block);
        }
    }
    distribute_scalar(tail, amount, total);
}

#[inline]
fn distribute_scalar(values: &mut [f32], amount: f32, total: f32) {
    for value in values {
        if *value > 0.0 {
            *value = amount * (*value / total);
        } else if *value == 0.0 || value.is_nan() {
            *value = -0.0;
        }
    }
}


#[cfg(test)]
mod tests {
    use super::{distribute_shares_f32, positive_sum_f32};

    #[test]
    fn positive_sum_adds_only_positive_entries_in_slice_order() {
        assert_eq!(positive_sum_f32(&[]).to_bits(), 0.0_f32.to_bits());
        assert_eq!(
            positive_sum_f32(&[-1.0, -0.0, 0.0, f32::NAN, f32::NEG_INFINITY]).to_bits(),
            0.0_f32.to_bits()
        );
        assert_eq!(positive_sum_f32(&[1.0, -5.0, 2.5, f32::NAN, 4.0]), 7.5);
        assert_eq!(positive_sum_f32(&[f32::MAX, f32::MAX]), f32::INFINITY);

        // Each 1.0 is lost against 2^24 only when it is added after it, one at a
        // time; any reordering of the additions changes the result.
        let large = 16_777_216.0_f32;
        assert_eq!(positive_sum_f32(&[large, 1.0, 1.0, 1.0, 1.0]), large);
        assert_eq!(positive_sum_f32(&[1.0, 1.0, 1.0, 1.0, large]), large + 4.0);
    }

    fn reference(value: f32, amount: f32, total: f32) -> f32 {
        if value > 0.0 {
            amount * (value / total)
        } else if value == 0.0 || value.is_nan() {
            -0.0
        } else {
            value
        }
    }

    #[test]
    fn shares_match_scalar_reference_for_every_lane_kind_length_and_offset() {
        let pattern = [
            1.0,
            -1.0,
            0.0,
            2.5,
            -0.0,
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::MIN_POSITIVE,
            f32::MAX,
            -f32::NAN,
        ];
        for (amount, total) in [(300.0, 3.5), (0.0, 1.0), (f32::MAX, f32::INFINITY)] {
            for len in 0..=33 {
                for offset in 0..4 {
                    let mut storage = vec![99.0_f32; len + 8];
                    for index in 0..len {
                        storage[offset + index] = pattern[index % pattern.len()];
                    }
                    let mut expected = storage.clone();
                    for value in &mut expected[offset..offset + len] {
                        *value = reference(*value, amount, total);
                    }

                    distribute_shares_f32(&mut storage[offset..offset + len], amount, total);

                    for (index, (actual, expected)) in storage.iter().zip(&expected).enumerate() {
                        // A NaN result (infinite share of an infinite total) has no
                        // portable payload; every other lane is bit-exact.
                        assert!(
                            actual.to_bits() == expected.to_bits()
                                || (actual.is_nan() && expected.is_nan()),
                            "len {len}, offset {offset}, index {index}: {actual:?} != {expected:?}"
                        );
                    }
                }
            }
        }
    }
}
