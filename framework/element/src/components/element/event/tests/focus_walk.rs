//! When focus synchronization has to walk the tree for candidates again.
//!
//! The walk visits every element, and a frame in which a row under the pointer rebuilds opens its
//! gate even though the rebuild is a replacement of the same shape that hands the same focus
//! targets to the same places. Whatever the shortcut does, the candidates must be what a walk from
//! scratch finds, so every test compares against one.

use std::cell::UnsafeCell;

use super::*;

/// An element that may carry a focus node, and registers on the event tree.
struct Node {
    node: Option<FocusNode>,
    autofocus: bool,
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
        "FocusWalkNode"
    }
}

impl EventElement for Node {
    fn event_tree_role(&self) -> EventTreeRole {
        EventTreeRole::IndexedTarget
    }

    fn focus_node(&self) -> Option<&FocusNode> {
        self.node.as_ref()
    }

    fn autofocus(&self) -> bool {
        self.autofocus
    }
}

impl LayoutElement for Node {}
impl Drawable for Node {
    fn update(&self, _ctx: &BuildContext) {}
}
impl Rebuildable for Node {}

fn node(focus: Option<&FocusNode>, autofocus: bool, children: Vec<AnyElement>) -> AnyElement {
    Node {
        node: focus.cloned(),
        autofocus,
        children,
    }
    .boxed()
}

