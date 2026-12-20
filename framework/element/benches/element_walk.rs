//! What walking the retained element tree costs, by the order the nodes are visited in.
//!
//! The tree is one boxed element per node, each owning its children as `AnyElement`s, which is how
//! widgets hold them. A visit calls `element_id()` through the vtable, so it reads the node and
//! pays one dynamic call, like the smallest real pass. The same nodes are visited four ways:
//!
//! * `recursive`: following `visit_children`, as update, layout and rebuild walks do;
//! * `preorder`: a flat list of node pointers in pre-order, as the dispatcher's path index keeps;
//! * `shuffled`: the same list in random order, which is what no locality at all costs;
//! * `floor_vec`: summing a plain `Vec<u64>` of as many ids, the loop with no node behind it.
//!
//! Each runs over two memory states. `fresh` builds the tree on an untouched allocator, so nodes
//! sit in the order they were made. `fragmented` first allocates twice the nodes and frees a random
//! half, so the tree takes blocks scattered through twice the memory, as a tree that has been
//! rebuilt many times does.
//!
//! Limits: nodes are allocated through the thread-local pool, not an application `UiAllocator`; a
//! node is about 150 bytes where real ones are larger; the visit reads one field, where real
//! passes read more. The pre-order and shuffled walks only need the node pointers, so they show
//! the best a flat visit list could do, not what building and keeping it would cost.
//!
//! ```text
//! cargo bench -p aimer_element --profile dev --no-run
//! cargo bench -p aimer_element --profile dev --bench element_walk
//! ```

use std::hint::black_box;
use std::time::Duration;

use aimer_element::base::BuildContext;
use aimer_element::{
    AnyElement, Drawable, Element, EventElement, LayoutElement, Rebuildable, VisitorElement,
};
use criterion::{BenchmarkId, Criterion, Throughput, criterion_group, criterion_main};

/// A node with children and some state of its own, so its block is larger than a bare pointer.
struct Node {
    children: Vec<AnyElement>,
    _state: [u64; 12],
}

impl Node {
    fn leaf() -> Self {
        Self {
            children: Vec::new(),
            _state: [0; 12],
        }
    }
}

impl VisitorElement for Node {
    fn visit_children<'a>(&'a self, visitor: &mut dyn FnMut(&'a dyn Element)) {
        for child in &self.children {
            visitor(child.as_ref());
        }
    }
}
impl Element for Node {
    fn name(&self) -> &'static str {
        "ElementWalkBenchNode"
    }
}
impl EventElement for Node {}
impl LayoutElement for Node {}
impl Rebuildable for Node {}
impl Drawable for Node {
    fn update(&self, _ctx: &BuildContext) {}
}

/// A complete tree, `fanout` children per node and `depth` levels below the root. Children are
/// made before their parent, so a fresh tree is allocated in post-order.
fn build(depth: u32, fanout: usize) -> AnyElement {
    let mut node = Node::leaf();
    if depth > 0 {
        for _ in 0..fanout {
            node.children.push(build(depth - 1, fanout));
        }
    }
    node.boxed()
}

fn nodes_in(depth: u32, fanout: usize) -> usize {
    (0..=depth).map(|level| fanout.pow(level)).sum()
}

struct Xorshift(u64);

impl Xorshift {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn shuffle<T>(&mut self, items: &mut [T]) {
        for index in (1..items.len()).rev() {
            let other = (self.next() % (index as u64 + 1)) as usize;
            items.swap(index, other);
        }
    }
}

/// The visit every variant does to a node.
#[inline(always)]
fn visit(element: &dyn Element) -> u64 {
    element.element_id().map_or(0, |id| id.get())
}

fn walk_recursive(element: &dyn Element) -> u64 {
    let mut sum = visit(element);
    element.visit_children(&mut |child| sum = sum.wrapping_add(walk_recursive(child)));
    sum
}

fn collect_preorder<'t>(element: &'t dyn Element, out: &mut Vec<*const (dyn Element + 't)>) {
    out.push(element);
    element.visit_children(&mut |child| collect_preorder(child, out));
}

