//! Which rectangle contains a point.
//!
//! A hit test asks this of every candidate at a position. The rectangles are held as four
//! columns, one for each edge, so that four of them are compared at once: with NEON on AArch64,
//! with SSE2 on x86_64, and one at a time elsewhere or with the `force-scalar` feature. The
//! answers are the same on every backend.

use core::ops::Range;

#[cfg(all(not(feature = "force-scalar"), target_arch = "aarch64"))]
type Backend = crate::backend::Neon;
#[cfg(all(not(feature = "force-scalar"), target_arch = "x86_64"))]
type Backend = crate::backend::Sse2;

/// The index of the last rectangle of `within` that contains `(x, y)`, or `None`.
///
/// Rectangle `i` spans `min_x[i]..=max_x[i]` by `min_y[i]..=max_y[i]`, edges included. One
/// whose maximum is below its minimum contains nothing, and so does one with a NaN edge; a NaN
/// point is in no rectangle. A rectangle from `-inf` to `inf` on both axes contains every
/// other point, which lets a caller hold "everywhere" without testing for it.
///
/// Searching from the end suits columns in paint order, where the last is on top. The index
/// counts from the start of the columns, so to find the next one below, search again with the
/// range ending there. Taking the range, instead of columns already cut to it, keeps the
/// cutting out of an unoptimized caller. No allocation or vector alignment is required.
///
/// This function is deliberately neither generic nor `#[inline]`: it must be compiled in this
/// crate, which is optimized even in debug builds.
///
/// # Panics
///
/// Panics if the four columns do not have the same length, or `within` is not a range of them.
///
/// ```
/// use aimer_simd::kernels::rfind_rect_containing;
///
/// // Two overlapping rectangles, 0..=10 and 5..=15 on both axes.
/// let (min, max) = ([0.0, 5.0], [10.0, 15.0]);
///
/// assert_eq!(rfind_rect_containing(&min, &min, &max, &max, 0..2, 7.0, 7.0), Some(1));
/// assert_eq!(rfind_rect_containing(&min, &min, &max, &max, 0..1, 7.0, 7.0), Some(0));
/// assert_eq!(rfind_rect_containing(&min, &min, &max, &max, 0..2, 20.0, 20.0), None);
/// ```
pub fn rfind_rect_containing(
    min_x: &[f32],
    min_y: &[f32],
    max_x: &[f32],
    max_y: &[f32],
    within: Range<usize>,
    x: f32,
    y: f32,
) -> Option<usize> {
    let length = min_x.len();
    assert!(
        min_y.len() == length && max_x.len() == length && max_y.len() == length,
        "the four columns of rectangles must have the same length"
    );
    let start = within.start;
    let (min_x, min_y) = (&min_x[within.clone()], &min_y[within.clone()]);
    let (max_x, max_y) = (&max_x[within.clone()], &max_y[within]);

    #[cfg(all(not(feature = "force-scalar"), any(target_arch = "aarch64", target_arch = "x86_64")))]
    let found = rfind_by_four(min_x, min_y, max_x, max_y, x, y);
    #[cfg(any(feature = "force-scalar", not(any(target_arch = "aarch64", target_arch = "x86_64"))))]
    let found = rfind_one_by_one(min_x, min_y, max_x, max_y, x, y);

    found.map(|found| start + found)
}

/// Four rectangles at a time from the end, then the up to three left at the start.
#[cfg(all(not(feature = "force-scalar"), any(target_arch = "aarch64", target_arch = "x86_64")))]
#[inline]
fn rfind_by_four(min_x: &[f32], min_y: &[f32], max_x: &[f32], max_y: &[f32], x: f32, y: f32) -> Option<usize> {
    // `as_rchunks` puts the blocks against the end, where the search starts.
    let (head, min_x_blocks) = min_x.as_rchunks::<4>();
    let (_, min_y_blocks) = min_y.as_rchunks::<4>();
    let (_, max_x_blocks) = max_x.as_rchunks::<4>();
    let (_, max_y_blocks) = max_y.as_rchunks::<4>();
    let blocks = min_x_blocks
        .iter()
        .zip(min_y_blocks)
        .zip(max_x_blocks)
        .zip(max_y_blocks);

    for (block, (((min_x, min_y), max_x), max_y)) in blocks.enumerate().rev() {
        let lanes = Backend::rects_containing(min_x, min_y, max_x, max_y, x, y);
        if lanes != 0 {
            let last_lane = (u32::BITS - 1 - lanes.leading_zeros()) as usize;
            return Some(head.len() + block * 4 + last_lane);
        }
    }
    let head = head.len();
    rfind_one_by_one(&min_x[..head], &min_y[..head], &max_x[..head], &max_y[..head], x, y)
}

#[inline]
fn rfind_one_by_one(min_x: &[f32], min_y: &[f32], max_x: &[f32], max_y: &[f32], x: f32, y: f32) -> Option<usize> {
    (0..min_x.len())
        .rev()
        .find(|&at| min_x[at] <= x && x <= max_x[at] && min_y[at] <= y && y <= max_y[at])
}

#[cfg(test)]
mod tests {
    use super::rfind_rect_containing;

    #[derive(Default)]
    struct Columns {
        min_x: Vec<f32>,
        min_y: Vec<f32>,
        max_x: Vec<f32>,
        max_y: Vec<f32>,
    }

    impl Columns {
        fn of(rects: &[[f32; 4]]) -> Self {
            let mut columns = Self::default();
            for &[min_x, min_y, max_x, max_y] in rects {
                columns.min_x.push(min_x);
                columns.min_y.push(min_y);
                columns.max_x.push(max_x);
                columns.max_y.push(max_y);
            }
            columns
        }

        fn find(&self, x: f32, y: f32) -> Option<usize> {
            self.find_within(0..self.min_x.len(), x, y)
        }

