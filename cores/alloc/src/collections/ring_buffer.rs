//! A queue of a fixed size that lets the oldest value go when a new one does not fit.

use std::alloc::{Allocator, Global};
use std::fmt;

use crate::Vector;

/// At most `capacity` values in the order they were added. Its buffer is allocated once.
///
/// ```
/// use aimer_alloc::RingBuffer;
///
/// let mut frame_times = RingBuffer::new(2);
/// frame_times.push_back(16);
/// frame_times.push_back(17);
/// assert_eq!(frame_times.push_back(18), Some(16));
/// ```
pub struct RingBuffer<T, A: Allocator = Global> {
    /// As many as the capacity. The `len` slots from `head` on, going round, are the full ones.
    slots: Vector<Option<T>, A>,
    head: usize,
    len: usize,
}

impl<T> RingBuffer<T> {
    /// An empty one that holds at most `capacity` values.
    #[inline]
    pub fn new(capacity: usize) -> Self {
        Self::new_in(capacity, Global)
    }
}

impl<T, A: Allocator> RingBuffer<T, A> {
    /// As [`new`](RingBuffer::new), with memory from `allocator`.
    pub fn new_in(capacity: usize, allocator: A) -> Self {
        let mut slots = Vector::with_capacity_in(capacity, allocator);
        for _ in 0..capacity {
            slots.push(None);
        }
        Self { slots, head: 0, len: 0 }
    }

    /// How many values there are.
    #[inline]
    pub fn len(&self) -> usize {
        self.len
    }

    /// Whether there is no value.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The most values it holds.
    #[inline]
    pub fn capacity(&self) -> usize {
        self.slots.len()
    }

    /// Whether adding a value would let one go.
    #[inline]
    pub fn is_full(&self) -> bool {
        self.len == self.slots.len()
    }

    /// The slot that is `offset` slots into the buffer, which is less than twice its length.
    #[inline]
    fn wrap(&self, offset: usize) -> usize {
        if offset >= self.slots.len() {
            offset - self.slots.len()
        } else {
            offset
        }
    }

    /// Adds `value` at the back. If it was full the front value is given back; if it holds no value
    /// at all, `value` is.
    #[inline]
    pub fn push_back(&mut self, value: T) -> Option<T> {
        if self.slots.is_empty() {
            return Some(value);
        }
        if self.len == self.slots.len() {
            let head = self.head;
            let oldest = self.slots[head].replace(value);
            self.head = self.wrap(head + 1);
            return oldest;
        }
        let back = self.wrap(self.head + self.len);
        self.slots[back] = Some(value);
        self.len += 1;
        None
    }

    /// Takes the oldest value.
    #[inline]
    pub fn pop_front(&mut self) -> Option<T> {
        if self.len == 0 {
            return None;
        }
        let head = self.head;
        self.head = self.wrap(head + 1);
        self.len -= 1;
        self.slots[head].take()
    }

    /// Takes the newest value.
    #[inline]
    pub fn pop_back(&mut self) -> Option<T> {
        if self.len == 0 {
            return None;
        }
        self.len -= 1;
        let back = self.wrap(self.head + self.len);
        self.slots[back].take()
    }

    /// The value `index` places from the front.
    #[inline]
    pub fn get(&self, index: usize) -> Option<&T> {
        if index >= self.len {
            return None;
        }
        self.slots[self.wrap(self.head + index)].as_ref()
    }

    /// As [`get`](Self::get), mutably.
    #[inline]
    pub fn get_mut(&mut self, index: usize) -> Option<&mut T> {
        if index >= self.len {
            return None;
        }
        let at = self.wrap(self.head + index);
        self.slots[at].as_mut()
    }

    /// The oldest value.
    #[inline]
    pub fn front(&self) -> Option<&T> {
        self.get(0)
    }

    /// The newest value.
    #[inline]
    pub fn back(&self) -> Option<&T> {
        self.get(self.len.checked_sub(1)?)
    }

    /// Drops every value and keeps the buffer.
    pub fn clear(&mut self) {
        while self.pop_front().is_some() {}
        self.head = 0;
    }

