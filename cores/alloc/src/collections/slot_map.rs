//! Values kept in numbered slots, found again by a key that goes stale when its value leaves.

use std::alloc::{Allocator, Global};
use std::fmt;

use crate::Vector;

/// Marks the end of the list of free slots.
const NONE: u32 = u32::MAX;

/// The name of a value in a [`SlotMap`].
///
/// A key is of one slot and one *generation* of it. Removing the value starts a new generation, so
/// the key stops finding anything, also after the slot is used again. A generation is a `u32`: a key
/// kept while its slot is reused 2³² times would answer again.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct SlotKey {
    index: u32,
    generation: u32,
}

impl SlotKey {
    /// The number of the slot, which is less than [`SlotMap::slot_count`].
    #[inline]
    pub fn index(self) -> u32 {
        self.index
    }
}

#[derive(Clone)]
enum State<T> {
    Full(T),
    /// Free, with the next free slot.
    Free(u32),
}

#[derive(Clone)]
struct Slot<T> {
    generation: u32,
    state: State<T>,
}

/// A container that gives each value a [`SlotKey`], with insertion, lookup and removal in constant
/// time. Slots are used again, so it stays as large as the most it has held at once.
///
/// ```
/// use aimer_alloc::SlotMap;
///
/// let mut textures = SlotMap::new();
/// let key = textures.insert("atlas");
/// assert_eq!(textures.remove(key), Some("atlas"));
/// assert_eq!(textures.get(key), None);
/// ```
pub struct SlotMap<T, A: Allocator = Global> {
    slots: Vector<Slot<T>, A>,
    /// The first free slot, or `NONE`.
    free: u32,
    len: usize,
}

impl<T> SlotMap<T> {
    /// An empty map. Nothing is allocated until a value is inserted.
    #[inline]
    pub const fn new() -> Self {
        Self::new_in(Global)
    }

    /// An empty map with room for `capacity` values.
    #[inline]
    pub fn with_capacity(capacity: usize) -> Self {
        Self::with_capacity_in(capacity, Global)
    }
}

impl<T, A: Allocator> SlotMap<T, A> {
    /// An empty map whose memory will come from `allocator`.
    #[inline]
    pub const fn new_in(allocator: A) -> Self {
        Self {
            slots: Vector::new_in(allocator),
            free: NONE,
            len: 0,
        }
    }

