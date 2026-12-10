//! Image widget and image cache hot paths.
//!
//! criterion is not a workspace dependency, so this is a plain `harness =
//! false` bench: each case is timed over several rounds and the median is
//! reported. Build once, then run the binary:
//!
//! ```text
//! cargo bench -p aimer_image --profile dev --bench image_cache --no-run
//! cargo bench -p aimer_image --profile dev --bench image_cache
//! ```
//!
//! Cases (all on one render thread, debug profile):
//! - `frame_retained`: one frame over `IMAGES` settled, retained image
//!   elements: `update`, `sync_paint_state`, and a recording only if asked.
//! - `rebuild_hit`: rebuilding `IMAGES` image elements whose pixels are already
//!   cached, then syncing and recording each once.
//! - `frame_loading`: one frame over `IMAGES` elements whose loads have not
//!   finished.

#![allow(clippy::disallowed_macros)]

use std::hint::black_box;
use std::path::{Path, PathBuf};

use aimer_attribute::{BoxConstraint, Dimension, Vec2d};
use aimer_canvas::{FrameCanvas, InnerCanvas};
use aimer_cupid::draw_cmd::{Rect, RenderTree};
use aimer_time::Instant;
use aimer_venus::Venus;
use aimer_widget::base::{BuildContext, ResolvedSize, WindowHandle};
use aimer_widget::{AnyElement, Widget};

const IMAGES: usize = 400;
const ROUNDS: usize = 21;
const SIDE: u32 = 16;
const SETTLE_GROUP: usize = 64;

fn context() -> BuildContext<'static> {
    let runtime = Box::leak(Box::new(
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("bench runtime builds"),
    ));
    let guard = Box::leak(Box::new(runtime.enter()));
    let _ = guard;
    let inner = Box::leak(Box::new(InnerCanvas::new()));
    let mut context = BuildContext::new(
        FrameCanvas::new(inner),
        ResolvedSize {
            width: 32.0,
            height: 32.0,
        },
        1.0,
        Vec2d::default(),
        Vec2d::default(),
        WindowHandle::headless(Default::default(), 1.0),
        tokio::runtime::Handle::current(),
    );
    context.box_constraint = BoxConstraint {
        min_width: 0.0,
        min_height: 0.0,
        max_width: 32.0,
        max_height: 32.0,
    };
    context
}

fn write_pngs(dir: &Path, prefix: &str, count: usize) -> Vec<PathBuf> {
    (0..count)
        .map(|index| {
            let path = dir.join(format!("{prefix}-{index}.png"));
            let image = image::RgbaImage::from_fn(SIDE, SIDE, |x, y| {
                image::Rgba([(index % 251) as u8, x as u8, y as u8, 255])
            });
            image.save(&path).expect("bench PNG is written");
            path
        })
        .collect()
}

fn build(path: &Path, ctx: &BuildContext) -> AnyElement {
    aimer_image::Image::file(path)
        .width(Dimension::Px(SIDE as f32))
        .height(Dimension::Px(SIDE as f32))
        .to_element(ctx)
}

struct Nodes {
    tree: RenderTree,
    nodes: Vec<aimer_cupid::draw_cmd::RenderNodeId>,
}

impl Nodes {
    fn new(count: usize) -> Self {
        let tree = RenderTree::new();
        let nodes = (0..count)
            .map(|index| {
                tree.add_root(Rect::new(index as f32 * 20.0, 0.0, 16.0, 16.0))
                    .expect("bench node is added")
            })
            .collect();
        Self { tree, nodes }
    }

    fn paint(&self, index: usize, element: &AnyElement, ctx: &BuildContext) {
        let node_context = self.tree.context(self.nodes[index]).expect("bench node exists");
        ctx.with_local_v2_paint_context(node_context, |ctx| element.paint(ctx));
    }

    fn painted_image(&self, index: usize) -> bool {
        self.tree
            .draw_list_snapshot(self.nodes[index])
            .is_ok_and(|snapshot| !snapshot.commands.is_empty())
    }
}

