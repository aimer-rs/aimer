//! A cache bounded by the bytes its entries say they take.
//!
//! Entries are in one of two lists, each with the most recently used in front. A new entry starts on
//! *probation* and moves to the *main* list when it is used again. While probation holds more than its
//! share it is where room is made, so entries that are looked up once, such as each version of a
//! streaming reply, push each other out and leave the ones in use alone.
//!
//! The hashes of entries that left probation are remembered for a while. One that is made again was
//! evicted too soon and goes straight to the main list; without that, a new set of entries larger than
//! the share of probation could never take over from a main list that is no longer used.

use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hash, Hasher};

use crate::{HashMap, HashSet, NodeId, RingBuffer, SentinelList, SlotKey, SlotMap};

/// The part of the budget, as one in this many, that probation may take from the main list.
const PROBATION_SHARE: usize = 5;

/// How many evicted hashes are remembered.
const GHOSTS: usize = 4096;

/// What the index keeps for an entry: its hash and where it is. Entries of one hash are told apart
/// by their slot, and the caller's keys stay in one place.
#[derive(PartialEq, Eq)]
struct IndexKey {
    hash: u64,
    slot: SlotKey,
}

impl Hash for IndexKey {
    #[inline]
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.hash.hash(state);
    }
}

struct PoolEntry<K, V> {
    key: K,
    value: V,
    hash: u64,
    cost: usize,
    /// The round the entry was made in; zero for none.
    round: u64,
    /// Where the entry is in the list it is in; `None` only until it is linked.
    node: Option<NodeId>,
    in_main: bool,
}

/// A cache that holds as many entries as fit in a budget of bytes, and evicts those that are least
/// likely to be used again.
///
/// An entry is looked up by a hash and a test of the key, so a lookup can borrow what it has, a `&str`
/// say, and the owned key is made only when the entry is. The hash comes from [`hash_of`](Self::hash_of),
/// which is seeded for each pool by default, because keys can be text that someone else wrote.
///
/// The size of an entry is what its maker says it is, plus [`ENTRY_OVERHEAD`](Self::ENTRY_OVERHEAD)
/// for the pool's own part of it. Values are handed out as clones, so a value that is evicted stays
/// good for whoever has it: use `Rc` or `Arc` for large ones.
///
/// A lookup and an insertion take constant time, besides what they evict.
///
/// ```
/// use std::rc::Rc;
///
/// use aimer_alloc::CachePool;
///
/// let mut pool: CachePool<String, Rc<usize>> = CachePool::new(64 * 1024);
/// let text = "hello";
/// let hash = pool.hash_of(text);
/// let length = pool.get_or_insert_with(
///     hash,
///     |key| key == text,
///     || (text.to_owned(), Rc::new(text.len()), text.len()),
/// );
/// assert_eq!(*length, 5);
/// assert!(pool.peek(hash, |key| key == text).is_some());
/// ```
pub struct CachePool<K, V, S = RandomState> {
    budget: usize,
    bytes: usize,
    probation_bytes: usize,
    hasher: S,
    index: HashMap<IndexKey, ()>,
    entries: SlotMap<PoolEntry<K, V>>,
    probation: SentinelList<SlotKey>,
    main: SentinelList<SlotKey>,
    ghosts: HashSet<u64>,
    /// The ghosts, oldest first. Made on the first eviction.
    ghost_order: Option<RingBuffer<u64>>,
}

impl<K, V> CachePool<K, V> {
    /// An empty pool that may hold `budget` bytes. Nothing is allocated until an entry is kept.
    #[inline]
    pub fn new(budget: usize) -> Self {
        Self::with_hasher(budget, RandomState::new())
    }
}

impl<K, V> CachePool<K, V> {
    /// The hash to look up an entry with whose key is, or holds, long texts: the same protection as
    /// [`hash_of`](Self::hash_of), and several times as fast in a debug build.
    ///
    /// The hash tells the texts apart: `["ab", "c"]` and `["a", "bc"]` differ. It is not the one
    /// [`hash_of`](Self::hash_of) gives, so an entry has to be looked up with the one it was made with.
    #[inline]
    pub fn hash_texts(&self, texts: &[&str]) -> u64 {
        seeded_hash(&self.hasher, texts)
    }
}

/// Not generic and never inlined, so that it is compiled here, with this crate's optimization level,
/// rather than unoptimized into each caller of a debug build.
#[inline(never)]
fn seeded_hash(state: &RandomState, texts: &[&str]) -> u64 {
    let mut hasher = state.build_hasher();
    for text in texts {
        hasher.write(text.as_bytes());
        hasher.write_usize(text.len());
    }
    hasher.finish()
}

