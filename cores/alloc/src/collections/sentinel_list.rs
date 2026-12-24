//! A doubly linked list whose nodes are in one buffer and linked by number.
//!
//! The list is a ring that goes through a *sentinel node*, which holds no value: what follows the
//! sentinel is the front and what precedes it is the back. A node therefore always has two
//! neighbours, and linking and unlinking one has no case for the ends.

use std::alloc::{Allocator, Global};
use std::fmt;

use crate::{SlotKey, SlotMap};

/// The slot of the sentinel, which is the first one ever filled and is never freed.
const SENTINEL: u32 = 0;

/// The name of a node of a [`SentinelList`]. It goes stale when the node is removed.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct NodeId(SlotKey);

#[derive(Clone)]
struct SentinelNode<T> {
    prev: u32,
    next: u32,
    /// `None` for the sentinel only.
    value: Option<T>,
}

/// A list that adds, removes and moves a node anywhere in it in constant time, with no allocation
/// for each node and no pointers.
///
/// ```
/// use aimer_alloc::SentinelList;
///
/// let mut layers = SentinelList::new();
/// let back = layers.push_back("background");
/// layers.push_back("text");
/// layers.move_to_back(back);
/// assert!(layers.iter().eq(["text", "background"].iter()));
/// ```
pub struct SentinelList<T, A: Allocator = Global> {
    nodes: SlotMap<SentinelNode<T>, A>,
}

impl<T> SentinelList<T> {
    /// An empty list. Nothing is allocated until a value is pushed.
    #[inline]
    pub const fn new() -> Self {
        Self::new_in(Global)
    }
}

impl<T, A: Allocator> SentinelList<T, A> {
    /// An empty list whose memory will come from `allocator`.
    #[inline]
    pub const fn new_in(allocator: A) -> Self {
        Self {
            nodes: SlotMap::new_in(allocator),
        }
    }

    /// How many values there are.
    #[inline]
    pub fn len(&self) -> usize {
        // The sentinel is not a value, and there is none before the first push.
        self.nodes.len().saturating_sub(1)
    }

    /// Whether there is no value.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Adds `value` before the front.
    pub fn push_front(&mut self, value: T) -> NodeId {
        let key = self.new_node(value);
        self.link_after(key.index(), SENTINEL);
        NodeId(key)
    }

    /// Adds `value` after the back.
    pub fn push_back(&mut self, value: T) -> NodeId {
        let key = self.new_node(value);
        let back = self.nodes.full(SENTINEL).prev;
        self.link_after(key.index(), back);
        NodeId(key)
    }

    /// Takes the front value.
    pub fn pop_front(&mut self) -> Option<T> {
        let id = self.front_id()?;
        self.remove(id)
    }

    /// Takes the back value.
    pub fn pop_back(&mut self) -> Option<T> {
        let id = self.back_id()?;
        self.remove(id)
    }

    /// The front node.
    #[inline]
    pub fn front_id(&self) -> Option<NodeId> {
        if self.is_empty() {
            return None;
        }
        Some(NodeId(self.nodes.key_at(self.nodes.full(SENTINEL).next)))
    }

    /// The back node.
    #[inline]
    pub fn back_id(&self) -> Option<NodeId> {
        if self.is_empty() {
            return None;
        }
        Some(NodeId(self.nodes.key_at(self.nodes.full(SENTINEL).prev)))
    }

    /// The front value.
    #[inline]
    pub fn front(&self) -> Option<&T> {
        self.get(self.front_id()?)
    }

    /// The back value.
    #[inline]
    pub fn back(&self) -> Option<&T> {
        self.get(self.back_id()?)
    }

    /// The node after `id`, towards the back.
    pub fn next_id(&self, id: NodeId) -> Option<NodeId> {
        let next = self.nodes.get(id.0)?.next;
        (next != SENTINEL).then(|| NodeId(self.nodes.key_at(next)))
    }

    /// The node before `id`, towards the front.
    pub fn prev_id(&self, id: NodeId) -> Option<NodeId> {
        let prev = self.nodes.get(id.0)?.prev;
        (prev != SENTINEL).then(|| NodeId(self.nodes.key_at(prev)))
    }

    /// The value of `id`.
    #[inline]
    pub fn get(&self, id: NodeId) -> Option<&T> {
        // No id is ever made of the sentinel, so a node that is found has a value.
        self.nodes.get(id.0)?.value.as_ref()
    }

