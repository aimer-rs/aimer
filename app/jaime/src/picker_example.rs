//! A gallery of Aimer's date, time and color pickers.
//!
//! Every picker comes in two forms: a field, which opens its panel in a popup
//! and reports what was confirmed, and the panel itself, which sits in the page
//! and reports every change. The page shows both, with the value each one
//! reported last, and a bar of options that all of them follow.
//!
//! A picker keeps its own value. The page only writes down what it is told, and
//! does so in the card it happened in, so that dragging over a color rebuilds
//! one card and not the page.

use std::rc::Rc;

use aimer::grid::{Grid, GridAlignment, GridItem, GridTrack};
use aimer::picker::{
    Calendar, CalendarView, ColorNotation, ColorPanel, ColorPicker, ColorPickerView, Date,
    DateBounds, DatePanel, DatePicker, DatePickerView, DatePreset, DateRangePolicy, DateSelection,
    DateSelectionMode, DateTime, DateTimePanel, DateTimePicker, DateTimePickerPolicy,
    DateTimePickerView, Hsva, PickerLocale, Swatch, SwatchId, TimeOfDay, TimePanel, TimePicker,
    TimePickerView, TimeWheel, TimeZonePolicy, Weekday,
};
use aimer::quiver::AimerApp;
use aimer::selection::Switch;
use aimer::style::{
    BorderSlice, BorderStyle, BoxAlignment, BoxBorder, BoxDecoration, FontWeight, LayoutSpacing,
    Stroke, TextStyle, Theme, ThemeData,
};
use aimer::text::Text;
use aimer::{
    AnyWidget, BuildContext, Color, Column, Container, Dimension, Row, ScrollAxis, Scrollable,
    SizedBox, State, StateUpdater, StateView, StatefulWidget, Widget,
};

use crate::showcase::{COMPACT_WIDTH, SIDEBAR_WIDTH};
use crate::theme;

/// The width of a panel and of the fields, which line up with it.
const CONTROL_WIDTH: f32 = 280.0;
/// The room between a card's edge and what is in it.
const CARD_PADDING: f32 = 16.0;
/// The width of a card where there is room for more than one in a row.
const CARD_WIDTH: f32 = CONTROL_WIDTH + 2.0 * CARD_PADDING;
/// The room between two cards.
const CARD_GAP: f32 = 16.0;

/// Builds the picker gallery without starting an application.
pub fn picker_example() -> impl Widget {
    PickerExample::new()
}

/// Starts the picker gallery as a standalone Jaime application.
pub fn start_picker_example() {
    AimerApp::start(theme::provide(picker_example()));
}

/// The options that every picker of the page follows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Options {
    use_24_hours: bool,
    seconds: bool,
    sunday_first: bool,
}

impl Options {
    /// `locale` with the weeks beginning on the chosen day.
    fn week(self, locale: PickerLocale) -> PickerLocale {
        locale.first_weekday(if self.sunday_first {
            Weekday::Sunday
        } else {
            Weekday::Monday
        })
    }
}

/// The date, time and color pickers, as fields and as panels.
#[derive(StatefulWidget)]
pub struct PickerExample;

impl PickerExample {
    /// Creates the page.
    #[inline]
    pub const fn new() -> Self {
        Self
    }
}

impl Default for PickerExample {
    #[inline]
    fn default() -> Self {
        Self::new()
    }
}

/// The retained side of the page: its options.
pub struct PickerExampleState {
    options: Options,
}

impl State<PickerExample> for PickerExampleState {
    fn create(_widget: PickerExample) -> Self {
        Self {
            options: Options {
                use_24_hours: false,
                seconds: true,
                sunday_first: false,
            },
        }
    }

