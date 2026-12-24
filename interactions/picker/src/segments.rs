//! The parts a time is edited by.

use crate::TimeOfDay;
use crate::locale::hour_of_12;

/// A part of a time that is edited on its own.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum TimeSegment {
    Hour,
    Minute,
    Second,
    /// Before or after noon.
    Period,
}

/// What is being typed in a segment.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Typing {
    pub(crate) segment: TimeSegment,
    pub(crate) value: u8,
    digits: u8,
    /// The time there was before the first digit, which every digit is put in: the first of two may have been brought into bounds.
    base: TimeOfDay,
}

/// What a digit did.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Typed {
    pub(crate) typing: Typing,
    /// The time it makes, unless there is none yet: the `0` of `09` is no hour of a 12-hour clock.
    pub(crate) time: Option<TimeOfDay>,
    /// Whether no digit can follow it.
    pub(crate) is_full: bool,
}

impl TimeSegment {
    /// Moves this segment of `time` by `by`, around its ends and without a change to the others. The hours go through the whole day
    /// in both clocks.
    pub(crate) fn stepped(self, time: TimeOfDay, by: i32) -> TimeOfDay {
        let around = |value: u8, count: i32| ((i32::from(value) + by.rem_euclid(count)) % count) as u8;
        match self {
            Self::Hour => with(time, self, around(time.hour(), 24)),
            Self::Minute => with(time, self, around(time.minute(), 60)),
            Self::Second => with(time, self, around(time.second(), 60)),
            Self::Period => in_period(time, (time.hour() >= 12) != (by.rem_euclid(2) == 1)),
        }
    }

    /// Puts `digit` after what is typed in this segment, or begins anew with it when it does not fit there.
    pub(crate) fn typed(self, before: Option<Typing>, digit: u8, time: TimeOfDay, use_24_hours: bool) -> Option<Typed> {
        let most = match self {
            Self::Hour if use_24_hours => 23,
            Self::Hour => 12,
            Self::Minute | Self::Second => 59,
            Self::Period => return None,
        };
        let next = before
            .filter(|typing| typing.segment == self && typing.digits == 1 && typing.value * 10 + digit <= most)
            .map(|typing| Typing {
                value: typing.value * 10 + digit,
                digits: 2,
                ..typing
            });
        let base = before
            .filter(|typing| typing.segment == self)
            .map_or(time, |typing| typing.base);
        let typing = next.unwrap_or(Typing {
            segment: self,
            value: digit,
            digits: 1,
            base,
        });
        let value = match self {
            Self::Hour if !use_24_hours => {
                (typing.value != 0).then(|| typing.value % 12 + if base.hour() >= 12 { 12 } else { 0 })
            }
            _ => Some(typing.value),
        };
        Some(Typed {
            typing,
            time: value.map(|value| with(typing.base, self, value)),
            is_full: typing.digits == 2 || typing.value * 10 > most,
        })
    }

    /// The first of this segment, or the last.
    pub(crate) fn end(self, time: TimeOfDay, last: bool) -> TimeOfDay {
        match self {
            Self::Hour => with(time, self, if last { 23 } else { 0 }),
            Self::Minute | Self::Second => with(time, self, if last { 59 } else { 0 }),
            Self::Period => in_period(time, last),
        }
    }

    /// What the segment shows of `time`, which is not a number for the half of the day.
    pub(crate) fn value(self, time: TimeOfDay, use_24_hours: bool) -> Option<u8> {
        match self {
            Self::Hour if use_24_hours => Some(time.hour()),
            Self::Hour => Some(hour_of_12(time.hour())),
            Self::Minute => Some(time.minute()),
            Self::Second => Some(time.second()),
            Self::Period => None,
        }
    }
}

/// `time` in the half of the day after noon, or before it.
pub(crate) fn in_period(time: TimeOfDay, after_noon: bool) -> TimeOfDay {
    with(
        time,
        TimeSegment::Hour,
        time.hour() % 12 + if after_noon { 12 } else { 0 },
    )
}

