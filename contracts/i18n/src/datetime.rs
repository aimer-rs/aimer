//! Dates and times as text.

use crate::data::{DateData, ISO_DATE, ISO_TIME, NumberData, date_data, number_data, time_data};
use crate::message::fill;
use crate::number::write_plain;
use crate::{CivilDate, CivilDateTime, CivilTime, Locale};

/// How much of a date is written, and in which words.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DateStyle {
    /// `2024-01-02` in every locale, for machines and file names.
    Iso,
    /// Digits only, in the order of the locale: `01/02/2024`.
    Short,
    /// With the name of the month: `January 2, 2024`.
    Long,
    /// With the day of the week as well: `Tuesday, January 2, 2024`.
    Full,
}

/// How much of a time is written.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TimeStyle {
    /// `15:05:09` in every locale, for machines and file names.
    Iso,
    /// Hours and minutes, on the clock of the locale: `3:05 PM`.
    Short,
    /// With seconds: `3:05:09 PM`.
    Long,
}

/// Writes a date the way `locale` does.
///
/// # Examples
///
/// ```
/// use aimer_i18n::{CivilDate, DateStyle, Locale, format_date};
///
/// let date = CivilDate::new(2024, 1, 2)?;
/// assert_eq!(format_date(Locale::new("en"), date, DateStyle::Long), "January 2, 2024");
/// assert_eq!(format_date(Locale::new("en-GB"), date, DateStyle::Short), "02/01/2024");
/// assert_eq!(format_date(Locale::new("ja"), date, DateStyle::Full), "2024年1月2日火曜日");
/// # Ok::<(), aimer_i18n::DateTimeError>(())
/// ```
pub fn format_date(locale: Locale, date: CivilDate, style: DateStyle) -> String {
    let mut output = String::with_capacity(32);
    write_date(locale, &date_data(locale), date, style, &mut output);
    output
}

/// Writes a time the way `locale` does.
///
/// # Examples
///
/// ```
/// use aimer_i18n::{CivilTime, Locale, TimeStyle, format_time};
///
/// let time = CivilTime::new(15, 5, 9)?;
/// assert_eq!(format_time(Locale::new("en"), time, TimeStyle::Short), "3:05 PM");
/// assert_eq!(format_time(Locale::new("fr"), time, TimeStyle::Long), "15:05:09");
/// # Ok::<(), aimer_i18n::DateTimeError>(())
/// ```
pub fn format_time(locale: Locale, time: CivilTime, style: TimeStyle) -> String {
    let mut output = String::with_capacity(16);
    write_time(locale, time, style, &mut output);
    output
}

/// Writes a date and a time the way `locale` does.
///
/// Two ISO styles are joined with a `T`, so that adding a [`UtcOffset`](crate::UtcOffset) makes an ISO 8601 timestamp.
///
/// # Examples
///
/// ```
/// use aimer_i18n::{CivilDateTime, DateStyle, Locale, TimeStyle, UtcOffset, format_datetime};
///
/// let offset = UtcOffset::from_minutes(60)?;
/// let there = CivilDateTime::from_timestamp(1_704_204_309, offset)?;
/// let locale = Locale::new("de");
/// assert_eq!(format_datetime(locale, there, DateStyle::Short, TimeStyle::Short), "02.01.2024, 15:05");
///
/// let iso = format_datetime(locale, there, DateStyle::Iso, TimeStyle::Iso);
/// assert_eq!(format!("{iso}{offset}"), "2024-01-02T15:05:09+01:00");
/// # Ok::<(), aimer_i18n::DateTimeError>(())
/// ```
pub fn format_datetime(locale: Locale, value: CivilDateTime, date: DateStyle, time: TimeStyle) -> String {
    let data = date_data(locale);
    let mut output = String::with_capacity(48);
    write_date(locale, &data, value.date(), date, &mut output);
    output.push_str(match (date, time) {
        (DateStyle::Iso, TimeStyle::Iso) => "T",
        (DateStyle::Iso, _) => " ",
        _ => data.before_time,
    });
    write_time(locale, value.time(), time, &mut output);
    output
}

fn write_date(locale: Locale, data: &DateData, date: CivilDate, style: DateStyle, output: &mut String) {
    let (pattern, digits) = match style {
        DateStyle::Iso => (ISO_DATE, NumberData::ISO),
        DateStyle::Short => (data.short, number_data(locale)),
        DateStyle::Long => (data.long, number_data(locale)),
        DateStyle::Full => (data.full, number_data(locale)),
    };
    let year_width = if pattern == ISO_DATE { 4 } else { 1 };
    fill(pattern, output, |name, output| {
        let (value, width) = match name {
            "y" => {
                if date.year() < 0 {
                    output.push('-');
                }
                (date.year().unsigned_abs(), year_width)
            }
            "M" => (u32::from(date.month()), 1),
            "MM" => (u32::from(date.month()), 2),
            "d" => (u32::from(date.day()), 1),
            "dd" => (u32::from(date.day()), 2),
            "month" => {
                output.push_str(locale.month_name_in_date(date.month()));
                return true;
            }
            "weekday" => {
                output.push_str(locale.weekday_name(date.weekday()));
                return true;
            }
            _ => return false,
        };
        write_plain(&digits, value, width, output);
        true
    });
}

