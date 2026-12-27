//! The fields that open a panel: [`DatePickerView`], [`DateTimePickerView`] and [`TimePickerView`].

use std::rc::Rc;

use aimer_widget::base::BuildContext;
use aimer_widget::{AnyElement, CreatedAt, State, StateView, StatefulElement, Widget};

use super::field::{FieldRuntime, PanelHooks, PickerField};
use super::widget_helpers::default_datetime_picker;
use super::{DatePanel, DateTimePanel, TimePanel, TimeWheel, theme};
use crate::locale::{format_datetime, format_selection, format_time};
use crate::{
    Date, DatePicker, DatePickerSemantics, DatePreset, DateSelection, DateTime, DateTimePicker,
    DateTimePickerSemantics, PickerLocale, TimeOfDay, TimePicker, TimePickerSemantics,
};

/// A callback invoked after a date picker confirms a selection.
pub type DateSelectionCallback = Rc<dyn Fn(DateSelection)>;

/// A callback invoked after a date-time picker confirms a value.
pub type DateTimeSelectionCallback = Rc<dyn Fn(Option<DateTime>)>;

/// A callback invoked after a standalone time picker confirms a value.
pub type TimeSelectionCallback = Rc<dyn Fn(TimeOfDay)>;

/// What the fields have in common: the settings of all of them, and the state that keeps the picker.
macro_rules! field_view {
    ($view:ident, $state:ident, $picker:ty, $name:literal) => {
        impl Default for $view {
            #[track_caller]
            fn default() -> Self {
                Self::new()
            }
        }

        impl $view {
            /// Replaces the picker model, which has the value to begin with and what can be picked.
            #[inline]
            pub fn picker(mut self, picker: $picker) -> Self {
                self.picker = picker;
                self
            }

            /// Sets the logical width of the field.
            #[inline]
            pub fn width(mut self, width: f32) -> Self {
                if width.is_finite() && width >= 0.0 {
                    self.width = width;
                }
                self
            }

            /// Sets the names the panel shows, and the day its weeks begin with: an [`aimer_i18n::Locale`], or names of your own.
            #[inline]
            pub fn locale(mut self, locale: impl Into<PickerLocale>) -> Self {
                self.locale = locale.into();
                self
            }
        }

        #[doc = concat!("Retained state for [`", $name, "`].")]
        pub struct $state {
            model: $view,
            runtime: Rc<FieldRuntime<$picker>>,
        }

        impl $state {
            /// Returns whether the panel is open.
            #[inline]
            pub fn is_open(&self) -> bool {
                self.runtime.picker.borrow().is_open()
            }
        }

        impl State<$view> for $state {
            fn create(widget: $view) -> Self {
                let runtime = FieldRuntime::new(widget.picker.clone());
                Self {
                    model: widget,
                    runtime,
                }
            }

            fn adopt_config_from(&mut self, new: Self) {
                if self.model.picker != new.model.picker {
                    *self.runtime.picker.borrow_mut() = new.model.picker.clone();
                }
                self.model = new.model;
            }

            fn build(this: StateView<Self>, ctx: &BuildContext) -> impl Widget {
                let updater = this.updater();
                *this.runtime.rebuild.borrow_mut() = Some(Rc::new(move || updater.set_state(|_| {})));
                this.model.field(&this.runtime, ctx)
            }
        }

        impl Widget for $view {
            fn to_element(self, ctx: &BuildContext) -> AnyElement {
                let created_at = self.created_at;
                StatefulElement::new_with_name::<Self, $state>(self, ctx, $name, None)
                    .0
                    .boxed()
                    .created_at(created_at)
            }

            fn name(&self) -> &'static str {
                $name
            }
        }
    };
}

/// A field that shows a date, or a range of them, and opens a [`DatePanel`] under it.
///
/// The selection is confirmed by Return, or by a press outside of the panel; Escape keeps the one there was, and so does a range
/// that is left with only one end. The panel is presented through the application modal host.
#[derive(Clone)]
pub struct DatePickerView {
    picker: DatePicker,
    width: f32,
    locale: PickerLocale,
    placeholder: Rc<str>,
    today: Option<Date>,
    presets: Rc<[DatePreset]>,
    on_selection: Option<DateSelectionCallback>,
    /// Where this widget was created, for an inspector.
    created_at: CreatedAt,
}

impl DatePickerView {
    /// Creates an unbounded picker field with no initial date.
    #[track_caller]
    pub fn new() -> Self {
        Self {
            created_at: CreatedAt::here(),
            picker: DatePicker::new(None),
            width: 280.0,
            locale: PickerLocale::new(),
            placeholder: Rc::from("Select a date"),
            today: None,
            presets: Rc::from([]),
            on_selection: None,
        }
    }

    /// Sets what the field shows while nothing is selected.
    #[inline]
    pub fn placeholder(mut self, placeholder: impl Into<Rc<str>>) -> Self {
        self.placeholder = placeholder.into();
        self
    }

    /// Sets the day to mark in the calendar as the one it is.
    #[inline]
    pub fn today(mut self, today: Date) -> Self {
        self.today = Some(today);
        self
    }

