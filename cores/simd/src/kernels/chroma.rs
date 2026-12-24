//! Totalling the colorful pixels of an RGBA8 image, as used to find its accent color.

/// Which pixels of an image [`chroma_sums_rgba8`] counts.
///
/// Chroma is the largest of red, green and blue less the smallest. Luma is
/// `299 * red + 587 * green + 114 * blue`, so it runs from 0 to 255,000.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChromaFilter {
    /// A pixel with less alpha than this is not visible and is left out of
    /// every total.
    pub min_alpha: u8,
    /// A visible pixel with less chroma than this is too gray to be colorful.
    pub min_chroma: u8,
    /// The darkest luma, inclusive, a colorful pixel may have.
    pub min_luma: u32,
    /// The lightest luma, inclusive, a colorful pixel may have.
    pub max_luma: u32,
}

/// What [`chroma_sums_rgba8`] adds up.
///
/// `red / weight`, `green / weight` and `blue / weight` are the mean color of
/// the colorful pixels, each weighted by its chroma squared.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ChromaSums {
    /// How many pixels are visible.
    pub visible: u64,
    /// How many of the visible pixels are colorful.
    pub colorful: u64,
    /// The chroma squared of every colorful pixel.
    pub weight: u64,
    /// Red times weight, over the colorful pixels.
    pub red: u64,
    /// Green times weight, over the colorful pixels.
    pub green: u64,
    /// Blue times weight, over the colorful pixels.
    pub blue: u64,
}

impl ChromaSums {
    fn add(&mut self, other: Self) {
        self.visible += other.visible;
        self.colorful += other.colorful;
        self.weight += other.weight;
        self.red += other.red;
        self.green += other.green;
        self.blue += other.blue;
    }
}

/// Pixels handled before the 32-bit lane counters are moved into the 64-bit
/// totals, well before a lane could overflow.
#[cfg(all(
    not(feature = "force-scalar"),
    target_endian = "little",
    any(target_arch = "aarch64", target_arch = "x86_64")
))]
const BLOCK_PIXELS: usize = 1 << 20;

/// Totals the visible and colorful pixels of tightly packed RGBA8 `pixels`.
///
/// Four pixels are handled at a time with NEON or SSE2, and the rest one by
/// one. It is neither generic nor `#[inline]` so that debug builds run it
/// optimized.
///
/// # Panics
///
/// Panics if `pixels` is not a whole number of four-byte pixels.
///
/// ```
/// use aimer_simd::kernels::{ChromaFilter, chroma_sums_rgba8};
///
/// let filter = ChromaFilter { min_alpha: 128, min_chroma: 26, min_luma: 0, max_luma: 255_000 };
/// // A red pixel, a gray one and a transparent one.
/// let sums = chroma_sums_rgba8(&[200, 0, 0, 255, 90, 90, 90, 255, 0, 255, 0, 0], filter);
/// assert_eq!((sums.visible, sums.colorful), (2, 1));
/// assert_eq!(sums.red / sums.weight, 200);
/// ```
pub fn chroma_sums_rgba8(pixels: &[u8], filter: ChromaFilter) -> ChromaSums {
    assert!(pixels.len().is_multiple_of(4), "RGBA8 pixels are four bytes each");

    #[cfg(all(
        not(feature = "force-scalar"),
        target_endian = "little",
        any(target_arch = "aarch64", target_arch = "x86_64")
    ))]
    {
        let vector_end = pixels.len() / 16 * 16;
        let (vectors, tail) = pixels.split_at(vector_end);
        let mut sums = scalar(tail, filter);
        for block in vectors.chunks(BLOCK_PIXELS * 4) {
            sums.add(vector(block, filter));
        }
        sums
    }

    #[cfg(not(all(
        not(feature = "force-scalar"),
        target_endian = "little",
        any(target_arch = "aarch64", target_arch = "x86_64")
    )))]
    scalar(pixels, filter)
}