    fn build(this: StateView<Self>, ctx: &BuildContext) -> impl Widget {
        let app_theme = ThemeData::copied(ctx);
        // Only what the layout is made from, so that a resize rebuilds the page
        // when a column comes or goes and not at every width.
        let (padding, columns, switches) = ctx.select_window_metrics(|window| {
            let (padding, room) = room_for_cards(
                window
                    .logical_size()
                    .width,
            );
            (
                padding,
                fitting(room, CARD_WIDTH, CARD_GAP),
                fitting(room, 190.0, CARD_GAP).min(3),
            )
        });
        let options = this.options;
        let section = |title, about, cards| section(title, about, cards, columns, &app_theme);

        Container::new()
            .width(Dimension::Percent(100.0))
            .height(Dimension::Percent(100.0))
            .color(app_theme.background_color)
            .child(
                Scrollable::new()
                    .axis(ScrollAxis::Vertical)
                    .vertical_scroll_bar(None)
                    .child(
                        Container::new().width(Dimension::Percent(100.0)).padding(LayoutSpacing::all(padding)).child(
                            Column::new()
                                .horizontal_alignment(BoxAlignment::Start)
                                .gaps(LayoutSpacing::new().bottom(32))
                                .children([
                                    options_bar(options, this.updater(), switches, &app_theme),
                                    section(
                                        "Fields",
                                        "A field opens its panel in a popup. Return or a press outside \
                                         keeps what was picked, and Escape takes it back.",
                                        field_cards(options),
                                    ),
                                    section(
                                        "Date panels",
                                        "Pick a day, type a date, or press the title for the months and \
                                         the years.",
                                        date_cards(options),
                                    ),
                                    section(
                                        "Time panels",
                                        "Type the digits, or step a part with the arrows, the buttons, \
                                         a drag or a scroll.",
                                        time_cards(options),
                                    ),
                                    section(
                                        "Color panel",
                                        "Drag, use the arrows, or type a color in any notation.",
                                        color_cards(options),
                                    ),
                                ]),
                        ),
                    ),
            )
    }
}

/// The padding of the page in a window of `width`, and the width that is left
/// for the cards beside the showcase's sidebar.
fn room_for_cards(width: f32) -> (u32, f32) {
    let (padding, pane) = if width < COMPACT_WIDTH {
        (16, width)
    } else {
        (32, width - SIDEBAR_WIDTH)
    };
    (padding, pane - 2.0 * padding as f32)
}

/// How many columns of `width` fit in `room` with `gap` between them, and never
/// none.
fn fitting(room: f32, width: f32, gap: f32) -> usize {
    (((room + gap) / (width + gap)).floor() as usize).max(1)
}

fn options_bar(
    options: Options,
    page: StateUpdater<PickerExampleState>,
    columns: usize,
    app_theme: &ThemeData,
) -> AnyWidget {
    let switch = |label: &str, value: bool, set: fn(&mut Options, bool)| {
        GridItem::new(
            Switch::new()
                .label(label)
                .value(value)
                .on_change(move |on| page.set_state(move |state| set(&mut state.options, on))),
        )
    };
    Container::new()
        .width(Dimension::Percent(100.0))
        .padding(LayoutSpacing::all(CARD_PADDING as u32))
        .box_decoration(
            BoxDecoration::new()
                .background_color(app_theme.surface_color)
                .border_radius(12),
        )
        .child(
            Grid::new()
                .columns(vec![GridTrack::Fr(1.0); columns])
                .gap(CARD_GAP)
                .horizontal_alignment(GridAlignment::Start)
                .children([
                    switch("24-hour clock", options.use_24_hours, |options, on| {
                        options.use_24_hours = on
                    }),
                    switch("Seconds", options.seconds, |options, on| {
                        options.seconds = on
                    }),
                    switch(
                        "Weeks begin on Sunday",
                        options.sunday_first,
                        |options, on| options.sunday_first = on,
                    ),
                ]),
        )
        .boxed()
}

/// A title, a line about it, and as many `columns` of cards as there is room
/// for. The cards stay the same elements when the columns change, and so keep
/// what was picked in them.
fn section(
    title: &'static str,
    about: &'static str,
    cards: Vec<PickerCard>,
    columns: usize,
    app_theme: &ThemeData,
) -> AnyWidget {
    let track = if columns == 1 {
        GridTrack::Fr(1.0)
    } else {
        GridTrack::Px(CARD_WIDTH)
    };
    Column::new()
        .horizontal_alignment(BoxAlignment::Start)
        .gaps(LayoutSpacing::new().bottom(8))
        .children([
            text(title, 20, app_theme.on_background_color, FontWeight::Bold),
            text(about, 14, theme::muted_text(app_theme), FontWeight::Normal),
            Grid::new()
                .columns(vec![track; columns])
                .gap(CARD_GAP)
                .children(
                    cards
                        .into_iter()
                        .map(GridItem::new),
                )
                .boxed(),
        ])
        .boxed()
}

fn text(text: impl Into<String>, size: u32, color: Color, weight: FontWeight) -> AnyWidget {
    Text::new(text.into())
        .text_style(
            TextStyle::new()
                .font_size(size)
                .font_weight(weight)
                .color(color),
        )
        // After the style, which has an overflow of its own.
        .wrapped()
        .boxed()
}

