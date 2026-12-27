//! The callout of a touch selection and the loupe over a dragged end come and go with a
//! transition, which is in the way of nothing.

use std::time::Duration;

use super::selection_edge_scroll::{Session, content, drag_start_knob, first_selected_line, start, touch};
use super::*;

use aimer_cupid::draw_cmd::{DrawCommand, RenderOp};
use aimer_text::SelectionArea;
use aimer_utils::FrozenClock;

const MIDDLE: f32 = 200.0;

fn step(app: &mut HeadlessAimerApp<impl Widget + 'static>, clock: &FrozenClock, millis: u64) {
    clock.advance(Duration::from_millis(millis));
    app.pump_frames(1);
}

/// The opacity of what is drawn translucent, of which the callout is all there is here.
fn fading(app: &HeadlessAimerApp<impl Widget + 'static>) -> Option<f32> {
    app.app.render_tree().render_all().iter().find_map(|operation| match operation {
        RenderOp::BeginOpacityGroup { opacity, .. } => Some(*opacity),
        _ => None,
    })
}

/// What the loupe is drawn with, if there is one.
fn loupe(app: &HeadlessAimerApp<impl Widget + 'static>) -> Option<Vec<u8>> {
    let tree = app.app.render_tree();
    tree.render_all().iter().find_map(|operation| {
        let RenderOp::Draw(item) = operation else { return None };
        let drawn = tree.draw_list_snapshot(item.element).ok()?;
        drawn.commands.iter().find_map(|command| match command {
            DrawCommand::DrawCustom { pipeline_name, data } if pipeline_name.contains("loupe") => Some(data.to_vec()),
            _ => None,
        })
    })
}

#[test]
fn the_callout_fades_in_and_out_and_then_rests() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let clock = FrozenClock::install();
    let session = Session::default();
    let (mut app, session) = start(SelectionArea::new().child(content(session.clone())), &session);

    session.ui.show_menu();
    app.pump_frames(1);
    step(&mut app, &clock, 40);
    let early = fading(&app).expect("it comes in slowly");
    step(&mut app, &clock, 40);
    let later = fading(&app).expect("it is still coming in");
    assert!(0.0 < early && early < later && later < 1.0, "{early} then {later}");
    step(&mut app, &clock, 400);
    app.pump_frames(1);
    assert!(session.ui.is_menu_showing());
    assert_eq!(fading(&app).filter(|opacity| *opacity < 1.0), None, "it is all there");

    session.ui.hide_menu();
    assert!(!session.ui.is_menu_showing());
    app.pump_frames(1);
    step(&mut app, &clock, 60);
    let leaving = fading(&app).expect("it goes slowly");
    assert!(0.0 < leaving && leaving < 1.0, "{leaving}");
    step(&mut app, &clock, 400);
    app.pump_frames(1);
    assert_eq!(fading(&app), None);
    assert!(!aimer_modal::ModalController::is_showing(), "nothing is left of it");
}

#[test]
fn the_drag_that_closes_the_callout_goes_on_while_it_fades() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let clock = FrozenClock::install();
    let session = Session::default();
    let (mut app, session) = start(SelectionArea::new().child(content(session.clone())), &session);
    session.ui.show_menu();
    app.pump_frames(1);
    step(&mut app, &clock, 400);

    // The clock stands still, so the callout goes on fading through all of this.
    let (x, y) = drag_start_knob(&mut app, &session, MIDDLE);
    assert!(aimer_modal::ModalController::is_showing(), "it is still on its way out");
    assert!(first_selected_line(&session) > 3, "the drag did not reach the page");
    touch(&mut app, TouchPhase::Ended, x, y);
    app.pump_frames(1);
    assert!(session.ui.is_menu_showing());
}

/// A callout that fades away still covers the window, but what a finger does is for the
/// page: also where the callout was, whose verbs are over.
#[test]
fn a_callout_on_its_way_out_takes_no_press() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let clock = FrozenClock::install();
    let (session, page) = (Session::default(), ScrollController::new());
    let root = Scrollable::new()
        .controller(page.clone())
        .child(SelectionArea::new().child(content(session.clone())));
    let (mut app, session) = start(root, &session);
    session.ui.show_menu();
    app.pump_frames(1);
    step(&mut app, &clock, 400);

    // Outside of it, the first press is the callout's: it closes it.
    touch(&mut app, TouchPhase::Started, 250.0, 350.0);
    touch(&mut app, TouchPhase::Moved, 250.0, 250.0);
    touch(&mut app, TouchPhase::Ended, 250.0, 250.0);
    assert_eq!(page.offset().y, 0.0);
    assert!(!session.ui.is_menu_showing());
    assert!(aimer_modal::ModalController::is_showing(), "it is still on its way out");

    touch(&mut app, TouchPhase::Started, 250.0, 350.0);
    touch(&mut app, TouchPhase::Moved, 250.0, 300.0);
    touch(&mut app, TouchPhase::Moved, 250.0, 250.0);
    assert!(page.offset().y > 0.0, "the swipe was lost");
}

#[test]
fn the_loupe_grows_out_of_the_text_and_goes_back_into_it() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let clock = FrozenClock::install();
    let session = Session::default();
    let (mut app, session) = start(SelectionArea::new().child(content(session.clone())), &session);
    assert_eq!(loupe(&app), None);

    let (x, y) = drag_start_knob(&mut app, &session, MIDDLE);
    step(&mut app, &clock, 50);
    let growing = loupe(&app).expect("the finger is down");
    step(&mut app, &clock, 50);
    assert_ne!(loupe(&app).expect("still growing"), growing);
    step(&mut app, &clock, 400);
    let full = loupe(&app).expect("the finger is down");
    step(&mut app, &clock, 50);
    assert_eq!(loupe(&app).as_ref(), Some(&full), "it rests while the finger does");

    touch(&mut app, TouchPhase::Ended, x, y);
    assert_eq!(session.held_end(), None);
    step(&mut app, &clock, 50);
    let leaving = loupe(&app).expect("it does not vanish at once");
    assert_ne!(leaving, full);
    step(&mut app, &clock, 400);
    app.pump_frames(1);
    assert_eq!(loupe(&app), None);
}

/// A field on its own has a callout and a loupe of its own.
#[test]
fn those_of_a_text_field_move_as_well() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let clock = FrozenClock::install();
    let (mut app, _controller, _page, (x, y)) = super::text_field_edge_scroll::holding_the_end_knob(3);
    step(&mut app, &clock, 50);
    let growing = loupe(&app).expect("the finger is down");
    step(&mut app, &clock, 400);
    let full = loupe(&app).expect("the finger is down");
    assert_ne!(growing, full);
    step(&mut app, &clock, 400);

    super::text_field_edge_scroll::touch(&mut app, TouchPhase::Ended, x, y);
    app.pump_frames(2);
    step(&mut app, &clock, 50);
    assert_ne!(loupe(&app).expect("it does not vanish at once"), full);
    let callout = fading(&app).expect("the callout comes in slowly");
    assert!(0.0 < callout && callout < 1.0, "{callout}");
    step(&mut app, &clock, 400);
    app.pump_frames(1);
    assert_eq!(loupe(&app), None);
    assert_eq!(fading(&app).filter(|opacity| *opacity < 1.0), None);
    assert!(aimer_modal::ModalController::is_showing());
}
