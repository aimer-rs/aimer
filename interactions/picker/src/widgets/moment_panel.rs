//! What [`DatePanel`](super::DatePanel), [`TimePanel`](super::TimePanel), [`DateTimePanel`](super::DateTimePanel) and
//! [`CalendarView`](super::CalendarView) have in common: a calendar, a time, or both, edited in place.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use aimer_attribute::position::Vec2d;
use aimer_attribute::size::{ResolvedSize, Size};
use aimer_canvas::Canvas;
use aimer_cupid::draw_cmd::Rect;
use aimer_events::element::{ElementEvent, KeyAction, Modifiers, NamedKey, ScrollDeltaKind};
use aimer_events::pointer::{PointerButton, PointerInfo, PointerSource, note_scroll_used};
use aimer_input::TextEditingController;
use aimer_input::input::TextField;
use aimer_style::{BoxDecoration, LayoutSpacing, TextStyle, ThemeTokens};
use aimer_widget::base::BuildContext;
use aimer_widget::{
    AnyElement, CreatedAt, Drawable, Element, EventElement, EventResult, FocusNode, InteractionBounds, LayoutElement,
    PointerKey, Rebuildable, State, StateView, StatefulElement, VisitorElement, Widget,
};

use super::moment_layout::{MomentLayout, Page, Spot};
use super::moment_paint::{paint_panel, well};
use super::widget_helpers::{calendar_navigation, default_date};
use super::{draw_child, layout_child, theme};
use crate::locale::{format_selection, parse_selection};
use crate::segments::{TimeSegment, Typing, in_period};
use crate::{
    Calendar, Date, DatePreset, DateSelection, DateSelectionMode, DateTime, DateTimePickerPolicy, Month, PickerLocale,
    RangeOrderPolicy, TimeOfDay,
};

/// How far a finger goes on a segment, or a trackpad over it, for one step.
const STEP: f32 = 16.0;
/// How far a notch of a mouse wheel is, which is a step.
const NOTCH: f32 = 20.0;

/// The panel as each of the widgets sets it up.
#[derive(Clone)]
pub(super) struct MomentPanel {
    pub(super) name: &'static str,
    pub(super) calendar: Option<Calendar>,
    pub(super) time: Option<TimeOfDay>,
    /// What keeps the date and the time together within bounds, where there are both.
    pub(super) policy: Option<DateTimePickerPolicy>,
    /// Whether the arrows select the date they go to, where one is selected, and Return ends the editing. Otherwise the arrows
    /// only go there, and Return selects.
    pub(super) live: bool,
    pub(super) has_text: bool,
    pub(super) use_24_hours: bool,
    pub(super) seconds: bool,
    pub(super) locale: PickerLocale,
    pub(super) today: Option<Date>,
    pub(super) presets: Rc<[DatePreset]>,
    pub(super) width: f32,
    /// See [`MomentLayout::height`].
    pub(super) height: Option<f32>,
    pub(super) autofocus: bool,
    pub(super) text_style: TextStyle,
    pub(super) tokens: Option<ThemeTokens>,
    pub(super) on_change: Option<Rc<dyn Fn(DateSelection, TimeOfDay)>>,
    pub(super) on_submit: Option<Rc<dyn Fn()>>,
    /// Called when what the panel is hosted in may have been taken away.
    pub(super) on_close: Option<Rc<dyn Fn()>>,
    /// Where the widget was created, for an inspector.
    pub(super) created_at: CreatedAt,
}

impl MomentPanel {
    #[track_caller]
    pub(super) fn new(name: &'static str, width: f32) -> Self {
        Self {
            name,
            calendar: None,
            time: None,
            policy: None,
            live: true,
            has_text: false,
            use_24_hours: false,
            seconds: true,
            locale: PickerLocale::new(),
            today: None,
            presets: Rc::from([]),
            width,
            height: None,
            autofocus: false,
            text_style: TextStyle::default(),
            tokens: None,
            on_change: None,
            on_submit: None,
            on_close: None,
            created_at: CreatedAt::here(),
        }
    }

    fn layout(&self, width: f32, height: Option<f32>) -> MomentLayout {
        MomentLayout {
            width,
            height,
            has_text: self.has_text,
            has_calendar: self.calendar.is_some(),
            has_time: self.time.is_some(),
            seconds: self.seconds,
            period: !self.use_24_hours,
            presets: self.presets.len(),
        }
    }
}

impl Widget for MomentPanel {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        let (name, created_at) = (self.name, self.created_at);
        StatefulElement::new_with_name::<Self, MomentPanelState>(self, ctx, name, None)
            .0
            .boxed()
            .created_at(created_at)
    }

    fn name(&self) -> &'static str {
        self.name
    }
}

/// A part of the panel that has the keys.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Part {
    Title,
    /// The days, or the months or years there are instead of them.
    Grid,
    Segment(TimeSegment),
}

/// A segment that is dragged up or down.
#[derive(Clone, Copy)]
struct Drag {
    pointer: PointerKey,
    segment: TimeSegment,
    from: f32,
    time: TimeOfDay,
    steps: i32,
}

