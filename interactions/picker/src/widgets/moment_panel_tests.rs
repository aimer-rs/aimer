use aimer_attribute::BoxConstraint;
use aimer_widget::EventDispatcher;
use aimer_widget::base::WindowHandle;

use super::*;
use crate::{DateBounds, DateRangePolicy, DateTimeBounds, TimeZonePolicy, Weekday};

type Said = Rc<RefCell<Vec<(DateSelection, TimeOfDay)>>>;

const RANGE: DateSelectionMode = DateSelectionMode::Range(DateRangePolicy::inclusive());

fn date(year: i32, month: u8, day: u8) -> Date {
    Date::try_new(year, month, day).unwrap()
}

fn time(hour: u8, minute: u8) -> TimeOfDay {
    TimeOfDay::try_new(hour, minute, 0, 0).unwrap()
}

fn range(start: Date, end: Option<Date>) -> DateSelection {
    DateSelection::Range {
        start: Some(start),
        end,
    }
}

fn calendar(mode: DateSelectionMode) -> Calendar {
    Calendar::try_new(date(2024, 5, 15), DateBounds::unbounded(), mode).unwrap()
}

/// A panel with a calendar and the text, as a date panel is.
fn dates(calendar: Calendar) -> MomentPanel {
    let mut panel = MomentPanel::new("Test", 280.0);
    panel.calendar = Some(calendar);
    panel.has_text = true;
    panel
}

/// The core of a panel, everything it said, and how often it was submitted.
fn core(mut panel: MomentPanel) -> (Rc<MomentCore>, Said, Rc<Cell<usize>>) {
    let (said, submitted) = (Said::default(), Rc::new(Cell::new(0)));
    let (seen, counted) = (Rc::clone(&said), Rc::clone(&submitted));
    panel.on_change = Some(Rc::new(move |dates, time| seen.borrow_mut().push((dates, time))));
    panel.on_submit = Some(Rc::new(move || counted.set(counted.get() + 1)));
    let state = MomentPanelState::new(panel);
    let raw = RawMomentPanel {
        runtime: state.runtime,
        model: state.model,
        tokens: ThemeTokens::light(),
    };
    (raw.into_core(), said, submitted)
}

fn press(core: &MomentCore, rect: Rect) {
    let at = Vec2d {
        x: rect.x + rect.width / 2.0,
        y: rect.y + rect.height / 2.0,
    };
    let pointer = PointerInfo::mouse(at, PointerButton::Primary);
    let _ = core.press(&pointer, at.x, at.y);
    if let Some(drag) = core.runtime.drag.get() {
        let _ = core.release(drag, &pointer);
    }
}

fn keys(core: &MomentCore, keys: &[NamedKey]) {
    for key in keys {
        assert!(core.key(key, &Modifiers::default()).is_consumed(), "{key:?}");
    }
}

fn text(core: &MomentCore) -> String {
    core.runtime.text.value().text().to_string()
}

fn shown(core: &MomentCore) -> (i32, u8) {
    let month = core.runtime.calendar.borrow().visible_month();
    (month.year(), month.month())
}

fn selection(core: &MomentCore) -> DateSelection {
    core.runtime.calendar.borrow().selection()
}

#[test]
fn the_arrows_beside_the_title_look_around_without_a_change_of_what_is_picked() {
    let mut picked = calendar(DateSelectionMode::Single);
    picked.select(date(2024, 5, 15)).unwrap();
    let (core, said, submitted) = core(dates(picked));
    let layout = core.layout.get();
    press(&core, layout.arrow(true));
    press(&core, layout.arrow(true));
    assert_eq!(shown(&core), (2024, 7));
    press(&core, layout.arrow(false));
    assert_eq!(shown(&core), (2024, 6));
    keys(&core, &[NamedKey::Enter]);
    assert!(said.borrow().is_empty());
    assert_eq!(submitted.get(), 1);
    assert_eq!(selection(&core), DateSelection::Single(Some(date(2024, 5, 15))));
}

#[test]
fn a_month_is_chosen_by_its_year_and_its_name() {
    let (core, said, _) = core(dates(calendar(DateSelectionMode::Single)));
    let layout = core.layout.get();
    press(&core, layout.title());
    press(&core, layout.title());
    // The years are 2016 to 2027.
    press(&core, layout.choice(3));
    assert_eq!((shown(&core), core.runtime.page.get()), ((2019, 5), Page::Months));
    press(&core, layout.choice(1));
    assert_eq!((shown(&core), core.runtime.page.get()), ((2019, 2), Page::Days));
    assert!(said.borrow().is_empty());
    // February 2019 begins on a Friday.
    press(&core, layout.day(4));
    assert_eq!(selection(&core), DateSelection::Single(Some(date(2019, 2, 1))));
    assert_eq!(text(&core), "2019-02-01");
}

