//! Counting what is allocated, by tag.

use std::alloc::{AllocError, Allocator, Global, Layout};
use std::marker::PhantomData;
use std::mem::ManuallyDrop;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

/// The live memory counted under one tag.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Usage {
    /// The bytes asked for by the blocks that are allocated now.
    pub bytes: usize,
    /// How many blocks are allocated now.
    pub blocks: usize,
    /// The most `bytes` has been.
    pub peak_bytes: usize,
}

/// The running totals of one tag. Every tag has one of its own, for all threads.
#[derive(Debug)]
pub struct Counters {
    bytes: AtomicUsize,
    blocks: AtomicUsize,
    peak: AtomicUsize,
}

impl Counters {
    /// Totals of nothing.
    pub const fn new() -> Self {
        Self {
            bytes: AtomicUsize::new(0),
            blocks: AtomicUsize::new(0),
            peak: AtomicUsize::new(0),
        }
    }

    /// The totals as they are now. Each is read on its own, so while other threads allocate they may
    /// be of slightly different moments.
    pub fn usage(&self) -> Usage {
        Usage {
            bytes: self.bytes.load(Relaxed),
            blocks: self.blocks.load(Relaxed),
            peak_bytes: self.peak.load(Relaxed),
        }
    }

    /// Notes that a block of `old` bytes is now one of `new` bytes. A size of 0 is no block, so this
    /// counts an allocation (from 0), a deallocation (to 0) and a change of size alike.
    fn moved(&self, old: usize, new: usize) {
        if new >= old {
            let now = self.bytes.fetch_add(new - old, Relaxed) + (new - old);
            self.peak.fetch_max(now, Relaxed);
        } else {
            self.bytes.fetch_sub(old - new, Relaxed);
        }
        match (old, new) {
            (0, 1..) => {
                self.blocks.fetch_add(1, Relaxed);
            }
            (1.., 0) => {
                self.blocks.fetch_sub(1, Relaxed);
            }
            _ => {}
        }
    }
}

impl Default for Counters {
    fn default() -> Self {
        Self::new()
    }
}

/// A name that allocations are counted under. Declare one with [`memory_tag!`](crate::memory_tag).
pub trait MemoryTag: 'static {
    /// What the tag is called in a report.
    const NAME: &'static str;

    /// The totals of this tag: the same ones each time.
    fn counters() -> &'static Counters;
}

/// Declares a [`MemoryTag`] with totals of its own.
///
/// ```
/// use aimer_alloc::{memory_tag, track, usage};
///
/// memory_tag! {
///     /// The rows of a table.
///     pub RowMemory = "rows";
/// }
///
/// let rows = track::<u32, RowMemory>(vec![1, 2, 3]);
/// assert_eq!(usage::<RowMemory>().bytes, rows.capacity() * size_of::<u32>());
/// ```
#[macro_export]
macro_rules! memory_tag {
    ($(#[$meta:meta])* $vis:vis $name:ident = $label:literal;) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, Default)]
        $vis struct $name;

        impl $crate::MemoryTag for $name {
            const NAME: &'static str = $label;

            fn counters() -> &'static $crate::Counters {
                static COUNTERS: $crate::Counters = $crate::Counters::new();
                &COUNTERS
            }
        }
    };
}

/// What is counted under the tag `T` now.
pub fn usage<T: MemoryTag>() -> Usage {
    T::counters().usage()
}

/// An allocator that counts, under the tag `T`, what it hands out from the allocator `A`.
///
/// It costs a few relaxed atomic operations for each allocation, and no memory: no header is put on
/// a block, as a block is only ever freed through an allocator of the same tag.
pub struct Tracked<T: MemoryTag, A: Allocator = Global> {
    inner: A,
    tag: PhantomData<fn() -> T>,
}

impl<T: MemoryTag> Tracked<T> {
    /// Counts what comes from the global allocator.
    pub const fn new() -> Self {
        Self {
            inner: Global,
            tag: PhantomData,
        }
    }
}

impl<T: MemoryTag, A: Allocator> Tracked<T, A> {
    /// Counts what comes from `inner`.
    pub const fn over(inner: A) -> Self {
        Self {
            inner,
            tag: PhantomData,
        }
    }
}

impl<T: MemoryTag, A: Allocator + Default> Default for Tracked<T, A> {
    fn default() -> Self {
        Self::over(A::default())
    }
}

impl<T: MemoryTag, A: Allocator + Clone> Clone for Tracked<T, A> {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
            tag: PhantomData,
        }
    }
}

impl<T: MemoryTag, A: Allocator + Copy> Copy for Tracked<T, A> {}

