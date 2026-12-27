//! Numbers as text.

use std::fmt::Write;

use crate::Locale;
use crate::data::{Grouping, NumberData, number_data};

/// How [`format_number`] writes a number: up to three digits after the decimal separator and with groups, unless it is said.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NumberFormat {
    minimum: u8,
    maximum: u8,
    grouping: bool,
}

impl Default for NumberFormat {
    fn default() -> Self {
        Self::new()
    }
}

impl NumberFormat {
    /// The most digits after the decimal separator there can be.
    pub const MAX_FRACTION_DIGITS: u8 = 18;

    /// Creates the usual format.
    #[inline]
    pub const fn new() -> Self {
        Self {
            minimum: 0,
            maximum: 3,
            grouping: true,
        }
    }

    /// Sets the fewest and the most digits after the decimal separator.
    ///
    /// Zeros are added up to `minimum`, and the number is rounded to `maximum`. Both are held to
    /// [`NumberFormat::MAX_FRACTION_DIGITS`], and a `maximum` below `minimum` is taken for it.
    #[inline]
    pub const fn fraction_digits(mut self, minimum: u8, maximum: u8) -> Self {
        let limit = Self::MAX_FRACTION_DIGITS;
        self.minimum = if minimum > limit { limit } else { minimum };
        self.maximum = if maximum > limit { limit } else { maximum };
        if self.maximum < self.minimum {
            self.maximum = self.minimum;
        }
        self
    }

    /// Sets whether the digits before the decimal separator are in groups.
    #[inline]
    pub const fn grouping(mut self, grouping: bool) -> Self {
        self.grouping = grouping;
        self
    }
}

/// Writes a number the way `locale` does.
///
/// Infinity is written as `∞`, and what is not a number as `NaN`.
///
/// # Examples
///
/// ```
/// use aimer_i18n::{Locale, NumberFormat, format_number};
///
/// let price = NumberFormat::new().fraction_digits(2, 2);
/// assert_eq!(format_number(Locale::new("en"), 1234.5, price), "1,234.50");
/// assert_eq!(format_number(Locale::new("de"), 1234.5, price), "1.234,50");
/// assert_eq!(format_number(Locale::new("en-IN"), 1234567.0, price), "12,34,567.00");
/// ```
pub fn format_number(locale: Locale, value: f64, format: NumberFormat) -> String {
    if value.is_nan() {
        return "NaN".to_owned();
    }
    let data = number_data(locale);
    if value.is_infinite() {
        return format!("{}∞", if value < 0.0 { data.minus } else { "" });
    }
    let digits = format!("{:.*}", usize::from(format.maximum), value.abs());
    let (integer, fraction) = digits.split_once('.').unwrap_or((&digits, ""));
    let kept = fraction.trim_end_matches('0').len().max(usize::from(format.minimum));
    let fraction = &fraction[..kept];

    let mut output = String::with_capacity(digits.len() * 2);
    // What is rounded to zero has no sign.
    if value < 0.0 && digits.bytes().any(|byte| matches!(byte, b'1'..=b'9')) {
        output.push_str(data.minus);
    }
    write_grouped(&data, integer, format.grouping, &mut output);
    if !fraction.is_empty() {
        output.push(data.decimal);
        write_digits(&data, fraction, &mut output);
    }
    output
}

/// Writes a whole number the way `locale` does, in groups.
///
/// # Examples
///
/// ```
/// use aimer_i18n::{Locale, format_integer};
///
/// assert_eq!(format_integer(Locale::new("fr"), -1234), "-1\u{202f}234");
/// assert_eq!(format_integer(Locale::new("ar-EG"), 1234), "١٬٢٣٤");
/// ```
pub fn format_integer(locale: Locale, value: i64) -> String {
    let mut output = String::with_capacity(27);
    write_integer(locale, value, &mut output);
    output
}

pub(crate) fn write_integer(locale: Locale, value: i64, output: &mut String) {
    let data = number_data(locale);
    if value < 0 {
        output.push_str(data.minus);
    }
    write_grouped(&data, &value.unsigned_abs().to_string(), true, output);
}

/// Writes a part of a date or a time: at least `width` digits, and no groups.
pub(crate) fn write_plain(data: &NumberData, value: u32, width: usize, output: &mut String) {
    if data.zero == '0' {
        write!(output, "{value:0width$}").expect("writing to a string does not fail");
    } else {
        write_digits(data, &format!("{value:0width$}"), output);
    }
}

