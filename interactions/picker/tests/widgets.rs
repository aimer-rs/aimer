//! Public-boundary tests for the picker widget adapters.

use std::cell::RefCell;
use std::rc::Rc;

use aimer_attribute::BoxConstraint;
use aimer_attribute::size::ResolvedSize;
use aimer_cupid::draw_cmd::DrawCommand;
use aimer_events::element::{ElementEvent, KeyAction, Modifiers, NamedKey, ScrollDeltaKind, TouchPhase};
use aimer_events::pointer::{PointerButton, PointerInfo};
use aimer_modal::ModalHost;
use aimer_picker::{
    Calendar, CalendarView, ColorPicker, ColorPickerView, Date, DateBounds, DatePicker, DatePickerView, DateSelection,
    DateSelectionMode, DateTimePickerView, Hsva, Swatch, SwatchId, TimeOfDay, TimePicker, TimePickerView,
};
use aimer_style::{AnimatedTheme, ThemeData, ThemeTokens};
use aimer_widget::base::Color;
use aimer_widget::base::{BuildContext, Vec2d, WindowHandle};
use aimer_widget::{EventDispatcher, LayoutElement, Widget};

fn context() -> BuildContext<'static> {
    context_with_max(420.0, 420.0)
}

fn context_with_max(max_width: f32, max_height: f32) -> BuildContext<'static> {
    let canvas = {
        let inner = Box::leak(Box::new(aimer_canvas::InnerCanvas::new()));
        aimer_canvas::FrameCanvas::new(inner)
    };
    let mut ctx = BuildContext::new(
        canvas,
        ResolvedSize {
            width: max_width,
            height: max_height,
        },
        1.0,
        Default::default(),
        Default::default(),
        WindowHandle::headless(Default::default(), 1.0),
        tokio::runtime::Handle::current(),
    );
    ctx.box_constraint = BoxConstraint {
        min_width: 0.0,
        min_height: 0.0,
        max_width,
        max_height,
    };
    ctx
}

/// What `element` would paint, as the frame loop records it.
fn painted(element: &aimer_widget::AnyElement, ctx: &BuildContext<'_>) -> Vec<DrawCommand> {
    let recorded = aimer_widget::testing::record_retained_paint(element.as_ref(), ctx);
    aimer_widget::testing::all_commands(&recorded)
        .into_iter()
        .cloned()
        .collect()
}

fn key(key: NamedKey) -> ElementEvent {
    key_with_modifiers(key, Modifiers::default())
}

fn key_with_modifiers(key: NamedKey, modifiers: Modifiers) -> ElementEvent {
    ElementEvent::KeyInput {
        key,
        action: KeyAction::Pressed,
        modifiers,
    }
}

#[tokio::test]
async fn calendar_view_selects_through_its_public_widget_event_boundary() {
    let focused = Date::try_new(2024, 5, 15).unwrap();
    let selected = Rc::new(RefCell::new(Vec::new()));
    let observed = Rc::clone(&selected);
    let view = CalendarView::new()
        .calendar(Calendar::try_new(focused, DateBounds::unbounded(), DateSelectionMode::Single).unwrap())
        .on_selection(move |selection| observed.borrow_mut().push(selection));

    let ctx = context();
    let element = view.to_element(&ctx);
    element.layout(&ctx);
    element.update(&ctx);
    let mut dispatcher = EventDispatcher::new();

    assert!(
        dispatcher
            .dispatch(element.as_ref(), Vec2d::default(), &key(NamedKey::ArrowRight))
            .is_consumed()
    );
    assert!(
        dispatcher
            .dispatch(element.as_ref(), Vec2d::default(), &key(NamedKey::Enter))
            .is_consumed()
    );

    assert_eq!(
        selected.borrow().as_slice(),
        &[DateSelection::Single(Some(Date::try_new(2024, 5, 16).unwrap()))]
    );
}

#[tokio::test]
async fn calendar_view_consumes_the_provided_surface_token() {
    let custom_surface = Color::Rgba(1, 2, 3, 255);
    let mut tokens = ThemeTokens::light();
    tokens.colors.surface = custom_surface;
    let view = AnimatedTheme::new().data(tokens).child(CalendarView::new());

    let ctx = context();
    let element = view.to_element(&ctx);
    element.layout(&ctx);
    element.update(&ctx);

    assert!(painted(&element, &ctx).as_slice().iter().any(
        |command| matches!(command, DrawCommand::FillRect { color, .. }
            if color.r == 1
                && color.g == 2
                && color.b == 3
                && color.a == 255)
    ));
}

