//! How locales write numbers, dates and times.
//!
//! The tables are kept by hand for the languages the README lists, after CLDR 49. A language that is not in them has numbers
//! with a point and no groups, dates as `2024-01-02` and a 24-hour clock, which are wrong in no language, rather than the
//! habits of English, which are.

use crate::Locale;

#[derive(Clone, Copy)]
pub(crate) enum Grouping {
    Ungrouped,
    Thousands(char),
    /// A number of four digits is written without a separator.
    FromTenThousand(char),
    /// Three digits and then twos.
    Indian(char),
}

#[derive(Clone, Copy)]
pub(crate) struct NumberData {
    pub(crate) decimal: char,
    pub(crate) grouping: Grouping,
    /// Right to left, a mark keeps the sign on its side of the number.
    pub(crate) minus: &'static str,
    pub(crate) zero: char,
}

impl NumberData {
    /// The digits of what is for machines.
    pub(crate) const ISO: Self = Self {
        decimal: '.',
        grouping: Grouping::Ungrouped,
        minus: "-",
        zero: '0',
    };
}

pub(crate) fn number_data(locale: Locale) -> NumberData {
    use Grouping::{FromTenThousand, Indian, Thousands, Ungrouped};

    const NARROW: char = '\u{202f}';
    const SPACE: char = '\u{a0}';
    const APOSTROPHE: char = '\'';

    let (decimal, grouping) = match (locale.language(), locale.region()) {
        ("en", Some("IN")) => ('.', Indian(',')),
        ("en", Some("ZA")) => (',', Thousands(SPACE)),
        ("en" | "zh" | "ja" | "ko" | "km", _) => ('.', Thousands(',')),
        ("fr", Some("CA")) => (',', Thousands(SPACE)),
        ("fr", Some("CH")) => (',', Thousands(APOSTROPHE)),
        ("fr", Some("LU" | "MA")) => (',', Thousands('.')),
        ("fr", _) => (',', Thousands(NARROW)),
        ("de", Some("AT")) => (',', Thousands(SPACE)),
        ("de", Some("CH" | "LI")) => ('.', Thousands(APOSTROPHE)),
        ("de" | "nl" | "da" | "tr", _) => (',', Thousands('.')),
        ("es", Some("AR" | "BO" | "CL" | "CO" | "EC" | "PY" | "UY" | "VE")) => (',', Thousands('.')),
        ("es", Some("CR")) => (',', Thousands(SPACE)),
        ("es", None | Some("ES")) => (',', FromTenThousand('.')),
        ("es", _) => ('.', Thousands(',')),
        ("it", Some("CH")) => ('.', FromTenThousand(APOSTROPHE)),
        ("it", _) => (',', FromTenThousand('.')),
        ("pt", None | Some("BR")) => (',', Thousands('.')),
        ("pt", Some("AO")) => (',', Thousands(SPACE)),
        ("pt", _) => (',', FromTenThousand(SPACE)),
        ("ru", Some("UA")) | ("pl", _) => (',', FromTenThousand(SPACE)),
        ("ru" | "uk" | "cs" | "fi" | "sv", _) => (',', Thousands(SPACE)),
        ("ar", None | Some("AE" | "EH")) => ('.', Thousands(',')),
        ("ar", Some("DZ" | "LY" | "MA" | "TN")) => (',', Thousands('.')),
        ("ar", _) => ('٫', Thousands('٬')),
        _ => ('.', Ungrouped),
    };
    let arabic_digits = decimal == '٫';
    NumberData {
        decimal,
        grouping,
        minus: match locale.language() {
            "ar" if arabic_digits => "\u{61c}-",
            "ar" => "\u{200e}-",
            "sv" | "fi" => "−",
            _ => "-",
        },
        zero: if arabic_digits { '٠' } else { '0' },
    }
}

/// How dates are written, as patterns for [`crate::message::fill`]: `{y}`, `{M}` and `{d}` are numbers, `{MM}` and `{dd}` the
/// same with two digits, and `{month}` and `{weekday}` are names.
#[derive(Clone, Copy)]
pub(crate) struct DateData {
    pub(crate) short: &'static str,
    pub(crate) long: &'static str,
    pub(crate) full: &'static str,
    /// What is between a date and a time.
    pub(crate) before_time: &'static str,
}

pub(crate) const ISO_DATE: &str = "{y}-{MM}-{dd}";

