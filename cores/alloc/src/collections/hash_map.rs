//! A hash map over any [`Allocator`].

use std::alloc::{Allocator, Global};
use std::borrow::Borrow;
use std::fmt;
use std::hash::{BuildHasher, Hash};
use std::marker::PhantomData;
use std::ops::Index;

use super::hash_table::{FullSlots, Table};
use crate::FastBuildHasher;

/// A map from keys to values, like `std`'s, written to do little work in an unoptimized build and
/// to take its memory from any [`Allocator`].
///
/// It differs from `std`'s in what a caller can see in these ways:
///
/// - The hasher is [`FastBuildHasher`] unless another is given, which does not resist keys chosen
///   to collide.
/// - It grows at three quarters full, and keeps four bytes of hash for each slot, so it takes more
///   memory than `std`'s.
/// - It holds at most 2³¹ slots.
/// - Removing leaves nothing behind, so a map whose keys come and go does not need rebuilding.
///
/// ```
/// use aimer_alloc::HashMap;
///
/// let mut widths = HashMap::new();
/// *widths.entry("a".to_owned()).or_insert(0) += 7;
/// assert_eq!(widths.get("a"), Some(&7));
/// ```
pub struct HashMap<K, V, S = FastBuildHasher, A: Allocator = Global> {
    table: Table<(K, V), A>,
    hasher: S,
}

impl<K, V> HashMap<K, V> {
    /// An empty map. Nothing is allocated until a key is put in.
    #[inline]
    pub fn new() -> Self {
        Self::with_hasher_in(FastBuildHasher::default(), Global)
    }

    /// An empty map that holds `capacity` entries without growing.
    #[inline]
    pub fn with_capacity(capacity: usize) -> Self {
        Self::with_capacity_in(capacity, Global)
    }
}

impl<K, V, A: Allocator> HashMap<K, V, FastBuildHasher, A> {
    /// An empty map whose memory will come from `allocator`.
    #[inline]
    pub fn new_in(allocator: A) -> Self {
        Self::with_hasher_in(FastBuildHasher::default(), allocator)
    }

    /// An empty map of `capacity` entries from `allocator`.
    #[inline]
    pub fn with_capacity_in(capacity: usize, allocator: A) -> Self {
        Self::with_capacity_and_hasher_in(capacity, FastBuildHasher::default(), allocator)
    }
}

impl<K, V, S> HashMap<K, V, S> {
    /// An empty map that hashes with `hasher`.
    #[inline]
    pub fn with_hasher(hasher: S) -> Self {
        Self::with_hasher_in(hasher, Global)
    }

    /// An empty map of `capacity` entries that hashes with `hasher`.
    #[inline]
    pub fn with_capacity_and_hasher(capacity: usize, hasher: S) -> Self {
        Self::with_capacity_and_hasher_in(capacity, hasher, Global)
    }
}

impl<K, V, S, A: Allocator> HashMap<K, V, S, A> {
    /// An empty map that hashes with `hasher` and takes memory from `allocator`.
    #[inline]
    pub fn with_hasher_in(hasher: S, allocator: A) -> Self {
        Self {
            table: Table::new_in(allocator),
            hasher,
        }
    }

    /// As [`with_hasher_in`](Self::with_hasher_in), with room for `capacity` entries.
    #[inline]
    pub fn with_capacity_and_hasher_in(capacity: usize, hasher: S, allocator: A) -> Self {
        Self {
            table: Table::with_capacity_in(capacity, allocator),
            hasher,
        }
    }

    /// How many entries there are.
    #[inline]
    pub fn len(&self) -> usize {
        self.table.len()
    }

    /// Whether there is no entry.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.table.len() == 0
    }

    /// How many entries fit before the map has to grow.
    #[inline]
    pub fn capacity(&self) -> usize {
        self.table.capacity()
    }

    /// The allocator the memory comes from.
    #[inline]
    pub fn allocator(&self) -> &A {
        self.table.allocator()
    }

    /// Drops every entry and keeps the memory.
    #[inline]
    pub fn clear(&mut self) {
        self.table.clear();
    }

    /// Takes every entry out and keeps the memory. Dropping the iterator drops the entries it has
    /// not given; leaking it leaks them, and leaves a map that may not find them.
    #[inline]
    pub fn drain(&mut self) -> Drain<'_, K, V, A> {
        let full = FullSlots::of(&self.table);
        Drain {
            table: &mut self.table,
            full,
        }
    }

    /// The entries, in no order that means anything.
    #[inline]
    pub fn iter(&self) -> Iter<'_, K, V> {
        Iter::new(&self.table)
    }

    /// The entries, with the values mutable.
    #[inline]
    pub fn iter_mut(&mut self) -> IterMut<'_, K, V> {
        IterMut::new(&mut self.table)
    }

    /// The keys.
    #[inline]
    pub fn keys(&self) -> Keys<'_, K, V> {
        Keys(self.iter())
    }

    /// The values.
    #[inline]
    pub fn values(&self) -> Values<'_, K, V> {
        Values(self.iter())
    }

    /// The values, mutably.
    #[inline]
    pub fn values_mut(&mut self) -> ValuesMut<'_, K, V> {
        ValuesMut(self.iter_mut())
    }

    /// Keeps the entries for which `keep` is true.
    #[inline]
    pub fn retain(&mut self, keep: impl FnMut(&K, &mut V) -> bool) {
        self.table.retain(keep);
    }
}

impl<K: Eq + Hash, V, S: BuildHasher, A: Allocator> HashMap<K, V, S, A> {
    /// The hash of `key` as this map computes it, for [`find_by`](Self::find_by). A borrowed view
    /// of a key has its hash if the two feed a hasher the same things.
    #[inline]
    pub fn hash_of<Q: Hash + ?Sized>(&self, key: &Q) -> u64 {
        self.hasher.hash_one(key)
    }

