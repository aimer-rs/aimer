//! Collections over any [`Allocator`](std::alloc::Allocator), written to do little work in an
//! unoptimized build.

mod bit_set;
mod cache_pool;
mod hash_map;
mod hash_set;
mod hash_table;
mod hasher;
mod lru_vec;
mod ring_buffer;
mod sentinel_list;
mod slot_map;
mod vector;

pub use bit_set::{BitSet, Ones};
pub use cache_pool::CachePool;
pub use hash_map::{
    Drain as HashMapDrain, Entry, HashMap, IntoIter as HashMapIntoIter, Iter, IterMut, Keys, OccupiedEntry,
    VacantEntry, Values, ValuesMut,
};
pub use hash_set::{Drain as HashSetDrain, HashSet, IntoIter as HashSetIntoIter};
pub use hasher::{FastBuildHasher, FastHasher};
pub use lru_vec::LruVec;
pub use ring_buffer::{RingBuffer, RingIter};
pub use sentinel_list::{ListIter, NodeId, SentinelList};
pub use slot_map::{SlotIter, SlotIterMut, SlotKey, SlotMap};
pub use vector::{Drain, IntoIter as VectorIntoIter, Vector};

/// What the tests of the collections share: repeatable random numbers and values that count drops.
#[cfg(test)]
mod test_support {
    use std::cell::Cell;
    use std::rc::Rc;

    /// A xorshift generator: the same numbers on every run.
    pub struct Rng(u64);

    impl Rng {
        pub fn new(seed: u64) -> Self {
            Self(seed | 1)
        }

        pub fn below(&mut self, bound: u64) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0 % bound
        }
    }

    /// How many steps a randomized test takes: far fewer under Miri, which is slow.
    pub fn steps(full: usize) -> usize {
        if cfg!(miri) { full / 40 } else { full }
    }

    /// A value that counts, in a counter shared with the test, how often one of its kind is dropped. It
    /// owns heap memory, so that Miri sees a double drop or a leak.
    pub struct Counted {
        pub value: Box<u32>,
        drops: Rc<Cell<usize>>,
    }

    impl Counted {
        pub fn new(value: u32, drops: &Rc<Cell<usize>>) -> Self {
            Self {
                value: Box::new(value),
                drops: Rc::clone(drops),
            }
        }
    }

    impl Clone for Counted {
        fn clone(&self) -> Self {
            Self::new(*self.value, &self.drops)
        }
    }

    impl Drop for Counted {
        fn drop(&mut self) {
            self.drops.set(self.drops.get() + 1);
        }
    }
}
