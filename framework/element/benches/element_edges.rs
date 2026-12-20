//! What one step of a recursive element walk costs, taken apart.
//!
//! `element_walk` showed a recursive `visit_children` walk costing about 2.5x a flat list over the
//! same nodes, even when the whole tree is cached. This splits that gap into the pieces a walk is
//! made of, on trees small enough to stay cached so memory order is not part of it:
//!
//! * **edge**: handing one child to a `&mut dyn FnMut` visitor, which is `AnyElement::as_ref` plus
//!   the closure call. Measured on a root that owns N leaf children, so each child is exactly one
//!   edge and nothing else.
//! * **node**: calling `visit_children` through the vtable on a node, with a closure that counts.
//!   Measured on leaves (no edges, so just the call and the closure being made) and on internal
//!   nodes (four edges each). The edge cost falls out of the difference.
//! * **recursion**: the recursive walk against a flat loop that makes the same calls, so what is
//!   left is the recursive call and the closure that carries the running sum into it.
//!
//! Everything is the dev profile, which is where the framework is measured; the closure and vtable
//! calls are unoptimised there, and that is what is being priced.
//!
//! ```text
//! cargo bench -p aimer_element --profile dev --no-run
//! cargo bench -p aimer_element --profile dev --bench element_edges
//! ```

use std::hint::black_box;
use std::time::Duration;

use aimer_element::base::BuildContext;
use aimer_element::{
    AnyElement, Drawable, Element, EventElement, LayoutElement, Rebuildable, VisitorElement,
};
use criterion::{BenchmarkId, Criterion, Throughput, criterion_group, criterion_main};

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
        "ElementEdgesBenchNode"
    }
}
impl EventElement for Node {}
impl LayoutElement for Node {}
impl Rebuildable for Node {}
impl Drawable for Node {
    fn update(&self, _ctx: &BuildContext) {}
}

/// The same node, visiting its children with a counted `while` loop.
struct IndexedNode {
    children: Vec<AnyElement>,
    _state: [u64; 12],
}

impl VisitorElement for IndexedNode {
    fn visit_children<'a>(&'a self, visitor: &mut dyn FnMut(&'a dyn Element)) {
        // A counter, not `0..len`: `Range::next` is itself an unoptimised call here.
        let len = self.children.len();
        let mut index = 0;
        while index < len {
            visitor(self.children[index].as_ref());
            index += 1;
        }
    }
}
impl Element for IndexedNode {
    fn name(&self) -> &'static str {
        "ElementEdgesBenchIndexedNode"
    }
}
impl EventElement for IndexedNode {}
impl LayoutElement for IndexedNode {}
impl Rebuildable for IndexedNode {}
impl Drawable for IndexedNode {
    fn update(&self, _ctx: &BuildContext) {}
}

/// The same node again, indexing without a bounds check.
struct UncheckedNode {
    children: Vec<AnyElement>,
    _state: [u64; 12],
}

impl VisitorElement for UncheckedNode {
    fn visit_children<'a>(&'a self, visitor: &mut dyn FnMut(&'a dyn Element)) {
        let len = self.children.len();
        let mut index = 0;
        while index < len {
            // SAFETY: `index` is below the length read for this loop, and the vector is not
            // changed while it is visited.
            visitor(unsafe { self.children.get_unchecked(index) }.as_ref());
            index += 1;
        }
    }
}
impl Element for UncheckedNode {
    fn name(&self) -> &'static str {
        "ElementEdgesBenchUncheckedNode"
    }
}
impl EventElement for UncheckedNode {}
impl LayoutElement for UncheckedNode {}
impl Rebuildable for UncheckedNode {}
impl Drawable for UncheckedNode {
    fn update(&self, _ctx: &BuildContext) {}
}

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

#[inline(always)]
fn visit(element: &dyn Element) -> u64 {
    element.element_id().map_or(0, |id| id.get())
}

