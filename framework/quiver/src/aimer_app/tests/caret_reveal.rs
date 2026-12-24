//! A focused field below the fold of a scrollable is scrolled into view when the
//! keyboard takes the room under it, and again as typing moves the caret.
//!
//! `KeyboardAvoiding` only makes room; without this the field the keyboard just
//! came up for stays on the far side of the strip it gave up.

use super::*;

use std::time::Duration;

use aimer_container::KeyboardAvoiding;
use aimer_widget::KeyboardInsets;
use aimer_widget::set_keyboard_insets;

const WINDOW_HEIGHT: u32 = 400;
/// Where the field sits in the content: inside the window, so it paints and
/// publishes its caret before anything covers it.
const FIELD_TOP: f32 = 300.0;

/// Reports the keyboard the way a platform does: the insets, then a frame, whether or not any
/// widget subscribed (a plain scrollable reads the keyboard while it draws and does not).
fn report(insets: KeyboardInsets) {
    set_keyboard_insets(insets);
    aimer_events::window::request_animation_frame();
}

fn page(controller: ScrollController) -> impl Widget + 'static {
    KeyboardAvoiding::new().child(Scrollable::new().controller(controller).child(Column::new().children([
        SizedBox::new().height(FIELD_TOP).boxed(),
        TextField::new().auto_focus(true).boxed(),
        SizedBox::new().height(500.0).boxed(),
    ])))
}

fn start(controller: ScrollController) -> HeadlessAimerApp<impl Widget + 'static> {
    report(KeyboardInsets::HIDDEN);
    let mut app = AimerApp::start_headless_with(
        page(controller),
        HeadlessOptions {
            size: PhysicalSize::new(300, WINDOW_HEIGHT),
            scale_factor: 1.0,
        },
    );
    app.pump_frames(4);
    app
}

#[test]
fn the_field_the_keyboard_covers_is_scrolled_above_it() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let controller = ScrollController::new();
    let mut app = start(controller.clone());
    assert_eq!(controller.offset().y, 0.0, "nothing scrolls until the keyboard comes");

    report(KeyboardInsets::new(200.0, Duration::ZERO));
    app.pump_frames(8);

    // The viewport is 200 tall now; the field's line has to end above its bottom.
    assert!(
        controller.offset().y >= FIELD_TOP + 20.0 - 200.0,
        "the field is still below the keyboard: scrolled {}",
        controller.offset().y
    );
    report(KeyboardInsets::HIDDEN);
}

#[test]
fn a_field_that_was_already_above_the_keyboard_is_not_scrolled() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let controller = ScrollController::new();
    let mut app = start(controller.clone());

    report(KeyboardInsets::new(60.0, Duration::ZERO));
    app.pump_frames(8);

    assert_eq!(controller.offset().y, 0.0, "the field was in view all along");
    report(KeyboardInsets::HIDDEN);
}

#[test]
fn a_scrollable_that_runs_under_the_keyboard_still_keeps_the_caret_above_it() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    report(KeyboardInsets::HIDDEN);
    let controller = ScrollController::new();
    // Nothing here gives up the keyboard's strip, so the viewport stays 400 tall.
    let mut app = AimerApp::start_headless_with(
        Scrollable::new()
            .controller(controller.clone())
            .child(Column::new().children([
                SizedBox::new().height(FIELD_TOP).boxed(),
                TextField::new().auto_focus(true).boxed(),
                SizedBox::new().height(500.0).boxed(),
            ])),
        HeadlessOptions {
            size: PhysicalSize::new(300, WINDOW_HEIGHT),
            scale_factor: 1.0,
        },
    );
    app.pump_frames(4);

    report(KeyboardInsets::new(200.0, Duration::ZERO));
    app.pump_frames(8);

    assert!(
        controller.offset().y >= FIELD_TOP + 20.0 - 200.0,
        "the caret is still behind the keyboard: scrolled {}",
        controller.offset().y
    );
    report(KeyboardInsets::HIDDEN);
}

