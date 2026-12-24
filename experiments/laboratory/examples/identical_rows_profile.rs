//! How much of a frame a list of identically shaped rows spends laying those rows out.
//!
//! Every row has the same shape and a fixed height: a padded container around an icon, a title
//! over a subtitle, and a trailing label. The scenarios are headless, so there is no GPU work:
//!
//! - `scroll`: 48 px per frame downwards, so almost every frame builds a new row;
//! - `jitter`: 4 px back and forth, so no row is built;
//! - `relayout`: as `jitter`, with an explicit layout invalidation before each frame, which
//!   retires every cached measurement and every cached text layout, as a resize drag does. A
//!   rebuild retires the measurements only, so this is more than a frame after `set_state`.
//!
//! ```text
//! cargo build -p aimer_laboratory --example identical_rows_profile
//! <target>/debug/examples/identical_rows_profile                      # timings
//! <target>/debug/examples/identical_rows_profile loop scroll declared # for `sample <pid>`
//! ```
//!
//! `ROWS_TEXT=unique` gives every row its own text instead of the same text.

use std::cell::Cell;
use std::hint::black_box;

use aimer_time::Instant;

use aimer::quiver::winit::{
    dpi::{PhysicalPosition, PhysicalSize},
    event::{DeviceId, MouseScrollDelta, TouchPhase, WindowEvent},
};
use aimer::quiver::{AimerApp, HeadlessOptions};
use aimer::style::LayoutSpacing;
use aimer::text::Text;
use aimer::widget::layout_cache::probe;
use aimer::{AnyWidget, Color, Column, Container, Dimension, Expanded, Row, Scrollable, SizedBox, Widget};

const ROWS: usize = 100_000;
const ROW_HEIGHT: u32 = 56;
const ROUNDS: usize = 5;
const WARMUP: usize = 24;
const MEASURED: usize = 128;

thread_local! {
    static BUILT: Cell<usize> = const { Cell::new(0) };
}

#[derive(Clone, Copy)]
enum Scenario {
    Scroll,
    Jitter,
    Relayout,
}

impl Scenario {
    const ALL: [Self; 3] = [Self::Scroll, Self::Jitter, Self::Relayout];

    fn name(self) -> &'static str {
        match self {
            Self::Scroll => "scroll",
            Self::Jitter => "jitter",
            Self::Relayout => "relayout",
        }
    }
}

fn row(index: usize, unique: bool) -> AnyWidget {
    BUILT.set(BUILT.get() + 1);
    let shown = if unique { index } else { 0 };
    Container::new()
        .height(ROW_HEIGHT)
        .padding(LayoutSpacing::all(8))
        .color(Color::WHITE)
        .box_child(
            Row::new().children([
                Container::new()
                    .width(40)
                    .height(40)
                    .color(Color::Rgb(90, 120, 200))
                    .box_child(SizedBox::new()),
                SizedBox::new().width(8.0).boxed(),
                Expanded::new()
                    .child(Column::new().children([
                        Text::new(format!("Conversation title {shown}")).boxed(),
                        Text::new(format!("The last message of conversation {shown}")).boxed(),
                    ]))
                    .boxed(),
                Text::new(format!("12:{:02}", shown % 60)).boxed(),
            ]),
        )
}

fn page(declared: bool) -> AnyWidget {
    let unique = std::env::var("ROWS_TEXT").is_ok_and(|value| value == "unique");
    let list = Column::new().list(0..ROWS);
    let list = if declared {
        list.item_extent(Dimension::Px(ROW_HEIGHT as f32))
    } else {
        list
    };
    Scrollable::new()
        .vertical_scroll_bar(None)
        .horizontal_scroll_bar(None)
        .child(list.builder(move |index| row(*index, unique)))
        .boxed()
}

