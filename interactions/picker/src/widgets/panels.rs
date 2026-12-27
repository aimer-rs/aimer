//! The panels an application puts where it likes: [`DatePanel`], [`TimePanel`], [`TimeWheel`] and [`DateTimePanel`].

use std::rc::Rc;

use aimer_style::{TextStyle, ThemeTokens};
use aimer_widget::base::BuildContext;
use aimer_widget::{AnyElement, Widget};

use super::moment_layout::MomentLayout;
use super::moment_panel::MomentPanel;
use super::time_wheel::WheelModel;
use super::widget_helpers::default_date;
use crate::{
    Calendar, Date, DatePreset, DateSelection, DateSelectionMode, DateTime, DateTimeBounds, DateTimePickerPolicy,
    PickerLocale, TimeOfDay, TimeZonePolicy,
};

/// What every panel can be told.
macro_rules! panel_settings {
    () => {
        /// Sets the names the panel shows, and the day its weeks begin with: an [`aimer_i18n::Locale`], or names of your own.
        #[inline]
        pub fn locale(mut self, locale: impl Into<PickerLocale>) -> Self {
            self.0.locale = locale.into();
            self
        }

        /// Sets how wide the panel is, in logical pixels, where there is as much room. It is as tall as what is in it. One too
        /// narrow for its parts is ignored.
        #[inline]
        pub fn width(mut self, width: f32) -> Self {
            if width.is_finite() && width >= MomentLayout::NARROWEST {
                self.0.width = width;
            }
            self
        }

        /// Sets the font of the panel. The color is that of the theme.
        #[inline]
        pub fn text_style(mut self, text_style: TextStyle) -> Self {
            self.0.text_style = text_style;
            self
        }

        /// Sets the colors and the shape of the panel, which are the theme's unless it is said.
        #[inline]
        pub fn tokens(mut self, tokens: ThemeTokens) -> Self {
            self.0.tokens = Some(tokens.normalized());
            self
        }

        /// Sets whether the panel takes the focus when it appears, as one that was opened over other things does. It does not
        /// unless it is said.
        #[inline]
        pub fn autofocus(mut self, autofocus: bool) -> Self {
            self.0.autofocus = autofocus;
            self
        }

        /// Registers what Return calls.
        #[inline]
        pub fn on_submit(mut self, on_submit: impl Fn() + 'static) -> Self {
            self.0.on_submit = Some(Rc::new(on_submit));
            self
        }

        /// Registers what is called when what the panel is hosted in may have been taken away.
        pub(super) fn on_close(mut self, on_close: impl Fn() + 'static) -> Self {
            self.0.on_close = Some(Rc::new(on_close));
            self
        }
    };
}

/// What the panels that show a time can be told.
macro_rules! time_settings {
    () => {
        /// Sets whether the hours go to 23, instead of twice to 12.
        #[inline]
        pub fn use_24_hours(mut self, use_24_hours: bool) -> Self {
            self.0.use_24_hours = use_24_hours;
            self
        }

        /// Sets whether the seconds are shown. A time that is picked without them has none.
        #[inline]
        pub fn seconds(mut self, seconds: bool) -> Self {
            self.0.seconds = seconds;
            self
        }
    };
}

macro_rules! panel_widget {
    ($panel:ident, $name:literal) => {
        impl Default for $panel {
            #[track_caller]
            fn default() -> Self {
                Self::new()
            }
        }

        impl Widget for $panel {
            fn to_element(self, ctx: &BuildContext) -> AnyElement {
                self.0.to_element(ctx)
            }

            fn name(&self) -> &'static str {
                $name
            }
        }
    };
}