#[test]
fn a_month_chosen_with_the_keys_is_where_the_arrows_go_on() {
    let (core, ..) = core(dates(calendar(DateSelectionMode::Single)));
    core.set_part(Part::Title);
    keys(
        &core,
        &[
            NamedKey::Enter,
            NamedKey::ArrowDown,
            NamedKey::Enter,
            NamedKey::ArrowRight,
        ],
    );
    assert_eq!(selection(&core), DateSelection::Single(Some(date(2024, 8, 16))));
}

#[test]
fn nothing_past_the_bounds_can_be_gone_to() {
    let bounds = DateBounds::new(Some(date(2024, 5, 10)), Some(date(2024, 6, 20))).unwrap();
    let (core, said, _) = core(dates(
        Calendar::try_new(date(2024, 5, 15), bounds, DateSelectionMode::Single).unwrap(),
    ));
    let layout = core.layout.get();
    press(&core, layout.arrow(false));
    assert_eq!(shown(&core), (2024, 5));
    // The 9th of May is a Thursday, in the second row.
    press(&core, layout.day(10));
    press(&core, layout.title());
    press(&core, layout.choice(6));
    assert_eq!((shown(&core), core.runtime.page.get()), ((2024, 5), Page::Months));
    press(&core, layout.arrow(true));
    assert_eq!(shown(&core), (2024, 6));
    core.text_typed("2024-07-01");
    assert!(said.borrow().is_empty());
}

#[test]
fn a_range_is_seen_before_its_second_end_is_picked() {
    let (core, said, _) = core(dates(calendar(RANGE)));
    let layout = core.layout.get();
    let preview = |core: &MomentCore| core.previewed(&core.runtime.calendar.borrow());
    // May 2024 begins on a Wednesday, so the 13th is the first of the third row.
    press(&core, layout.day(14));
    assert_eq!(selection(&core), range(date(2024, 5, 13), None));
    assert_eq!(preview(&core), None);
    let hover = |index| {
        let rect = layout.day(index);
        core.hover(Some(Vec2d {
            x: rect.x + 1.0,
            y: rect.y + 1.0,
        }));
    };
    hover(16);
    assert_eq!(preview(&core), Some((date(2024, 5, 13), date(2024, 5, 15))));
    hover(12);
    assert_eq!(preview(&core), Some((date(2024, 5, 11), date(2024, 5, 13))));
    press(&core, layout.day(12));
    assert_eq!(selection(&core), range(date(2024, 5, 11), Some(date(2024, 5, 13))));
    assert_eq!(preview(&core), None);
    assert_eq!(said.borrow().len(), 2);
    assert_eq!(text(&core), "2024-05-11 – 2024-05-13");
}

#[test]
fn a_preset_is_taken_whole_and_one_that_does_not_fit_is_not() {
    let today = date(2024, 5, 15);
    let bounds = DateBounds::new(Some(date(2024, 5, 1)), None).unwrap();
    let mut panel = dates(Calendar::try_new(today, bounds, RANGE).unwrap());
    panel.presets = Rc::from([
        DatePreset::last_days("Last 7 days", today, 7),
        DatePreset::last_days("Last 30 days", today, 30),
        DatePreset::date("Today", today),
    ]);
    let (core, said, _) = core(panel);
    for index in [1, 2, 0, 0] {
        press(&core, core.layout.get().preset(index));
    }
    assert_eq!(
        *said.borrow(),
        [(range(date(2024, 5, 9), Some(today)), TimeOfDay::midnight())]
    );
}

#[test]
fn a_date_is_taken_as_it_is_typed_and_the_text_is_left_alone() {
    let (core, said, submitted) = core(dates(calendar(RANGE)));
    core.runtime.text.set_text("May 3 2024");
    core.text_typed("May 3 2024");
    core.submit();
    assert_eq!(submitted.get(), 0, "there is only one end");
    core.runtime.text.set_text("May 3 2024 to 2024-06-02");
    core.text_typed("May 3 2024 to 2024-06");
    core.text_typed("May 3 2024 to 2024-06-02");
    core.submit();
    assert_eq!(submitted.get(), 1);
    assert_eq!(said.borrow().len(), 2);
    assert_eq!(selection(&core), range(date(2024, 5, 3), Some(date(2024, 6, 2))));
    assert_eq!(text(&core), "May 3 2024 to 2024-06-02");
    assert_eq!(shown(&core), (2024, 6));
}

