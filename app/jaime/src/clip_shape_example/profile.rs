//! What scrolling the clip-shape grid costs, against the same grid without a
//! clip. Headless, so this measures the CPU side of a frame (rebuild, layout,
//! walk, plan), not the GPU; the number of offscreen groups per frame is the
//! GPU-side proxy.
//!
//! Run unoptimised, which is the mode this repository optimises for:
//!
//! ```text
//! cargo nextest run -p jaime clip_shape_scroll_profile --run-ignored only --no-capture
//! ```

use aimer::decoration::BorderRadius;
use aimer::decoration::Decoration;
use aimer::quiver::winit::dpi::{PhysicalPosition, PhysicalSize};
use aimer::quiver::winit::event::{DeviceId, MouseScrollDelta, TouchPhase, WindowEvent};
use aimer::quiver::{AimerApp, HeadlessOptions};
use aimer::{AnyElement, BuildContext, Widget};
use aimer_cupid::draw_cmd::RenderOp;
use aimer_time::Instant;

use super::*;

#[derive(Clone, Copy, Debug)]
enum Kind {
    /// The gradient in a plain square.
    Plain,
    /// The gradient with rounded corners, the cheap clip the renderer has.
    Rounded,
    /// The gradient clipped to a preset by `ClipShape`.
    Clipped,
}

struct Page(Kind);

impl Widget for Page {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        let app_theme = theme::app_theme();
        let kind = self.0;
        let tiles: Vec<AnyWidget> = ShapePreset::ALL
            .iter()
            .map(|&preset| match kind {
                Kind::Clipped => tile(preset, &app_theme),
                Kind::Plain => sample(
                    preset.name(),
                    TILE_WIDTH,
                    artwork(TILE_SIZE, TILE_SIZE).boxed(),
                    &app_theme,
                ),
                Kind::Rounded => sample(
                    preset.name(),
                    TILE_WIDTH,
                    aimer::decoration::DecorationBox::new()
                        .decoration(vec![
                            BorderRadius::from(24).notype(),
                            aimer::decoration::Gradient::linear()
                                .angle(135.0)
                                .colors([
                                    Color::Rgb(255, 94, 98),
                                    Color::Rgb(255, 195, 113),
                                    Color::Rgb(60, 120, 255),
                                ])
                                .notype(),
                        ])
                        .child(
                            SizedBox::new()
                                .width(TILE_SIZE)
                                .height(TILE_SIZE),
                        )
                        .boxed(),
                    &app_theme,
                ),
            })
            .collect();
        Scrollable::new()
            .axis(ScrollAxis::Vertical)
            .child(
                Container::new()
                    .padding(LayoutSpacing::all(28))
                    .child(
                        Row::new()
                            .overflow(OverflowBehavior::Wrap)
                            .gaps(LayoutSpacing::all(12))
                            .children(tiles),
                    ),
            )
            .to_element(ctx)
    }
}

struct Measured {
    mean_ms: f64,
    median_ms: f64,
    p95_ms: f64,
    groups: usize,
    fade_groups: usize,
    draws: usize,
    /// Mean per frame of how often a group's size differs from the previous
    /// group's. The renderer keeps one target per nesting depth and recreates
    /// it whenever the size asked for changes.
    size_changes: f64,
    /// Distinct group sizes seen across the measured frames.
    distinct_sizes: usize,
}

