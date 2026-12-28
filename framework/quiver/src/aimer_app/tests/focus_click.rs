//! Clicking a `Focusable` region gives its `FocusNode` the keyboard, including
//! when the region sits below a forwarding element such as `AnimatedTheme`.

use super::*;

use aimer_widget::{AnyWidget, Focusable};
use winit::event::ElementState;

fn click(app: &mut HeadlessAimerApp<impl Widget + 'static>, x: f64, y: f64) {
    app.send_window_event(WindowEvent::CursorMoved {
        device_id: DeviceId::dummy(),
        position: PhysicalPosition::new(x, y),
    });
    for state in [ElementState::Pressed, ElementState::Released] {
        app.send_window_event(WindowEvent::MouseInput {
            device_id: DeviceId::dummy(),
            state,
            button: winit::event::MouseButton::Left,
        });
    }
}

fn focus_at_scale(scale: f64) {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let node = FocusNode::new();
    let root = Column::new().children([
        Focusable::new()
            .node(node.clone())
            .box_child(SizedBox::new().width(100.0).height(40.0)),
        SizedBox::new().width(100.0).height(40.0).boxed(),
    ]);
    let mut app = AimerApp::start_headless_with(
        root,
        HeadlessOptions {
            size: PhysicalSize::new((300.0 * scale) as u32, (400.0 * scale) as u32),
            scale_factor: scale,
        },
    );
    app.pump_frames(3);
    assert!(!node.has_focus());

    click(&mut app, 20.0 * scale, 20.0 * scale);
    app.pump_frames(3);
    assert!(
        node.has_focus(),
        "a click inside the region must focus it at scale {}",
        scale
    );
}

#[test]
fn clicking_a_focusable_region_focuses_its_node() {
    focus_at_scale(1.0);
}

#[test]
fn clicking_a_focusable_region_focuses_its_node_on_a_retina_display() {
    focus_at_scale(2.0);
}

#[test]
fn clicking_a_focusable_region_under_an_animated_theme_focuses_its_node() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let node = FocusNode::new();
    let root = aimer_style::AnimatedTheme::new()
        .data(aimer_style::ThemeData::default())
        .child(
            Column::new().children([
                Focusable::new()
                    .node(node.clone())
                    .box_child(SizedBox::new().width(100.0).height(40.0)),
                SizedBox::new().width(100.0).height(40.0).boxed(),
            ]),
        );
    let mut app = AimerApp::start_headless_with(
        root,
        HeadlessOptions {
            size: PhysicalSize::new(300, 400),
            scale_factor: 1.0,
        },
    );
    app.pump_frames(3);
    click(&mut app, 20.0, 20.0);
    app.pump_frames(3);
    assert!(node.has_focus(), "a click under an AnimatedTheme must focus the region");
}

/// A focused region at the top, `below` under it from y = 40, and nothing under that.
fn click_with_focus_above(wrap: impl FnOnce(AnyWidget) -> AnyWidget, below: AnyWidget, y: f64) -> bool {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let node = FocusNode::new();
    let root = wrap(
        Column::new()
            .children([
                Focusable::new()
                    .node(node.clone())
                    .box_child(SizedBox::new().width(100.0).height(40.0)),
                below,
            ])
            .boxed(),
    );
    let mut app = AimerApp::start_headless_with(
        root,
        HeadlessOptions {
            size: PhysicalSize::new(300, 400),
            scale_factor: 1.0,
        },
    );
    app.pump_frames(3);
    click(&mut app, 20.0, 20.0);
    app.pump_frames(3);
    assert!(node.has_focus(), "the region must own focus before the second click");
    click(&mut app, 20.0, y);
    app.pump_frames(3);
    node.has_focus()
}

fn counting_button(presses: &Rc<Cell<usize>>) -> AnyWidget {
    let presses = presses.clone();
    aimer_input::button::Button::new()
        .on_press(move || presses.set(presses.get() + 1))
        .box_child(SizedBox::new().width(100.0).height(40.0))
}

#[test]
fn pressing_a_button_leaves_the_keyboard_with_its_owner() {
    let presses = Rc::new(Cell::new(0));
    assert!(click_with_focus_above(|root| root, counting_button(&presses), 60.0));
    assert_eq!(presses.get(), 1);
}

#[test]
fn pressing_a_button_under_an_animated_theme_leaves_the_keyboard_with_its_owner() {
    let presses = Rc::new(Cell::new(0));
    let themed = |root| {
        aimer_style::AnimatedTheme::new()
            .data(aimer_style::ThemeData::default())
            .child(root)
            .boxed()
    };
    assert!(click_with_focus_above(themed, counting_button(&presses), 60.0));
    assert_eq!(presses.get(), 1);
}

#[test]
fn pressing_a_button_in_a_scroll_view_leaves_the_keyboard_with_its_owner() {
    let presses = Rc::new(Cell::new(0));
    let scrolled = |root| Scrollable::new().axis(ScrollAxis::Vertical).child(root).boxed();
    assert!(click_with_focus_above(scrolled, counting_button(&presses), 60.0));
    assert_eq!(presses.get(), 1);
}

#[test]
fn pressing_a_text_button_leaves_the_keyboard_with_its_owner() {
    let presses = Rc::new(Cell::new(0));
    let counter = presses.clone();
    let button = aimer_text::TextButton::new("A label wide enough to hit")
        .on_press(move || counter.set(counter.get() + 1))
        .boxed();
    assert!(click_with_focus_above(|root| root, button, 48.0));
    assert_eq!(presses.get(), 1);
}

#[test]
fn pressing_empty_space_still_takes_the_keyboard_away() {
    let presses = Rc::new(Cell::new(0));
    assert!(!click_with_focus_above(|root| root, counting_button(&presses), 300.0));
    assert_eq!(presses.get(), 0);
}

#[test]
fn pressing_a_button_inside_a_focusable_region_focuses_that_region() {
    let presses = Rc::new(Cell::new(0));
    let inner = FocusNode::new();
    // The box gives the region its bounds.
    let region = Focusable::new()
        .node(inner.clone())
        .box_child(SizedBox::new().width(100.0).height(40.0).child(counting_button(&presses)));
    assert!(!click_with_focus_above(|root| root, region, 60.0));
    assert!(inner.has_focus());
    assert_eq!(presses.get(), 1);
}