#[test]
fn the_first_column_is_pressed_as_it_is_shown() {
    let mut panel = dates(calendar(DateSelectionMode::Single));
    panel.locale = PickerLocale::new().first_weekday(Weekday::Sunday);
    let (core, ..) = core(panel);
    // The Sunday before the first of May 2024 is the 28th of April.
    press(&core, core.layout.get().day(0));
    assert_eq!(selection(&core), DateSelection::Single(Some(date(2024, 4, 28))));
}

/// From 09:30 on the 10th to 17:00 on the 12th.
fn within_three_days() -> (MomentPanel, DateTimeBounds) {
    let at = |day, time| DateTime::try_new(date(2024, 5, day), time, TimeZonePolicy::Utc).unwrap();
    let policy = DateTimePickerPolicy::try_new(
        TimeZonePolicy::Utc,
        Some(at(10, time(9, 30))),
        Some(at(12, time(17, 0))),
    )
    .unwrap();
    let mut picked = Calendar::try_new(date(2024, 5, 11), policy.date_bounds(), DateSelectionMode::Single).unwrap();
    picked.select(date(2024, 5, 11)).unwrap();
    let mut panel = dates(picked);
    panel.time = Some(time(8, 5));
    panel.policy = Some(policy);
    panel.use_24_hours = true;
    (panel, policy.bounds())
}

#[test]
fn a_date_that_is_allowed_at_another_time_is_picked_with_the_nearest() {
    let (core, said, _) = core(within_three_days().0);
    keys(&core, &[NamedKey::ArrowLeft]);
    assert_eq!(
        *said.borrow(),
        [(DateSelection::Single(Some(date(2024, 5, 10))), time(9, 30))]
    );
    // The `1` of 10 is before the bound, and the 5 minutes there were are not what the bound made of them.
    core.set_part(Part::Segment(TimeSegment::Hour));
    assert!(core.character('1') && core.character('0'));
    assert_eq!(core.runtime.time.get(), time(10, 30));
    assert_eq!(core.runtime.part.get(), Part::Segment(TimeSegment::Minute));
}

#[test]
fn the_stepper_steps_the_segment_that_has_the_keys_and_a_drag_the_one_it_is_on() {
    let mut panel = MomentPanel::new("Test", 208.0);
    panel.time = Some(time(9, 59));
    let (core, ..) = core(panel);
    let layout = core.layout.get();
    press(&core, layout.stepper(true));
    assert_eq!(core.runtime.time.get(), time(10, 59));
    press(&core, layout.segment(TimeSegment::Minute));
    press(&core, layout.stepper(true));
    assert_eq!(core.runtime.time.get(), time(10, 0));
    let rect = layout.segment(TimeSegment::Hour);
    let pointer = PointerInfo::mouse(
        Vec2d {
            x: rect.x + 1.0,
            y: rect.y + 1.0,
        },
        PointerButton::Primary,
    );
    let _ = core.press(&pointer, pointer.pos.x, pointer.pos.y);
    for (up, hour) in [(STEP * 3.5, 13), (-STEP, 9), (0.0, 10)] {
        let _ = core.drag_to(core.runtime.drag.get().unwrap(), pointer.pos.y - up);
        assert_eq!(core.runtime.time.get(), time(hour, 0));
    }
}

#[test]
fn tab_goes_through_the_parts_and_then_out_of_the_panel() {
    let mut panel = MomentPanel::new("Test", 208.0);
    panel.time = Some(time(9, 0));
    panel.seconds = false;
    let (core, ..) = core(panel);
    let (plain, shift) = (
        Modifiers::default(),
        Modifiers {
            shift: true,
            ..Modifiers::default()
        },
    );
    assert_eq!(core.runtime.part.get(), Part::Segment(TimeSegment::Hour));
    keys(&core, &[NamedKey::Tab, NamedKey::Tab]);
    assert_eq!(core.runtime.part.get(), Part::Segment(TimeSegment::Period));
    assert!(
        !core.key(&NamedKey::Tab, &plain).is_consumed(),
        "there is no other part, and no text"
    );
    assert!(core.key(&NamedKey::Tab, &shift).is_consumed());
    assert_eq!(core.runtime.part.get(), Part::Segment(TimeSegment::Minute));
}

