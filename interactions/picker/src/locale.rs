//! How dates and times are named, and dates as text.

use std::rc::Rc;

use aimer_i18n::Locale;

use crate::{Date, DateSelection, DateSelectionMode, DateTime, TimeOfDay, Weekday};

/// The names of a locale, or the application's own.
#[derive(Clone, Debug)]
enum Names<const N: usize> {
    Known(&'static [&'static str; N]),
    Given(Rc<[String; N]>),
}

impl<const N: usize> Names<N> {
    #[inline]
    fn get(&self, index: usize) -> &str {
        match self {
            Self::Known(names) => names[index],
            Self::Given(names) => &names[index],
        }
    }
}

impl<const N: usize> PartialEq for Names<N> {
    fn eq(&self, other: &Self) -> bool {
        (0..N).all(|index| self.get(index) == other.get(index))
    }
}

impl<const N: usize> Eq for Names<N> {}

/// The names a picker shows, and the day its weeks begin with. English and Monday, unless it is said.
///
/// An [`aimer_i18n::Locale`] becomes one, so a picker can be given the locale itself. Its names can then be replaced.
///
/// # Examples
///
/// ```
/// use aimer_i18n::Locale;
/// use aimer_picker::{PickerLocale, Weekday};
///
/// let french = PickerLocale::from(Locale::new("fr"));
/// assert_eq!(french.month_name(5), "mai");
/// assert_eq!(french.first_day_of_week(), Weekday::Monday);
///
/// let initials = french.weekdays(["L", "M", "M", "J", "V", "S", "D"]);
/// assert_eq!(initials.weekday_name(Weekday::Wednesday), "M");
/// ```
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PickerLocale {
    first_weekday: Weekday,
    // Those of a locale are not on the heap.
    months: Names<12>,
    weekdays: Names<7>,
    periods: Names<2>,
}

impl Default for PickerLocale {
    fn default() -> Self {
        Self::new()
    }
}

impl From<Locale> for PickerLocale {
    /// Takes the names of the locale, and the day weeks begin with in its region.
    fn from(locale: Locale) -> Self {
        Self {
            first_weekday: locale.first_weekday(),
            months: Names::Known(locale.month_names()),
            weekdays: Names::Known(locale.short_weekday_names()),
            periods: Names::Known(locale.day_period_names()),
        }
    }
}

impl PickerLocale {
    /// Creates the English locale, whose weeks begin with Monday.
    #[inline]
    pub fn new() -> Self {
        Self::from(Locale::new("en")).first_weekday(Weekday::Monday)
    }

    /// Sets the day the weeks begin with, which is that of the first column.
    #[inline]
    pub fn first_weekday(mut self, weekday: Weekday) -> Self {
        self.first_weekday = weekday;
        self
    }

    /// Sets the names of the months, from January.
    pub fn months(mut self, names: [impl Into<String>; 12]) -> Self {
        self.months = Names::Given(Rc::new(names.map(Into::into)));
        self
    }

    /// Sets the short names of the days over the columns, from Monday, whatever the weeks begin with.
    pub fn weekdays(mut self, names: [impl Into<String>; 7]) -> Self {
        self.weekdays = Names::Given(Rc::new(names.map(Into::into)));
        self
    }

    /// Sets the names of the halves of the day in the 12-hour clock, the one before noon first.
    pub fn periods(mut self, names: [impl Into<String>; 2]) -> Self {
        self.periods = Names::Given(Rc::new(names.map(Into::into)));
        self
    }

    /// Returns the day the weeks begin with.
    #[inline]
    pub const fn first_day_of_week(&self) -> Weekday {
        self.first_weekday
    }

    /// Returns the name of a one-based `month`.
    ///
    /// # Panics
    ///
    /// Panics when `month` is not in `1..=12`.
    pub fn month_name(&self, month: u8) -> &str {
        let index = usize::from(month) - 1;
        self.months.get(index)
    }

    /// Returns the short name of `weekday`.
    pub fn weekday_name(&self, weekday: Weekday) -> &str {
        let index = usize::from(weekday.index());
        self.weekdays.get(index)
    }