    /// An empty map with room for `capacity` values from `allocator`.
    #[inline]
    pub fn with_capacity_in(capacity: usize, allocator: A) -> Self {
        Self {
            slots: Vector::with_capacity_in(capacity, allocator),
            free: NONE,
            len: 0,
        }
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

    /// How many slots there are, full or free.
    #[inline]
    pub fn slot_count(&self) -> usize {
        self.slots.len()
    }

    /// Puts `value` in a slot and gives back its key.
    ///
    /// # Panics
    ///
    /// If there would be more than `u32::MAX` slots.
    pub fn insert(&mut self, value: T) -> SlotKey {
        let index = self.free;
        self.len += 1;
        if index != NONE {
            let slot = &mut self.slots[index as usize];
            let State::Free(next) = slot.state else {
                unreachable!("the free list holds free slots only")
            };
            self.free = next;
            slot.state = State::Full(value);
            return SlotKey {
                index,
                generation: slot.generation,
            };
        }
        let index = u32::try_from(self.slots.len())
            .ok()
            .filter(|index| *index != NONE)
            .expect("a slot number fits in a u32");
        self.slots.push(Slot {
            generation: 0,
            state: State::Full(value),
        });
        SlotKey { index, generation: 0 }
    }

    /// The value of `key`.
    #[inline]
    pub fn get(&self, key: SlotKey) -> Option<&T> {
        match self.slots.as_slice().get(key.index as usize) {
            Some(Slot {
                generation,
                state: State::Full(value),
            }) if *generation == key.generation => Some(value),
            _ => None,
        }
    }

    /// The value of `key`, mutably.
    #[inline]
    pub fn get_mut(&mut self, key: SlotKey) -> Option<&mut T> {
        match self.slots.as_mut_slice().get_mut(key.index as usize) {
            Some(Slot {
                generation,
                state: State::Full(value),
            }) if *generation == key.generation => Some(value),
            _ => None,
        }
    }

    /// Whether `key` finds a value.
    #[inline]
    pub fn contains_key(&self, key: SlotKey) -> bool {
        self.get(key).is_some()
    }

    /// Takes the value of `key` out and frees its slot.
    pub fn remove(&mut self, key: SlotKey) -> Option<T> {
        if !self.contains_key(key) {
            return None;
        }
        let slot = &mut self.slots[key.index as usize];
        let State::Full(value) = std::mem::replace(&mut slot.state, State::Free(self.free)) else {
            unreachable!("the key was just found")
        };
        slot.generation = slot.generation.wrapping_add(1);
        self.free = key.index;
        self.len -= 1;
        Some(value)
    }

    /// Drops every value. Every key made before goes stale.
    pub fn clear(&mut self) {
        for index in 0..self.slots.len() {
            let generation = self.slots[index].generation;
            drop(self.remove(SlotKey {
                index: index as u32,
                generation,
            }));
        }
    }

    /// The keys and values, in the order of the slots.
    #[inline]
    pub fn iter(&self) -> SlotIter<'_, T> {
        SlotIter {
            slots: self.slots.as_slice().iter(),
            index: 0,
        }
    }

    /// The keys and values, with the values mutable.
    #[inline]
    pub fn iter_mut(&mut self) -> SlotIterMut<'_, T> {
        SlotIterMut {
            slots: self.slots.as_mut_slice().iter_mut(),
            index: 0,
        }
    }

    /// The values, in the order of the slots.
    #[inline]
    pub fn values(&self) -> impl Iterator<Item = &T> {
        self.iter().map(|(_, value)| value)
    }

    /// The value in the slot `index`, which the caller knows is full.
    #[inline]
    pub(super) fn full(&self, index: u32) -> &T {
        match &self.slots.as_slice()[index as usize].state {
            State::Full(value) => value,
            State::Free(_) => unreachable!("a link names a full slot"),
        }
    }

    /// As [`full`](Self::full), mutably.
    #[inline]
    pub(super) fn full_mut(&mut self, index: u32) -> &mut T {
        match &mut self.slots.as_mut_slice()[index as usize].state {
            State::Full(value) => value,
            State::Free(_) => unreachable!("a link names a full slot"),
        }
    }

    /// The key of what is in the slot `index` now.
    #[inline]
    pub(super) fn key_at(&self, index: u32) -> SlotKey {
        SlotKey {
            index,
            generation: self.slots.as_slice()[index as usize].generation,
        }
    }
}

/// The keys and values of a [`SlotMap`].
pub struct SlotIter<'a, T> {
    slots: std::slice::Iter<'a, Slot<T>>,
    index: u32,
}

impl<'a, T> Iterator for SlotIter<'a, T> {
    type Item = (SlotKey, &'a T);

    fn next(&mut self) -> Option<Self::Item> {
        for slot in self.slots.by_ref() {
            let index = self.index;
            self.index = index.wrapping_add(1);
            if let State::Full(value) = &slot.state {
                return Some((
                    SlotKey {
                        index,
                        generation: slot.generation,
                    },
                    value,
                ));
            }
        }
        None
    }
}

/// The keys and values of a [`SlotMap`], with the values mutable.
pub struct SlotIterMut<'a, T> {
    slots: std::slice::IterMut<'a, Slot<T>>,
    index: u32,
}

