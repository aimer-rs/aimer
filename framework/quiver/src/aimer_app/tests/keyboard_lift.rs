//! The field a person types in is never left under the on-screen keyboard: where nothing
//! around it makes room or scrolls, the window moves the page, or the dialog, up.

use std::time::Duration;

use super::*;

use aimer_container::KeyboardAvoiding;
use aimer_flex::Expanded;
use aimer_modal::Modal;
use aimer_scroll::ScrollAxis;
use aimer_utils::FrozenClock;
use aimer_widget::{KeyboardInsets, set_keyboard_insets};
use winit::event::Touch;

const HEIGHT: f32 = 400.0;
const KEYBOARD: f32 = 200.0;
const RISE: Duration = Duration::from_millis(250);

struct Page<W: Widget + 'static> {
    app: HeadlessAimerApp<W>,
    clock: FrozenClock,
}

impl<W: Widget + 'static> Drop for Page<W> {
    fn drop(&mut self) {
        set_keyboard_insets(KeyboardInsets::HIDDEN);
    }
}

fn open(root: impl Widget + 'static) -> Page<impl Widget + 'static> {
    set_keyboard_insets(KeyboardInsets::HIDDEN);
    let clock = FrozenClock::install();
    let mut app = AimerApp::start_headless_with(
        root,
        HeadlessOptions {
            size: PhysicalSize::new(300, HEIGHT as u32),
            scale_factor: 1.0,
        },
    );
    app.pump_frames(4);
    Page { app, clock }
}

impl<W: Widget + 'static> Page<W> {
    fn keyboard(&mut self, height: f32) {
        set_keyboard_insets(KeyboardInsets::new(height, RISE));
        self.app.pump_frames(1);
    }

    fn step(&mut self, millis: u64) {
        self.clock.advance(Duration::from_millis(millis));
        self.app.pump_frames(1);
    }

    fn settle(&mut self) {
        for _ in 0..40 {
            self.step(50);
        }
    }

    /// The top and the bottom of every text field in the window, in document order.
    fn fields(&self) -> Vec<(f32, f32)> {
        self.places("TextField")
    }

    fn places(&self, name: &str) -> Vec<(f32, f32)> {
        fn go<W: Widget + 'static>(
            element: &dyn Element,
            name: &str,
            app: &HeadlessAimerApp<W>,
            found: &mut Vec<(f32, f32)>,
        ) {
            if element.name() == name
                && let Some(node) = app.app.render_node_for_element(element.id())
                && let Ok(bounds) = app.app.render_tree().element_bounds(node)
            {
                found.push((bounds.y, bounds.y + bounds.height));
                return;
            }
            element.visit_retained_children(&mut |_, child| go(child, name, app, found));
        }
        let mut found = Vec::new();
        go(self.app.app.widget_root.as_ref().expect("mounted").as_ref(), name, &self.app, &mut found);
        found
    }

    fn tap(&mut self, x: f32, y: f32) {
        for phase in [TouchPhase::Started, TouchPhase::Ended] {
            self.app.send_window_event(WindowEvent::Touch(Touch {
                device_id: DeviceId::dummy(),
                phase,
                location: PhysicalPosition::new(f64::from(x), f64::from(y)),
                force: None,
                id: 1,
            }));
            self.app.pump_frames(1);
        }
    }
}

fn gap(height: f32) -> aimer_widget::AnyWidget {
    SizedBox::new().height(height).boxed()
}

fn field(auto_focus: bool) -> aimer_widget::AnyWidget {
    SizedBox::new()
        .height(40.0)
        .box_child(TextField::new().auto_focus(auto_focus))
        .boxed()
}

/// A page that does nothing about the keyboard, with a field at `top`.
fn plain(top: f32) -> impl Widget + 'static {
    Column::new().children([gap(top), field(true)])
}

#[test]
fn a_field_of_a_plain_page_rises_with_the_keyboard_and_comes_back() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let mut page = open(plain(300.0));
    let rest = page.fields()[0];
    page.keyboard(KEYBOARD);
    page.step(16);
    page.step(80);
    let (_, midway) = page.fields()[0];
    assert!(HEIGHT - KEYBOARD < midway && midway < rest.1, "it goes with the keyboard: {midway}");
    page.settle();
    let (top, bottom) = page.fields()[0];
    assert!(top > 100.0 && bottom <= HEIGHT - KEYBOARD, "{top}..{bottom}, and no further than needed");

    page.keyboard(0.0);
    page.settle();
    assert_eq!(page.fields()[0], rest);
}

