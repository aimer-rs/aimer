//! Profile harness: how much of a cold first frame is text measurement, and what
//! measuring it on worker threads could save.
//!
//! Every sample uses text never seen before. The same content is then built a
//! second time as new elements, with its text already measured. The difference
//! between the two is the ceiling for any scheme that measures text ahead of the
//! layout: it is what the UI thread would save if that work cost nothing. For
//! markdown the difference also holds the parse, which `build` contains.
//!
//! The second test measures one batch of texts on 1, 2 and 4 threads that already
//! have their fonts loaded, which bounds how much of the ceiling is reachable.
//!
//! Ignored by default because it prints numbers instead of asserting; run with
//! `--run-ignored only --no-capture`, single-threaded, in the debug profile.

use std::sync::{Arc, Barrier};

use aimer::canvas::{FrameCanvas, InnerCanvas};
use aimer::style::LayoutSpacing;
use aimer::text::Text;
use aimer::widget::base::WindowHandle;
use aimer::{
    AnyWidget, BoxAlignment, BuildContext, Column, Container, ResolvedSize, ScrollAxis, Scrollable, Vec2d, Widget,
};
use aimer_attribute::BoxConstraint;
use aimer_time::Instant;

const VIEWPORT_W: f32 = 800.0;
const VIEWPORT_H: f32 = 800.0;
const SAMPLES: usize = 21;
const WORDS: [&str; 12] = [
    "layout",
    "the",
    "scheduler",
    "keeps",
    "a",
    "ready",
    "queue",
    "and",
    "always",
    "picks",
    "highest",
    "first",
];

fn context<'a>(canvas: FrameCanvas<'a>, runtime: &tokio::runtime::Runtime) -> BuildContext<'a> {
    let mut ctx = BuildContext::new(
        canvas,
        ResolvedSize {
            width: VIEWPORT_W,
            height: VIEWPORT_H,
        },
        1.0,
        Vec2d::default(),
        Vec2d::default(),
        WindowHandle::headless(winit::dpi::PhysicalSize::new(VIEWPORT_W as u32, VIEWPORT_H as u32), 1.0),
        runtime.handle().clone(),
    );
    ctx.box_constraint = BoxConstraint {
        min_width: 0.0,
        min_height: 0.0,
        max_width: VIEWPORT_W,
        max_height: VIEWPORT_H,
    };
    ctx
}

/// `words` words, different for every `(nonce, index)`.
fn latin(nonce: usize, index: usize, words: usize) -> String {
    let mut text = format!("{nonce}-{index}");
    for word in 0..words {
        text.push(' ');
        text.push_str(WORDS[(nonce + index * 5 + word * 7) % WORDS.len()]);
    }
    text
}

/// `chars` ideographs, common ones repeating and rare ones not, as prose does: a page of
/// 100 paragraphs holds well over a thousand distinct characters.
fn chinese(nonce: usize, index: usize, chars: usize) -> String {
    const RANKS: f64 = 3_000.0;
    let mut text = format!("{nonce}-{index}");
    let mut state = (nonce as u64 * 1_000_003 + index as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    text.extend((0..chars).map(|at| {
        if at % 20 == 19 {
            return '，';
        }
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        // Zipf-like: the rank is log-uniform, so a few characters make up much of the text.
        let rank = RANKS.powf((state >> 11) as f64 / (1u64 << 53) as f64) as u32;
        char::from_u32(0x4E00 + rank * 7 % 0x5000).expect("the range holds only ideographs")
    }));
    text
}

fn row(text: String) -> impl Widget {
    Container::new()
        .padding(LayoutSpacing::new().left(12).right(12))
        .child(Text::new(text))
}

fn column(texts: Vec<String>) -> AnyWidget {
    Column::new()
        .horizontal_alignment(BoxAlignment::Start)
        .children(
            texts
                .into_iter()
                .map(|text| row(text).boxed())
                .collect::<Vec<AnyWidget>>(),
        )
        .boxed()
}

fn labels(nonce: usize) -> AnyWidget {
    column((0..300).map(|index| latin(nonce, index, 3)).collect())
}

fn article(nonce: usize) -> AnyWidget {
    column((0..100).map(|index| latin(nonce, index, 70)).collect())
}

fn chinese_article(nonce: usize) -> AnyWidget {
    column((0..100).map(|index| chinese(nonce, index, 200)).collect())
}

/// Only the rows in the viewport are built and measured.
fn windowed_list(nonce: usize) -> AnyWidget {
    Scrollable::new()
        .axis(ScrollAxis::Vertical)
        .child(
            Column::new()
                .horizontal_alignment(BoxAlignment::Start)
                .list(0..5_000)
                .builder(move |index| row(latin(nonce, *index, 8))),
        )
        .boxed()
}

#[cfg(feature = "markdown")]
fn markdown(nonce: usize) -> AnyWidget {
    markdown_of(nonce, 50)
}

#[cfg(feature = "markdown")]
fn markdown_of(nonce: usize, sections: usize) -> AnyWidget {
    let source: String = (0..sections)
        .map(|index| {
            format!(
                "## Heading {nonce} {index}\n\n{} with **bold** and `code`.\n\n- {}\n- {}\n\n",
                latin(nonce, index, 40),
                latin(nonce, index + 1_000, 5),
                latin(nonce, index + 2_000, 5),
            )
        })
        .collect();
    aimer::markdown::MarkdownViewer::new().markdown(source).boxed()
}

/// Build and first layout plus update, in microseconds, and the text measured.
fn frame(inner: &InnerCanvas, ctx: &BuildContext, widget: AnyWidget) -> (f64, f64, u64) {
    ctx.canvas.begin_frame();
    let start = Instant::now();
    let element = widget.to_element(ctx);
    let build = start.elapsed().as_secs_f64() * 1e6;
    let start = Instant::now();
    element.layout(ctx);
    element.update(ctx);
    let place = start.elapsed().as_secs_f64() * 1e6;
    let misses = inner.text_cache_stats().1;
    inner.take_draw_list();
    (build, place, misses)
}

fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    values[values.len() / 2]
}