fn scalar(pixels: &[u8], filter: ChromaFilter) -> ChromaSums {
    let mut sums = ChromaSums::default();
    for pixel in pixels.as_chunks::<4>().0 {
        let (red, green, blue) = (pixel[0], pixel[1], pixel[2]);
        if pixel[3] < filter.min_alpha {
            continue;
        }
        sums.visible += 1;
        let chroma = red.max(green).max(blue) - red.min(green).min(blue);
        let luma = 299 * u32::from(red) + 587 * u32::from(green) + 114 * u32::from(blue);
        if chroma < filter.min_chroma || luma < filter.min_luma || luma > filter.max_luma {
            continue;
        }
        let weight = u64::from(chroma) * u64::from(chroma);
        sums.colorful += 1;
        sums.weight += weight;
        sums.red += u64::from(red) * weight;
        sums.green += u64::from(green) * weight;
        sums.blue += u64::from(blue) * weight;
    }
    sums
}

/// `pixels` is a whole number of sixteen-byte vectors, no more than
/// `BLOCK_PIXELS` pixels.
#[cfg(all(not(feature = "force-scalar"), target_endian = "little", target_arch = "aarch64"))]
fn vector(pixels: &[u8], filter: ChromaFilter) -> ChromaSums {
    use core::arch::aarch64::*;

    // SAFETY: NEON is baseline on AArch64. Each chunk supplies sixteen readable
    // bytes, and the load permits byte alignment.
    unsafe {
        let low_byte = vdupq_n_u32(0xff);
        let min_alpha = vdupq_n_u32(u32::from(filter.min_alpha));
        let min_chroma = vdupq_n_u32(u32::from(filter.min_chroma));
        let min_luma = vdupq_n_u32(filter.min_luma);
        let max_luma = vdupq_n_u32(filter.max_luma);

        let mut visible = vdupq_n_u32(0);
        let mut colorful = vdupq_n_u32(0);
        let mut weights = vdupq_n_u64(0);
        let mut reds = vdupq_n_u64(0);
        let mut greens = vdupq_n_u64(0);
        let mut blues = vdupq_n_u64(0);

        for chunk in pixels.as_chunks::<16>().0 {
            // One pixel to a lane, red in its lowest byte.
            let lanes = vreinterpretq_u32_u8(vld1q_u8(chunk.as_ptr()));
            let red = vandq_u32(lanes, low_byte);
            let green = vandq_u32(vshrq_n_u32::<8>(lanes), low_byte);
            let blue = vandq_u32(vshrq_n_u32::<16>(lanes), low_byte);
            let alpha = vshrq_n_u32::<24>(lanes);

            let chroma = vsubq_u32(
                vmaxq_u32(vmaxq_u32(red, green), blue),
                vminq_u32(vminq_u32(red, green), blue),
            );
            let luma = vmlaq_n_u32(vmlaq_n_u32(vmulq_n_u32(red, 299), green, 587), blue, 114);

            let is_visible = vcgeq_u32(alpha, min_alpha);
            let is_colorful = vandq_u32(
                vandq_u32(is_visible, vcgeq_u32(chroma, min_chroma)),
                vandq_u32(vcgeq_u32(luma, min_luma), vcleq_u32(luma, max_luma)),
            );
            // A true lane is all ones, which is -1: subtracting it counts one.
            visible = vsubq_u32(visible, is_visible);
            colorful = vsubq_u32(colorful, is_colorful);

            // At most 255 * 255 * 255, so each product fits its lane.
            let weight = vandq_u32(vmulq_u32(chroma, chroma), is_colorful);
            weights = vpadalq_u32(weights, weight);
            reds = vpadalq_u32(reds, vmulq_u32(red, weight));
            greens = vpadalq_u32(greens, vmulq_u32(green, weight));
            blues = vpadalq_u32(blues, vmulq_u32(blue, weight));
        }

        ChromaSums {
            visible: vaddlvq_u32(visible),
            colorful: vaddlvq_u32(colorful),
            weight: vaddvq_u64(weights),
            red: vaddvq_u64(reds),
            green: vaddvq_u64(greens),
            blue: vaddvq_u64(blues),
        }
    }
}

