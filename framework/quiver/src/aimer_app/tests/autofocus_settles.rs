//! A field that focuses itself on arrival is told so by the frame that built
//! it, not by whatever input happens next.
//!
//! Focus used to be decided only while an event was dispatched. A search page
//! whose bar autofocuses therefore sat unfocused as far as its `on_focus`
//! callback went — and so did the focus animation that callback starts — until
//! the user moved the pointer or touched the screen.

use super::*;

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

fn counter() -> Arc<AtomicU32> {
    Arc::new(AtomicU32::new(0))
}

fn counting(count: &Arc<AtomicU32>) -> impl Fn(String) + 'static {
    let count = Arc::clone(count);
    move |_| {
        count.fetch_add(1, Ordering::Relaxed);
    }
}

fn headless(widget: impl Widget + 'static) -> HeadlessAimerApp<impl Widget + 'static> {
    AimerApp::start_headless_with(
        Column::new().children([widget.boxed()]),
        HeadlessOptions {
            size: PhysicalSize::new(400, 200),
            scale_factor: 1.0,
        },
    )
}

#[test]
fn an_autofocus_field_hears_it_gained_focus_without_any_input() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let gained = counter();
    let mut app = headless(TextField::new().auto_focus(true).on_focus(counting(&gained)));

    app.pump_frames(3);

    assert_eq!(
        gained.load(Ordering::Relaxed),
        1,
        "no event was sent, yet the field that focuses itself must be told"
    );
}

#[test]
fn a_field_that_does_not_autofocus_is_left_alone() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let gained = counter();
    let mut app = headless(TextField::new().on_focus(counting(&gained)));

    app.pump_frames(3);

    assert_eq!(gained.load(Ordering::Relaxed), 0);
}

#[test]
fn settling_reports_the_gain_once_however_many_frames_follow() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let gained = counter();
    let mut app = headless(TextField::new().auto_focus(true).on_focus(counting(&gained)));

    app.pump_frames(10);

    assert_eq!(gained.load(Ordering::Relaxed), 1);
}

/// What the search bar of a forum does: the field focuses itself, and its
/// `on_focus` flips the target of an implicit animation that draws the focus
/// ring. Nothing but frames passes, and the ring has to animate in anyway.
mod focus_ring {
    use super::*;

    use std::cell::RefCell;
    use std::time::Duration;

    use aimer_animation::{ImplicitAnimatedBuilder, curves};
    use aimer_widget::StateUpdater;

    struct FocusProbe {
        values: Rc<RefCell<Vec<f32>>>,
    }

    struct FocusProbeState {
        focused: bool,
        values: Rc<RefCell<Vec<f32>>>,
    }

    impl State<FocusProbe> for FocusProbeState {
        fn create(widget: FocusProbe) -> Self {
            FocusProbeState {
                focused: false,
                values: widget.values,
            }
        }

        fn build(this: StateView<Self>, _ctx: &BuildContext) -> impl Widget {
            let values = this.values.clone();
            let updater = this.updater().clone();
            ImplicitAnimatedBuilder::new(
                if this.focused { 1.0 } else { 0.0 },
                Duration::from_millis(280),
                curves::LINEAR,
                move |focus: &f32| {
                    values.borrow_mut().push(*focus);
                    let updater = updater.clone();
                    TextField::new()
                        .auto_focus(true)
                        .on_focus(move |_: String| updater.set_state(|state| state.focused = true))
                },
            )
        }
    }

    impl Widget for FocusProbe {
        fn to_element(self, ctx: &BuildContext) -> AnyElement {
            StatefulElement::new_with_name::<Self, FocusProbeState>(self, ctx, "FocusProbe", None)
                .0
                .boxed()
        }
    }

    #[test]
    fn the_focus_animation_of_an_autofocus_field_plays_without_any_input() {
        let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let values = Rc::new(RefCell::new(Vec::new()));
        let mut app = AimerApp::start_headless_with(
            FocusProbe { values: values.clone() },
            HeadlessOptions {
                size: PhysicalSize::new(400, 200),
                scale_factor: 1.0,
            },
        );

        let end = aimer_time::Instant::now() + Duration::from_millis(900);
        while aimer_time::Instant::now() < end {
            std::thread::sleep(Duration::from_millis(8));
            app.pump_frames(1);
        }

        let seen = values.borrow();
        let between = seen.iter().filter(|value| **value > 0.05 && **value < 0.95).count();
        assert!(
            between >= 5,
            "the ring never animated in: the field built with {seen:?}"
        );
        assert_eq!(seen.last().copied(), Some(1.0), "and it settles focused");
    }
}

/// A dialog dispatches on its own, apart from the page. Its fields are owed the same.
#[test]
fn an_autofocus_field_in_a_dialog_takes_focus_from_the_page_and_gives_it_back() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let (page, dialog) = (counter(), counter());
    let mut app = headless(TextField::new().auto_focus(true).on_focus(counting(&page)));
    app.pump_frames(3);
    assert_eq!(page.load(Ordering::Relaxed), 1);

    let handle = aimer_modal::Modal::new()
        .child(
            SizedBox::new()
                .width(200.0)
                .height(40.0)
                .box_child(TextField::new().auto_focus(true).on_focus(counting(&dialog))),
        )
        .show();
    app.pump_frames(4);
    assert_eq!(dialog.load(Ordering::Relaxed), 1, "no event was sent");
    app.pump_frames(4);
    assert_eq!(dialog.load(Ordering::Relaxed), 1, "and it hears of it once");
    assert_eq!(page.load(Ordering::Relaxed), 1);

    assert!(handle.dismiss());
    app.pump_frames(4);
    assert_eq!(page.load(Ordering::Relaxed), 2, "the page has it back");
}

#[test]
fn of_two_dialogs_only_the_upper_one_takes_focus() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let (lower, upper) = (counter(), counter());
    let mut app = headless(SizedBox::new());
    let show = |count| {
        aimer_modal::Modal::new()
            .child(
                SizedBox::new()
                    .width(200.0)
                    .height(40.0)
                    .box_child(TextField::new().auto_focus(true).on_focus(counting(count))),
            )
            .show()
    };
    let _lower = show(&lower);
    let handle = show(&upper);
    app.pump_frames(4);
    assert_eq!((lower.load(Ordering::Relaxed), upper.load(Ordering::Relaxed)), (0, 1));

    assert!(handle.dismiss());
    app.pump_frames(4);
    assert_eq!((lower.load(Ordering::Relaxed), upper.load(Ordering::Relaxed)), (1, 1));
}

#[test]
fn a_dialog_whose_field_does_not_ask_for_focus_gives_it_none() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let gained = counter();
    let mut app = headless(SizedBox::new());
    let _handle = aimer_modal::Modal::new()
        .child(TextField::new().on_focus(counting(&gained)))
        .show();
    app.pump_frames(4);
    assert_eq!(gained.load(Ordering::Relaxed), 0);
}