fn on_big_stack(run: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(256 * 1024 * 1024)
        .spawn(run)
        .expect("the profile thread starts")
        .join()
        .expect("the profile thread finishes");
}

#[test]
#[ignore = "profile harness: prints numbers"]
fn cold_text_share() {
    on_big_stack(|| {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("a test runtime");
        let inner = InnerCanvas::new();
        let ctx = context(FrameCanvas::new(&inner), &runtime);
        let cases: Vec<(&str, fn(usize) -> AnyWidget)> = vec![
            ("300 labels", labels),
            ("article, 100 paragraphs", article),
            ("chinese, 100 paragraphs", chinese_article),
            ("windowed list of 5000", windowed_list),
            #[cfg(feature = "markdown")]
            ("markdown, 50 sections", markdown),
        ];
        println!(
            "{:<24} {:>9} {:>9} {:>9} {:>9} {:>7} {:>7} {:>7} {:>8}",
            "case", "build us", "place us", "build2", "place2", "miss", "miss2", "share", "ceiling"
        );
        for (name, make) in cases {
            let mut columns: [Vec<f64>; 5] = Default::default();
            let (mut cold_misses, mut warm_misses) = (0, 0);
            for sample in 0..SAMPLES + 2 {
                let nonce = 10_000 + sample;
                let cold = frame(&inner, &ctx, make(nonce));
                let warm = frame(&inner, &ctx, make(nonce));
                // The first samples load fonts and grow the allocator.
                if sample < 2 {
                    continue;
                }
                (cold_misses, warm_misses) = (cold.2, warm.2);
                let (cold_total, warm_total) = (cold.0 + cold.1, warm.0 + warm.1);
                for (column, value) in
                    columns
                        .iter_mut()
                        .zip([cold.0, cold.1, warm.0, warm.1, 1.0 - warm_total / cold_total])
                {
                    column.push(value);
                }
            }
            let [build, place, build2, place2, share] = columns.map(median);
            println!(
                "{name:<24} {build:>9.0} {place:>9.0} {build2:>9.0} {place2:>9.0} {cold_misses:>7} {warm_misses:>7} {:>6.1}% {:>7.2}x",
                share * 100.0,
                1.0 / (1.0 - share),
            );
        }
    });
}

fn measure_all(canvas: &InnerCanvas, texts: &[String], from: usize, step: usize) {
    for text in texts.iter().skip(from).step_by(step) {
        std::hint::black_box(canvas.measure_text_metrics(text, 14.0, 776.0));
    }
}