/// A panel that selects a date, or a range of them: the date as text, a calendar, and selections to start from.
///
/// It has no OK and no Cancel: [`on_change`](Self::on_change) is called with every selection, and what is around it says what
/// closing it means. It can be put anywhere; [`DatePickerView`](crate::DatePickerView) opens one under a field.
///
/// The title of the calendar opens the months, and then the years. The arrows go through the days, Page Up and Page Down through
/// the months; Return calls [`on_submit`](Self::on_submit). Of a range, each end is picked by Return or a space, and a third Return
/// submits it.
///
/// # Examples
///
/// ```
/// use aimer_picker::{
///     Calendar, Date, DateBounds, DatePanel, DatePreset, DateRangePolicy, DateSelectionMode,
/// };
///
/// let today = Date::try_new(2024, 5, 15)?;
/// let range = DateSelectionMode::Range(DateRangePolicy::inclusive());
/// let calendar = Calendar::try_new(today, DateBounds::unbounded(), range)?;
/// let panel = DatePanel::new()
///     .calendar(calendar)
///     .today(today)
///     .presets([DatePreset::last_days("Last 7 days", today, 7)])
///     .on_change(|selection| println!("{selection:?}"));
/// # let _ = panel;
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone)]
pub struct DatePanel(MomentPanel);

impl DatePanel {
    /// How wide the panel is, in logical pixels, unless it is said.
    pub const DEFAULT_WIDTH: f32 = 280.0;

    /// Creates a panel without a selection, which takes one date of any year.
    #[track_caller]
    pub fn new() -> Self {
        let mut panel = MomentPanel::new("DatePanel", Self::DEFAULT_WIDTH);
        panel.calendar = Some(Calendar::new(default_date()));
        panel.has_text = true;
        Self(panel)
    }

    /// Sets what can be selected, and what is to begin with. Another calendar, given later, is taken over; one with the selection
    /// the panel has already leaves it as it is.
    #[inline]
    pub fn calendar(mut self, calendar: Calendar) -> Self {
        self.0.calendar = Some(calendar);
        self
    }

    /// Sets the day to mark as the one it is.
    #[inline]
    pub fn today(mut self, today: Date) -> Self {
        self.0.today = Some(today);
        self
    }

    /// Sets the selections that are offered under the calendar.
    #[inline]
    pub fn presets(mut self, presets: impl IntoIterator<Item = DatePreset>) -> Self {
        self.0.presets = presets.into_iter().collect();
        self
    }

    /// Registers what is given each selection, by a press, a key, a preset or the text. A range is given with its first day alone
    /// too: see [`DateSelection::is_complete`].
    #[inline]
    pub fn on_change(mut self, on_change: impl Fn(DateSelection) + 'static) -> Self {
        self.0.on_change = Some(Rc::new(move |selection, _| on_change(selection)));
        self
    }

    panel_settings!();
}

panel_widget!(DatePanel, "DatePanel");

/// A panel that edits a time by its hours, minutes, seconds and half of the day.
///
/// Digits are typed in the part that has the focus, and go on to the next when no other can follow. Up and Down step it, as do the
/// buttons beside the parts, a drag up or down and a scroll over it; Left, Right and Tab go to another. Return calls
/// [`on_submit`](Self::on_submit).
///
/// # Examples
///
/// ```
/// use aimer_picker::{TimeOfDay, TimePanel};
///
/// let panel = TimePanel::new()
///     .time(TimeOfDay::try_new(9, 30, 0, 0)?)
///     .use_24_hours(true)
///     .seconds(false)
///     .on_change(|time| println!("{:02}:{:02}", time.hour(), time.minute()));
/// # let _ = panel;
/// # Ok::<(), aimer_picker::TimeError>(())
/// ```
#[derive(Clone)]
pub struct TimePanel(MomentPanel);

impl TimePanel {
    /// How wide the panel is, in logical pixels, unless it is said.
    pub const DEFAULT_WIDTH: f32 = 208.0;

    /// Creates a panel at midnight, in the 12-hour clock.
    #[track_caller]
    pub fn new() -> Self {
        let mut panel = MomentPanel::new("TimePanel", Self::DEFAULT_WIDTH);
        panel.time = Some(TimeOfDay::midnight());
        Self(panel)
    }