/// The keyboard is quick at first. A page that is slower is covered on the way.
#[test]
fn the_page_keeps_pace_with_the_keyboard() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let mut page = open(plain(300.0));
    let (_, rest) = page.fields()[0];
    page.keyboard(KEYBOARD);
    page.step(50);
    let (_, soon) = page.fields()[0];
    page.settle();
    let (_, end) = page.fields()[0];
    let done = (rest - soon) / (rest - end);
    // A fifth of the time, in which the system's keyboard goes over half of its way.
    assert!((0.4..0.7).contains(&done), "{done}");
}

#[test]
fn a_field_above_the_keyboard_stays() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let mut page = open(plain(80.0));
    let rest = page.fields();
    page.keyboard(KEYBOARD);
    page.settle();
    assert_eq!(page.fields(), rest);
}

/// What is seen and what is pressed are in one place, and the page follows the focus.
#[test]
fn a_lifted_page_is_pressed_where_it_is_and_follows_the_focus() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let (first, second) = (TextEditingController::with_text("first"), TextEditingController::with_text("second"));
    let at = |controller: &TextEditingController, auto: bool| {
        SizedBox::new()
            .height(40.0)
            .box_child(TextField::new().auto_focus(auto).controller(controller.clone()))
            .boxed()
    };
    let mut page = open(Column::new().children([gap(200.0), at(&first, false), gap(60.0), at(&second, true)]));
    page.keyboard(KEYBOARD);
    page.settle();
    let lifted = page.fields();
    assert!(lifted[1].1 <= HEIGHT - KEYBOARD, "{lifted:?}");

    page.tap(150.0, (lifted[0].0 + lifted[0].1) / 2.0);
    page.settle();
    page.app.send_window_event(WindowEvent::Ime(winit::event::Ime::Commit("!".into())));
    page.settle();
    assert_eq!((first.value().text().len(), second.value().text().len()), (6, 6), "the press went to the first field");
    let back = page.fields();
    assert!(back[0].1 <= HEIGHT - KEYBOARD, "{back:?}");
    assert!(back[0].0 > lifted[0].0, "this field needs less of a lift: {back:?}");
}

#[test]
fn a_page_that_avoids_the_keyboard_itself_is_not_moved_twice() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let mut page = open(KeyboardAvoiding::new().child(Column::new().children([
        Expanded::new().child(SizedBox::new()).boxed(),
        field(true),
    ])));
    page.keyboard(KEYBOARD);
    let mut before = page.fields()[0].1;
    for _ in 0..60 {
        page.step(16);
        let bottom = page.fields()[0].1;
        assert!(bottom <= before && bottom >= HEIGHT - KEYBOARD, "{before} then {bottom}");
        before = bottom;
    }
    assert_eq!(before, HEIGHT - KEYBOARD);
}

#[test]
fn a_scroll_view_scrolls_the_whole_field_clear_and_the_page_stays() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let controller = ScrollController::new();
    let area = SizedBox::new()
        .height(120.0)
        .box_child(TextArea::new().auto_focus(true).expand(true))
        .boxed();
    let mut page = open(
        Scrollable::new()
            .controller(controller.clone())
            .child(Column::new().children([gap(180.0), area, gap(600.0)])),
    );
    let view = page.places("Scrollable");
    page.keyboard(KEYBOARD);
    page.settle();
    let (top, bottom) = page.fields()[0];
    assert!(top >= 0.0 && bottom <= HEIGHT - KEYBOARD, "all of the area shows, not only its caret: {top}..{bottom}");
    assert!(controller.offset().y > 0.0);
    assert_eq!(page.places("Scrollable"), view, "the scroll view did it");
}

#[test]
fn a_scroll_view_that_cannot_lift_a_field_leaves_it_to_the_window() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let sideways = Scrollable::new()
        .axis(ScrollAxis::Horizontal)
        .child(SizedBox::new().width(600.0).height(40.0).box_child(field(true)));
    let low = Scrollable::new().child(Column::new().children([field(true), gap(200.0)]));
    for (name, view) in [("sideways", sideways.boxed()), ("under the keyboard", low.boxed())] {
        let mut page = open(Column::new().children([gap(300.0), SizedBox::new().height(60.0).box_child(view).boxed()]));
        page.keyboard(KEYBOARD);
        page.settle();
        let (_, bottom) = page.fields()[0];
        assert!(bottom <= HEIGHT - KEYBOARD, "{name}: {bottom}");
    }
}