#[tokio::test]
async fn calendar_range_paints_endpoints_opaque_and_interior_dates_dimmed() {
    let start = Date::try_new(2024, 5, 10).unwrap();
    let end = Date::try_new(2024, 5, 15).unwrap();
    let mut calendar = Calendar::try_new(
        start,
        DateBounds::unbounded(),
        DateSelectionMode::Range(aimer_picker::DateRangePolicy::inclusive()),
    )
    .unwrap();
    calendar.select(start).unwrap();
    calendar.select(end).unwrap();
    let ctx = context();
    let element = CalendarView::new().calendar(calendar).to_element(&ctx);
    element.layout(&ctx);
    element.update(&ctx);

    let selected_alphas = painted(&element, &ctx)
        .as_slice()
        .iter()
        .filter_map(|command| match command {
            DrawCommand::FillRect { color, .. } if color.r == 255 && color.g == 0 && color.b == 0 => {
                Some(f32::from(color.a) / 255.0)
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(selected_alphas.iter().filter(|alpha| **alpha > 0.99).count(), 2);
    assert_eq!(
        selected_alphas
            .iter()
            .filter(|alpha| (**alpha - 0.5).abs() < 0.01)
            .count(),
        4
    );
}

#[tokio::test]
async fn calendar_view_bridges_legacy_theme_data_into_semantic_tokens() {
    let custom_surface = Color::Rgba(4, 5, 6, 255);
    let theme = ThemeData::light().surface_color(custom_surface);
    let view = AnimatedTheme::new().data(theme).child(CalendarView::new());

    let ctx = context();
    let element = view.to_element(&ctx);
    element.layout(&ctx);
    element.update(&ctx);

    assert!(painted(&element, &ctx).as_slice().iter().any(
        |command| matches!(command, DrawCommand::FillRect { color, .. }
            if color.r == 4
                && color.g == 5
                && color.b == 6
                && color.a == 255)
    ));
}

#[tokio::test]
async fn date_picker_view_stays_compact_when_its_overlay_is_closed() {
    let initial = Date::try_new(2024, 5, 15).unwrap();
    let view = DatePickerView::new().picker(DatePicker::new(Some(initial)));
    let ctx = context();
    let element = view.to_element(&ctx);

    let size = element.layout(&ctx);

    assert_eq!(size.height, 42.0);
    let mut dispatcher = EventDispatcher::new();
    assert!(
        dispatcher
            .dispatch(element.as_ref(), Vec2d::default(), &key(NamedKey::Enter))
            .is_consumed()
    );
    assert_eq!(element.layout(&ctx).height, 42.0);
}

#[tokio::test]
async fn date_time_picker_view_stays_compact_when_its_overlay_is_closed() {
    let view = DateTimePickerView::new();
    let ctx = context();
    let element = view.to_element(&ctx);

    assert_eq!(element.layout(&ctx).height, 42.0);
    let mut dispatcher = EventDispatcher::new();
    assert!(
        dispatcher
            .dispatch(element.as_ref(), Vec2d::default(), &key(NamedKey::Enter))
            .is_consumed()
    );
    assert_eq!(element.layout(&ctx).height, 42.0);
}

#[tokio::test]
async fn color_picker_view_stays_compact_when_its_overlay_is_closed() {
    let view = ColorPickerView::new();
    let ctx = context();
    let element = view.to_element(&ctx);

    assert_eq!(element.layout(&ctx).height, 42.0);
    let mut dispatcher = EventDispatcher::new();
    assert!(
        dispatcher
            .dispatch(element.as_ref(), Vec2d::default(), &key(NamedKey::Enter))
            .is_consumed()
    );
    assert_eq!(element.layout(&ctx).height, 42.0);
}

/// A padded container in a stretched cell takes its padding off the most, and not off the least.
#[tokio::test]
async fn picker_fields_are_laid_out_when_the_least_is_more_than_the_most() {
    let mut ctx = context();
    ctx.box_constraint = BoxConstraint {
        min_width: 312.0,
        min_height: 100.0,
        max_width: 280.0,
        max_height: 68.0,
    };
    let fields = [
        ColorPickerView::new().to_element(&ctx),
        DatePickerView::new().to_element(&ctx),
        TimePickerView::new().to_element(&ctx),
        DateTimePickerView::new().to_element(&ctx),
    ];
    for field in fields {
        assert_eq!(
            field.layout(&ctx).width,
            312.0,
            "the least wins, as it does in the panels"
        );
    }
}

#[tokio::test]
async fn date_time_picker_overlay_paints_a_separating_border() {
    let ctx = context();
    let element = ModalHost::new().child(DateTimePickerView::new()).to_element(&ctx);
    element.layout(&ctx);
    element.update(&ctx);
    let mut dispatcher = EventDispatcher::new();

    assert!(
        dispatcher
            .dispatch(element.as_ref(), Vec2d::default(), &key(NamedKey::Enter))
            .is_consumed()
    );
    ctx.canvas.begin_frame();
    element.update(&ctx);

    let outline = ThemeTokens::light().colors.outline;
    let (outline_r, outline_g, outline_b, outline_a) = outline.to_rgba();
    assert!(painted(&element, &ctx).as_slice().iter().any(|command| matches!(
        command,
        DrawCommand::FillRect {
            rect,
            border_width,
            border_color,
            ..
        } if rect.height > 42.0
            && border_width.iter().all(|width| *width > 0.0)
            && border_color.r == outline_r
            && border_color.g == outline_g
            && border_color.b == outline_b
            && border_color.a == outline_a
    )));
}

#[tokio::test]
async fn color_picker_overlay_paints_a_separating_border() {
    let ctx = context();
    let element = ModalHost::new().child(ColorPickerView::new()).to_element(&ctx);
    element.layout(&ctx);
    element.update(&ctx);
    let mut dispatcher = EventDispatcher::new();
    let open = PointerInfo::mouse(Vec2d { x: 10.0, y: 10.0 }, PointerButton::Primary);

    assert!(
        dispatcher
            .dispatch(element.as_ref(), open.pos, &ElementEvent::PointerDown(open))
            .is_consumed()
    );
    element.update(&ctx);

    let outline = ThemeTokens::light().colors.outline;
    let (outline_r, outline_g, outline_b, outline_a) = outline.to_rgba();
    assert!(painted(&element, &ctx).as_slice().iter().any(|command| matches!(
        command,
        DrawCommand::FillRect {
            rect,
            border_width,
            border_color,
            ..
        } if rect.height > 42.0
            && border_width.iter().all(|width| *width > 0.0)
            && border_color.r == outline_r
            && border_color.g == outline_g
            && border_color.b == outline_b
            && border_color.a == outline_a
    )));
}

/// A mounted color picker whose panel is open, and what it selected.
struct OpenPicker {
    element: aimer_widget::AnyElement,
    ctx: BuildContext<'static>,
    dispatcher: EventDispatcher,
    selected: Rc<RefCell<Vec<Hsva>>>,
}

impl OpenPicker {
    /// Where the panel is, which hangs under the field.
    const PANEL_TOP: f32 = 46.0;

    fn new(picker: ColorPicker) -> Self {
        let selected = Rc::new(RefCell::new(Vec::new()));
        let observed = Rc::clone(&selected);
        let view = ColorPickerView::new()
            .picker(picker)
            .on_selection(move |value| observed.borrow_mut().push(value));
        let ctx = context();
        let element = ModalHost::new().child(view).to_element(&ctx);
        element.layout(&ctx);
        element.update(&ctx);
        let mut this = Self {
            element,
            ctx,
            dispatcher: EventDispatcher::new(),
            selected,
        };
        this.press(10.0, 10.0);
        this
    }

    fn send(&mut self, at: Vec2d, event: &ElementEvent) -> bool {
        let consumed = self.dispatcher.dispatch(self.element.as_ref(), at, event).is_consumed();
        self.element.update(&self.ctx);
        consumed
    }

    fn press(&mut self, x: f32, y: f32) {
        let down = PointerInfo::mouse(Vec2d { x, y }, PointerButton::Primary);
        assert!(self.send(down.pos, &ElementEvent::PointerDown(down)));
        self.send(down.pos, &ElementEvent::PointerUp(down));
    }

    fn drag(&mut self, from: (f32, f32), to: (f32, f32)) {
        let at = |(x, y): (f32, f32)| {
            PointerInfo::mouse(
                Vec2d {
                    x,
                    y: y + Self::PANEL_TOP,
                },
                PointerButton::Primary,
            )
        };
        assert!(self.send(at(from).pos, &ElementEvent::PointerDown(at(from))));
        assert!(self.send(at(to).pos, &ElementEvent::PointerMove(at(to))));
        assert!(self.send(at(to).pos, &ElementEvent::PointerUp(at(to))));
    }
}

fn red_picker() -> ColorPicker {
    ColorPicker::new(Hsva::try_new(0, 100, 100, 100).unwrap(), true)
}

#[tokio::test]
async fn color_picker_view_takes_an_enabled_swatch_and_not_a_disabled_one() {
    let enabled = Hsva::try_new(240, 100, 100, 100).unwrap();
    let mut picker = red_picker();
    picker
        .add_swatch(Swatch::new(
            SwatchId::new(1),
            Hsva::try_new(120, 100, 100, 100).unwrap(),
            true,
        ))
        .unwrap();
    picker
        .add_swatch(Swatch::new(SwatchId::new(2), enabled, false))
        .unwrap();
    let mut open = OpenPicker::new(picker);
    // The swatches are the last row of the panel: under the area, the bars and the text.
    let row = OpenPicker::PANEL_TOP + 12.0 + 140.0 + 10.0 + 34.0 + 10.0 + 28.0 + 10.0 + 9.0;
    open.press(21.0, row);
    open.press(45.0, row);
    open.send(Vec2d::default(), &key(NamedKey::Enter));
    assert_eq!(open.selected.borrow().as_slice(), &[enabled]);
}

#[tokio::test]
async fn color_picker_view_drags_the_hue_to_its_end_and_a_press_outside_confirms() {
    let mut open = OpenPicker::new(red_picker());
    open.drag((60.0, 168.0), (400.0, 168.0));
    assert!(open.selected.borrow().is_empty(), "not before the panel is closed");
    open.press(410.0, 410.0);
    open.element.update(&open.ctx);
    assert_eq!(
        open.selected.borrow().as_slice(),
        &[Hsva::try_new(360, 100, 100, 100).unwrap()]
    );
}

#[tokio::test]
async fn color_picker_view_keeps_the_color_it_had_when_escape_closes_it() {
    let mut open = OpenPicker::new(red_picker());
    open.drag((60.0, 168.0), (200.0, 168.0));
    open.send(Vec2d::default(), &key(NamedKey::Escape));
    open.element.update(&open.ctx);
    assert!(open.selected.borrow().is_empty());
    assert!(!aimer_modal::ModalController::is_showing());
}

#[tokio::test]
async fn calendar_view_maps_pointer_selection_to_its_clamped_layout_size() {
    let focused = Date::try_new(2024, 5, 15).unwrap();
    let selected = Rc::new(RefCell::new(Vec::new()));
    let observed = Rc::clone(&selected);
    let view = CalendarView::new()
        .calendar(Calendar::try_new(focused, DateBounds::unbounded(), DateSelectionMode::Single).unwrap())
        .width(320.0)
        .height(300.0)
        .on_selection(move |selection| observed.borrow_mut().push(selection));

    let ctx = context_with_max(140.0, 300.0);
    let element = view.to_element(&ctx);
    let size = element.layout(&ctx);
    element.update(&ctx);
    assert_eq!(size.width, 140.0);

    // May 15, 2024 is row 2 / column 2 in the Monday-first six-week grid.
    // These coordinates are inside the actual clamped 140px-wide layout.
    let pointer = PointerInfo::mouse(Vec2d { x: 50.0, y: 159.0 }, PointerButton::Primary);
    let mut dispatcher = EventDispatcher::new();
    assert!(
        dispatcher
            .dispatch(element.as_ref(), pointer.pos, &ElementEvent::PointerDown(pointer),)
            .is_consumed()
    );

    assert_eq!(selected.borrow().as_slice(), &[DateSelection::Single(Some(focused))]);
}

#[tokio::test]
async fn color_picker_view_opens_edits_and_confirms_through_keyboard() {
    let mut open = OpenPicker::new(red_picker());
    // From the area to the bar of the hues, and one degree on.
    for name in [NamedKey::Tab, NamedKey::ArrowRight, NamedKey::Enter] {
        open.send(Vec2d::default(), &key(name));
    }
    assert_eq!(
        open.selected.borrow().as_slice(),
        &[Hsva::try_new(1, 100, 100, 100).unwrap()]
    );
}

/// A mounted field whose panel is open, and what it confirmed.
struct OpenField<T> {
    element: aimer_widget::AnyElement,
    ctx: BuildContext<'static>,
    dispatcher: EventDispatcher,
    selected: Rc<RefCell<Vec<T>>>,
}

impl<T: 'static> OpenField<T> {
    fn new<W: Widget + 'static>(view: impl FnOnce(Rc<RefCell<Vec<T>>>) -> W) -> Self {
        let selected = Rc::new(RefCell::new(Vec::new()));
        let ctx = context_with_max(420.0, 600.0);
        let element = ModalHost::new().child(view(Rc::clone(&selected))).to_element(&ctx);
        element.layout(&ctx);
        element.update(&ctx);
        let mut this = Self {
            element,
            ctx,
            dispatcher: EventDispatcher::new(),
            selected,
        };
        this.press(10.0, 10.0);
        this
    }

    fn send(&mut self, at: Vec2d, event: &ElementEvent) -> bool {
        let consumed = self.dispatcher.dispatch(self.element.as_ref(), at, event).is_consumed();
        self.element.update(&self.ctx);
        consumed
    }

    fn press(&mut self, x: f32, y: f32) {
        let down = PointerInfo::mouse(Vec2d { x, y }, PointerButton::Primary);
        self.send(down.pos, &ElementEvent::PointerDown(down));
        self.send(down.pos, &ElementEvent::PointerUp(down));
    }

    fn keys(&mut self, keys: impl IntoIterator<Item = NamedKey>) {
        for name in keys {
            assert!(
                self.send(Vec2d::default(), &key(name.clone())),
                "{name:?} was not taken"
            );
        }
    }

    fn type_text(&mut self, text: &str) {
        for ch in text.chars() {
            let event = ElementEvent::CharInput {
                ch,
                action: KeyAction::Pressed,
                modifiers: Modifiers::default(),
            };
            assert!(self.send(Vec2d::default(), &event), "{ch:?} was not taken");
        }
    }

    /// Whether `wanted` is drawn, in the field or in the panel.
    fn shows(&self, wanted: &str) -> bool {
        painted(&self.element, &self.ctx)
            .iter()
            .any(|command| matches!(command, DrawCommand::DrawText { text, .. } if text.as_ref() == wanted))
    }
}

fn date(year: i32, month: u8, day: u8) -> Date {
    Date::try_new(year, month, day).unwrap()
}

fn time(hour: u8, minute: u8, second: u8) -> TimeOfDay {
    TimeOfDay::try_new(hour, minute, second, 0).unwrap()
}

fn open_date(picker: DatePicker) -> OpenField<DateSelection> {
    OpenField::new(|selected| {
        DatePickerView::new()
            .picker(picker)
            .on_selection(move |selection| selected.borrow_mut().push(selection))
    })
}

#[tokio::test]
async fn date_picker_view_confirms_a_navigated_date() {
    let mut open = open_date(DatePicker::new(Some(date(2024, 5, 15))));
    assert!(open.shows("May 2024"));
    open.keys([NamedKey::ArrowRight]);
    assert!(open.selected.borrow().is_empty(), "not before the panel is closed");
    assert!(open.shows("2024-05-16"), "the field shows what is being picked");
    open.keys([NamedKey::Enter]);
    assert_eq!(
        open.selected.borrow().as_slice(),
        &[DateSelection::Single(Some(date(2024, 5, 16)))]
    );
    assert!(!aimer_modal::ModalController::is_showing());
}

#[tokio::test]
async fn date_picker_view_is_confirmed_by_a_press_outside_and_not_by_escape() {
    for (escape, confirmed) in [(false, 1), (true, 0)] {
        let mut open = open_date(DatePicker::new(Some(date(2024, 5, 15))));
        open.keys([NamedKey::ArrowDown]);
        if escape {
            open.send(Vec2d::default(), &key(NamedKey::Escape));
        } else {
            open.press(410.0, 590.0);
        }
        open.element.update(&open.ctx);
        assert_eq!(open.selected.borrow().len(), confirmed);
        assert!(!aimer_modal::ModalController::is_showing());
        assert!(open.shows(if escape { "2024-05-15" } else { "2024-05-22" }));
    }
}

#[tokio::test]
async fn date_picker_view_gives_up_a_range_with_one_end() {
    let before = DateSelection::Range {
        start: Some(date(2024, 5, 10)),
        end: Some(date(2024, 5, 15)),
    };
    let picker = || {
        DatePicker::try_range(
            before,
            DateBounds::unbounded(),
            aimer_picker::DateRangePolicy::inclusive(),
        )
        .unwrap()
    };
    let mut open = open_date(picker());
    // The focus is on the last day of the range, so the next one begins another.
    open.keys([NamedKey::ArrowRight, NamedKey::Enter]);
    assert!(
        aimer_modal::ModalController::is_showing(),
        "the second end is still to come"
    );
    open.press(410.0, 590.0);
    open.element.update(&open.ctx);
    assert!(open.selected.borrow().is_empty());
    assert!(open.shows("2024-05-10 – 2024-05-15"));

    let mut open = open_date(picker());
    open.keys([
        NamedKey::ArrowRight,
        NamedKey::Enter,
        NamedKey::ArrowDown,
        NamedKey::Enter,
        NamedKey::Enter,
    ]);
    let after = DateSelection::Range {
        start: Some(date(2024, 5, 16)),
        end: Some(date(2024, 5, 23)),
    };
    assert_eq!(open.selected.borrow().as_slice(), &[after]);
}

#[tokio::test]
async fn date_time_view_opens_edits_and_confirms_through_keyboard() {
    let mut open = OpenField::new(|selected| {
        DateTimePickerView::new()
            .use_24_hours(true)
            .on_selection(move |value| selected.borrow_mut().push(value))
    });
    assert!(open.shows("1970-01-01 00:00:00 UTC"));
    open.keys([NamedKey::ArrowRight, NamedKey::Tab, NamedKey::ArrowUp, NamedKey::Tab]);
    // Two digits go on to the seconds by themselves.
    open.type_text("425");
    open.keys([NamedKey::Enter]);
    let picked = open.selected.borrow()[0].unwrap();
    assert_eq!((picked.date(), picked.time()), (date(1970, 1, 2), time(1, 42, 5)));
    assert_eq!(open.selected.borrow().len(), 1);
}

#[tokio::test]
async fn date_time_view_shows_the_date_and_the_time_together() {
    let open = OpenField::<()>::new(|_| DateTimePickerView::new());
    assert!(open.shows("January 1970") && open.shows("AM") && open.shows("31"));
}

fn open_time(initial: TimeOfDay, use_24_hours: bool, seconds: bool) -> OpenField<TimeOfDay> {
    OpenField::new(|selected| {
        TimePickerView::new()
            .picker(TimePicker::new(Some(initial)))
            .use_24_hours(use_24_hours)
            .seconds(seconds)
            .on_selection(move |value| selected.borrow_mut().push(value))
    })
}

#[tokio::test]
async fn time_picker_view_types_a_time_and_confirms_it() {
    let mut open = open_time(time(9, 30, 0), true, true);
    assert!(open.shows("09") && !open.shows("AM"));
    open.type_text("1745");
    open.keys([NamedKey::Enter]);
    assert_eq!(open.selected.borrow().as_slice(), &[time(17, 45, 0)]);
}

#[tokio::test]
async fn time_picker_view_without_seconds_does_not_keep_those_there_were() {
    let mut open = open_time(time(9, 30, 17), true, false);
    assert!(open.shows("09:30") && !open.shows("17"));
    open.keys([NamedKey::ArrowUp, NamedKey::Enter]);
    assert_eq!(open.selected.borrow().as_slice(), &[time(10, 30, 0)]);
}

#[tokio::test]
async fn time_picker_view_goes_to_the_other_half_of_the_day_with_a_press_or_its_letter() {
    // The four segments of the narrowest panel, which hangs 46 under the top: 12 + 104 + 6 is where the last begins.
    let period = (140.0, 46.0 + 12.0 + 15.0);
    let mut open = open_time(time(1, 30, 0), false, true);
    assert!(open.shows("AM") && !open.shows("PM"));
    open.press(period.0, period.1);
    assert!(open.shows("PM") && !open.shows("AM"));
    open.type_text("a");
    assert!(open.shows("AM"));
    open.type_text("p");
    open.keys([NamedKey::Enter]);
    assert_eq!(open.selected.borrow().as_slice(), &[time(13, 30, 0)]);
}

#[tokio::test]
async fn time_picker_view_scrolls_the_segment_under_the_pointer() {
    let mut open = open_time(time(9, 30, 0), true, true);
    // In the 24-hour clock the numbers and the stepper are 132 wide, in the middle of 208.
    let minute = Vec2d {
        x: 38.0 + 38.0 + 14.0,
        y: 46.0 + 12.0 + 15.0,
    };
    let hover = PointerInfo::mouse(minute, PointerButton::Primary);
    open.send(minute, &ElementEvent::PointerMove(hover));
    let scroll = |y: f32, kind| ElementEvent::Scroll {
        delta: Vec2d { x: 0.0, y },
        phase: TouchPhase::Moved,
        kind,
        is_direct_manipulation: false,
    };
    // Two halves of a step are one, and a notch of a wheel is one too, which comes in the parts of it that each frame goes.
    let notch = [4.0, 9.0, 5.0, 2.0].map(|part| (part, ScrollDeltaKind::Line));
    for (delta, kind) in [(8.0, ScrollDeltaKind::Pixel); 2].into_iter().chain(notch) {
        let _ = aimer_events::pointer::take_scroll_used();
        assert!(open.send(minute, &scroll(delta, kind)));
        assert!(
            aimer_events::pointer::take_scroll_used(),
            "the page around it stays where it is"
        );
    }
    open.keys([NamedKey::Enter]);
    assert_eq!(open.selected.borrow().as_slice(), &[time(9, 32, 0)]);
}

/// An input method gives more than one digit at once.
#[tokio::test]
async fn time_picker_view_takes_digits_that_come_together() {
    let mut open = open_time(time(9, 30, 0), true, true);
    let event = |text: &str| ElementEvent::TextInput {
        text: text.to_owned(),
        action: KeyAction::Pressed,
        modifiers: Modifiers::default(),
    };
    // The first of these leaves the hour before its second digit, and the other two after it.
    for text in ["1:45", "1745", "17:45"] {
        open.send(Vec2d::default(), &event(text));
        assert!(
            open.shows(&format!(
                "{}:45:00",
                if text.len() == 4 && text.contains(':') {
                    "01"
                } else {
                    "17"
                }
            )),
            "{text}"
        );
        open.keys([NamedKey::ArrowLeft, NamedKey::ArrowLeft]);
    }
    // Nothing in this is for a time.
    open.send(Vec2d::default(), &event("né"));
    open.keys([NamedKey::Enter]);
    assert_eq!(open.selected.borrow().as_slice(), &[time(17, 45, 0)]);
}

/// The value is where the wheel will rest, so it can be confirmed while the drums are still on their way.
#[tokio::test]
async fn time_picker_view_opens_a_wheel_that_is_confirmed_as_it_turns() {
    let mut open = OpenField::new(|selected| {
        TimePickerView::new()
            .picker(TimePicker::new(Some(time(9, 30, 0))))
            .seconds(false)
            .wheel(true)
            .on_selection(move |value| selected.borrow_mut().push(value))
    });
    // The rows above and below the time are there too.
    assert!(open.shows("29") && open.shows("31") && open.shows("PM"));
    open.keys([NamedKey::ArrowDown]);
    open.type_text("1115");
    open.keys([NamedKey::Enter]);
    assert_eq!(open.selected.borrow().as_slice(), &[time(11, 15, 0)]);
}
