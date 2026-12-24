//! A request for the widget tree is answered by the next frame, which an idle
//! app draws because of it.

use std::cell::RefCell;
use std::rc::Rc;

use aimer_attribute::Dimension;
use aimer_container::Container;
use aimer_events::element::ElementEvent;
use aimer_events::pointer::PointerInfo;
use aimer_flex::{BoxAlignment, Row};
use aimer_platform::inspect;
use aimer_style::TextAlign;
use aimer_text::Text;
use aimer_widget::StateUpdater;

use super::*;

#[test]
fn an_idle_app_answers_with_its_tree_and_where_each_element_is() {
    let widget = SizedBox::new()
        .width(200.0)
        .height(100.0)
        .color(Color::Rgb(200, 30, 30));
    let mut app = AimerApp::start_headless_with(
        widget,
        HeadlessOptions {
            size: PhysicalSize::new(400, 300),
            scale_factor: 1.0,
        },
    );
    app.render_frame();
    assert!(!app.take_redraw_request(), "premise: an idle app asks for nothing");

    let reply = inspect::request();
    app.send_user_event(AimerNativePlatformEvent::InspectRequested);
    assert!(app.take_redraw_request(), "the request is a reason to draw");
    assert!(reply.try_recv().is_err(), "nothing is answered before the frame");

    app.render_frame();
    let tree = reply.try_recv().expect("answered by the frame").expect("a tree");
    assert!(!tree.nodes.is_empty());
    let sized = tree
        .nodes
        .iter()
        .find(|node| node.name == "SizedBox")
        .unwrap_or_else(|| panic!("no SizedBox in\n{}", tree.outline(Default::default())));
    let bounds = sized.bounds.expect("a drawn box has a rectangle");
    assert_eq!((bounds.width, bounds.height), (200.0, 100.0));
    assert!(sized.id.is_some());
}

/// The inspection state is process-wide and `cargo test` shares a process.
static SERIAL: Mutex<()> = Mutex::new(());

/// Says an inspector is connected, until the test ends, pass or fail.
struct Watched(#[allow(dead_code)] std::sync::MutexGuard<'static, ()>);

impl Watched {
    fn start() -> Self {
        let serial = SERIAL.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        inspect::set_watched(true);
        Self(serial)
    }
}

impl Drop for Watched {
    fn drop(&mut self) {
        inspect::set_watched(false);
    }
}

fn red_box() -> (HeadlessAimerApp<impl Widget + 'static>, u64) {
    let widget = SizedBox::new()
        .width(200.0)
        .height(100.0)
        .color(Color::Rgb(200, 30, 30));
    let mut app = AimerApp::start_headless_with(
        widget,
        HeadlessOptions {
            size: PhysicalSize::new(400, 300),
            scale_factor: 1.0,
        },
    );
    app.render_frame();
    let reply = inspect::request();
    redraw(&mut app);
    let tree = reply.try_recv().expect("answered").expect("a tree");
    let id = tree
        .nodes
        .iter()
        .find(|node| node.name == "SizedBox")
        .and_then(|node| node.id)
        .expect("the box");
    (app, id)
}

/// The frame the app draws when an inspector asks it for one.
fn redraw<W: Widget + 'static>(app: &mut HeadlessAimerApp<W>) {
    app.send_user_event(AimerNativePlatformEvent::InspectRequested);
    app.render_frame();
}

#[test]
fn frames_are_timed_only_while_an_inspector_wants_them() {
    use aimer_platform::frames;
    let _watched = Watched::start();
    let (mut app, _) = red_box();
    redraw(&mut app);
    assert!(frames::since(None).frames.is_empty(), "nobody asked");

    frames::set_recording(true);
    redraw(&mut app);
    redraw(&mut app);
    let timed = frames::since(None).frames;
    assert_eq!(timed.len(), 2);
    assert_eq!(timed[1].index, timed[0].index + 1);
    assert!(timed.iter().all(|frame| !frame.total().is_zero()));
    assert_eq!(timed[1].builds, 0, "nothing changed, so nothing was built");

    inspect::set_watched(false);
    assert!(!frames::is_recording(), "the inspector left");
}

#[test]
fn a_watched_app_says_what_it_runs_on() {
    let _watched = Watched::start();
    let (mut app, _) = red_box();
    redraw(&mut app);
    assert!(aimer_platform::vitals::said().heap.is_some_and(|heap| heap > 0));
    let facts = aimer_platform::vitals::said().facts;
    let names: Vec<_> = facts.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["Renderer", "Window", "Scale"]);
}

