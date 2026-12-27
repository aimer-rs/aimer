//! A selection in a list that only builds the rows it shows, scrolled out of view and
//! back.

use std::rc::Rc;

use super::selection_edge_scroll::{Session, Spy};
use super::*;

use aimer_text::{SelectionArea, Text};
use aimer_text_selection::handles::HandleSide;
use aimer_text_selection::session::SelectionSession;

const HEADER: f32 = 40.0;
const VIEW: f32 = 300.0;

/// Rows below a header, in a view that scrolls, with some of them selected by touch.
fn app(windowed: bool) -> (HeadlessAimerApp<impl Widget + 'static>, Rc<SelectionSession>, ScrollController) {
    let (session, controller) = (Session::default(), ScrollController::new());
    let rows = 0..400;
    let list = if windowed {
        Column::new().list(rows).builder(|row| Text::new(format!("row {row}"))).boxed()
    } else {
        Column::new().children(rows.map(|row| Text::new(format!("row {row}")).boxed())).boxed()
    };
    let root = SelectionArea::new().child(Column::new().children([
        Spy(session.clone()).boxed(),
        SizedBox::new()
            .height(VIEW)
            .box_child(Scrollable::new().controller(controller.clone()).child(list))
            .boxed(),
    ]));
    let mut app = AimerApp::start_headless_with(
        root,
        HeadlessOptions {
            size: PhysicalSize::new(300, 400),
            scale_factor: 1.0,
        },
    );
    // The first rows of a windowed list are placed by an estimate, which is corrected
    // once it scrolls. The knobs are compared with where they were, so that comes first.
    for y in [0.0, 600.0, 0.0] {
        controller.jump_to(Vec2d { x: 0.0, y });
        app.pump_frames(3);
    }
    let session = session.borrow().clone().expect("the area was built");
    session.select_all();
    session.ui.set_touch(true);
    app.pump_frames(1);
    assert!(session.set_endpoint(HandleSide::End, 20.0, 250.0));
    assert!(session.set_endpoint(HandleSide::Start, 20.0, 100.0));
    app.pump_frames(1);
    (app, session, controller)
}

fn knobs(session: &SelectionSession) -> [Option<(f32, f32)>; 2] {
    [HandleSide::Start, HandleSide::End]
        .map(|side| session.handle_circle(side).map(|knob| (knob.caret.x, knob.caret.y)))
}

fn a_selection_survives_being_scrolled_away(windowed: bool) {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let (mut app, session, controller) = app(windowed);
    let (text, before) = (session.selected_text(), knobs(&session));
    assert!(text.lines().count() > 4, "{text:?}");
    assert!(before.iter().all(Option::is_some), "{before:?}");

    // Past a few rows, past what the list keeps, and far past it.
    for to in [600.0, 1500.0, 5000.0, 600.0] {
        controller.jump_to(Vec2d { x: 0.0, y: to });
        app.pump_frames(3);
        assert_eq!(knobs(&session), [None, None], "at {to}: both ends are scrolled away");
        assert_eq!(session.selected_text(), text, "at {to}");
    }
    controller.jump_to(Vec2d::ZERO);
    app.pump_frames(3);
    assert_eq!(knobs(&session), before, "back where they were");
    assert_eq!(session.selected_text(), text);
}

#[test]
fn a_selection_in_a_windowed_list_survives_being_scrolled_away() {
    a_selection_survives_being_scrolled_away(true);
}

#[test]
fn a_selection_in_a_list_built_whole_survives_being_scrolled_away() {
    a_selection_survives_being_scrolled_away(false);
}

/// The knobs paint above every clip, so one whose end is under the header has to go.
#[test]
fn a_knob_does_not_leave_the_view_with_its_text() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let (mut app, session, controller) = app(true);
    let [Some((_, start)), Some(_)] = knobs(&session) else {
        panic!("both ends show");
    };
    controller.jump_to(Vec2d {
        x: 0.0,
        y: start - HEADER + 25.0,
    });
    app.pump_frames(3);
    let [start, end] = knobs(&session);
    assert_eq!(start, None, "it would be drawn over the header");
    assert!(end.is_some());
}