fn field_cards(options: Options) -> Vec<PickerCard> {
    let locale = options.week(PickerLocale::new());
    let mut cards = Vec::with_capacity(5);

    let week = locale.clone();
    cards.push(PickerCard::new(
        "Date",
        "One day.",
        options,
        Picked::Days(DateSelection::Single(Some(today()))),
        move |report| {
            DatePickerView::new()
                .picker(DatePicker::new(Some(today())))
                .today(today())
                .locale(week.clone())
                .width(CONTROL_WIDTH)
                .on_selection(move |days| report.set(Picked::Days(days)))
                .boxed()
        },
    ));
    cards.push(PickerCard::new(
        "Date range",
        "With presets for the usual ones.",
        options,
        Picked::Days(NO_RANGE),
        move |report| {
            DatePickerView::new()
                .picker(
                    DatePicker::try_range(
                        NO_RANGE,
                        DateBounds::unbounded(),
                        DateRangePolicy::inclusive(),
                    )
                    .expect("an empty range is in any bounds"),
                )
                .today(today())
                .locale(locale.clone())
                .placeholder("Select a range")
                .presets(presets())
                .width(CONTROL_WIDTH)
                .on_selection(move |days| report.set(Picked::Days(days)))
                .boxed()
        },
    ));
    cards.push(PickerCard::new(
        "Time",
        "A time of the day.",
        options,
        Picked::Time(morning()),
        move |report| {
            TimePickerView::new()
                .picker(TimePicker::new(Some(morning())))
                .use_24_hours(options.use_24_hours)
                .seconds(options.seconds)
                .width(CONTROL_WIDTH)
                .on_selection(move |time| report.set(Picked::Time(time)))
                .boxed()
        },
    ));
    cards.push(PickerCard::new(
        "Time on a wheel",
        "The same field, with a wheel in it.",
        options,
        Picked::Time(morning()),
        move |report| {
            TimePickerView::new()
                .picker(TimePicker::new(Some(morning())))
                .use_24_hours(options.use_24_hours)
                .seconds(options.seconds)
                .wheel(true)
                .width(CONTROL_WIDTH)
                .on_selection(move |time| report.set(Picked::Time(time)))
                .boxed()
        },
    ));
    let week = options.week(PickerLocale::new());
    cards.push(PickerCard::new(
        "Date and time",
        "In a time zone of its own, UTC+05:30.",
        options,
        Picked::Moment(moment()),
        move |report| {
            DateTimePickerView::new()
                .picker(
                    DateTimePicker::try_new(
                        Some(moment()),
                        DateTimePickerPolicy::unbounded(time_zone()),
                    )
                    .expect("the moment is in the time zone of the policy"),
                )
                .today(today())
                .locale(week.clone())
                .use_24_hours(options.use_24_hours)
                .seconds(options.seconds)
                .width(CONTROL_WIDTH)
                .on_selection(move |moment| {
                    if let Some(moment) = moment {
                        report.set(Picked::Moment(moment));
                    }
                })
                .boxed()
        },
    ));
    cards.push(PickerCard::new(
        "Color",
        "With an alpha channel.",
        options,
        Picked::Color(sky().to_color()),
        |report| {
            ColorPickerView::new()
                .picker(ColorPicker::new(sky(), true))
                .width(CONTROL_WIDTH)
                .on_selection(move |color| report.set(Picked::Color(color.to_color())))
                .boxed()
        },
    ));
    cards
}

fn date_cards(options: Options) -> Vec<PickerCard> {
    let plain = options.week(PickerLocale::new());
    let week = plain.clone();
    let range = PickerCard::new(
        "Range",
        "The range follows the pointer until its second day is picked.",
        options,
        Picked::Days(trip()),
        move |report| {
            DatePanel::new()
                .calendar(range_calendar())
                .today(today())
                .locale(week.clone())
                .presets(presets())
                .width(CONTROL_WIDTH)
                .on_change(move |days| report.set(Picked::Days(days)))
                .boxed()
        },
    );
    let rules = PickerCard::new(
        "Rules",
        "Working days from 6 May to 28 June 2024. The others cannot be picked or typed.",
        options,
        Picked::Days(DateSelection::Single(Some(today()))),
        move |report| {
            DatePanel::new()
                .calendar(working_days())
                .today(today())
                .locale(plain.clone())
                .width(CONTROL_WIDTH)
                .on_change(move |days| report.set(Picked::Days(days)))
                .boxed()
        },
    );
    let locale = options.week(french());
    let french = PickerCard::new(
        "Another language",
        "A bare calendar with the names of the months and the days in French.",
        options,
        Picked::Days(DateSelection::Single(Some(today()))),
        {
            let locale = locale.clone();
            move |report| {
                CalendarView::new()
                    .calendar(one_day(DateBounds::unbounded()))
                    .today(today())
                    .locale(locale.clone())
                    .width(CONTROL_WIDTH)
                    .on_selection(move |days| report.set(Picked::Days(days)))
                    .boxed()
            }
        },
    )
    .locale(locale);
    vec![range, rules, french]
}

