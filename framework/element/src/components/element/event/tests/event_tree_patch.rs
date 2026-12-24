//! Patching the event tree after a subtree was replaced by one of the same shape.
//!
//! A replacement keeps the identity of every element of the subtree, and the event tree stores
//! identities, so what it holds stays true as long as the new subtree registers the same
//! targets, in the same places. Whenever it does not, the tree is built again. Either way it
//! must be what a build from scratch would have made.

use std::cell::UnsafeCell;

use super::*;

/// What a build from scratch registers, in a form that can be compared.
fn signature(dispatcher: &EventDispatcher) -> Vec<(ElementId, Option<usize>, std::ops::Range<usize>, Vec<usize>)> {
    let tree = &dispatcher.event_tree;
    (0..tree.elements().len())
        .map(|index| {
            let target = tree
                .get(EventTargetId::from_index(index))
                .expect("an index below the length is a registered target");
            (
                target.element_id(),
                target.parent().map(|parent| parent.index()),
                target.subtree_range(EventTargetId::from_index(index)),
                target.children().iter().map(|child| child.index()).collect(),
            )
        })
        .collect()
}

fn fresh_signature(root: &dyn Element) -> Vec<(ElementId, Option<usize>, std::ops::Range<usize>, Vec<usize>)> {
    let mut fresh = EventDispatcher::new();
    synchronize_both(&mut fresh, root);
    signature(&fresh)
}

fn synchronize_both(dispatcher: &mut EventDispatcher, root: &dyn Element) {
    begin_event_frame();
    root.set_subtree_generation(element_tree_generation());
    dispatcher.synchronize_paths(root);
}

/// An element that registers on the event tree, or does not, as `role` says.
struct Node {
    role: EventTreeRole,
    children: Vec<AnyElement>,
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
        "PatchNode"
    }
}

impl EventElement for Node {
    fn event_tree_role(&self) -> EventTreeRole {
        self.role
    }
}

impl LayoutElement for Node {}
impl Drawable for Node {
    fn update(&self, _ctx: &BuildContext) {}
}
impl Rebuildable for Node {}

fn node(role: EventTreeRole, children: Vec<AnyElement>) -> AnyElement {
    Node { role, children }.boxed()
}

/// A single-child element that does not register, whose child is swapped through its handle.
#[derive(Clone)]
struct Handle(Rc<UnsafeCell<AnyElement>>);

impl Handle {
    fn replace(&self, new: AnyElement) -> AnyElement {
        // SAFETY: single-threaded, and no borrow of the child is held across the call.
        let child = unsafe { &mut *self.0.get() };
        reconcile_generated_tree(child.as_ref(), new.as_ref());
        std::mem::replace(child, new)
    }
}

struct Slot(Rc<UnsafeCell<AnyElement>>);

impl VisitorElement for Slot {
    fn visit_children<'a>(&'a self, visitor: &mut dyn FnMut(&'a dyn Element)) {
        // SAFETY: see `Handle::replace`; the borrow ends with the visit.
        visitor(unsafe { &*self.0.get() }.as_ref());
    }
}

impl Element for Slot {
    fn name(&self) -> &'static str {
        "PatchSlot"
    }
}

impl EventElement for Slot {}
impl LayoutElement for Slot {}
impl Drawable for Slot {
    fn update(&self, _ctx: &BuildContext) {}
}
impl Rebuildable for Slot {}

fn slot(child: AnyElement) -> (AnyElement, Handle) {
    let child = Rc::new(UnsafeCell::new(child));
    (Slot(child.clone()).boxed(), Handle(child))
}

const TARGET: EventTreeRole = EventTreeRole::IndexedTarget;
const PLAIN: EventTreeRole = EventTreeRole::Transparent;

/// root(target) -> [ row(target) -> [ slot -> content(target) -> [ leaf(target) ] ], other(target) ]
fn tree() -> (AnyElement, Handle) {
    let (slot, handle) = slot(node(TARGET, vec![node(TARGET, Vec::new())]));
    let row = node(TARGET, vec![slot]);
    let other = node(TARGET, Vec::new());
    (node(TARGET, vec![row, other]), handle)
}

#[test]
fn a_replacement_that_registers_the_same_targets_leaves_the_event_tree_as_it_is() {
    let (root, handle) = tree();
    let mut dispatcher = EventDispatcher::new();
    synchronize_both(&mut dispatcher, root.as_ref());
    assert_eq!(dispatcher.event_tree_work(), (1, 0));

    let _old = handle.replace(node(TARGET, vec![node(TARGET, Vec::new())]));
    synchronize_both(&mut dispatcher, root.as_ref());

    assert_eq!(dispatcher.path_index_work(), (1, 1), "the path index was patched");
    assert_eq!(
        dispatcher.event_tree_work(),
        (1, 1),
        "the event tree was patched too, not built again"
    );
    assert_eq!(signature(&dispatcher), fresh_signature(root.as_ref()));
}

#[test]
fn a_replacement_that_registers_other_targets_builds_the_event_tree_again() {
    let (root, handle) = tree();
    let mut dispatcher = EventDispatcher::new();
    synchronize_both(&mut dispatcher, root.as_ref());

    // Same shape, but the new content no longer registers.
    let _old = handle.replace(node(PLAIN, vec![node(TARGET, Vec::new())]));
    synchronize_both(&mut dispatcher, root.as_ref());

    assert_eq!(
        dispatcher.event_tree_work(),
        (2, 0),
        "the targets changed, so it was built again"
    );
    assert_eq!(signature(&dispatcher), fresh_signature(root.as_ref()));
}

#[test]
fn a_replacement_whose_leaf_stops_registering_builds_the_event_tree_again() {
    let (root, handle) = tree();
    let mut dispatcher = EventDispatcher::new();
    synchronize_both(&mut dispatcher, root.as_ref());

    let _old = handle.replace(node(TARGET, vec![node(PLAIN, Vec::new())]));
    synchronize_both(&mut dispatcher, root.as_ref());

    assert_eq!(dispatcher.event_tree_work(), (2, 0));
    assert_eq!(signature(&dispatcher), fresh_signature(root.as_ref()));
}

#[test]
fn several_replacements_in_a_row_each_leave_a_tree_equal_to_a_fresh_one() {
    let (root, handle) = tree();
    let mut dispatcher = EventDispatcher::new();
    synchronize_both(&mut dispatcher, root.as_ref());
    for round in 0..4 {
        let _old = handle.replace(node(TARGET, vec![node(TARGET, Vec::new())]));
        synchronize_both(&mut dispatcher, root.as_ref());
        assert_eq!(signature(&dispatcher), fresh_signature(root.as_ref()), "round {round}");
    }
    assert_eq!(dispatcher.event_tree_work(), (1, 4));
}