fn write_time(locale: Locale, time: CivilTime, style: TimeStyle, output: &mut String) {
    let (pattern, digits) = match style {
        TimeStyle::Iso => (ISO_TIME, NumberData::ISO),
        TimeStyle::Short => (time_data(locale).short, number_data(locale)),
        TimeStyle::Long => (time_data(locale).long, number_data(locale)),
    };
    let hour = time.hour();
    fill(pattern, output, |name, output| {
        let (value, width) = match name {
            "H" => (hour, 1),
            "HH" => (hour, 2),
            "h" => (if hour % 12 == 0 { 12 } else { hour % 12 }, 1),
            "mm" => (time.minute(), 2),
            "ss" => (time.second(), 2),
            "am" => {
                output.push_str(locale.day_period_name(hour));
                return true;
            }
            _ => return false,
        };
        write_plain(&digits, u32::from(value), width, output);
        true
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_supported_language_writes_dates_and_times_its_own_way() {
        let date = CivilDate::new(2024, 1, 2).expect("the date exists");
        let time = CivilTime::new(15, 5, 9).expect("the time exists");
        // From `Intl.DateTimeFormat` of ICU 79.
        for (tag, short, full, clock) in [
            ("en-US", "01/02/2024", "Tuesday, January 2, 2024", "3:05:09 PM"),
            ("en-GB", "02/01/2024", "Tuesday, 2 January 2024", "15:05:09"),
            ("en-CA", "2024-01-02", "Tuesday, January 2, 2024", "3:05:09 p.m."),
            ("fr", "02/01/2024", "mardi 2 janvier 2024", "15:05:09"),
            ("fr-CA", "2024-01-02", "mardi 2 janvier 2024", "15 h 05 min 09 s"),
            ("de", "02.01.2024", "Dienstag, 2. Januar 2024", "15:05:09"),
            ("de-AT", "02.01.2024", "Dienstag, 2. Jänner 2024", "15:05:09"),
            ("es", "02/01/2024", "martes, 2 de enero de 2024", "15:05:09"),
            ("es-CO", "02/01/2024", "martes, 2 de enero de 2024", "3:05:09 p. m."),
            ("it", "02/01/2024", "martedì 2 gennaio 2024", "15:05:09"),
            ("pt-BR", "02/01/2024", "terça-feira, 2 de janeiro de 2024", "15:05:09"),
            ("ru", "02.01.2024", "вторник, 2 января 2024 г.", "15:05:09"),
            ("ar", "02\u{200f}/01\u{200f}/2024", "الثلاثاء، 2 يناير 2024", "3:05:09 م"),
            ("ar-EG", "٠٢\u{200f}/٠١\u{200f}/٢٠٢٤", "الثلاثاء، ٢ يناير ٢٠٢٤", "٣:٠٥:٠٩ م"),
            ("zh-CN", "2024/01/02", "2024年1月2日星期二", "15:05:09"),
            ("zh-TW", "2024/01/02", "2024年1月2日 星期二", "下午3:05:09"),
            ("ja", "2024/01/02", "2024年1月2日火曜日", "15:05:09"),
            ("ko", "2024/01/02", "2024년 1월 2일 화요일", "오후 3:05:09"),
            ("km", "02/01/2024", "អង្គារ 2 មករា 2024", "3:05:09 PM"),
            ("xx", "2024-01-02", "2024-01-02", "15:05:09"),
        ] {
            let locale = Locale::new(tag);
            assert_eq!(format_date(locale, date, DateStyle::Short), short, "{tag}");
            assert_eq!(format_date(locale, date, DateStyle::Full), full, "{tag}");
            assert_eq!(format_time(locale, time, TimeStyle::Long), clock, "{tag}");
        }
    }

    #[test]
    fn the_hours_around_noon_and_midnight_are_told_apart() {
        let at = |tag: &str, hour| {
            let time = CivilTime::new(hour, 5, 0).expect("the time exists");
            format_time(Locale::new(tag), time, TimeStyle::Short)
        };
        assert_eq!([at("en", 0), at("en", 11)], ["12:05 AM", "11:05 AM"]);
        assert_eq!([at("en", 12), at("en", 13)], ["12:05 PM", "1:05 PM"]);
        assert_eq!([at("fr", 0), at("ja", 0)], ["00:05", "0:05"]);
    }

    #[test]
    fn iso_styles_are_the_same_everywhere() {
        let value = CivilDateTime::new(
            CivilDate::new(-5, 1, 2).expect("the date exists"),
            CivilTime::new(3, 4, 5).expect("the time exists"),
        );
        for tag in ["en", "ar-EG", "ja", "xx"] {
            let written = format_datetime(Locale::new(tag), value, DateStyle::Iso, TimeStyle::Iso);
            assert_eq!(written, "-0005-01-02T03:04:05", "{tag}");
        }
    }

    #[test]
    fn a_date_and_a_time_are_joined_as_the_locale_does() {
        let value = CivilDateTime::from_timestamp(1_704_207_909, crate::UtcOffset::UTC).expect("in range");
        let written = |tag: &str| format_datetime(Locale::new(tag), value, DateStyle::Short, TimeStyle::Short);
        assert_eq!(written("en"), "01/02/2024, 3:05 PM");
        assert_eq!(written("fr"), "02/01/2024 15:05");
        assert_eq!(written("ar"), "02\u{200f}/01\u{200f}/2024، 3:05 م");
        assert_eq!(written("xx"), "2024-01-02 15:05");
    }
}