    /// The value of `id`, mutably.
    #[inline]
    pub fn get_mut(&mut self, id: NodeId) -> Option<&mut T> {
        self.nodes.get_mut(id.0)?.value.as_mut()
    }

    /// Whether `id` is of a node in the list.
    #[inline]
    pub fn contains(&self, id: NodeId) -> bool {
        self.nodes.contains_key(id.0)
    }

    /// Takes the node of `id` out.
    pub fn remove(&mut self, id: NodeId) -> Option<T> {
        if !self.contains(id) {
            return None;
        }
        self.unlink(id.0.index());
        self.nodes.remove(id.0)?.value
    }

    /// Makes the node of `id` the front one; whether it is in the list.
    #[inline]
    pub fn move_to_front(&mut self, id: NodeId) -> bool {
        if !self.contains(id) {
            return false;
        }
        let index = id.0.index();
        if self.nodes.full(SENTINEL).next != index {
            self.unlink(index);
            self.link_after(index, SENTINEL);
        }
        true
    }

    /// Makes the node of `id` the back one; whether it is in the list.
    pub fn move_to_back(&mut self, id: NodeId) -> bool {
        if !self.contains(id) {
            return false;
        }
        let index = id.0.index();
        if self.nodes.full(SENTINEL).prev != index {
            self.unlink(index);
            let back = self.nodes.full(SENTINEL).prev;
            self.link_after(index, back);
        }
        true
    }

    /// Drops every value and keeps the memory. Every id made before goes stale.
    pub fn clear(&mut self) {
        while self.pop_back().is_some() {}
    }

    /// The values from the front to the back.
    #[inline]
    pub fn iter(&self) -> ListIter<'_, T, A> {
        let (front, back) = if self.is_empty() {
            (SENTINEL, SENTINEL)
        } else {
            let sentinel = self.nodes.full(SENTINEL);
            (sentinel.next, sentinel.prev)
        };
        ListIter {
            list: self,
            front,
            back,
            left: self.len(),
        }
    }

    /// A node of `value` that is not linked yet.
    fn new_node(&mut self, value: T) -> SlotKey {
        if self.nodes.is_empty() {
            self.nodes.insert(SentinelNode {
                prev: SENTINEL,
                next: SENTINEL,
                value: None,
            });
        }
        self.nodes.insert(SentinelNode {
            prev: SENTINEL,
            next: SENTINEL,
            value: Some(value),
        })
    }

    #[inline]
    fn link_after(&mut self, index: u32, after: u32) {
        let next = self.nodes.full(after).next;
        let node = self.nodes.full_mut(index);
        node.prev = after;
        node.next = next;
        self.nodes.full_mut(after).next = index;
        self.nodes.full_mut(next).prev = index;
    }

    #[inline]
    fn unlink(&mut self, index: u32) {
        let node = self.nodes.full(index);
        let (prev, next) = (node.prev, node.next);
        self.nodes.full_mut(prev).next = next;
        self.nodes.full_mut(next).prev = prev;
    }
}

/// The values of a [`SentinelList`], from the front to the back.
pub struct ListIter<'a, T, A: Allocator = Global> {
    list: &'a SentinelList<T, A>,
    front: u32,
    back: u32,
    left: usize,
}

impl<'a, T, A: Allocator> Iterator for ListIter<'a, T, A> {
    type Item = &'a T;

    #[inline]
    fn next(&mut self) -> Option<&'a T> {
        if self.left == 0 {
            return None;
        }
        self.left -= 1;
        let node = self.list.nodes.full(self.front);
        self.front = node.next;
        node.value.as_ref()
    }

    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.left, Some(self.left))
    }
}

impl<'a, T, A: Allocator> DoubleEndedIterator for ListIter<'a, T, A> {
    #[inline]
    fn next_back(&mut self) -> Option<&'a T> {
        if self.left == 0 {
            return None;
        }
        self.left -= 1;
        let node = self.list.nodes.full(self.back);
        self.back = node.prev;
        node.value.as_ref()
    }
}

impl<T, A: Allocator> ExactSizeIterator for ListIter<'_, T, A> {}

impl<T, A: Allocator + Default> Default for SentinelList<T, A> {
    fn default() -> Self {
        Self::new_in(A::default())
    }
}