fn time_cards(options: Options) -> Vec<PickerCard> {
    let locale = options.week(PickerLocale::new());
    vec![
        PickerCard::new(
            "Date and time",
            "The time is under the calendar.",
            options,
            Picked::Moment(moment()),
            move |report| {
                DateTimePanel::new()
                    .policy(DateTimePickerPolicy::unbounded(time_zone()))
                    .value(moment())
                    .today(today())
                    .locale(locale.clone())
                    .use_24_hours(options.use_24_hours)
                    .seconds(options.seconds)
                    .width(CONTROL_WIDTH)
                    .on_change(move |moment| report.set(Picked::Moment(moment)))
                    .boxed()
            },
        ),
        PickerCard::new(
            "Time",
            "The time alone.",
            options,
            Picked::Time(morning()),
            move |report| {
                TimePanel::new()
                    .time(morning())
                    .use_24_hours(options.use_24_hours)
                    .seconds(options.seconds)
                    .width(CONTROL_WIDTH)
                    .on_change(move |time| report.set(Picked::Time(time)))
                    .boxed()
            },
        ),
        PickerCard::new(
            "Time wheel",
            "Drag or throw a drum, or press a row of it.",
            options,
            Picked::Time(morning()),
            move |report| {
                TimeWheel::new()
                    .time(morning())
                    .use_24_hours(options.use_24_hours)
                    .seconds(options.seconds)
                    .width(CONTROL_WIDTH)
                    .on_change(move |time| report.set(Picked::Time(time)))
                    .boxed()
            },
        ),
    ]
}

fn color_cards(options: Options) -> Vec<PickerCard> {
    vec![PickerCard::new(
        "Color",
        "With swatches to begin from.",
        options,
        Picked::Color(sky().to_color()),
        |report| {
            ColorPanel::new()
                .color(sky())
                .swatches(swatches())
                .width(CONTROL_WIDTH)
                .on_change(move |color| report.set(Picked::Color(color)))
                .boxed()
        },
    )]
}

/// What a picker reported last.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Picked {
    Days(DateSelection),
    Time(TimeOfDay),
    Moment(DateTime),
    Color(Color),
}

impl Picked {
    /// The value in words.
    fn describe(self, options: Options, locale: &PickerLocale) -> String {
        match self {
            Self::Days(DateSelection::Single(None) | DateSelection::Range { start: None, .. }) => {
                "Nothing yet".to_owned()
            }
            Self::Days(DateSelection::Single(Some(date))) => describe_date(date, locale),
            Self::Days(DateSelection::Range {
                start: Some(start),
                end: None,
            }) => {
                format!("{} – …", describe_date(start, locale))
            }
            Self::Days(DateSelection::Range {
                start: Some(start),
                end: Some(end),
            }) => {
                format!(
                    "{} – {}",
                    short_date(start, locale),
                    short_date(end, locale)
                )
            }
            Self::Time(time) => describe_time(time, options, locale),
            Self::Moment(moment) => format!(
                "{}, {}",
                short_date(moment.date(), locale),
                describe_time(moment.time(), options, locale)
            ),
            Self::Color(color) => ColorNotation::Hex.format(color),
        }
    }
}

/// `We 15 May 2024`, in the words of `locale`.
fn describe_date(date: Date, locale: &PickerLocale) -> String {
    format!(
        "{} {}",
        locale.weekday_name(date.weekday()),
        short_date(date, locale)
    )
}

/// `15 May 2024`, in the words of `locale`.
fn short_date(date: Date, locale: &PickerLocale) -> String {
    format!(
        "{} {} {}",
        date.day(),
        locale.month_name(date.month()),
        date.year()
    )
}