/// A page that fits the window has no scroll range, so a field low on it can only
/// be lifted clear of a floating keyboard if the keyboard adds range of its own.
fn short_page(controller: ScrollController) -> impl Widget + 'static {
    Scrollable::new().controller(controller).child(Column::new().children([
        SizedBox::new().height(FIELD_TOP).boxed(),
        TextField::new().auto_focus(true).boxed(),
        SizedBox::new().height(20.0).boxed(),
    ]))
}

#[test]
fn a_keyboard_floating_over_a_short_page_lets_it_scroll_the_field_clear() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    report(KeyboardInsets::HIDDEN);
    let controller = ScrollController::new();
    let mut app = AimerApp::start_headless_with(
        short_page(controller.clone()),
        HeadlessOptions {
            size: PhysicalSize::new(300, WINDOW_HEIGHT),
            scale_factor: 1.0,
        },
    );
    app.pump_frames(4);
    assert_eq!(controller.max_extent().y, 0.0, "the page fits: nothing to scroll yet");

    report(KeyboardInsets::new(200.0, Duration::ZERO));
    app.pump_frames(8);

    assert!(controller.max_extent().y > 0.0, "the covered strip is scrollable range");
    assert!(
        controller.offset().y >= FIELD_TOP + 20.0 - 200.0,
        "the field is still behind the keyboard: scrolled {}",
        controller.offset().y
    );
    report(KeyboardInsets::HIDDEN);
    app.pump_frames(4);
    assert_eq!(controller.max_extent().y, 0.0, "the range goes with the keyboard");
    // It eases back like any scrollable released past its end.
    for _ in 0..20 {
        std::thread::sleep(Duration::from_millis(60));
        app.pump_frames(3);
    }
    assert!(
        controller.offset().y.abs() < 0.5,
        "the page is left scrolled past its end: {}",
        controller.offset().y
    );
}

#[test]
fn a_scrollable_the_keyboard_does_not_reach_gets_no_extra_range() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    report(KeyboardInsets::HIDDEN);
    let controller = ScrollController::new();
    // KeyboardAvoiding already ends the viewport above the keyboard.
    let mut app = AimerApp::start_headless_with(
        KeyboardAvoiding::new().child(short_page(controller.clone())),
        HeadlessOptions {
            size: PhysicalSize::new(300, WINDOW_HEIGHT),
            scale_factor: 1.0,
        },
    );
    app.pump_frames(4);

    report(KeyboardInsets::new(200.0, Duration::ZERO));
    app.pump_frames(8);

    // 360 of content in the 200 left: 160 and not a pixel more.
    let content = controller.max_extent().y;
    assert!(content > 0.0 && content <= 200.0, "range was counted twice: {content}");
    report(KeyboardInsets::HIDDEN);
}

#[test]
fn a_field_that_takes_focus_with_the_keyboard_already_up_is_scrolled_clear() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    // On a device the keyboard announces itself inside the event that focused the field, before
    // the field has painted anything to reveal. The keyboard is therefore up first here.
    report(KeyboardInsets::new(200.0, Duration::ZERO));
    let controller = ScrollController::new();
    let mut app = AimerApp::start_headless_with(
        Scrollable::new()
            .controller(controller.clone())
            .child(Column::new().children([
                SizedBox::new().height(FIELD_TOP).boxed(),
                TextField::new().auto_focus(true).boxed(),
                SizedBox::new().height(500.0).boxed(),
            ])),
        HeadlessOptions {
            size: PhysicalSize::new(300, WINDOW_HEIGHT),
            scale_factor: 1.0,
        },
    );
    app.pump_frames(10);

    assert!(
        controller.offset().y >= FIELD_TOP + 20.0 - 200.0,
        "the field that took focus is still behind the keyboard: scrolled {}",
        controller.offset().y
    );
    report(KeyboardInsets::HIDDEN);
}
