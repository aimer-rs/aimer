//! The storage of the hash map: an open addressed table that probes linearly.
//!
//! One allocation holds the slots, the hash of each slot's entry, and a control byte for each slot:
//! 0 when it is empty, otherwise `0x80` and seven bits of the hash. A search reads the control bytes
//! eight at a time, as one `u64`.
//!
//! Every slot from the one an entry's hash names (its *home*) up to the entry is full. A search can
//! therefore stop at the first empty slot, and removal keeps this true by moving later entries back,
//! so no slot is ever marked as deleted and a map whose keys come and go does not fill up with them.

use std::alloc::{Allocator, Layout, handle_alloc_error};
use std::marker::PhantomData;
use std::ptr::{self, NonNull};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

/// How many control bytes are read at a time.
const GROUP: usize = 8;
const EMPTY: u8 = 0;
/// The high bit of every byte of a group: set in a control byte exactly when its slot is full.
const HIGH: u64 = 0x8080_8080_8080_8080;
const LOW: u64 = 0x0101_0101_0101_0101;

/// The control bytes of a table with no slots, so that a search of one needs no check of its own.
/// It is never written: a table grows before its first entry, and `clear` returns early.
static NO_SLOTS: [u8; GROUP] = [EMPTY; GROUP];

/// The golden ratio as a fraction of 2⁶⁴: multiplying by it sets numbers that follow one another
/// as far apart as they can be.
const GOLDEN: u64 = 0x9E37_79B9_7F4A_7C15;
/// The multiplier of the second round: another odd constant with well spread bits.
const SECOND: u64 = 0xD6E8_FEB8_6659_FD93;

/// A different number for each table.
///
/// Slots are in the order of the homes, so a table walked from the start gives its keys in the order
/// of their hashes. A smaller table that spread them the same way would receive all of them in one
/// part of itself, and every insertion would walk the run they make: filling one map from another
/// would take quadratic time. With a seed of its own, each table has an order of its own.
fn new_seed() -> u64 {
    static NEXT: AtomicUsize = AtomicUsize::new(1);
    (NEXT.fetch_add(1, Relaxed) as u64).wrapping_mul(GOLDEN)
}

pub(crate) struct Table<E, A: Allocator> {
    slots: NonNull<E>,
    hashes: NonNull<u32>,
    ctrl: NonNull<u8>,
    /// The number of slots less one, or 0 when there are none. It is never 0 otherwise.
    mask: usize,
    /// How far a hash is shifted down to name a slot.
    shift: u32,
    /// What this table mixes into every hash.
    seed: u64,
    len: usize,
    /// How many entries can be added before the table has to grow.
    growth_left: usize,
    allocator: A,
    owns: PhantomData<E>,
}

// SAFETY: a table owns its entries and its allocator, and shares them with nothing.
unsafe impl<E: Send, A: Allocator + Send> Send for Table<E, A> {}
// SAFETY: a shared table gives out shared access to its entries only.
unsafe impl<E: Sync, A: Allocator + Sync> Sync for Table<E, A> {}

/// How many entries a table of `buckets` slots holds at most: three quarters, so that there is
/// always an empty slot to end a search.
#[inline]
fn most(buckets: usize) -> usize {
    buckets / 4 * 3
}

/// The slots needed to hold `entries` without growing.
pub(super) fn buckets_for(entries: usize) -> usize {
    if entries == 0 {
        return 0;
    }
    entries
        .checked_mul(4)
        .map(|four| four.div_ceil(3))
        .and_then(usize::checked_next_power_of_two)
        .expect("a hash table cannot be that large")
        .max(GROUP)
}

/// The layout of a table of `buckets` slots, and where its hashes and control bytes begin.
fn layout<E>(buckets: usize) -> (Layout, usize, usize) {
    const TOO_LARGE: &str = "a hash table is at most isize::MAX bytes";
    let slots = Layout::array::<E>(buckets).expect(TOO_LARGE);
    let (with_hashes, hashes_at) = slots
        .extend(Layout::array::<u32>(buckets).expect(TOO_LARGE))
        .expect(TOO_LARGE);
    let ctrl = Layout::array::<u8>(buckets + GROUP).expect(TOO_LARGE);
    let (all, ctrl_at) = with_hashes.extend(ctrl).expect(TOO_LARGE);
    (all, hashes_at, ctrl_at)
}