fn describe_time(time: TimeOfDay, options: Options, locale: &PickerLocale) -> String {
    let hour = if options.use_24_hours {
        time.hour()
    } else {
        (time.hour() + 11) % 12 + 1
    };
    let mut text = format!("{hour:02}:{:02}", time.minute());
    if options.seconds {
        text.push_str(&format!(":{:02}", time.second()));
    }
    if !options.use_24_hours {
        text.push(' ');
        text.push_str(locale.period_name(time.hour()));
    }
    text
}

/// Tells a card what its picker was changed to.
#[derive(Clone, Copy)]
struct Report(StateUpdater<PickerCardState>);

impl Report {
    fn set(self, picked: Picked) {
        self.0
            .set_state(move |card| card.picked = picked);
    }
}

type Control = Rc<dyn Fn(Report) -> AnyWidget>;

/// A picker with its name and the value it reported last.
#[derive(StatefulWidget)]
struct PickerCard {
    title: &'static str,
    about: &'static str,
    options: Options,
    locale: PickerLocale,
    picked: Picked,
    control: Control,
}

impl PickerCard {
    /// Creates the card of the picker that `control` builds, which begins with
    /// `picked`.
    fn new(
        title: &'static str,
        about: &'static str,
        options: Options,
        picked: Picked,
        control: impl Fn(Report) -> AnyWidget + 'static,
    ) -> Self {
        Self {
            title,
            about,
            options,
            locale: PickerLocale::new(),
            picked,
            control: Rc::new(control),
        }
    }

    /// Sets the words the value is described in.
    fn locale(mut self, locale: PickerLocale) -> Self {
        self.locale = locale;
        self
    }
}

struct PickerCardState {
    card: PickerCard,
    picked: Picked,
}

impl State<PickerCard> for PickerCardState {
    fn create(card: PickerCard) -> Self {
        Self {
            picked: card.picked,
            card,
        }
    }

    /// Follows the options of the page, and keeps what was picked.
    fn adopt_config_from(&mut self, new: Self) {
        self.card = new.card;
    }

    fn build(this: StateView<Self>, ctx: &BuildContext) -> impl Widget {
        let app_theme = ThemeData::copied(ctx);
        let card = &this.card;
        let value = text(
            this.picked
                .describe(card.options, &card.locale),
            15,
            app_theme.primary_color,
            FontWeight::Bold,
        );
        let value = match this.picked {
            Picked::Color(color) => Row::new()
                .vertical_alignment(BoxAlignment::Center)
                .gaps(LayoutSpacing::new().right(8))
                .children([color_sample(color, &app_theme), value])
                .boxed(),
            _ => value,
        };

        Container::new()
            .width(Dimension::Percent(100.0))
            .padding(LayoutSpacing::all(CARD_PADDING as u32))
            .box_decoration(
                BoxDecoration::new()
                    .background_color(theme::raised_surface(&app_theme))
                    .border_radius(12),
            )
            .child(
                Column::new()
                    .horizontal_alignment(BoxAlignment::Start)
                    .gaps(LayoutSpacing::new().bottom(6))
                    .children([
                        text(card.title, 16, app_theme.on_surface_color, FontWeight::Bold),
                        text(
                            card.about,
                            13,
                            theme::muted_text(&app_theme),
                            FontWeight::Normal,
                        ),
                        value,
                        SizedBox::new()
                            .height(Dimension::Px(4.0))
                            .boxed(),
                        (card.control)(Report(this.updater())),
                    ]),
            )
    }
}

fn color_sample(color: Color, app_theme: &ThemeData) -> AnyWidget {
    Container::new()
        .width(Dimension::Px(18.0))
        .height(Dimension::Px(18.0))
        .box_decoration(
            BoxDecoration::new()
                .background_color(color)
                .border_radius(5)
                .border(BoxBorder::all(
                    BorderSlice::new()
                        .style(BorderStyle::Solid)
                        .stroke(Stroke::Px(1.0))
                        .color(theme::divider(app_theme)),
                )),
        )
        .child(SizedBox::new())
        .boxed()
}

const NO_RANGE: DateSelection = DateSelection::Range {
    start: None,
    end: None,
};

fn date(year: i32, month: u8, day: u8) -> Date {
    Date::try_new(year, month, day).expect("the example's dates are valid")
}

/// The pickers have no clock: an application says what day it is. This one says
/// the same every time, so that the page always looks alike.
fn today() -> Date {
    date(2024, 5, 15)
}

fn morning() -> TimeOfDay {
    TimeOfDay::try_new(9, 30, 0, 0).expect("the example's time is valid")
}