/// One frame of the retained image path: what the framework calls on every
/// visible image element each frame.
#[inline(never)]
fn frame(elements: &[AnyElement], nodes: &Nodes, ctx: &BuildContext) {
    for (index, element) in elements.iter().enumerate() {
        element.update(ctx);
        element.sync_paint_state(ctx);
        if element.paint_needs_recording(ctx) {
            nodes.paint(index, element, ctx);
        }
    }
}

fn settle(elements: &[AnyElement], first: usize, nodes: &Nodes, ctx: &BuildContext, venus: &Venus) {
    for _ in 0..20_000 {
        venus.run_microtasks();
        for (offset, element) in elements.iter().enumerate() {
            element.update(ctx);
            element.sync_paint_state(ctx);
            if element.paint_needs_recording(ctx) {
                nodes.paint(first + offset, element, ctx);
            }
        }
        if (first..first + elements.len()).all(|index| nodes.painted_image(index)) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_micros(200));
    }
    panic!("bench images did not settle");
}

fn median(mut samples: Vec<f64>) -> f64 {
    samples.sort_by(f64::total_cmp);
    samples[samples.len() / 2]
}

fn report(name: &str, samples: Vec<f64>) {
    let median = median(samples);
    println!(
        "{name:<16} {:>10.1} us/op   {:>8.3} us/image",
        median,
        median / IMAGES as f64
    );
}

fn main() {
    let dir = std::env::temp_dir().join(format!("aimer-image-bench-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("bench dir is created");
    let loaded = write_pngs(&dir, "loaded", IMAGES);
    let pending = write_pngs(&dir, "pending", IMAGES);

    let ctx = context();
    let venus = Venus::new();
    venus.install();

    // Settle IMAGES retained elements.
    let nodes = Nodes::new(IMAGES);
    let mut elements: Vec<AnyElement> = loaded.iter().map(|path| build(path, &ctx)).collect();
    // Settled in groups: more than ~128 images loading at once make the old
    // cache evict finished entries before their element claims them.
    for group in (0..IMAGES).step_by(SETTLE_GROUP) {
        let end = (group + SETTLE_GROUP).min(IMAGES);
        settle(&elements[group..end], group, &nodes, &ctx, &venus);
    }
    for _ in 0..3 {
        frame(&elements, &nodes, &ctx);
    }

    let mut samples = Vec::with_capacity(ROUNDS);
    for _ in 0..ROUNDS {
        let start = Instant::now();
        frame(black_box(&elements), &nodes, &ctx);
        samples.push(start.elapsed().as_secs_f64() * 1e6);
    }
    report("frame_retained", samples);

    let mut samples = Vec::with_capacity(ROUNDS);
    for _ in 0..ROUNDS {
        let start = Instant::now();
        let rebuilt: Vec<AnyElement> = loaded.iter().map(|path| build(path, &ctx)).collect();
        frame(&rebuilt, &nodes, &ctx);
        samples.push(start.elapsed().as_secs_f64() * 1e6);
        elements = black_box(rebuilt);
    }
    report("rebuild_hit", samples);
    assert!((0..IMAGES).all(|index| nodes.painted_image(index)));
    drop(elements);

    // Loads that were started but whose work never runs: Venus is not polled.
    let waiting: Vec<AnyElement> = pending.iter().map(|path| build(path, &ctx)).collect();
    let waiting_nodes = Nodes::new(IMAGES);
    frame(&waiting, &waiting_nodes, &ctx);
    let mut samples = Vec::with_capacity(ROUNDS);
    for _ in 0..ROUNDS {
        let start = Instant::now();
        frame(black_box(&waiting), &waiting_nodes, &ctx);
        samples.push(start.elapsed().as_secs_f64() * 1e6);
    }
    report("frame_loading", samples);

    Venus::uninstall();
    let _ = std::fs::remove_dir_all(&dir);
}