impl<K, V, S: BuildHasher> CachePool<K, V, S> {
    /// The bytes an entry is charged on top of what its maker says.
    pub const ENTRY_OVERHEAD: usize = size_of::<PoolEntry<K, V>>() + size_of::<IndexKey>();

    /// An empty pool whose [`hash_of`](Self::hash_of) uses `hasher`.
    #[inline]
    pub fn with_hasher(budget: usize, hasher: S) -> Self {
        Self {
            budget,
            bytes: 0,
            probation_bytes: 0,
            hasher,
            index: HashMap::new(),
            entries: SlotMap::new(),
            probation: SentinelList::new(),
            main: SentinelList::new(),
            ghosts: HashSet::new(),
            ghost_order: None,
        }
    }

    /// How many entries are kept.
    #[inline]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether no entry is kept.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The bytes the kept entries are charged.
    #[inline]
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    /// The most [`bytes`](Self::bytes) can be.
    #[inline]
    pub fn budget(&self) -> usize {
        self.budget
    }

    /// The hash to look `key` up with.
    #[inline]
    pub fn hash_of<Q: Hash + ?Sized>(&self, key: &Q) -> u64 {
        self.hasher.hash_one(key)
    }

    /// The value of the entry of `hash` whose key passes `is_match`, without counting this as a use.
    #[inline]
    pub fn peek(&self, hash: u64, is_match: impl FnMut(&K) -> bool) -> Option<&V> {
        let slot = self.find(hash, is_match)?;
        self.entries.get(slot).map(|entry| &entry.value)
    }

    /// The value of the entry of `hash` whose key passes `is_match`, or else what `make` makes, which
    /// is kept if it fits the budget.
    ///
    /// `make` gives the key, the value and the bytes they take. `hash` must be the one that the same
    /// key was, and will be, looked up with.
    #[inline]
    pub fn get_or_insert_with(
        &mut self,
        hash: u64,
        is_match: impl FnMut(&K) -> bool,
        make: impl FnOnce() -> (K, V, usize),
    ) -> V
    where
        V: Clone,
    {
        self.get_or_insert_in_round(0, hash, is_match, make)
    }

    /// [`get_or_insert_with`](Self::get_or_insert_with) as part of a piece of work that can look one
    /// entry up more than once, which `round` names: looking it up again in the round that made it
    /// does not count as using it again.
    ///
    /// Give two passes over one text the same round, and a new round when the text changes. Without
    /// it, what the first pass made would count as used again by the second, and be kept as long as
    /// what is really reused. A round of zero names none.
    pub fn get_or_insert_in_round(
        &mut self,
        round: u64,
        hash: u64,
        is_match: impl FnMut(&K) -> bool,
        make: impl FnOnce() -> (K, V, usize),
    ) -> V
    where
        V: Clone,
    {
        if let Some(slot) = self.find(hash, is_match) {
            let entry = self.entries.get(slot).expect("the index holds kept entries only");
            let value = entry.value.clone();
            if entry.in_main || round == 0 || entry.round != round {
                self.touch(slot);
            }
            return value;
        }
        let (key, value, bytes) = make();
        let cost = bytes.saturating_add(Self::ENTRY_OVERHEAD);
        if cost <= self.budget {
            self.keep(hash, key, value.clone(), cost, round);
        }
        value
    }

    /// Changes the budget, and evicts down to it if it is smaller than what is kept.
    pub fn set_budget(&mut self, budget: usize) {
        self.budget = budget;
        self.evict(budget, false);
    }

    /// Evicts until at most `bytes` are kept, in the order room is made in, and leaves the budget as
    /// it is: for when memory is short for a while.
    pub fn trim(&mut self, bytes: usize) {
        self.evict(bytes, false);
    }

    /// Drops every entry that `keep` says no to. Takes time for each entry.
    pub fn retain(&mut self, mut keep: impl FnMut(&K, &V) -> bool) {
        let leaving = self
            .entries
            .iter()
            .filter(|(_, entry)| !keep(&entry.key, &entry.value))
            .map(|(slot, _)| slot)
            .collect::<Vec<_>>();
        for slot in leaving {
            let entry = self.entries.get(slot).expect("it was just found");
            let list = if entry.in_main {
                &mut self.main
            } else {
                &mut self.probation
            };
            list.remove(entry.node.expect("a kept entry is linked"));
            self.forget(slot);
        }
    }