impl<E, A: Allocator> Table<E, A> {
    pub(super) fn new_in(allocator: A) -> Self {
        Self {
            slots: NonNull::dangling(),
            hashes: NonNull::dangling(),
            // SAFETY: the address of a static is not null. Nothing writes through it.
            ctrl: unsafe { NonNull::new_unchecked(NO_SLOTS.as_ptr().cast_mut()) },
            mask: 0,
            shift: 31,
            seed: new_seed(),
            len: 0,
            growth_left: 0,
            allocator,
            owns: PhantomData,
        }
    }

    pub(super) fn with_capacity_in(entries: usize, allocator: A) -> Self {
        let mut table = Self::new_in(allocator);
        if entries != 0 {
            table.resize(buckets_for(entries));
        }
        table
    }

    /// Spreads the hash a hasher gave over the 32 bits this table keeps. The home comes from the
    /// high bits and the control byte from the low ones, so a hasher that leaves a number as it is
    /// still spreads.
    ///
    /// Each round folds the high half down and multiplies. One round is not enough: for a hasher
    /// that changes nothing, the order of one table's homes then survives into another's.
    #[inline]
    pub(super) fn spread(&self, hash: u64) -> u32 {
        let hash = hash ^ self.seed;
        let once = (hash ^ (hash >> 32)).wrapping_mul(GOLDEN);
        ((once ^ (once >> 32)).wrapping_mul(SECOND) >> 32) as u32
    }

    #[inline]
    pub(super) fn len(&self) -> usize {
        self.len
    }

    #[inline]
    pub(super) fn capacity(&self) -> usize {
        self.len + self.growth_left
    }

    #[inline]
    pub(super) fn buckets(&self) -> usize {
        if self.mask == 0 { 0 } else { self.mask + 1 }
    }

    #[inline]
    pub(super) fn allocator(&self) -> &A {
        &self.allocator
    }

    #[inline]
    pub(super) fn slots(&self) -> *mut E {
        self.slots.as_ptr()
    }

    #[inline]
    pub(super) fn ctrl(&self) -> *const u8 {
        self.ctrl.as_ptr()
    }

    /// The entry at `index`.
    ///
    /// # Safety
    ///
    /// The slot at `index` must be full.
    #[inline]
    pub(super) unsafe fn entry(&self, index: usize) -> &E {
        // SAFETY: a full slot holds an entry.
        unsafe { &*self.slots.as_ptr().add(index) }
    }

    /// As [`entry`](Self::entry), mutably.
    ///
    /// # Safety
    ///
    /// The slot at `index` must be full.
    #[inline]
    pub(super) unsafe fn entry_mut(&mut self, index: usize) -> &mut E {
        // SAFETY: a full slot holds an entry, and `self` is borrowed mutably.
        unsafe { &mut *self.slots.as_ptr().add(index) }
    }

    /// Looks for the entry of `hash` that `matches`: `Ok` with its slot, or `Err` with the empty
    /// slot the search ended at, which is where such an entry would go. A table with no slots gives
    /// `Err(0)`, which is not a slot.
    #[inline]
    pub(super) fn probe(&self, hash: u32, mut matches: impl FnMut(&E) -> bool) -> Result<usize, usize> {
        let tags = u64::from((hash as u8) | 0x80) * LOW;
        let mask = self.mask;
        let ctrl = self.ctrl.as_ptr();
        let mut at = (hash >> self.shift) as usize & mask;
        loop {
            // SAFETY: `at` is at most `mask`, and there are `GROUP` control bytes past the last
            // slot (or `NO_SLOTS` is `GROUP` long and `at` is 0).
            let group = u64::from_le(unsafe { ctrl.add(at).cast::<u64>().read_unaligned() });
            // The bytes of `group` equal to the tag, and now and then another full one after such
            // a byte, which the comparisons below turn down. An empty byte is never among them.
            let equal = group ^ tags;
            let mut found = equal.wrapping_sub(LOW) & !equal & HIGH;
            while found != 0 {
                let index = (at + (found.trailing_zeros() / 8) as usize) & mask;
                // SAFETY: a byte with its high bit set is that of a full slot.
                if unsafe { *self.hashes.as_ptr().add(index) == hash && matches(&*self.slots.as_ptr().add(index)) } {
                    return Ok(index);
                }
                found &= found - 1;
            }
            let empty = !group & HIGH;
            if empty != 0 {
                return Err((at + (empty.trailing_zeros() / 8) as usize) & mask);
            }
            at = (at + GROUP) & mask;
        }
    }

