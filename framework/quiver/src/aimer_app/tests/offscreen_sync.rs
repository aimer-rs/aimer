//! A layout change that reaches rows scrolled out of view leaves what is below
//! those rows until they come into view.
//!
//! Each scene runs in two applications, one with scoped synchronization turned
//! off, and every node on screen must agree after every step: the postponed
//! rows are never seen stale.

use super::*;

use aimer_container::{Direction, Resizable};

use crate::handler::SyncCounts;
use aimer_utils::FrozenClock;

use std::time::Duration;

use std::cell::RefCell;

use aimer_widget::StateUpdater;

type Updater = Rc<RefCell<Option<StateUpdater<SplitState>>>>;

/// A row that can split into more parts than it was built with.
struct Split {
    updater: Updater,
}

struct SplitState {
    parts: usize,
    updater: Updater,
}

impl State<Split> for SplitState {
    fn create(widget: Split) -> Self {
        Self {
            parts: 1,
            updater: widget.updater,
        }
    }

    fn on_mount(&mut self, updater: StateUpdater<Self>) {
        *self.updater.borrow_mut() = Some(updater);
    }

    fn build(this: StateView<Self>, _ctx: &BuildContext) -> impl Widget {
        Row::new().children(
            (0..this.parts)
                .map(|_| {
                    SizedBox::new()
                        .width(Dimension::Px(6.0))
                        .height(Dimension::Px(20.0))
                        .color(Color::RED)
                        .boxed()
                })
                .collect::<Vec<_>>(),
        )
    }
}

impl Widget for Split {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        StatefulElement::new_with_name::<Self, SplitState>(self, ctx, "Split", None)
            .0
            .boxed()
    }
}

/// The row of the list that can split, far below what shows.
const SPLIT_ROW: usize = 50;

const ROWS: usize = 60;
const WIDTH: u32 = 400;
const HEIGHT: u32 = 200;

/// A resizable sidebar holding a long list, beside a pane that follows it.
#[derive(Default)]
struct Sidebar {
    split: Updater,
}

impl Widget for Sidebar {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        let rows = (0..ROWS)
            .map(|index| {
                if index == SPLIT_ROW {
                    return Split {
                        updater: self.split.clone(),
                    }
                    .boxed();
                }
                // A row fills the sidebar, and so does what is inside it, so the
                // drag changes what every row and its content record.
                aimer_container::Container::new()
                    .color(Color::Rgb(40, 40, 60 + (index % 4) as u8 * 30))
                    .padding(aimer_style::LayoutSpacing::horizontal(4))
                    .child(
                        aimer_container::Container::new()
                            .color(Color::Rgb(90, 60, 60))
                            .child(SizedBox::new().height(Dimension::Px(20.0))),
                    )
                    .boxed()
            })
            .collect::<Vec<_>>();
        Row::new()
            .children(vec![
                Resizable::new()
                    .width(80.0)
                    .height(f32::MAX)
                    .min_width(40.0)
                    .max_width(300.0)
                    .handle_thickness(10.0)
                    .direction(Direction::RIGHT)
                    .child(
                        Scrollable::new()
                            .vertical_scroll_bar(None)
                            .child(Column::new().children(rows)),
                    )
                    .boxed(),
                aimer_flex::Expanded::new()
                    .child(
                        aimer_container::Container::new()
                            .color(Color::Rgb(160, 160, 200))
                            .child(SizedBox::new()),
                    )
                    .boxed(),
            ])
            .to_element(ctx)
    }
}

type App = HeadlessAimerApp<aimer_modal::ModalHost<Sidebar>>;

