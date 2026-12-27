//! Dates and times without a time zone, and how far one is from UTC.

use std::fmt;

/// Why a date, a time or an offset does not exist.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DateTimeError {
    /// The Gregorian calendar has no such date.
    InvalidDate,
    /// A 24-hour clock shows no such time.
    InvalidTime,
    /// The offset is not between -23:59 and +23:59.
    InvalidOffset,
    /// The timestamp is in a year that cannot be represented.
    TimestampOverflow,
}

impl fmt::Display for DateTimeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::InvalidDate => "invalid Gregorian date",
            Self::InvalidTime => "invalid 24-hour time",
            Self::InvalidOffset => "UTC offset must be between -23:59 and +23:59",
            Self::TimestampOverflow => "timestamp cannot be represented",
        })
    }
}

impl std::error::Error for DateTimeError {}

/// A day of the week, in the order of a week that begins with Monday.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum Weekday {
    /// Monday.
    Monday,
    /// Tuesday.
    Tuesday,
    /// Wednesday.
    Wednesday,
    /// Thursday.
    Thursday,
    /// Friday.
    Friday,
    /// Saturday.
    Saturday,
    /// Sunday.
    Sunday,
}

impl Weekday {
    /// Returns the zero-based Monday-first index.
    #[inline]
    pub const fn index(self) -> u8 {
        self as u8
    }

    /// Returns the weekday with a zero-based Monday-first index. Those past Sunday are taken for it.
    #[inline]
    pub const fn from_index(index: u8) -> Self {
        match index {
            0 => Self::Monday,
            1 => Self::Tuesday,
            2 => Self::Wednesday,
            3 => Self::Thursday,
            4 => Self::Friday,
            5 => Self::Saturday,
            _ => Self::Sunday,
        }
    }
}

/// A day of the Gregorian calendar.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct CivilDate {
    year: i32,
    month: u8,
    day: u8,
}

impl CivilDate {
    /// Creates a date from a year, a month from 1 and a day from 1, if there is such a day.
    pub const fn new(year: i32, month: u8, day: u8) -> Result<Self, DateTimeError> {
        if day == 0 || day > days_in_month(year, month) {
            return Err(DateTimeError::InvalidDate);
        }
        Ok(Self { year, month, day })
    }

    /// Returns the year.
    #[inline]
    pub const fn year(self) -> i32 {
        self.year
    }

    /// Returns the month, from 1.
    #[inline]
    pub const fn month(self) -> u8 {
        self.month
    }

    /// Returns the day of the month, from 1.
    #[inline]
    pub const fn day(self) -> u8 {
        self.day
    }

    /// Returns the day of the week.
    pub const fn weekday(self) -> Weekday {
        // The first of January 1970 was a Thursday.
        Weekday::from_index((days_from_civil(self) + 3).rem_euclid(7) as u8)
    }

    /// Returns whether the year has a 29th of February.
    #[inline]
    pub const fn is_leap_year(year: i32) -> bool {
        year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
    }
}

/// A time on a 24-hour clock.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct CivilTime {
    hour: u8,
    minute: u8,
    second: u8,
}

impl CivilTime {
    /// Creates a time, if a clock shows it. There are no leap seconds.
    pub const fn new(hour: u8, minute: u8, second: u8) -> Result<Self, DateTimeError> {
        if hour > 23 || minute > 59 || second > 59 {
            return Err(DateTimeError::InvalidTime);
        }
        Ok(Self { hour, minute, second })
    }

    /// Returns the hour, up to 23.
    #[inline]
    pub const fn hour(self) -> u8 {
        self.hour
    }

    /// Returns the minute, up to 59.
    #[inline]
    pub const fn minute(self) -> u8 {
        self.minute
    }

    /// Returns the second, up to 59.
    #[inline]
    pub const fn second(self) -> u8 {
        self.second
    }
}

/// A date and a time of that day.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct CivilDateTime {
    date: CivilDate,
    time: CivilTime,
}

impl CivilDateTime {
    /// Creates a date with a time.
    #[inline]
    pub const fn new(date: CivilDate, time: CivilTime) -> Self {
        Self { date, time }
    }

    /// Returns what a clock `offset` from UTC shows at a Unix timestamp in seconds.
    ///
    /// # Examples
    ///
    /// ```
    /// use aimer_i18n::{CivilDateTime, UtcOffset};
    ///
    /// let there = CivilDateTime::from_timestamp(0, UtcOffset::from_minutes(-300)?)?;
    /// assert_eq!((there.date().year(), there.time().hour()), (1969, 19));
    /// # Ok::<(), aimer_i18n::DateTimeError>(())
    /// ```
    pub fn from_timestamp(seconds: i64, offset: UtcOffset) -> Result<Self, DateTimeError> {
        let local = seconds
            .checked_add(i64::from(offset.minutes()) * 60)
            .ok_or(DateTimeError::TimestampOverflow)?;
        let date = civil_from_days(local.div_euclid(86_400)).ok_or(DateTimeError::TimestampOverflow)?;
        let second = local.rem_euclid(86_400);
        let time = CivilTime::new((second / 3_600) as u8, (second / 60 % 60) as u8, (second % 60) as u8)?;
        Ok(Self { date, time })
    }

    /// Returns the date.
    #[inline]
    pub const fn date(self) -> CivilDate {
        self.date
    }

    /// Returns the time.
    #[inline]
    pub const fn time(self) -> CivilTime {
        self.time
    }
}

/// How far a clock is ahead of UTC. It is written as `+05:30` or `-05:00`.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct UtcOffset {
    minutes: i16,
}