    /// Whether the half of the day whose name begins with `ch` is the one after noon. Names that begin alike are told apart by the
    /// arrows.
    pub(crate) fn period_that_begins(&self, ch: char) -> Option<bool> {
        let begins = |hour: u8| {
            self.period_name(hour)
                .chars()
                .next()
                .is_some_and(|first| first.to_lowercase().eq(ch.to_lowercase()))
        };
        match (begins(0), begins(12)) {
            (true, false) => Some(false),
            (false, true) => Some(true),
            _ => None,
        }
    }

    /// Returns the name of the half of the day `hour`, in `0..=23`, is in.
    pub fn period_name(&self, hour: u8) -> &str {
        let index = usize::from(hour >= 12);
        self.periods.get(index)
    }

    /// The month whose name begins with `text`, which has three letters or more, or is the whole name.
    fn month_named(&self, text: &str) -> Option<u8> {
        let text = text.to_lowercase();
        let enough = text.chars().count() >= 3;
        let mut found = None;
        for month in 1..=12 {
            let name = self.month_name(month).to_lowercase();
            if name == text {
                return Some(month);
            }
            if enough && name.starts_with(&text) {
                if found.is_some() {
                    return None;
                }
                found = Some(month);
            }
        }
        found
    }
}

/// Reads a date: the year, the month and the day in that order, or a month by its name with the day and the year on any side of it.
///
/// `5/6/2024` is not read: it is another day in another country.
pub(crate) fn parse_date(text: &str, locale: &PickerLocale) -> Option<Date> {
    let mut parts = text
        .split(|ch: char| ch.is_whitespace() || matches!(ch, '-' | '/' | '.' | ','))
        .filter(|part| !part.is_empty());
    let parts = [
        parts.next()?,
        parts.next()?,
        parts.next().filter(|_| parts.next().is_none())?,
    ];
    let number = |part: &str| {
        part.bytes()
            .all(|byte| byte.is_ascii_digit())
            .then(|| part.parse::<i32>().ok())
            .flatten()
    };
    let is_year = |part: &str| part.len() == 4;
    let (year, month, day) = match parts.map(number) {
        [Some(year), Some(month), Some(day)] if is_year(parts[0]) => (year, u8::try_from(month).ok()?, day),
        [None, Some(day), Some(year)] if is_year(parts[2]) => (year, locale.month_named(parts[0])?, day),
        [Some(day), None, Some(year)] if is_year(parts[2]) => (year, locale.month_named(parts[1])?, day),
        [Some(year), None, Some(day)] if is_year(parts[0]) => (year, locale.month_named(parts[1])?, day),
        _ => return None,
    };
    Date::try_new(year, month, u8::try_from(day).ok()?).ok()
}

/// Reads what [`format_selection`] writes: a date, or two with a dash, `..` or `to` between them. A range may have only the first.
pub(crate) fn parse_selection(text: &str, mode: DateSelectionMode, locale: &PickerLocale) -> Option<DateSelection> {
    if mode == DateSelectionMode::Single {
        return parse_date(text, locale).map(|date| DateSelection::Single(Some(date)));
    }
    let ends = ["–", " - ", "..", " to "]
        .iter()
        .find_map(|between| text.split_once(between));
    let (start, end) = match ends {
        Some((start, end)) if !end.trim().is_empty() => (start, Some(parse_date(end, locale)?)),
        Some((start, _)) => (start, None),
        None => (text, None),
    };
    Some(DateSelection::Range {
        start: Some(parse_date(start, locale)?),
        end,
    })
}

pub(crate) fn format_date(date: Date) -> String {
    format!("{:04}-{:02}-{:02}", date.year(), date.month(), date.day())
}

/// Writes a selection, and nothing for an empty one.
pub(crate) fn format_selection(selection: DateSelection) -> String {
    match selection {
        DateSelection::Single(date) => date.map(format_date).unwrap_or_default(),
        DateSelection::Range {
            start: Some(start),
            end: Some(end),
        } => format!("{} – {}", format_date(start), format_date(end)),
        DateSelection::Range {
            start: Some(start),
            end: None,
        } => format!("{} – ", format_date(start)),
        DateSelection::Range { start: None, .. } => String::new(),
    }
}