    /// Drops every entry and forgets what was evicted.
    pub fn clear(&mut self) {
        self.index.clear();
        self.entries.clear();
        self.probation.clear();
        self.main.clear();
        self.ghosts.clear();
        if let Some(order) = &mut self.ghost_order {
            order.clear();
        }
        self.bytes = 0;
        self.probation_bytes = 0;
    }

    #[inline]
    fn find(&self, hash: u64, mut is_match: impl FnMut(&K) -> bool) -> Option<SlotKey> {
        let entries = &self.entries;
        self.index
            .find_by(self.index.hash_of(&hash), |key| {
                key.hash == hash && entries.get(key.slot).is_some_and(|entry| is_match(&entry.key))
            })
            .map(|(key, ())| key.slot)
    }

    /// Counts a use of the entry of `slot`, which puts it in front of the main list.
    fn touch(&mut self, slot: SlotKey) {
        let entry = self.entries.get_mut(slot).expect("the index holds kept entries only");
        let node = entry.node.expect("a kept entry is linked");
        if entry.in_main {
            self.main.move_to_front(node);
        } else {
            self.probation.remove(node);
            entry.node = Some(self.main.push_front(slot));
            entry.in_main = true;
            self.probation_bytes -= entry.cost;
        }
    }

    /// Keeps a new entry, which `cost` says fits the budget, and makes room for it.
    fn keep(&mut self, hash: u64, key: K, value: V, cost: usize, round: u64) {
        let in_main = self.ghosts.remove(&hash);
        let slot = self.entries.insert(PoolEntry {
            key,
            value,
            hash,
            cost,
            round,
            node: None,
            in_main,
        });
        let list = if in_main { &mut self.main } else { &mut self.probation };
        let node = list.push_front(slot);
        self.entries.get_mut(slot).expect("it was just put in").node = Some(node);
        self.index.insert(IndexKey { hash, slot }, ());
        self.bytes += cost;
        if !in_main {
            self.probation_bytes += cost;
        }
        self.evict(self.budget, true);
    }

    /// Evicts until at most `limit` bytes are kept. `spare_newest` is for making room for an entry
    /// that was just put on probation.
    fn evict(&mut self, limit: usize, spare_newest: bool) {
        while self.bytes > limit {
            // The newest entry on probation is not a reason to take from probation: it has had no
            // chance of being used.
            let from_probation = self.main.is_empty()
                || (self.probation_bytes > limit / PROBATION_SHARE && self.probation.len() > usize::from(spare_newest));
            let list = if from_probation {
                &mut self.probation
            } else {
                &mut self.main
            };
            let slot = list.pop_back().expect("there are bytes, so there is an entry to take");
            let entry = self.forget(slot);
            if !entry.in_main {
                self.remember(entry.hash);
            }
        }
    }

    /// Takes the entry of `slot`, which is in no list any more, out of everything else.
    fn forget(&mut self, slot: SlotKey) -> PoolEntry<K, V> {
        let entry = self.entries.remove(slot).expect("a listed entry is kept");
        self.index.remove(&IndexKey { hash: entry.hash, slot });
        self.bytes -= entry.cost;
        if !entry.in_main {
            self.probation_bytes -= entry.cost;
        }
        entry
    }

