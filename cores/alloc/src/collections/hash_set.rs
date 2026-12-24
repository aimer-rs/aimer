//! A set kept as a [`HashMap`] with no values.

use std::alloc::{Allocator, Global};
use std::borrow::Borrow;
use std::fmt;
use std::hash::{BuildHasher, Hash};

use super::hash_map::{self, HashMap};
use crate::FastBuildHasher;

/// A set of values, with the table, the hasher and the allocators of [`HashMap`].
///
/// ```
/// use aimer_alloc::HashSet;
///
/// let mut seen = HashSet::new();
/// assert!(seen.insert(7));
/// assert!(!seen.insert(7));
/// ```
pub struct HashSet<T, S = FastBuildHasher, A: Allocator = Global> {
    map: HashMap<T, (), S, A>,
}

impl<T> HashSet<T> {
    /// An empty set. Nothing is allocated until a value is put in.
    #[inline]
    pub fn new() -> Self {
        Self { map: HashMap::new() }
    }

    /// An empty set that holds `capacity` values without growing.
    #[inline]
    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            map: HashMap::with_capacity(capacity),
        }
    }
}

impl<T, S> HashSet<T, S> {
    /// An empty set that hashes with `hasher`.
    #[inline]
    pub fn with_hasher(hasher: S) -> Self {
        Self {
            map: HashMap::with_hasher(hasher),
        }
    }

    /// An empty set of `capacity` values that hashes with `hasher`.
    #[inline]
    pub fn with_capacity_and_hasher(capacity: usize, hasher: S) -> Self {
        Self {
            map: HashMap::with_capacity_and_hasher(capacity, hasher),
        }
    }
}

impl<T, A: Allocator> HashSet<T, FastBuildHasher, A> {
    /// An empty set whose memory will come from `allocator`.
    #[inline]
    pub fn new_in(allocator: A) -> Self {
        Self {
            map: HashMap::new_in(allocator),
        }
    }
}

impl<T, S, A: Allocator> HashSet<T, S, A> {
    /// An empty set that hashes with `hasher` and takes memory from `allocator`.
    #[inline]
    pub fn with_hasher_in(hasher: S, allocator: A) -> Self {
        Self {
            map: HashMap::with_hasher_in(hasher, allocator),
        }
    }

    /// How many values there are.
    #[inline]
    pub fn len(&self) -> usize {
        self.map.len()
    }

    /// Whether there is no value.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    /// How many values fit before the set has to grow.
    #[inline]
    pub fn capacity(&self) -> usize {
        self.map.capacity()
    }

    /// Drops every value and keeps the memory.
    #[inline]
    pub fn clear(&mut self) {
        self.map.clear();
    }

    /// Takes every value out and keeps the memory, as [`HashMap::drain`] does.
    #[inline]
    pub fn drain(&mut self) -> Drain<'_, T, A> {
        Drain(self.map.drain())
    }

    /// The values, in no order that means anything.
    #[inline]
    pub fn iter(&self) -> hash_map::Keys<'_, T, ()> {
        self.map.keys()
    }

    /// Keeps the values for which `keep` is true.
    pub fn retain(&mut self, mut keep: impl FnMut(&T) -> bool) {
        self.map.retain(|value, _| keep(value));
    }
}

impl<T: Eq + Hash, S: BuildHasher, A: Allocator> HashSet<T, S, A> {
    /// Puts `value` in; whether it was not there before. The one already there stays.
    #[inline]
    pub fn insert(&mut self, value: T) -> bool {
        self.map.insert(value, ()).is_none()
    }

    /// Whether `value` is in the set.
    #[inline]
    pub fn contains<Q>(&self, value: &Q) -> bool
    where
        T: Borrow<Q>,
        Q: Eq + Hash + ?Sized,
    {
        self.map.contains_key(value)
    }

    /// The value in the set that equals `value`.
    #[inline]
    pub fn get<Q>(&self, value: &Q) -> Option<&T>
    where
        T: Borrow<Q>,
        Q: Eq + Hash + ?Sized,
    {
        match self.map.get_key_value(value) {
            Some((value, _)) => Some(value),
            None => None,
        }
    }

    /// Takes `value` out; whether it was there.
    #[inline]
    pub fn remove<Q>(&mut self, value: &Q) -> bool
    where
        T: Borrow<Q>,
        Q: Eq + Hash + ?Sized,
    {
        self.map.remove_entry(value).is_some()
    }

    /// Takes out and gives back the value that equals `value`.
    // A `match` and not `map`: an unoptimized build calls both `map` and the closure.
    #[allow(clippy::manual_map)]
    #[inline]
    pub fn take<Q>(&mut self, value: &Q) -> Option<T>
    where
        T: Borrow<Q>,
        Q: Eq + Hash + ?Sized,
    {
        match self.map.remove_entry(value) {
            Some((value, _)) => Some(value),
            None => None,
        }
    }

    /// Makes room for `additional` values more.
    #[inline]
    pub fn reserve(&mut self, additional: usize) {
        self.map.reserve(additional);
    }
}

impl<T, S: Default, A: Allocator + Default> Default for HashSet<T, S, A> {
    fn default() -> Self {
        Self {
            map: HashMap::default(),
        }
    }
}

impl<T: Clone, S: Clone, A: Allocator + Clone> Clone for HashSet<T, S, A> {
    fn clone(&self) -> Self {
        Self { map: self.map.clone() }
    }
}

impl<T: fmt::Debug, S, A: Allocator> fmt::Debug for HashSet<T, S, A> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_set().entries(self.iter()).finish()
    }
}