/// What the panel holds from one build to the next.
pub(super) struct MomentRuntime {
    /// The one of a panel without a calendar is not shown.
    pub(super) calendar: RefCell<Calendar>,
    pub(super) time: Cell<TimeOfDay>,
    pub(super) page: Cell<Page>,
    /// The part the keys go to.
    pub(super) part: Cell<Part>,
    pub(super) hovered: Cell<Option<Spot>>,
    /// Whether the panel itself has the focus, and not its text.
    pub(super) focused: Cell<bool>,
    /// Whether the panel was last used by a key, and not by the pointer.
    keyboard: Cell<bool>,
    pub(super) typing: Cell<Option<Typing>>,
    drag: Cell<Option<Drag>>,
    /// What a trackpad or a wheel went over a segment without a whole step, as a part of one.
    scrolled: Cell<f32>,
    text: TextEditingController,
    pub(super) focus_node: FocusNode,
    text_focus: FocusNode,
    /// Builds the panel again.
    rebuild: RefCell<Option<Box<dyn Fn()>>>,
}

impl MomentRuntime {
    fn new(panel: &MomentPanel) -> Self {
        let runtime = Self {
            calendar: RefCell::new(panel.calendar.clone().unwrap_or_else(|| Calendar::new(default_date()))),
            time: Cell::new(panel.time.unwrap_or_else(TimeOfDay::midnight)),
            page: Cell::new(Page::Days),
            part: Cell::new(Part::Grid),
            hovered: Cell::new(None),
            focused: Cell::new(false),
            keyboard: Cell::new(false),
            typing: Cell::new(None),
            drag: Cell::new(None),
            scrolled: Cell::new(0.0),
            text: TextEditingController::new(),
            focus_node: FocusNode::new(),
            text_focus: FocusNode::new(),
            rebuild: RefCell::new(None),
        };
        runtime.write_text();
        runtime
    }

    /// The part to draw the focus ring in: the one that has the keys, while it is the keyboard that is used.
    pub(super) fn ringed(&self) -> Option<Part> {
        (self.focused.get() && self.keyboard.get()).then(|| self.part.get())
    }

    fn write_text(&self) {
        self.text.set_text(format_selection(self.calendar.borrow().selection()));
    }

    fn request_rebuild(&self) {
        if let Some(rebuild) = self.rebuild.borrow().as_ref() {
            rebuild();
        }
    }
}

/// Retained state for [`MomentPanel`].
pub(super) struct MomentPanelState {
    model: MomentPanel,
    pub(super) runtime: Rc<MomentRuntime>,
}

impl MomentPanelState {
    pub(super) fn new(model: MomentPanel) -> Self {
        let runtime = Rc::new(MomentRuntime::new(&model));
        Self { model, runtime }
    }

    /// Takes over what `new` was set up with, where that is not what this one was.
    pub(super) fn adopt(&mut self, new: Self) {
        let runtime = &self.runtime;
        if let Some(calendar) = &new.model.calendar
            && self.model.calendar.as_ref() != Some(calendar)
        {
            // An application that keeps what it is told gives it back. That is no reason to leave the month that is shown, or to
            // write over what is being typed.
            let is_known = {
                let held = runtime.calendar.borrow();
                held.has_rules_of(calendar) && held.selection() == calendar.selection()
            };
            if !is_known {
                *runtime.calendar.borrow_mut() = calendar.clone();
                runtime.page.set(Page::Days);
                runtime.write_text();
            }
        }
        if let Some(time) = new.model.time
            && self.model.time != Some(time)
            && runtime.time.replace(time) != time
        {
            runtime.typing.set(None);
        }
        self.model = new.model;
    }

    /// The panel to build, which calls `rebuild` to be built again.
    pub(super) fn raw(&self, ctx: &BuildContext, rebuild: impl Fn() + 'static) -> RawMomentPanel {
        *self.runtime.rebuild.borrow_mut() = Some(Box::new(rebuild));
        RawMomentPanel {
            runtime: Rc::clone(&self.runtime),
            tokens: self.model.tokens.unwrap_or_else(|| theme::tokens(ctx)),
            model: self.model.clone(),
        }
    }
}

impl State<MomentPanel> for MomentPanelState {
    fn create(widget: MomentPanel) -> Self {
        Self::new(widget)
    }

    fn adopt_config_from(&mut self, new: Self) {
        self.adopt(new);
    }

    fn build(this: StateView<Self>, ctx: &BuildContext) -> impl Widget {
        let updater = this.updater();
        this.raw(ctx, move || updater.set_state(|_| {}))
    }
}

/// The panel as it is built, before its text field is.
pub(super) struct RawMomentPanel {
    runtime: Rc<MomentRuntime>,
    model: MomentPanel,
    tokens: ThemeTokens,
}

impl RawMomentPanel {
    fn into_core(self) -> Rc<MomentCore> {
        let layout = Cell::new(self.model.layout(self.model.width, self.model.height));
        let core = MomentCore {
            layout,
            device_scale: Cell::new(1.0),
            runtime: self.runtime,
            model: self.model,
            tokens: self.tokens,
        };
        // The part that had the keys may be gone.
        let part = core.runtime.part.get();
        let part = if core.parts().any(|other| other == part) {
            part
        } else {
            core.parts().next().expect("a panel has a calendar or a time")
        };
        core.set_part(part);
        Rc::new(core)
    }
}