impl<T: MemoryTag, A: Allocator> std::fmt::Debug for Tracked<T, A> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_tuple("Tracked").field(&T::NAME).finish()
    }
}

// SAFETY: every block comes from `inner`, is handed on unchanged and is given back to `inner` with
// the layout it was asked for with, so `inner` keeps the contract. Counting only touches atomics:
// it does not unwind and does not touch the block. A clone clones `inner`, so clones are equivalent
// exactly where those of `inner` are.
unsafe impl<T: MemoryTag, A: Allocator> Allocator for Tracked<T, A> {
    fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
        let block = self.inner.allocate(layout)?;
        T::counters().moved(0, layout.size());
        Ok(block)
    }

    fn allocate_zeroed(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
        let block = self.inner.allocate_zeroed(layout)?;
        T::counters().moved(0, layout.size());
        Ok(block)
    }

    unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) {
        // SAFETY: the caller's `ptr` and `layout` are those of a block that came from `inner`.
        unsafe { self.inner.deallocate(ptr, layout) };
        T::counters().moved(layout.size(), 0);
    }

    unsafe fn grow(&self, ptr: NonNull<u8>, old: Layout, new: Layout) -> Result<NonNull<[u8]>, AllocError> {
        // SAFETY: the caller keeps the contract of `grow` for a block of `inner`.
        let block = unsafe { self.inner.grow(ptr, old, new)? };
        T::counters().moved(old.size(), new.size());
        Ok(block)
    }

    unsafe fn grow_zeroed(&self, ptr: NonNull<u8>, old: Layout, new: Layout) -> Result<NonNull<[u8]>, AllocError> {
        // SAFETY: the caller keeps the contract of `grow_zeroed` for a block of `inner`.
        let block = unsafe { self.inner.grow_zeroed(ptr, old, new)? };
        T::counters().moved(old.size(), new.size());
        Ok(block)
    }

    unsafe fn shrink(&self, ptr: NonNull<u8>, old: Layout, new: Layout) -> Result<NonNull<[u8]>, AllocError> {
        // SAFETY: the caller keeps the contract of `shrink` for a block of `inner`.
        let block = unsafe { self.inner.shrink(ptr, old, new)? };
        T::counters().moved(old.size(), new.size());
        Ok(block)
    }
}

/// A `Vec` whose buffer is counted under the tag `T`.
pub type TrackedVec<V, T> = Vec<V, Tracked<T>>;

/// A `Box` that is counted under the tag `T`.
pub type TrackedBox<V, T> = Box<V, Tracked<T>>;

/// Makes `vec` one that is counted under `T`, keeping its buffer: nothing is copied or allocated.
pub fn track<V, T: MemoryTag>(vec: Vec<V>) -> TrackedVec<V, T> {
    let mut vec = ManuallyDrop::new(vec);
    let (buffer, len, capacity) = (vec.as_mut_ptr(), vec.len(), vec.capacity());
    // A vector of zero-sized values has no buffer, whatever its capacity says.
    if size_of::<V>() != 0 {
        T::counters().moved(0, capacity * size_of::<V>());
    }
    // SAFETY: the parts are those of a vector that is not dropped. Its buffer came from `Global`, and
    // `Tracked<T>` hands every block to `Global` unchanged, so it can free and resize this one.
    unsafe { Vec::from_raw_parts_in(buffer, len, capacity, Tracked::new()) }
}

/// Takes `vec` out of the count of `T` and makes it a plain `Vec`, keeping its buffer: nothing is
/// copied or allocated.
pub fn release<V, T: MemoryTag>(vec: TrackedVec<V, T>) -> Vec<V> {
    let mut vec = ManuallyDrop::new(vec);
    let (buffer, len, capacity) = (vec.as_mut_ptr(), vec.len(), vec.capacity());
    if size_of::<V>() != 0 {
        T::counters().moved(capacity * size_of::<V>(), 0);
    }
    // SAFETY: the parts are those of a vector that is not dropped. `Tracked<T>` took its buffer from
    // `Global`, which is the allocator of a plain `Vec`.
    unsafe { Vec::from_raw_parts(buffer, len, capacity) }
}

/// `collect` for a [`TrackedVec`], which the standard library only does for a plain `Vec`.
pub trait CollectTracked: Iterator + Sized {
    /// Collects into a vector that is counted under `T`.
    fn collect_tracked<T: MemoryTag>(self) -> TrackedVec<Self::Item, T> {
        track(self.collect())
    }
}

impl<I: Iterator> CollectTracked for I {}

#[cfg(test)]
mod tests;
