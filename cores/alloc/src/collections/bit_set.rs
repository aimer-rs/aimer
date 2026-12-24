//! A set of small numbers, one bit each.

use std::alloc::{Allocator, Global};
use std::fmt;

use crate::Vector;

const BITS: usize = u64::BITS as usize;

/// A set of numbers kept as bits, for flags over dense indices such as the rows or tiles that
/// changed. It takes as much memory as its largest member needs.
///
/// ```
/// use aimer_alloc::BitSet;
///
/// let mut dirty = BitSet::new();
/// dirty.insert(70);
/// dirty.insert(3);
/// assert!(dirty.iter().eq([3, 70]));
/// ```
pub struct BitSet<A: Allocator = Global> {
    words: Vector<u64, A>,
}

impl BitSet {
    /// An empty set. Nothing is allocated until a number is inserted.
    #[inline]
    pub const fn new() -> Self {
        Self::new_in(Global)
    }

    /// An empty set that holds the numbers below `bits` without growing.
    #[inline]
    pub fn with_capacity(bits: usize) -> Self {
        Self::with_capacity_in(bits, Global)
    }
}

impl<A: Allocator> BitSet<A> {
    /// An empty set whose memory will come from `allocator`.
    #[inline]
    pub const fn new_in(allocator: A) -> Self {
        Self {
            words: Vector::new_in(allocator),
        }
    }

    /// As [`with_capacity`](BitSet::with_capacity), with memory from `allocator`.
    pub fn with_capacity_in(bits: usize, allocator: A) -> Self {
        let mut set = Self::new_in(allocator);
        set.grow_to(bits.div_ceil(BITS));
        set
    }

    fn grow_to(&mut self, words: usize) {
        self.words.reserve(words.saturating_sub(self.words.len()));
        while self.words.len() < words {
            self.words.push(0);
        }
    }

    /// Adds `bit`; whether it was not there before.
    #[inline]
    pub fn insert(&mut self, bit: usize) -> bool {
        let (word, mask) = (bit / BITS, 1u64 << (bit % BITS));
        if word >= self.words.len() {
            self.grow_to(word + 1);
        }
        let word = &mut self.words[word];
        let added = *word & mask == 0;
        *word |= mask;
        added
    }

    /// Takes `bit` out; whether it was there.
    #[inline]
    pub fn remove(&mut self, bit: usize) -> bool {
        let (word, mask) = (bit / BITS, 1u64 << (bit % BITS));
        if word >= self.words.len() {
            return false;
        }
        let word = &mut self.words[word];
        let removed = *word & mask != 0;
        *word &= !mask;
        removed
    }

    /// Whether `bit` is in the set.
    #[inline]
    pub fn contains(&self, bit: usize) -> bool {
        let word = bit / BITS;
        word < self.words.len() && self.words[word] & (1u64 << (bit % BITS)) != 0
    }

    /// How many numbers are in the set. It counts them each time.
    pub fn count(&self) -> usize {
        let mut count = 0;
        for word in &self.words {
            count += word.count_ones() as usize;
        }
        count
    }

    /// Whether no number is in the set.
    pub fn is_empty(&self) -> bool {
        self.words.iter().all(|word| *word == 0)
    }

    /// Takes every number out and keeps the memory.
    #[inline]
    pub fn clear(&mut self) {
        self.words.as_mut_slice().fill(0);
    }

    /// Adds every number of `other`.
    pub fn union_with<B: Allocator>(&mut self, other: &BitSet<B>) {
        self.grow_to(other.words.len());
        for (word, theirs) in self.words.iter_mut().zip(other.words.iter()) {
            *word |= *theirs;
        }
    }

    /// Keeps only the numbers that are also in `other`.
    pub fn intersect_with<B: Allocator>(&mut self, other: &BitSet<B>) {
        for (at, word) in self.words.iter_mut().enumerate() {
            *word &= other.words.as_slice().get(at).copied().unwrap_or(0);
        }
    }

    /// Takes out every number that is in `other`.
    pub fn difference_with<B: Allocator>(&mut self, other: &BitSet<B>) {
        for (word, theirs) in self.words.iter_mut().zip(other.words.iter()) {
            *word &= !*theirs;
        }
    }

    /// The numbers in the set, ascending.
    #[inline]
    pub fn iter(&self) -> Ones<'_> {
        Ones {
            words: self.words.as_slice(),
            next: 0,
            current: 0,
        }
    }
}

/// The members of a [`BitSet`], ascending.
pub struct Ones<'a> {
    words: &'a [u64],
    /// The word after the one `current` is what is left of.
    next: usize,
    current: u64,
}