/// The text of every painted label.
fn labels<W: Widget + 'static>(app: &HeadlessAimerApp<W>) -> Vec<String> {
    app.app
        .render_tree()
        .render_all()
        .iter()
        .filter_map(|operation| match operation {
            aimer_cupid::draw_cmd::RenderOp::Draw(item) => Some(item.snapshot().commands.to_vec()),
            _ => None,
        })
        .flatten()
        .filter_map(|command| match command {
            aimer_cupid::draw_cmd::DrawCommand::DrawText { text, .. } => Some(text.to_string()),
            _ => None,
        })
        .collect()
}

fn pointer(at: (f32, f32)) -> PointerInfo {
    PointerInfo::mouse(
        Vec2d { x: at.0, y: at.1 },
        aimer_events::pointer::PointerButton::Primary,
    )
}

fn inject<W: Widget + 'static>(app: &mut HeadlessAimerApp<W>, event: ElementEvent) {
    app.send_user_event(AimerNativePlatformEvent::NativeInput {
        event,
        modifiers: Default::default(),
    });
    app.render_frame();
}

fn click<W: Widget + 'static>(app: &mut HeadlessAimerApp<W>, at: (f32, f32)) {
    inject(app, ElementEvent::PointerMove(pointer(at)));
    inject(app, ElementEvent::PointerDown(pointer(at)));
    inject(app, ElementEvent::PointerUp(pointer(at)));
}

#[test]
fn a_highlighted_element_gets_a_box_with_its_name_and_size() {
    let _watched = Watched::start();
    let (mut app, id) = red_box();
    assert!(labels(&app).is_empty());

    inspect::set_highlight(Some(id));
    redraw(&mut app);
    assert_eq!(labels(&app), ["SizedBox  200 × 100"]);

    inspect::set_highlight(None);
    redraw(&mut app);
    assert!(labels(&app).is_empty());
}

#[test]
fn a_press_while_picking_chooses_what_is_under_it() {
    let _watched = Watched::start();
    let (mut app, _) = red_box();
    let picks = inspect::status().picks;

    inject(&mut app, ElementEvent::PointerMove(pointer((50.0, 40.0))));
    let hovered = inspect::hover().expect("what is under the mouse is shown");

    click(&mut app, (50.0, 40.0));
    let status = inspect::status();
    assert_eq!(
        (status.picks, status.picked, status.picking),
        (picks + 1, Some(hovered), true)
    );
    assert_eq!(inspect::highlight(), Some(hovered));
    let reply = inspect::request();
    redraw(&mut app);
    let tree = reply.try_recv().expect("answered").expect("a tree");
    let bounds = tree
        .nodes
        .iter()
        .find(|node| node.id == status.picked)
        .and_then(|node| node.bounds);
    assert_eq!(bounds.map(|b| (b.width, b.height)), Some((200.0, 100.0)));
}

#[test]
fn a_connected_inspector_takes_the_apps_clicks_until_told_not_to() {
    let _watched = Watched::start();
    let (mut app, events) = super::injected_input::start();

    click(&mut app, (20.0, 30.0));
    click(&mut app, (20.0, 30.0));
    let touch = PointerInfo::touch(Vec2d { x: 20.0, y: 30.0 }, 1);
    inject(&mut app, ElementEvent::PointerDown(touch));
    inject(&mut app, ElementEvent::PointerUp(touch));
    assert!(events.lock().unwrap().is_empty(), "{:?}", events.lock().unwrap());

    inspect::set_picking(false);
    click(&mut app, (20.0, 30.0));
    assert!(
        events
            .lock()
            .unwrap()
            .iter()
            .any(|event| matches!(event, ElementEvent::PointerUp(_)))
    );
}

#[test]
fn nothing_in_the_app_is_hovered_while_picking() {
    let _watched = Watched::start();
    let (mut app, _) = red_box();
    inject(&mut app, ElementEvent::PointerMove(pointer((50.0, 40.0))));
    let at = |position: Vec2d| (position.x, position.y);
    let outside = at(crate::handler::event_handler::CURSOR_OUTSIDE_POSITION);
    assert_eq!(at(app.app.hover_pos()), outside, "what frames hand widgets to hover by");

    inspect::set_picking(false);
    assert_eq!(at(app.app.hover_pos()), (50.0, 40.0));
}

