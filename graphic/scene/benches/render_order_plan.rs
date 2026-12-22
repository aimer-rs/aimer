//! What the paint-order plan costs when a few nodes of a deep tree have moved, as a
//! scroll or an animation leaves it.
//!
//! * **replay**: `edits` leaves below a chain of `depth` wrappers are moved, and the plan
//!   replays them. The damage lies outside the tree, so next to nothing is collected.
//! * **control**: an unchanged tree is planned. No geometry is derived, only collected,
//!   which makes this the control for comparing builds that change the derivation.
//!
//! ```text
//! cargo bench -p aimer_scene --profile dev --no-run
//! cargo bench -p aimer_scene --profile dev --bench render_order_plan
//! ```

use std::hint::black_box;
use std::time::Duration;

use aimer_primitives::{Mat3, Rect};
use aimer_scene::draw_cmd::{RenderNodeId, RenderTree};
use criterion::{BatchSize, Criterion, criterion_group, criterion_main};

/// A chain of `depth` wrappers with `leaves` children at its end.
fn deep_tree(depth: usize, leaves: usize) -> (RenderTree, Vec<RenderNodeId>) {
    let tree = RenderTree::new();
    let bounds = Rect::new(0.0, 0.0, 800.0, 800.0);
    let mut parent = tree.add_root(bounds).expect("finite bounds");
    for _ in 0..depth {
        parent = tree.add_child(parent, bounds).expect("the parent exists");
    }
    let leaves = (0..leaves)
        .map(|index| {
            let row = Rect::new(0.0, index as f32 * 20.0, 800.0, 20.0);
            tree.add_child(parent, row).expect("the parent exists")
        })
        .collect();
    tree.render_all();
    (tree, leaves)
}

fn bench(c: &mut Criterion) {
    let outside = [Rect::new(5_000.0, 5_000.0, 1.0, 1.0)];
    for (depth, edits) in [(32, 32), (128, 32), (128, 1)] {
        let (tree, leaves) = deep_tree(depth, edits);
        let mut step = 0u32;
        c.bench_function(&format!("replay/depth{depth}_edits{edits}"), |b| {
            b.iter_batched(
                || {
                    step = step.wrapping_add(1);
                    let shift = Mat3::translate((step % 2) as f32 + 1.0, 0.0);
                    for &leaf in &leaves {
                        tree.set_transform(leaf, shift).expect("the leaf exists");
                    }
                    tree.take_damage();
                },
                |()| black_box(tree.render_order(black_box(&outside))),
                BatchSize::PerIteration,
            )
        });
    }
    let (tree, _) = deep_tree(128, 32);
    c.bench_function("control/collect_unchanged", |b| b.iter(|| black_box(tree.render_all())));
}

criterion_group! {
    name = benches;
    config = Criterion::default()
        .warm_up_time(Duration::from_millis(300))
        .measurement_time(Duration::from_secs(1))
        .sample_size(40);
    targets = bench
}
criterion_main!(benches);