fn walk_recursive(element: &dyn Element) -> u64 {
    let mut sum = visit(element);
    element.visit_children(&mut |child| sum = sum.wrapping_add(walk_recursive(child)));
    sum
}

/// The recursion without the visit, so the visit's own cost can be taken out.
fn walk_recursive_no_visit(element: &dyn Element) -> u64 {
    let mut sum = 1u64;
    element.visit_children(&mut |child| sum = sum.wrapping_add(walk_recursive_no_visit(child)));
    sum
}

/// Every node in pre-order, split by whether it has children.
struct Nodes<'t> {
    all: Vec<&'t dyn Element>,
    leaves: Vec<&'t dyn Element>,
    internal: Vec<&'t dyn Element>,
}

fn collect<'t>(element: &'t dyn Element, nodes: &mut Nodes<'t>) {
    nodes.all.push(element);
    let mut has_children = false;
    element.visit_children(&mut |child| {
        has_children = true;
        collect(child, nodes);
    });
    if has_children {
        nodes.internal.push(element);
    } else {
        nodes.leaves.push(element);
    }
}

/// Calls `visit_children` on each node with a closure that only counts.
fn visit_children_flat(list: &[&dyn Element]) -> u64 {
    let mut edges = 0u64;
    for element in list {
        element.visit_children(&mut |_child| edges += 1);
    }
    edges
}

fn visit_flat(list: &[&dyn Element]) -> u64 {
    let mut sum = 0u64;
    for element in list {
        sum = sum.wrapping_add(visit(*element));
    }
    sum
}

/// The same iteration `Node::visit_children` does, with the visitor known at compile time.
#[inline(never)]
fn for_each_static<F: FnMut(&dyn Element)>(children: &[AnyElement], mut visitor: F) {
    for child in children {
        visitor(child.as_ref());
    }
}

fn config() -> Criterion {
    Criterion::default()
        .warm_up_time(Duration::from_millis(300))
        .measurement_time(Duration::from_secs(1))
        .sample_size(40)
}

fn edges(c: &mut Criterion) {
    eprintln!("AnyElement is {} bytes", size_of::<AnyElement>());
    let mut group = c.benchmark_group("edge");
    for depth in [5u32, 7] {
        let count = nodes_in(depth, 4) - 1;
        group.throughput(Throughput::Elements(count as u64));
        let mut root = Node::leaf();
        for _ in 0..count {
            root.children.push(Node::leaf().boxed());
        }
        let wide = root.boxed();

        // as_ref plus a dyn FnMut call per child: what `visit_children` costs per edge.
        group.bench_function(BenchmarkId::new("visit_children_dyn_closure", count), |b| {
            b.iter(|| {
                let mut edges = 0u64;
                black_box(wide.as_ref()).visit_children(&mut |_child| edges += 1);
                edges
            })
        });
        // The same visit with an index loop instead of the slice iterator.
        let indexed = {
            let mut node = IndexedNode {
                children: Vec::new(),
                _state: [0; 12],
            };
            for _ in 0..count {
                node.children.push(Node::leaf().boxed());
            }
            node.boxed()
        };
        group.bench_function(BenchmarkId::new("visit_children_indexed_loop", count), |b| {
            b.iter(|| {
                let mut edges = 0u64;
                black_box(indexed.as_ref()).visit_children(&mut |_child| edges += 1);
                edges
            })
        });
        let unchecked = {
            let mut node = UncheckedNode {
                children: Vec::new(),
                _state: [0; 12],
            };
            for _ in 0..count {
                node.children.push(Node::leaf().boxed());
            }
            node.boxed()
        };
        group.bench_function(BenchmarkId::new("visit_children_unchecked_loop", count), |b| {
            b.iter(|| {
                let mut edges = 0u64;
                black_box(unchecked.as_ref()).visit_children(&mut |_child| edges += 1);
                edges
            })
        });
        // The same loop with the visitor generic, so the call is direct.
        let slice = {
            let mut node = Node::leaf();
            for _ in 0..count {
                node.children.push(Node::leaf().boxed());
            }
            node
        };
        group.bench_function(BenchmarkId::new("static_closure", count), |b| {
            b.iter(|| {
                let mut edges = 0u64;
                for_each_static(black_box(&slice.children), |_child| edges += 1);
                edges
            })
        });
        // Only the deref, with no closure at all.
        group.bench_function(BenchmarkId::new("as_ref_only", count), |b| {
            b.iter(|| {
                let mut sum = 0usize;
                for child in black_box(&slice.children) {
                    sum = sum.wrapping_add(child.as_ref() as *const dyn Element as *const () as usize);
                }
                sum
            })
        });
        // The loop with neither.
        group.bench_function(BenchmarkId::new("iterate_only", count), |b| {
            b.iter(|| {
                let mut sum = 0usize;
                for child in black_box(&slice.children) {
                    sum = sum.wrapping_add(child as *const AnyElement as usize);
                }
                sum
            })
        });
    }
    group.finish();
}