pub(crate) fn date_data(locale: Locale) -> DateData {
    const DMY: &str = "{dd}/{MM}/{y}";
    const DOTS: &str = "{dd}.{MM}.{y}";
    const YMD: &str = "{y}/{MM}/{dd}";
    const NAMED: &str = "{d} {month} {y}";
    const NAMED_FULL: &str = "{weekday} {d} {month} {y}";
    const NAMED_COMMA: &str = "{weekday}, {d} {month} {y}";
    const HAN: &str = "{y}年{M}月{d}日";

    let (short, long, full, before_time) = match (locale.language(), locale.region()) {
        ("en", None | Some("US" | "PH")) => ("{MM}/{dd}/{y}", "{month} {d}, {y}", "{weekday}, {month} {d}, {y}", ", "),
        ("en", Some("CA")) => (ISO_DATE, "{month} {d}, {y}", "{weekday}, {month} {d}, {y}", ", "),
        ("en", Some("ZA")) => (YMD, "{dd} {month} {y}", "{weekday}, {dd} {month} {y}", ", "),
        ("en", Some("IE")) => (DMY, NAMED, NAMED_FULL, ", "),
        ("en", _) => (DMY, NAMED, NAMED_COMMA, ", "),
        ("fr", Some("CA")) => (ISO_DATE, NAMED, NAMED_FULL, " "),
        ("fr", Some("CH")) => (DOTS, NAMED, NAMED_COMMA, " "),
        ("fr", _) => (DMY, NAMED, NAMED_FULL, " "),
        ("de", _) => (DOTS, "{d}. {month} {y}", "{weekday}, {d}. {month} {y}", ", "),
        ("es" | "pt", region) => (
            match region {
                Some("PA" | "PR") => "{MM}/{dd}/{y}",
                Some("CL") => "{dd}-{MM}-{y}",
                _ => DMY,
            },
            "{d} de {month} de {y}",
            "{weekday}, {d} de {month} de {y}",
            ", ",
        ),
        ("it", Some("CH")) => (DMY, NAMED, NAMED_COMMA, ", "),
        ("it", _) => (DMY, NAMED, NAMED_FULL, ", "),
        ("ru", _) => (DOTS, "{d} {month} {y} г.", "{weekday}, {d} {month} {y} г.", ", "),
        ("ar", _) => ("{dd}\u{200f}/{MM}\u{200f}/{y}", NAMED, "{weekday}، {d} {month} {y}", "، "),
        ("zh", Some("HK" | "MO")) => (DMY, HAN, "{y}年{M}月{d}日{weekday}", " "),
        ("zh", _) if locale.script() == Some("Hant") || locale.region() == Some("TW") => {
            (YMD, HAN, "{y}年{M}月{d}日 {weekday}", " ")
        }
        ("zh" | "ja", _) => (YMD, HAN, "{y}年{M}月{d}日{weekday}", " "),
        ("ko", _) => (YMD, "{y}년 {M}월 {d}일", "{y}년 {M}월 {d}일 {weekday}", " "),
        ("km", _) => (DMY, NAMED, NAMED_FULL, ", "),
        _ => (ISO_DATE, ISO_DATE, ISO_DATE, " "),
    };
    DateData {
        short,
        long,
        full,
        before_time,
    }
}

/// How times are written, as patterns: `{HH}` and `{H}` are the hour of a 24-hour clock with and without a leading zero, `{h}`
/// that of a 12-hour one, `{mm}` and `{ss}` the minute and the second, and `{am}` the half of the day.
#[derive(Clone, Copy)]
pub(crate) struct TimeData {
    pub(crate) short: &'static str,
    pub(crate) long: &'static str,
}

pub(crate) const ISO_TIME: &str = "{HH}:{mm}:{ss}";

pub(crate) fn time_data(locale: Locale) -> TimeData {
    const H24: TimeData = TimeData {
        short: "{HH}:{mm}",
        long: ISO_TIME,
    };
    const H24_UNPADDED: TimeData = TimeData {
        short: "{H}:{mm}",
        long: "{H}:{mm}:{ss}",
    };
    const H12: TimeData = TimeData {
        short: "{h}:{mm} {am}",
        long: "{h}:{mm}:{ss} {am}",
    };

    match (locale.language(), locale.region()) {
        ("en", Some("GB" | "IE" | "IL" | "KE" | "MT" | "NG" | "ZA")) => H24,
        ("en" | "km", _) => H12,
        ("fr", Some("CA")) => TimeData {
            short: "{HH} h {mm}",
            long: "{HH} h {mm} min {ss} s",
        },
        ("fr", Some("DZ" | "TN")) => H12,
        ("es", None | Some("ES")) | ("ja", _) => H24_UNPADDED,
        ("es", Some("AR" | "CL" | "PY" | "UY")) => H24,
        ("es", _) => H12,
        ("ar", Some("IL" | "KM" | "MA")) => H24,
        ("ar", _) => H12,
        ("zh", Some("TW" | "HK" | "MO" | "SG")) => TimeData {
            short: "{am}{h}:{mm}",
            long: "{am}{h}:{mm}:{ss}",
        },
        ("zh", _) if locale.script() == Some("Hant") => TimeData {
            short: "{am}{h}:{mm}",
            long: "{am}{h}:{mm}:{ss}",
        },
        ("ko", _) => TimeData {
            short: "{am} {h}:{mm}",
            long: "{am} {h}:{mm}:{ss}",
        },
        _ => H24,
    }
}
