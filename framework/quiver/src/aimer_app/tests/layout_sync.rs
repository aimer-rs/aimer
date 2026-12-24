//! A size change the layout pass can place re-synchronizes only the part of
//! the render tree it moved, and repaints only what moved.
//!
//! Each scene runs in two applications, one with scoped synchronization turned
//! off, and the bounds of every element must agree after every step. The
//! damage of the frame that shows a change must cover the old and the new
//! place of every node whose bounds or recording changed.

use super::*;

use std::cell::RefCell;

use aimer_container::{Direction, Resizable};
use aimer_widget::{AnyWidget, StateUpdater};

type Updater = Rc<RefCell<Option<StateUpdater<GrowingState>>>>;

/// A box as tall as its state says.
struct Growing {
    updater: Updater,
}

struct GrowingState {
    height: f32,
    updater: Updater,
}

impl State<Growing> for GrowingState {
    fn create(widget: Growing) -> Self {
        Self {
            height: 20.0,
            updater: widget.updater,
        }
    }

    fn on_mount(&mut self, updater: StateUpdater<Self>) {
        *self.updater.borrow_mut() = Some(updater);
    }

    fn build(this: StateView<Self>, _ctx: &BuildContext) -> impl Widget {
        SizedBox::new()
            .width(Dimension::Px(60.0))
            .height(Dimension::Px(this.height))
            .color(Color::Rgb(200, 90, 90))
    }
}

impl Widget for Growing {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        StatefulElement::new_with_name::<Self, GrowingState>(self, ctx, "Growing", None)
            .0
            .boxed()
    }
}

fn swatch(width: f32, height: f32, shade: u8) -> AnyWidget {
    SizedBox::new()
        .width(Dimension::Px(width))
        .height(Dimension::Px(height))
        .color(Color::Rgb(shade, shade, 200))
        .boxed()
}

/// Where the growing box sits.
#[derive(Clone, Copy)]
enum Place {
    /// In a column inside a fixed-size panel: the panel does not move.
    FixedPanel,
    /// In the window's column itself: everything below it moves.
    Open,
}

struct Page {
    updater: Updater,
    place: Place,
}

impl Widget for Page {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        let growing = Growing {
            updater: self.updater.clone(),
        };
        let mut rows = vec![swatch(120.0, 10.0, 40)];
        match self.place {
            Place::FixedPanel => rows.push(
                SizedBox::new()
                    .width(Dimension::Px(160.0))
                    .height(Dimension::Px(120.0))
                    .box_child(Column::new().children(vec![growing.boxed(), swatch(60.0, 10.0, 90)]))
                    .boxed(),
            ),
            Place::Open => rows.push(growing.boxed()),
        }
        rows.extend((0..12).map(|index| swatch(120.0, 8.0, 100 + index as u8)));
        Column::new().children(rows).to_element(ctx)
    }
}