    /// The slot of `key`.
    #[inline]
    fn index_of<Q>(&self, key: &Q) -> Option<usize>
    where
        K: Borrow<Q>,
        Q: Eq + Hash + ?Sized,
    {
        let hash = self.table.spread(self.hasher.hash_one(key));
        self.table.probe(hash, |entry| entry.0.borrow() == key).ok()
    }

    /// The value of `key`.
    #[inline]
    pub fn get<Q>(&self, key: &Q) -> Option<&V>
    where
        K: Borrow<Q>,
        Q: Eq + Hash + ?Sized,
    {
        let index = self.index_of(key)?;
        // SAFETY: a search gives full slots.
        Some(unsafe { &self.table.entry(index).1 })
    }

    /// The value of `key`, mutably.
    #[inline]
    pub fn get_mut<Q>(&mut self, key: &Q) -> Option<&mut V>
    where
        K: Borrow<Q>,
        Q: Eq + Hash + ?Sized,
    {
        let index = self.index_of(key)?;
        // SAFETY: a search gives full slots.
        Some(unsafe { &mut self.table.entry_mut(index).1 })
    }

    /// The key in the map that equals `key`, and its value.
    #[inline]
    pub fn get_key_value<Q>(&self, key: &Q) -> Option<(&K, &V)>
    where
        K: Borrow<Q>,
        Q: Eq + Hash + ?Sized,
    {
        let index = self.index_of(key)?;
        // SAFETY: a search gives full slots.
        let entry = unsafe { self.table.entry(index) };
        Some((&entry.0, &entry.1))
    }

    /// Whether `key` is in the map.
    #[inline]
    pub fn contains_key<Q>(&self, key: &Q) -> bool
    where
        K: Borrow<Q>,
        Q: Eq + Hash + ?Sized,
    {
        self.index_of(key).is_some()
    }

    /// The entry whose key hashes to `hash` and that `is_match` says yes to.
    ///
    /// For a key that is dear to build, such as one that owns a string: hash a borrowed view of it
    /// with [`hash_of`](Self::hash_of) and compare against that view.
    pub fn find_by(&self, hash: u64, mut is_match: impl FnMut(&K) -> bool) -> Option<(&K, &V)> {
        let index = self
            .table
            .probe(self.table.spread(hash), |entry| is_match(&entry.0))
            .ok()?;
        // SAFETY: a search gives full slots.
        let entry = unsafe { self.table.entry(index) };
        Some((&entry.0, &entry.1))
    }

    /// As [`find_by`](Self::find_by), with the value mutable.
    pub fn find_by_mut(&mut self, hash: u64, mut is_match: impl FnMut(&K) -> bool) -> Option<(&K, &mut V)> {
        let index = self
            .table
            .probe(self.table.spread(hash), |entry| is_match(&entry.0))
            .ok()?;
        // SAFETY: a search gives full slots.
        let entry = unsafe { self.table.entry_mut(index) };
        Some((&entry.0, &mut entry.1))
    }

    /// Puts `value` under `key` and gives back what was there. The key already in the map stays.
    #[inline]
    pub fn insert(&mut self, key: K, value: V) -> Option<V> {
        let hash = self.table.spread(self.hasher.hash_one(&key));
        match self.table.probe(hash, |entry| entry.0 == key) {
            // SAFETY: a search gives full slots.
            Ok(index) => Some(std::mem::replace(unsafe { &mut self.table.entry_mut(index).1 }, value)),
            Err(end) => {
                self.table.add(hash, end, (key, value));
                None
            }
        }
    }

    /// The place of `key`, to read and write it with one search.
    pub fn entry(&mut self, key: K) -> Entry<'_, K, V, A> {
        let hash = self.table.spread(self.hasher.hash_one(&key));
        match self.table.probe(hash, |entry| entry.0 == key) {
            Ok(index) => Entry::Occupied(OccupiedEntry {
                table: &mut self.table,
                index,
            }),
            Err(_) => Entry::Vacant(VacantEntry {
                table: &mut self.table,
                key,
                hash,
            }),
        }
    }

    /// Takes `key` out and gives back its value.
    // A `match` and not `map`: an unoptimized build calls both `map` and the closure.
    #[allow(clippy::manual_map)]
    #[inline]
    pub fn remove<Q>(&mut self, key: &Q) -> Option<V>
    where
        K: Borrow<Q>,
        Q: Eq + Hash + ?Sized,
    {
        match self.remove_entry(key) {
            Some((_, value)) => Some(value),
            None => None,
        }
    }

    /// Takes `key` out and gives back the key that was in the map and its value.
    #[inline]
    pub fn remove_entry<Q>(&mut self, key: &Q) -> Option<(K, V)>
    where
        K: Borrow<Q>,
        Q: Eq + Hash + ?Sized,
    {
        let index = self.index_of(key)?;
        // SAFETY: a search gives full slots.
        Some(unsafe { self.table.remove(index) })
    }

    /// Makes room for `additional` entries more.
    #[inline]
    pub fn reserve(&mut self, additional: usize) {
        self.table.reserve(additional);
    }
}

impl<K, V, S: Default, A: Allocator + Default> Default for HashMap<K, V, S, A> {
    fn default() -> Self {
        Self::with_hasher_in(S::default(), A::default())
    }
}

impl<K: Clone, V: Clone, S: Clone, A: Allocator + Clone> Clone for HashMap<K, V, S, A> {
    fn clone(&self) -> Self {
        Self {
            table: self.table.clone(),
            hasher: self.hasher.clone(),
        }
    }
}