/// Writes a time in the clock and with the parts a picker shows it.
pub(crate) fn format_time(time: TimeOfDay, use_24_hours: bool, seconds: bool, locale: &PickerLocale) -> String {
    let hour = if use_24_hours {
        time.hour()
    } else {
        hour_of_12(time.hour())
    };
    let mut text = format!("{:02}:{:02}", hour, time.minute());
    if seconds {
        text.push_str(&format!(":{:02}", time.second()));
    }
    if !use_24_hours {
        text.push(' ');
        text.push_str(locale.period_name(time.hour()));
    }
    text
}

/// Writes a date and a time, with how far they are from UTC.
pub(crate) fn format_datetime(value: DateTime, use_24_hours: bool, seconds: bool, locale: &PickerLocale) -> String {
    let offset = value.timezone().offset_minutes();
    let time = format_time(value.time(), use_24_hours, seconds, locale);
    let mut text = format!("{} {time} UTC", format_date(value.date()));
    if offset != 0 {
        let sign = if offset < 0 { '-' } else { '+' };
        let minutes = offset.unsigned_abs();
        text.push_str(&format!("{sign}{:02}:{:02}", minutes / 60, minutes % 60));
    }
    text
}

/// The hour a 12-hour clock shows for one in `0..=23`.
pub(crate) const fn hour_of_12(hour: u8) -> u8 {
    if hour % 12 == 0 { 12 } else { hour % 12 }
}

/// A selection offered beside a calendar, such as today or the last seven days.
///
/// The crate has no clock: what day it is today is for the application to say.
///
/// # Examples
///
/// ```
/// use aimer_picker::{Date, DatePreset, DateSelection};
///
/// let today = Date::try_new(2024, 5, 15)?;
/// let week = DatePreset::last_days("Last 7 days", today, 7);
/// assert_eq!(
///     week.selection(),
///     DateSelection::Range { start: Some(Date::try_new(2024, 5, 9)?), end: Some(today) }
/// );
/// # Ok::<(), aimer_picker::DateError>(())
/// ```
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DatePreset {
    label: Rc<str>,
    selection: DateSelection,
}

impl DatePreset {
    /// Creates a preset of any selection. One the calendar cannot take, for its mode or its bounds, is shown as disabled.
    pub fn new(label: impl Into<Rc<str>>, selection: DateSelection) -> Self {
        Self {
            label: label.into(),
            selection,
        }
    }

    /// Creates a preset of one date, for a calendar that selects one.
    pub fn date(label: impl Into<Rc<str>>, date: Date) -> Self {
        Self::new(label, DateSelection::Single(Some(date)))
    }

    /// Creates a preset of the `days` days that end with `last`, for a calendar that selects a range. None are taken for one.
    pub fn last_days(label: impl Into<Rc<str>>, last: Date, days: u16) -> Self {
        let start = last.add_days(1 - i32::from(days.max(1))).unwrap_or(last);
        Self::new(
            label,
            DateSelection::Range {
                start: Some(start),
                end: Some(last),
            },
        )
    }

    /// Returns what the preset is called.
    #[inline]
    pub fn label(&self) -> &str {
        &self.label
    }

    /// Returns what the preset selects.
    #[inline]
    pub const fn selection(&self) -> DateSelection {
        self.selection
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DateRangePolicy, TimeZonePolicy};

    const RANGE: DateSelectionMode = DateSelectionMode::Range(DateRangePolicy::inclusive());

    fn date(year: i32, month: u8, day: u8) -> Date {
        Date::try_new(year, month, day).unwrap()
    }

    #[test]
    fn a_date_is_read_in_every_order_that_can_only_mean_one_day() {
        let locale = PickerLocale::new();
        for text in [
            "2024-05-15",
            "2024/5/15",
            " 2024.05.15 ",
            "May 15, 2024",
            "15 may 2024",
            "2024 May 15",
        ] {
            assert_eq!(parse_date(text, &locale), Some(date(2024, 5, 15)), "{text}");
        }
        for text in [
            "",
            "2024-05",
            "5/6/2024",
            "24-05-15",
            "2024-02-30",
            "2024-13-01",
            "2024-05-15-1",
            "Ju 1 2024",
            "2024-05-999",
            "+2024-5-1",
        ] {
            assert_eq!(parse_date(text, &locale), None, "{text}");
        }
        // `Jul` is one month, and `Jan` in full is found before what it begins.
        assert_eq!(parse_date("Jul 1 2024", &locale), Some(date(2024, 7, 1)));
    }