type Layout = Vec<(&'static str, Option<(f32, f32, f32, f32)>, String)>;

struct Scene {
    app: HeadlessAimerApp<aimer_modal::ModalHost<Page>>,
    updater: Updater,
}

impl Scene {
    fn new(place: Place, scoped_sync_disabled: bool) -> Self {
        let updater = Updater::default();
        let mut app = AimerApp::start_headless_with(
            Page {
                updater: updater.clone(),
                place,
            },
            HeadlessOptions {
                size: PhysicalSize::new(240, 400),
                scale_factor: 1.0,
            },
        );
        app.app.render_tree.scoped_sync_disabled = scoped_sync_disabled;
        app.pump_frames(3);
        Self { app, updater }
    }

    fn grow(&mut self, height: f32) {
        self.updater
            .borrow()
            .expect("the growing box was mounted")
            .set_state(move |state| state.height = height);
    }

    fn layout(&self) -> Layout {
        let mut out = Vec::new();
        self.walk(&mut |element, node| {
            let tree = self.app.app.render_tree();
            let bounds = node
                .and_then(|node| tree.element_bounds(node).ok())
                .map(|r| (r.x, r.y, r.width, r.height));
            let recording = node
                .and_then(|node| tree.draw_list_snapshot(node).ok())
                .map(|snapshot| format!("{:?}", snapshot.commands))
                .unwrap_or_default();
            out.push((element.name(), bounds, recording));
        });
        out
    }

    /// Every node with its world bounds and what it recorded.
    fn nodes(&self) -> HashMap<RenderNodeId, (Rect, String)> {
        let mut out = HashMap::new();
        self.walk(&mut |_, node| {
            let Some(node) = node else { return };
            let tree = self.app.app.render_tree();
            let (Ok(bounds), Ok(snapshot)) = (tree.element_bounds(node), tree.draw_list_snapshot(node)) else {
                return;
            };
            out.insert(node, (bounds, format!("{:?}", snapshot.commands)));
        });
        out
    }

    fn walk(&self, visit: &mut dyn FnMut(&dyn Element, Option<RenderNodeId>)) {
        fn go(
            element: &dyn Element,
            app: &HeadlessAimerApp<aimer_modal::ModalHost<Page>>,
            visit: &mut dyn FnMut(&dyn Element, Option<RenderNodeId>),
        ) {
            visit(element, app.app.render_node_for_element(element.id()));
            element.visit_retained_children(&mut |_, child| go(child, app, visit));
        }
        go(
            self.app.app.widget_root.as_ref().expect("mounted").as_ref(),
            &self.app,
            visit,
        );
    }

    fn syncs(&self) -> (u64, u64) {
        let counts = self.app.app.render_tree.sync_counts;
        (counts.full, counts.scoped)
    }
}

/// Grows the box through `heights` in one application, recording the layout
/// after each step and the (full, scoped) synchronizations it took.
fn run(place: Place, heights: &[f32], scoped_sync_disabled: bool) -> (Vec<Layout>, (u64, u64)) {
    let mut scene = Scene::new(place, scoped_sync_disabled);
    let before = scene.syncs();
    let mut layouts = vec![scene.layout()];
    for &height in heights {
        scene.grow(height);
        scene.app.pump_frames(3);
        layouts.push(scene.layout());
    }
    let after = scene.syncs();
    (layouts, (after.0 - before.0, after.1 - before.1))
}

/// Runs `heights` in a scoped and a full-only application, asserting the same
/// layout after every step; returns the scoped one's (full, scoped) counts.
fn compare(place: Place, heights: &[f32]) -> (u64, u64) {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let (scoped, counts) = run(place, heights, false);
    let (full, reference) = run(place, heights, true);
    for (number, (scoped, full)) in scoped.iter().zip(&full).enumerate() {
        assert_eq!(scoped, full, "after step {number} the scoped application diverged");
    }
    assert_eq!(reference.1, 0, "the reference application never takes the scoped path");
    counts
}

#[test]
fn a_size_change_inside_a_fixed_panel_is_synchronized_without_the_rest_of_the_window() {
    let (full, scoped) = compare(Place::FixedPanel, &[60.0, 30.0, 90.0]);
    assert_eq!(full, 0, "no step needed the whole window collected (scoped {scoped})");
    assert!(scoped >= 3, "each step took the scoped path, saw {scoped}");
}

#[test]
fn a_size_change_that_moves_everything_below_it_stays_exact() {
    let (full, scoped) = compare(Place::Open, &[60.0, 30.0, 90.0]);
    assert_eq!(
        full, 0,
        "the window kept its shape, so nothing needed a full collection (scoped {scoped})"
    );
}

fn covers(damage: &aimer_cupid::damage_region::DamageSet, rect: Rect) -> bool {
    if rect.width <= 0.0 || rect.height <= 0.0 {
        return true;
    }
    let (left, top) = (rect.x.floor(), rect.y.floor());
    let (right, bottom) = ((rect.x + rect.width).ceil(), (rect.y + rect.height).ceil());
    damage.is_full()
        || damage.regions().iter().any(|region| {
            (region.x as f32) <= left
                && (region.y as f32) <= top
                && (region.x + region.width) as f32 >= right
                && (region.y + region.height) as f32 >= bottom
        })
}

/// Grows the box once and checks the damage of the frame that shows it.
/// Returns whether that damage was the whole window.
fn damage_after_growing(place: Place) -> bool {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let mut scene = Scene::new(place, false);
    let _ = direct_headless_frame_packet(&mut scene.app);
    let before = scene.nodes();
    scene.grow(70.0);
    let (_, packet) = direct_headless_frame_packet(&mut scene.app);
    let damage = packet.metadata().damage();
    let after = scene.nodes();
    for (node, (bounds, recording)) in &after {
        let Some((old_bounds, old_recording)) = before.get(node) else {
            assert!(
                covers(damage, *bounds),
                "added node {node:?} at {bounds:?} not repainted: {:?}",
                damage.regions()
            );
            continue;
        };
        if old_bounds != bounds || old_recording != recording {
            assert!(
                covers(damage, *old_bounds) && covers(damage, *bounds),
                "node {node:?} went from {old_bounds:?} to {bounds:?}, damage {:?}",
                damage.regions()
            );
        }
    }
    for (node, (bounds, _)) in &before {
        if !after.contains_key(node) {
            assert!(
                covers(damage, *bounds),
                "removed node {node:?} left {bounds:?}: {:?}",
                damage.regions()
            );
        }
    }
    damage.is_full()
}

#[test]
fn a_size_change_inside_a_fixed_panel_repaints_only_the_panel() {
    assert!(
        !damage_after_growing(Place::FixedPanel),
        "the whole window was repainted"
    );
}

#[test]
fn a_size_change_in_the_open_repaints_what_it_moved() {
    let _ = damage_after_growing(Place::Open);
}

/// A sidebar the pointer drags wider, beside a pane that follows it.
struct Sidebar;

impl Widget for Sidebar {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        Row::new()
            .children(vec![
                Resizable::new()
                    .width(80.0)
                    .height(200.0)
                    .min_width(40.0)
                    .max_width(200.0)
                    .handle_thickness(10.0)
                    .direction(Direction::RIGHT)
                    // Fills the panel, so what it records follows the drag.
                    .child(
                        aimer_container::Container::new()
                            .color(Color::Rgb(60, 60, 200))
                            .child(SizedBox::new()),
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

#[test]
fn a_dragged_sidebar_keeps_the_window_shape_and_skips_the_full_synchronization() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let run = |scoped_sync_disabled: bool| {
        let mut app = AimerApp::start_headless_with(
            Sidebar,
            HeadlessOptions {
                size: PhysicalSize::new(400, 240),
                scale_factor: 1.0,
            },
        );
        app.app.render_tree.scoped_sync_disabled = scoped_sync_disabled;
        app.pump_frames(3);
        let move_to = |app: &mut HeadlessAimerApp<aimer_modal::ModalHost<Sidebar>>, x: f64| {
            app.send_window_event(WindowEvent::CursorMoved {
                device_id: DeviceId::dummy(),
                position: PhysicalPosition::new(x, 100.0),
            });
            app.pump_frames(2);
        };
        move_to(&mut app, 78.0);
        app.send_window_event(WindowEvent::MouseInput {
            device_id: DeviceId::dummy(),
            state: winit::event::ElementState::Pressed,
            button: winit::event::MouseButton::Left,
        });
        app.pump_frames(2);
        let before = app.app.render_tree.sync_counts;
        let mut widths = Vec::new();
        for step in 1..=4 {
            move_to(&mut app, 78.0 + f64::from(step) * 10.0);
            let mut layout = Vec::new();
            fn go(
                element: &dyn Element,
                app: &HeadlessAimerApp<aimer_modal::ModalHost<Sidebar>>,
                out: &mut Vec<(Option<(f32, f32, f32, f32)>, String)>,
            ) {
                let node = app.app.render_node_for_element(element.id());
                let tree = app.app.render_tree();
                out.push((
                    node.and_then(|node| tree.element_bounds(node).ok())
                        .map(|r| (r.x, r.y, r.width, r.height)),
                    node.and_then(|node| tree.draw_list_snapshot(node).ok())
                        .map(|snapshot| format!("{:?}", snapshot.commands))
                        .unwrap_or_default(),
                ));
                element.visit_retained_children(&mut |_, child| go(child, app, out));
            }
            go(
                app.app.widget_root.as_ref().expect("mounted").as_ref(),
                &app,
                &mut layout,
            );
            widths.push(layout);
        }
        let after = app.app.render_tree.sync_counts;
        (widths, after.full - before.full, after.scoped - before.scoped)
    };
    let (scoped_layouts, full, scoped) = run(false);
    let (full_layouts, _, _) = run(true);
    assert_eq!(scoped_layouts, full_layouts, "the scoped application diverged");
    assert_ne!(scoped_layouts[0], scoped_layouts[3], "the drag moved something");
    assert_eq!(
        full, 0,
        "a drag step needed the whole window synchronized (scoped {scoped})"
    );
}

/// Every node of `app` with its world bounds and what it recorded.
fn node_states<W: Widget + 'static>(app: &HeadlessAimerApp<W>) -> HashMap<RenderNodeId, (Rect, String)> {
    fn go<W: Widget + 'static>(
        element: &dyn Element,
        app: &HeadlessAimerApp<W>,
        out: &mut HashMap<RenderNodeId, (Rect, String)>,
    ) {
        if let Some(node) = app.app.render_node_for_element(element.id()) {
            let tree = app.app.render_tree();
            if let (Ok(bounds), Ok(snapshot)) = (tree.element_bounds(node), tree.draw_list_snapshot(node)) {
                out.insert(node, (bounds, format!("{:?}", snapshot.commands)));
            }
        }
        element.visit_retained_children(&mut |_, child| go(child, app, out));
    }
    let mut out = HashMap::new();
    go(app.app.widget_root.as_ref().expect("mounted").as_ref(), app, &mut out);
    out
}

#[test]
fn a_drag_step_repaints_what_it_moved_and_not_the_whole_window() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let mut app = AimerApp::start_headless_with(
        Column::new().children(vec![
            Sidebar.boxed(),
            // Below the row, out of reach of the drag.
            swatch(300.0, 30.0, 220),
        ]),
        HeadlessOptions {
            // Tall enough that the re-recorded pane stays under the half-window
            // area at which a damage set promotes itself to a full repaint.
            size: PhysicalSize::new(400, 600),
            scale_factor: 1.0,
        },
    );
    app.pump_frames(3);
    for event in [
        WindowEvent::CursorMoved {
            device_id: DeviceId::dummy(),
            position: PhysicalPosition::new(78.0, 100.0),
        },
        WindowEvent::MouseInput {
            device_id: DeviceId::dummy(),
            state: winit::event::ElementState::Pressed,
            button: winit::event::MouseButton::Left,
        },
    ] {
        app.send_window_event(event);
        app.pump_frames(2);
    }
    let _ = direct_headless_frame_packet(&mut app);
    for step in 1..=3 {
        let before = node_states(&app);
        app.send_window_event(WindowEvent::CursorMoved {
            device_id: DeviceId::dummy(),
            position: PhysicalPosition::new(78.0 + f64::from(step) * 10.0, 100.0),
        });
        let (_, packet) = direct_headless_frame_packet(&mut app);
        let damage = packet.metadata().damage();
        let after = node_states(&app);
        let mut moved = 0;
        for (node, (bounds, recording)) in &after {
            let (old_bounds, old_recording) = before.get(node).expect("a drag adds no node");
            if old_bounds != bounds || old_recording != recording {
                moved += 1;
                assert!(
                    covers(damage, *old_bounds) && covers(damage, *bounds),
                    "step {step}: node {node:?} went from {old_bounds:?} to {bounds:?}, damage {:?}",
                    damage.regions()
                );
            }
        }
        assert!(moved > 0, "step {step} moved nothing");
        assert!(!damage.is_full(), "step {step} repainted the whole window");
        // The row is 200 tall; the swatch under it did not move.
        assert!(
            damage.regions().iter().all(|region| region.y + region.height <= 200),
            "step {step} repainted below the dragged row: {:?}",
            damage.regions()
        );
    }
}