impl Widget for RawMomentPanel {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        let core = self.into_core();
        let field = core.model.has_text.then(|| MomentCore::field(&core).to_element(ctx));
        Element::boxed(MomentPanelElement {
            core,
            field,
            bounds: InteractionBounds::new(),
        })
    }

    fn name(&self) -> &'static str {
        "RawMomentPanel"
    }
}

/// What the element and the callbacks of its text field share.
pub(super) struct MomentCore {
    /// As it was last laid out.
    pub(super) layout: Cell<MomentLayout>,
    /// How many pixels of the screen there are to a logical one, which is what a wheel counts.
    device_scale: Cell<f32>,
    pub(super) runtime: Rc<MomentRuntime>,
    pub(super) model: MomentPanel,
    pub(super) tokens: ThemeTokens,
}

impl MomentCore {
    pub(super) fn text_style(&self) -> TextStyle {
        self.model.text_style.color(self.tokens.colors.on_surface)
    }

    fn field(this: &Rc<Self>) -> impl Widget + use<> {
        let (typed, keyed) = (Rc::clone(this), Rc::clone(this));
        let is_range = this.runtime.calendar.borrow().selection_mode() != DateSelectionMode::Single;
        TextField::new()
            .controller(this.runtime.text.clone())
            .focus_node(this.runtime.text_focus.clone())
            .text_style(this.text_style())
            .hint(if is_range {
                "YYYY-MM-DD – YYYY-MM-DD"
            } else {
                "YYYY-MM-DD"
            })
            .hint_style(this.text_style().color(this.tokens.colors.on_surface.with_alpha(0.4)))
            .decoration(
                BoxDecoration::new()
                    .background_color(well(&this.tokens.colors))
                    .border_radius(this.tokens.shape.small),
            )
            .padding(LayoutSpacing::new().left(8).right(8).top(6))
            .on_changed(move |text: String| typed.text_typed(&text))
            .on_key(move |key, _: &Modifiers| match key {
                NamedKey::Enter => {
                    keyed.submit();
                    true
                }
                _ => false,
            })
    }

    /// Takes over what was typed in the text, once it is a date that can be selected, and leaves the text as it is typed.
    fn text_typed(&self, text: &str) {
        let runtime = &self.runtime;
        let changed = {
            let mut calendar = runtime.calendar.borrow_mut();
            let before = calendar.selection();
            parse_selection(text, calendar.selection_mode(), &self.model.locale)
                .and_then(|selection| calendar.set_selection(selection).ok())
                .is_some_and(|after| after != before)
        };
        if changed {
            runtime.page.set(Page::Days);
            self.tell_dates();
            runtime.request_rebuild();
        }
    }

    /// Says a change of the date, whose time may have to be another one there.
    fn tell_dates(&self) {
        self.runtime.time.set(self.settled(self.runtime.time.get()));
        self.tell();
    }

    fn tell(&self) {
        if let Some(on_change) = &self.model.on_change {
            let selection = self.runtime.calendar.borrow().selection();
            on_change(selection, self.runtime.time.get());
        }
    }

    /// Ends the editing, unless there is half a range, which is nothing to end it with.
    fn submit(&self) {
        let selection = self.runtime.calendar.borrow().selection();
        let is_half = matches!(selection, DateSelection::Range { .. }) && !selection.is_complete();
        if let Some(on_submit) = &self.model.on_submit
            && !is_half
        {
            on_submit();
        }
    }

    /// `time`, or the nearest to it that the policy allows on the date there is.
    fn settled(&self, time: TimeOfDay) -> TimeOfDay {
        let (Some(policy), DateSelection::Single(Some(date))) =
            (self.model.policy, self.runtime.calendar.borrow().selection())
        else {
            return time;
        };
        let Ok(value) = DateTime::try_new(date, time, policy.timezone()) else {
            return time;
        };
        let bounds = policy.bounds();
        match (bounds.min(), bounds.max()) {
            (Some(min), _) if value < min && min.date() == date => min.time(),
            (_, Some(max)) if value > max && max.date() == date => max.time(),
            _ => time,
        }
    }

    /// Brings the time to `next`, or as near to it as is allowed.
    fn change_time(&self, next: TimeOfDay) {
        // What is not shown is not kept behind a time that was picked without it.
        let next = if self.model.seconds {
            next
        } else {
            TimeOfDay::try_new(next.hour(), next.minute(), 0, 0).unwrap_or(next)
        };
        let next = self.settled(next);
        if self.runtime.time.replace(next) != next {
            self.tell();
        }
    }

    fn step(&self, segment: TimeSegment, by: i32) {
        self.runtime.typing.set(None);
        self.change_time(segment.stepped(self.runtime.time.get(), by));
    }

    /// Selects `date`, which is one end of a range where that is what is selected.
    fn pick(&self, date: Date) {
        let (before, after) = {
            let mut calendar = self.runtime.calendar.borrow_mut();
            let before = calendar.selection();
            match calendar.select(date) {
                Ok(after) => (before, after),
                Err(_) => return,
            }
        };
        if before != after || !self.model.live {
            self.runtime.write_text();
            self.tell_dates();
        }
    }

