use aimer_events::element::{Modifiers, NamedKey};

use crate::{CalendarNavigation, Date, DateTime, DateTimePicker, DateTimePickerPolicy, TimeOfDay, TimeZonePolicy};

pub(super) fn default_datetime_picker() -> DateTimePicker {
    let value = DateTime::try_new(default_date(), TimeOfDay::midnight(), TimeZonePolicy::Utc)
        .expect("default date-time is valid");
    DateTimePicker::try_new(
        Some(value),
        DateTimePickerPolicy::unbounded(TimeZonePolicy::Utc),
    )
    .expect("default date-time policy accepts its value")
}

pub(super) fn default_date() -> Date {
    Date::try_new(1970, 1, 1).expect("the epoch is a valid date")
}

pub(super) fn calendar_navigation(
    key: &NamedKey,
    modifiers: &Modifiers,
) -> Option<CalendarNavigation> {
    Some(match key {
        NamedKey::ArrowLeft => CalendarNavigation::PreviousDay,
        NamedKey::ArrowRight => CalendarNavigation::NextDay,
        NamedKey::ArrowUp => CalendarNavigation::PreviousWeek,
        NamedKey::ArrowDown => CalendarNavigation::NextWeek,
        NamedKey::PageUp => CalendarNavigation::PreviousMonth,
        NamedKey::PageDown => CalendarNavigation::NextMonth,
        NamedKey::Home if modifiers.ctrl => CalendarNavigation::PreviousYear,
        NamedKey::End if modifiers.ctrl => CalendarNavigation::NextYear,
        _ => return None,
    })
}