fn time_zone() -> TimeZonePolicy {
    TimeZonePolicy::fixed_offset(330).expect("the example's time zone is valid")
}

fn moment() -> DateTime {
    DateTime::try_new(today(), morning(), time_zone()).expect("the example's moment is valid")
}

fn sky() -> Hsva {
    Hsva::try_new(210, 80, 90, 100).expect("the example's color is valid")
}

fn swatches() -> impl Iterator<Item = Swatch> {
    [0, 30, 60, 130, 180, 210, 260, 310]
        .into_iter()
        .zip(0..)
        .map(|(hue, id)| {
            let color = Hsva::try_new(hue, 75, 90, 100).expect("the example's swatches are valid");
            Swatch::new(SwatchId::new(id), color, false)
        })
}

fn presets() -> [DatePreset; 3] {
    [
        DatePreset::last_days("Last 7 days", today(), 7),
        DatePreset::last_days("Last 14 days", today(), 14),
        DatePreset::last_days("Last 30 days", today(), 30),
    ]
}

fn trip() -> DateSelection {
    DateSelection::Range {
        start: Some(date(2024, 5, 9)),
        end: Some(date(2024, 5, 15)),
    }
}

fn range_calendar() -> Calendar {
    let mode = DateSelectionMode::Range(DateRangePolicy::inclusive());
    let mut calendar =
        Calendar::try_new(today(), DateBounds::unbounded(), mode).expect("any day is in no bounds");
    calendar
        .set_selection(trip())
        .expect("the example's range is in order");
    calendar
}

fn one_day(bounds: DateBounds) -> Calendar {
    let mut calendar = Calendar::try_new(today(), bounds, DateSelectionMode::Single)
        .expect("today is in the example's bounds");
    calendar
        .select(today())
        .expect("today is a working day");
    calendar
}

/// A calendar of the days from Monday to Friday in eight weeks.
fn working_days() -> Calendar {
    let (first, last) = (date(2024, 5, 6), date(2024, 6, 28));
    let bounds =
        DateBounds::new(Some(first), Some(last)).expect("the example's bounds are in order");
    let weekends = std::iter::successors(Some(first), |day| day.add_days(1))
        .take_while(|day| *day <= last)
        .filter(|day| matches!(day.weekday(), Weekday::Saturday | Weekday::Sunday));
    one_day(bounds).with_disabled_dates(weekends)
}

fn french() -> PickerLocale {
    PickerLocale::new()
        .months([
            "janvier",
            "février",
            "mars",
            "avril",
            "mai",
            "juin",
            "juillet",
            "août",
            "septembre",
            "octobre",
            "novembre",
            "décembre",
        ])
        .weekdays(["lu", "ma", "me", "je", "ve", "sa", "di"])
}

#[cfg(test)]
mod tests {
    use super::*;
    use aimer::modal::ModalHost;
    use aimer::quiver::HeadlessOptions;
    use aimer::quiver::winit::dpi::{PhysicalPosition, PhysicalSize};
    use aimer::quiver::winit::event::{
        DeviceId, ElementState, MouseButton, MouseScrollDelta, TouchPhase, WindowEvent,
    };
    use std::cell::Cell;

    const OPTIONS: Options = Options {
        use_24_hours: false,
        seconds: true,
        sunday_first: false,
    };

    #[test]
    fn a_value_is_described_as_the_options_say() {
        let plain = PickerLocale::new();
        let time = Picked::Time(TimeOfDay::try_new(17, 5, 9, 0).unwrap());
        assert_eq!(time.describe(OPTIONS, &plain), "05:05:09 PM");
        assert_eq!(
            time.describe(
                Options {
                    use_24_hours: true,
                    ..OPTIONS
                },
                &plain
            ),
            "17:05:09"
        );
        assert_eq!(
            time.describe(
                Options {
                    seconds: false,
                    ..OPTIONS
                },
                &plain
            ),
            "05:05 PM"
        );
        // Both twelves.
        assert_eq!(
            Picked::Time(TimeOfDay::midnight()).describe(OPTIONS, &plain),
            "12:00:00 AM"
        );
        let noon = Picked::Time(TimeOfDay::try_new(12, 0, 0, 0).unwrap());
        assert_eq!(noon.describe(OPTIONS, &plain), "12:00:00 PM");
    }