/// The shape every replacement has: one element, which may be focusable, over one plain leaf.
fn content(focus: Option<&FocusNode>, autofocus: bool) -> AnyElement {
    node(focus, autofocus, vec![node(None, false, Vec::new())])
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
        "FocusWalkSlot"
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

/// root -> [ row -> [ slot A -> content ], row -> [ slot B -> content ], other (focusable) ]
struct Fixture {
    root: AnyElement,
    first: Handle,
    second: Handle,
    other: FocusNode,
}

fn fixture(first: &FocusNode, second: &FocusNode) -> Fixture {
    let other = FocusNode::new();
    let (first_slot, first_handle) = slot(content(Some(first), false));
    let (second_slot, second_handle) = slot(content(Some(second), false));
    let root = node(
        None,
        false,
        vec![
            node(None, false, vec![first_slot]),
            node(None, false, vec![second_slot]),
            node(Some(&other), false, Vec::new()),
        ],
    );
    Fixture {
        root,
        first: first_handle,
        second: second_handle,
        other,
    }
}

fn synchronize(dispatcher: &mut EventDispatcher, root: &dyn Element) {
    begin_event_frame();
    root.set_subtree_generation(element_tree_generation());
    dispatcher.synchronize_paths(root);
    dispatcher.synchronize_focus(root);
}

/// The candidates of a walk from scratch, which is what any shortcut has to equal.
fn assert_matches_a_fresh_walk(dispatcher: &EventDispatcher, root: &dyn Element) {
    let mut fresh = EventDispatcher::new();
    synchronize(&mut fresh, root);
    let (kept, walked) = (&dispatcher.focus_candidates, &fresh.focus_candidates);
    assert_eq!(kept.len(), walked.len(), "candidate count");
    for (index, (kept, walked)) in kept.iter().zip(walked.iter()).enumerate() {
        assert!(
            kept.is_attached_to(walked.id, &walked.node),
            "candidate {index} is another attachment"
        );
        assert_eq!(kept.autofocus, walked.autofocus, "candidate {index} autofocus");
    }
}

#[test]
fn a_replacement_that_hands_over_the_same_focus_targets_does_not_walk_again() {
    let (first, second) = (FocusNode::new(), FocusNode::new());
    let tree = fixture(&first, &second);
    let mut dispatcher = EventDispatcher::new();
    synchronize(&mut dispatcher, tree.root.as_ref());
    assert_eq!(dispatcher.focus_walks(), 1);
    assert_eq!(dispatcher.focus_candidates.len(), 3);

    let _old = tree.first.replace(content(Some(&first), false));
    synchronize(&mut dispatcher, tree.root.as_ref());

    assert_eq!(dispatcher.path_index_work(), (1, 1), "the path index was patched");
    assert_eq!(dispatcher.focus_walks(), 1, "the candidates were kept");
    assert_matches_a_fresh_walk(&dispatcher, tree.root.as_ref());
}

#[test]
fn a_replacement_with_another_focus_node_walks_again() {
    let (first, second) = (FocusNode::new(), FocusNode::new());
    let tree = fixture(&first, &second);
    let mut dispatcher = EventDispatcher::new();
    synchronize(&mut dispatcher, tree.root.as_ref());

    let replacement = FocusNode::new();
    let _old = tree.first.replace(content(Some(&replacement), false));
    synchronize(&mut dispatcher, tree.root.as_ref());

    assert_eq!(dispatcher.path_index_work(), (1, 1));
    assert_eq!(dispatcher.focus_walks(), 2);
    assert_matches_a_fresh_walk(&dispatcher, tree.root.as_ref());
    assert!(
        dispatcher
            .focus_candidates
            .iter()
            .any(|candidate| candidate.node.ptr_eq(&replacement))
    );
}

#[test]
fn a_replacement_that_changes_autofocus_walks_again() {
    let (first, second) = (FocusNode::new(), FocusNode::new());
    let tree = fixture(&first, &second);
    let mut dispatcher = EventDispatcher::new();
    synchronize(&mut dispatcher, tree.root.as_ref());

    let _old = tree.first.replace(content(Some(&first), true));
    synchronize(&mut dispatcher, tree.root.as_ref());

    assert_eq!(dispatcher.focus_walks(), 2);
    assert_matches_a_fresh_walk(&dispatcher, tree.root.as_ref());
    assert!(dispatcher.focus_candidates.iter().any(|candidate| candidate.autofocus));
}

#[test]
fn a_replacement_that_stops_being_focusable_walks_again() {
    let (first, second) = (FocusNode::new(), FocusNode::new());
    let tree = fixture(&first, &second);
    let mut dispatcher = EventDispatcher::new();
    synchronize(&mut dispatcher, tree.root.as_ref());

    let _old = tree.first.replace(content(None, false));
    synchronize(&mut dispatcher, tree.root.as_ref());

    assert_eq!(dispatcher.focus_walks(), 2);
    assert_eq!(dispatcher.focus_candidates.len(), 2);
    assert_matches_a_fresh_walk(&dispatcher, tree.root.as_ref());
}

#[test]
fn a_replacement_that_becomes_focusable_walks_again() {
    let (first, second) = (FocusNode::new(), FocusNode::new());
    let tree = fixture(&first, &second);
    let mut dispatcher = EventDispatcher::new();
    let _old = tree.first.replace(content(None, false));
    synchronize(&mut dispatcher, tree.root.as_ref());
    assert_eq!(dispatcher.focus_candidates.len(), 2);

    let _old = tree.first.replace(content(Some(&first), false));
    synchronize(&mut dispatcher, tree.root.as_ref());

    assert_eq!(dispatcher.focus_walks(), 2);
    assert_eq!(dispatcher.focus_candidates.len(), 3);
    assert_matches_a_fresh_walk(&dispatcher, tree.root.as_ref());
}

#[test]
fn a_replacement_of_another_shape_walks_again() {
    let (first, second) = (FocusNode::new(), FocusNode::new());
    let tree = fixture(&first, &second);
    let mut dispatcher = EventDispatcher::new();
    synchronize(&mut dispatcher, tree.root.as_ref());

    let wider = node(
        Some(&first),
        false,
        vec![node(None, false, Vec::new()), node(None, false, Vec::new())],
    );
    let _old = tree.first.replace(wider);
    synchronize(&mut dispatcher, tree.root.as_ref());

    assert_eq!(dispatcher.path_index_work().0, 2, "the path index was built again");
    assert_eq!(dispatcher.focus_walks(), 2);
    assert_matches_a_fresh_walk(&dispatcher, tree.root.as_ref());
}

#[test]
fn a_focus_request_walks_again_even_when_nothing_was_replaced() {
    let (first, second) = (FocusNode::new(), FocusNode::new());
    let tree = fixture(&first, &second);
    let mut dispatcher = EventDispatcher::new();
    synchronize(&mut dispatcher, tree.root.as_ref());

    tree.other.request_focus();
    let _old = tree.first.replace(content(Some(&first), false));
    synchronize(&mut dispatcher, tree.root.as_ref());

    assert_eq!(dispatcher.focus_walks(), 2);
    assert!(tree.other.has_focus(), "the request was applied");
    assert_matches_a_fresh_walk(&dispatcher, tree.root.as_ref());
}

/// Two patches can land before focus is looked at again, and the second must not hide the first.
#[test]
fn a_change_in_an_earlier_patch_is_not_hidden_by_a_later_one() {
    let (first, second) = (FocusNode::new(), FocusNode::new());
    let tree = fixture(&first, &second);
    let mut dispatcher = EventDispatcher::new();
    synchronize(&mut dispatcher, tree.root.as_ref());

    let replacement = FocusNode::new();
    let _old = tree.first.replace(content(Some(&replacement), false));
    begin_event_frame();
    tree.root.set_subtree_generation(element_tree_generation());
    dispatcher.synchronize_paths(tree.root.as_ref());

    let _old = tree.second.replace(content(Some(&second), false));
    synchronize(&mut dispatcher, tree.root.as_ref());

    assert_eq!(dispatcher.path_index_work(), (1, 2), "both replacements were patches");
    assert_eq!(dispatcher.focus_walks(), 2);
    assert_matches_a_fresh_walk(&dispatcher, tree.root.as_ref());
    assert!(
        dispatcher
            .focus_candidates
            .iter()
            .any(|candidate| candidate.node.ptr_eq(&replacement))
    );
}

/// A frame that replaces nothing leaves the gate shut, as before.
#[test]
fn a_frame_without_change_does_not_walk() {
    let (first, second) = (FocusNode::new(), FocusNode::new());
    let tree = fixture(&first, &second);
    let mut dispatcher = EventDispatcher::new();
    synchronize(&mut dispatcher, tree.root.as_ref());
    synchronize(&mut dispatcher, tree.root.as_ref());

    assert_eq!(dispatcher.focus_walks(), 1);
}
