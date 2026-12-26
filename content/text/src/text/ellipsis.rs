//! Shortening a line that is wider than its box.

use unicode_segmentation::UnicodeSegmentation;

/// The part of `text` that fits into `max_width` with an ellipsis after it, or `None` when all of it fits.
///
/// Only the first hard line is shown, so a text with more of them is always shortened. A box too narrow for a
/// single character still gets the ellipsis. `measure` is asked about a logarithmic number of candidates.
pub(super) fn shorten(text: &str, max_width: f32, mut measure: impl FnMut(&str) -> f32) -> Option<String> {
    // Boxes that hug a text are rounded, which must not cost it a letter.
    const ROUNDING: f32 = 0.01;
    let max_width = max_width + ROUNDING;
    let line = text.split('\n').next().unwrap_or_default();
    if line.len() == text.len() && measure(text) <= max_width {
        return None;
    }
    let line = line.strip_suffix('\r').unwrap_or(line);
    let with_ellipsis = |end: usize| {
        let mut shown = String::with_capacity(end + '…'.len_utf8());
        shown.push_str(&line[..end]);
        shown.push('…');
        shown
    };
    let ends: Vec<usize> = line
        .grapheme_indices(true)
        .map(|(start, cluster)| start + cluster.len())
        .collect();
    let fitting = ends.partition_point(|end| measure(&with_ellipsis(*end)) <= max_width);
    Some(with_ellipsis(fitting.checked_sub(1).map_or(0, |last| ends[last])))
}

#[cfg(test)]
mod tests {
    use super::shorten;

    /// Every character is 10 wide.
    fn width(text: &str) -> f32 {
        text.chars().count() as f32 * 10.0
    }

    #[test]
    fn a_text_that_fits_is_left_alone() {
        assert_eq!(shorten("", 0.0, width), None);
        assert_eq!(shorten("hello", 50.0, width), None);
        assert_eq!(shorten("hello", 49.995, width), None, "a rounded box");
    }

    #[test]
    fn as_much_is_kept_as_fits_with_the_ellipsis() {
        assert_eq!(shorten("hello world", 60.0, width).as_deref(), Some("hello…"));
        assert_eq!(shorten("hello", 49.0, width).as_deref(), Some("hel…"));
        assert_eq!(shorten("hello", 10.0, width).as_deref(), Some("…"));
        assert_eq!(shorten("hello", 0.0, width).as_deref(), Some("…"));
    }

    #[test]
    fn only_the_first_line_is_shown() {
        assert_eq!(shorten("one\ntwo", 500.0, width).as_deref(), Some("one…"));
        assert_eq!(shorten("one\r\ntwo", 500.0, width).as_deref(), Some("one…"));
    }

    #[test]
    fn a_character_of_several_code_points_is_kept_or_dropped_whole() {
        // "e" with a combining accent is 20 wide here.
        assert_eq!(shorten("ae\u{301}bcd", 30.0, width).as_deref(), Some("a…"));
        assert_eq!(shorten("ae\u{301}bcd", 40.0, width).as_deref(), Some("ae\u{301}…"));
    }

    #[test]
    fn a_long_text_is_measured_a_few_times_only() {
        let (text, mut asked) = ("x".repeat(4096), 0);
        shorten(&text, 100.0, |text| {
            asked += 1;
            width(text)
        });
        assert!(asked <= 14, "{asked}");
    }
}