fn write_grouped(data: &NumberData, integer: &str, grouping: bool, output: &mut String) {
    let len = integer.len();
    let (separator, smallest, later) = match data.grouping {
        Grouping::Ungrouped => return write_digits(data, integer, output),
        Grouping::Thousands(separator) => (separator, 4, 3),
        Grouping::FromTenThousand(separator) => (separator, 5, 3),
        Grouping::Indian(separator) => (separator, 4, 2),
    };
    if !grouping || len < smallest {
        return write_digits(data, integer, output);
    }
    let last = len - 3;
    let mut at = 0;
    while at < last {
        let end = at + (last - at - 1) % later + 1;
        write_digits(data, &integer[at..end], output);
        output.push(separator);
        at = end;
    }
    write_digits(data, &integer[last..], output);
}

fn write_digits(data: &NumberData, digits: &str, output: &mut String) {
    if data.zero == '0' {
        output.push_str(digits);
    } else {
        let zero = u32::from(data.zero);
        output.extend(
            digits
                .bytes()
                .map(|digit| char::from_u32(zero + u32::from(digit - b'0')).expect("ten digits follow every zero")),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn number(tag: &str, value: f64, minimum: u8, maximum: u8) -> String {
        format_number(Locale::new(tag), value, NumberFormat::new().fraction_digits(minimum, maximum))
    }

    #[test]
    fn separators_groups_and_digits_are_the_locale_s() {
        // From `Intl.NumberFormat` of ICU 79.
        for (tag, small, large) in [
            ("en-US", "1,234", "-12,345,678.5"),
            ("en-IN", "1,234", "-1,23,45,678.5"),
            ("fr-FR", "1\u{202f}234", "-12\u{202f}345\u{202f}678,5"),
            ("de-DE", "1.234", "-12.345.678,5"),
            ("de-CH", "1'234", "-12'345'678.5"),
            ("es-ES", "1234", "-12.345.678,5"),
            ("es-MX", "1,234", "-12,345,678.5"),
            ("pt-PT", "1234", "-12\u{a0}345\u{a0}678,5"),
            ("ru", "1\u{a0}234", "-12\u{a0}345\u{a0}678,5"),
            ("ar", "1,234", "\u{200e}-12,345,678.5"),
            ("ar-EG", "١٬٢٣٤", "\u{61c}-١٢٬٣٤٥٬٦٧٨٫٥"),
            ("km", "1,234", "-12,345,678.5"),
            ("xx", "1234", "-12345678.5"),
        ] {
            assert_eq!(format_integer(Locale::new(tag), 1234), small, "{tag}");
            assert_eq!(number(tag, -12_345_678.5, 0, 3), large, "{tag}");
        }
    }

    #[test]
    fn groups_begin_where_they_are_due() {
        let written = |value| format_integer(Locale::new("en"), value);
        assert_eq!([written(0), written(999), written(1000)], ["0", "999", "1,000"]);
        assert_eq!([written(100_000), written(1_000_000)], ["100,000", "1,000,000"]);
        assert_eq!(written(i64::MIN), "-9,223,372,036,854,775,808");
        assert_eq!(format_integer(Locale::new("en-IN"), 100_000), "1,00,000");
        assert_eq!(format_integer(Locale::new("es"), 10_000), "10.000");
    }

    #[test]
    fn digits_after_the_separator_are_added_rounded_and_limited() {
        assert_eq!(number("en", 1.5, 2, 2), "1.50");
        assert_eq!(number("en", 1.005, 0, 1), "1");
        assert_eq!(number("en", 2.0, 0, 3), "2");
        assert_eq!(number("en", 0.125, 0, 3), "0.125");
        assert_eq!(number("en", 1.0, 3, 0), "1.000");
        assert_eq!(number("en", 1.0, 200, 200).len(), 2 + 18);
        let plain = NumberFormat::new().grouping(false);
        assert_eq!(format_number(Locale::new("en"), 1234.0, plain), "1234");
    }

    #[test]
    fn a_sign_is_only_written_for_what_is_below_zero() {
        assert_eq!(number("en", -0.001, 2, 2), "0.00");
        assert_eq!(number("en", -0.0, 0, 0), "0");
        assert_eq!(number("en", -0.01, 2, 2), "-0.01");
    }

    #[test]
    fn what_is_not_finite_is_still_written() {
        assert_eq!(number("en", f64::NAN, 0, 0), "NaN");
        assert_eq!(number("en", f64::INFINITY, 0, 0), "∞");
        assert_eq!(number("en", f64::NEG_INFINITY, 0, 0), "-∞");
    }
}
