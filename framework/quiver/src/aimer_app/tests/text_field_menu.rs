//! What a right-click on a text field offers. Every field is in a selection region of its own,
//! whose menu is for text that is only read; a field that is written in has the one for that.
//!
//! The rows are counted and not chosen, as `Cut` would replace what is on the clipboard of
//! whoever runs the tests. `Paste` is there or not by what the clipboard has.

use super::*;

use aimer_input::input::InputType;
use aimer_text::SelectionArea;
use winit::event::{ElementState, MouseButton};

/// How many rows the menu has that a right-click on the first word of `field` raises.
fn rows_of(field: TextField) -> usize {
    let controller = TextEditingController::new();
    controller.set_text("hello there");
    let field = SizedBox::new().height(40.0).box_child(field.controller(controller));
    let mut app = AimerApp::start_headless_with(
        SelectionArea::new().child(field),
        HeadlessOptions {
            size: PhysicalSize::new(400, 400),
            scale_factor: 1.0,
        },
    );
    app.pump_frames(3);
    app.send_window_event(WindowEvent::CursorMoved {
        device_id: DeviceId::dummy(),
        position: PhysicalPosition::new(12.0, 10.0),
    });
    for state in [ElementState::Pressed, ElementState::Released] {
        app.send_window_event(WindowEvent::MouseInput {
            device_id: DeviceId::dummy(),
            state,
            button: MouseButton::Right,
        });
        app.pump_frames(3);
    }
    app.interaction_rects().iter().filter(|(name, _)| *name == "ContextMenuRow").count()
}

#[test]
fn a_field_that_is_written_in_offers_to_cut() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let rows = rows_of(TextField::new());
    assert!(rows >= 3, "Cut, Copy and Select All, and not {rows} rows");
}

#[test]
fn a_field_that_is_only_read_offers_to_copy_and_to_select() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    assert_eq!(rows_of(TextField::new().read_only(true)), 2);
}

#[test]
fn a_hidden_text_is_not_offered_to_the_clipboard() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let rows = rows_of(TextField::new().input_type(InputType::Password));
    assert!(rows <= 2, "Paste and Select All at most, and not {rows} rows");
}