    /// The slot a new entry of `hash` goes to. The table must have slots.
    #[inline]
    fn first_empty(&self, hash: u32) -> usize {
        let mask = self.mask;
        let mut at = (hash >> self.shift) as usize & mask;
        loop {
            // SAFETY: as in `probe`.
            let group = u64::from_le(unsafe { self.ctrl.as_ptr().add(at).cast::<u64>().read_unaligned() });
            let empty = !group & HIGH;
            if empty != 0 {
                return (at + (empty.trailing_zeros() / 8) as usize) & mask;
            }
            at = (at + GROUP) & mask;
        }
    }

    /// Writes a control byte, and its copy past the last slot, which lets a group that starts near
    /// the end be read in one piece.
    ///
    /// # Safety
    ///
    /// The table must have slots, and `index` must be one of them.
    #[inline]
    unsafe fn set_ctrl(&mut self, index: usize, byte: u8) {
        // SAFETY: there are `buckets + GROUP` control bytes.
        unsafe {
            *self.ctrl.as_ptr().add(index) = byte;
            if index < GROUP {
                *self.ctrl.as_ptr().add(self.mask + 1 + index) = byte;
            }
        }
    }

    /// Adds `entry`, of `hash`, which the caller knows is not in the table, and returns its slot.
    /// `end` is the slot that [`probe`](Self::probe) ended at.
    #[inline]
    pub(super) fn add(&mut self, hash: u32, end: usize, entry: E) -> usize {
        let index = if self.growth_left == 0 {
            self.grow();
            self.first_empty(hash)
        } else {
            end
        };
        // SAFETY: there was room, so the table has slots, and `index` is an empty one: either the
        // one the search ended at, with nothing added since, or the one found after growing.
        unsafe {
            self.set_ctrl(index, (hash as u8) | 0x80);
            *self.hashes.as_ptr().add(index) = hash;
            self.slots.as_ptr().add(index).write(entry);
        }
        self.len += 1;
        self.growth_left -= 1;
        index
    }

    /// The slot [`add`](Self::add) would be given for a new entry of `hash`.
    #[inline]
    pub(super) fn end_for(&self, hash: u32) -> usize {
        // With no room, `add` grows and finds the slot itself, and there may be no slots to search.
        if self.growth_left == 0 {
            0
        } else {
            self.first_empty(hash)
        }
    }

    /// Takes the entry at `index` out, moving back the entries after it that may move.
    ///
    /// # Safety
    ///
    /// The slot at `index` must be full.
    pub(super) unsafe fn remove(&mut self, index: usize) -> E {
        let mask = self.mask;
        // SAFETY: the slot is full. It is a hole from here until it is written or marked empty.
        let entry = unsafe { self.slots.as_ptr().add(index).read() };
        let mut hole = index;
        let mut at = index;
        loop {
            at = (at + 1) & mask;
            // SAFETY: `at` and `hole` are slots of the table.
            unsafe {
                let byte = *self.ctrl.as_ptr().add(at);
                if byte == EMPTY {
                    break;
                }
                let hash = *self.hashes.as_ptr().add(at);
                let home = (hash >> self.shift) as usize;
                // It may move to the hole if the hole is not before its home.
                if (at.wrapping_sub(home) & mask) >= (at.wrapping_sub(hole) & mask) {
                    self.set_ctrl(hole, byte);
                    *self.hashes.as_ptr().add(hole) = hash;
                    ptr::copy_nonoverlapping(self.slots.as_ptr().add(at), self.slots.as_ptr().add(hole), 1);
                    hole = at;
                }
            }
        }
        // SAFETY: `hole` is a slot of the table.
        unsafe { self.set_ctrl(hole, EMPTY) };
        self.len -= 1;
        self.growth_left += 1;
        entry
    }

    /// How many slots past its home an entry is, on average.
    #[cfg(test)]
    pub(super) fn mean_displacement(&self) -> f64 {
        let mut total = 0;
        for index in 0..self.buckets() {
            // SAFETY: there is a control byte for each slot.
            if unsafe { *self.ctrl.as_ptr().add(index) } != EMPTY {
                // SAFETY: there is a hash for each slot, and this one is full.
                let home = (unsafe { *self.hashes.as_ptr().add(index) } >> self.shift) as usize;
                total += index.wrapping_sub(home) & self.mask;
            }
        }
        total as f64 / self.len.max(1) as f64
    }