fn nodes(c: &mut Criterion) {
    let mut group = c.benchmark_group("node");
    for depth in [5u32, 7] {
        let tree = build(depth, 4);
        let mut nodes = Nodes {
            all: Vec::new(),
            leaves: Vec::new(),
            internal: Vec::new(),
        };
        collect(tree.as_ref(), &mut nodes);
        let count = nodes.all.len();
        assert_eq!(count, nodes_in(depth, 4));
        // Four edges for every internal node and none for a leaf.
        assert_eq!(visit_children_flat(&nodes.internal), 4 * nodes.internal.len() as u64);
        assert_eq!(visit_children_flat(&nodes.leaves), 0);

        group.throughput(Throughput::Elements(nodes.leaves.len() as u64));
        group.bench_function(BenchmarkId::new("element_id_on_leaves", nodes.leaves.len()), |b| {
            b.iter(|| visit_flat(black_box(&nodes.leaves)))
        });
        group.bench_function(
            BenchmarkId::new("visit_children_on_leaves", nodes.leaves.len()),
            |b| b.iter(|| visit_children_flat(black_box(&nodes.leaves))),
        );
        group.throughput(Throughput::Elements(nodes.internal.len() as u64));
        group.bench_function(
            BenchmarkId::new("visit_children_on_internal_x4", nodes.internal.len()),
            |b| b.iter(|| visit_children_flat(black_box(&nodes.internal))),
        );
    }
    group.finish();
}

fn recursion(c: &mut Criterion) {
    let mut group = c.benchmark_group("recursion");
    for depth in [5u32, 7] {
        let tree = build(depth, 4);
        let mut nodes = Nodes {
            all: Vec::new(),
            leaves: Vec::new(),
            internal: Vec::new(),
        };
        collect(tree.as_ref(), &mut nodes);
        let count = nodes.all.len();
        group.throughput(Throughput::Elements(count as u64));

        // The flat loop makes every call the recursive walk makes except the recursive call.
        group.bench_function(BenchmarkId::new("flat_visit_plus_visit_children", count), |b| {
            b.iter(|| {
                let list = black_box(&nodes.all);
                let mut sum = 0u64;
                for element in list {
                    sum = sum.wrapping_add(visit(*element));
                    element.visit_children(&mut |_child| sum = sum.wrapping_add(1));
                }
                sum
            })
        });
        group.bench_function(BenchmarkId::new("recursive_with_visit", count), |b| {
            b.iter(|| walk_recursive(black_box(tree.as_ref())))
        });
        group.bench_function(BenchmarkId::new("recursive_no_visit", count), |b| {
            b.iter(|| walk_recursive_no_visit(black_box(tree.as_ref())))
        });
    }
    group.finish();
}

criterion_group! {
    name = benches;
    config = config();
    targets = edges, nodes, recursion
}
criterion_main!(benches);