#[test]
#[ignore = "profile harness: prints numbers"]
fn parallel_text_measurement() {
    let batches: [(&str, usize, fn(usize, usize) -> String); 4] = [
        ("20 labels", 20, |nonce, index| latin(nonce, index, 3)),
        ("300 labels", 300, |nonce, index| latin(nonce, index, 3)),
        ("100 paragraphs", 100, |nonce, index| latin(nonce, index, 70)),
        ("100 chinese", 100, |nonce, index| chinese(nonce, index, 200)),
    ];
    println!(
        "{:<18} {:>10} {:>10} {:>10}",
        "batch", "1 thread", "2 threads", "4 threads"
    );
    for (name, count, make) in batches {
        let mut row = Vec::new();
        for threads in [1usize, 2, 4] {
            let batches: Arc<Vec<Vec<String>>> = Arc::new(
                (0..SAMPLES + 2)
                    .map(|sample| (0..count).map(|index| make(20_000 + sample, index)).collect())
                    .collect(),
            );
            // The calling thread takes a share too, as a UI thread waiting for the batch would.
            let (start_line, finish_line) = (Arc::new(Barrier::new(threads)), Arc::new(Barrier::new(threads)));
            let helpers: Vec<_> = (1..threads)
                .map(|worker| {
                    let (batches, start_line, finish_line) = (batches.clone(), start_line.clone(), finish_line.clone());
                    std::thread::spawn(move || {
                        let canvas = InnerCanvas::new();
                        for batch in batches.iter() {
                            start_line.wait();
                            measure_all(&canvas, batch, worker, threads);
                            finish_line.wait();
                        }
                    })
                })
                .collect();
            let canvas = InnerCanvas::new();
            let mut times = Vec::new();
            for (sample, batch) in batches.iter().enumerate() {
                let start = Instant::now();
                start_line.wait();
                measure_all(&canvas, batch, 0, threads);
                finish_line.wait();
                if sample >= 2 {
                    times.push(start.elapsed().as_secs_f64() * 1e6);
                }
            }
            for helper in helpers {
                helper.join().expect("a measuring thread finishes");
            }
            row.push(median(times));
        }
        println!(
            "{name:<18} {:>8.0}us {:>8.0}us {:>8.0}us   {:.2}x / {:.2}x",
            row[0],
            row[1],
            row[2],
            row[0] / row[1],
            row[0] / row[2]
        );
    }
}

/// Chinese prose measured in a loop, for running under a sampler:
/// `MEASURE_SECONDS=8 cold_text_profile --ignored --nocapture chinese_measure_loop`.
#[test]
#[ignore = "profile target: run it under a sampler"]
fn chinese_measure_loop() {
    let seconds: u64 = std::env::var("MEASURE_SECONDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(5);
    let canvas = InnerCanvas::new();
    let start = Instant::now();
    let mut nonce = 0;
    while start.elapsed().as_secs() < seconds {
        std::hint::black_box(canvas.measure_text_metrics(&chinese(nonce, 0, 200), 14.0, 776.0));
        nonce += 1;
    }
    println!("{:?} per paragraph", start.elapsed() / nonce as u32);
}

/// Cold markdown pages in a loop, for running under a sampler. `MARKDOWN_PHASE=build` stops
/// after the elements exist, `MEASURE_SECONDS` sets how long it runs.
#[cfg(feature = "markdown")]
#[test]
#[ignore = "profile target: run it under a sampler"]
fn markdown_loop() {
    on_big_stack(|| {
        let seconds: u64 = std::env::var("MEASURE_SECONDS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(5);
        let build_only = std::env::var("MARKDOWN_PHASE").is_ok_and(|phase| phase == "build");
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("a test runtime");
        let inner = InnerCanvas::new();
        let ctx = context(FrameCanvas::new(&inner), &runtime);
        let start = Instant::now();
        let mut pages = 0;
        while start.elapsed().as_secs() < seconds {
            let page = markdown(50_000 + pages);
            if build_only {
                std::hint::black_box(page.to_element(&ctx));
            } else {
                frame(&inner, &ctx, page);
            }
            pages += 1;
        }
        println!("{pages} pages, {:?} each", start.elapsed() / pages as u32);
    });
}

/// Whether a cold markdown page costs the same per section however long it is.
#[cfg(feature = "markdown")]
#[test]
#[ignore = "profile harness: prints numbers"]
fn markdown_scaling() {
    on_big_stack(|| {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("a test runtime");
        let inner = InnerCanvas::new();
        let ctx = context(FrameCanvas::new(&inner), &runtime);
        println!(
            "{:>8} {:>10} {:>10} {:>12} {:>12}",
            "sections", "build us", "place us", "build/sect", "place/sect"
        );
        for sections in [10, 50, 200, 800] {
            let (mut build, mut place) = (Vec::new(), Vec::new());
            for sample in 0..7 {
                let cold = frame(&inner, &ctx, markdown_of(90_000 + sections * 10 + sample, sections));
                build.push(cold.0);
                place.push(cold.1);
            }
            let (build, place) = (median(build), median(place));
            println!(
                "{sections:>8} {build:>10.0} {place:>10.0} {:>12.1} {:>12.1}",
                build / sections as f64,
                place / sections as f64
            );
        }
    });
}