    /// Takes the entry at `index` and moves nothing. Searches are wrong afterwards: only for a
    /// table that is being taken apart.
    ///
    /// # Safety
    ///
    /// The slot at `index` must be full.
    #[inline]
    pub(super) unsafe fn take(&mut self, index: usize) -> E {
        // SAFETY: the slot is full, and is marked empty so that it is not read or dropped again.
        unsafe {
            self.set_ctrl(index, EMPTY);
            self.len -= 1;
            self.slots.as_ptr().add(index).read()
        }
    }

    /// Doubles the slots.
    #[cold]
    #[inline(never)]
    fn grow(&mut self) {
        self.resize((self.buckets() * 2).max(GROUP));
    }

    /// Makes room for `additional` entries more.
    pub(super) fn reserve(&mut self, additional: usize) {
        if additional > self.growth_left {
            let entries = self
                .len
                .checked_add(additional)
                .expect("a hash table cannot be that large");
            self.resize(buckets_for(entries));
        }
    }

    /// Moves the entries to a table of `buckets` slots: a power of two, at least `GROUP`, that holds
    /// them. Their hashes are kept, so no key is hashed again and no code of the caller's runs.
    fn resize(&mut self, buckets: usize) {
        assert!(buckets <= 1 << 31, "a hash table cannot be that large");
        let (new, hashes_at, ctrl_at) = layout::<E>(buckets);
        let Ok(block) = self.allocator.allocate(new) else {
            handle_alloc_error(new)
        };
        let block = block.cast::<u8>();
        let (old_slots, old_hashes, old_ctrl, old_buckets) = (self.slots, self.hashes, self.ctrl, self.buckets());
        // SAFETY: the offsets are those of the layout the block was allocated with.
        unsafe {
            self.slots = block.cast();
            self.hashes = block.add(hashes_at).cast();
            self.ctrl = block.add(ctrl_at);
            self.ctrl.as_ptr().write_bytes(EMPTY, buckets + GROUP);
        }
        self.mask = buckets - 1;
        self.shift = 32 - buckets.trailing_zeros();
        self.growth_left = most(buckets) - self.len;
        for index in 0..old_buckets {
            // SAFETY: `index` is a slot of the old table, which is read only here and then freed.
            // Each of its entries is moved to an empty slot of the new one.
            unsafe {
                let byte = *old_ctrl.as_ptr().add(index);
                if byte != EMPTY {
                    let hash = *old_hashes.as_ptr().add(index);
                    let to = self.first_empty(hash);
                    self.set_ctrl(to, byte);
                    *self.hashes.as_ptr().add(to) = hash;
                    ptr::copy_nonoverlapping(old_slots.as_ptr().add(index), self.slots.as_ptr().add(to), 1);
                }
            }
        }
        if old_buckets != 0 {
            // SAFETY: the old block came from `allocator` with this layout, and starts with its slots.
            unsafe { self.allocator.deallocate(old_slots.cast(), layout::<E>(old_buckets).0) };
        }
    }

    /// Marks every slot empty and drops nothing: for a table whose entries have been taken.
    pub(super) fn reset(&mut self) {
        let buckets = self.buckets();
        if buckets == 0 {
            return;
        }
        // SAFETY: a table with slots has `buckets + GROUP` control bytes.
        unsafe { self.ctrl.as_ptr().write_bytes(EMPTY, buckets + GROUP) };
        self.len = 0;
        self.growth_left = most(buckets);
    }

    /// Drops every entry and keeps the slots.
    pub(super) fn clear(&mut self) {
        if self.len == 0 {
            return;
        }
        // Marks every slot empty even if dropping an entry panics, which leaks the rest.
        struct Reset<'a, E, A: Allocator>(&'a mut Table<E, A>);
        impl<E, A: Allocator> Drop for Reset<'_, E, A> {
            fn drop(&mut self) {
                let table = &mut *self.0;
                // SAFETY: a table that had entries has `buckets + GROUP` control bytes.
                unsafe { table.ctrl.as_ptr().write_bytes(EMPTY, table.mask + 1 + GROUP) };
                table.len = 0;
                table.growth_left = most(table.mask + 1);
            }
        }
        let reset = Reset(self);
        if std::mem::needs_drop::<E>() {
            let mut full = FullSlots::of(&*reset.0);
            // SAFETY: the table is alive and no control byte changes before the walk ends. Each full
            // slot is dropped once, and is marked empty before anything reads it again.
            unsafe {
                while let Some(index) = full.next() {
                    ptr::drop_in_place(reset.0.slots.as_ptr().add(index));
                }
            }
        }
    }
}

