//! A knob held still at the edge of a field scrolls the text of the field, and the page
//! once the field is at its end.

use super::*;

use winit::event::Touch;

const FIELD_TOP: f32 = 100.0;
const FIELD_HEIGHT: f32 = 160.0;
const LINE: usize = 11;
/// More frames than any of these scrolls takes, however fast the machine draws them.
const FRAME_LIMIT: usize = 20_000;

pub(super) fn touch(app: &mut HeadlessAimerApp<impl Widget + 'static>, phase: TouchPhase, x: f32, y: f32) {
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

fn pump_until(app: &mut HeadlessAimerApp<impl Widget + 'static>, what: &str, done: impl Fn() -> bool) {
    for _ in 0..FRAME_LIMIT {
        if done() {
            return;
        }
        app.pump_frames(1);
    }
    panic!("{what}: nothing happened in {FRAME_LIMIT} frames");
}

/// A field of `lines` lines in a page that scrolls, with the first word of its second
/// line selected by touch and a finger holding the end knob at the returned position.
pub(super) fn holding_the_end_knob(
    lines: usize,
) -> (
    HeadlessAimerApp<impl Widget + 'static>,
    TextEditingController,
    ScrollController,
    (f32, f32),
) {
    let text: String = (0..lines).map(|line| format!("text {line:05}\n")).collect();
    let (controller, page) = (TextEditingController::with_text(&text), ScrollController::new());
    let root = Scrollable::new().controller(page.clone()).child(Column::new().children([
        SizedBox::new().height(FIELD_TOP).boxed(),
        SizedBox::new()
            .height(FIELD_HEIGHT)
            .box_child(TextArea::new().controller(controller.clone()).expand(true))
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
    // A field opens at its caret, which is at the end of the text.
    controller.select(0, 0);
    app.pump_frames(3);
    let (x, y) = (10.0, FIELD_TOP + 45.0);
    // Where the word ends is not known here, so the finger tries along the line.
    for step in (0..12).rev() {
        for _ in 0..2 {
            touch(&mut app, TouchPhase::Started, x, y);
            touch(&mut app, TouchPhase::Ended, x, y);
        }
        let (start, end) = selection(&controller);
        assert!(start % LINE == 0 && end == start + 4, "a word at the start of a line: {start}..{end}");
        let at = (x + step as f32 * 6.0, y + 6.0);
        touch(&mut app, TouchPhase::Started, at.0, at.1);
        touch(&mut app, TouchPhase::Moved, at.0 + 20.0, at.1);
        let (from, to) = selection(&controller);
        if from == start && to > end && to < start + LINE {
            return (app, controller, page, (at.0 + 20.0, at.1));
        }
        touch(&mut app, TouchPhase::Ended, at.0 + 20.0, at.1);
        touch(&mut app, TouchPhase::Started, 150.0, 350.0);
        touch(&mut app, TouchPhase::Ended, 150.0, 350.0);
    }
    panic!("the end knob was never grabbed");
}

fn a_knob_held_at_the_bottom_scrolls(lines: usize, then_the_page: bool) {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let (mut app, controller, page, (x, y)) = holding_the_end_knob(lines);
    let (from, held_at) = selection(&controller);

    // Where nothing is to scroll, holding still changes nothing.
    app.pump_frames(20);
    assert_eq!(selection(&controller), (from, held_at));

    let bottom = FIELD_TOP + FIELD_HEIGHT - 6.0;
    touch(&mut app, TouchPhase::Moved, x, bottom);
    let (start, reached) = selection(&controller);
    assert_eq!(start, from);
    assert!(reached < 20 * LINE, "only what shows: {reached}");
    // The finger does not move any more.
    pump_until(&mut app, "the field", || selection(&controller).1 > reached + 25 * LINE);
    assert_eq!(selection(&controller).0, from, "the other end stays");
    assert_eq!(page.offset().y, 0.0, "the field has more to show");

    // Rests in the middle, scrolls back at the top.
    touch(&mut app, TouchPhase::Moved, x, y + 30.0);
    let rested = selection(&controller);
    app.pump_frames(20);
    assert_eq!(selection(&controller), rested);
    touch(&mut app, TouchPhase::Moved, x, FIELD_TOP + 4.0);
    let up = selection(&controller).1;
    pump_until(&mut app, "back up", || selection(&controller).1 + 5 * LINE < up);

    if then_the_page {
        touch(&mut app, TouchPhase::Moved, x, 395.0);
        pump_until(&mut app, "the page", || page.offset().y > 50.0);
        assert_eq!(selection(&controller).0, from);
        assert!(selection(&controller).1 >= (lines - 1) * LINE, "the field went to its end first");
    }
    touch(&mut app, TouchPhase::Ended, x, bottom);
    app.pump_frames(2);
    let lifted = selection(&controller);
    app.pump_frames(20);
    assert_eq!(selection(&controller), lifted, "a lifted finger scrolls nothing");
}

#[test]
fn a_knob_held_at_the_bottom_scrolls_the_field_and_then_the_page() {
    a_knob_held_at_the_bottom_scrolls(80, true);
}

/// A field that lays out only a window of its text has the selection to itself.
#[test]
fn a_knob_held_at_the_bottom_scrolls_a_field_of_a_long_text() {
    a_knob_held_at_the_bottom_scrolls(30_000, false);
}

/// A field of one line scrolls sideways, and follows its caret otherwise.
#[test]
fn a_knob_held_at_the_end_of_a_single_line_scrolls_it() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let text = "word ".repeat(20);
    let controller = TextEditingController::with_text(&text);
    let root = Column::new().children([
        SizedBox::new().height(FIELD_TOP).boxed(),
        SizedBox::new()
            .width(200.0)
            .height(40.0)
            .box_child(TextField::new().controller(controller.clone()))
            .boxed(),
    ]);
    let mut app = AimerApp::start_headless_with(
        root,
        HeadlessOptions {
            size: PhysicalSize::new(300, 400),
            scale_factor: 1.0,
        },
    );
    app.pump_frames(3);
    controller.select(0, 0);
    app.pump_frames(3);
    let (x, y) = (45.0, FIELD_TOP + 20.0);
    for _ in 0..2 {
        touch(&mut app, TouchPhase::Started, x, y);
        touch(&mut app, TouchPhase::Ended, x, y);
    }
    let word = selection(&controller);
    assert_eq!(word.1 - word.0, 4);
    let mut grabbed = false;
    for step in (0..14).rev() {
        let at = x - 10.0 + step as f32 * 6.0;
        touch(&mut app, TouchPhase::Started, at, y + 4.0);
        touch(&mut app, TouchPhase::Moved, at + 30.0, y + 4.0);
        let now = selection(&controller);
        grabbed = now.0 == word.0 && now.1 > word.1;
        if grabbed {
            break;
        }
        touch(&mut app, TouchPhase::Ended, at + 30.0, y + 4.0);
        touch(&mut app, TouchPhase::Started, 150.0, 350.0);
        touch(&mut app, TouchPhase::Ended, 150.0, 350.0);
        for _ in 0..2 {
            touch(&mut app, TouchPhase::Started, x, y);
            touch(&mut app, TouchPhase::Ended, x, y);
        }
    }
    assert!(grabbed, "the end knob was never grabbed");

    touch(&mut app, TouchPhase::Moved, 196.0, y + 4.0);
    let reached = selection(&controller).1;
    assert!(reached < 60, "only what shows: {reached}");
    pump_until(&mut app, "to the end", || selection(&controller).1 + 5 >= text.len());
    app.pump_frames(20);
    // Past the edge there is only the end of the text.
    touch(&mut app, TouchPhase::Moved, 260.0, y + 4.0);
    pump_until(&mut app, "the last character", || selection(&controller).1 == text.len());
    assert_eq!(selection(&controller).0, word.0, "the other end stays");
    touch(&mut app, TouchPhase::Moved, 4.0, y + 4.0);
    pump_until(&mut app, "to the start", || selection(&controller).0 == 0);
}