#[test]
fn scrolling_still_reaches_the_app_while_picking() {
    let _watched = Watched::start();
    let (mut app, events) = super::injected_input::start();

    inject(&mut app, ElementEvent::PointerMove(pointer((20.0, 30.0))));
    inject(
        &mut app,
        ElementEvent::Scroll {
            delta: Vec2d { x: 0.0, y: -3.0 },
            phase: aimer_events::element::TouchPhase::Moved,
            kind: aimer_events::element::ScrollDeltaKind::Line,
            is_direct_manipulation: false,
        },
    );
    // A wheel step is handed out over the frames that follow.
    for _ in 0..5 {
        app.render_frame();
    }

    assert!(
        events
            .lock()
            .unwrap()
            .iter()
            .any(|event| matches!(event, ElementEvent::Scroll { .. }))
    );
}

#[test]
fn the_box_follows_the_pointer_and_goes_back_to_what_was_picked_when_it_leaves() {
    let _watched = Watched::start();
    let widget = aimer_flex::Column::new().children(vec![
        SizedBox::new()
            .width(200.0)
            .height(100.0)
            .color(Color::Rgb(200, 30, 30))
            .boxed(),
        SizedBox::new()
            .width(150.0)
            .height(50.0)
            .color(Color::Rgb(30, 30, 200))
            .boxed(),
    ]);
    let mut app = AimerApp::start_headless_with(
        widget,
        HeadlessOptions {
            size: PhysicalSize::new(400, 300),
            scale_factor: 1.0,
        },
    );
    app.render_frame();

    click(&mut app, (50.0, 40.0));
    inject(&mut app, ElementEvent::PointerMove(pointer((50.0, 120.0))));
    assert_eq!(labels(&app), ["SizedBox  150 × 50"]);

    inject(
        &mut app,
        ElementEvent::PointerExited(aimer_events::pointer::PointerSource::Mouse, 0),
    );
    assert_eq!(labels(&app), ["SizedBox  200 × 100"]);
}

#[test]
fn escape_gives_picking_up() {
    let _watched = Watched::start();
    let (mut app, _) = red_box();
    inspect::set_picking(true);
    inject(&mut app, ElementEvent::PointerMove(pointer((50.0, 40.0))));

    inject(
        &mut app,
        ElementEvent::KeyInput {
            key: aimer_events::element::NamedKey::Escape,
            action: aimer_events::element::KeyAction::Pressed,
            modifiers: Default::default(),
        },
    );

    assert_eq!((inspect::is_picking(), inspect::highlight()), (false, None));
}

/// An inspector connected, badge and all, until the test ends.
struct Badged(#[allow(dead_code)] Watched);

impl Badged {
    fn start() -> Self {
        let watched = Watched::start();
        aimer_platform::attachment::set_inspectors(vec!["inspector".into()]);
        Self(watched)
    }
}

impl Drop for Badged {
    fn drop(&mut self) {
        aimer_platform::attachment::set_inspectors(Vec::new());
    }
}

/// Lets the badge finish sliding into its place.
fn arrive<W: Widget + 'static>(app: &mut HeadlessAimerApp<W>) {
    redraw(app);
    std::thread::sleep(crate::attach_overlay::PRESENCE_FADE);
    redraw(app);
}

#[test]
fn the_inspector_badge_switches_between_inspecting_and_using_the_app() {
    let _badged = Badged::start();
    // 400 x 300 points: the badge is in its top-right corner.
    let (mut app, events) = super::injected_input::start();
    arrive(&mut app);
    let badge = (368.0, 20.0);
    let picks = inspect::status().picks;

    click(&mut app, badge);
    assert!(!inspect::is_picking(), "normal mode");
    assert!(
        events.lock().unwrap().is_empty(),
        "the badge's own press: {:?}",
        events.lock().unwrap()
    );
    assert_eq!(inspect::status().picks, picks, "and picks nothing");

    click(&mut app, (20.0, 30.0));
    assert!(
        events
            .lock()
            .unwrap()
            .iter()
            .any(|event| matches!(event, ElementEvent::PointerUp(_))),
        "the app's again"
    );

    inspect::set_highlight(Some(1));
    events.lock().unwrap().clear();
    let touch = PointerInfo::touch(Vec2d { x: badge.0, y: badge.1 }, 1);
    inject(&mut app, ElementEvent::PointerDown(touch));
    inject(&mut app, ElementEvent::PointerUp(touch));
    assert!(inspect::is_picking(), "a finger switches it too");
    assert!(
        !events
            .lock()
            .unwrap()
            .iter()
            .any(|event| matches!(event, ElementEvent::PointerDown(_)))
    );

    click(&mut app, badge);
    assert_eq!(
        (inspect::is_picking(), inspect::highlight()),
        (false, None),
        "leaving takes the box away"
    );
}

