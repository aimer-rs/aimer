//! A bounded collection that gives up the value that has gone longest without use.

use std::alloc::{Allocator, Global};
use std::fmt;

use super::{ListIter, NodeId, SentinelList};

/// At most `capacity` values, kept in the order of their last use. Using, adding and evicting one
/// takes constant time, and once full it allocates nothing more.
///
/// A value is *used* when it is pushed, read with [`get`](Self::get) or [`get_mut`](Self::get_mut),
/// or [`touch`](Self::touch)ed. [`peek`](Self::peek) and iteration are not uses.
///
/// To find values by a key, keep a [`HashMap`](crate::HashMap) from the key to the [`NodeId`], and
/// keep the key beside the value, so that what is evicted can be taken out of the map.
///
/// ```
/// use aimer_alloc::LruVec;
///
/// let mut recent = LruVec::new(2);
/// let (first, _) = recent.push("a");
/// recent.push("b");
/// recent.touch(first);
/// let (_, evicted) = recent.push("c");
/// assert_eq!(evicted, Some("b"));
/// ```
pub struct LruVec<T, A: Allocator = Global> {
    /// The most recently used value is the front one.
    list: SentinelList<T, A>,
    capacity: usize,
}

impl<T> LruVec<T> {
    /// An empty one that holds at most `capacity` values. A capacity of 0 is raised to 1, so that a
    /// value pushed is always held.
    #[inline]
    pub fn new(capacity: usize) -> Self {
        Self::new_in(capacity, Global)
    }
}

impl<T, A: Allocator> LruVec<T, A> {
    /// As [`new`](LruVec::new), with memory from `allocator`.
    #[inline]
    pub fn new_in(capacity: usize, allocator: A) -> Self {
        Self {
            list: SentinelList::new_in(allocator),
            capacity: capacity.max(1),
        }
    }

    /// How many values there are.
    #[inline]
    pub fn len(&self) -> usize {
        self.list.len()
    }

    /// Whether there is no value.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    /// The most values it holds.
    #[inline]
    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// Adds `value` as the most recently used, and gives back its id and, if it was full, the value
    /// evicted to make room.
    pub fn push(&mut self, value: T) -> (NodeId, Option<T>) {
        let evicted = if self.list.len() >= self.capacity {
            self.list.pop_back()
        } else {
            None
        };
        (self.list.push_front(value), evicted)
    }

    /// The value of `id`, which becomes the most recently used.
    #[inline]
    pub fn get(&mut self, id: NodeId) -> Option<&T> {
        self.list.move_to_front(id);
        self.list.get(id)
    }

    /// As [`get`](Self::get), mutably.
    #[inline]
    pub fn get_mut(&mut self, id: NodeId) -> Option<&mut T> {
        self.list.move_to_front(id);
        self.list.get_mut(id)
    }

    /// The value of `id`, without using it.
    #[inline]
    pub fn peek(&self, id: NodeId) -> Option<&T> {
        self.list.get(id)
    }

    /// Makes the value of `id` the most recently used; whether it is still held.
    #[inline]
    pub fn touch(&mut self, id: NodeId) -> bool {
        self.list.move_to_front(id)
    }

    /// Takes the value of `id` out.
    #[inline]
    pub fn remove(&mut self, id: NodeId) -> Option<T> {
        self.list.remove(id)
    }

    /// The id of the value that would be evicted next.
    #[inline]
    pub fn lru_id(&self) -> Option<NodeId> {
        self.list.back_id()
    }

    /// The value that would be evicted next.
    #[inline]
    pub fn peek_lru(&self) -> Option<&T> {
        self.list.back()
    }

    /// Takes the least recently used value.
    #[inline]
    pub fn pop_lru(&mut self) -> Option<T> {
        self.list.pop_back()
    }

    /// Changes the most it holds, giving what no longer fits to `evicted`, least recently used
    /// first. A capacity of 0 is raised to 1.
    pub fn set_capacity(&mut self, capacity: usize, mut evicted: impl FnMut(T)) {
        self.capacity = capacity.max(1);
        while self.list.len() > self.capacity {
            if let Some(value) = self.list.pop_back() {
                evicted(value);
            }
        }
    }

