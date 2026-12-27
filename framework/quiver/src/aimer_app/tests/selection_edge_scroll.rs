//! A selection knob held at the edge of a scroll view scrolls it, and the selection
//! follows the text that comes under the finger.

use std::cell::RefCell;
use std::rc::Rc;

use super::*;

use aimer_text::{SelectionArea, Text};
use aimer_text_selection::handles::HandleSide;
use aimer_text_selection::selectable::SelectionScope;
use aimer_text_selection::session::SelectionSession;
use winit::event::{Touch, TouchPhase};

const HEIGHT: u32 = 400;
const LINES: usize = 80;
/// More frames than any of these scrolls takes, however fast the machine draws them.
const FRAME_LIMIT: usize = 20_000;

pub(super) type Session = Rc<RefCell<Option<Rc<SelectionSession>>>>;

/// Hands out the session of the area it is in.
pub(super) struct Spy(pub(super) Session);

impl Widget for Spy {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        let scope = ctx.get_state::<SelectionScope>().expect("the spy is in a selection area");
        *self.0.borrow_mut() = Some(Rc::clone(&scope.0));
        SizedBox::new().height(40.0).to_element(ctx)
    }
}

pub(super) fn line(index: usize) -> String {
    format!("line {index} of the page")
}

pub(super) fn content(session: Session) -> aimer_widget::AnyWidget {
    let mut children = vec![Spy(session).boxed()];
    children.extend((0..LINES).map(|index| Text::new(line(index)).boxed()));
    Column::new().children(children).boxed()
}

pub(super) fn touch(app: &mut HeadlessAimerApp<impl Widget + 'static>, phase: TouchPhase, x: f32, y: f32) {
    app.send_window_event(WindowEvent::Touch(Touch {
        device_id: DeviceId::dummy(),
        phase,
        location: PhysicalPosition::new(f64::from(x), f64::from(y)),
        force: None,
        id: 0,
    }));
    app.pump_frames(1);
}

/// Everything selected by a finger, and the start knob then dragged to `to`.
pub(super) fn drag_start_knob(
    app: &mut HeadlessAimerApp<impl Widget + 'static>,
    session: &Rc<SelectionSession>,
    to: f32,
) -> (f32, f32) {
    // The other end is far below the fold and has never painted.
    let start = session.handle_circle(HandleSide::Start).expect("the end that shows has its knob");
    let x = start.center_x;
    touch(app, TouchPhase::Started, x, start.center_y);
    for step in 1..=4 {
        let y = start.center_y + (to - start.center_y) * step as f32 / 4.0;
        touch(app, TouchPhase::Moved, x, y);
    }
    (x, to)
}

pub(super) fn start(root: impl Widget + 'static, session: &Session) -> (HeadlessAimerApp<impl Widget + 'static>, Rc<SelectionSession>) {
    let mut app = AimerApp::start_headless_with(
        root,
        HeadlessOptions {
            size: PhysicalSize::new(300, HEIGHT),
            scale_factor: 1.0,
        },
    );
    app.pump_frames(3);
    let session = session.borrow().clone().expect("the area was built");
    session.select_all();
    session.ui.set_touch(true);
    app.pump_frames(2);
    (app, session)
}

fn pump_until(app: &mut HeadlessAimerApp<impl Widget + 'static>, done: impl Fn() -> bool) {
    for _ in 0..FRAME_LIMIT {
        if done() {
            return;
        }
        app.pump_frames(1);
    }
    panic!("nothing happened in {FRAME_LIMIT} frames");
}

/// The selection must be the end of the page from some line on, with no line lost
/// or repeated, and that line is returned.
pub(super) fn first_selected_line(session: &SelectionSession) -> usize {
    let text = session.selected_text();
    let mut lines = text.lines();
    let _partial = lines.next().expect("something is selected");
    let rest: Vec<&str> = lines.collect();
    let first = LINES - rest.len() - 1;
    for (index, found) in rest.iter().enumerate() {
        assert_eq!(*found, line(first + 1 + index));
    }
    first
}

