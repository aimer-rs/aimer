//! A thin facade over the crate-private [`EventTree`](crate::event_tree::EventTree), compiled only
//! with the `bench-support` feature so `benches/event_tree.rs` can reach it.
//!
//! It forwards to the real tree and adds nothing of its own, so a timing taken through it is a
//! timing of the production code. Targets are named by their index, which is what
//! [`EventTargetId`](crate::event_tree::EventTargetId) is underneath.

use aimer_attribute::Bounds;

use crate::components::element::ElementId;
use crate::event_tree::{EventTargetId, EventTree};

/// The event tree, driven by target index.
#[derive(Default)]
pub struct BenchEventTree(EventTree);

impl BenchEventTree {
    /// Creates an empty tree.
    pub fn new() -> Self {
        Self(EventTree::new())
    }

    /// Registers a target under `parent` (an index returned earlier) and returns its index.
    ///
    /// # Panics
    ///
    /// Panics when `parent` was not registered.
    pub fn register(&mut self, element: ElementId, parent: Option<usize>) -> usize {
        let parent = parent.map(EventTargetId::from_index);
        self.0.register_under(element, parent, None).index()
    }

    /// Closes the subtree of `target`, as the build does after its last descendant.
    pub fn finish_subtree(&mut self, target: usize) {
        self.0.finish_subtree(EventTargetId::from_index(target));
    }

    /// Moves `target`; `None` makes it unbounded.
    pub fn set_bounds(&mut self, target: usize, bounds: Option<Bounds>) -> bool {
        self.0.update_bounds(EventTargetId::from_index(target), bounds)
    }

    /// The number of registered targets.
    pub fn len(&self) -> usize {
        self.0.elements().len()
    }

    /// Whether nothing is registered.
    pub fn is_empty(&self) -> bool {
        self.0.elements().is_empty()
    }

    /// How many targets in `range` contain `(x, y)`; walks the whole result, topmost first.
    pub fn count_hits(&self, range: std::ops::Range<usize>, x: f32, y: f32) -> usize {
        self.0.hit_test_range(range, x, y).count()
    }

    /// The topmost target in `range` containing `(x, y)`, which is all a first-hit caller reads.
    pub fn topmost_hit(&self, range: std::ops::Range<usize>, x: f32, y: f32) -> Option<usize> {
        self.0.hit_test_range(range, x, y).next().map(EventTargetId::index)
    }

    /// How many links lead from `target` to its root, as marking a hit path walks them.
    pub fn depth(&self, target: usize) -> usize {
        let mut depth = 0;
        let mut current = self.0.get(EventTargetId::from_index(target));
        while let Some(parent) = current.and_then(|entry| entry.parent()) {
            depth += 1;
            current = self.0.get(parent);
        }
        depth
    }
}