#[test]
fn a_dialog_with_a_field_moves_into_the_room_that_is_left_and_the_page_stays() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let mut page = open(Column::new().children([gap(20.0), gap(20.0)]));
    let behind = page.places("Column");
    let _handle = Modal::new()
        .child(
            SizedBox::new()
                .width(200.0)
                .height(160.0)
                .box_child(Column::new().children([field(true), gap(120.0)])),
        )
        .show();
    page.app.pump_frames(4);
    assert_eq!(page.fields()[0].0, 120.0, "in the middle of the window");
    page.keyboard(KEYBOARD);
    page.settle();
    assert_eq!(page.fields()[0].0, 20.0, "in the middle of what the keyboard leaves");
    assert_eq!(page.places("Column")[0], behind[0]);
    page.keyboard(0.0);
    page.settle();
    assert_eq!(page.fields()[0].0, 120.0);
}

#[test]
fn of_an_area_that_is_too_tall_the_line_of_the_caret_shows() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let text: String = (0..14).map(|line| format!("{line}\n")).collect();
    let controller = TextEditingController::with_text(&text);
    let mut page = open(TextArea::new().auto_focus(true).expand(true).controller(controller.clone()));
    controller.select(text.len(), text.len());
    page.app.pump_frames(3);
    page.keyboard(KEYBOARD);
    page.settle();
    let at_the_end = page.fields()[0].0;
    assert!((-KEYBOARD..-20.0).contains(&at_the_end), "the last line is above the keyboard: {at_the_end}");
    controller.select(0, 0);
    page.settle();
    assert_eq!(page.fields()[0].0, 0.0, "the first one needs no lift");
}

#[test]
fn a_field_at_the_very_bottom_ends_on_the_keyboard_without_a_gap() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let mut page = open(plain(360.0));
    page.keyboard(KEYBOARD);
    page.settle();
    assert_eq!(page.fields()[0].1, HEIGHT - KEYBOARD);
}

#[test]
fn a_tall_dialog_stays_below_the_status_bar() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let mut page = open(gap(20.0));
    aimer_widget::set_safe_area_insets(aimer_widget::SafeAreaInsets {
        top: 40.0,
        ..aimer_widget::SafeAreaInsets::ZERO
    });
    let _handle = Modal::new()
        .child(
            SizedBox::new()
                .width(200.0)
                .height(150.0)
                .box_child(Column::new().children([field(false), gap(110.0)])),
        )
        .show();
    page.app.pump_frames(4);
    page.tap(150.0, 145.0);
    page.keyboard(KEYBOARD);
    page.settle();
    let top = page.fields()[0].0;
    aimer_widget::set_safe_area_insets(aimer_widget::SafeAreaInsets::ZERO);
    assert_eq!(top, 40.0);
}

#[test]
fn a_floating_panel_stays_above_the_keyboard() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let mut page = open(gap(20.0));
    let anchor = aimer_modal::AnchorHandle::new();
    anchor.set_bounds(aimer_attribute::Bounds::new(20.0, 270.0, 100.0, 20.0));
    let _handle = aimer_modal::Floating::new()
        .anchor(anchor)
        .child(SizedBox::new().width(100.0).height(60.0).box_child(field(false)))
        .show();
    page.app.pump_frames(4);
    assert!(page.fields()[0].0 >= 290.0);
    page.keyboard(KEYBOARD);
    page.settle();
    assert!(page.fields()[0].1 <= HEIGHT - KEYBOARD, "{:?}", page.fields());
}

/// Focus, keyboard and time in any order: at rest the field in use shows, and without a
/// keyboard everything is where it was.
#[test]
fn any_order_of_focus_and_keyboard_ends_with_the_field_in_sight() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    for seed in [1_u64, 7, 42, 2026] {
        let mut state = seed;
        let mut next = move |below: u64| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state % below
        };
        let mut page = open(Column::new().children([gap(60.0), field(true), gap(90.0), field(false), gap(80.0), field(false)]));
        let rest = page.fields();
        let (mut focused, mut keyboard) = (0, 0.0);
        for step in 0..60 {
            match next(4) {
                0 => {
                    let wanted = next(3) as usize;
                    let (top, bottom) = page.fields()[wanted];
                    let middle = (top + bottom) / 2.0;
                    if middle > 0.0 && middle < HEIGHT - keyboard {
                        page.tap(150.0, middle);
                        focused = wanted;
                    }
                }
                1 => {
                    keyboard = [0.0, 120.0, 200.0, 260.0][next(4) as usize];
                    page.keyboard(keyboard);
                }
                _ => page.step(next(120)),
            }
            if next(5) == 0 {
                page.settle();
                let now = page.fields();
                let (top, bottom) = now[focused];
                assert!(top >= 0.0 && bottom <= HEIGHT - keyboard, "seed {seed} step {step}: {top}..{bottom} over {keyboard}");
                if keyboard == 0.0 {
                    assert_eq!(now, rest, "seed {seed} step {step}");
                }
            }
        }
    }
}