impl<K: fmt::Debug, V: fmt::Debug, S, A: Allocator> fmt::Debug for HashMap<K, V, S, A> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_map().entries(self.iter()).finish()
    }
}

impl<K: Eq + Hash, V: PartialEq, S: BuildHasher, A: Allocator> PartialEq for HashMap<K, V, S, A> {
    fn eq(&self, other: &Self) -> bool {
        self.len() == other.len() && self.iter().all(|(key, value)| other.get(key) == Some(value))
    }
}

impl<K: Eq + Hash, V: Eq, S: BuildHasher, A: Allocator> Eq for HashMap<K, V, S, A> {}

impl<K, Q, V, S, A> Index<&Q> for HashMap<K, V, S, A>
where
    K: Eq + Hash + Borrow<Q>,
    Q: Eq + Hash + ?Sized,
    S: BuildHasher,
    A: Allocator,
{
    type Output = V;

    /// # Panics
    ///
    /// If `key` is not in the map.
    fn index(&self, key: &Q) -> &V {
        self.get(key).expect("a key that is in the map")
    }
}

impl<K: Eq + Hash, V, S: BuildHasher, A: Allocator> Extend<(K, V)> for HashMap<K, V, S, A> {
    fn extend<I: IntoIterator<Item = (K, V)>>(&mut self, entries: I) {
        let entries = entries.into_iter();
        self.reserve(entries.size_hint().0);
        for (key, value) in entries {
            self.insert(key, value);
        }
    }
}

impl<K: Eq + Hash, V, S: BuildHasher + Default> FromIterator<(K, V)> for HashMap<K, V, S> {
    fn from_iter<I: IntoIterator<Item = (K, V)>>(entries: I) -> Self {
        let mut map = Self::with_hasher(S::default());
        map.extend(entries);
        map
    }
}

/// The place of a key in a [`HashMap`](super::HashMap): made by [`entry`](super::HashMap::entry).
pub enum Entry<'a, K, V, A: Allocator = Global> {
    /// The key is in the map.
    Occupied(OccupiedEntry<'a, K, V, A>),
    /// The key is not in the map.
    Vacant(VacantEntry<'a, K, V, A>),
}

impl<'a, K, V, A: Allocator> Entry<'a, K, V, A> {
    /// The value, which is `value` if the key had none.
    #[inline]
    pub fn or_insert(self, value: V) -> &'a mut V {
        match self {
            Self::Occupied(entry) => entry.into_mut(),
            Self::Vacant(entry) => entry.insert(value),
        }
    }

    /// The value, which `make` gives if the key had none.
    #[inline]
    pub fn or_insert_with(self, make: impl FnOnce() -> V) -> &'a mut V {
        match self {
            Self::Occupied(entry) => entry.into_mut(),
            Self::Vacant(entry) => entry.insert(make()),
        }
    }

    /// The value, which is the default one if the key had none.
    #[inline]
    pub fn or_default(self) -> &'a mut V
    where
        V: Default,
    {
        self.or_insert_with(V::default)
    }

    /// Changes the value, if the key has one.
    #[inline]
    pub fn and_modify(mut self, change: impl FnOnce(&mut V)) -> Self {
        if let Self::Occupied(entry) = &mut self {
            change(entry.get_mut());
        }
        self
    }

    /// The key: the one in the map if it is there.
    #[inline]
    pub fn key(&self) -> &K {
        match self {
            Self::Occupied(entry) => entry.key(),
            Self::Vacant(entry) => entry.key(),
        }
    }
}

/// A key that is in the map.
pub struct OccupiedEntry<'a, K, V, A: Allocator = Global> {
    /// The slot at `index` of this table is full as long as this value lives.
    table: &'a mut Table<(K, V), A>,
    index: usize,
}

impl<'a, K, V, A: Allocator> OccupiedEntry<'a, K, V, A> {
    /// The key in the map.
    #[inline]
    pub fn key(&self) -> &K {
        // SAFETY: the slot of an occupied entry is full.
        unsafe { &self.table.entry(self.index).0 }
    }

    /// The value.
    #[inline]
    pub fn get(&self) -> &V {
        // SAFETY: as in `key`.
        unsafe { &self.table.entry(self.index).1 }
    }

    /// The value, mutably.
    #[inline]
    pub fn get_mut(&mut self) -> &mut V {
        // SAFETY: as in `key`.
        unsafe { &mut self.table.entry_mut(self.index).1 }
    }

    /// The value, for as long as the map is borrowed.
    #[inline]
    pub fn into_mut(self) -> &'a mut V {
        // SAFETY: as in `key`.
        unsafe { &mut self.table.entry_mut(self.index).1 }
    }

    /// Puts `value` in and gives back the one that was there.
    #[inline]
    pub fn insert(&mut self, value: V) -> V {
        std::mem::replace(self.get_mut(), value)
    }

    /// Takes the key out of the map and gives back its value.
    #[inline]
    pub fn remove(self) -> V {
        self.remove_entry().1
    }

    /// Takes the key and its value out of the map.
    #[inline]
    pub fn remove_entry(self) -> (K, V) {
        // SAFETY: as in `key`.
        unsafe { self.table.remove(self.index) }
    }
}

/// A key that is not in the map.
pub struct VacantEntry<'a, K, V, A: Allocator = Global> {
    table: &'a mut Table<(K, V), A>,
    key: K,
    hash: u32,
}

impl<'a, K, V, A: Allocator> VacantEntry<'a, K, V, A> {
    /// The key that would be put in.
    #[inline]
    pub fn key(&self) -> &K {
        &self.key
    }

