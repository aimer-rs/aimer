use std::ops::Range;

use aimer_attribute::Bounds;
use aimer_simd::kernels::rfind_rect_containing;
use hashbrown::HashMap;

use crate::components::element::ElementId;

/// Identifies one registered target in an [`EventTree`].
///
/// Elements that do not handle events never receive an event-target ID and do
/// not appear in the event tree.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) struct EventTargetId(usize);

impl EventTargetId {
    #[inline]
    pub(super) const fn from_index(index: usize) -> Self {
        Self(index)
    }

    #[inline]
    pub(super) const fn index(self) -> usize {
        self.0
    }
}

/// A sparse event-tree entry for one event-handling element.
pub(super) struct EventElement {
    element: ElementId,
    parent: Option<EventTargetId>,
    parent_branch: Option<ElementId>,
    subtree_end: usize,
    children: Vec<EventTargetId>,
}

impl EventElement {
    /// Returns the ID of the corresponding general-tree element.
    #[inline]
    pub(super) const fn element_id(&self) -> ElementId {
        self.element
    }

    /// Returns the closest event-handling ancestor, if one exists.
    #[inline]
    pub(super) const fn parent(&self) -> Option<EventTargetId> {
        self.parent
    }

    /// Returns the structural child branch below `parent` that contains this
    /// target. Indexed hit-test boundaries use it to retain their own child
    /// filtering while targets below transparent wrappers remain flattened.
    #[inline]
    pub(super) const fn parent_branch(&self) -> Option<ElementId> {
        self.parent_branch
    }

    /// Returns the half-open target-index range occupied by this target and
    /// its descendants.
    #[inline]
    pub(super) fn subtree_range(&self, target: EventTargetId) -> Range<usize> {
        target.index()..self.subtree_end
    }

    /// Returns event-handling descendants whose nearest event ancestor is this
    /// target, in paint order.
    #[inline]
    pub(super) fn children(&self) -> &[EventTargetId] {
        &self.children
    }
}

/// A sparse hit-test view over the general element tree.
///
/// Register only elements that handle events. Their bounds are kept apart from
/// them, as columns in registration order, and a hit test compares several
/// targets at a time. Since registrations follow paint order,
/// [`hit_test`](Self::hit_test) searches from the end and yields overlapping
/// targets topmost first. The event tree stores IDs instead of references,
/// leaving element ownership in the general tree and avoiding self-referential
/// data.
#[derive(Default)]
pub(super) struct EventTree {
    elements: Vec<EventElement>,
    roots: Vec<EventTargetId>,
    boundary_branches: HashMap<(EventTargetId, ElementId), Range<usize>>,
    bounds: TargetBounds,
    /// Where each target's element sits in the dispatcher's path index, by target. A refresh
    /// reaches the element through this slot instead of hashing its identity; `NO_SLOT` until
    /// the build records one.
    path_slots: Vec<usize>,
}

/// A target whose path-index slot was never recorded.
const NO_SLOT: usize = usize::MAX;

/// Where every target is: one column for each edge, indexed by target.
///
/// A target without bounds is held as the whole plane, so a hit test needs no
/// case for it.
#[derive(Default)]
struct TargetBounds {
    min_x: Vec<f32>,
    min_y: Vec<f32>,
    max_x: Vec<f32>,
    max_y: Vec<f32>,
}

impl TargetBounds {
    #[inline]
    fn len(&self) -> usize {
        self.min_x.len()
    }

    #[inline]
    fn push_unbounded(&mut self) {
        self.min_x.push(f32::NEG_INFINITY);
        self.min_y.push(f32::NEG_INFINITY);
        self.max_x.push(f32::INFINITY);
        self.max_y.push(f32::INFINITY);
    }

    /// Moves `target`, which must have been pushed.
    #[inline]
    fn set(&mut self, target: usize, bounds: Option<Bounds>) {
        let (min_x, min_y, max_x, max_y) = match bounds {
            // The far edges as `Bounds::is_inside` works them out.
            Some(bounds) => (bounds.x, bounds.y, bounds.x + bounds.width, bounds.y + bounds.height),
            None => (f32::NEG_INFINITY, f32::NEG_INFINITY, f32::INFINITY, f32::INFINITY),
        };
        self.min_x[target] = min_x;
        self.min_y[target] = min_y;
        self.max_x[target] = max_x;
        self.max_y[target] = max_y;
    }