    #[test]
    fn a_locale_brings_its_names_and_its_first_day() {
        let korean = PickerLocale::from(Locale::new("ko"));
        assert_eq!(korean.month_name(5), "5월");
        assert_eq!(korean.weekday_name(Weekday::Monday), "월");
        assert_eq!((korean.period_name(11), korean.period_name(12)), ("오전", "오후"));
        assert_eq!(korean.first_day_of_week(), Weekday::Sunday);
        assert_eq!(parse_date("15 май 2024", &Locale::new("ru").into()), Some(date(2024, 5, 15)));
    }

    #[test]
    fn names_are_equal_whoever_gave_them() {
        let locale = PickerLocale::new();
        let given = PickerLocale::new().months(*Locale::new("en").month_names());
        assert_eq!(locale, given);
        assert_ne!(locale, given.periods(["am", "pm"]));
    }

    #[test]
    fn a_month_is_read_by_its_name_in_the_locale() {
        let locale = PickerLocale::new().months([
            "一月",
            "二月",
            "三月",
            "四月",
            "五月",
            "六月",
            "七月",
            "八月",
            "九月",
            "十月",
            "十一月",
            "十二月",
        ]);
        assert_eq!(parse_date("2024 五月 15", &locale), Some(date(2024, 5, 15)));
        assert_eq!(parse_date("2024 May 15", &locale), None);
    }

    #[test]
    fn what_is_written_for_a_selection_is_read_back() {
        let locale = PickerLocale::new();
        let (first, last) = (date(2024, 5, 10), date(2024, 5, 15));
        for end in [None, Some(last)] {
            let range = DateSelection::Range {
                start: Some(first),
                end,
            };
            assert_eq!(parse_selection(&format_selection(range), RANGE, &locale), Some(range));
        }
        let single = DateSelection::Single(Some(first));
        assert_eq!(
            parse_selection(&format_selection(single), DateSelectionMode::Single, &locale),
            Some(single)
        );
        let both = DateSelection::Range {
            start: Some(first),
            end: Some(last),
        };
        for text in [
            "2024-05-10 to 2024-05-15",
            "2024-05-10..2024-05-15",
            "2024-05-10 - 2024-05-15",
        ] {
            assert_eq!(parse_selection(text, RANGE, &locale), Some(both), "{text}");
        }
        assert_eq!(
            parse_selection("2024-05-10 – 2024-05", RANGE, &locale),
            None,
            "the end is half typed"
        );
        assert_eq!(parse_selection("", RANGE, &locale), None);
    }

    #[test]
    fn a_time_is_written_in_its_clock_and_a_date_time_with_its_zone() {
        let locale = PickerLocale::new().periods(["vorm.", "nachm."]);
        let time = TimeOfDay::try_new(0, 5, 9, 0).unwrap();
        assert_eq!(format_time(time, true, true, &locale), "00:05:09");
        assert_eq!(format_time(time, false, false, &locale), "12:05 vorm.");
        let at = |minutes| {
            let zone = if minutes == 0 {
                TimeZonePolicy::Utc
            } else {
                TimeZonePolicy::fixed_offset(minutes).unwrap()
            };
            format_datetime(
                DateTime::try_new(date(2024, 5, 15), time, zone).unwrap(),
                true,
                false,
                &locale,
            )
        };
        assert_eq!(at(0), "2024-05-15 00:05 UTC");
        assert_eq!(at(330), "2024-05-15 00:05 UTC+05:30");
        assert_eq!(at(-30), "2024-05-15 00:05 UTC-00:30");
    }

    #[test]
    fn the_last_days_are_as_many_as_said_and_one_at_least() {
        let today = date(2024, 3, 1);
        let start = |days| match DatePreset::last_days("", today, days).selection() {
            DateSelection::Range { start, end } => {
                assert_eq!(end, Some(today));
                start.unwrap()
            }
            single => panic!("{single:?}"),
        };
        assert_eq!(start(2), date(2024, 2, 29));
        assert_eq!((start(1), start(0)), (today, today));
    }
}