#[test]
fn nothing_under_the_inspector_badge_is_boxed() {
    let _badged = Badged::start();
    let (mut app, _) = red_box();
    arrive(&mut app);
    inject(&mut app, ElementEvent::PointerMove(pointer((50.0, 40.0))));
    assert!(inspect::hover().is_some());

    inject(&mut app, ElementEvent::PointerMove(pointer((368.0, 20.0))));

    assert_eq!(inspect::hover(), None);
}

#[test]
fn a_click_is_only_the_apps_while_nobody_inspects() {
    let _watched = Watched::start();
    let (mut app, _) = red_box();
    inspect::set_watched(false);
    let picks = inspect::status().picks;

    click(&mut app, (50.0, 40.0));

    assert_eq!((inspect::status().picks, inspect::highlight()), (picks, None));
}

type Updater = Rc<RefCell<Option<StateUpdater<CounterState>>>>;

struct Counter {
    updater: Updater,
}

struct CounterState {
    height: f32,
    updater: Updater,
}

impl State<Counter> for CounterState {
    fn create(widget: Counter) -> Self {
        CounterState {
            height: 100.0,
            updater: widget.updater,
        }
    }

    fn build(this: StateView<Self>, _ctx: &BuildContext) -> impl Widget {
        *this.updater.borrow_mut() = Some(this.updater());
        SizedBox::new()
            .width(200.0)
            .height(this.height)
            .color(Color::Rgb(200, 30, 30))
    }
}

impl Widget for Counter {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        StatefulElement::new_with_name::<Self, CounterState>(self, ctx, "Counter", None)
            .0
            .boxed()
    }
}

#[test]
fn the_revision_moves_when_widgets_are_rebuilt_and_not_when_only_drawn() {
    let _watched = Watched::start();
    let updater = Updater::default();
    let mut app = AimerApp::start_headless_with(
        Counter {
            updater: updater.clone(),
        },
        HeadlessOptions {
            size: PhysicalSize::new(400, 300),
            scale_factor: 1.0,
        },
    );
    app.render_frame();
    redraw(&mut app);
    let revision = inspect::status().revision;

    inspect::set_highlight(Some(1));
    redraw(&mut app);
    redraw(&mut app);
    assert_eq!(inspect::status().revision, revision, "drawing changes nothing");

    updater.borrow().expect("built").set_state(|state| state.height = 120.0);
    app.render_frame();
    assert!(inspect::status().revision > revision);
}

/// A sidebar button's icon: a text centred across a narrow box, and down a row
/// taller than it. It draws away from where it is laid out, and an inspector
/// means where it draws.
#[test]
fn a_texts_rectangle_is_where_the_text_is_drawn() {
    let _watched = Watched::start();
    let icon = || Text::new("Icon").text_align(TextAlign::MidCenter);
    // The two ways a text is painted: plainly, and as a paragraph.
    for text in [icon(), icon().letter_spacing(1.0)] {
        let widget = Container::new().width(200.0).height(40.0).child(
            Row::new().vertical_alignment(BoxAlignment::Center).children(vec![
                Container::new().width(Dimension::Px(60.0)).child(text).boxed(),
                Text::new("A label").boxed(),
            ]),
        );
        let options = HeadlessOptions {
            size: PhysicalSize::new(800, 600),
            scale_factor: 2.0,
        };
        let mut app = AimerApp::start_headless_with(widget, options);
        app.render_frame();
        let reply = inspect::request();
        redraw(&mut app);
        let tree = reply.try_recv().expect("answered").expect("a tree");
        let icon = tree
            .nodes
            .iter()
            .find(|node| node.name == "RawTextWidget" && node.bounds.is_some_and(|bounds| bounds.x < 60.0))
            .unwrap_or_else(|| panic!("no icon text in\n{}", tree.outline(Default::default())));
        let bounds = icon.bounds.expect("a rectangle");

        // The middle of the box's width and of the row's height.
        let centre = (bounds.x + bounds.width / 2.0, bounds.y + bounds.height / 2.0);
        assert!(
            (centre.0 - 30.0).abs() <= 1.0 && (centre.1 - 20.0).abs() <= 1.0,
            "{bounds:?}"
        );
        assert!(bounds.width < 40.0 && bounds.height < 30.0, "{bounds:?}");

        // And a press on the glyphs picks them.
        click(&mut app, (centre.0 + 2.0, centre.1 + 4.0));
        assert_eq!(inspect::status().picked, icon.id);
    }
}