fn with(time: TimeOfDay, segment: TimeSegment, value: u8) -> TimeOfDay {
    let (mut hour, mut minute, mut second) = (time.hour(), time.minute(), time.second());
    match segment {
        TimeSegment::Hour => hour = value,
        TimeSegment::Minute => minute = value,
        TimeSegment::Second => second = value,
        TimeSegment::Period => unreachable!("the half of the day is set by its hour"),
    }
    TimeOfDay::try_new(hour, minute, second, time.nanosecond()).expect("a segment is kept in its range")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn time(hour: u8, minute: u8, second: u8) -> TimeOfDay {
        TimeOfDay::try_new(hour, minute, second, 7).unwrap()
    }

    /// Types `digits` one after another, and returns the last time they made and whether the segment is full.
    fn type_all(segment: TimeSegment, digits: &[u8], from: TimeOfDay, use_24_hours: bool) -> (TimeOfDay, bool) {
        let (mut typing, mut made, mut full) = (None, from, false);
        for &digit in digits {
            let typed = segment.typed(typing, digit, made, use_24_hours).unwrap();
            typing = Some(typed.typing);
            made = typed.time.unwrap_or(made);
            full = typed.is_full;
        }
        (made, full)
    }

    #[test]
    fn a_step_goes_around_the_segment_and_leaves_the_others() {
        assert_eq!(TimeSegment::Minute.stepped(time(9, 59, 5), 1), time(9, 0, 5));
        assert_eq!(TimeSegment::Second.stepped(time(9, 59, 0), -1), time(9, 59, 59));
        assert_eq!(TimeSegment::Hour.stepped(time(11, 0, 0), 1), time(12, 0, 0));
        assert_eq!(TimeSegment::Hour.stepped(time(0, 0, 0), -25), time(23, 0, 0));
        assert_eq!(TimeSegment::Minute.stepped(time(1, 1, 1), i32::MIN).hour(), 1);
        for by in [1, -1, 3] {
            assert_eq!(TimeSegment::Period.stepped(time(1, 30, 0), by), time(13, 30, 0));
        }
        assert_eq!(TimeSegment::Period.stepped(time(0, 30, 0), 2), time(0, 30, 0));
    }

    #[test]
    fn a_segment_is_full_when_no_digit_can_follow() {
        assert_eq!(
            type_all(TimeSegment::Hour, &[1], time(0, 0, 0), true),
            (time(1, 0, 0), false)
        );
        assert_eq!(
            type_all(TimeSegment::Hour, &[1, 7], time(0, 0, 0), true),
            (time(17, 0, 0), true)
        );
        assert_eq!(
            type_all(TimeSegment::Hour, &[3], time(0, 0, 0), true),
            (time(3, 0, 0), true)
        );
        assert_eq!(
            type_all(TimeSegment::Minute, &[0, 5], time(1, 59, 0), true),
            (time(1, 5, 0), true)
        );
        assert_eq!(
            type_all(TimeSegment::Minute, &[6], time(1, 59, 0), true),
            (time(1, 6, 0), true)
        );
        assert!(TimeSegment::Period.typed(None, 1, time(0, 0, 0), false).is_none());
    }

    #[test]
    fn the_hours_of_a_12_hour_clock_stay_in_their_half_of_the_day() {
        assert_eq!(
            type_all(TimeSegment::Hour, &[1, 2], time(9, 0, 0), false),
            (time(0, 0, 0), true)
        );
        assert_eq!(
            type_all(TimeSegment::Hour, &[1, 2], time(21, 0, 0), false),
            (time(12, 0, 0), true)
        );
        assert_eq!(
            type_all(TimeSegment::Hour, &[0], time(21, 0, 0), false),
            (time(21, 0, 0), false)
        );
        assert_eq!(
            type_all(TimeSegment::Hour, &[0, 9], time(13, 0, 0), false),
            (time(21, 0, 0), true)
        );
        assert_eq!(
            type_all(TimeSegment::Hour, &[1, 3], time(9, 0, 0), false),
            (time(3, 0, 0), true),
            "there is no 13"
        );
    }

    #[test]
    fn a_second_digit_is_put_in_the_time_before_the_first() {
        // The `1` was brought to the lower bound, 09:30, before the `0` came.
        let first = TimeSegment::Hour.typed(None, 1, time(12, 5, 0), true).unwrap();
        let second = TimeSegment::Hour
            .typed(Some(first.typing), 0, time(9, 30, 0), true)
            .unwrap();
        assert_eq!(second.time, Some(time(10, 5, 0)));
    }
}