/// `pixels` is a whole number of sixteen-byte vectors, no more than
/// `BLOCK_PIXELS` pixels.
#[cfg(all(not(feature = "force-scalar"), target_endian = "little", target_arch = "x86_64"))]
fn vector(pixels: &[u8], filter: ChromaFilter) -> ChromaSums {
    use core::arch::x86_64::*;

    // SAFETY: SSE2 is baseline on x86_64. Each chunk supplies sixteen readable
    // bytes, the load is unaligned, and the stores go to arrays of its size.
    unsafe {
        let low_byte = _mm_set1_epi32(0xff);
        // SSE2 only compares "greater than", so each lower bound is one less.
        // Every value here is far below i32::MAX, where signed order agrees.
        let alpha_floor = _mm_set1_epi32(i32::from(filter.min_alpha) - 1);
        let chroma_floor = _mm_set1_epi32(i32::from(filter.min_chroma) - 1);
        let luma_floor = _mm_set1_epi32(filter.min_luma.min(1 << 30) as i32 - 1);
        let luma_ceiling = _mm_set1_epi32(filter.max_luma.min(1 << 30) as i32);
        // Pairs of 16-bit factors for `_mm_madd_epi16`: red then green.
        let red_green_factors = _mm_set1_epi32((587 << 16) | 299);
        let blue_factor = _mm_set1_epi32(114);

        let mut visible = _mm_setzero_si128();
        let mut colorful = _mm_setzero_si128();
        let mut weights = _mm_setzero_si128();
        let mut reds = _mm_setzero_si128();
        let mut greens = _mm_setzero_si128();
        let mut blues = _mm_setzero_si128();

        // The four 32-bit lanes of `left * right`, added into two 64-bit totals.
        let add_products = |total: __m128i, left: __m128i, right: __m128i| {
            let even = _mm_mul_epu32(left, right);
            let odd = _mm_mul_epu32(_mm_srli_epi64::<32>(left), _mm_srli_epi64::<32>(right));
            _mm_add_epi64(total, _mm_add_epi64(even, odd))
        };
        let one = _mm_set1_epi32(1);

        for chunk in pixels.as_chunks::<16>().0 {
            // One pixel to a lane, red in its lowest byte.
            let lanes = _mm_loadu_si128(chunk.as_ptr().cast());
            let red = _mm_and_si128(lanes, low_byte);
            let green = _mm_and_si128(_mm_srli_epi32::<8>(lanes), low_byte);
            let blue = _mm_and_si128(_mm_srli_epi32::<16>(lanes), low_byte);
            let alpha = _mm_srli_epi32::<24>(lanes);

            // The upper bytes of each lane are zero, so a byte-wise maximum and
            // minimum are the lane's.
            let chroma = _mm_sub_epi32(
                _mm_max_epu8(_mm_max_epu8(red, green), blue),
                _mm_min_epu8(_mm_min_epu8(red, green), blue),
            );
            let red_green = _mm_or_si128(red, _mm_slli_epi32::<16>(green));
            let luma = _mm_add_epi32(
                _mm_madd_epi16(red_green, red_green_factors),
                _mm_madd_epi16(blue, blue_factor),
            );

            let is_visible = _mm_cmpgt_epi32(alpha, alpha_floor);
            let in_range = _mm_andnot_si128(_mm_cmpgt_epi32(luma, luma_ceiling), _mm_cmpgt_epi32(luma, luma_floor));
            let is_colorful = _mm_and_si128(
                _mm_and_si128(is_visible, _mm_cmpgt_epi32(chroma, chroma_floor)),
                in_range,
            );
            // A true lane is all ones, which is -1: subtracting it counts one.
            visible = _mm_sub_epi32(visible, is_visible);
            colorful = _mm_sub_epi32(colorful, is_colorful);

            let weight = _mm_and_si128(squared(chroma), is_colorful);
            weights = add_products(weights, weight, one);
            reds = add_products(reds, red, weight);
            greens = add_products(greens, green, weight);
            blues = add_products(blues, blue, weight);
        }

        let count = |lanes: __m128i| {
            let mut out = [0_u32; 4];
            _mm_storeu_si128(out.as_mut_ptr().cast(), lanes);
            out.iter().map(|&lane| u64::from(lane)).sum::<u64>()
        };
        let total = |lanes: __m128i| {
            let mut out = [0_u64; 2];
            _mm_storeu_si128(out.as_mut_ptr().cast(), lanes);
            out[0] + out[1]
        };

        ChromaSums {
            visible: count(visible),
            colorful: count(colorful),
            weight: total(weights),
            red: total(reds),
            green: total(greens),
            blue: total(blues),
        }
    }
}