#[test]
fn what_the_application_gives_back_does_not_move_the_panel_and_something_else_does() {
    let with = |day: Option<u8>| {
        let mut calendar = calendar(DateSelectionMode::Single);
        if let Some(day) = day {
            calendar.select(date(2024, 5, day)).unwrap();
        }
        dates(calendar)
    };
    let mut state = MomentPanelState::new(with(None));
    let _ = state.runtime.calendar.borrow_mut().select(date(2024, 5, 20));
    state
        .runtime
        .calendar
        .borrow_mut()
        .show_month(Month::try_new(2024, 9).unwrap());
    state.runtime.text.set_text("20 May 2024");
    let month = |state: &MomentPanelState| state.runtime.calendar.borrow().visible_month().month();
    for same in [None, Some(20)] {
        state.adopt(MomentPanelState::new(with(same)));
        assert_eq!(
            (month(&state), state.runtime.text.value().text().to_string()),
            (9, "20 May 2024".to_owned())
        );
    }
    state.adopt(MomentPanelState::new(with(Some(3))));
    assert_eq!(
        (month(&state), state.runtime.text.value().text().to_string()),
        (5, "2024-05-03".to_owned())
    );
}

fn context(width: f32) -> BuildContext<'static> {
    let canvas = aimer_canvas::FrameCanvas::new(Box::leak(Box::new(aimer_canvas::InnerCanvas::new())));
    let size = ResolvedSize { width, height: 600.0 };
    let mut ctx = BuildContext::new(
        canvas,
        size,
        2.0,
        Default::default(),
        Default::default(),
        WindowHandle::headless(Default::default(), 2.0),
        tokio::runtime::Handle::current(),
    );
    ctx.box_constraint = BoxConstraint {
        min_width: 0.0,
        min_height: 0.0,
        max_width: width,
        max_height: size.height,
    };
    ctx
}

#[tokio::test]
async fn a_panel_with_less_room_is_narrower_and_so_is_its_text() {
    let ctx = context(240.0);
    let core = core(dates(calendar(DateSelectionMode::Single))).0;
    let field = Some(MomentCore::field(&core).to_element(&ctx));
    let panel = MomentPanelElement {
        core,
        field,
        bounds: InteractionBounds::new(),
    };
    assert_eq!(panel.layout(&ctx).width, 240.0);
    let field = panel.field.as_ref().unwrap();
    let (rect, _) = panel
        .child_geometry_at(&ctx, field.as_ref(), 0)
        .expect("the text has a place");
    assert_eq!(rect.width, 240.0 - 2.0 * MomentLayout::PADDING);
    assert_eq!(field.computed_size(&panel.in_field(&ctx)).width, rect.width);
    assert!(
        panel.child_geometry_at(&ctx, &panel, 0).is_none(),
        "the panel itself is not moved"
    );
}

/// A wheel counts the pixels of the screen, of which there are two to one here.
#[tokio::test]
async fn a_scroll_goes_as_far_for_a_step_on_a_dense_screen() {
    let ctx = context(600.0);
    let mut panel = MomentPanel::new("Test", 208.0);
    panel.time = Some(time(9, 0));
    let core = core(panel).0;
    let element = MomentPanelElement {
        core: Rc::clone(&core),
        field: None,
        bounds: InteractionBounds::new(),
    };
    element.layout(&ctx);
    core.runtime.focused.set(true);
    core.runtime.hovered.set(Some(Spot::Segment(TimeSegment::Minute)));
    let _ = core.scroll(STEP * 2.0 * 3.0, ScrollDeltaKind::Pixel);
    let _ = core.scroll(STEP, ScrollDeltaKind::Pixel);
    assert_eq!(core.runtime.time.get(), time(9, 3));
}

/// A generator of the same numbers for the same seed.
struct Random(u64);

impl Random {
    fn below(&mut self, count: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((mixed ^ (mixed >> 31)) % count as u64) as usize
    }
}