    /// The key, back from the entry.
    #[inline]
    pub fn into_key(self) -> K {
        self.key
    }

    /// Puts the key in with `value`.
    pub fn insert(self, value: V) -> &'a mut V {
        let end = self.table.end_for(self.hash);
        let index = self.table.add(self.hash, end, (self.key, value));
        // SAFETY: `add` filled this slot.
        unsafe { &mut self.table.entry_mut(index).1 }
    }
}

/// The entries of a [`HashMap`], by reference.
pub struct Iter<'a, K, V> {
    slots: *const (K, V),
    full: FullSlots,
    borrows: PhantomData<&'a (K, V)>,
}

impl<'a, K, V> Iter<'a, K, V> {
    fn new<A: Allocator>(table: &'a Table<(K, V), A>) -> Self {
        Self {
            slots: table.slots(),
            full: FullSlots::of(table),
            borrows: PhantomData,
        }
    }
}

impl<K, V> Clone for Iter<'_, K, V> {
    fn clone(&self) -> Self {
        Self {
            slots: self.slots,
            full: self.full.clone(),
            borrows: PhantomData,
        }
    }
}

impl<'a, K, V> Iterator for Iter<'a, K, V> {
    type Item = (&'a K, &'a V);

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        // SAFETY: the table is borrowed for `'a`, so it is alive and unchanged, and the slot is full.
        unsafe {
            let index = self.full.next()?;
            let entry = &*self.slots.add(index);
            Some((&entry.0, &entry.1))
        }
    }

    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.full.left(), Some(self.full.left()))
    }
}

impl<K, V> ExactSizeIterator for Iter<'_, K, V> {}

/// The entries of a [`HashMap`], with the values mutable.
pub struct IterMut<'a, K, V> {
    slots: *mut (K, V),
    full: FullSlots,
    borrows: PhantomData<&'a mut (K, V)>,
}

impl<'a, K, V> IterMut<'a, K, V> {
    fn new<A: Allocator>(table: &'a mut Table<(K, V), A>) -> Self {
        Self {
            slots: table.slots(),
            full: FullSlots::of(table),
            borrows: PhantomData,
        }
    }
}

impl<'a, K, V> Iterator for IterMut<'a, K, V> {
    type Item = (&'a K, &'a mut V);

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        // SAFETY: the table is borrowed mutably for `'a`, and each full slot is visited once, so no
        // two of the references given out are of the same entry.
        unsafe {
            let index = self.full.next()?;
            let entry = &mut *self.slots.add(index);
            Some((&entry.0, &mut entry.1))
        }
    }

    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.full.left(), Some(self.full.left()))
    }
}

impl<K, V> ExactSizeIterator for IterMut<'_, K, V> {}

/// The entries of a [`HashMap`], by value. Made by `into_iter`.
pub struct IntoIter<K, V, A: Allocator = Global> {
    /// Entries taken are marked empty, so dropping the table drops the rest.
    table: Table<(K, V), A>,
    full: FullSlots,
}

impl<K, V, A: Allocator> Iterator for IntoIter<K, V, A> {
    type Item = (K, V);

    #[inline]
    fn next(&mut self) -> Option<(K, V)> {
        // SAFETY: the table is owned here. Only slots already visited have changed, and each full
        // slot is taken once.
        unsafe {
            let index = self.full.next()?;
            Some(self.table.take(index))
        }
    }

    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.full.left(), Some(self.full.left()))
    }
}

impl<K, V, A: Allocator> ExactSizeIterator for IntoIter<K, V, A> {}

/// The entries of a [`HashMap`], taken out of it. Made by [`HashMap::drain`].
pub struct Drain<'a, K, V, A: Allocator = Global> {
    /// Entries taken are marked empty.
    table: &'a mut Table<(K, V), A>,
    full: FullSlots,
}

impl<K, V, A: Allocator> Iterator for Drain<'_, K, V, A> {
    type Item = (K, V);

    #[inline]
    fn next(&mut self) -> Option<(K, V)> {
        // SAFETY: the table is borrowed mutably. Only slots already visited have changed, and each
        // full slot is taken once.
        unsafe {
            let index = self.full.next()?;
            Some(self.table.take(index))
        }
    }

    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.full.left(), Some(self.full.left()))
    }
}

impl<K, V, A: Allocator> ExactSizeIterator for Drain<'_, K, V, A> {}

impl<K, V, A: Allocator> Drop for Drain<'_, K, V, A> {
    fn drop(&mut self) {
        self.table.clear();
        self.table.reset();
    }
}

impl<K, V, S, A: Allocator> IntoIterator for HashMap<K, V, S, A> {
    type Item = (K, V);
    type IntoIter = IntoIter<K, V, A>;

    fn into_iter(self) -> IntoIter<K, V, A> {
        let full = FullSlots::of(&self.table);
        IntoIter {
            table: self.table,
            full,
        }
    }
}

impl<'a, K, V, S, A: Allocator> IntoIterator for &'a HashMap<K, V, S, A> {
    type Item = (&'a K, &'a V);
    type IntoIter = Iter<'a, K, V>;

    #[inline]
    fn into_iter(self) -> Self::IntoIter {
        Iter::new(&self.table)
    }
}

impl<'a, K, V, S, A: Allocator> IntoIterator for &'a mut HashMap<K, V, S, A> {
    type Item = (&'a K, &'a mut V);
    type IntoIter = IterMut<'a, K, V>;

    #[inline]
    fn into_iter(self) -> Self::IntoIter {
        IterMut::new(&mut self.table)
    }
}