    /// Drops every value and keeps the memory.
    #[inline]
    pub fn clear(&mut self) {
        self.list.clear();
    }

    /// The values, the most recently used first.
    #[inline]
    pub fn iter(&self) -> ListIter<'_, T, A> {
        self.list.iter()
    }
}

impl<T: Clone, A: Allocator + Clone> Clone for LruVec<T, A> {
    /// The copy answers to the same ids.
    fn clone(&self) -> Self {
        Self {
            list: self.list.clone(),
            capacity: self.capacity,
        }
    }
}

impl<T: fmt::Debug, A: Allocator> fmt::Debug for LruVec<T, A> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_list().entries(self.iter()).finish()
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use super::*;
    use crate::collections::test_support::{Counted, steps};
    use crate::{Tracked, memory_tag, usage};

    fn newest_first(lru: &LruVec<u32>) -> Vec<u32> {
        lru.iter().copied().collect()
    }

    #[test]
    fn a_full_one_gives_back_the_least_recently_used() {
        let mut lru = LruVec::new(2);
        let (a, evicted) = lru.push(1);
        assert_eq!(evicted, None);
        let (b, _) = lru.push(2);
        assert_eq!(lru.get(a), Some(&1));
        let (c, evicted) = lru.push(3);
        assert_eq!(evicted, Some(2));
        assert_eq!(
            (lru.peek(b), lru.peek(a), lru.peek(c), lru.len()),
            (None, Some(&1), Some(&3), 2)
        );
        assert_eq!(newest_first(&lru), [3, 1]);
    }

    #[test]
    fn peeking_does_not_count_as_use_and_touching_does() {
        let mut lru = LruVec::new(3);
        let (a, _) = lru.push(1);
        lru.push(2);
        lru.push(3);
        lru.peek(a);
        assert_eq!(lru.peek_lru(), Some(&1));
        assert!(lru.touch(a));
        assert_eq!(
            (lru.peek_lru(), lru.lru_id().and_then(|id| lru.peek(id))),
            (Some(&2), Some(&2))
        );
        if let Some(value) = lru.get_mut(a) {
            *value = 10;
        }
        assert_eq!(newest_first(&lru), [10, 3, 2]);
        assert_eq!(
            (lru.pop_lru(), lru.remove(a), lru.touch(a), lru.len()),
            (Some(2), Some(10), false, 1)
        );
    }

    #[test]
    fn a_capacity_of_nothing_is_raised_to_one() {
        let mut lru = LruVec::new(0);
        assert_eq!(lru.capacity(), 1);
        lru.push(1);
        assert_eq!(lru.push(2).1, Some(1));
    }

    #[test]
    fn shrinking_the_capacity_evicts_the_oldest_in_order() {
        let mut lru = LruVec::new(4);
        for value in 1..=4 {
            lru.push(value);
        }
        let mut evicted = Vec::new();
        lru.set_capacity(2, |value| evicted.push(value));
        assert_eq!(
            (evicted, newest_first(&lru), lru.capacity()),
            (vec![1, 2], vec![4, 3], 2)
        );
    }

    #[test]
    fn a_stream_of_values_reuses_its_slots_and_allocates_no_more() {
        memory_tag! { Mine = "lru"; }
        let drops = Rc::new(Cell::new(0));
        let mut lru: LruVec<Counted, Tracked<Mine>> = LruVec::new_in(8, Tracked::new());
        for value in 0..16 {
            lru.push(Counted::new(value, &drops));
        }
        let settled = usage::<Mine>();
        let count = steps(4_000) as u32;
        for value in 0..count {
            lru.push(Counted::new(value, &drops));
        }
        assert_eq!(usage::<Mine>(), settled);
        assert_eq!(drops.get(), 8 + count as usize);
        lru.clear();
        assert_eq!((drops.get(), lru.len(), lru.is_empty()), (16 + count as usize, 0, true));
    }
}