    #[test]
    fn a_selection_is_described_at_every_stage() {
        let plain = PickerLocale::new();
        let describe = |days| Picked::Days(days).describe(OPTIONS, &plain);
        assert_eq!(describe(NO_RANGE), "Nothing yet");
        assert_eq!(
            describe(DateSelection::Range {
                start: Some(today()),
                end: None
            }),
            "We 15 May 2024 – …"
        );
        assert_eq!(describe(trip()), "9 May 2024 – 15 May 2024");
        let day = Picked::Days(DateSelection::Single(Some(today())));
        assert_eq!(day.describe(OPTIONS, &french()), "me 15 mai 2024");
    }

    #[test]
    fn as_many_cards_are_in_a_row_as_fit() {
        let columns = |width| fitting(room_for_cards(width).1, CARD_WIDTH, CARD_GAP);
        assert_eq!(columns(0.0), 1);
        assert_eq!(columns(390.0), 1);
        // The sidebar, the padding, and two cards with a gap.
        let two = SIDEBAR_WIDTH + 64.0 + 2.0 * CARD_WIDTH + CARD_GAP;
        assert_eq!(columns(two - 1.0), 1);
        assert_eq!(columns(two), 2);
        assert_eq!(columns(1440.0), 3);
    }

    #[test]
    fn only_working_days_can_be_picked_from_the_rules() {
        let calendar = working_days();
        assert!(calendar.is_date_disabled(date(2024, 5, 18)));
        assert!(calendar.is_date_disabled(date(2024, 6, 23)));
        assert!(!calendar.is_date_disabled(date(2024, 5, 17)));
        assert!(
            working_days()
                .select(date(2024, 7, 1))
                .is_err()
        );
    }

    /// A picker that begins below the window takes a press once the page has been
    /// scrolled to it.
    #[test]
    fn a_picker_is_pressed_where_the_page_was_scrolled_to() {
        type Build = fn(Rc<Cell<bool>>) -> AnyWidget;
        // Each with how far across it something is that changes its value, or opens it.
        let pickers: [(&str, Build, f64); 7] = [
            (
                "DatePanel",
                |told| {
                    DatePanel::new()
                        .calendar(one_day(DateBounds::unbounded()))
                        .on_change(move |_| told.set(true))
                        .boxed()
                },
                30.0,
            ),
            (
                "CalendarView",
                |told| {
                    CalendarView::new()
                        .calendar(one_day(DateBounds::unbounded()))
                        .width(280.0)
                        .on_selection(move |_| told.set(true))
                        .boxed()
                },
                20.0,
            ),
            (
                "DateTimePanel",
                |told| {
                    DateTimePanel::new()
                        .policy(DateTimePickerPolicy::unbounded(time_zone()))
                        .value(moment())
                        .on_change(move |_| told.set(true))
                        .boxed()
                },
                30.0,
            ),
            (
                "TimeWheel",
                |told| {
                    TimeWheel::new()
                        .time(morning())
                        .on_change(move |_| told.set(true))
                        .boxed()
                },
                60.0,
            ),
            (
                "ColorPanel",
                |told| {
                    ColorPanel::new()
                        .color(sky())
                        .on_change(move |_| told.set(true))
                        .boxed()
                },
                60.0,
            ),
            // A press opens these, and the next one is outside, which keeps what is in them.
            (
                "DatePickerView",
                |told| {
                    DatePickerView::new()
                        .picker(DatePicker::new(Some(today())))
                        .on_selection(move |_| told.set(true))
                        .boxed()
                },
                30.0,
            ),
            (
                "ColorPickerView",
                |told| {
                    ColorPickerView::new()
                        .on_selection(move |_| told.set(true))
                        .boxed()
                },
                30.0,
            ),
        ];
        let mut missed = Vec::new();
        for (name, build, x) in pickers {
            let told = Rc::new(Cell::new(false));
            let page = Scrollable::new()
                .axis(ScrollAxis::Vertical)
                .vertical_scroll_bar(None)
                .child(
                    Column::new()
                        .horizontal_alignment(BoxAlignment::Start)
                        .children([
                            SizedBox::new()
                                .height(Dimension::Px(900.0))
                                .boxed(),
                            build(told.clone()),
                            SizedBox::new()
                                .height(Dimension::Px(900.0))
                                .boxed(),
                        ]),
                );
            let mut app = AimerApp::start_headless_with(
                theme::provide(ModalHost::new().child(page)),
                HeadlessOptions {
                    size: PhysicalSize::new(600, 600),
                    scale_factor: 1.0,
                },
            );
            app.pump_frames(8);
            let device_id = DeviceId::dummy();
            press_at(&mut app, device_id, 500.0, 300.0);
            let steps = std::iter::once((0.0, TouchPhase::Started))
                .chain(std::iter::repeat_n((-70.0, TouchPhase::Moved), 8))
                // Until it is over, the page takes the presses.
                .chain(std::iter::once((0.0, TouchPhase::Cancelled)));
            for (delta, phase) in steps {
                app.send_window_event(WindowEvent::MouseWheel {
                    device_id,
                    delta: MouseScrollDelta::PixelDelta(PhysicalPosition::new(0.0, delta)),
                    phase,
                });
                app.render_frame();
            }
            app.pump_frames(60);
            // How far the page runs on is up to it. Where the picker was laid out is
            // below the window, so that no press there is taken for one on it.
            for y in (0..600).step_by(20) {
                press_at(&mut app, device_id, x, f64::from(y));
            }
            if !told.get() {
                missed.push(name);
            }
        }
        assert!(
            missed.is_empty(),
            "these did not take the press: {missed:?}"
        );
    }

