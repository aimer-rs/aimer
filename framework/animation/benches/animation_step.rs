//! What one frame of animation math costs: a controller tick and a spring step.
//!
//! * **controller_tick**: `AnimationController::tick` for a running controller, per curve. The
//!   instant is passed in, so no clock is read inside the measurement; `now` is fixed
//!   mid-flight, and `tick` recomputes from `start_value`, so every call does the same work
//!   (it never completes and never notifies). `idle` is the early-out for a controller that is
//!   not playing, which is what a settled widget pays if something still ticks it.
//! * **spring_step**: `Motion::step` for the three underdamped / critical / overdamped branches,
//!   on one fixed state (the pure cost of the solution), through `AnyMotion` (the handle holders
//!   store), and as a carried 120-frame settle loop, which is one second of a real animation.
//!
//! Everything is the dev profile, which is where the framework is measured.
//!
//! ```text
//! cargo bench -p aimer_animation --profile dev --no-run
//! cargo bench -p aimer_animation --profile dev --bench animation_step
//! ```

use std::hint::black_box;
use std::time::Duration;

use aimer_animation::{AnimInstant, AnimationController, AnyMotion, Curve, Motion, MotionState, curves, motions};
use criterion::{BenchmarkId, Criterion, criterion_group, criterion_main};

fn config() -> Criterion {
    Criterion::default()
        .warm_up_time(Duration::from_millis(300))
        .measurement_time(Duration::from_secs(1))
        .sample_size(40)
}

/// A controller that has been ticked once, so its start time is set and the next tick at
/// `start + 250 ms` lands mid-flight of a one-second animation.
fn running(curve: impl Curve) -> (AnimationController, AnimInstant) {
    let controller = AnimationController::new(Duration::from_secs(1), curve);
    controller.forward_from_first_tick();
    let start = AnimInstant::now();
    controller.tick(start);
    (controller, start + Duration::from_millis(250))
}

fn controller_tick(c: &mut Criterion) {
    let mut group = c.benchmark_group("controller_tick");

    macro_rules! mid_flight {
        ($name:literal, $curve:expr) => {{
            let (controller, now) = running($curve);
            group.bench_function($name, |b| b.iter(|| controller.tick(black_box(now))));
        }};
    }
    mid_flight!("linear", curves::LINEAR);
    mid_flight!("ease_in_out", curves::EASE_IN_OUT);
    mid_flight!("elastic_out", curves::ELASTIC_OUT);
    // A Bézier curve solves for x by iteration, so it is the expensive standard curve.
    mid_flight!("fast_out_slow_in", curves::FAST_OUT_SLOW_IN);

    let idle = AnimationController::new(Duration::from_secs(1), curves::EASE_IN_OUT);
    let now = AnimInstant::now();
    group.bench_function("idle", |b| b.iter(|| idle.tick(black_box(now))));

    group.finish();
}

fn spring_step(c: &mut Criterion) {
    let mut group = c.benchmark_group("spring_step");
    let state = MotionState {
        value: 0.2,
        velocity: -1.5,
    };
    let dt = 1.0 / 120.0;

    let springs = [
        ("underdamped", motions::BOUNCY),
        ("critical", motions::SMOOTH),
        ("overdamped", motions::spring(300.0, 1.6)),
    ];
    for (name, spring) in springs {
        group.bench_function(BenchmarkId::new("one_step", name), |b| {
            b.iter(|| spring.step(black_box(state), black_box(1.0), black_box(dt)))
        });
    }

    let any: AnyMotion = motions::BOUNCY.into_any();
    group.bench_function(BenchmarkId::new("one_step", "any_motion"), |b| {
        b.iter(|| any.step(black_box(state), black_box(1.0), black_box(dt)))
    });

    for (name, spring) in springs {
        group.bench_function(BenchmarkId::new("settle_120_frames", name), |b| {
            b.iter(|| {
                let mut state = MotionState::at_rest(0.0);
                for _ in 0..120 {
                    state = spring.step(state, black_box(1.0), dt);
                }
                state
            })
        });
    }

    group.finish();
}

criterion_group! {
    name = benches;
    config = config();
    targets = controller_tick, spring_step
}
criterion_main!(benches);