/// Any order of presses, moves, keys and text, on the panel or past it, cut short or doubled, keeps what is picked within its
/// bounds, says each change once and as it is, and can be painted.
#[tokio::test]
async fn any_order_of_input_keeps_the_panel_within_its_bounds() {
    let names = [
        NamedKey::ArrowUp,
        NamedKey::ArrowDown,
        NamedKey::ArrowLeft,
        NamedKey::ArrowRight,
        NamedKey::PageUp,
        NamedKey::PageDown,
        NamedKey::Home,
        NamedKey::End,
        NamedKey::Enter,
        NamedKey::Tab,
    ];
    let typed = [
        "2024-05-10",
        "2024-05-13",
        "12 May 2024",
        "2024-05-11 to 2024-05-10",
        "2024-05",
        "",
    ];
    for seed in 0..12_u64 {
        let mut random = Random(seed);
        let ctx = context(if seed % 3 == 0 { 230.0 } else { 600.0 });
        let is_range = seed % 2 == 1;
        let (mut panel, bounds) = within_three_days();
        panel.time = Some(time(12, 0));
        panel.use_24_hours = seed % 4 < 2;
        if is_range {
            let dates = panel.policy.unwrap().date_bounds();
            panel.calendar = Some(
                Calendar::try_new(date(2024, 5, 11), dates, RANGE)
                    .unwrap()
                    .with_disabled_dates([date(2024, 5, 11)]),
            );
            panel.presets = Rc::from([
                DatePreset::last_days("Three", date(2024, 5, 12), 3),
                DatePreset::date("Not a range", date(2024, 5, 12)),
            ]);
        }
        let core = core(panel);
        let (core, said) = (core.0, core.1);
        let field = Some(MomentCore::field(&core).to_element(&ctx));
        let element = Element::boxed(MomentPanelElement {
            core: Rc::clone(&core),
            field,
            bounds: InteractionBounds::new(),
        });
        element.layout(&ctx);
        element.update(&ctx);
        let mut dispatcher = EventDispatcher::new();
        for step in 0..400 {
            let before = (selection(&core), core.runtime.time.get(), said.borrow().len());
            let at = Vec2d {
                x: random.below(320) as f32 - 20.0,
                y: random.below(380) as f32 - 20.0,
            };
            let modifiers = Modifiers {
                shift: random.below(4) == 0,
                ctrl: random.below(8) == 0,
                ..Modifiers::default()
            };
            let pointer = PointerInfo::mouse(at, PointerButton::Primary);
            let event = match random.below(11) {
                0..=2 => ElementEvent::PointerDown(pointer),
                3 => ElementEvent::PointerUp(pointer),
                4 => ElementEvent::PointerMove(pointer),
                5 => ElementEvent::Cancel,
                6 | 7 => ElementEvent::KeyInput {
                    key: names[random.below(names.len())].clone(),
                    action: KeyAction::Pressed,
                    modifiers,
                },
                8 => ElementEvent::CharInput {
                    ch: b"0123456789 :ap"[random.below(14)] as char,
                    action: KeyAction::Pressed,
                    modifiers,
                },
                9 => ElementEvent::Scroll {
                    delta: Vec2d {
                        x: 0.0,
                        y: random.below(100) as f32 - 50.0,
                    },
                    phase: aimer_events::element::TouchPhase::Moved,
                    kind: ScrollDeltaKind::Pixel,
                    is_direct_manipulation: false,
                },
                _ => {
                    core.text_typed(typed[random.below(typed.len())]);
                    ElementEvent::PointerExited(PointerSource::Mouse, 0)
                }
            };
            let _ = dispatcher.dispatch(element.as_ref(), at, &event);

            let told = said.borrow();
            let now = (selection(&core), core.runtime.time.get());
            let place = format!("seed {seed}, step {step}, {event:?}");
            if now != (before.0, before.1) {
                assert_eq!(told.last(), Some(&now), "{place}");
            } else {
                assert_eq!(told.len(), before.2, "nothing changed at {place}");
            }
            let calendar = core.runtime.calendar.borrow();
            assert_eq!(calendar.checked_selection(now.0), Ok(now.0), "{place}");
            assert!(
                !calendar.is_date_disabled(calendar.focused_date()) || is_range,
                "{place}"
            );
            assert_eq!(
                calendar.nearest_month(calendar.visible_month()),
                calendar.visible_month(),
                "{place}"
            );
            if let DateSelection::Single(Some(date)) = now.0 {
                assert!(
                    bounds.contains(DateTime::try_new(date, now.1, TimeZonePolicy::Utc).unwrap()),
                    "{place}"
                );
            }
            assert!(core.parts().any(|part| part == core.runtime.part.get()), "{place}");
            drop(calendar);
            if step % 20 == 0 {
                element.update(&ctx);
                let lists = aimer_widget::testing::record_retained_paint(element.as_ref(), &ctx);
                assert!(!aimer_widget::testing::all_commands(&lists).is_empty(), "{place}");
            }
        }
    }
}
