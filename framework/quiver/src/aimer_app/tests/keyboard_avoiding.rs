//! A widget that keeps clear of the on-screen keyboard gives up exactly the
//! strip the keyboard covers, and takes it back when the keyboard goes.
//!
//! The platform never resizes the window for a keyboard, so the only thing that
//! moves content is a widget following `aimer_element::keyboard_insets` — and
//! that is the layout this checks, end to end through the frame loop.

use super::*;

use std::time::Duration;

use aimer_container::KeyboardAvoiding;
use aimer_widget::KeyboardInsets;
use aimer_widget::set_keyboard_insets;

const WINDOW_HEIGHT: u32 = 400;

/// Reports the keyboard the way a platform does: the insets, then the one frame
/// that shows them if any widget follows.
fn report(insets: KeyboardInsets) {
    if set_keyboard_insets(insets) > 0 {
        aimer_events::window::request_animation_frame();
    }
}

/// A box that asks for the whole of the room it is given.
fn filler() -> SizedBox<impl Widget + 'static> {
    SizedBox::new()
        .width(Dimension::Percent(100.0))
        .height(Dimension::Percent(100.0))
        .color(Color::Rgb(90, 140, 200))
        .child(SizedBox::new())
}

fn start(root: impl Widget + 'static) -> HeadlessAimerApp<impl Widget + 'static> {
    report(KeyboardInsets::HIDDEN);
    let mut app = AimerApp::start_headless_with(
        root,
        HeadlessOptions {
            size: PhysicalSize::new(300, WINDOW_HEIGHT),
            scale_factor: 1.0,
        },
    );
    app.pump_frames(3);
    app
}

/// The height of the first element named `SizedBox` that fills the window.
fn filler_height(app: &HeadlessAimerApp<impl Widget + 'static>) -> f32 {
    fn go(element: &dyn Element, app: &HeadlessAimerApp<impl Widget + 'static>, found: &mut Option<f32>) {
        if found.is_none() && element.name() == "SizedBox" {
            let tree = app.app.render_tree();
            let bounds = app
                .app
                .render_node_for_element(element.id())
                .and_then(|node| tree.element_bounds(node).ok());
            *found = bounds.map(|rect| rect.height);
        }
        element.visit_retained_children(&mut |_, child| go(child, app, found));
    }
    let mut found = None;
    go(app.app.widget_root.as_ref().expect("mounted").as_ref(), app, &mut found);
    found.expect("the filler was laid out")
}

#[test]
fn the_child_gives_up_the_strip_the_keyboard_covers() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let mut app = start(KeyboardAvoiding::new().child(filler()));
    assert_eq!(filler_height(&app), WINDOW_HEIGHT as f32);

    report(KeyboardInsets::new(120.0, Duration::ZERO));
    app.pump_frames(3);

    assert_eq!(filler_height(&app), WINDOW_HEIGHT as f32 - 120.0);
    report(KeyboardInsets::HIDDEN);
}

#[test]
fn the_child_takes_the_strip_back_when_the_keyboard_goes() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let mut app = start(KeyboardAvoiding::new().child(filler()));
    report(KeyboardInsets::new(120.0, Duration::ZERO));
    app.pump_frames(3);

    report(KeyboardInsets::HIDDEN);
    app.pump_frames(3);

    assert_eq!(filler_height(&app), WINDOW_HEIGHT as f32);
}

#[test]
fn space_something_below_already_keeps_clear_is_not_given_up_twice() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let mut app = start(KeyboardAvoiding::new().reserved_below(34.0).child(filler()));

    report(KeyboardInsets::new(120.0, Duration::ZERO));
    app.pump_frames(3);

    assert_eq!(filler_height(&app), WINDOW_HEIGHT as f32 - 86.0);
    report(KeyboardInsets::HIDDEN);
}

#[test]
fn a_keyboard_that_animates_settles_on_the_same_height() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let mut app = start(KeyboardAvoiding::new().child(filler()));

    report(KeyboardInsets::new(120.0, Duration::from_millis(30)));
    app.pump_frames(3);
    std::thread::sleep(Duration::from_millis(60));
    app.pump_frames(6);

    assert_eq!(filler_height(&app), WINDOW_HEIGHT as f32 - 120.0);
    report(KeyboardInsets::HIDDEN);
}

/// The id of the first element named `SizedBox`.
fn filler_id(app: &HeadlessAimerApp<impl Widget + 'static>) -> ElementId {
    fn go(element: &dyn Element, found: &mut Option<ElementId>) {
        if found.is_none() && element.name() == "SizedBox" {
            *found = Some(element.id());
        }
        element.visit_retained_children(&mut |_, child| go(child, found));
    }
    let mut found = None;
    go(app.app.widget_root.as_ref().expect("mounted").as_ref(), &mut found);
    found.expect("the filler is mounted")
}

#[test]
fn the_child_is_not_remounted_when_the_keyboard_starts_to_animate() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    // A hidden keyboard reports no animation, a rising one on iOS reports its own. If the widget
    // changes shape between the two, the child is mounted again: a focused field loses focus the
    // moment the keyboard it asked for appears, which dismisses the keyboard.
    let mut app = start(KeyboardAvoiding::new().child(filler()));
    let before = filler_id(&app);

    report(KeyboardInsets::new(120.0, Duration::from_millis(250)));
    app.pump_frames(3);
    assert_eq!(
        filler_id(&app),
        before,
        "the child was mounted again as the keyboard rose"
    );

    report(KeyboardInsets::HIDDEN);
    app.pump_frames(3);
    assert_eq!(
        filler_id(&app),
        before,
        "the child was mounted again as the keyboard left"
    );
}