/// Every element in tree order with its node's world bounds and recording,
/// `None` for one whose node lies entirely outside the window.
fn on_screen(app: &App) -> Vec<Option<(Rect, String)>> {
    fn go(element: &dyn Element, app: &App, out: &mut Vec<Option<(Rect, String)>>) {
        let tree = app.app.render_tree();
        let state = app.app.render_node_for_element(element.id()).and_then(|node| {
            let bounds = tree.element_bounds(node).ok()?;
            let visible = bounds.x < WIDTH as f32
                && bounds.y < HEIGHT as f32
                && bounds.x + bounds.width > 0.0
                && bounds.y + bounds.height > 0.0;
            visible.then(|| {
                let recording = tree
                    .draw_list_snapshot(node)
                    .map(|snapshot| format!("{:?}", snapshot.commands))
                    .unwrap_or_default();
                (bounds, recording)
            })
        });
        out.push(state);
        element.visit_retained_children(&mut |_, child| go(child, app, out));
    }
    let mut out = Vec::new();
    go(app.app.widget_root.as_ref().expect("mounted").as_ref(), app, &mut out);
    out
}

fn start(scoped_sync_disabled: bool) -> App {
    start_with(scoped_sync_disabled, Sidebar::default())
}

fn start_with(scoped_sync_disabled: bool, sidebar: Sidebar) -> App {
    let mut app = AimerApp::start_headless_with(
        sidebar,
        HeadlessOptions {
            size: PhysicalSize::new(WIDTH, HEIGHT),
            scale_factor: 1.0,
        },
    );
    app.app.render_tree.scoped_sync_disabled = scoped_sync_disabled;
    app.pump_frames(3);
    app
}

fn cursor_to(app: &mut App, x: f64, y: f64) {
    app.send_window_event(WindowEvent::CursorMoved {
        device_id: DeviceId::dummy(),
        position: PhysicalPosition::new(x, y),
    });
}

fn press(app: &mut App, state: winit::event::ElementState) {
    app.send_window_event(WindowEvent::MouseInput {
        device_id: DeviceId::dummy(),
        state,
        button: winit::event::MouseButton::Left,
    });
}

/// Drags the sidebar wider in `steps` steps, then scrolls the list down in
/// `notches` wheel notches, returning what is on screen after every frame and
/// the synchronization counts the steps added.
fn run(scoped_sync_disabled: bool, steps: u32, notches: u32) -> (Vec<Vec<Option<(Rect, String)>>>, SyncCounts) {
    run_with(scoped_sync_disabled, steps, notches, Duration::ZERO)
}

/// One frame of a 60 Hz display, on the scroll clock.
const FRAME: Duration = Duration::from_nanos(16_666_667);

/// [`run`], where every scrolling frame also takes `frame_cost` of real time.
///
/// The scroll clock is frozen and moves one [`FRAME`] per rendered frame, so
/// how many frames a notch glides for is the same on every machine: a headless
/// frame has no display pacing it, and the wall clock would otherwise decide.
fn run_with(
    scoped_sync_disabled: bool,
    steps: u32,
    notches: u32,
    frame_cost: Duration,
) -> (Vec<Vec<Option<(Rect, String)>>>, SyncCounts) {
    let clock = FrozenClock::install();
    let mut app = start(scoped_sync_disabled);
    cursor_to(&mut app, 78.0, 100.0);
    app.pump_frames(2);
    press(&mut app, winit::event::ElementState::Pressed);
    app.pump_frames(2);
    let before = app.app.render_tree.sync_counts;
    let mut frames = Vec::new();
    for step in 1..=steps {
        cursor_to(&mut app, 78.0 + f64::from(step) * 15.0, 100.0);
        app.render_frame();
        frames.push(on_screen(&app));
    }
    press(&mut app, winit::event::ElementState::Released);
    app.pump_frames(2);
    // Over the list, which is now wider than where the drag started.
    cursor_to(&mut app, 30.0, 100.0);
    app.pump_frames(1);
    for _ in 0..notches {
        app.send_window_event(WindowEvent::MouseWheel {
            device_id: DeviceId::dummy(),
            delta: MouseScrollDelta::PixelDelta(PhysicalPosition::new(0.0, -90.0)),
            phase: TouchPhase::Moved,
        });
        let mut settled = 0;
        while app.app.scroll_smoother.is_active() || settled == 0 {
            std::thread::sleep(frame_cost);
            clock.advance(FRAME);
            app.render_frame();
            frames.push(on_screen(&app));
            settled += 1;
            assert!(settled < 120, "the scroll never settled");
        }
    }
    let after = app.app.render_tree.sync_counts;
    (
        frames,
        SyncCounts {
            full: after.full - before.full,
            scoped: after.scoped - before.scoped,
            climbed: after.climbed - before.climbed,
            postponed: after.postponed - before.postponed,
        },
    )
}