impl<T: Clone, A: Allocator + Clone> Clone for SentinelList<T, A> {
    /// The copy answers to the same ids.
    fn clone(&self) -> Self {
        Self {
            nodes: self.nodes.clone(),
        }
    }
}

impl<T: fmt::Debug, A: Allocator> fmt::Debug for SentinelList<T, A> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_list().entries(self.iter()).finish()
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use super::*;
    use crate::collections::test_support::{Rng, steps};
    use crate::{Tracked, memory_tag, usage};

    fn order(list: &SentinelList<u32>) -> Vec<u32> {
        let forward: Vec<u32> = list.iter().copied().collect();
        let mut backward: Vec<u32> = list.iter().rev().copied().collect();
        backward.reverse();
        assert_eq!(forward, backward, "the two directions of the links disagree");
        forward
    }

    #[test]
    fn an_empty_list_has_no_ends_and_allocates_nothing() {
        memory_tag! { Mine = "list empty"; }
        let mut list: SentinelList<u8, Tracked<Mine>> = SentinelList::new_in(Tracked::new());
        assert_eq!(
            (list.len(), list.front(), list.back(), list.front_id()),
            (0, None, None, None)
        );
        assert_eq!(
            (list.pop_front(), list.pop_back(), list.iter().next()),
            (None, None, None)
        );
        list.clear();
        assert_eq!(usage::<Mine>().blocks, 0);
    }

    #[test]
    fn it_grows_from_both_ends_and_moves_nodes() {
        let mut list = SentinelList::new();
        let two = list.push_back(2);
        let one = list.push_front(1);
        let three = list.push_back(3);
        assert_eq!(order(&list), [1, 2, 3]);
        assert_eq!((list.front_id(), list.back_id()), (Some(one), Some(three)));
        assert_eq!(
            (list.next_id(one), list.prev_id(one), list.next_id(three)),
            (Some(two), None, None)
        );
        assert!(list.move_to_front(three));
        assert_eq!(order(&list), [3, 1, 2]);
        assert!(list.move_to_back(three));
        assert!(list.move_to_front(one), "the front one stays");
        assert_eq!(order(&list), [1, 2, 3]);
        assert_eq!(list.remove(two), Some(2));
        assert_eq!(order(&list), [1, 3]);
    }

    #[test]
    fn a_removed_id_is_stale_even_after_its_slot_is_reused() {
        let mut list = SentinelList::new();
        let old = list.push_back(1);
        list.remove(old);
        let new = list.push_back(2);
        assert_eq!(
            (list.remove(old), list.move_to_front(old), list.get(old)),
            (None, false, None)
        );
        assert_eq!(
            (list.next_id(old), list.contains(old), list.get(new)),
            (None, false, Some(&2))
        );
        list.clear();
        list.push_back(3);
        assert_eq!(list.get(new), None);
    }

    #[test]
    fn it_behaves_like_a_deque_under_random_operations() {
        let mut rng = Rng::new(7);
        let mut list = SentinelList::new();
        let mut model: VecDeque<(NodeId, u32)> = VecDeque::new();
        for step in 0..steps(8_000) as u32 {
            let pick = |rng: &mut Rng, len: usize| rng.below(len as u64) as usize;
            match rng.below(7) {
                0 => model.push_front((list.push_front(step), step)),
                1 => model.push_back((list.push_back(step), step)),
                2 => assert_eq!(list.pop_front(), model.pop_front().map(|(_, value)| value)),
                3 => assert_eq!(list.pop_back(), model.pop_back().map(|(_, value)| value)),
                4 if !model.is_empty() => {
                    let (id, value) = model.remove(pick(&mut rng, model.len())).expect("in range");
                    assert_eq!(list.remove(id), Some(value));
                }
                5 if !model.is_empty() => {
                    let entry = model.remove(pick(&mut rng, model.len())).expect("in range");
                    assert!(list.move_to_front(entry.0));
                    model.push_front(entry);
                }
                6 if !model.is_empty() => {
                    let (id, value) = model[pick(&mut rng, model.len())];
                    *list.get_mut(id).expect("a live id") = value + 1;
                    model
                        .iter_mut()
                        .filter(|entry| entry.0 == id)
                        .for_each(|entry| entry.1 = value + 1);
                }
                _ => {}
            }
            assert_eq!(list.len(), model.len());
        }
        assert_eq!(order(&list), model.iter().map(|entry| entry.1).collect::<Vec<_>>());
    }
}
