//! Moving the render node of a child that only changed place.
//!
//! A parent that places its children itself (a text field and what is embedded in its text) can log
//! itself with [`notify_subtree_changed_in_place`] when they move, and the synchronization then walks
//! down to it and collects everything below it. When nothing but the place of a child changed, that
//! finds one new rectangle per child, which the parent knew already. [`move_v2_render_node`] writes it
//! to the tree during the walk, and leaves a note here for the synchronization, which compares later
//! changes with what it last knew.
//!
//! [`notify_subtree_changed_in_place`]: super::notify_subtree_changed_in_place

use std::cell::RefCell;

use aimer_cupid::draw_cmd::Rect;

use super::{ElementId, current_v2_render_context};

thread_local! {
    static MOVED: RefCell<Vec<ElementId>> = const { RefCell::new(Vec::new()) };
}

/// The bounds of a render node in its parent and its clip, as the parent of the element states them.
pub type NodePlace = (Rect, Option<Rect>);

/// Moves the render node of `element` from one place to another, during the walk of the tree.
///
/// Returns `false`, having done nothing, unless the node is exactly at `from`: outside a walk, for an
/// element without a node, and wherever the tree holds something the parent did not account for (it
/// was never synchronized, or its parent paints outside its box, which shifts its children). The
/// caller then has the synchronization place the child.
///
/// The size of the node must be that of `from`: a child of another size is laid out differently, and
/// what is below it moves too.
#[doc(hidden)]
pub fn move_v2_render_node(element: ElementId, from: NodePlace, to: NodePlace) -> bool {
    debug_assert!(
        from.0.width == to.0.width && from.0.height == to.0.height,
        "only the place of a node may change"
    );
    let Some(context) = current_v2_render_context() else {
        return false;
    };
    let Some(node) = context.node_for_element(element) else {
        return false;
    };
    let is_there = context
        .tree
        .node_state(node)
        .is_ok_and(|state| state.bounds == from.0 && state.clip == from.1 && state.clip_radius == [0.0; 4]);
    if !is_there || context.tree.set_geometry(node, to.0, to.1).is_err() {
        return false;
    }
    MOVED.with(|moved| moved.borrow_mut().push(element));
    true
}

/// Takes the elements whose nodes [`move_v2_render_node`] moved since the last call.
///
/// The frame loop calls this after each walk, before it synchronizes again.
#[doc(hidden)]
pub fn take_moved_render_nodes() -> Vec<ElementId> {
    MOVED.with(|moved| std::mem::take(&mut *moved.borrow_mut()))
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use aimer_cupid::draw_cmd::RenderTree;

    use super::*;
    use crate::{ElementNodeMap, with_v2_render_tree_context};

    fn at(x: f32) -> NodePlace {
        (Rect::new(x, 0.0, 10.0, 10.0), Some(Rect::new(-x, 0.0, 50.0, 50.0)))
    }

    /// Runs `moves` in a walk over a tree with one element, which is at `at(0.0)`, and returns what it
    /// answered and where the node is afterwards.
    fn walk(moves: impl FnOnce(ElementId) -> bool) -> (bool, NodePlace) {
        let tree = RenderTree::new();
        let node = tree.add_root(at(0.0).0).expect("valid bounds");
        tree.set_clip(node, at(0.0).1).expect("a valid clip");
        let element = ElementId::next();
        let nodes: ElementNodeMap = [(element, node)].into_iter().collect();
        let moved = with_v2_render_tree_context(tree.clone(), Rc::new(nodes), None, || moves(element));
        let state = tree.node_state(node).expect("the node exists");
        (moved, (state.bounds, state.clip))
    }

    #[test]
    fn a_node_that_is_where_it_was_said_to_be_is_moved_and_noted() {
        let mut element = None;
        let moved = walk(|id| {
            element = Some(id);
            move_v2_render_node(id, at(0.0), at(5.5))
        });
        assert_eq!(moved, (true, at(5.5)));
        assert_eq!(take_moved_render_nodes(), element.into_iter().collect::<Vec<_>>());
        assert_eq!(take_moved_render_nodes(), Vec::new(), "noted once");
    }

    #[test]
    fn a_node_that_is_elsewhere_is_left_to_the_synchronization() {
        assert_eq!(walk(|id| move_v2_render_node(id, at(1.0), at(5.5))), (false, at(0.0)));
        let without_clip = (at(0.0).0, None);
        assert_eq!(
            walk(|id| move_v2_render_node(id, without_clip, at(5.5))),
            (false, at(0.0))
        );
        assert_eq!(take_moved_render_nodes(), Vec::new());
    }

    #[test]
    fn a_place_the_tree_refuses_is_left_to_the_synchronization() {
        assert_eq!(
            walk(|id| move_v2_render_node(id, at(0.0), at(f32::NAN))),
            (false, at(0.0))
        );
        assert_eq!(take_moved_render_nodes(), Vec::new());
    }

    #[test]
    fn nothing_is_moved_outside_a_walk_or_for_an_element_without_a_node() {
        assert!(!move_v2_render_node(ElementId::next(), at(0.0), at(5.5)));
        assert_eq!(
            walk(|_| move_v2_render_node(ElementId::next(), at(0.0), at(5.5))),
            (false, at(0.0))
        );
        assert_eq!(take_moved_render_nodes(), Vec::new());
    }
}
