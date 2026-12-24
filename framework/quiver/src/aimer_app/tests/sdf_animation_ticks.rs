//! A morph started from a button keeps ticking with no further input.
//!
//! The shape is the SDF morph page: a stateful widget owns an `SdfAnimation`,
//! a button replaces it with a new one (a new controller) and starts it inside
//! `set_state`, and an `AnimatedBuilder` on the old controller has to move over
//! to the new one and keep asking for frames until the morph ends.

use super::*;

use std::cell::RefCell;
use std::time::Duration;

use aimer_animation::{AnimatedBuilder, SdfAnimation, curves};
use aimer_shape::ShapePreset;
use aimer_widget::StateUpdater;

type Seen = Rc<RefCell<Vec<f32>>>;
type Handle = Rc<RefCell<Option<StateUpdater<MorphState>>>>;

struct Morph {
    look: Rc<Cell<f32>>,
    seen: Seen,
    handle: Handle,
}

struct MorphState {
    /// Read by the builder on every run, as the page's look sliders are.
    look: Rc<Cell<f32>>,
    animation: SdfAnimation,
    seen: Seen,
    handle: Handle,
}

impl State<Morph> for MorphState {
    fn create(widget: Morph) -> Self {
        // Opens at rest, as the page does.
        let animation = SdfAnimation::new(
            ShapePreset::Circle,
            ShapePreset::Circle,
            Duration::from_millis(400),
            curves::EASE_IN_OUT,
        );
        animation.controller().set_value(1.0);
        MorphState {
            look: widget.look,
            animation,
            seen: widget.seen,
            handle: widget.handle,
        }
    }

    fn build(this: StateView<Self>, _ctx: &BuildContext) -> impl Widget {
        *this.handle.borrow_mut() = Some(this.updater());
        let animation = this.animation.clone();
        let seen = this.seen.clone();
        let look = this.look.clone();
        AnimatedBuilder::new(this.animation.controller().clone(), move |progress| {
            seen.borrow_mut().push(animation.frame_at(progress).mix + look.get());
            SizedBox::new()
                .width(Dimension::Px(40.0))
                .height(Dimension::Px(40.0))
                .color(Color::WHITE)
        })
    }
}

impl Widget for Morph {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        StatefulElement::new_with_name::<Self, MorphState>(self, ctx, "Morph", None)
            .0
            .boxed()
    }
}

fn start(look: Rc<Cell<f32>>) -> (HeadlessAimerApp<impl Widget + 'static>, Seen, Handle) {
    let seen: Seen = Rc::default();
    let handle: Handle = Rc::default();
    let mut app = AimerApp::start_headless_with(
        Morph {
            look,
            seen: seen.clone(),
            handle: handle.clone(),
        },
        HeadlessOptions {
            size: PhysicalSize::new(200, 200),
            scale_factor: 1.0,
        },
    );
    app.pump_frames(4);
    (app, seen, handle)
}

/// Replaces the animation the way the page's buttons do, then lets frames run
/// with no input. Returns how many of `frames` were asked for by the tree.
fn morph_and_wait(app: &mut HeadlessAimerApp<impl Widget + 'static>, handle: &Handle, frames: usize) -> usize {
    let state = handle.borrow().clone().expect("the morph has a state");
    state.set_state(|state| {
        state.animation = SdfAnimation::new(
            ShapePreset::Circle,
            ShapePreset::Heart,
            Duration::from_millis(400),
            curves::EASE_IN_OUT,
        );
        state.animation.forward_from_first_tick();
    });
    let mut asked = 0;
    for _ in 0..frames {
        std::thread::sleep(Duration::from_millis(16));
        asked += app.pump_frames(1);
    }
    asked
}

#[test]
fn a_morph_started_by_set_state_ticks_without_input() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let (mut app, seen, handle) = start(Rc::default());
    // The page sits idle first.
    for _ in 0..10 {
        std::thread::sleep(Duration::from_millis(16));
        app.pump_frames(1);
    }
    seen.borrow_mut().clear();

    let asked = morph_and_wait(&mut app, &handle, 40);

    let seen = seen.borrow();
    let mut distinct: Vec<f32> = seen.clone();
    distinct.dedup();
    assert!(
        distinct.len() > 8,
        "the morph produced {} distinct values over 40 frames with no input \
         ({asked} frames were asked for): {seen:?}",
        distinct.len()
    );
    assert!(
        seen.last().is_some_and(|last| *last > 0.9),
        "the morph never reached its end: {seen:?}"
    );
}

#[test]
fn a_look_changed_while_the_morph_rests_reaches_the_picture() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let look = Rc::new(Cell::new(0.0f32));
    let (mut app, seen, handle) = start(look.clone());
    for _ in 0..5 {
        std::thread::sleep(Duration::from_millis(16));
        app.pump_frames(1);
    }
    seen.borrow_mut().clear();

    // What a slider does: write the shared value, then refresh the page.
    look.set(0.5);
    handle
        .borrow()
        .clone()
        .expect("the morph has a state")
        .set_state(|_| {});
    for _ in 0..5 {
        std::thread::sleep(Duration::from_millis(16));
        app.pump_frames(1);
    }

    assert!(
        seen.borrow().iter().any(|value| *value >= 0.5),
        "the builder never ran again after the look changed: {:?}",
        seen.borrow()
    );
}