impl<E: Clone, A: Allocator + Clone> Clone for Table<E, A> {
    fn clone(&self) -> Self {
        let mut copy = Self::new_in(self.allocator.clone());
        copy.seed = self.seed;
        if self.len == 0 {
            return copy;
        }
        copy.resize(self.buckets());
        let mut full = FullSlots::of(self);
        // SAFETY: `self` is borrowed, so it is alive and unchanged.
        while let Some(index) = unsafe { full.next() } {
            // SAFETY: both tables have the same slots, so an entry has the same one in each. The slot
            // is marked full only after the clone is in it, so a panic drops no empty slot.
            unsafe {
                copy.slots.as_ptr().add(index).write(self.entry(index).clone());
                *copy.hashes.as_ptr().add(index) = *self.hashes.as_ptr().add(index);
                copy.set_ctrl(index, *self.ctrl.as_ptr().add(index));
            }
            copy.len += 1;
            copy.growth_left -= 1;
        }
        copy
    }
}

impl<E, A: Allocator> Drop for Table<E, A> {
    fn drop(&mut self) {
        self.clear();
        let buckets = self.buckets();
        if buckets != 0 {
            // SAFETY: the block came from `allocator` with this layout, and no entry is left in it.
            unsafe { self.allocator.deallocate(self.slots.cast(), layout::<E>(buckets).0) };
        }
    }
}

impl<K, V, A: Allocator> Table<(K, V), A> {
    /// Keeps the entries for which `keep` is true.
    pub(super) fn retain(&mut self, mut keep: impl FnMut(&K, &mut V) -> bool) {
        if self.len == 0 {
            return;
        }
        let mask = self.mask;
        // Removal moves entries back, never past an empty slot. Walking from an empty slot, an entry
        // therefore only moves to where the walk is or has yet to go, and none is asked about twice.
        let start = self.first_empty(0);
        let mut walked = 0;
        while walked <= mask {
            let at = (start + walked) & mask;
            // SAFETY: as in `probe`: a whole group can be read from any slot.
            let mut found = u64::from_le(unsafe { self.ctrl.as_ptr().add(at).cast::<u64>().read_unaligned() }) & HIGH;
            while found != 0 {
                let byte = found.trailing_zeros() / 8;
                let index = (at + byte as usize) & mask;
                // SAFETY: a byte with its high bit set is that of a full slot.
                let entry = unsafe { &mut *self.slots.as_ptr().add(index) };
                if keep(&entry.0, &mut entry.1) {
                    found &= found - 1;
                } else {
                    // SAFETY: the slot is still full. The entry is dropped after the table is whole.
                    drop(unsafe { self.remove(index) });
                    // Entries after it may have moved back: read the group again, from this byte on.
                    // SAFETY: as above.
                    let group = u64::from_le(unsafe { self.ctrl.as_ptr().add(at).cast::<u64>().read_unaligned() });
                    found = group & HIGH & (u64::MAX << (byte * 8));
                }
            }
            walked += GROUP;
        }
    }
}

/// Walks the full slots of a table, a group of control bytes at a time.
#[derive(Clone)]
pub(crate) struct FullSlots {
    ctrl: *const u8,
    /// The first slot of the next group to read.
    next: usize,
    /// The full slots of the group before `next` that are not visited, as the high bits of its bytes.
    found: u64,
    /// How many full slots are not visited.
    left: usize,
}

impl FullSlots {
    /// The walk borrows nothing: whoever holds it keeps the table alive and does not move entries.
    pub(super) fn of<E, A: Allocator>(table: &Table<E, A>) -> Self {
        Self {
            ctrl: table.ctrl(),
            next: 0,
            found: 0,
            left: table.len(),
        }
    }

    #[inline]
    pub(super) fn left(&self) -> usize {
        self.left
    }

    /// The next full slot.
    ///
    /// # Safety
    ///
    /// The table must be alive, and no slot not yet visited may have changed.
    #[inline]
    pub(super) unsafe fn next(&mut self) -> Option<usize> {
        if self.left == 0 {
            return None;
        }
        while self.found == 0 {
            // SAFETY: a full slot is left, so the next group starts at a slot; the number of slots
            // is a multiple of `GROUP`.
            let group = u64::from_le(unsafe { self.ctrl.add(self.next).cast::<u64>().read_unaligned() });
            self.found = group & HIGH;
            self.next += GROUP;
        }
        let index = self.next - GROUP + (self.found.trailing_zeros() / 8) as usize;
        self.found &= self.found - 1;
        self.left -= 1;
        Some(index)
    }
}