#[test]
fn rows_out_of_view_are_left_for_later_and_never_seen_stale() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let (scoped, counts) = run(false, 4, 6);
    let (full, _) = run(true, 4, 6);
    assert_eq!(scoped.len(), full.len(), "both applications drew the same frames");
    for (frame, (scoped, full)) in scoped.iter().zip(&full).enumerate() {
        assert_eq!(scoped, full, "frame {frame}: what is on screen diverged");
    }
    assert_ne!(full[0], full[3], "the drag changed what is on screen");
    assert_ne!(full[3], full[full.len() - 1], "the scroll brought other rows into view");
    assert!(
        counts.postponed > 0,
        "the drag left the rows out of view for later: {counts:?}"
    );
    assert_eq!(counts.full, 0, "and needed no full synchronization: {counts:?}");
}

/// A slow machine must not change how long a scroll glides for, or two
/// applications driven the same way would draw a different number of frames.
#[test]
fn the_frames_a_scroll_takes_do_not_depend_on_how_long_a_frame_runs() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let (fast, _) = run(false, 4, 6);
    let (slow, _) = run_with(false, 4, 6, Duration::from_millis(12));
    assert_eq!(fast.len(), slow.len(), "a slow machine drew the same frames");
}

/// Past the end of the list the edge springs back, and that spring integrates
/// over the time between frames: on a slow machine it must land on the same
/// frames, not on whichever ones the wall clock happened to hand it.
#[test]
fn an_overscrolled_list_springs_back_the_same_on_a_slow_machine() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    // 20 notches carry the list well past its 1000 px of travel on any target.
    let (fast, _) = run(false, 4, 20);
    let (slow, _) = run_with(false, 4, 20, Duration::from_millis(12));
    assert_eq!(fast.len(), slow.len(), "a slow machine drew the same frames");
    for (frame, (fast, slow)) in fast.iter().zip(&slow).enumerate() {
        assert_eq!(fast, slow, "frame {frame}: a slow machine drew something else");
    }
}

#[test]
fn a_row_rebuilt_out_of_view_during_a_layout_change_gets_its_nodes() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let split = Updater::default();
    let mut app = start_with(false, Sidebar { split: split.clone() });
    cursor_to(&mut app, 78.0, 100.0);
    app.pump_frames(2);
    press(&mut app, winit::event::ElementState::Pressed);
    app.pump_frames(2);
    let before = app.app.render_tree.sync_counts;

    // The far row grows parts in the very frame the drag moves the list.
    split
        .borrow()
        .expect("the split row was mounted")
        .set_state(|state| state.parts = 3);
    cursor_to(&mut app, 110.0, 100.0);
    app.render_frame();

    let after = app.app.render_tree.sync_counts;
    assert!(
        after.postponed > before.postponed,
        "the drag left other rows for later: {after:?}"
    );
    let mut missing = Vec::new();
    fn go(element: &dyn Element, app: &App, missing: &mut Vec<&'static str>) {
        if app.app.render_node_for_element(element.id()).is_none() {
            missing.push(element.name());
        }
        element.visit_retained_children(&mut |_, child| go(child, app, missing));
    }
    go(
        app.app.widget_root.as_ref().expect("mounted").as_ref(),
        &app,
        &mut missing,
    );
    assert!(missing.is_empty(), "elements without a render node: {missing:?}");
}