    /// Sets the selections that are offered under the calendar.
    #[inline]
    pub fn presets(mut self, presets: impl IntoIterator<Item = DatePreset>) -> Self {
        self.presets = presets.into_iter().collect();
        self
    }

    /// Registers a callback invoked only after the picker confirms a draft.
    #[inline]
    pub fn on_selection(mut self, callback: impl Fn(DateSelection) + 'static) -> Self {
        self.on_selection = Some(Rc::new(callback));
        self
    }

    fn field(&self, runtime: &Rc<FieldRuntime<DatePicker>>, ctx: &BuildContext) -> PickerField<DatePicker> {
        let tokens = theme::tokens(ctx);
        let text = format_selection(runtime.picker.borrow().draft());
        let (model, edited) = (self.clone(), Rc::clone(runtime));
        PickerField {
            runtime: Rc::clone(runtime),
            text: if text.is_empty() {
                self.placeholder.to_string()
            } else {
                text
            },
            width: self.width,
            tokens,
            on_confirm: self.on_selection.clone(),
            panel: Box::new(move |picker, PanelHooks { submit, close }| {
                let edited = Rc::clone(&edited);
                let mut panel = DatePanel::new()
                    .calendar(picker.calendar().clone())
                    .locale(model.locale.clone())
                    .presets(model.presets.iter().cloned())
                    .width(model.width)
                    .tokens(tokens)
                    .autofocus(true)
                    // What the panel selected, its copy of the calendar allowed.
                    .on_change(move |selection| {
                        edited.edit(|picker| {
                            let _ = picker.set_draft(selection);
                        })
                    })
                    .on_submit(move || submit())
                    .on_close(move || close());
                if let Some(today) = model.today {
                    panel = panel.today(today);
                }
                panel.boxed()
            }),
        }
    }
}

field_view!(DatePickerView, DatePickerViewState, DatePicker, "DatePickerView");

impl DatePickerViewState {
    /// Returns the last confirmed selection.
    #[inline]
    pub fn selection(&self) -> DateSelection {
        self.runtime.picker.borrow().selection()
    }

    /// Returns semantic state for the retained date-picker model.
    #[inline]
    pub fn semantics(&self) -> DatePickerSemantics {
        self.runtime.picker.borrow().semantics()
    }
}

/// A field that shows a date and a time, and opens a [`DateTimePanel`] under it.
///
/// They are confirmed by Return, or by a press outside of the panel; Escape keeps those there were. The panel is presented through
/// the application modal host.
#[derive(Clone)]
pub struct DateTimePickerView {
    picker: DateTimePicker,
    width: f32,
    locale: PickerLocale,
    today: Option<Date>,
    use_24_hours: bool,
    seconds: bool,
    on_selection: Option<DateTimeSelectionCallback>,
    /// Where this widget was created, for an inspector.
    created_at: CreatedAt,
}

impl DateTimePickerView {
    /// Creates an unbounded UTC date-time picker field, in the 12-hour clock.
    #[track_caller]
    pub fn new() -> Self {
        Self {
            created_at: CreatedAt::here(),
            picker: default_datetime_picker(),
            width: 280.0,
            locale: PickerLocale::new(),
            today: None,
            use_24_hours: false,
            seconds: true,
            on_selection: None,
        }
    }

    /// Sets the day to mark in the calendar as the one it is.
    #[inline]
    pub fn today(mut self, today: Date) -> Self {
        self.today = Some(today);
        self
    }

    /// Sets whether the hours go to 23, instead of twice to 12.
    #[inline]
    pub fn use_24_hours(mut self, use_24_hours: bool) -> Self {
        self.use_24_hours = use_24_hours;
        self
    }

    /// Sets whether the seconds are shown, which they are unless it is said. A time that is picked without them has none.
    #[inline]
    pub fn seconds(mut self, seconds: bool) -> Self {
        self.seconds = seconds;
        self
    }

    /// Registers a callback invoked after a date-time draft is confirmed.
    #[inline]
    pub fn on_selection(mut self, callback: impl Fn(Option<DateTime>) + 'static) -> Self {
        self.on_selection = Some(Rc::new(callback));
        self
    }

    fn field(&self, runtime: &Rc<FieldRuntime<DateTimePicker>>, ctx: &BuildContext) -> PickerField<DateTimePicker> {
        let tokens = theme::tokens(ctx);
        let draft = runtime.picker.borrow().draft();
        let (model, edited) = (self.clone(), Rc::clone(runtime));
        PickerField {
            runtime: Rc::clone(runtime),
            text: draft
                .map(|value| format_datetime(value, self.use_24_hours, self.seconds, &self.locale))
                .unwrap_or_default(),
            width: self.width,
            tokens,
            on_confirm: self.on_selection.clone(),
            panel: Box::new(move |picker, PanelHooks { submit, close }| {
                let edited = Rc::clone(&edited);
                let mut panel = DateTimePanel::new()
                    .policy(picker.policy())
                    .disabled_dates(picker.disabled_dates().iter().copied())
                    .use_24_hours(model.use_24_hours)
                    .seconds(model.seconds)
                    .locale(model.locale.clone())
                    .width(model.width)
                    .tokens(tokens)
                    .autofocus(true)
                    // What the panel selected, its policy allowed, which is that of the picker.
                    .on_change(move |value| {
                        edited.edit(|picker| {
                            let _ = picker.set_draft(value);
                        })
                    })
                    .on_submit(move || submit())
                    .on_close(move || close());
                if let Some(value) = picker.draft() {
                    panel = panel.value(value);
                }
                if let Some(today) = model.today {
                    panel = panel.today(today);
                }
                panel.boxed()
            }),
        }
    }
}