    /// The last target in `range` that contains `(x, y)`. The range must lie
    /// within the targets pushed.
    #[inline]
    fn rfind(&self, range: Range<usize>, x: f32, y: f32) -> Option<usize> {
        rfind_rect_containing(&self.min_x, &self.min_y, &self.max_x, &self.max_y, range, x, y)
    }
}

impl EventTree {
    /// Creates an empty event tree.
    #[inline]
    pub(super) fn new() -> Self {
        Self::default()
    }

    pub(super) fn register_under(
        &mut self,
        element: ElementId,
        parent: Option<EventTargetId>,
        parent_branch: Option<ElementId>,
    ) -> EventTargetId {
        let target = EventTargetId(self.elements.len());
        if let Some(parent) = parent {
            self.elements
                .get_mut(parent.0)
                .expect("event parent is registered before its children")
                .children
                .push(target);
        } else {
            self.roots.push(target);
        }
        self.elements.push(EventElement {
            element,
            parent,
            parent_branch,
            subtree_end: target.index() + 1,
            children: Vec::new(),
        });
        self.bounds.push_unbounded();
        self.path_slots.push(NO_SLOT);
        target
    }

    /// Records where `target`'s element sits in the path index.
    ///
    /// The slot holds as long as the path index keeps its shape, which is exactly when the event
    /// tree is kept: a rebuilt path index marks the tree stale, and a patch keeps every position.
    #[inline]
    pub(super) fn set_path_slot(&mut self, target: EventTargetId, slot: usize) {
        if let Some(entry) = self.path_slots.get_mut(target.index()) {
            *entry = slot;
        }
    }

    /// The path-index slot recorded for `target`, if it has one.
    #[inline]
    pub(super) fn path_slot(&self, target: EventTargetId) -> Option<usize> {
        self.path_slots
            .get(target.index())
            .copied()
            .filter(|&slot| slot != NO_SLOT)
    }

    pub(super) fn finish_subtree(&mut self, target: EventTargetId) {
        let end = self.elements.len();
        if let Some(element) = self.elements.get_mut(target.index()) {
            element.subtree_end = end;
        }
    }

    pub(super) fn register_boundary_branch(
        &mut self,
        boundary: EventTargetId,
        branch: ElementId,
        targets: Range<usize>,
    ) {
        if !targets.is_empty() {
            self.boundary_branches.insert((boundary, branch), targets);
        }
    }

    #[inline]
    pub(super) fn boundary_branch_range(&self, boundary: EventTargetId, branch: ElementId) -> Option<Range<usize>> {
        self.boundary_branches.get(&(boundary, branch)).cloned()
    }

    #[inline]
    pub(super) fn target_contains(&self, target: EventTargetId, x: f32, y: f32) -> bool {
        let index = target.index();
        index < self.bounds.len() && self.bounds.rfind(index..index + 1, x, y).is_some()
    }

    /// Returns the registered target at `target`, if it still exists.
    #[inline]
    pub(super) fn get(&self, target: EventTargetId) -> Option<&EventElement> {
        self.elements.get(target.0)
    }

    /// Returns the event targets without event-handling ancestors.
    #[inline]
    pub(super) fn roots(&self) -> &[EventTargetId] {
        &self.roots
    }

    pub(super) fn update_bounds(&mut self, target: EventTargetId, bounds: Option<Bounds>) -> bool {
        if target.index() >= self.bounds.len() {
            return false;
        }
        self.bounds.set(target.index(), bounds);
        true
    }

    /// Returns event targets containing `(x, y)`, topmost first.
    ///
    /// The returned IDs can be resolved through [`get`](Self::get), then
    /// [`EventElement::element_id`] can be used to find the handler in the
    /// general element tree. Bounds should be written in the same coordinate
    /// space as the hit-test point; layout should account for ancestor offsets
    /// and clipping when it updates them.
    #[inline]
    pub(super) fn hit_test(&self, x: f32, y: f32) -> impl Iterator<Item = EventTargetId> + '_ {
        self.hit_test_range(0..self.elements.len(), x, y)
    }

    /// Returns targets within `range` that contain `(x, y)`, in topmost-first
    /// order. Nothing outside the range is looked at, so a boundary's child
    /// range leaves out the targets of its other children.
    #[inline]
    pub(super) fn hit_test_range(
        &self,
        range: Range<usize>,
        x: f32,
        y: f32,
    ) -> impl Iterator<Item = EventTargetId> + '_ {
        let start = range.start.min(self.bounds.len());
        EventTreeHitTest {
            bounds: &self.bounds,
            start,
            end: range.end.clamp(start, self.bounds.len()),
            x,
            y,
        }
    }

    /// Returns the registered event targets in paint order.
    #[inline]
    pub(super) fn elements(&self) -> &[EventElement] {
        &self.elements
    }
}