        fn find_within(&self, within: std::ops::Range<usize>, x: f32, y: f32) -> Option<usize> {
            rfind_rect_containing(&self.min_x, &self.min_y, &self.max_x, &self.max_y, within, x, y)
        }
    }

    const NOWHERE: [f32; 4] = [100.0, 100.0, 101.0, 101.0];

    #[test]
    fn finds_a_rectangle_in_every_position_of_every_length() {
        // Covers each lane of a vector, and the rectangles left over before the first one.
        for length in 0..=33 {
            let mut rects = vec![NOWHERE; length];
            assert_eq!(Columns::of(&rects).find(1.0, 1.0), None, "length {length}");
            for at in 0..length {
                rects[at] = [0.0, 0.0, 2.0, 2.0];
                assert_eq!(Columns::of(&rects).find(1.0, 1.0), Some(at), "length {length}");
                rects[at] = NOWHERE;
            }
        }
    }

    #[test]
    fn answers_with_the_last_of_several() {
        for length in 2..=19 {
            let columns = Columns::of(&vec![[0.0, 0.0, 2.0, 2.0]; length]);

            assert_eq!(columns.find(1.0, 1.0), Some(length - 1), "length {length}");
        }
    }

    #[test]
    fn only_the_range_asked_for_is_searched_and_the_index_counts_from_the_columns() {
        // Every rectangle contains the point, so any outside the range would be reported.
        let columns = Columns::of(&[[0.0, 0.0, 2.0, 2.0]; 23]);

        for start in 0..=23 {
            for end in start..=23 {
                let expected = (end > start).then(|| end - 1);
                assert_eq!(columns.find_within(start..end, 1.0, 1.0), expected, "{start}..{end}");
            }
        }
        let mut rects = [NOWHERE; 23];
        rects[2] = [0.0, 0.0, 2.0, 2.0];
        rects[20] = [0.0, 0.0, 2.0, 2.0];
        let columns = Columns::of(&rects);
        assert_eq!(columns.find_within(3..20, 1.0, 1.0), None);
        assert_eq!(columns.find_within(2..20, 1.0, 1.0), Some(2));
    }

    #[test]
    #[should_panic]
    fn a_range_past_the_columns_is_refused() {
        Columns::of(&[NOWHERE; 4]).find_within(0..5, 1.0, 1.0);
    }

    #[test]
    fn edges_are_inside_and_each_one_is_tested() {
        for length in [1, 4, 5] {
            let columns = Columns::of(&vec![[10.0, 20.0, 30.0, 40.0]; length]);
            let last = Some(length - 1);

            for (x, y) in [(10.0, 20.0), (30.0, 20.0), (10.0, 40.0), (30.0, 40.0)] {
                assert_eq!(columns.find(x, y), last, "({x}, {y})");
            }
            for (x, y) in [(9.0, 30.0), (31.0, 30.0), (20.0, 19.0), (20.0, 41.0)] {
                assert_eq!(columns.find(x, y), None, "({x}, {y})");
            }
        }
    }

    #[test]
    fn unknown_and_inverted_rectangles_and_unknown_points_match_nothing() {
        let nan = f32::NAN;
        for length in [1, 6] {
            for rect in [
                [nan, 0.0, 2.0, 2.0],
                [0.0, nan, 2.0, 2.0],
                [0.0, 0.0, nan, 2.0],
                [0.0, 0.0, 2.0, nan],
                [2.0, 0.0, 0.0, 2.0],
                [0.0, 2.0, 2.0, 0.0],
            ] {
                assert_eq!(Columns::of(&vec![rect; length]).find(1.0, 1.0), None, "{rect:?}");
            }
            let everywhere = [f32::NEG_INFINITY, f32::NEG_INFINITY, f32::INFINITY, f32::INFINITY];
            let columns = Columns::of(&vec![everywhere; length]);
            assert_eq!(columns.find(nan, 1.0), None);
            assert_eq!(columns.find(1.0, nan), None);
        }
    }

    #[test]
    fn a_rectangle_of_the_whole_plane_contains_the_farthest_points() {
        let columns = Columns::of(&[[f32::NEG_INFINITY, f32::NEG_INFINITY, f32::INFINITY, f32::INFINITY]; 5]);

        for point in [f32::MIN, 0.0, f32::MAX, f32::INFINITY, f32::NEG_INFINITY] {
            assert_eq!(columns.find(point, point), Some(4), "{point}");
        }
    }

    #[test]
    fn agrees_with_testing_one_rectangle_at_a_time() {
        let mut state = 0x2545_F491_u32;
        let mut random = |limit: u32| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            (state % limit) as f32
        };
        for round in 0..2_000 {
            let rects: Vec<[f32; 4]> = (0..round % 41)
                .map(|_| {
                    let (x, y) = (random(60), random(60));
                    [x, y, x + random(20), y + random(20)]
                })
                .collect();
            let (x, y) = (random(80), random(80));
            let start = random(rects.len() as u32 + 1) as usize;
            let end = start + random((rects.len() - start) as u32 + 1) as usize;
            let expected = rects[start..end]
                .iter()
                .rposition(|rect| rect[0] <= x && x <= rect[2] && rect[1] <= y && y <= rect[3])
                .map(|found| start + found);

            let found = Columns::of(&rects).find_within(start..end, x, y);
            assert_eq!(found, expected, "round {round}: ({x}, {y}) in {start}..{end}");
        }
    }

    #[test]
    #[should_panic(expected = "same length")]
    fn columns_of_different_lengths_are_refused() {
        rfind_rect_containing(&[0.0; 4], &[0.0; 4], &[0.0; 3], &[0.0; 4], 0..3, 0.0, 0.0);
    }
}