field_view!(
    DateTimePickerView,
    DateTimePickerViewState,
    DateTimePicker,
    "DateTimePickerView"
);

impl DateTimePickerViewState {
    /// Returns the last confirmed date-time.
    #[inline]
    pub fn value(&self) -> Option<DateTime> {
        self.runtime.picker.borrow().value()
    }

    /// Returns semantic state for the retained date-time picker model.
    #[inline]
    pub fn semantics(&self) -> DateTimePickerSemantics {
        self.runtime.picker.borrow().semantics()
    }
}

/// A field that shows a time, and opens a [`TimePanel`] under it.
///
/// The time is confirmed by Return, or by a press outside of the panel; Escape keeps the one there was. The panel is presented
/// through the application modal host.
#[derive(Clone)]
pub struct TimePickerView {
    picker: TimePicker,
    width: f32,
    locale: PickerLocale,
    use_24_hours: bool,
    seconds: bool,
    wheel: bool,
    on_selection: Option<TimeSelectionCallback>,
    /// Where this widget was created, for an inspector.
    created_at: CreatedAt,
}

impl TimePickerView {
    /// Creates a closed picker at midnight, in the 12-hour clock.
    #[track_caller]
    pub fn new() -> Self {
        Self {
            created_at: CreatedAt::here(),
            picker: TimePicker::new(None),
            width: TimePanel::DEFAULT_WIDTH,
            locale: PickerLocale::new(),
            use_24_hours: false,
            seconds: true,
            wheel: false,
            on_selection: None,
        }
    }

    /// Sets whether the hours go to 23, instead of twice to 12.
    #[inline]
    pub fn use_24_hours(mut self, use_24_hours: bool) -> Self {
        self.use_24_hours = use_24_hours;
        self
    }

    /// Sets whether the seconds are shown, which they are unless it is said. A time that is picked without them has none.
    #[inline]
    pub fn seconds(mut self, seconds: bool) -> Self {
        self.seconds = seconds;
        self
    }

    /// Sets whether the field opens a [`TimeWheel`], which is turned, instead of a [`TimePanel`], which is typed in.
    #[inline]
    pub fn wheel(mut self, wheel: bool) -> Self {
        self.wheel = wheel;
        self
    }

    /// Registers a callback invoked after a time draft is confirmed.
    #[inline]
    pub fn on_selection(mut self, callback: impl Fn(TimeOfDay) + 'static) -> Self {
        self.on_selection = Some(Rc::new(callback));
        self
    }

    fn field(&self, runtime: &Rc<FieldRuntime<TimePicker>>, ctx: &BuildContext) -> PickerField<TimePicker> {
        let tokens = theme::tokens(ctx);
        let text = format_time(
            runtime.picker.borrow().draft(),
            self.use_24_hours,
            self.seconds,
            &self.locale,
        );
        let (model, edited) = (self.clone(), Rc::clone(runtime));
        PickerField {
            runtime: Rc::clone(runtime),
            text,
            width: self.width,
            tokens,
            on_confirm: self.on_selection.clone(),
            panel: Box::new(move |picker, PanelHooks { submit, close }| {
                let edited = Rc::clone(&edited);
                let change = move |time| {
                    edited.edit(|picker| {
                        let _ = picker.set_time(time);
                    })
                };
                // Both are told the same.
                macro_rules! set_up {
                    ($panel:expr) => {
                        $panel
                            .time(picker.draft())
                            .use_24_hours(model.use_24_hours)
                            .seconds(model.seconds)
                            .locale(model.locale.clone())
                            .tokens(tokens)
                            .autofocus(true)
                            .on_change(change)
                            .on_submit(move || submit())
                            .on_close(move || close())
                            .boxed()
                    };
                }
                if model.wheel {
                    set_up!(TimeWheel::new())
                } else {
                    set_up!(TimePanel::new())
                }
            }),
        }
    }
}

field_view!(TimePickerView, TimePickerViewState, TimePicker, "TimePickerView");

impl TimePickerViewState {
    /// Returns the last confirmed time.
    #[inline]
    pub fn value(&self) -> TimeOfDay {
        self.runtime.picker.borrow().value()
    }

    /// Returns semantic state for the retained time picker model.
    #[inline]
    pub fn semantics(&self) -> TimePickerSemantics {
        self.runtime.picker.borrow().semantics()
    }
}