fn measure(kind: Kind) -> Measured {
    const FRAMES: usize = 40;
    let mut app = AimerApp::start_headless_with(
        theme::provide(Page(kind)),
        HeadlessOptions {
            size: PhysicalSize::new(1800, 1600),
            scale_factor: 2.0,
        },
    );
    app.pump_frames(5);
    app.send_window_event(WindowEvent::CursorMoved {
        device_id: DeviceId::dummy(),
        position: PhysicalPosition::new(900.0, 800.0),
    });
    app.render_frame();

    let mut times = Vec::with_capacity(FRAMES);
    let mut changes = 0usize;
    let mut sizes = std::collections::BTreeSet::new();
    for frame in 0..FRAMES {
        // Down then back up, so the page never runs out of room.
        let delta = if frame < FRAMES / 2 { -30.0 } else { 30.0 };
        app.send_window_event(WindowEvent::MouseWheel {
            device_id: DeviceId::dummy(),
            delta: MouseScrollDelta::PixelDelta(PhysicalPosition::new(0.0, delta)),
            phase: TouchPhase::Moved,
        });
        let start = Instant::now();
        app.render_frame();
        times.push(
            start
                .elapsed()
                .as_secs_f64()
                * 1000.0,
        );
        let mut previous = None;
        for op in app.render_ops() {
            if let RenderOp::BeginOpacityGroup { bounds, .. } = op {
                let size = (
                    (bounds.width * 2.0).round() as u32,
                    (bounds.height * 2.0).round() as u32,
                );
                sizes.insert(size);
                if previous.is_some_and(|last| last != size) {
                    changes += 1;
                }
                previous = Some(size);
            }
        }
    }
    let ops = app.render_ops();
    let groups = ops
        .iter()
        .filter(|op| matches!(op, RenderOp::BeginOpacityGroup { .. }))
        .count();
    let fade_groups = ops
        .iter()
        .filter(|op| matches!(op, RenderOp::BeginOpacityGroup { fade: true, .. }))
        .count();
    let draws = ops
        .iter()
        .filter(|op| matches!(op, RenderOp::Draw(_)))
        .count();

    times.sort_by(|a, b| a.total_cmp(b));
    Measured {
        mean_ms: times
            .iter()
            .sum::<f64>()
            / times.len() as f64,
        median_ms: times[times.len() / 2],
        p95_ms: times[times.len() * 95 / 100],
        groups,
        fade_groups,
        draws,
        size_changes: changes as f64 / FRAMES as f64,
        distinct_sizes: sizes.len(),
    }
}

#[test]
#[ignore = "profile harness; run with --run-ignored only --no-capture"]
fn clip_shape_scroll_profile() {
    println!(
        "{:<10} {:>9} {:>9} {:>9} {:>8} {:>7} {:>7} {:>9} {:>9}",
        "variant", "mean ms", "median", "p95", "groups", "fade", "draws", "chg/frame", "sizes"
    );
    for kind in [Kind::Plain, Kind::Clipped, Kind::Clipped] {
        let m = measure(kind);
        println!(
            "{:<10} {:>9.2} {:>9.2} {:>9.2} {:>8} {:>7} {:>7} {:>9.1} {:>9}",
            format!("{kind:?}"),
            m.mean_ms,
            m.median_ms,
            m.p95_ms,
            m.groups,
            m.fade_groups,
            m.draws,
            m.size_changes,
            m.distinct_sizes
        );
    }
}

#[test]
#[ignore = "temporary probe"]
fn probe_group_inputs() {
    let mut app = AimerApp::start_headless_with(
        theme::provide(Page(Kind::Clipped)),
        HeadlessOptions {
            size: PhysicalSize::new(1800, 1600),
            scale_factor: 2.0,
        },
    );
    app.pump_frames(5);
    app.send_window_event(WindowEvent::CursorMoved {
        device_id: DeviceId::dummy(),
        position: PhysicalPosition::new(900.0, 800.0),
    });
    app.render_frame();
    for frame in 0..6 {
        app.send_window_event(WindowEvent::MouseWheel {
            device_id: DeviceId::dummy(),
            delta: MouseScrollDelta::PixelDelta(PhysicalPosition::new(0.0, -13.7)),
            phase: TouchPhase::Moved,
        });
        app.render_frame();
        let mut shown = 0;
        let mut in_group = false;
        for op in app.render_ops() {
            match op {
                RenderOp::BeginOpacityGroup {
                    element,
                    bounds,
                    fade: true,
                    clip,
                    ..
                } if shown < 2 => {
                    println!("f{frame} BEGIN {element:?} bounds={bounds:?} clip={clip:?}");
                    in_group = true;
                }
                RenderOp::Draw(item) if in_group => {
                    println!(
                        "f{frame}   item {:?} bounds={:?} origin={:?} clip={:?} rad={:?} tf={:?}",
                        item.element,
                        item.bounds,
                        item.origin,
                        item.clip,
                        item.clip_radius,
                        item.transform
                    );
                }
                RenderOp::EndOpacityGroup { .. } if in_group => {
                    in_group = false;
                    shown += 1;
                }
                _ => {}
            }
        }
    }
}