    fn remember(&mut self, hash: u64) {
        let order = self.ghost_order.get_or_insert_with(|| RingBuffer::new(GHOSTS));
        // A hash that was used and evicted again can be in the order twice, and is then forgotten at
        // the older place. That costs it one pass on probation.
        if let Some(oldest) = order.push_back(hash) {
            self.ghosts.remove(&oldest);
        }
        self.ghosts.insert(hash);
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use super::*;
    use crate::collections::test_support::{Counted, Rng, steps};

    type Pool = CachePool<u32, Rc<u32>>;

    /// What an entry of `get` is charged.
    const UNIT: usize = 100 + Pool::ENTRY_OVERHEAD;

    /// Looks `key` up, making an entry of 100 bytes if it is not there; whether it had to be made.
    fn get(pool: &mut Pool, key: u32) -> bool {
        let mut made = false;
        let hash = pool.hash_of(&key);
        let value = pool.get_or_insert_with(
            hash,
            |kept| *kept == key,
            || {
                made = true;
                (key, Rc::new(key), 100)
            },
        );
        assert_eq!(*value, key, "a lookup gave the value of another key");
        made
    }

    fn holds(pool: &Pool, key: u32) -> bool {
        pool.peek(pool.hash_of(&key), |kept| *kept == key).is_some()
    }

    #[test]
    fn an_entry_is_made_once_and_then_found() {
        let mut pool = Pool::new(10 * UNIT);

        assert!(get(&mut pool, 1));
        assert!(!get(&mut pool, 1));
        assert_eq!((pool.len(), pool.bytes()), (1, UNIT));
        let hash = pool.hash_of(&1);
        let first = Rc::clone(pool.peek(hash, |key| *key == 1).expect("the entry is kept"));
        let again = pool.get_or_insert_with(hash, |key| *key == 1, || unreachable!("it is kept"));
        assert!(Rc::ptr_eq(&first, &again));
    }

    #[test]
    fn the_hash_of_texts_tells_where_each_one_ends() {
        let pool = Pool::new(UNIT);
        let hash = |texts: &[&str]| pool.hash_texts(texts);

        assert_eq!(hash(&["fn main", "rust"]), hash(&["fn main", "rust"]));
        assert_ne!(hash(&["ab", "c"]), hash(&["a", "bc"]));
        assert_ne!(hash(&["ab"]), hash(&["ab", ""]));
        assert_ne!(hash(&["a text"]), hash(&["a texu"]));
        assert_ne!(
            hash(&["a text"]),
            Pool::new(UNIT).hash_texts(&["a text"]),
            "each pool has its own seed"
        );
    }

    #[test]
    fn keys_of_one_hash_are_told_apart() {
        let mut pool = Pool::new(10 * UNIT);

        for key in 0..5 {
            pool.get_or_insert_with(7, |kept| *kept == key, || (key, Rc::new(key), 100));
        }

        assert_eq!(pool.len(), 5);
        for key in 0..5 {
            assert_eq!(pool.peek(7, |kept| *kept == key).map(|value| **value), Some(key));
        }
        assert!(pool.peek(7, |kept| *kept == 9).is_none());
    }

    #[test]
    fn the_least_recently_used_entry_goes_when_the_budget_is_full() {
        let mut pool = Pool::new(2 * UNIT);

        get(&mut pool, 1);
        get(&mut pool, 2);
        get(&mut pool, 3);

        assert!(!holds(&pool, 1));
        assert!(holds(&pool, 2) && holds(&pool, 3));
        assert_eq!(pool.bytes(), 2 * UNIT);
    }

    #[test]
    fn entries_used_again_outlast_a_flood_of_entries_used_once() {
        let mut pool = Pool::new(10 * UNIT);
        for key in 0..6 {
            get(&mut pool, key);
            get(&mut pool, key);
        }

        // As a streaming reply does: every version is looked up once.
        for key in 1000..1200 {
            get(&mut pool, key);
        }

        for key in 0..6 {
            assert!(holds(&pool, key), "entry {key} was pushed out");
        }
        assert!(pool.bytes() <= pool.budget());
    }

    #[test]
    fn a_new_set_takes_over_from_one_that_is_no_longer_used() {
        let mut pool = Pool::new(10 * UNIT);
        // Fill the pool with entries that were each used again, then leave them.
        for key in 0..10 {
            get(&mut pool, key);
            get(&mut pool, key);
        }

        // A set that fits the budget but not the place of the new entries, walked in order.
        let walk = |pool: &mut Pool| (100..107).filter(|key| get(pool, *key)).count();
        walk(&mut pool);
        walk(&mut pool);
        walk(&mut pool);

        assert_eq!(walk(&mut pool), 0, "the new set is still being made again");
        assert!(pool.bytes() <= pool.budget());
    }

    #[test]
    fn an_entry_larger_than_the_budget_is_given_but_not_kept() {
        let mut pool = Pool::new(2 * UNIT);
        get(&mut pool, 1);

        let hash = pool.hash_of(&2);
        let value = pool.get_or_insert_with(hash, |key| *key == 2, || (2, Rc::new(2), 3 * UNIT));

        assert_eq!(*value, 2);
        assert!(!holds(&pool, 2));
        assert!(holds(&pool, 1), "what was there stays");
        assert_eq!(pool.bytes(), UNIT);
    }

    #[test]
    fn entries_of_no_bytes_are_still_bounded() {
        let mut pool: CachePool<u32, ()> = CachePool::new(20 * CachePool::<u32, ()>::ENTRY_OVERHEAD);

        for key in 0..100 {
            pool.get_or_insert_with(pool.hash_of(&key), |kept| *kept == key, || (key, (), 0));
        }

        assert_eq!(pool.len(), 20);
    }

    /// [`get`] as part of the round `round`.
    fn get_in(pool: &mut Pool, round: u64, key: u32) -> bool {
        let mut made = false;
        let hash = pool.hash_of(&key);
        pool.get_or_insert_in_round(
            round,
            hash,
            |kept| *kept == key,
            || {
                made = true;
                (key, Rc::new(key), 100)
            },
        );
        made
    }

    #[test]
    fn looking_an_entry_up_again_in_the_round_that_made_it_is_not_a_use_of_it() {
        let mut pool = Pool::new(10 * UNIT);
        for key in 0..6 {
            get(&mut pool, key);
            get(&mut pool, key);
        }

        // As each key typed does: a new version, which two readers look up.
        for round in 1000..1200 {
            assert!(get_in(&mut pool, round as u64, round));
            assert!(!get_in(&mut pool, round as u64, round));
        }

        for key in 0..6 {
            assert!(holds(&pool, key), "entry {key} was pushed out");
        }
    }

    #[test]
    fn a_use_in_a_later_round_counts() {
        let mut pool = Pool::new(10 * UNIT);
        get_in(&mut pool, 1, 7);
        assert!(!get_in(&mut pool, 2, 7), "it is kept");

        // Entries used once: with its second use, 7 is not one of them.
        for key in 100..130 {
            get(&mut pool, key);
        }

        assert!(holds(&pool, 7));
    }

    #[test]
    fn a_smaller_budget_evicts_down_to_it() {
        let mut pool = Pool::new(10 * UNIT);
        for key in 0..8 {
            get(&mut pool, key);
        }

        pool.set_budget(3 * UNIT);

        assert_eq!((pool.budget(), pool.len(), pool.bytes()), (3 * UNIT, 3, 3 * UNIT));
        assert!((5..8).all(|key| holds(&pool, key)), "the most recent stay");
        get(&mut pool, 20);
        assert_eq!(pool.len(), 3);

        pool.set_budget(5 * UNIT);
        get(&mut pool, 21);
        get(&mut pool, 22);
        assert_eq!(pool.len(), 5, "a larger budget lets it grow");
    }

    #[test]
    fn trimming_evicts_without_changing_the_budget() {
        let mut pool = Pool::new(10 * UNIT);
        for key in 0..3 {
            get(&mut pool, key);
            get(&mut pool, key);
        }
        for key in 3..8 {
            get(&mut pool, key);
        }

        pool.trim(4 * UNIT);
        assert_eq!((pool.budget(), pool.len(), pool.bytes()), (10 * UNIT, 4, 4 * UNIT));
        assert!((0..3).all(|key| holds(&pool, key)), "what was used again goes last");

        pool.trim(0);
        assert_eq!((pool.len(), pool.bytes()), (0, 0));
        assert!(get(&mut pool, 0), "it still keeps what comes after");
        assert!(!get(&mut pool, 0));
    }

    #[test]
    fn retain_takes_out_the_chosen_entries_and_their_bytes() {
        let mut pool = Pool::new(10 * UNIT);
        for key in 0..8 {
            get(&mut pool, key);
        }
        get(&mut pool, 0);
        get(&mut pool, 1);

        pool.retain(|key, value| {
            assert_eq!(*key, **value);
            key % 2 == 0
        });

        assert_eq!((pool.len(), pool.bytes()), (4, 4 * UNIT));
        assert!(holds(&pool, 0) && !holds(&pool, 1));
        assert!(get(&mut pool, 1), "a removed entry is made again");
    }

    #[test]
    fn evicted_and_cleared_values_are_dropped_once() {
        let drops = Rc::new(Cell::new(0));
        let mut pool: CachePool<u32, Rc<Counted>> = CachePool::new(4 * (CachePool::<u32, Rc<Counted>>::ENTRY_OVERHEAD));
        for key in 0..10 {
            pool.get_or_insert_with(
                pool.hash_of(&key),
                |kept| *kept == key,
                || (key, Rc::new(Counted::new(key, &drops)), 0),
            );
        }
        assert_eq!(drops.get(), 6);

        pool.clear();

        assert_eq!(drops.get(), 10);
        assert_eq!((pool.len(), pool.bytes()), (0, 0));
    }

    #[test]
    fn random_use_keeps_the_count_and_the_bytes_right() {
        let mut pool = Pool::new(16 * UNIT);
        let mut random = Rng::new(3);

        for step in 0..steps(20_000) {
            let key = random.below(40) as u32;
            get(&mut pool, key);
            assert!(holds(&pool, key), "the entry just used is kept");
            if step % 701 == 700 {
                pool.retain(|key, _| key % 3 != 0);
            }
            assert!(pool.bytes() <= pool.budget());
            assert_eq!(pool.bytes(), pool.len() * UNIT);
            assert_eq!(pool.len(), (0..40).filter(|key| holds(&pool, *key)).count());
        }
    }
}
