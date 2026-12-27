//! A selection made by touch in a text field is adjusted by dragging its knob, and a
//! scroll view around the field does not take that drag for a scroll.

use super::*;

use winit::event::Touch;

const TEXT: &str = "alpha beta gamma delta epsilon zeta";
const FIELD_TOP: f32 = 100.0;

fn touch(app: &mut HeadlessAimerApp<impl Widget + 'static>, phase: TouchPhase, x: f32, y: f32) {
    app.send_window_event(WindowEvent::Touch(Touch {
        device_id: DeviceId::dummy(),
        phase,
        location: PhysicalPosition::new(f64::from(x), f64::from(y)),
        force: None,
        id: 1,
    }));
    app.pump_frames(2);
}

fn selection(controller: &TextEditingController) -> (usize, usize) {
    let range = controller.value().selection().range();
    (range.start, range.end)
}

#[test]
fn a_knob_below_the_field_is_dragged_and_the_page_stays() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let (controller, scroll) = (TextEditingController::with_text(TEXT), ScrollController::new());
    let root = Scrollable::new().controller(scroll.clone()).child(Column::new().children([
        SizedBox::new().height(FIELD_TOP).boxed(),
        SizedBox::new()
            .height(40.0)
            .box_child(TextField::new().controller(controller.clone()))
            .boxed(),
        SizedBox::new().height(1000.0).boxed(),
    ]));
    let mut app = AimerApp::start_headless_with(
        root,
        HeadlessOptions {
            size: PhysicalSize::new(300, 400),
            scale_factor: 1.0,
        },
    );
    app.pump_frames(3);

    // Two taps in one place select the word under them.
    let (x, y) = (20.0, FIELD_TOP + 20.0);
    let select_word = |app: &mut HeadlessAimerApp<_>| {
        for _ in 0..2 {
            touch(app, TouchPhase::Started, x, y);
            touch(app, TouchPhase::Ended, x, y);
        }
        assert_eq!(selection(&controller), (0, 5), "the first word");
    };

    // Its end knob hangs below the line, which is at the top of the field. Where the
    // line ends is not known here, so the finger tries along it, as the grab area is far wider than a step. It comes
    // from the right: a press that misses there starts a selection after the word.
    let mut grabbed = None;
    for step in (0..12).rev() {
        select_word(&mut app);
        let at = 20.0 + step as f32 * 8.0;
        touch(&mut app, TouchPhase::Started, at, y + 2.0);
        touch(&mut app, TouchPhase::Moved, at + 40.0, y + 2.0);
        let (from, to) = selection(&controller);
        if from == 0 && to > 5 {
            grabbed = Some((at + 40.0, to));
            break;
        }
        touch(&mut app, TouchPhase::Ended, at + 40.0, y + 2.0);
        // A press outside closes the menu that the drag raised.
        touch(&mut app, TouchPhase::Started, 150.0, 350.0);
        touch(&mut app, TouchPhase::Ended, 150.0, 350.0);
    }
    let (at, reached) = grabbed.expect("the end knob was never grabbed");

    // Far down the page and still the same drag.
    touch(&mut app, TouchPhase::Moved, at, y + 150.0);
    assert_eq!(scroll.offset().y, 0.0, "the scroll view took the drag");
    let (from, to) = selection(&controller);
    assert_eq!(from, 0);
    assert!(to >= reached, "{to} is before {reached}");
    // Back up, so that the finger lifts where the knob is.
    touch(&mut app, TouchPhase::Moved, at, y + 2.0);
    touch(&mut app, TouchPhase::Ended, at, y + 2.0);
    assert_eq!(selection(&controller), (0, reached));

    // Lifting the finger raised the menu of the field. The knob is dragged back by the
    // same press that closes it.
    app.pump_frames(3);
    touch(&mut app, TouchPhase::Started, at, y + 2.0);
    touch(&mut app, TouchPhase::Moved, at - 25.0, y + 2.0);
    let (from, back) = selection(&controller);
    assert!(from == 0 && back > 0 && back < reached, "the press only closed the menu: {from}..{back} of {reached}");
    touch(&mut app, TouchPhase::Ended, at - 25.0, y + 2.0);
}
