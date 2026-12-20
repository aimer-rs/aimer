//! Timings for the event tree's data layout.
//!
//! What it answers:
//!
//! * `hit_test`: how a query over the bounds columns scales with the number of targets, for a
//!   miss (a full scan), a hit at the front or at the back of the paint order, and a stack of
//!   targets that all contain the point.
//! * `bounds_refresh`: writing every target's bounds after a layout change, in target order and in
//!   `HashMap` order, which is the order `synchronize_event_tree` visits them in. Both compute the
//!   bounds from the index, so the difference is the write pattern over the four columns alone;
//!   the real refresh also resolves each element through the tree first, which this leaves out.
//! * `build`: registering targets, against a floor that only pushes the four bounds columns. The
//!   gap is what the per-target entry (ids, parent links, a `children` vector) costs to build.
//! * `ancestors`: walking parent links the way marking a hit path does.
//!
//! The bench is built and run in the dev profile, as the workspace measures:
//!
//! ```text
//! cargo bench -p aimer_element --features bench-support --profile dev --no-run
//! cargo bench -p aimer_element --features bench-support --profile dev
//! ```

use std::hint::black_box;
use std::time::Duration;

use aimer_attribute::Bounds;
use aimer_element::base::BuildContext;
use aimer_element::event_tree_bench::BenchEventTree;
use aimer_element::{
    Drawable, Element, ElementId, EventElement, LayoutElement, Rebuildable, VisitorElement,
};
use criterion::{BatchSize, BenchmarkId, Criterion, criterion_group, criterion_main};
use hashbrown::HashMap;

/// An element that does nothing; it exists to be given an identity.
struct Probe;

impl VisitorElement for Probe {}
impl Element for Probe {
    fn name(&self) -> &'static str {
        "EventTreeBenchProbe"
    }
}
impl EventElement for Probe {}
impl LayoutElement for Probe {}
impl Rebuildable for Probe {}
impl Drawable for Probe {
    fn update(&self, _ctx: &BuildContext) {}
}

fn ids(count: usize) -> Vec<ElementId> {
    (0..count).map(|_| Probe.boxed().id()).collect()
}

/// `index`'s box on a grid of 10 x 10 boxes, 12 apart, `columns` wide.
fn grid_box(index: usize, columns: usize) -> Bounds {
    let (column, row) = (index % columns, index / columns);
    Bounds::new(column as f32 * 12.0, row as f32 * 12.0, 10.0, 10.0)
}

fn columns_for(count: usize) -> usize {
    (count as f64).sqrt().ceil() as usize
}

/// `count` roots laid out on a grid, in paint order.
fn grid_tree(ids: &[ElementId]) -> BenchEventTree {
    let columns = columns_for(ids.len());
    let mut tree = BenchEventTree::new();
    for (index, id) in ids.iter().enumerate() {
        let target = tree.register(*id, None);
        tree.set_bounds(target, Some(grid_box(index, columns)));
    }
    tree
}

const SIZES: [usize; 3] = [256, 2_048, 16_384];

fn hit_test(c: &mut Criterion) {
    let mut group = c.benchmark_group("hit_test");
    for count in SIZES {
        let ids = ids(count);
        let tree = grid_tree(&ids);
        let columns = columns_for(count);
        let center = |index: usize| {
            let bounds = grid_box(index, columns);
            (bounds.x + 5.0, bounds.y + 5.0)
        };
        let (first_x, first_y) = center(0);
        let (last_x, last_y) = center(count - 1);

        // Nothing contains the point, so the whole range is scanned.
        group.bench_with_input(BenchmarkId::new("miss", count), &tree, |b, tree| {
            b.iter(|| tree.topmost_hit(0..tree.len(), black_box(-50.0), black_box(-50.0)))
        });
        // The last target, which is where the scan starts.
        group.bench_with_input(BenchmarkId::new("hit_topmost", count), &tree, |b, tree| {
            b.iter(|| tree.topmost_hit(0..tree.len(), black_box(last_x), black_box(last_y)))
        });
        // The first target, which is found only after the scan has gone through the rest.
        group.bench_with_input(BenchmarkId::new("hit_bottommost", count), &tree, |b, tree| {
            b.iter(|| tree.topmost_hit(0..tree.len(), black_box(first_x), black_box(first_y)))
        });
        // A 32-target branch in the middle, as a boundary's child range would be.
        let branch = count / 2..count / 2 + 32;
        let (branch_x, branch_y) = center(count / 2 + 16);
        group.bench_with_input(BenchmarkId::new("branch_of_32", count), &tree, |b, tree| {
            b.iter(|| {
                tree.topmost_hit(branch.clone(), black_box(branch_x), black_box(branch_y))
            })
        });
    }

    // Every target contains the point: the iterator runs once per target.
    for count in [256usize, 2_048] {
        let ids = ids(count);
        let mut tree = BenchEventTree::new();
        for id in &ids {
            let target = tree.register(*id, None);
            tree.set_bounds(target, Some(Bounds::new(0.0, 0.0, 100.0, 100.0)));
        }
        group.bench_with_input(BenchmarkId::new("all_overlap", count), &tree, |b, tree| {
            b.iter(|| tree.count_hits(0..tree.len(), black_box(50.0), black_box(50.0)))
        });
    }
    group.finish();
}