    fn take_preset(&self, index: usize) {
        let selection = self.model.presets[index].selection();
        let changed = {
            let mut calendar = self.runtime.calendar.borrow_mut();
            let before = calendar.selection();
            calendar.set_selection(selection).is_ok_and(|after| after != before)
        };
        self.runtime.page.set(Page::Days);
        if changed {
            self.runtime.write_text();
            self.tell_dates();
        }
    }

    /// The range that a press on `date` would end, while there is only the first day of one.
    pub(super) fn previewed(&self, calendar: &Calendar) -> Option<(Date, Date)> {
        let (
            DateSelectionMode::Range(policy),
            DateSelection::Range {
                start: Some(start),
                end: None,
            },
        ) = (calendar.selection_mode(), calendar.selection())
        else {
            return None;
        };
        let date = match self.runtime.hovered.get() {
            Some(Spot::Day(index)) => calendar.cell_at(index, self.model.locale.first_day_of_week())?.date(),
            _ if self.runtime.ringed() == Some(Part::Grid) => calendar.focused_date(),
            _ => return None,
        };
        if calendar.is_date_disabled(date) || (date < start && policy.reverse_order() == RangeOrderPolicy::Restart) {
            return None;
        }
        Some((start.min(date), start.max(date)))
    }

    /// The first of the twelve years that are shown with that of `month`.
    pub(super) fn first_year(month: Month) -> i32 {
        month.year().div_euclid(12) * 12
    }

    /// The month that a choice stands for.
    pub(super) fn chosen(&self, shown: Month, index: usize) -> Option<Month> {
        match self.runtime.page.get() {
            Page::Years => Month::try_new(Self::first_year(shown) + index as i32, shown.month()).ok(),
            Page::Days | Page::Months => Month::try_new(shown.year(), index as u8 + 1).ok(),
        }
    }

    /// Whether any date of a choice can be shown.
    pub(super) fn is_choice_open(&self, calendar: &Calendar, month: Month) -> bool {
        let nearest = calendar.nearest_month(month);
        match self.runtime.page.get() {
            Page::Years => nearest.year() == month.year(),
            Page::Days | Page::Months => nearest == month,
        }
    }

    /// How many months the arrows beside the title go.
    fn page_months(&self) -> i32 {
        match self.runtime.page.get() {
            Page::Days => 1,
            Page::Months => 12,
            Page::Years => 144,
        }
    }

    /// The month an arrow beside the title goes to, if there is one.
    pub(super) fn turned(&self, calendar: &Calendar, forward: bool) -> Option<Month> {
        let shown = calendar.visible_month();
        let by = self.page_months() * if forward { 1 } else { -1 };
        // Past the first or the last year there is, the nearest is the end.
        let target = shown
            .add_months(by)
            .or_else(|| Month::try_new(if forward { 9999 } else { 1 }, if forward { 12 } else { 1 }).ok())?;
        Some(calendar.nearest_month(target)).filter(|&month| month != shown)
    }

    fn turn(&self, forward: bool) {
        let mut calendar = self.runtime.calendar.borrow_mut();
        if let Some(month) = self.turned(&calendar, forward) {
            calendar.show_month(month);
        }
    }

    /// Goes from the days to the months, on to the years, and back.
    fn turn_page(&self) {
        self.runtime.page.set(match self.runtime.page.get() {
            Page::Days => Page::Months,
            Page::Months => Page::Years,
            Page::Years => Page::Days,
        });
    }

    /// Shows a month or a year that was chosen, and what is in it.
    fn choose(&self, month: Month) {
        self.runtime.calendar.borrow_mut().show_month(month);
        self.runtime.page.set(match self.runtime.page.get() {
            Page::Years => Page::Months,
            Page::Months | Page::Days => Page::Days,
        });
    }

    fn parts(&self) -> impl DoubleEndedIterator<Item = Part> + use<> {
        let calendar = self.model.calendar.is_some();
        [Part::Title, Part::Grid]
            .into_iter()
            .filter(move |_| calendar)
            .chain(self.layout.get().segments().map(Part::Segment))
    }

    /// Gives the keys to `part`. Tab goes through the parts and leaves the panel from the last of them, which is to its text;
    /// Shift+Tab leaves it from the first.
    fn set_part(&self, part: Part) {
        let runtime = &self.runtime;
        if runtime.part.replace(part) != part {
            runtime.typing.set(None);
        }
        let is_first = self.parts().next() == Some(part);
        let is_way_out = !self.model.has_text && self.parts().next_back() == Some(part);
        runtime.focus_node.set_claims_tab(!is_way_out);
        runtime.focus_node.set_holds_tab(!is_way_out && !is_first);
    }

    /// Gives the keys to the part `by` further on, and says whether there is one.
    fn move_part(&self, back: bool, is_wanted: impl Fn(Part) -> bool) -> bool {
        let part = self.runtime.part.get();
        let next = if back {
            self.parts().rev().skip_while(|&other| other != part).nth(1)
        } else {
            self.parts().skip_while(|&other| other != part).nth(1)
        };
        next.filter(|&next| is_wanted(next))
            .inspect(|&next| self.set_part(next))
            .is_some()
    }

