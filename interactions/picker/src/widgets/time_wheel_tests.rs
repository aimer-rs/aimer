use std::time::Duration;

use aimer_attribute::BoxConstraint;
use aimer_cupid::draw_cmd::DrawCommand;
use aimer_events::element::{ScrollDeltaKind, TouchPhase};
use aimer_events::pointer::PointerSource;
use aimer_widget::EventDispatcher;
use aimer_widget::base::WindowHandle;

use super::*;

const FRAME: Duration = Duration::from_millis(16);

fn time(hour: u8, minute: u8, second: u8) -> TimeOfDay {
    TimeOfDay::try_new(hour, minute, second, 0).unwrap()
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

/// A wheel that is laid out, the time, and what it said.
struct Wheel {
    element: TimeWheelElement,
    ctx: BuildContext<'static>,
    now: AnimInstant,
    said: Rc<RefCell<Vec<TimeOfDay>>>,
    submitted: Rc<Cell<usize>>,
}

impl Wheel {
    fn new(at: TimeOfDay, set_up: impl FnOnce(&mut WheelModel)) -> Self {
        let (said, submitted) = (Rc::<RefCell<Vec<_>>>::default(), Rc::new(Cell::new(0)));
        let (seen, counted) = (Rc::clone(&said), Rc::clone(&submitted));
        let mut model = WheelModel::new(240.0);
        model.time = at;
        model.on_change = Some(Rc::new(move |time| seen.borrow_mut().push(time)));
        model.on_submit = Some(Rc::new(move || counted.set(counted.get() + 1)));
        set_up(&mut model);
        let state = WheelState::create(model);
        let raw = RawTimeWheel {
            runtime: state.runtime,
            model: state.model,
            tokens: ThemeTokens::light(),
        };
        let element = TimeWheelElement {
            core: raw.into_core(),
            bounds: InteractionBounds::new(),
            painted: Cell::new(None),
        };
        let ctx = context(600.0);
        element.layout(&ctx);
        element.core.runtime.focused.set(true);
        Self {
            element,
            ctx,
            now: AnimInstant::now(),
            said,
            submitted,
        }
    }

    fn send(&self, event: &ElementEvent) -> EventResult {
        self.element.event(event, self.now)
    }

    /// A pointer on the drum of `segment`, `y` under the middle.
    fn at(&self, segment: TimeSegment, y: f32) -> PointerInfo {
        let core = &self.element.core;
        let place = core.model.segments().position(|other| other == segment).unwrap();
        let (left, width) = core.layout.get().drum(place);
        PointerInfo::mouse(
            Vec2d {
                x: left + width / 2.0,
                y: WheelLayout::MIDDLE + y,
            },
            PointerButton::Primary,
        )
    }

    /// Moves a finger that is down over `ys`, one of them in a frame.
    fn drag(&mut self, segment: TimeSegment, ys: &[f32]) {
        for &y in ys {
            self.now += FRAME;
            let _ = self.send(&ElementEvent::PointerMove(self.at(segment, y)));
        }
    }

    fn down(&self, segment: TimeSegment, y: f32) {
        assert!(self.send(&ElementEvent::PointerDown(self.at(segment, y))).is_consumed());
    }

    fn up(&self, segment: TimeSegment, y: f32) {
        let _ = self.send(&ElementEvent::PointerUp(self.at(segment, y)));
    }

    fn frame(&mut self) -> bool {
        self.now += FRAME;
        self.element.core.runtime.tick(self.now, false)
    }

    fn rest(&mut self) {
        for _ in 0..400 {
            if !self.frame() {
                return;
            }
        }
        panic!("the wheel never rests");
    }

    fn key(&self, key: NamedKey) {
        let modifiers = Modifiers::default();
        let _ = self.send(&ElementEvent::KeyInput {
            key,
            action: KeyAction::Pressed,
            modifiers,
        });
    }

    fn type_text(&self, text: &str) {
        let _ = self.send(&ElementEvent::TextInput {
            text: text.into(),
            action: KeyAction::Pressed,
            modifiers: Modifiers::default(),
        });
    }

    fn time(&self) -> TimeOfDay {
        self.element.core.runtime.time.get()
    }

    fn turned(&self, segment: TimeSegment) -> f32 {
        self.element.core.runtime.drums.borrow()[index(segment)].at()
    }

    /// The rows that are painted, with how far from the middle they are.
    fn rows(&self) -> Vec<(String, f32)> {
        let lists = aimer_widget::testing::record_retained_paint(&self.element, &self.ctx);
        aimer_widget::testing::all_commands(&lists)
            .iter()
            .filter_map(|command| match command {
                DrawCommand::DrawText { text, position, .. } => {
                    Some((text.to_string(), position.y - WheelLayout::MIDDLE))
                }
                _ => None,
            })
            .collect()
    }
}

#[tokio::test]
async fn a_drum_follows_the_finger_and_says_each_time_in_the_band() {
    let mut wheel = Wheel::new(time(9, 30, 0), |_| {});
    let row = WheelLayout::ROW;
    wheel.down(TimeSegment::Minute, 0.0);
    // The first few pixels are what a press may shake.
    wheel.drag(TimeSegment::Minute, &[-2.0, -5.0, -5.0 - row * 0.4]);
    assert_eq!(wheel.time(), time(9, 30, 0));
    assert!(
        (wheel.turned(TimeSegment::Minute) - 30.4).abs() < 1e-3,
        "{}",
        wheel.turned(TimeSegment::Minute)
    );
    wheel.drag(TimeSegment::Minute, &[-5.0 - row, -5.0 - row * 2.0]);
    assert_eq!(wheel.said.borrow().as_slice(), &[time(9, 31, 0), time(9, 32, 0)]);
    // It rested before it was let go, so it is not thrown.
    wheel.now += Duration::from_millis(200);
    wheel.up(TimeSegment::Minute, -5.0 - row * 2.0);
    wheel.rest();
    assert_eq!(wheel.turned(TimeSegment::Minute), 32.0);
    assert_eq!(wheel.said.borrow().len(), 2);
}

#[tokio::test]
async fn a_thrown_drum_says_at_once_where_it_will_rest() {
    let mut wheel = Wheel::new(time(9, 30, 0), |_| {});
    wheel.down(TimeSegment::Minute, 40.0);
    wheel.drag(TimeSegment::Minute, &[30.0, 10.0, -10.0, -30.0]);
    wheel.up(TimeSegment::Minute, -30.0);
    let thrown = wheel.time();
    assert!(thrown.minute() > 38, "it goes on: {thrown:?}");
    assert!(wheel.turned(TimeSegment::Minute) < 33.0, "and is not there yet");
    let said = wheel.said.borrow().len();
    wheel.rest();
    assert_eq!(wheel.turned(TimeSegment::Minute), f32::from(thrown.minute()));
    assert_eq!(
        (wheel.time(), wheel.said.borrow().len()),
        (thrown, said),
        "nothing is said on the way"
    );
}

#[tokio::test]
async fn a_press_goes_to_the_row_under_it_and_stops_a_drum_that_turns() {
    let mut wheel = Wheel::new(time(9, 30, 0), |_| {});
    let (second_row, _) = WheelLayout::row(2.0).unwrap();
    wheel.down(TimeSegment::Minute, second_row);
    wheel.up(TimeSegment::Minute, second_row);
    assert_eq!(wheel.time(), time(9, 32, 0));
    wheel.rest();

    wheel.down(TimeSegment::Minute, 40.0);
    wheel.drag(TimeSegment::Minute, &[20.0, 0.0, -20.0]);
    wheel.up(TimeSegment::Minute, -20.0);
    let goal = wheel.time();
    for _ in 0..6 {
        wheel.frame();
    }
    wheel.down(TimeSegment::Minute, second_row);
    let caught = wheel.time();
    assert_ne!(caught, goal, "it is stopped on the way");
    wheel.up(TimeSegment::Minute, second_row);
    wheel.rest();
    assert_eq!(wheel.time(), caught, "and the press does no more than that");
    assert_eq!(wheel.turned(TimeSegment::Minute), f32::from(caught.minute()));
}

#[tokio::test]
async fn the_half_of_the_day_follows_the_hours_past_noon_and_the_hours_do_not_turn_with_it() {
    let mut wheel = Wheel::new(time(11, 30, 0), |_| {});
    wheel.key(NamedKey::ArrowDown);
    assert_eq!(wheel.time(), time(12, 30, 0));
    wheel.rest();
    assert_eq!(wheel.turned(TimeSegment::Period), 1.0);

    // Back to the morning with the other drum: the hour that is seen stays.
    let shown = |wheel: &Wheel| crate::locale::hour_of_12(wheel.turned(TimeSegment::Hour) as u8);
    let before = shown(&wheel);
    wheel.down(TimeSegment::Period, -30.0);
    wheel.up(TimeSegment::Period, -30.0);
    assert_eq!(wheel.time(), time(0, 30, 0));
    assert_eq!(shown(&wheel), before);
    assert!(!wheel.element.core.runtime.drums.borrow()[index(TimeSegment::Hour)].is_moving());
    // And over midnight.
    wheel.element.core.set_part(TimeSegment::Hour);
    wheel.key(NamedKey::ArrowUp);
    assert_eq!(wheel.time(), time(23, 30, 0));
}

#[tokio::test]
async fn the_keys_turn_type_and_submit() {
    let mut wheel = Wheel::new(time(9, 30, 0), |_| {});
    wheel.key(NamedKey::ArrowUp);
    assert_eq!(wheel.time(), time(8, 30, 0), "the row above is the one before");
    wheel.type_text("0545p");
    assert_eq!(wheel.time(), time(17, 45, 0));
    // Return right after it, with the drums still on their way.
    wheel.key(NamedKey::Enter);
    assert_eq!(
        (wheel.submitted.get(), wheel.said.borrow().last().copied()),
        (1, Some(time(17, 45, 0)))
    );
    wheel.rest();
    assert_eq!(
        (wheel.turned(TimeSegment::Hour), wheel.turned(TimeSegment::Minute)),
        (17.0, 45.0)
    );
    // Tab leaves it from the last drum.
    let tab = ElementEvent::KeyInput {
        key: NamedKey::Tab,
        action: KeyAction::Pressed,
        modifiers: Modifiers::default(),
    };
    assert_eq!(wheel.element.core.runtime.part.get(), TimeSegment::Period);
    assert!(!wheel.send(&tab).is_consumed());
}

#[tokio::test]
async fn a_scroll_turns_the_drum_under_the_pointer_of_a_wheel_that_has_the_focus() {
    let mut wheel = Wheel::new(time(9, 30, 0), |_| {});
    let scroll = |y: f32, kind| ElementEvent::Scroll {
        delta: Vec2d { x: 0.0, y },
        phase: TouchPhase::Moved,
        kind,
        is_direct_manipulation: false,
    };
    let _ = wheel.send(&ElementEvent::PointerMove(wheel.at(TimeSegment::Minute, 0.0)));
    // Two pixels of the screen are one of the wheel.
    let _ = wheel.send(&scroll(-2.0 * WheelLayout::ROW * 1.4, ScrollDeltaKind::Pixel));
    assert_eq!(wheel.time(), time(9, 31, 0));
    wheel.rest();
    assert_eq!(wheel.turned(TimeSegment::Minute), 31.0);
    // A notch of a mouse wheel is spread over some frames, and goes as far as it is long: less than two rows here.
    for part in [4.0, 12.0, 20.0, 24.0, 14.0] {
        let _ = wheel.send(&scroll(part * 1.5, ScrollDeltaKind::Line));
        let _ = wheel.frame();
    }
    wheel.rest();
    assert_eq!(wheel.time(), time(9, 29, 0));
    wheel.element.core.runtime.focused.set(false);
    assert!(
        !wheel.send(&scroll(3.0, ScrollDeltaKind::Line)).is_consumed(),
        "the page is scrolled"
    );
}

#[tokio::test]
async fn seconds_that_are_not_shown_are_not_kept_once_a_time_is_picked() {
    let wheel = Wheel::new(time(9, 30, 17), |_| {});
    wheel.down(TimeSegment::Minute, 0.0);
    wheel.up(TimeSegment::Minute, 0.0);
    assert!(
        wheel.said.borrow().is_empty(),
        "a press on the row in front picks nothing"
    );
    wheel.key(NamedKey::ArrowDown);
    assert_eq!(wheel.said.borrow().as_slice(), &[time(9, 31, 0)]);
    let wheel = Wheel::new(time(9, 30, 17), |model| model.seconds = true);
    wheel.key(NamedKey::ArrowDown);
    assert_eq!(wheel.said.borrow().as_slice(), &[time(10, 30, 17)]);
}

#[tokio::test]
async fn a_time_from_outside_turns_the_wheel_and_one_it_gave_does_not_stop_it() {
    let mut wheel = Wheel::new(time(1, 30, 0), |_| {});
    let runtime = Rc::clone(&wheel.element.core.runtime);
    let mut state = WheelState {
        model: wheel.element.core.model.clone(),
        runtime: Rc::clone(&runtime),
    };
    let mut give = |time| {
        let mut model = WheelModel::new(240.0);
        model.time = time;
        state.adopt_config_from(WheelState::create(model));
    };
    wheel.key(NamedKey::ArrowDown);
    let _ = wheel.frame();
    let _ = wheel.frame();
    let on_its_way = wheel.turned(TimeSegment::Hour);
    give(time(2, 30, 0));
    assert_eq!(wheel.turned(TimeSegment::Hour), on_its_way);
    wheel.rest();
    // The same hour after noon is the same row.
    give(time(14, 35, 0));
    assert!(!runtime.drums.borrow()[index(TimeSegment::Hour)].is_moving());
    wheel.rest();
    assert_eq!(
        (
            wheel.turned(TimeSegment::Hour),
            wheel.turned(TimeSegment::Minute),
            wheel.turned(TimeSegment::Period)
        ),
        (14.0, 35.0, 1.0)
    );
    assert_eq!(
        wheel.said.borrow().as_slice(),
        &[time(2, 30, 0)],
        "what comes from outside is not said"
    );
}

/// Frames until the wheel rests, and in how many of them a row is felt.
fn ticks(wheel: &mut Wheel) -> usize {
    let mut ticks = 0;
    loop {
        let is_moving = wheel.frame();
        ticks += usize::from(wheel.element.core.is_felt());
        if !is_moving {
            return ticks;
        }
    }
}

#[tokio::test]
async fn each_row_that_comes_to_the_band_is_felt_once() {
    let mut wheel = Wheel::new(time(11, 58, 0), |_| {});
    assert_eq!(ticks(&mut wheel), 0);
    wheel.down(TimeSegment::Minute, 0.0);
    for (y, felt) in [
        (-5.0, false),
        (-10.0, false),
        (-30.0, true),
        (-35.0, false),
        (-10.0, true),
    ] {
        wheel.drag(TimeSegment::Minute, &[y]);
        assert_eq!(ticks(&mut wheel), usize::from(felt), "{y}");
    }
    wheel.now += Duration::from_millis(200);
    wheel.up(TimeSegment::Minute, -10.0);
    assert_eq!(ticks(&mut wheel), 0, "it goes back to the row it is on");

    // Over the end, where the rows are counted from the first again.
    wheel.element.core.set_part(TimeSegment::Minute);
    for _ in 0..3 {
        wheel.key(NamedKey::ArrowDown);
        assert_eq!(ticks(&mut wheel), 1);
    }
    assert_eq!(wheel.time(), time(11, 1, 0));

    // The other half of the day is one tick, and none of the hours, which are not seen to turn.
    wheel.element.core.set_part(TimeSegment::Period);
    wheel.key(NamedKey::ArrowDown);
    assert_eq!(ticks(&mut wheel), 1);
    // There is no third.
    wheel.key(NamedKey::ArrowDown);
    assert_eq!(ticks(&mut wheel), 0);
}

#[tokio::test]
async fn a_thrown_drum_is_felt_on_its_way_and_one_that_is_set_is_not() {
    let mut wheel = Wheel::new(time(9, 30, 0), |model| model.use_24_hours = true);
    wheel.element.core.turn(TimeSegment::Minute, |drum| drum.release(40.0));
    let felt = ticks(&mut wheel);
    assert!(
        (8..=12).contains(&felt),
        "12 rows, of which the first may share a frame: {felt}"
    );

    let runtime = Rc::clone(&wheel.element.core.runtime);
    let mut state = WheelState {
        model: wheel.element.core.model.clone(),
        runtime,
    };
    let mut model = wheel.element.core.model.clone();
    model.time = time(17, 5, 0);
    state.adopt_config_from(WheelState::create(model));
    assert_eq!(ticks(&mut wheel), 0);
    assert_eq!(wheel.turned(TimeSegment::Hour), 17.0);
}

/// The hours are those of the day, from `00` to `23` and around, and there is no half of it to pick.
#[tokio::test]
async fn a_24_hour_wheel_has_every_hour_of_the_day_and_no_halves() {
    let mut wheel = Wheel::new(time(22, 30, 0), |model| model.use_24_hours = true);
    let rows = wheel.rows();
    let has = |text: &str| rows.iter().any(|(row, _)| row == text);
    assert!(["20", "22", "23", "00", "01"].into_iter().all(has), "{rows:?}");
    assert!(!has("AM") && !has("PM") && !has("10"));
    wheel.key(NamedKey::ArrowDown);
    wheel.key(NamedKey::ArrowDown);
    assert_eq!(wheel.time(), time(0, 30, 0));
    wheel.type_text("1745");
    assert_eq!(wheel.time(), time(17, 45, 0));
    wheel.rest();
    assert_eq!(wheel.turned(TimeSegment::Hour), 17.0);
}

#[tokio::test]
async fn the_time_is_painted_in_the_band_and_nothing_past_the_edge() {
    let wheel = Wheel::new(time(13, 58, 0), |_| {});
    let rows = wheel.rows();
    let in_band: Vec<_> = rows
        .iter()
        .filter(|(_, y)| (0.0..WheelLayout::ROW / 2.0).contains(y))
        .map(|(text, _)| text.as_str())
        .collect();
    assert_eq!(in_band, ["1", "58", "PM"]);
    assert!(
        rows.iter().any(|(text, _)| text == "00"),
        "the first minute comes after the last"
    );
    assert_eq!(
        rows.iter().filter(|(text, _)| text == "AM").count(),
        1,
        "there are only two halves of the day"
    );
    assert!(rows.iter().all(|(_, y)| y.abs() < WheelLayout::MIDDLE), "{rows:?}");
    // It is painted again only when something is seen of a change.
    assert!(!wheel.element.paint_needs_recording(&wheel.ctx));
    wheel.key(NamedKey::Tab);
    assert!(
        wheel.element.paint_needs_recording(&wheel.ctx),
        "the ring is on another drum"
    );
}

#[tokio::test]
async fn a_wheel_with_less_room_is_narrower() {
    let wheel = Wheel::new(time(9, 30, 0), |model| model.seconds = true);
    assert_eq!(wheel.element.layout(&context(200.0)).width, 200.0);
    let layout = wheel.element.core.layout.get();
    let (last, width) = layout.drum(3);
    assert!(layout.drum(0).0 >= WheelLayout::PADDING && last + width <= 200.0 - WheelLayout::PADDING + 1e-3);
    for (x, drum) in [(-50.0, 0), (0.0, 0), (last + 1.0, 3), (199.0, 3), (500.0, 3)] {
        assert_eq!(layout.drum_at(x), drum, "{x}");
    }
}

/// A generator of the same numbers for the same seed.
struct Random(u64);

impl Random {
    fn below(&mut self, count: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mixed = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        ((mixed ^ (mixed >> 27)) % count as u64) as usize
    }
}

/// Any order of fingers, keys, scrolls, frames and times from outside keeps the drums, the time and what was said the same.
#[tokio::test]
async fn any_order_of_input_leaves_the_wheel_on_the_time_it_said() {
    let names = [
        NamedKey::ArrowUp,
        NamedKey::ArrowDown,
        NamedKey::ArrowLeft,
        NamedKey::ArrowRight,
        NamedKey::Home,
        NamedKey::End,
        NamedKey::Tab,
        NamedKey::Enter,
    ];
    for seed in 0..24_u64 {
        let mut random = Random(seed);
        let mut wheel = Wheel::new(time(11, 59, 58), |model| {
            model.use_24_hours = seed % 2 == 0;
            model.seconds = seed % 3 == 0;
        });
        let runtime = Rc::clone(&wheel.element.core.runtime);
        // The same wheel as an application has it, for the dispatcher to know it again.
        let core = &wheel.element.core;
        let raw = RawTimeWheel {
            runtime: Rc::clone(&runtime),
            model: core.model.clone(),
            tokens: core.tokens,
        };
        let mounted = raw.to_element(&wheel.ctx);
        mounted.layout(&wheel.ctx);
        let mut dispatcher = EventDispatcher::new();
        for step in 0..500 {
            let (before, told) = (wheel.time(), wheel.said.borrow().len());
            let at = Vec2d {
                x: random.below(280) as f32 - 20.0,
                y: random.below(240) as f32 - 20.0,
            };
            let mut pointer = PointerInfo::mouse(at, PointerButton::Primary);
            if random.below(4) == 0 {
                (pointer.source, pointer.id) = (PointerSource::Touch, 1 + random.below(2) as u64);
            }
            let modifiers = Modifiers {
                shift: random.below(4) == 0,
                ..Modifiers::default()
            };
            let event = match random.below(12) {
                0 | 1 => ElementEvent::PointerDown(pointer),
                2..=4 => ElementEvent::PointerMove(pointer),
                5 => ElementEvent::PointerUp(pointer),
                6 if random.below(4) == 0 => ElementEvent::Cancel,
                6 | 7 => ElementEvent::KeyInput {
                    key: names[random.below(names.len())].clone(),
                    action: KeyAction::Pressed,
                    modifiers,
                },
                8 => ElementEvent::CharInput {
                    ch: b"0123456789:ap"[random.below(13)] as char,
                    action: KeyAction::Pressed,
                    modifiers,
                },
                9 => ElementEvent::Scroll {
                    delta: Vec2d {
                        x: 0.0,
                        y: random.below(300) as f32 - 150.0,
                    },
                    phase: TouchPhase::Moved,
                    kind: if random.below(3) == 0 {
                        ScrollDeltaKind::Line
                    } else {
                        ScrollDeltaKind::Pixel
                    },
                    is_direct_manipulation: false,
                },
                10 => ElementEvent::PointerExited(PointerSource::Mouse, 0),
                _ => ElementEvent::FocusGained,
            };
            // Some through the dispatcher, which keeps captures, and some to the element, at a time of the test.
            let _ = if step % 2 == 0 {
                dispatcher.dispatch(mounted.as_ref(), at, &event)
            } else {
                wheel.send(&event)
            };
            for _ in 0..random.below(4) {
                wheel.frame();
            }
            let place = format!("seed {seed}, step {step}, {event:?}");
            let now = wheel.time();
            let said = wheel.said.borrow();
            if now == before {
                assert_eq!(said.len(), told, "nothing changed at {place}");
            } else {
                assert_eq!(said.last(), Some(&now), "{place}");
            }
            drop(said);
            let drums = *runtime.drums.borrow();
            let rows = drums.map(|drum| drum.row());
            assert_eq!((rows[0], rows[1]), (now.hour(), now.minute()), "{place}");
            assert_eq!(rows[2], now.second(), "{place}");
            if !drums[3].is_held() {
                assert_eq!(rows[3] == 1, now.hour() >= 12, "{place}");
            }
            assert!(
                wheel
                    .element
                    .core
                    .model
                    .segments()
                    .any(|part| part == runtime.part.get()),
                "{place}"
            );
            if step % 50 == 0 {
                assert!(!wheel.rows().is_empty(), "{place}");
            }
        }
        let _ = wheel.send(&ElementEvent::Cancel);
        let ended = wheel.time();
        wheel.rest();
        assert_eq!(wheel.time(), ended, "seed {seed}");
        assert_eq!(
            wheel.turned(TimeSegment::Minute),
            f32::from(ended.minute()),
            "seed {seed}"
        );
    }
}