fn bounds_refresh(c: &mut Criterion) {
    let mut group = c.benchmark_group("bounds_refresh");
    for count in SIZES {
        let ids = ids(count);
        let columns = columns_for(count);
        let by_element: HashMap<ElementId, usize> =
            ids.iter().enumerate().map(|(index, id)| (*id, index)).collect();

        group.bench_function(BenchmarkId::new("target_order", count), |b| {
            let mut tree = grid_tree(&ids);
            b.iter(|| {
                for target in 0..count {
                    tree.set_bounds(target, Some(grid_box(black_box(target), columns)));
                }
            })
        });
        group.bench_function(BenchmarkId::new("hash_order", count), |b| {
            let mut tree = grid_tree(&ids);
            b.iter(|| {
                for (_, &target) in &by_element {
                    tree.set_bounds(target, Some(grid_box(black_box(target), columns)));
                }
            })
        });
        // Control: the targets in hash order, walked from a plain vector. The writes scatter as in
        // `hash_order`, but nothing iterates a hash table, so the gap to `target_order` is the
        // write pattern alone.
        let hash_sequence: Vec<usize> = by_element.values().copied().collect();
        group.bench_function(BenchmarkId::new("hash_sequence_in_vec", count), |b| {
            let mut tree = grid_tree(&ids);
            b.iter(|| {
                for &target in &hash_sequence {
                    tree.set_bounds(target, Some(grid_box(black_box(target), columns)));
                }
            })
        });
        // Control: iterating the table with nothing written, which is what hashing adds.
        group.bench_function(BenchmarkId::new("hash_iteration_only", count), |b| {
            b.iter(|| {
                let mut sum = 0usize;
                for (_, &target) in &by_element {
                    sum = sum.wrapping_add(black_box(target));
                }
                sum
            })
        });
    }
    group.finish();
}

/// Registers a complete tree of `branching` children per target, `depth` levels below `parent`,
/// in paint order, taking identities from `ids`. Returns how many it used.
fn register_nested(
    tree: &mut BenchEventTree,
    ids: &[ElementId],
    parent: Option<usize>,
    depth: u32,
    branching: usize,
) -> usize {
    let target = tree.register(ids[0], parent);
    tree.set_bounds(target, Some(Bounds::new(0.0, 0.0, 10.0, 10.0)));
    let mut used = 1;
    if depth > 0 {
        for _ in 0..branching {
            used += register_nested(tree, &ids[used..], Some(target), depth - 1, branching);
        }
    }
    tree.finish_subtree(target);
    used
}

fn targets_in(depth: u32, branching: usize) -> usize {
    (0..=depth).map(|level| branching.pow(level)).sum()
}

fn build(c: &mut Criterion) {
    let mut group = c.benchmark_group("build");
    for depth in [4u32, 6] {
        let count = targets_in(depth, 4);
        let ids = ids(count);

        group.bench_function(BenchmarkId::new("floor_columns_only", count), |b| {
            b.iter_batched(
                || (),
                |()| {
                    // Plain pushes: iterator adapters would be timed unoptimized here.
                    let (mut min_x, mut min_y) = (Vec::new(), Vec::new());
                    let (mut max_x, mut max_y) = (Vec::new(), Vec::new());
                    for index in 0..count {
                        let at = black_box(index as f32);
                        min_x.push(at);
                        min_y.push(at);
                        max_x.push(at + 10.0);
                        max_y.push(at + 10.0);
                    }
                    let columns = (min_x, min_y, max_x, max_y);
                    columns
                },
                BatchSize::SmallInput,
            )
        });
        group.bench_function(BenchmarkId::new("flat_roots", count), |b| {
            b.iter_batched(
                || (),
                |()| {
                    let mut tree = BenchEventTree::new();
                    for id in &ids {
                        let target = tree.register(*id, None);
                        tree.set_bounds(target, Some(Bounds::new(0.0, 0.0, 10.0, 10.0)));
                    }
                    tree
                },
                BatchSize::SmallInput,
            )
        });
        group.bench_function(BenchmarkId::new("fanout_4", count), |b| {
            b.iter_batched(
                || (),
                |()| {
                    let mut tree = BenchEventTree::new();
                    register_nested(&mut tree, &ids, None, depth, 4);
                    tree
                },
                BatchSize::SmallInput,
            )
        });
    }
    group.finish();
}

fn ancestors(c: &mut Criterion) {
    let mut group = c.benchmark_group("ancestors");
    for depth in [8u32, 32] {
        let ids = ids(depth as usize + 1);
        let mut tree = BenchEventTree::new();
        // A chain: every target has exactly one child.
        register_nested(&mut tree, &ids, None, depth, 1);
        let deepest = tree.len() - 1;
        group.bench_with_input(BenchmarkId::new("chain", depth), &tree, |b, tree| {
            b.iter(|| tree.depth(black_box(deepest)))
        });
    }
    group.finish();
}

fn config() -> Criterion {
    Criterion::default()
        .warm_up_time(Duration::from_millis(500))
        .measurement_time(Duration::from_secs(2))
        .sample_size(40)
}

criterion_group! {
    name = benches;
    config = config();
    targets = hit_test, bounds_refresh, build, ancestors
}
criterion_main!(benches);