    fn press(&self, pointer: &PointerInfo, x: f32, y: f32) -> EventResult {
        let runtime = &self.runtime;
        runtime.keyboard.set(false);
        let layout = self.layout.get();
        let Some(spot) = layout.spot_at(runtime.page.get(), x, y) else {
            // The rest of the panel is not what is behind it. The text is pressed before the panel is.
            return EventResult::consumed();
        };
        runtime.focus_node.request_focus();
        match spot {
            Spot::Title => {
                self.set_part(Part::Grid);
                self.turn_page();
            }
            Spot::Back | Spot::Next => self.turn(spot == Spot::Next),
            Spot::Day(index) => {
                self.set_part(Part::Grid);
                let cell = runtime
                    .calendar
                    .borrow()
                    .cell_at(index, self.model.locale.first_day_of_week());
                if let Some(cell) = cell.filter(|cell| !cell.is_disabled()) {
                    self.pick(cell.date());
                }
            }
            Spot::Choice(index) => {
                self.set_part(Part::Grid);
                let chosen = {
                    let calendar = runtime.calendar.borrow();
                    self.chosen(calendar.visible_month(), index)
                        .filter(|&month| self.is_choice_open(&calendar, month))
                };
                if let Some(month) = chosen {
                    self.choose(month);
                }
            }
            Spot::Segment(segment) => {
                self.set_part(Part::Segment(segment));
                runtime.typing.set(None);
                let key = PointerKey::new(pointer.source, pointer.id);
                runtime.drag.set(Some(Drag {
                    pointer: key,
                    segment,
                    from: y,
                    time: runtime.time.get(),
                    steps: 0,
                }));
                // What is around the panel does not take a drag of the segment for a scroll.
                aimer_widget::claim_pointer(key);
                return EventResult::consumed().with_pointer_capture(key).with_redraw();
            }
            Spot::More | Spot::Less => {
                let segment = match runtime.part.get() {
                    Part::Segment(segment) => segment,
                    Part::Title | Part::Grid => TimeSegment::Hour,
                };
                self.set_part(Part::Segment(segment));
                self.step(segment, if spot == Spot::More { 1 } else { -1 });
            }
            Spot::Preset(index) => self.take_preset(index),
        }
        EventResult::consumed().with_redraw()
    }

    fn drag_to(&self, mut drag: Drag, y: f32) -> EventResult {
        let steps = ((drag.from - y) / STEP).trunc() as i32;
        if steps != drag.steps {
            drag.steps = steps;
            self.runtime.drag.set(Some(drag));
            // From where the drag began, so that going back takes back what the bounds did.
            self.change_time(drag.segment.stepped(drag.time, steps));
        }
        EventResult::consumed().with_redraw()
    }

    fn release(&self, drag: Drag, pointer: &PointerInfo) -> EventResult {
        self.runtime.drag.set(None);
        // There are only two halves of the day, so a press is enough to go to the other.
        if drag.steps == 0 && drag.segment == TimeSegment::Period {
            self.step(TimeSegment::Period, 1);
        }
        self.leave_touch(pointer);
        EventResult::consumed().with_pointer_release(drag.pointer).with_redraw()
    }

    /// A finger that is gone is over nothing.
    fn leave_touch(&self, pointer: &PointerInfo) {
        if pointer.source == PointerSource::Touch {
            self.runtime.hovered.set(None);
        }
    }

    /// Steps the segment the pointer is over, if the panel has the focus: a page that is scrolled under the pointer is not
    /// stopped by one it only comes past.
    fn scroll(&self, delta: f32, kind: ScrollDeltaKind) -> EventResult {
        let runtime = &self.runtime;
        let Some(Spot::Segment(segment)) = runtime.hovered.get() else {
            return EventResult::ignored();
        };
        if !runtime.focused.get() || !delta.is_finite() {
            return EventResult::ignored();
        }
        self.set_part(Part::Segment(segment));
        // Whatever scrolls around the panel stays where it is.
        note_scroll_used();
        // Both come in the pixels of the screen, a few in each frame.
        let step = if kind == ScrollDeltaKind::Line { NOTCH } else { STEP };
        let all = runtime.scrolled.get() + delta / self.device_scale.get() / step;
        let steps = all.trunc();
        runtime.scrolled.set(all - steps);
        let steps = steps as i32;
        if steps == 0 {
            return EventResult::consumed();
        }
        self.step(segment, steps);
        EventResult::consumed().with_redraw()
    }

    fn key(&self, key: &NamedKey, modifiers: &Modifiers) -> EventResult {
        if matches!(key, NamedKey::Tab) {
            if self.move_part(modifiers.shift, |_| true) {
                return EventResult::consumed().with_redraw();
            }
            if modifiers.shift || !self.model.has_text {
                return EventResult::ignored();
            }
            // After the text the parts are gone through from the first again.
            if let Some(first) = self.parts().next() {
                self.set_part(first);
            }
            self.runtime.text_focus.request_focus();
            return EventResult::consumed().with_redraw();
        }
        let is_done = match self.runtime.part.get() {
            Part::Title => self.title_key(key),
            Part::Grid if self.runtime.page.get() == Page::Days => self.days_key(key, modifiers),
            Part::Grid => self.choices_key(key),
            Part::Segment(segment) => self.segment_key(segment, key),
        };
        if is_done {
            EventResult::consumed().with_redraw()
        } else {
            EventResult::ignored()
        }
    }