/// The targets of `start..end` that contain a point, from the end.
struct EventTreeHitTest<'a> {
    bounds: &'a TargetBounds,
    start: usize,
    /// Everything from here up has been searched.
    end: usize,
    x: f32,
    y: f32,
}

impl Iterator for EventTreeHitTest<'_> {
    type Item = EventTargetId;

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        let found = self.bounds.rfind(self.start..self.end, self.x, self.y);
        self.end = found.unwrap_or(self.start);
        found.map(EventTargetId)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::BuildContext;
    use crate::{Drawable, Element, EventElement, LayoutElement, Rebuildable, VisitorElement};

    struct Probe;

    impl VisitorElement for Probe {}

    impl Element for Probe {
        fn name(&self) -> &'static str {
            "EventTreeProbe"
        }
    }

    impl EventElement for Probe {}
    impl LayoutElement for Probe {}
    impl Rebuildable for Probe {}

    impl Drawable for Probe {
        fn update(&self, _ctx: &BuildContext) {}
    }

    #[test]
    fn range_query_skips_unbounded_targets_outside_the_requested_branch() {
        let mut tree = EventTree::new();
        for _ in 0..2_048 {
            let element = Probe.boxed();
            tree.register_under(element.id(), None, None);
        }

        let hits: Vec<_> = tree.hit_test_range(500..505, 5.0, 5.0).collect();

        assert_eq!(hits, (500..505).rev().map(EventTargetId).collect::<Vec<_>>());
    }

    /// A tree of `bounds`, all under no parent, in paint order.
    fn tree_of(bounds: &[Option<Bounds>]) -> EventTree {
        let mut tree = EventTree::new();
        for &bounds in bounds {
            let target = tree.register_under(Probe.boxed().id(), None, None);
            assert!(tree.update_bounds(target, bounds));
        }
        tree
    }

    fn hits(tree: &EventTree, x: f32, y: f32) -> Vec<usize> {
        tree.hit_test(x, y).map(EventTargetId::index).collect()
    }

    fn square(x: f32, y: f32) -> Option<Bounds> {
        Some(Bounds::new(x, y, 10.0, 10.0))
    }

    #[test]
    fn overlapping_targets_are_yielded_topmost_first() {
        let tree = tree_of(&[square(0.0, 0.0), square(50.0, 50.0), square(5.0, 5.0), None]);

        assert_eq!(hits(&tree, 7.0, 7.0), [3, 2, 0]);
        assert_eq!(hits(&tree, 55.0, 55.0), [3, 1]);
        assert_eq!(hits(&tree, 30.0, 30.0), [3]);
    }

    #[test]
    fn a_target_includes_its_edges() {
        let tree = tree_of(&[square(10.0, 20.0)]);

        for (x, y) in [(10.0, 20.0), (20.0, 20.0), (10.0, 30.0), (20.0, 30.0)] {
            assert_eq!(hits(&tree, x, y), [0], "({x}, {y})");
        }
        for (x, y) in [(9.9, 25.0), (20.1, 25.0), (15.0, 19.9), (15.0, 30.1)] {
            assert_eq!(hits(&tree, x, y), [0usize; 0], "({x}, {y})");
        }
    }

    #[test]
    fn a_target_without_bounds_is_hit_even_far_outside() {
        let tree = tree_of(&[None, square(0.0, 0.0)]);

        assert_eq!(hits(&tree, f32::MIN, f32::MIN), [0]);
        assert_eq!(hits(&tree, f32::MAX, f32::MAX), [0]);
    }

    #[test]
    fn a_new_target_has_no_bounds_until_it_is_given_some() {
        let mut tree = EventTree::new();
        let target = tree.register_under(Probe.boxed().id(), None, None);

        assert!(tree.target_contains(target, 1e9, -1e9));
        assert_eq!(hits(&tree, 1e9, -1e9), [0]);
    }

    #[test]
    fn bounds_that_change_are_the_ones_tested() {
        let mut tree = tree_of(&[square(0.0, 0.0), square(100.0, 0.0)]);
        let first = EventTargetId::from_index(0);

        tree.update_bounds(first, square(200.0, 0.0));
        assert_eq!(hits(&tree, 5.0, 5.0), [0usize; 0]);
        assert_eq!(hits(&tree, 205.0, 5.0), [0]);
        assert!(tree.target_contains(first, 205.0, 5.0));
        assert!(!tree.target_contains(first, 5.0, 5.0));

        tree.update_bounds(first, None);
        assert_eq!(hits(&tree, 5.0, 5.0), [0]);
    }

    #[test]
    fn bounds_of_negative_or_unknown_size_contain_nothing() {
        let tree = tree_of(&[
            Some(Bounds::new(0.0, 0.0, -10.0, 10.0)),
            Some(Bounds::new(0.0, 0.0, f32::NAN, 10.0)),
            Some(Bounds::new(f32::NAN, 0.0, 10.0, 10.0)),
        ]);

        for x in [-5.0, 0.0, 5.0] {
            assert_eq!(hits(&tree, x, 5.0), [0usize; 0], "{x}");
        }
    }

    #[test]
    fn a_path_slot_is_only_reported_once_recorded() {
        let mut tree = tree_of(&[None, None]);
        let (first, second) = (EventTargetId::from_index(0), EventTargetId::from_index(1));

        assert_eq!(tree.path_slot(first), None);
        tree.set_path_slot(second, 41);
        assert_eq!(tree.path_slot(first), None);
        assert_eq!(tree.path_slot(second), Some(41));
        // A target that does not exist is neither written nor reported.
        let missing = EventTargetId::from_index(9);
        tree.set_path_slot(missing, 3);
        assert_eq!(tree.path_slot(missing), None);
    }

    #[test]
    fn a_target_that_was_never_registered_has_no_bounds_to_change_or_hit() {
        let mut tree = tree_of(&[None]);
        let missing = EventTargetId::from_index(7);

        assert!(!tree.update_bounds(missing, square(0.0, 0.0)));
        assert!(!tree.target_contains(missing, 0.0, 0.0));
    }

    #[test]
    fn empty_and_overlong_ranges_stay_within_the_tree() {
        let tree = tree_of(&[None, None, None]);
        let in_range = |start: usize, end: usize| {
            tree.hit_test_range(start..end, 0.0, 0.0)
                .map(EventTargetId::index)
                .collect::<Vec<_>>()
        };

        assert_eq!(in_range(1, 100), [2, 1]);
        assert_eq!(in_range(2, 2), [0usize; 0]);
        assert_eq!(in_range(50, 100), [0usize; 0]);
        #[allow(clippy::reversed_empty_ranges)]
        let reversed = in_range(2, 1);
        assert_eq!(reversed, [0usize; 0]);
        assert_eq!(hits(&EventTree::new(), 0.0, 0.0), [0usize; 0]);
    }

    #[test]
    fn a_query_finds_what_testing_every_target_finds() {
        // Enough targets to cross several vector widths and growth steps, some without bounds.
        let mut state = 0x9E37_79B9_u32;
        let mut random = |limit: u32| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            (state % limit) as f32
        };
        let bounds: Vec<Option<Bounds>> = (0..137)
            .map(|index| (index % 11 != 5).then(|| Bounds::new(random(80), random(80), random(30), random(30))))
            .collect();
        let tree = tree_of(&bounds);

        for round in 0..400 {
            let (x, y) = (random(120) - 5.0, random(120) - 5.0);
            let start = round % bounds.len();
            let end = (start + round % 23).min(bounds.len());
            let expected: Vec<usize> = (start..end)
                .rev()
                .filter(|&index| bounds[index].is_none_or(|bounds| bounds.is_inside(x, y)))
                .collect();
            let found: Vec<usize> = tree
                .hit_test_range(start..end, x, y)
                .map(EventTargetId::index)
                .collect();
            assert_eq!(found, expected, "({x}, {y}) in {start}..{end}");
        }
    }
}