    /// Sets the time the panel begins with. Another one, given later, is taken over; the same one leaves what was picked.
    #[inline]
    pub fn time(mut self, time: TimeOfDay) -> Self {
        self.0.time = Some(time);
        self
    }

    /// Registers what is given each time the panel is brought to.
    #[inline]
    pub fn on_change(mut self, on_change: impl Fn(TimeOfDay) + 'static) -> Self {
        self.0.on_change = Some(Rc::new(move |_, time| on_change(time)));
        self
    }

    time_settings!();
    panel_settings!();
}

panel_widget!(TimePanel, "TimePanel");

/// A panel that turns to a time, as that of iOS does: a drum of rows for the hours, the minutes, the seconds and the half of the
/// day, with the time in the band across their middle.
///
/// A drum follows the finger and goes on when it is thrown, until it comes to rest on a row. A press on a row brings that one to
/// the middle. The hours, the minutes and the seconds have no end, and the half of the day changes as the hours go past noon or
/// midnight. A [`TimePanel`] is smaller, and picks the same times with the keyboard in mind.
///
/// Each row that comes to the band is felt as a light tick, where the device has haptic feedback. A time that the application
/// sets is not.
///
/// With the focus, the arrows up and down go to the row above and below, those to the sides to another drum, digits type the
/// number of the row, and Return calls [`on_submit`](Self::on_submit). A mouse wheel turns the drum under it then.
///
/// # Examples
///
/// ```
/// use aimer_picker::{TimeOfDay, TimeWheel};
///
/// let wheel = TimeWheel::new()
///     .time(TimeOfDay::try_new(9, 30, 0, 0)?)
///     .on_change(|time| println!("{:02}:{:02}", time.hour(), time.minute()));
/// # let _ = wheel;
/// # Ok::<(), aimer_picker::TimeError>(())
/// ```
#[derive(Clone)]
pub struct TimeWheel(WheelModel);

impl TimeWheel {
    /// How wide the panel is, in logical pixels, unless it is said.
    pub const DEFAULT_WIDTH: f32 = 240.0;

    /// Creates a wheel at midnight, in the 12-hour clock and without seconds.
    #[track_caller]
    pub fn new() -> Self {
        Self(WheelModel::new(Self::DEFAULT_WIDTH))
    }

    /// Sets the time the wheel begins with. It turns to another one that is given later; the same one leaves what was picked.
    #[inline]
    pub fn time(mut self, time: TimeOfDay) -> Self {
        self.0.time = time;
        self
    }

    /// Registers what is given each time the wheel is brought to.
    ///
    /// While a finger turns a drum, that is each time in the band. Once it is thrown it is the time it will come to rest on, and
    /// not those on the way, so what was given last is always what the wheel ends with.
    #[inline]
    pub fn on_change(mut self, on_change: impl Fn(TimeOfDay) + 'static) -> Self {
        self.0.on_change = Some(Rc::new(on_change));
        self
    }

    time_settings!();
    panel_settings!();
}

panel_widget!(TimeWheel, "TimeWheel");

/// A panel that edits a date and a time together: a [`DatePanel`] of one date with a [`TimePanel`] under it.
///
/// Both are kept within the bounds of the [`policy`](Self::policy): a date that is allowed at another time only is selected with
/// the nearest time that is.
///
/// # Examples
///
/// ```
/// use aimer_picker::{Date, DateTime, DateTimePanel, TimeOfDay, TimeZonePolicy};
///
/// let start = DateTime::try_new(Date::try_new(2024, 5, 15)?, TimeOfDay::try_new(9, 30, 0, 0)?, TimeZonePolicy::Utc)?;
/// let panel = DateTimePanel::new()
///     .value(start)
///     .on_change(|value| println!("{value:?}"));
/// # let _ = panel;
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone)]
pub struct DateTimePanel(MomentPanel, DateTimeSettings);

/// What the calendar of the panel is made from, once all of it is known.
#[derive(Clone)]
struct DateTimeSettings {
    value: DateTime,
    disabled_dates: Vec<Date>,
    on_change: Option<Rc<dyn Fn(DateTime)>>,
}