macro_rules! view {
    ($(#[$doc:meta])* $name:ident, $inner:ident, $item:ty, |$key:ident, $value:ident| $of:expr) => {
        $(#[$doc])*
        pub struct $name<'a, K, V>($inner<'a, K, V>);

        impl<'a, K, V> Iterator for $name<'a, K, V> {
            type Item = $item;

            #[inline]
            fn next(&mut self) -> Option<Self::Item> {
                let ($key, $value) = self.0.next()?;
                Some($of)
            }

            #[inline]
            fn size_hint(&self) -> (usize, Option<usize>) {
                self.0.size_hint()
            }
        }

        impl<K, V> ExactSizeIterator for $name<'_, K, V> {}
    };
}

view!(
    /// The keys of a [`HashMap`].
    Keys,
    Iter,
    &'a K,
    |key, _value| key
);
view!(
    /// The values of a [`HashMap`].
    Values,
    Iter,
    &'a V,
    |_key, value| value
);
view!(
    /// The values of a [`HashMap`], mutably.
    ValuesMut,
    IterMut,
    &'a mut V,
    |_key, value| value
);

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::collections::HashMap as StdHashMap;
    use std::hash::{BuildHasher, BuildHasherDefault, Hasher};
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::rc::Rc;

    use super::*;
    use crate::collections::test_support::{Counted, Rng, steps};
    use crate::{Arena, Tracked, memory_tag, usage};

    /// Gives every key the same hash, so all of them are in one run of slots.
    #[derive(Default)]
    struct Constant;

    impl Hasher for Constant {
        fn finish(&self) -> u64 {
            0
        }
        fn write(&mut self, _: &[u8]) {}
    }

    /// A handful of hashes, so runs are long, interleaved and wrap around the end of the table.
    #[derive(Default)]
    struct Few(u64);

    impl Hasher for Few {
        fn finish(&self) -> u64 {
            (self.0 % 5).wrapping_mul(0x9E37_79B9_7F4A_7C15)
        }
        fn write(&mut self, bytes: &[u8]) {
            for byte in bytes {
                self.0 = self.0.wrapping_add(u64::from(*byte));
            }
        }
    }

    fn matches_std<S: BuildHasher>(mut mine: HashMap<u32, u32, S>, seed: u64, keys: u64, count: usize) {
        let mut rng = Rng::new(seed);
        let mut model = StdHashMap::new();
        for step in 0..count as u32 {
            let key = rng.below(keys) as u32;
            match rng.below(12) {
                0..=4 => assert_eq!(mine.insert(key, step), model.insert(key, step)),
                5..=7 => assert_eq!(mine.remove(&key), model.remove(&key)),
                8 => *mine.entry(key).or_insert(step) += 1,
                9 => {
                    if let Some(value) = mine.get_mut(&key) {
                        *value += 1;
                    }
                }
                10 if rng.below(40) == 0 => {
                    mine.retain(|key, _| key % 3 != 0);
                    model.retain(|key, _| key % 3 != 0);
                }
                _ => {}
            }
            // `entry` and `get_mut` changed `mine` only: bring the model up to it for this key.
            match mine.get(&key) {
                Some(value) => {
                    model.insert(key, *value);
                }
                None => assert!(!model.contains_key(&key), "key {key} was lost"),
            }
            assert_eq!(mine.len(), model.len());
            assert!(mine.len() <= mine.capacity());
        }
        for key in 0..keys as u32 {
            assert_eq!(mine.get(&key), model.get(&key), "key {key}");
        }
        let mut seen: Vec<_> = mine.iter().map(|(key, value)| (*key, *value)).collect();
        let mut expected: Vec<_> = model.into_iter().collect();
        seen.sort_unstable();
        expected.sort_unstable();
        assert_eq!(seen, expected);
    }

    #[test]
    fn it_behaves_like_the_std_map_under_random_operations() {
        matches_std(HashMap::new(), 1, 500, steps(40_000));
    }

    #[test]
    fn keys_that_all_collide_are_still_told_apart() {
        matches_std(
            HashMap::with_hasher(BuildHasherDefault::<Constant>::default()),
            2,
            60,
            steps(8_000),
        );
    }

    #[test]
    fn interleaved_runs_survive_removal() {
        for seed in 0..8 {
            matches_std(
                HashMap::with_hasher(BuildHasherDefault::<Few>::default()),
                seed,
                48,
                steps(4_000),
            );
        }
    }

    #[test]
    fn small_tables_wrap_around_correctly() {
        for seed in 0..32 {
            matches_std(HashMap::new(), seed, 8, steps(2_000));
        }
    }

    #[test]
    fn an_empty_map_allocates_nothing_and_finds_nothing() {
        memory_tag! { Mine = "map empty"; }
        let mut map: HashMap<String, u32, FastBuildHasher, Tracked<Mine>> = HashMap::new_in(Tracked::new());
        assert_eq!(map.get("a"), None);
        assert_eq!(map.remove("a"), None);
        map.clear();
        map.retain(|_, _| false);
        assert_eq!(map.iter().next(), None);
        assert_eq!((map.len(), map.capacity(), map.is_empty()), (0, 0, true));
        assert_eq!(usage::<Mine>().blocks, 0);
    }

    #[test]
    fn it_is_one_counted_block_that_is_given_back() {
        memory_tag! { Mine = "map counted"; }
        let mut map: HashMap<u32, u64, FastBuildHasher, Tracked<Mine>> = HashMap::new_in(Tracked::new());
        for key in 0..100 {
            map.insert(key, 0);
        }
        assert_eq!(usage::<Mine>().blocks, 1);
        assert!(usage::<Mine>().bytes >= 100 * size_of::<(u32, u64)>());
        drop(map);
        assert_eq!((usage::<Mine>().bytes, usage::<Mine>().blocks), (0, 0));
    }

    #[test]
    fn it_lives_in_an_arena() {
        let arena: Arena = Arena::new(1 << 16);
        let mut map: HashMap<u32, u32, FastBuildHasher, Arena> = HashMap::new_in(arena);
        for key in 0..200 {
            map.insert(key, key * 2);
        }
        assert_eq!(map.clone().get(&150), Some(&300));
    }

    #[test]
    fn a_capacity_asked_for_is_not_grown_into() {
        for wanted in [1, 6, 7, 13, 100, 1000] {
            let mut map = HashMap::with_capacity(wanted);
            let capacity = map.capacity();
            assert!(capacity >= wanted);
            for key in 0..wanted {
                map.insert(key, ());
            }
            assert_eq!(map.capacity(), capacity);
            map.reserve(wanted);
            assert!(map.capacity() >= wanted * 2);
        }
    }

    #[test]
    fn borrowed_keys_find_owned_ones() {
        let mut map = HashMap::new();
        map.insert("name".to_owned(), 1);
        assert_eq!(map.get("name"), Some(&1));
        assert!(map.contains_key("name"));
        assert_eq!(map["name"], 1);
        assert_eq!(map.get_key_value("name"), Some((&"name".to_owned(), &1)));
        assert_eq!(map.remove_entry("name"), Some(("name".to_owned(), 1)));
        assert!(map.is_empty());
    }

    #[test]
    fn a_composite_key_is_found_by_its_hash_without_building_it() {
        let mut map: HashMap<(String, u32), u32> = HashMap::new();
        map.insert(("label".to_owned(), 12), 7);
        let hash = map.hash_of(&("label", 12u32));
        assert_eq!(
            hash,
            map.hash_of(&("label".to_owned(), 12u32)),
            "a borrowed view hashes like the key"
        );
        let found = map.find_by(hash, |(text, size)| text == "label" && *size == 12);
        assert_eq!(found.map(|(_, value)| *value), Some(7));
        if let Some((_, value)) = map.find_by_mut(hash, |(_, size)| *size == 12) {
            *value = 8;
        }
        assert_eq!(map.get(&("label".to_owned(), 12)), Some(&8));
        assert!(map.find_by(hash, |(_, size)| *size == 13).is_none());
    }

    #[test]
    fn entries_read_and_write_in_place() {
        let mut map: HashMap<&str, u32> = HashMap::new();
        *map.entry("a").or_default() += 5;
        map.entry("a").and_modify(|value| *value *= 2).or_insert(0);
        map.entry("b").and_modify(|value| *value *= 2).or_insert_with(|| 3);
        assert_eq!((map["a"], map["b"]), (10, 3));
        match map.entry("a") {
            Entry::Occupied(entry) => {
                assert_eq!((*entry.key(), *entry.get()), ("a", 10));
                assert_eq!(entry.remove(), 10);
            }
            Entry::Vacant(_) => panic!("the key is there"),
        }
        match map.entry("c") {
            Entry::Vacant(entry) => assert_eq!(*entry.insert(4), 4),
            Entry::Occupied(_) => panic!("the key is not there"),
        }
        assert_eq!(map.len(), 2);
    }

    #[test]
    fn every_value_is_dropped_exactly_once() {
        let drops = Rc::new(Cell::new(0));
        let mut map = HashMap::new();
        for key in 0..20 {
            map.insert(key, Counted::new(key, &drops));
        }
        drop(map.insert(0, Counted::new(100, &drops)));
        assert_eq!(drops.get(), 1, "growing moved the values, it dropped none");
        drop(map.remove(&1));
        map.retain(|key, _| *key < 10);
        assert_eq!(drops.get(), 12);
        let copy = map.clone();
        map.clear();
        assert_eq!(drops.get(), 21);
        map.insert(1, Counted::new(1, &drops));
        drop(map);
        let mut iter = copy.into_iter();
        let kept = iter.next().expect("nine entries");
        drop(iter);
        assert_eq!(drops.get(), 30);
        drop(kept);
        assert_eq!(drops.get(), 31);
    }

    #[test]
    fn draining_gives_every_entry_and_keeps_the_memory() {
        let mut map: HashMap<u32, u32> = (0..100).map(|key| (key, key)).collect();
        let capacity = map.capacity();
        let mut taken: Vec<_> = map.drain().collect();
        taken.sort_unstable();
        assert_eq!(taken, (0..100).map(|key| (key, key)).collect::<Vec<_>>());
        assert_eq!((map.len(), map.capacity(), map.get(&5)), (0, capacity, None));
        map.insert(5, 6);
        assert_eq!((map.get(&5), map.capacity()), (Some(&6), capacity));
        assert_eq!(HashMap::<u8, u8>::new().drain().next(), None);
    }

    #[test]
    fn a_dropped_drain_drops_the_rest_and_empties_the_map() {
        let drops = Rc::new(Cell::new(0));
        let mut map: HashMap<u32, Counted> = (0..20).map(|key| (key, Counted::new(key, &drops))).collect();
        let capacity = map.capacity();
        let mut drain = map.drain();
        let first = drain.next().expect("twenty entries");
        assert_eq!(drain.len(), 19);
        drop(drain);
        assert_eq!((drops.get(), map.len(), map.capacity()), (19, 0, capacity));
        drop((first, map));
        assert_eq!(drops.get(), 20);
    }

    #[test]
    fn a_forgotten_drain_loses_nothing_to_a_double_drop() {
        let drops = Rc::new(Cell::new(0));
        let mut map: HashMap<u32, Counted> = (0..20).map(|key| (key, Counted::new(key, &drops))).collect();
        let mut drain = map.drain();
        let first = drain.next().expect("twenty entries");
        std::mem::forget(drain);
        assert_eq!(map.len(), 19);
        map.insert(100, Counted::new(100, &drops));
        drop((map, first));
        assert_eq!(drops.get(), 21);
    }

    /// Whatever is removed on the way, each entry is asked about once and what was kept is found.
    fn retains_exactly<S: BuildHasher + Default>() {
        let mut rng = Rng::new(21);
        for _ in 0..steps(1_200) {
            let count = rng.below(120) as u32;
            let mut map: HashMap<u32, u32, S> = HashMap::default();
            for key in 0..count {
                map.insert(key, 0);
            }
            let keep_one_in = 1 + rng.below(4) as u32;
            let wanted: Vec<bool> = (0..count).map(|_| rng.below(u64::from(keep_one_in)) == 0).collect();
            map.retain(|key, asked| {
                *asked += 1;
                wanted[*key as usize]
            });
            assert_eq!(map.len(), wanted.iter().filter(|kept| **kept).count());
            for key in 0..count {
                assert_eq!(
                    map.get(&key),
                    wanted[key as usize].then_some(&1),
                    "key {key} of {count}"
                );
            }
        }
    }

    #[test]
    fn retaining_asks_about_each_entry_once() {
        retains_exactly::<FastBuildHasher>();
        retains_exactly::<BuildHasherDefault<Few>>();
        retains_exactly::<BuildHasherDefault<Constant>>();
    }

    #[test]
    fn a_panicking_predicate_leaves_a_usable_map() {
        let mut map: HashMap<u32, u32> = (0..50).map(|key| (key, key)).collect();
        let mut asked = 0;
        let result = catch_unwind(AssertUnwindSafe(|| {
            map.retain(|_, _| {
                asked += 1;
                assert!(asked < 20, "stop");
                false
            })
        }));
        assert!(result.is_err());
        assert_eq!(map.len(), 31);
        assert_eq!(map.iter().count(), 31);
        for (key, value) in map.clone() {
            assert_eq!(map.get(&key), Some(&value));
        }
    }

    #[test]
    fn views_over_keys_and_values_see_every_entry() {
        let mut map: HashMap<u32, u32> = (0..100).map(|key| (key, 1)).collect();
        for value in map.values_mut() {
            *value += 1;
        }
        for (key, value) in &mut map {
            *value += *key;
        }
        assert_eq!(map.keys().sum::<u32>(), 4950);
        assert_eq!(map.values().sum::<u32>(), 5150);
        assert_eq!((map.iter().len(), (&map).into_iter().count()), (100, 100));
    }

    #[test]
    fn maps_with_the_same_entries_are_equal() {
        let forward: HashMap<u32, u32> = (0..50).map(|key| (key, key)).collect();
        let mut backward: HashMap<u32, u32> = (0..50).rev().map(|key| (key, key)).collect();
        assert_eq!(forward, backward);
        backward.insert(0, 1);
        assert_ne!(forward, backward);
        assert_eq!(format!("{:?}", HashMap::<u8, u8>::from_iter([(1, 2)])), "{1: 2}");
    }

    #[test]
    fn keys_and_values_of_no_size_work() {
        let mut map: HashMap<(), ()> = HashMap::new();
        assert_eq!(map.insert((), ()), None);
        assert_eq!(map.insert((), ()), Some(()));
        assert_eq!(map.remove(&()), Some(()));
    }

    /// A hasher with no state of its own to differ between maps, which leaves a number as it is.
    #[derive(Default)]
    struct Identity(u64);

    impl Hasher for Identity {
        fn finish(&self) -> u64 {
            self.0
        }
        fn write(&mut self, bytes: &[u8]) {
            for byte in bytes {
                self.0 = (self.0 << 8) | u64::from(*byte);
            }
        }
        fn write_u64(&mut self, value: u64) {
            self.0 = value;
        }
    }

    /// The mixing of the framework's `IdHasher`: a rotate, an exclusive or and a multiplication.
    #[derive(Default)]
    struct Rotating(u64);

    impl Hasher for Rotating {
        fn finish(&self) -> u64 {
            self.0
        }
        fn write(&mut self, bytes: &[u8]) {
            for byte in bytes {
                self.write_u64(u64::from(*byte));
            }
        }
        fn write_u64(&mut self, value: u64) {
            self.0 = (self.0.rotate_left(5) ^ value).wrapping_mul(0x517c_c1b7_2722_0a95);
        }
    }

    /// Keys taken in the order one map keeps them come in the order of their hashes. A map that is
    /// filled with them while it is smaller must not receive them all in one part of itself, which
    /// makes every insertion walk the whole of a run.
    fn filled_in_the_order_of_another<S: BuildHasher + Default>(label: &str) {
        let count = 4_000u64;
        // Many pairs of tables: whether keys pile up depends on the two seeds.
        for pair in 0..seeds() {
            let source: HashMap<u64, (), S> = (0..count).map(|key| (key, ())).collect();
            for part in [8, 3, 2] {
                let mut into: HashMap<u64, (), S> = HashMap::default();
                let mut worst = 0.0f64;
                for key in source.keys().take((count / part) as usize) {
                    into.insert(*key, ());
                    if into.len().is_multiple_of(97) {
                        worst = worst.max(into.table.mean_displacement());
                    }
                }
                assert!(
                    worst < 8.0,
                    "{label}, pair {pair}, a {part}th of the keys: {worst:.1} slots from home on average"
                );
            }
        }
    }

    /// How many tables, and so seeds, the tests of the spreading try.
    fn seeds() -> usize {
        if cfg!(miri) { 1 } else { 40 }
    }

    #[test]
    fn a_map_filled_in_the_order_of_another_does_not_pile_its_keys_up() {
        filled_in_the_order_of_another::<FastBuildHasher>("the default hasher");
        filled_in_the_order_of_another::<BuildHasherDefault<Identity>>("a hasher with no seed");
        filled_in_the_order_of_another::<BuildHasherDefault<Rotating>>("a rotating hasher");
    }

    #[test]
    fn sequential_and_aligned_keys_stay_near_home() {
        fn near<S: BuildHasher + Default>(label: &str) {
            for stride in [1u64, 16, 4096, 1 << 32] {
                // Several tables, as each has a seed of its own.
                for _ in 0..seeds() {
                    let map: HashMap<u64, (), S> = (0..steps(40_000) as u64).map(|n| (n * stride, ())).collect();
                    let mean = map.table.mean_displacement();
                    assert!(
                        mean < 4.0,
                        "{label}, stride {stride}: {mean:.1} slots from home on average"
                    );
                }
            }
        }
        near::<FastBuildHasher>("the default hasher");
        near::<BuildHasherDefault<Identity>>("a hasher with no seed");
        near::<BuildHasherDefault<Rotating>>("a rotating hasher");
    }

    #[test]
    fn a_copy_finds_what_the_original_found() {
        let map: HashMap<u32, u32> = (0..500).map(|key| (key, key + 1)).collect();
        let mut copy = map.clone();
        assert!((0..500).all(|key| copy.get(&key) == Some(&(key + 1))));
        copy.extend((500..900).map(|key| (key, key + 1)));
        assert!((0..900).all(|key| copy.get(&key) == Some(&(key + 1))));
        let emptied: HashMap<u32, u32> = HashMap::new().clone();
        assert_eq!(emptied.get(&1), None);
    }

    /// The best of several runs, in nanoseconds for each of `operations`.
    fn best(operations: usize, mut work: impl FnMut()) -> f64 {
        let mut best = f64::MAX;
        for _ in 0..15 {
            let started = std::time::Instant::now();
            work();
            best = best.min(started.elapsed().as_nanos() as f64);
        }
        best / operations as f64
    }

    /// The same workloads for one map type: `[hit, miss, build, churn]` in ns for each operation.
    macro_rules! workloads {
        ($make:expr, $keys:expr, $absent:expr) => {{
            use std::hint::black_box;
            let (keys, absent) = ($keys, $absent);
            let rounds = 40;
            let mut map = $make;
            for key in keys {
                map.insert(key.clone(), 1u64);
            }
            let hit = best(keys.len() * rounds, || {
                for _ in 0..rounds {
                    for key in keys {
                        black_box(map.get(black_box(key)));
                    }
                }
            });
            let miss = best(absent.len() * rounds, || {
                for _ in 0..rounds {
                    for key in absent {
                        black_box(map.get(black_box(key)));
                    }
                }
            });
            let build = best(keys.len(), || {
                let mut fresh = $make;
                for key in keys {
                    fresh.insert(key.clone(), 1u64);
                }
                black_box(fresh.len());
            });
            // As a full cache does: one key leaves and one arrives.
            let churn = best(keys.len() * 2, || {
                for (old, new) in keys.iter().zip(absent) {
                    map.remove(old);
                    map.insert(new.clone(), 1u64);
                }
                for (old, new) in keys.iter().zip(absent) {
                    map.remove(new);
                    map.insert(old.clone(), 1u64);
                }
            });
            [hit, miss, build, churn / 2.0]
        }};
    }

    fn report<K: Clone + Eq + std::hash::Hash>(title: &str, keys: &[K], absent: &[K]) {
        use std::hash::RandomState;

        let rows = [
            (
                "aimer HashMap (fast)",
                workloads!(HashMap::<K, u64>::new(), keys, absent),
            ),
            (
                "hashbrown (foldhash)",
                workloads!(hashbrown::HashMap::<K, u64>::new(), keys, absent),
            ),
            (
                "hashbrown (fast)",
                workloads!(hashbrown::HashMap::<K, u64, FastBuildHasher>::default(), keys, absent),
            ),
            (
                "std (SipHash)",
                workloads!(StdHashMap::<K, u64, RandomState>::default(), keys, absent),
            ),
            (
                "std (fast)",
                workloads!(StdHashMap::<K, u64, FastBuildHasher>::default(), keys, absent),
            ),
        ];
        println!(
            "\n{title}, ns per operation\n{:<24}{:>9}{:>9}{:>9}{:>9}",
            "", "hit", "miss", "build", "churn"
        );
        for (name, [hit, miss, build, churn]) in rows {
            println!("{name:<24}{hit:>9.1}{miss:>9.1}{build:>9.1}{churn:>9.1}");
        }
    }

    /// A timing harness, to run by itself in the debug build:
    /// `cargo test -p aimer_alloc hash_map_timing -- --ignored --nocapture`.
    #[test]
    #[ignore = "a timing harness: run by itself, in the debug build"]
    fn hash_map_timing() {
        let ids: Vec<u64> = (0..4000).collect();
        let other: Vec<u64> = (1_000_000..1_004_000).collect();
        report("4000 integer keys", &ids, &other);
        let text = |n: u64| format!("let value_{n} = compute_something({n});");
        let lines: Vec<String> = ids.iter().map(|n| text(*n)).collect();
        let absent: Vec<String> = other.iter().map(|n| text(*n)).collect();
        report("4000 string keys of about 40 bytes", &lines, &absent);
    }
}