impl UtcOffset {
    /// No offset.
    pub const UTC: Self = Self { minutes: 0 };

    /// Creates an offset of minutes, which are negative behind UTC, up to a minute less than a day.
    pub const fn from_minutes(minutes: i32) -> Result<Self, DateTimeError> {
        if minutes <= -1440 || minutes >= 1440 {
            return Err(DateTimeError::InvalidOffset);
        }
        Ok(Self { minutes: minutes as i16 })
    }

    /// Returns the minutes, which are negative behind UTC.
    #[inline]
    pub const fn minutes(self) -> i32 {
        self.minutes as i32
    }
}

impl fmt::Display for UtcOffset {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let sign = if self.minutes < 0 { '-' } else { '+' };
        let minutes = self.minutes.unsigned_abs();
        write!(formatter, "{sign}{:02}:{:02}", minutes / 60, minutes % 60)
    }
}

/// Zero for a month there is none of.
const fn days_in_month(year: i32, month: u8) -> u8 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if CivilDate::is_leap_year(year) => 29,
        2 => 28,
        _ => 0,
    }
}

// Both ways between a date and the days since 1970 count in eras of 400 years, which all have as many days, and in years
// that begin with March, so that the leap day is the last.

const fn days_from_civil(date: CivilDate) -> i64 {
    let month = date.month as i64;
    let year = date.year as i64 - (month <= 2) as i64;
    let era = year.div_euclid(400);
    let year_of_era = year.rem_euclid(400);
    let day_of_year = (153 * ((month + 9) % 12) + 2) / 5 + date.day as i64 - 1;
    era * 146_097 + year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year - 719_468
}

fn civil_from_days(days: i64) -> Option<CivilDate> {
    let days = days.checked_add(719_468)?;
    let era = days.div_euclid(146_097);
    let day_of_era = days.rem_euclid(146_097);
    let year_of_era = (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_from_march = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * month_from_march + 2) / 5 + 1) as u8;
    let month = (if month_from_march < 10 { month_from_march + 3 } else { month_from_march - 9 }) as u8;
    let year = i32::try_from(year_of_era + era * 400 + i64::from(month <= 2)).ok()?;
    Some(CivilDate { year, month, day })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(year: i32, month: u8, day: u8) -> CivilDate {
        CivilDate::new(year, month, day).expect("the test's date exists")
    }

    #[test]
    fn only_days_and_times_that_exist_are_created() {
        assert!(CivilDate::new(2024, 2, 29).is_ok());
        for (year, month, day) in [(2023, 2, 29), (1900, 2, 29), (2024, 0, 1), (2024, 13, 1), (2024, 4, 31), (2024, 1, 0)] {
            assert_eq!(CivilDate::new(year, month, day), Err(DateTimeError::InvalidDate), "{year}-{month}-{day}");
        }
        assert!(CivilTime::new(23, 59, 59).is_ok());
        for (hour, minute, second) in [(24, 0, 0), (0, 60, 0), (0, 0, 60)] {
            assert_eq!(CivilTime::new(hour, minute, second), Err(DateTimeError::InvalidTime));
        }
    }

    #[test]
    fn a_date_has_its_day_of_the_week() {
        for (day, weekday) in [
            (date(1970, 1, 1), Weekday::Thursday),
            (date(2024, 1, 2), Weekday::Tuesday),
            (date(2024, 2, 29), Weekday::Thursday),
            (date(1969, 12, 31), Weekday::Wednesday),
            (date(1600, 1, 1), Weekday::Saturday),
        ] {
            assert_eq!(day.weekday(), weekday, "{day:?}");
        }
    }

    #[test]
    fn days_are_counted_both_ways_alike() {
        // Every day of a few years, among them a leap one, one of a century without a leap day, and years before zero.
        for from in [date(1899, 12, 1), date(1999, 12, 1), date(2023, 12, 1), date(-1, 12, 1)] {
            let first = days_from_civil(from);
            let mut before = None;
            for days in first..first + 800 {
                let day = civil_from_days(days).expect("in range");
                assert_eq!(days_from_civil(day), days);
                assert_eq!(CivilDate::new(day.year, day.month, day.day), Ok(day));
                assert!(before < Some(day), "{day:?}");
                before = Some(day);
            }
        }
    }

    #[test]
    fn a_timestamp_is_read_on_the_clock_it_is_shown_on() {
        let at = |seconds, minutes| {
            CivilDateTime::from_timestamp(seconds, UtcOffset::from_minutes(minutes).expect("the test's offset exists"))
        };
        let time = |hour, minute| CivilTime::new(hour, minute, 0).expect("the test's time exists");
        assert_eq!(at(0, 150), Ok(CivilDateTime::new(date(1970, 1, 1), time(2, 30))));
        assert_eq!(at(0, -300), Ok(CivilDateTime::new(date(1969, 12, 31), time(19, 0))));
        assert_eq!(at(i64::MAX, 60), Err(DateTimeError::TimestampOverflow));
        assert_eq!(at(i64::MIN, 0), Err(DateTimeError::TimestampOverflow));
    }

    #[test]
    fn an_offset_is_less_than_a_day_and_written_with_its_sign() {
        let written = |minutes| UtcOffset::from_minutes(minutes).map(|offset| offset.to_string());
        assert_eq!(written(0).as_deref(), Ok("+00:00"));
        assert_eq!(written(330).as_deref(), Ok("+05:30"));
        assert_eq!(written(-1439).as_deref(), Ok("-23:59"));
        assert_eq!(written(1440), Err(DateTimeError::InvalidOffset));
        assert_eq!(written(i32::MIN), Err(DateTimeError::InvalidOffset));
    }
}
