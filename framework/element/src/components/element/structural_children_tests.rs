//! What `VisitorElement::structural_children` visits when an element exposes one list of
//! children to events and another to painting.
//!
//! The contract: the union of the two views, each child once, the event view first in its
//! own order and then the painted children the event view did not have, in theirs.

use super::*;
use crate::components::visitor_element::VisitorElement;

struct Leaf;
impl VisitorElement for Leaf {}
impl Element for Leaf {
    fn name(&self) -> &'static str {
        "Leaf"
    }
}
impl Drawable for Leaf {
    fn update(&self, _ctx: &BuildContext) {}
}
impl EventElement for Leaf {}
impl LayoutElement for Leaf {}
impl Rebuildable for Leaf {}

/// An element that owns `pool` and shows `event` and `visual` as two views of it, by
/// index, so a child can appear in both, in either, or twice in one.
struct TwoViews {
    pool: Vec<AnyElement>,
    event: Vec<usize>,
    visual: Vec<usize>,
}

impl VisitorElement for TwoViews {
    fn visit_children<'a>(&'a self, visitor: &mut dyn FnMut(&'a dyn Element)) {
        for index in &self.visual {
            visitor(self.pool[*index].as_ref());
        }
    }

    fn event_children<'a>(&'a self, visitor: &mut dyn FnMut(&'a dyn Element)) {
        for index in &self.event {
            visitor(self.pool[*index].as_ref());
        }
    }
}
impl Element for TwoViews {
    fn name(&self) -> &'static str {
        "TwoViews"
    }
}
impl Drawable for TwoViews {
    fn update(&self, _ctx: &BuildContext) {}
}
impl EventElement for TwoViews {}
impl LayoutElement for TwoViews {}
impl Rebuildable for TwoViews {}

fn address(element: &dyn Element) -> usize {
    element as *const dyn Element as *const () as usize
}

/// The pool indices `structural_children` visits, in order.
fn visited(pool: usize, event: &[usize], visual: &[usize]) -> Vec<usize> {
    let element = TwoViews {
        pool: (0..pool).map(|_| Leaf.boxed()).collect(),
        event: event.to_vec(),
        visual: visual.to_vec(),
    };
    let mut seen = Vec::new();
    element.structural_children(&mut |child| seen.push(address(child)));
    seen.into_iter()
        .map(|found| {
            element
                .pool
                .iter()
                .position(|candidate| address(candidate.as_ref()) == found)
                .expect("a visited child is one of the pool")
        })
        .collect()
}

#[test]
fn identical_views_visit_each_child_once_in_order() {
    assert_eq!(visited(3, &[0, 1, 2], &[0, 1, 2]), [0, 1, 2]);
}

#[test]
fn no_children_visit_nothing() {
    assert_eq!(visited(0, &[], &[]), Vec::<usize>::new());
}

#[test]
fn painted_children_the_event_view_lacks_follow_it() {
    assert_eq!(visited(4, &[0, 1], &[0, 1, 2, 3]), [0, 1, 2, 3]);
    assert_eq!(visited(3, &[], &[2, 0, 1]), [2, 0, 1]);
}

#[test]
fn event_only_children_are_kept() {
    assert_eq!(visited(3, &[0, 1, 2], &[1]), [0, 1, 2]);
}

#[test]
fn views_in_another_order_give_the_event_order_then_what_is_new() {
    assert_eq!(visited(4, &[0, 1], &[1, 0, 3, 2]), [0, 1, 3, 2]);
}

#[test]
fn a_child_listed_twice_is_visited_once() {
    assert_eq!(visited(4, &[0, 1], &[2, 2, 3, 1, 3]), [0, 1, 2, 3]);
}

#[test]
fn long_lists_deduplicate_the_same_way() {
    // Past sixteen children the walk indexes what it has seen instead of scanning it.
    let event: Vec<usize> = (0..20).collect();
    let mut visual: Vec<usize> = (0..20).rev().collect();
    visual.extend([20, 20, 5, 21]);
    let expected: Vec<usize> = (0..22).collect();
    assert_eq!(visited(22, &event, &visual), expected);

    let wide_visual: Vec<usize> = (0..40).chain(0..40).collect();
    assert_eq!(visited(40, &[], &wide_visual), (0..40).collect::<Vec<_>>());
}
