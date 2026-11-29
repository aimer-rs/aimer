//! A `PanRegion` learns how large it is as it is laid out, and a trackpad pinch over it zooms about the point it happens at.

use super::*;

use aimer_pan_region::{PanController, PanRegion};
use aimer_utils::cursor::CursorIcon;
use winit::event::{ElementState, MouseButton};

/// A 200x200 window holding a region whose child fills it.
struct Page {
    controller: PanController,
}

impl Widget for Page {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        PanRegion::new(self.controller)
            .child(
                SizedBox::new()
                    .width(Dimension::Percent(100.0))
                    .height(Dimension::Percent(100.0)),
            )
            .to_element(ctx)
    }
}

fn start() -> (HeadlessAimerApp<impl Widget + 'static>, PanController) {
    let controller = PanController::new();
    let mut app = AimerApp::start_headless_with(
        Page {
            controller: controller.clone(),
        },
        HeadlessOptions {
            size: PhysicalSize::new(200, 200),
            scale_factor: 1.0,
        },
    );
    app.pump_frames(3);
    (app, controller)
}

fn pinch<W: Widget + 'static>(app: &mut HeadlessAimerApp<W>, delta: f64, phase: TouchPhase) {
    app.send_window_event(WindowEvent::PinchGesture {
        device_id: DeviceId::dummy(),
        delta,
        phase,
    });
}

#[test]
fn the_region_tells_its_controller_how_large_it_is_once_it_is_laid_out() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (_app, controller) = start();
    assert_eq!(controller.size(), (200.0, 200.0));
    assert!(controller.is_fitted());
}

#[test]
fn a_pinch_zooms_about_the_cursor_and_keeps_what_is_under_it_under_it() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (mut app, controller) = start();
    app.app.cursor_pos = Vec2d { x: 150.0, y: 50.0 };

    pinch(&mut app, 0.0, TouchPhase::Started);
    pinch(&mut app, 0.5, TouchPhase::Moved);
    pinch(&mut app, 0.0, TouchPhase::Ended);
    app.pump_frames(2);

    assert!((controller.scale() - 1.5).abs() < 1e-3, "{}", controller.scale());
    // The point of the child that was at (150, 50) is at 150 * 1.5 + x: x = 150 - 225 and y = 50 - 75.
    let (x, y) = controller.offset();
    assert!((x + 75.0).abs() < 1e-3 && (y + 25.0).abs() < 1e-3, "{:?}", (x, y));
}

fn move_cursor<W: Widget + 'static>(app: &mut HeadlessAimerApp<W>, x: f64, y: f64) {
    app.send_window_event(WindowEvent::CursorMoved {
        device_id: DeviceId::dummy(),
        position: PhysicalPosition::new(x, y),
    });
    app.pump_frames(2);
}

fn press<W: Widget + 'static>(app: &mut HeadlessAimerApp<W>, state: ElementState) {
    app.send_window_event(WindowEvent::MouseInput {
        device_id: DeviceId::dummy(),
        state,
        button: MouseButton::Left,
    });
    app.pump_frames(2);
}

#[test]
fn the_cursor_over_the_region_is_an_open_hand() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (mut app, _controller) = start();
    move_cursor(&mut app, 100.0, 100.0);
    assert_eq!(app.cursor_icon(), CursorIcon::Grab);
}

#[test]
fn the_cursor_is_a_closed_hand_for_as_long_as_the_child_is_dragged() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (mut app, controller) = start();
    controller.zoom_by(2.0);
    app.pump_frames(2);
    move_cursor(&mut app, 100.0, 100.0);
    press(&mut app, ElementState::Pressed);
    move_cursor(&mut app, 60.0, 100.0);
    move_cursor(&mut app, 40.0, 100.0);
    assert_eq!(app.cursor_icon(), CursorIcon::Grabbing);
    assert!(controller.offset().0 < -100.0, "it was dragged: {:?}", controller.offset());
    press(&mut app, ElementState::Released);
    assert_eq!(app.cursor_icon(), CursorIcon::Grab);
}

#[test]
fn the_cursor_is_a_magnifier_that_follows_the_direction_of_a_pinch_and_is_a_hand_again_after_it() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (mut app, _controller) = start();
    app.app.cursor_pos = Vec2d { x: 100.0, y: 100.0 };
    move_cursor(&mut app, 100.0, 100.0);

    pinch(&mut app, 0.0, TouchPhase::Started);
    pinch(&mut app, 0.5, TouchPhase::Moved);
    app.pump_frames(2);
    assert_eq!(app.cursor_icon(), CursorIcon::ZoomIn);
    pinch(&mut app, -0.3, TouchPhase::Moved);
    app.pump_frames(2);
    assert_eq!(app.cursor_icon(), CursorIcon::ZoomOut);
    pinch(&mut app, 0.0, TouchPhase::Ended);
    app.pump_frames(2);
    assert_eq!(app.cursor_icon(), CursorIcon::Grab);
}