impl Iterator for Ones<'_> {
    type Item = usize;

    #[inline]
    fn next(&mut self) -> Option<usize> {
        while self.current == 0 {
            if self.next == self.words.len() {
                return None;
            }
            self.current = self.words[self.next];
            self.next += 1;
        }
        let bit = (self.next - 1) * BITS + self.current.trailing_zeros() as usize;
        self.current &= self.current - 1;
        Some(bit)
    }
}

impl<A: Allocator + Default> Default for BitSet<A> {
    fn default() -> Self {
        Self::new_in(A::default())
    }
}

impl<A: Allocator + Clone> Clone for BitSet<A> {
    fn clone(&self) -> Self {
        Self {
            words: self.words.clone(),
        }
    }
}

impl<A: Allocator> PartialEq for BitSet<A> {
    /// Whether the members are the same, however far each has grown.
    fn eq(&self, other: &Self) -> bool {
        self.iter().eq(other.iter())
    }
}

impl<A: Allocator> Eq for BitSet<A> {}

impl<A: Allocator> fmt::Debug for BitSet<A> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_set().entries(self.iter()).finish()
    }
}

impl<A: Allocator> Extend<usize> for BitSet<A> {
    fn extend<I: IntoIterator<Item = usize>>(&mut self, bits: I) {
        for bit in bits {
            self.insert(bit);
        }
    }
}

impl FromIterator<usize> for BitSet {
    fn from_iter<I: IntoIterator<Item = usize>>(bits: I) -> Self {
        let mut set = Self::new();
        set.extend(bits);
        set
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::collections::test_support::{Rng, steps};
    use crate::{Tracked, memory_tag, usage};

    fn members(set: &BitSet) -> Vec<usize> {
        set.iter().collect()
    }

    #[test]
    fn it_behaves_like_an_ordered_set_under_random_operations() {
        let mut rng = Rng::new(11);
        let (mut set, mut model) = (BitSet::new(), BTreeSet::new());
        for _ in 0..steps(10_000) {
            let bit = rng.below(700) as usize;
            match rng.below(3) {
                0 => assert_eq!(set.insert(bit), model.insert(bit)),
                1 => assert_eq!(set.remove(bit), model.remove(&bit)),
                _ => assert_eq!(set.contains(bit), model.contains(&bit)),
            }
        }
        assert_eq!(set.count(), model.len());
        assert_eq!(members(&set), model.into_iter().collect::<Vec<_>>());
    }

    #[test]
    fn absent_bits_are_neither_found_nor_removed() {
        let mut set = BitSet::new();
        assert!(!set.contains(1000) && !set.remove(1000));
        assert!(set.is_empty());
        assert_eq!(members(&set), []);
    }

    #[test]
    fn the_edges_of_words_are_bits_like_any_other() {
        let set: BitSet = [0, 63, 64, 127, 128].into_iter().collect();
        assert_eq!(members(&set), [0, 63, 64, 127, 128]);
        assert!(!set.contains(1) && !set.contains(129));
    }

    #[test]
    fn sets_of_different_lengths_combine() {
        let short: BitSet = [1, 2, 3].into_iter().collect();
        let long: BitSet = [2, 3, 500].into_iter().collect();
        let combine = |from: &BitSet, with: &BitSet, how: fn(&mut BitSet, &BitSet)| {
            let mut result = from.clone();
            how(&mut result, with);
            members(&result)
        };
        assert_eq!(combine(&short, &long, |a, b| a.union_with(b)), [1, 2, 3, 500]);
        assert_eq!(combine(&short, &long, |a, b| a.intersect_with(b)), [2, 3]);
        assert_eq!(combine(&long, &short, |a, b| a.intersect_with(b)), [2, 3]);
        assert_eq!(combine(&long, &short, |a, b| a.difference_with(b)), [500]);
    }

    #[test]
    fn sets_with_the_same_members_are_equal_however_long_they_grew() {
        let mut grown: BitSet = [1, 900].into_iter().collect();
        grown.remove(900);
        assert_eq!(grown, [1].into_iter().collect::<BitSet>());
    }

    #[test]
    fn clearing_keeps_the_words() {
        memory_tag! { Mine = "bits"; }
        let mut set: BitSet<Tracked<Mine>> = BitSet::with_capacity_in(256, Tracked::new());
        set.insert(200);
        let made = usage::<Mine>();
        set.clear();
        set.insert(255);
        assert_eq!(usage::<Mine>(), made);
        assert_eq!(set.count(), 1);
    }
}