fn a_knob_held_at_the_bottom_scrolls(area_inside: bool) {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let (session, controller) = (Session::default(), ScrollController::new());
    let scroll = Scrollable::new().controller(controller.clone());
    let root = if area_inside {
        scroll.child(SelectionArea::new().child(content(session.clone()))).boxed()
    } else {
        SelectionArea::new().child(scroll.child(content(session.clone()))).boxed()
    };
    let (mut app, session) = start(root, &session);

    let (x, y) = drag_start_knob(&mut app, &session, HEIGHT as f32 - 5.0);
    let before = first_selected_line(&session);
    pump_until(&mut app, || controller.offset().y > 300.0);
    app.pump_frames(2);
    let after = first_selected_line(&session);
    assert!(after > before + 5, "the selection stayed at line {before}..{after} while the page moved");

    // Away from the edge the page rests, though the finger is still down.
    touch(&mut app, TouchPhase::Moved, x, HEIGHT as f32 / 2.0);
    app.pump_frames(2);
    let rested = controller.offset().y;
    app.pump_frames(20);
    assert_eq!(controller.offset().y, rested);

    touch(&mut app, TouchPhase::Moved, x, y);
    touch(&mut app, TouchPhase::Ended, x, y);
    app.pump_frames(2);
    let lifted = controller.offset().y;
    app.pump_frames(20);
    assert_eq!(controller.offset().y, lifted, "a lifted finger scrolls nothing");
}

#[test]
fn a_knob_held_at_the_bottom_scrolls_a_page_with_the_area_in_it() {
    a_knob_held_at_the_bottom_scrolls(true);
}

#[test]
fn a_knob_held_at_the_bottom_scrolls_a_page_inside_the_area() {
    a_knob_held_at_the_bottom_scrolls(false);
}

#[test]
fn a_page_at_its_end_stops_asking_for_frames() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let (session, controller) = (Session::default(), ScrollController::new());
    let root = Scrollable::new()
        .controller(controller.clone())
        .child(SelectionArea::new().child(content(session.clone())));
    let (mut app, session) = start(root, &session);

    let _ = drag_start_knob(&mut app, &session, HEIGHT as f32 - 1.0);
    pump_until(&mut app, || controller.offset().y >= controller.max_extent().y);
    app.pump_frames(2);
    assert_eq!(controller.offset().y, controller.max_extent().y, "the end is not overshot");
    assert!(aimer_widget::edge_scroll::pending_for(0).is_none());
    first_selected_line(&session);
}

#[test]
fn selecting_all_takes_the_lines_below_the_fold_too() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let session = Session::default();
    let root = Scrollable::new().child(SelectionArea::new().child(content(session.clone())));
    let (_app, session) = start(root, &session);

    let expected: Vec<String> = (0..LINES).map(line).collect();
    assert_eq!(session.selected_text(), expected.join("\n"));
}

/// The callout covers the window with its barrier, and the knobs it is offered for are
/// under that: the first press on one has to drag it, not only close the callout.
#[test]
fn a_knob_is_dragged_by_the_press_that_closes_the_callout() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let session = Session::default();
    let root = SelectionArea::new().child(content(session.clone()));
    let (mut app, session) = start(root, &session);
    session.ui.show_menu();
    app.pump_frames(2);
    assert!(session.ui.is_menu_showing());

    let (x, y) = drag_start_knob(&mut app, &session, HEIGHT as f32 / 2.0);
    assert!(!session.ui.is_menu_showing(), "the callout is in the way of the drag");
    assert!(first_selected_line(&session) > 3, "the press only closed the callout");
    touch(&mut app, TouchPhase::Ended, x, y);
    app.pump_frames(2);
    assert!(session.ui.is_menu_showing(), "the callout is back once the finger lifts");

    // Anywhere else the press is still the callout's.
    let selected = session.selected_text();
    let clear = HEIGHT as f32 - 30.0;
    touch(&mut app, TouchPhase::Started, 200.0, clear);
    touch(&mut app, TouchPhase::Ended, 200.0, clear);
    assert!(!session.ui.is_menu_showing());
    assert_eq!(session.selected_text(), selected);
}

#[test]
fn the_end_a_finger_drags_is_magnified_until_it_lifts() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let session = Session::default();
    let (mut app, session) = start(SelectionArea::new().child(content(session.clone())).boxed(), &session);
    assert_eq!(session.held_end(), None);

    let (x, y) = drag_start_knob(&mut app, &session, HEIGHT as f32 / 2.0);
    let held = session.held_end().expect("the finger is down");
    let caret = session.handle_circle(HandleSide::Start).expect("it shows").caret;
    assert_eq!((held.caret, held.finger.x, held.finger.y), (caret, x, y));

    touch(&mut app, TouchPhase::Ended, x, y);
    assert_eq!(session.held_end(), None);
}