    /// A page that scrolls stays where it is while a scroll turns a wheel, also when each row is told to a card, which is built
    /// again with it.
    #[test]
    fn a_scroll_that_turns_a_wheel_does_not_move_the_page() {
        let mut moved = Vec::new();
        for phases in [false, true] {
            let places = Rc::new(std::cell::RefCell::new(None));
            let kept = places.clone();
            let page = Scrollable::new()
                .axis(ScrollAxis::Vertical)
                .vertical_scroll_bar(None)
                .child(
                    Column::new()
                        .horizontal_alignment(BoxAlignment::Start)
                        .children([
                            PickerCard::new(
                                "Wheel",
                                "In a card.",
                                Options {
                                    use_24_hours: false,
                                    seconds: false,
                                    sunday_first: false,
                                },
                                Picked::Time(morning()),
                                move |report| {
                                    let kept = kept.clone();
                                    TimeWheel::new()
                                        .time(morning())
                                        .on_change(move |time| {
                                            *kept.borrow_mut() = Some(time);
                                            report.set(Picked::Time(time));
                                        })
                                        .boxed()
                                },
                            )
                            .boxed(),
                            SizedBox::new()
                                .height(Dimension::Px(2000.0))
                                .boxed(),
                        ]),
                );
            let mut app = AimerApp::start_headless_with(
                theme::provide(ModalHost::new().child(page)),
                HeadlessOptions {
                    size: PhysicalSize::new(600, 600),
                    scale_factor: 1.0,
                },
            );
            app.pump_frames(8);
            let device_id = DeviceId::dummy();
            // The minutes are in the middle of three drums; the band is about 200 down.
            let wheel_at = |rects: Vec<(&'static str, Option<[f32; 4]>)>| {
                rects
                    .into_iter()
                    .find(|(name, _)| *name == "RawTimeWheel")
                    .and_then(|(_, rect)| rect)
                    .expect("there is a wheel")
            };
            let before = wheel_at(app.interaction_rects());
            let (x, y) = (f64::from(before[0]) + 120.0, f64::from(before[1]) + 100.0);
            press_at(&mut app, device_id, x, y);
            app.pump_frames(30);
            for step in 0..20 {
                let phase = match step {
                    0 if phases => TouchPhase::Started,
                    19 if phases => TouchPhase::Ended,
                    _ => TouchPhase::Moved,
                };
                app.send_window_event(WindowEvent::MouseWheel {
                    device_id,
                    delta: MouseScrollDelta::PixelDelta(PhysicalPosition::new(0.0, -10.0)),
                    phase,
                });
                if step % 2 == 0 {
                    app.render_frame();
                }
            }
            app.pump_frames(60);
            let after = wheel_at(app.interaction_rects());
            if before != after
                || places
                    .borrow()
                    .is_none()
            {
                moved.push((phases, before, after, *places.borrow()));
            }
        }
        assert!(moved.is_empty(), "{moved:#?}");
    }

    fn press_at<W: Widget + 'static>(
        app: &mut aimer::quiver::HeadlessAimerApp<W>,
        device_id: DeviceId,
        x: f64,
        y: f64,
    ) {
        app.send_window_event(WindowEvent::CursorMoved {
            device_id,
            position: PhysicalPosition::new(x, y),
        });
        app.render_frame();
        for state in [ElementState::Pressed, ElementState::Released] {
            app.send_window_event(WindowEvent::MouseInput {
                device_id,
                state,
                button: MouseButton::Left,
            });
            app.render_frame();
        }
    }
}
