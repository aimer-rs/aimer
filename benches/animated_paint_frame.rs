//! What one frame costs when `AnimatedPaint` is animating, against the same page standing still.
//!
//! Every sample is a whole `HeadlessAimerApp::render_frame`: the same begin-frame, rebuild, update,
//! render-tree sync and draw a window runs, into the in-memory canvas. Nothing is presented, so
//! the GPU is not part of it. A column of `N` small swatches fills the viewport (rows are 6 px, or
//! thinner past 133 rows, so all of them are visible), in four shapes:
//!
//! * **static**: no animation anywhere, so the tree is clean and `render_frame` finds nothing to
//!   rebuild, sync or record. The floor: what a frame costs when nothing changed.
//! * **one_animating**: the first swatch is an opacity `AnimatedPaint`, the other `N - 1` are plain.
//!   Shows whether an animating node pays for the rest of the tree (it should not).
//! * **all_opacity**: every swatch is an opacity `AnimatedPaint`.
//! * **all_effect**: every swatch has a custom effect (scale + opacity + rounded corners), which
//!   also runs the presentation closure and sets a clip per node.
//!
//! The controller lasts an hour and starts at 0.5, so it is mid-flight for the whole measurement. The animation reads
//! the real clock (`AnimatedPaint` calls `AnimInstant::now`), so a controller is the one thing here
//! that is not deterministic; its value does not change the work a frame does.
//!
//! ```text
//! cargo bench -p aimer --profile dev --bench animated_paint_frame --no-run
//! cargo bench -p aimer --profile dev --bench animated_paint_frame
//! ```

use std::hint::black_box;
use std::time::Duration;

use aimer::animation::{AnimatedPaint, AnimationController, PaintPresentation, curves};
use aimer::canvas::Mat3;
use aimer::quiver::AimerApp;
use aimer::{AnyElement, AnyWidget, BoxAlignment, BuildContext, Color, Column, Container, SizedBox, Widget};
use criterion::{BenchmarkId, Criterion, criterion_group, criterion_main};

fn config() -> Criterion {
    Criterion::default()
        .warm_up_time(Duration::from_millis(300))
        .measurement_time(Duration::from_secs(2))
        .sample_size(30)
}

/// A page built by a closure, so each shape of tree is one value.
struct Built(Box<dyn FnOnce(&BuildContext) -> AnyElement>);

impl Widget for Built {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        (self.0)(ctx)
    }
}

/// One row of the column. Rows are 6 px, or thinner when `count` rows would not fit the 800 px
/// viewport, so that every row is always visible.
fn swatch(count: usize) -> impl Widget {
    let height = (800.0 / count as f32).min(6.0);
    Container::new()
        .color(Color::Rgb(0, 128, 0))
        .child(SizedBox::new().width(60.0).height(height))
}

/// A controller that is mid-run for the whole measurement. It starts at 0.5 and an hour long
/// animation moves it by a negligible amount, so every frame presents the child half faded
/// rather than at a value (0.0) where the work might be skipped.
fn running() -> AnimationController {
    let controller = AnimationController::new(Duration::from_secs(3600), curves::LINEAR);
    controller.set_value(0.5);
    controller.forward_from_first_tick();
    controller
}

#[derive(Clone, Copy)]
enum Shape {
    Static,
    OneAnimating,
    AllOpacity,
    AllEffect,
}

impl Shape {
    const ALL: [(&'static str, Shape); 4] = [
        ("static", Shape::Static),
        ("one_animating", Shape::OneAnimating),
        ("all_opacity", Shape::AllOpacity),
        ("all_effect", Shape::AllEffect),
    ];

    fn animates(self) -> bool {
        !matches!(self, Shape::Static)
    }

    fn row(self, index: usize, count: usize) -> AnyWidget {
        match self {
            Shape::Static => swatch(count).boxed(),
            Shape::OneAnimating if index != 0 => swatch(count).boxed(),
            Shape::OneAnimating | Shape::AllOpacity => {
                AnimatedPaint::new(running(), swatch(count)).opacity().boxed()
            }
            Shape::AllEffect => AnimatedPaint::new(running(), swatch(count))
                .effect(|progress| PaintPresentation {
                    transform: Mat3::scale(1.0 + 0.1 * progress, 1.0 + 0.1 * progress),
                    opacity: 0.5 + 0.5 * progress,
                    corner_radius: 2.0,
                    ..PaintPresentation::IDENTITY_OPAQUE
                })
                .boxed(),
        }
    }
}

fn animated_paint_frame(c: &mut Criterion) {
    let mut group = c.benchmark_group("animated_paint_frame");
    for count in [1usize, 25, 100, 400] {
        for (name, shape) in Shape::ALL {
            // One swatch cannot tell "one" from "all" apart.
            if count == 1 && matches!(shape, Shape::OneAnimating) {
                continue;
            }
            let page = Built(Box::new(move |ctx| {
                Column::new()
                    .horizontal_alignment(BoxAlignment::Start)
                    .children((0..count).map(|index| shape.row(index, count)).collect::<Vec<_>>())
                    .to_element(ctx)
            }));
            let mut app = AimerApp::start_headless(page);

            // The controller starts on its first tick, and the first frames build the tree and
            // fill the layout caches; none of that is what is measured.
            for _ in 0..8 {
                app.render_frame();
            }
            assert_eq!(
                app.take_redraw_request(),
                shape.animates(),
                "{name}/{count}: the page should {}ask for another frame",
                if shape.animates() { "" } else { "not " },
            );

            group.bench_function(BenchmarkId::new(name, count), |b| {
                b.iter(|| app.render_frame());
                black_box(&app);
            });
        }
    }
    group.finish();
}

criterion_group! {
    name = benches;
    config = config();
    targets = animated_paint_frame
}
criterion_main!(benches);