    fn title_key(&self, key: &NamedKey) -> bool {
        match key {
            NamedKey::ArrowLeft => self.turn(false),
            NamedKey::ArrowRight => self.turn(true),
            NamedKey::Enter => {
                self.set_part(Part::Grid);
                self.turn_page();
            }
            _ => return false,
        }
        true
    }

    fn days_key(&self, key: &NamedKey, modifiers: &Modifiers) -> bool {
        if let Some(navigation) = calendar_navigation(key, modifiers) {
            let goes_to = {
                let mut calendar = self.runtime.calendar.borrow_mut();
                let selects = self.model.live && calendar.selection_mode() == DateSelectionMode::Single;
                (calendar.navigate(navigation) && selects).then(|| calendar.focused_date())
            };
            if let Some(date) = goes_to {
                self.pick(date);
            }
            return true;
        }
        if !matches!(key, NamedKey::Enter) {
            return false;
        }
        let (focused, is_picked) = {
            let calendar = self.runtime.calendar.borrow();
            let (focused, selection) = (calendar.focused_date(), calendar.selection());
            (focused, selection.is_complete() && selection.is_range_endpoint(focused))
        };
        if !self.model.live {
            self.pick(focused);
            return true;
        }
        let is_range = self.runtime.calendar.borrow().selection_mode() != DateSelectionMode::Single;
        if !is_picked {
            self.pick(focused);
        }
        // The ends of a range are picked one after the other, and seen before they are taken.
        if is_picked || !is_range {
            self.submit();
        }
        true
    }

    fn choices_key(&self, key: &NamedKey) -> bool {
        let unit = if self.runtime.page.get() == Page::Years { 12 } else { 1 };
        let by = match key {
            NamedKey::ArrowLeft => -unit,
            NamedKey::ArrowRight => unit,
            NamedKey::ArrowUp => -3 * unit,
            NamedKey::ArrowDown => 3 * unit,
            NamedKey::PageUp | NamedKey::PageDown => {
                self.turn(matches!(key, NamedKey::PageDown));
                return true;
            }
            NamedKey::Enter => {
                let shown = self.runtime.calendar.borrow().visible_month();
                self.choose(shown);
                if self.runtime.page.get() == Page::Days {
                    self.focus_shown_month();
                }
                return true;
            }
            _ => return false,
        };
        let mut calendar = self.runtime.calendar.borrow_mut();
        if let Some(month) = calendar.visible_month().add_months(by) {
            calendar.show_month(month);
        }
        true
    }

    /// Brings the focus to the month that is shown, for the arrows to go on from there. One without a date to go to is left alone.
    fn focus_shown_month(&self) {
        let mut calendar = self.runtime.calendar.borrow_mut();
        let (shown, focused) = (calendar.visible_month(), calendar.focused_date());
        let months = (shown.year() - focused.year()) * 12 + i32::from(shown.month()) - i32::from(focused.month());
        if let Some(date) = focused.add_months(months) {
            let date = calendar.bounds().clamp(date);
            let _ = calendar.focus(date);
        }
    }

    fn segment_key(&self, segment: TimeSegment, key: &NamedKey) -> bool {
        let is_segment = |part| matches!(part, Part::Segment(_));
        match key {
            NamedKey::ArrowUp => self.step(segment, 1),
            NamedKey::ArrowDown => self.step(segment, -1),
            NamedKey::ArrowLeft | NamedKey::ArrowRight => {
                self.move_part(matches!(key, NamedKey::ArrowLeft), is_segment);
            }
            NamedKey::Home | NamedKey::End => {
                self.runtime.typing.set(None);
                self.change_time(segment.end(self.runtime.time.get(), matches!(key, NamedKey::End)));
            }
            NamedKey::Enter => self.submit(),
            _ => return false,
        }
        true
    }

    /// Types `ch` in the segment that has the keys, or picks the date that has them with a space.
    fn character(&self, ch: char) -> bool {
        let runtime = &self.runtime;
        let segment = match runtime.part.get() {
            Part::Segment(segment) => segment,
            Part::Grid if ch == ' ' && runtime.page.get() == Page::Days => {
                let focused = runtime.calendar.borrow().focused_date();
                self.pick(focused);
                return true;
            }
            Part::Grid | Part::Title => return false,
        };
        if ch == ':' {
            // After a full segment the keys are already in the next one: `17:45` and `1745` are the same time.
            if runtime.typing.get().is_some() {
                self.move_part(false, |part| matches!(part, Part::Segment(_)));
            }
            return true;
        }
        if segment == TimeSegment::Period {
            let Some(after_noon) = self.model.locale.period_that_begins(ch) else {
                return false;
            };
            self.change_time(in_period(runtime.time.get(), after_noon));
            return true;
        }
        let Some(typed) = ch.to_digit(10).and_then(|digit| {
            segment.typed(
                runtime.typing.get(),
                digit as u8,
                runtime.time.get(),
                self.model.use_24_hours,
            )
        }) else {
            return false;
        };
        if let Some(time) = typed.time {
            self.change_time(time);
        }
        runtime.typing.set(Some(typed.typing));
        if typed.is_full {
            self.move_part(false, |part| matches!(part, Part::Segment(_)));
            runtime.typing.set(None);
        }
        true
    }