impl DateTimePanel {
    /// How wide the panel is, in logical pixels, unless it is said.
    pub const DEFAULT_WIDTH: f32 = 280.0;

    /// Creates a panel at the beginning of 1970 in UTC, without bounds.
    #[track_caller]
    pub fn new() -> Self {
        let mut panel = MomentPanel::new("DateTimePanel", Self::DEFAULT_WIDTH);
        panel.has_text = true;
        let value = DateTime::try_new(default_date(), TimeOfDay::midnight(), TimeZonePolicy::Utc)
            .expect("the epoch is a valid date-time");
        Self(
            panel,
            DateTimeSettings {
                value,
                disabled_dates: Vec::new(),
                on_change: None,
            },
        )
    }

    /// Sets the date and the time the panel begins with, in the time zone of the policy, if there is one. Others, given later, are
    /// taken over; the same ones leave what was picked. Those out of the bounds are brought to the nearest within.
    #[inline]
    pub fn value(mut self, value: DateTime) -> Self {
        self.1.value = value;
        self
    }

    /// Sets the time zone, and the first and the last date-time that can be picked. Without one it is the zone of the value, and
    /// there are no bounds.
    #[inline]
    pub fn policy(mut self, policy: DateTimePickerPolicy) -> Self {
        self.0.policy = Some(policy);
        self
    }

    /// Sets dates that are shown and cannot be selected.
    #[inline]
    pub fn disabled_dates(mut self, dates: impl IntoIterator<Item = Date>) -> Self {
        self.1.disabled_dates = dates.into_iter().collect();
        self
    }

    /// Sets the day to mark as the one it is.
    #[inline]
    pub fn today(mut self, today: Date) -> Self {
        self.0.today = Some(today);
        self
    }

    /// Registers what is given each date-time the panel is brought to.
    pub fn on_change(mut self, on_change: impl Fn(DateTime) + 'static) -> Self {
        self.1.on_change = Some(Rc::new(on_change));
        self
    }

    time_settings!();
    panel_settings!();

    fn into_panel(self) -> MomentPanel {
        let Self(
            mut panel,
            DateTimeSettings {
                value,
                disabled_dates,
                on_change,
            },
        ) = self;
        let policy = panel
            .policy
            .unwrap_or_else(|| DateTimePickerPolicy::unbounded(value.timezone()));
        let (date, time) = nearest_within(value, policy.bounds());
        let bounds = policy.date_bounds();
        let mut calendar =
            Calendar::try_new(date, bounds, DateSelectionMode::Single).expect("the date was brought within the bounds");
        // The value may be a date that is disabled, as that of a picker may; it is selected before that is known.
        calendar
            .set_selection(DateSelection::Single(Some(date)))
            .expect("the date is within the bounds");
        calendar.set_disabled_dates(disabled_dates);
        panel.calendar = Some(calendar);
        panel.time = Some(time);
        panel.policy = Some(policy);
        panel.on_change = on_change.map(|on_change| {
            Rc::new(move |selection, time| {
                if let DateSelection::Single(Some(date)) = selection
                    && let Ok(value) = DateTime::try_new(date, time, policy.timezone())
                {
                    on_change(value);
                }
            }) as Rc<dyn Fn(DateSelection, TimeOfDay)>
        });
        panel
    }
}

/// The date and the time of `value`, or of the bound it is past.
fn nearest_within(value: DateTime, bounds: DateTimeBounds) -> (Date, TimeOfDay) {
    let at = (value.date(), value.time());
    let of = |bound: DateTime| (bound.date(), bound.time());
    let at = bounds.min().map(of).map_or(at, |min| at.max(min));
    bounds.max().map(of).map_or(at, |max| at.min(max))
}

impl Default for DateTimePanel {
    #[track_caller]
    fn default() -> Self {
        Self::new()
    }
}

impl Widget for DateTimePanel {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        self.into_panel().to_element(ctx)
    }

    fn name(&self) -> &'static str {
        "DateTimePanel"
    }
}
