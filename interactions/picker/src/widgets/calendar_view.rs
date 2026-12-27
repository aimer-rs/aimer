//! [`CalendarView`]: a calendar on its own, as large as it is said to be.

use std::rc::Rc;

use aimer_widget::base::BuildContext;
use aimer_widget::{AnyElement, CreatedAt, State, StateView, StatefulElement, Widget};

use super::moment_panel::{MomentPanel, MomentPanelState};
use super::widget_helpers::default_date;
use crate::{Calendar, CalendarSemantics, Date, DateSelection, PickerLocale};

/// A callback invoked after a calendar selection changes.
pub type CalendarSelectionCallback = Rc<dyn Fn(DateSelection)>;

/// A retained, keyboard-accessible calendar grid.
///
/// `CalendarView` is the visual adapter for [`Calendar`]. It fills the size it is given and has no border, for a page that is
/// about its dates; a [`DatePanel`](crate::DatePanel) is the calendar to pick a date with. The arrows go through the days without
/// selecting them, and Return selects. The retained widget state owns focus and selection; selection callbacks are notifications
/// for an application that wants to observe them.
#[derive(Clone)]
pub struct CalendarView {
    calendar: Calendar,
    width: f32,
    height: f32,
    locale: PickerLocale,
    today: Option<Date>,
    on_selection: Option<CalendarSelectionCallback>,
    /// Where this widget was created, for an inspector.
    created_at: CreatedAt,
}

impl Default for CalendarView {
    #[track_caller]
    fn default() -> Self {
        Self::new()
    }
}

impl CalendarView {
    /// Creates an unbounded calendar focused on the Gregorian epoch.
    #[track_caller]
    pub fn new() -> Self {
        Self {
            created_at: CreatedAt::here(),
            calendar: Calendar::new(default_date()),
            width: 320.0,
            height: 300.0,
            locale: PickerLocale::new(),
            today: None,
            on_selection: None,
        }
    }

    /// Replaces the calendar model used by this view.
    #[inline]
    pub fn calendar(mut self, calendar: Calendar) -> Self {
        self.calendar = calendar;
        self
    }

    /// Sets the logical width of the calendar.
    #[inline]
    pub fn width(mut self, width: f32) -> Self {
        if width.is_finite() && width >= 0.0 {
            self.width = width;
        }
        self
    }

    /// Sets the logical height of the calendar.
    #[inline]
    pub fn height(mut self, height: f32) -> Self {
        if height.is_finite() && height >= 0.0 {
            self.height = height;
        }
        self
    }

    /// Sets the names the calendar shows, and the day its weeks begin with: an [`aimer_i18n::Locale`], or names of your own.
    #[inline]
    pub fn locale(mut self, locale: impl Into<PickerLocale>) -> Self {
        self.locale = locale.into();
        self
    }

    /// Sets the day to mark as the one it is.
    #[inline]
    pub fn today(mut self, today: Date) -> Self {
        self.today = Some(today);
        self
    }

    /// Registers a callback for a newly selected date or range.
    #[inline]
    pub fn on_selection(mut self, callback: impl Fn(DateSelection) + 'static) -> Self {
        self.on_selection = Some(Rc::new(callback));
        self
    }

    fn into_panel(self) -> MomentPanel {
        let mut panel = MomentPanel::new("CalendarView", self.width);
        panel.height = Some(self.height);
        panel.calendar = Some(self.calendar);
        panel.live = false;
        panel.locale = self.locale;
        panel.today = self.today;
        panel.on_change = self
            .on_selection
            .map(|callback| Rc::new(move |selection, _| callback(selection)) as _);
        panel
    }
}

/// Retained state for [`CalendarView`].
pub struct CalendarViewState(MomentPanelState);

impl CalendarViewState {
    /// Returns the currently focused date.
    #[inline]
    pub fn focused_date(&self) -> Date {
        self.0.runtime.calendar.borrow().focused_date()
    }

    /// Returns the current date or range selection.
    #[inline]
    pub fn selection(&self) -> DateSelection {
        self.0.runtime.calendar.borrow().selection()
    }

    /// Returns whether the view currently owns keyboard focus.
    #[inline]
    pub fn is_focused(&self) -> bool {
        self.0.runtime.focused.get()
    }

    /// Returns semantic state for the retained calendar model.
    #[inline]
    pub fn semantics(&self) -> CalendarSemantics {
        self.0.runtime.calendar.borrow().semantics()
    }
}

impl State<CalendarView> for CalendarViewState {
    fn create(widget: CalendarView) -> Self {
        Self(MomentPanelState::new(widget.into_panel()))
    }

    fn adopt_config_from(&mut self, new: Self) {
        self.0.adopt(new.0);
    }

    fn build(this: StateView<Self>, ctx: &BuildContext) -> impl Widget {
        let updater = this.updater();
        this.0.raw(ctx, move || updater.set_state(|_| {}))
    }
}

impl Widget for CalendarView {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        let created_at = self.created_at;
        StatefulElement::new_with_name::<Self, CalendarViewState>(self, ctx, "CalendarView", None)
            .0
            .boxed()
            .created_at(created_at)
    }

    fn name(&self) -> &'static str {
        "CalendarView"
    }
}