    fn hover(&self, at: Option<Vec2d>) -> bool {
        let layout = self.layout.get();
        let spot = at.and_then(|at| layout.spot_at(self.runtime.page.get(), at.x, at.y));
        self.runtime.hovered.replace(spot) != spot
    }
}

/// Whether a character that comes with `modifiers` is for a command, and not to be typed.
pub(super) fn is_shortcut(modifiers: &Modifiers) -> bool {
    modifiers.ctrl || modifiers.alt || modifiers.meta
}

struct MomentPanelElement {
    core: Rc<MomentCore>,
    field: Option<AnyElement>,
    bounds: InteractionBounds,
}

impl MomentPanelElement {
    /// The room of the text, whose element there is only with it.
    fn field_rect(&self) -> Rect {
        self.core.layout.get().text().unwrap_or(Rect::new(0.0, 0.0, 0.0, 0.0))
    }

    fn field_offset(&self) -> Vec2d {
        let rect = self.field_rect();
        Vec2d { x: rect.x, y: rect.y }
    }

    /// The panel in the room there is for it, which may be narrower than it was asked to be.
    fn fitted(&self, ctx: &BuildContext) -> MomentLayout {
        let model = &self.core.model;
        let room = ctx.box_constraint;
        let width = model.width.min(room.max_width).max(room.min_width);
        model.layout(
            width,
            model
                .height
                .map(|height| height.min(room.max_height).max(room.min_height)),
        )
    }

    /// Takes over how large the panel is and where, for the events that come.
    fn place(&self, ctx: &BuildContext) {
        let layout = self.fitted(ctx);
        self.core.layout.set(layout);
        if ctx.device_scale.is_finite() && ctx.device_scale > 0.0 {
            self.core.device_scale.set(ctx.device_scale);
        }
        let (x, y) = ctx.canvas.get_transform_translation();
        self.bounds.save(x, y, layout.width, layout.total_height());
    }

    /// Where `pos` is in the panel, wherever that is.
    fn local(&self, pos: Vec2d) -> Option<Vec2d> {
        let bounds = self.bounds.get_bounds()?;
        Some(Vec2d {
            x: pos.x - bounds.x,
            y: pos.y - bounds.y,
        })
    }

    /// Takes over the characters that mean something to the part that has the keys, unless they are for the text.
    fn typed(&self, chars: impl Iterator<Item = char>) -> EventResult {
        let runtime = &self.core.runtime;
        // Every one of them is given over, whether or not the one before was taken.
        if runtime.text_focus.has_focus() || chars.filter(|&ch| self.core.character(ch)).count() == 0 {
            return EventResult::ignored();
        }
        runtime.keyboard.set(true);
        EventResult::consumed().with_redraw()
    }

    /// `ctx` with the room of the text, which is laid out in no more than that.
    fn in_field<'a>(&self, ctx: &BuildContext<'a>) -> BuildContext<'a> {
        let rect = self.field_rect();
        let mut child_ctx = ctx.clone();
        child_ctx.box_constraint.max_width = rect.width;
        child_ctx.box_constraint.max_height = rect.height;
        child_ctx.box_constraint.min_width = rect.width;
        child_ctx.box_constraint.min_height = rect.height;
        child_ctx
    }
}

impl VisitorElement for MomentPanelElement {
    fn visit_children<'a>(&'a self, visitor: &mut dyn FnMut(&'a dyn Element)) {
        if let Some(field) = &self.field {
            visitor(field.as_ref());
        }
    }
}

impl Element for MomentPanelElement {
    fn name(&self) -> &'static str {
        "RawMomentPanel"
    }
}

impl EventElement for MomentPanelElement {
    fn event_tree_role(&self) -> aimer_widget::EventTreeRole {
        aimer_widget::EventTreeRole::IndexedHitTestBoundary
    }

    fn focus_node(&self) -> Option<&FocusNode> {
        Some(&self.core.runtime.focus_node)
    }

    fn autofocus(&self) -> bool {
        self.core.model.autofocus
    }