fn walk_list(list: &[*const dyn Element]) -> u64 {
    let mut sum = 0u64;
    for &pointer in list {
        // SAFETY: every pointer was taken from the tree the caller keeps alive and unmoved for
        // the whole measurement; the tree is only read.
        sum = sum.wrapping_add(visit(unsafe { &*pointer }));
    }
    sum
}

/// Builds the tree on a fresh allocator or after fragmenting it, and times the four walks.
fn measure(c: &mut Criterion, state: &str, fragmented: bool) {
    let mut group = c.benchmark_group(format!("element_walk/{state}"));
    for depth in [5u32, 7, 8] {
        let count = nodes_in(depth, 4);
        group.throughput(Throughput::Elements(count as u64));

        // The decoys stay alive until the tree is done with: the blocks between the freed ones
        // are theirs, and keep the tree's blocks apart.
        let mut rng = Xorshift(0x9E37_79B9_7F4A_7C15);
        let mut kept_decoys = Vec::new();
        if fragmented {
            let mut decoys: Vec<AnyElement> = Vec::with_capacity(count * 2);
            for _ in 0..count * 2 {
                decoys.push(Node::leaf().boxed());
            }
            rng.shuffle(&mut decoys);
            kept_decoys = decoys.split_off(count);
            drop(decoys);
        }

        let tree = build(depth, 4);
        let mut preorder: Vec<*const dyn Element> = Vec::with_capacity(count);
        collect_preorder(tree.as_ref(), &mut preorder);
        assert_eq!(preorder.len(), count);
        report_layout(state, count, &preorder);
        let mut shuffled = preorder.clone();
        rng.shuffle(&mut shuffled);
        let ids: Vec<u64> = (0..count as u64).collect();
        let expected = walk_recursive(tree.as_ref());
        assert_eq!(walk_list(&preorder), expected);
        assert_eq!(walk_list(&shuffled), expected);

        group.bench_function(BenchmarkId::new("recursive", count), |b| {
            b.iter(|| walk_recursive(black_box(tree.as_ref())))
        });
        group.bench_function(BenchmarkId::new("preorder", count), |b| {
            b.iter(|| walk_list(black_box(&preorder)))
        });
        group.bench_function(BenchmarkId::new("shuffled", count), |b| {
            b.iter(|| walk_list(black_box(&shuffled)))
        });
        group.bench_function(BenchmarkId::new("floor_vec", count), |b| {
            b.iter(|| {
                let mut sum = 0u64;
                for &id in black_box(&ids) {
                    sum = sum.wrapping_add(id);
                }
                sum
            })
        });
        drop(tree);
        drop(kept_decoys);
    }
    group.finish();
}

/// Prints how far apart consecutive pre-order nodes sit in memory, to show the state is what its
/// name says: a fresh tree is mostly neighbours, a fragmented one is not.
fn report_layout(state: &str, count: usize, preorder: &[*const dyn Element]) {
    let mut gaps: Vec<usize> = Vec::with_capacity(count);
    for pair in preorder.windows(2) {
        let (a, b) = (pair[0] as *const () as usize, pair[1] as *const () as usize);
        gaps.push(a.abs_diff(b));
    }
    gaps.sort_unstable();
    let near = gaps.partition_point(|&gap| gap <= 4096) as f64 / gaps.len() as f64;
    let lowest = preorder.iter().map(|p| *p as *const () as usize).min().unwrap_or(0);
    let highest = preorder.iter().map(|p| *p as *const () as usize).max().unwrap_or(0);
    eprintln!(
        "layout {state} {count}: median gap {} B, {:.0}% within 4 KiB, span {} KiB",
        gaps[gaps.len() / 2],
        near * 100.0,
        (highest - lowest) / 1024
    );
}

fn fresh(c: &mut Criterion) {
    measure(c, "fresh", false);
}

fn fragmented(c: &mut Criterion) {
    measure(c, "fragmented", true);
}

fn config() -> Criterion {
    Criterion::default()
        .warm_up_time(Duration::from_millis(300))
        .measurement_time(Duration::from_secs(1))
        .sample_size(30)
}

criterion_group! {
    name = benches;
    config = config();
    targets = fresh, fragmented
}
criterion_main!(benches);