/// Each 32-bit lane squared, for lanes no larger than 255.
#[cfg(all(not(feature = "force-scalar"), target_endian = "little", target_arch = "x86_64"))]
#[inline(always)]
fn squared(lanes: core::arch::x86_64::__m128i) -> core::arch::x86_64::__m128i {
    // SAFETY: SSE2 is baseline on x86_64. The upper half of each lane is zero,
    // so the pairwise product-and-add is just the lower half squared.
    unsafe { core::arch::x86_64::_mm_madd_epi16(lanes, lanes) }
}

#[cfg(test)]
mod tests {
    use core::hint::black_box;

    use aimer_time::Instant;

    use super::*;

    const ACCENT: ChromaFilter = ChromaFilter {
        min_alpha: 128,
        min_chroma: 26,
        min_luma: 20_400,
        max_luma: 239_700,
    };

    /// Bytes that look random but are the same on every run.
    fn noise(len: usize) -> Vec<u8> {
        let mut state = 0x2545_f491_u32;
        (0..len)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                (state >> 24) as u8
            })
            .collect()
    }

    #[test]
    fn matches_the_scalar_form_at_every_length() {
        let pixels = noise(4 * 1027);
        for count in (0..40).chain([255, 256, 257, 1027]) {
            let pixels = &pixels[..count * 4];
            assert_eq!(
                chroma_sums_rgba8(pixels, ACCENT),
                scalar(pixels, ACCENT),
                "{count} pixels"
            );
        }
    }

    #[test]
    fn each_bound_is_inclusive() {
        // Chroma 26, alpha 128 and a luma of exactly 299 * 26 + 701 * 0.
        let pixel = [26, 0, 0, 128].repeat(4);
        let exact = ChromaFilter {
            min_alpha: 128,
            min_chroma: 26,
            min_luma: 299 * 26,
            max_luma: 299 * 26,
        };
        assert_eq!(chroma_sums_rgba8(&pixel, exact).colorful, 4);
        for outside in [
            ChromaFilter {
                min_chroma: 27,
                ..exact
            },
            ChromaFilter {
                min_luma: 299 * 26 + 1,
                ..exact
            },
            ChromaFilter {
                max_luma: 299 * 26 - 1,
                ..exact
            },
        ] {
            let sums = chroma_sums_rgba8(&pixel, outside);
            assert_eq!((sums.visible, sums.colorful), (4, 0), "{outside:?}");
        }
        let hidden = ChromaFilter {
            min_alpha: 129,
            ..exact
        };
        assert_eq!(chroma_sums_rgba8(&pixel, hidden), ChromaSums::default());
    }

    #[test]
    fn the_largest_values_do_not_overflow() {
        let everything = ChromaFilter {
            min_alpha: 0,
            min_chroma: 0,
            min_luma: 0,
            max_luma: u32::MAX,
        };
        let count = BLOCK_LEN;
        let sums = chroma_sums_rgba8(&[255, 0, 255, 255].repeat(count), everything);
        let weight = 255 * 255 * count as u64;
        assert_eq!(
            sums,
            ChromaSums {
                visible: count as u64,
                colorful: count as u64,
                weight,
                red: 255 * weight,
                green: 0,
                blue: 255 * weight,
            }
        );
    }

    /// More pixels than one block of lane counters takes.
    const BLOCK_LEN: usize = (1 << 20) + 7;

    #[test]
    #[ignore = "manual scalar versus SIMD kernel benchmark"]
    fn profile_chroma_scalar_vs_simd() {
        for side in [48_usize, 96, 144, 288] {
            let pixels = noise(side * side * 4);
            let time = |kernel: fn(&[u8], ChromaFilter) -> ChromaSums| {
                let started = Instant::now();
                for _ in 0..500 {
                    black_box(kernel(black_box(&pixels), black_box(ACCENT)));
                }
                started.elapsed().as_secs_f64() * 1e6 / 500.0
            };
            let (plain, fast) = (time(scalar), time(chroma_sums_rgba8));
            println!(
                "{side:>3}px: scalar {plain:8.2} us; SIMD {fast:8.2} us; {:.1}x",
                plain / fast
            );
        }
    }
}