    fn on_event(&self, event: &ElementEvent) -> EventResult {
        let (core, runtime) = (&self.core, &self.core.runtime);
        let dragged = |pointer: &PointerInfo| {
            runtime
                .drag
                .get()
                .filter(|drag| drag.pointer == PointerKey::new(pointer.source, pointer.id))
        };
        match event {
            ElementEvent::PointerDown(pointer)
                if pointer.button == PointerButton::Primary && self.bounds.is_inside(pointer.pos.x, pointer.pos.y) =>
            {
                self.local(pointer.pos)
                    .map_or_else(EventResult::ignored, |at| core.press(pointer, at.x, at.y))
            }
            ElementEvent::PointerMove(pointer) => {
                let at = self.local(pointer.pos);
                if let (Some(drag), Some(at)) = (dragged(pointer), at) {
                    return core.drag_to(drag, at.y);
                }
                let inside = at.filter(|_| self.bounds.is_inside(pointer.pos.x, pointer.pos.y));
                if core.hover(inside) {
                    EventResult::redraw()
                } else {
                    EventResult::ignored()
                }
            }
            ElementEvent::PointerExited(..) if core.hover(None) => EventResult::redraw(),
            ElementEvent::PointerUp(pointer) => match dragged(pointer) {
                Some(drag) => core.release(drag, pointer),
                None => {
                    core.leave_touch(pointer);
                    EventResult::ignored()
                }
            },
            ElementEvent::Scroll { delta, kind, .. } => core.scroll(delta.y, *kind),
            ElementEvent::FocusGained => {
                runtime.focused.set(true);
                EventResult::redraw()
            }
            ElementEvent::FocusLost => {
                runtime.focused.set(false);
                runtime.typing.set(None);
                EventResult::redraw()
            }
            ElementEvent::Cancel => {
                runtime.drag.set(None);
                if let Some(on_close) = &core.model.on_close {
                    on_close();
                }
                EventResult::ignored()
            }
            ElementEvent::KeyInput {
                key,
                action: KeyAction::Pressed | KeyAction::Repeat,
                modifiers,
            } if !runtime.text_focus.has_focus() => {
                let result = core.key(key, modifiers);
                if result.is_consumed() {
                    runtime.keyboard.set(true);
                }
                result
            }
            ElementEvent::CharInput {
                ch,
                action: KeyAction::Pressed | KeyAction::Repeat,
                modifiers,
            } if !is_shortcut(modifiers) => self.typed(std::iter::once(*ch)),
            ElementEvent::TextInput {
                text,
                action: KeyAction::Pressed | KeyAction::Repeat,
                modifiers,
            } if !is_shortcut(modifiers) => self.typed(text.chars()),
            _ => EventResult::ignored(),
        }
    }
}

impl LayoutElement for MomentPanelElement {
    fn size(&self) -> Option<Size> {
        let model = &self.core.model;
        Some(Size::new(
            model.width,
            model.layout(model.width, model.height).total_height(),
        ))
    }

    fn computed_size(&self, ctx: &BuildContext) -> ResolvedSize {
        let layout = self.fitted(ctx);
        ResolvedSize {
            width: layout.width,
            height: layout.total_height(),
        }
    }

    fn layout(&self, ctx: &BuildContext) -> ResolvedSize {
        self.place(ctx);
        if let Some(field) = &self.field {
            layout_child(field, &self.in_field(ctx), self.field_offset());
        }
        self.computed_size(ctx)
    }

    /// None to keep: a scroll moves this without laying it out again, so where it is now is asked for with each event.
    fn event_tree_bounds(&self) -> Option<(Vec2d, Vec2d)> {
        None
    }

    fn pos_start_end(&self) -> Option<(Vec2d, Vec2d)> {
        self.bounds.pos_start_end()
    }
}

impl Drawable for MomentPanelElement {
    #[inline]
    fn interaction_size(&self, ctx: &BuildContext) -> Option<ResolvedSize> {
        Some(self.computed_size(ctx))
    }

    #[inline]
    fn adopt_interaction_source(&self, source: aimer_widget::InteractionSource) {
        self.bounds.adopt(source);
    }

    #[inline]
    fn interaction_disagreement(&self) -> Option<aimer_widget::InteractionDisagreement> {
        self.bounds.disagreement("RawMomentPanel")
    }

    fn update(&self, ctx: &BuildContext) {
        // The panel is painted by `paint`; this publishes where it is and visits the text.
        self.place(ctx);
        if let Some(field) = &self.field {
            draw_child(field, &self.in_field(ctx), self.field_offset());
        }
    }

    fn can_paint(&self, ctx: &BuildContext) -> bool {
        ctx.device_scale.is_finite() && ctx.device_scale > 0.0
    }

    fn paint(&self, ctx: &BuildContext) {
        let canvas = Canvas::of(ctx);
        paint_panel(&canvas, ctx, &self.core, &self.fitted(ctx));
        canvas.finish();
    }

    fn sync_paint_geometry(&self, ctx: &BuildContext) {
        self.place(ctx);
    }

    fn child_context_at<'a>(
        &self,
        ctx: &BuildContext<'a>,
        child: &dyn Element,
        _index: usize,
    ) -> Option<BuildContext<'a>> {
        // What builds the panel asks this for the panel itself too, which is not moved.
        if !self
            .field
            .as_ref()
            .is_some_and(|field| std::ptr::eq(child, field.as_ref()))
        {
            return None;
        }
        let offset = self.field_offset();
        let mut child_ctx = self.in_field(ctx);
        let origin = ctx.parent_pos();
        child_ctx.set_parent_pos(Vec2d {
            x: origin.x + offset.x,
            y: origin.y + offset.y,
        });
        Some(child_ctx)
    }

    fn child_geometry_at(&self, ctx: &BuildContext, child: &dyn Element, index: usize) -> Option<(Rect, Option<Rect>)> {
        let child_ctx = self.child_context_at(ctx, child, index)?;
        Some((self.field_rect(), child.retained_clip(&child_ctx)))
    }
}

impl Rebuildable for MomentPanelElement {}

#[cfg(test)]
#[path = "moment_panel_tests.rs"]
mod tests;