impl<T: Eq + Hash, S: BuildHasher, A: Allocator> PartialEq for HashSet<T, S, A> {
    fn eq(&self, other: &Self) -> bool {
        self.map == other.map
    }
}

impl<T: Eq + Hash, S: BuildHasher, A: Allocator> Eq for HashSet<T, S, A> {}

impl<T: Eq + Hash, S: BuildHasher, A: Allocator> Extend<T> for HashSet<T, S, A> {
    fn extend<I: IntoIterator<Item = T>>(&mut self, values: I) {
        let values = values.into_iter();
        self.reserve(values.size_hint().0);
        for value in values {
            self.insert(value);
        }
    }
}

impl<T: Eq + Hash, S: BuildHasher + Default> FromIterator<T> for HashSet<T, S> {
    fn from_iter<I: IntoIterator<Item = T>>(values: I) -> Self {
        let mut set = Self::default();
        set.extend(values);
        set
    }
}

/// The values of a [`HashSet`], taken out of it. Made by [`HashSet::drain`].
pub struct Drain<'a, T, A: Allocator = Global>(hash_map::Drain<'a, T, (), A>);

impl<T, A: Allocator> Iterator for Drain<'_, T, A> {
    type Item = T;

    // A `match` and not `map`: an unoptimized build calls both `map` and the closure.
    #[allow(clippy::manual_map)]
    #[inline]
    fn next(&mut self) -> Option<T> {
        match self.0.next() {
            Some((value, ())) => Some(value),
            None => None,
        }
    }

    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        self.0.size_hint()
    }
}

impl<T, A: Allocator> ExactSizeIterator for Drain<'_, T, A> {}

/// The values of a [`HashSet`], by value.
pub struct IntoIter<T, A: Allocator = Global>(hash_map::IntoIter<T, (), A>);

impl<T, A: Allocator> Iterator for IntoIter<T, A> {
    type Item = T;

    // A `match` and not `map`: an unoptimized build calls both `map` and the closure.
    #[allow(clippy::manual_map)]
    #[inline]
    fn next(&mut self) -> Option<T> {
        match self.0.next() {
            Some((value, ())) => Some(value),
            None => None,
        }
    }

    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        self.0.size_hint()
    }
}

impl<T, A: Allocator> ExactSizeIterator for IntoIter<T, A> {}

impl<T, S, A: Allocator> IntoIterator for HashSet<T, S, A> {
    type Item = T;
    type IntoIter = IntoIter<T, A>;

    fn into_iter(self) -> IntoIter<T, A> {
        IntoIter(self.map.into_iter())
    }
}

impl<'a, T, S, A: Allocator> IntoIterator for &'a HashSet<T, S, A> {
    type Item = &'a T;
    type IntoIter = hash_map::Keys<'a, T, ()>;

    #[inline]
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet as StdHashSet;

    use super::*;
    use crate::collections::test_support::{Rng, steps};
    use crate::{Tracked, memory_tag, usage};

    #[test]
    fn it_behaves_like_the_std_set_under_random_operations() {
        let mut rng = Rng::new(3);
        let (mut mine, mut model) = (HashSet::new(), StdHashSet::new());
        for _ in 0..steps(20_000) {
            let value = rng.below(300) as u32;
            match rng.below(3) {
                0 => assert_eq!(mine.insert(value), model.insert(value)),
                1 => assert_eq!(mine.remove(&value), model.remove(&value)),
                _ => assert_eq!(mine.contains(&value), model.contains(&value)),
            }
            assert_eq!(mine.len(), model.len());
        }
        assert!(mine.iter().all(|value| model.contains(value)));
    }

    #[test]
    fn borrowed_values_find_owned_ones() {
        let mut set: HashSet<String> = ["a".to_owned(), "b".to_owned()].into_iter().collect();
        assert!(set.contains("a"));
        assert_eq!(set.get("b").map(String::as_str), Some("b"));
        assert_eq!(set.take("a").as_deref(), Some("a"));
        set.retain(|value| value != "b");
        assert!(set.is_empty());
    }

    #[test]
    fn it_drains_and_takes_a_hasher() {
        type Chosen = std::hash::BuildHasherDefault<std::hash::DefaultHasher>;
        let mut set: HashSet<u32, Chosen> = HashSet::with_capacity_and_hasher(10, Chosen::default());
        assert!(set.capacity() >= 10);
        set.extend(0..10);
        let mut taken: Vec<u32> = set.drain().collect();
        taken.sort_unstable();
        assert_eq!(taken, (0..10).collect::<Vec<_>>());
        assert!(set.is_empty() && !set.contains(&3));
        assert!(HashSet::<u32, Chosen>::with_hasher(Chosen::default()).is_empty());
    }

    #[test]
    fn it_compares_clones_and_is_counted() {
        memory_tag! { Mine = "set"; }
        let mut set: HashSet<u32, crate::FastBuildHasher, Tracked<Mine>> = HashSet::new_in(Tracked::new());
        set.extend(0..40);
        assert_eq!(set, set.clone());
        assert_eq!(usage::<Mine>().blocks, 1);
        set.clear();
        assert_eq!((set.len(), set.iter().count()), (0, 0));
        drop(set);
        assert_eq!(usage::<Mine>().blocks, 0);
        let one: HashSet<u32> = [5].into_iter().collect();
        assert_eq!(one.into_iter().collect::<Vec<_>>(), [5]);
        assert!(HashSet::<u8>::with_capacity(20).capacity() >= 20);
    }
}