    /// The values from the oldest to the newest.
    #[inline]
    pub fn iter(&self) -> RingIter<'_, T, A> {
        RingIter {
            ring: self,
            front: 0,
            back: self.len,
        }
    }
}

/// The values of a [`RingBuffer`], from the oldest to the newest.
pub struct RingIter<'a, T, A: Allocator = Global> {
    ring: &'a RingBuffer<T, A>,
    front: usize,
    back: usize,
}

impl<'a, T, A: Allocator> Iterator for RingIter<'a, T, A> {
    type Item = &'a T;

    #[inline]
    fn next(&mut self) -> Option<&'a T> {
        if self.front == self.back {
            return None;
        }
        self.front += 1;
        self.ring.get(self.front - 1)
    }

    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        let left = self.back - self.front;
        (left, Some(left))
    }
}

impl<'a, T, A: Allocator> DoubleEndedIterator for RingIter<'a, T, A> {
    #[inline]
    fn next_back(&mut self) -> Option<&'a T> {
        if self.front == self.back {
            return None;
        }
        self.back -= 1;
        self.ring.get(self.back)
    }
}

impl<T, A: Allocator> ExactSizeIterator for RingIter<'_, T, A> {}

impl<T: Clone, A: Allocator + Clone> Clone for RingBuffer<T, A> {
    fn clone(&self) -> Self {
        Self {
            slots: self.slots.clone(),
            head: self.head,
            len: self.len,
        }
    }
}

impl<T: fmt::Debug, A: Allocator> fmt::Debug for RingBuffer<T, A> {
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

    #[test]
    fn a_full_one_gives_back_the_oldest() {
        let mut ring = RingBuffer::new(3);
        assert_eq!(
            (ring.push_back(1), ring.push_back(2), ring.push_back(3)),
            (None, None, None)
        );
        assert!(ring.is_full());
        assert_eq!(ring.push_back(4), Some(1));
        assert_eq!(ring.iter().copied().collect::<Vec<_>>(), [2, 3, 4]);
        assert_eq!(ring.iter().rev().copied().collect::<Vec<_>>(), [4, 3, 2]);
        assert_eq!(
            (ring.front(), ring.back(), ring.get(1), ring.get(3)),
            (Some(&2), Some(&4), Some(&3), None)
        );
    }

    #[test]
    fn one_of_no_capacity_keeps_nothing() {
        let mut ring = RingBuffer::new(0);
        assert_eq!(ring.push_back(1), Some(1));
        assert_eq!(
            (ring.len(), ring.pop_front(), ring.pop_back(), ring.front()),
            (0, None, None, None)
        );
        assert!(ring.is_full() && ring.is_empty());
    }

    #[test]
    fn it_behaves_like_a_bounded_deque_under_random_operations() {
        for capacity in [1, 2, 5, 8] {
            let mut rng = Rng::new(capacity as u64);
            let (mut ring, mut model) = (RingBuffer::new(capacity), VecDeque::new());
            for step in 0..steps(4_000) as u32 {
                match rng.below(6) {
                    0..=2 => {
                        let evicted = (model.len() == capacity).then(|| model.pop_front()).flatten();
                        model.push_back(step);
                        assert_eq!(ring.push_back(step), evicted);
                    }
                    3 => assert_eq!(ring.pop_front(), model.pop_front()),
                    4 => assert_eq!(ring.pop_back(), model.pop_back()),
                    _ => {
                        let index = rng.below(capacity as u64) as usize;
                        assert_eq!(ring.get_mut(index), model.get_mut(index));
                    }
                }
                assert_eq!(ring.len(), model.len());
                assert!(ring.iter().eq(model.iter()));
            }
        }
    }

    #[test]
    fn it_allocates_once_and_clearing_keeps_the_buffer() {
        memory_tag! { Mine = "ring"; }
        let mut ring: RingBuffer<u32, Tracked<Mine>> = RingBuffer::new_in(16, Tracked::new());
        let made = usage::<Mine>();
        assert_eq!(made.blocks, 1);
        for value in 0..100 {
            ring.push_back(value);
        }
        ring.clear();
        assert_eq!((usage::<Mine>(), ring.len(), ring.capacity()), (made, 0, 16));
    }
}