impl<'a, T> Iterator for SlotIterMut<'a, T> {
    type Item = (SlotKey, &'a mut T);

    fn next(&mut self) -> Option<Self::Item> {
        for slot in self.slots.by_ref() {
            let index = self.index;
            self.index = index.wrapping_add(1);
            if let State::Full(value) = &mut slot.state {
                return Some((
                    SlotKey {
                        index,
                        generation: slot.generation,
                    },
                    value,
                ));
            }
        }
        None
    }
}

impl<T, A: Allocator + Default> Default for SlotMap<T, A> {
    fn default() -> Self {
        Self::new_in(A::default())
    }
}

impl<T: Clone, A: Allocator + Clone> Clone for SlotMap<T, A> {
    /// The copy answers to the same keys.
    fn clone(&self) -> Self {
        Self {
            slots: self.slots.clone(),
            free: self.free,
            len: self.len,
        }
    }
}

impl<T: fmt::Debug, A: Allocator> fmt::Debug for SlotMap<T, A> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_map().entries(self.iter()).finish()
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use super::*;
    use crate::collections::test_support::{Counted, Rng, steps};
    use crate::{Tracked, memory_tag, usage};

    #[test]
    fn a_key_finds_its_value_until_it_is_removed() {
        let mut map = SlotMap::new();
        let (a, b) = (map.insert("a"), map.insert("b"));
        assert_eq!((map.get(a), map.get(b), map.len()), (Some(&"a"), Some(&"b"), 2));
        assert_eq!(map.remove(a), Some("a"));
        assert_eq!(map.remove(a), None);
        assert_eq!((map.get(a), map.contains_key(a), map.len()), (None, false, 1));
    }

    #[test]
    fn a_reused_slot_does_not_answer_to_the_old_key() {
        let mut map = SlotMap::new();
        let old = map.insert(1);
        map.remove(old);
        let new = map.insert(2);
        assert_ne!(old, new);
        assert_eq!((map.get(old), map.get(new), map.slot_count()), (None, Some(&2), 1));
        assert_eq!(map.get_mut(old), None);
    }

    #[test]
    fn clearing_makes_every_key_stale() {
        let mut map = SlotMap::new();
        let old = map.insert(1);
        map.clear();
        assert!(map.is_empty());
        let new = map.insert(2);
        assert_eq!((map.get(old), map.get(new)), (None, Some(&2)));
    }

    #[test]
    fn it_matches_a_model_under_random_operations() {
        let mut rng = Rng::new(5);
        let mut map = SlotMap::new();
        let (mut live, mut dead) = (Vec::new(), Vec::new());
        for step in 0..steps(10_000) {
            if rng.below(2) == 0 || live.is_empty() {
                live.push((map.insert(step), step));
            } else {
                let (key, value) = live.swap_remove(rng.below(live.len() as u64) as usize);
                assert_eq!(map.remove(key), Some(value));
                dead.push(key);
            }
            assert_eq!(map.len(), live.len());
        }
        assert!(live.iter().all(|(key, value)| map.get(*key) == Some(value)));
        assert!(dead.iter().all(|key| map.get(*key).is_none()));
        assert_eq!(map.iter().count(), live.len());
        for (key, value) in map.iter() {
            assert!(live.contains(&(key, *value)));
        }
    }

    #[test]
    fn values_are_visited_mutably_and_dropped_once() {
        memory_tag! { Mine = "slot map"; }
        let drops = Rc::new(Cell::new(0));
        let mut map: SlotMap<Counted, Tracked<Mine>> = SlotMap::with_capacity_in(4, Tracked::new());
        let first = map.insert(Counted::new(1, &drops));
        map.insert(Counted::new(2, &drops));
        for (_, counted) in map.iter_mut() {
            *counted.value *= 10;
        }
        assert_eq!(map.values().map(|counted| *counted.value).sum::<u32>(), 30);
        drop(map.remove(first));
        assert_eq!(drops.get(), 1);
        drop(map);
        assert_eq!((drops.get(), usage::<Mine>().blocks), (2, 0));
    }
}