/// Runs warm frames of `scenario` and hands each later one to `frame`, which renders it.
fn drive(scenario: Scenario, declared: bool, mut frame: impl FnMut(&mut dyn FnMut()) -> bool) {
    let mut app = AimerApp::start_headless_with(
        page(declared),
        HeadlessOptions {
            size: PhysicalSize::new(800, 700),
            scale_factor: 1.0,
        },
    );
    let device_id = DeviceId::dummy();
    app.send_window_event(WindowEvent::CursorMoved {
        device_id,
        position: PhysicalPosition::new(400.0, 300.0),
    });
    let wheel = |delta: f64, phase| WindowEvent::MouseWheel {
        device_id,
        delta: MouseScrollDelta::PixelDelta(PhysicalPosition::new(0.0, delta)),
        phase,
    };
    // Leave the top, so a jitter cannot hit the end of the content.
    app.render_frame();
    app.send_window_event(wheel(-48.0, TouchPhase::Started));
    for _ in 0..WARMUP {
        app.send_window_event(wheel(-48.0, TouchPhase::Moved));
        app.render_frame();
    }

    let mut step = 0usize;
    loop {
        let delta = match scenario {
            Scenario::Scroll => -48.0,
            Scenario::Jitter | Scenario::Relayout => {
                if step % 2 == 0 {
                    -4.0
                } else {
                    4.0
                }
            }
        };
        step += 1;
        app.send_window_event(wheel(delta, TouchPhase::Moved));
        let more = frame(&mut || {
            if matches!(scenario, Scenario::Relayout) {
                aimer::widget::notify_layout_changed();
            }
            black_box(&mut app);
            app.render_frame();
        });
        if !more {
            return;
        }
    }
}

fn measure(scenario: Scenario, declared: bool) {
    let mut medians = Vec::with_capacity(ROUNDS);
    let (mut hits, mut misses, mut sets, mut built) = (0, 0, 0, 0);
    for _ in 0..ROUNDS {
        let mut times = Vec::with_capacity(MEASURED);
        let mut warm = 0;
        drive(scenario, declared, |render| {
            if warm < WARMUP {
                render();
                warm += 1;
                if warm == WARMUP {
                    probe::take();
                    BUILT.set(0);
                }
                return true;
            }
            let start = Instant::now();
            render();
            times.push(start.elapsed().as_secs_f64() * 1e6);
            times.len() < MEASURED
        });
        let counted = probe::take();
        (hits, misses, sets, built) = (counted.0, counted.1, counted.2, BUILT.get());
        times.sort_by(f64::total_cmp);
        medians.push(times[times.len() / 2]);
    }
    medians.sort_by(f64::total_cmp);
    let per_frame = |count: u64| count as f64 / MEASURED as f64;
    println!(
        "{:<9} {:<9} p50={:>7.1}us (rounds {:.1}..{:.1})  rows built/frame={:.2} \
         cache hits/frame={:.1} misses/frame={:.1} measured/frame={:.1}",
        scenario.name(),
        if declared { "declared" } else { "predicted" },
        medians[ROUNDS / 2],
        medians[0],
        medians[ROUNDS - 1],
        built as f64 / MEASURED as f64,
        per_frame(hits),
        per_frame(misses),
        per_frame(sets),
    );
}

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    if arguments.first().is_some_and(|first| first == "loop") {
        let scenario = Scenario::ALL
            .into_iter()
            .find(|scenario| arguments.get(1).is_some_and(|name| name == scenario.name()))
            .expect("a scenario name: scroll, jitter or relayout");
        let declared = arguments.get(2).is_none_or(|extent| extent != "predicted");
        let seconds = 12;
        println!("pid {}", std::process::id());
        let started = Instant::now();
        let mut frames = 0usize;
        // A fresh app well before the end of the content is reached.
        while started.elapsed().as_secs() < seconds {
            let mut in_app = 0usize;
            drive(scenario, declared, |render| {
                render();
                in_app += 1;
                frames += 1;
                in_app < 20_000 && started.elapsed().as_secs() < seconds
            });
        }
        println!("frames {frames}");
        return;
    }
    for declared in [true, false] {
        for scenario in Scenario::ALL {
            measure(scenario, declared);
        }
    }
}
