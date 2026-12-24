//! A growable array over any [`Allocator`].

use std::alloc::{Allocator, Global, Layout, handle_alloc_error};
use std::fmt;
use std::hash::{Hash, Hasher};
use std::marker::PhantomData;
use std::ops::{
    Bound, Deref, DerefMut, Index, IndexMut, Range, RangeBounds, RangeFrom, RangeFull, RangeInclusive, RangeTo,
    RangeToInclusive,
};
use std::ptr::{self, NonNull};

/// A contiguous growable array, like `Vec`, with a short path from each method to the memory it
/// touches: an unoptimized build runs every layer of calls that there is.
///
/// It reads as a slice, so everything a slice can do, it can do. Its buffer comes from `A`, which
/// is the global allocator unless it is given [`Tracked`](crate::Tracked) or an
/// [`Arena`](crate::Arena).
///
/// ```
/// use aimer_alloc::Vector;
///
/// let mut glyphs = Vector::with_capacity(4);
/// glyphs.push(2);
/// glyphs.extend_from_copy_slice(&[3, 1]);
/// glyphs.sort_unstable();
/// assert_eq!(glyphs, [1, 2, 3]);
/// ```
pub struct Vector<T, A: Allocator = Global> {
    /// The buffer, or a dangling address while `capacity` is 0 or `T` has no size.
    ptr: NonNull<T>,
    /// How many values at the start of the buffer are initialized.
    len: usize,
    /// How many values the buffer holds. It is `usize::MAX` for a `T` of no size.
    capacity: usize,
    allocator: A,
    owns: PhantomData<T>,
}

// SAFETY: a vector owns its values and its allocator, and shares them with nothing.
unsafe impl<T: Send, A: Allocator + Send> Send for Vector<T, A> {}
// SAFETY: a shared vector gives out shared access to its values only.
unsafe impl<T: Sync, A: Allocator + Sync> Sync for Vector<T, A> {}

impl<T> Vector<T> {
    /// An empty vector. Nothing is allocated until a value is pushed.
    #[inline]
    pub const fn new() -> Self {
        Self::new_in(Global)
    }

    /// An empty vector with room for `capacity` values.
    #[inline]
    pub fn with_capacity(capacity: usize) -> Self {
        Self::with_capacity_in(capacity, Global)
    }
}

impl<T, A: Allocator> Vector<T, A> {
    /// An empty vector whose buffer will come from `allocator`.
    #[inline]
    pub const fn new_in(allocator: A) -> Self {
        let capacity = if size_of::<T>() == 0 { usize::MAX } else { 0 };
        Self {
            ptr: NonNull::dangling(),
            len: 0,
            capacity,
            allocator,
            owns: PhantomData,
        }
    }

    /// An empty vector with room for `capacity` values from `allocator`.
    ///
    /// # Panics
    ///
    /// If the buffer would be larger than `isize::MAX` bytes.
    #[inline]
    pub fn with_capacity_in(capacity: usize, allocator: A) -> Self {
        let mut vector = Self::new_in(allocator);
        if capacity > vector.capacity {
            vector.reallocate(capacity);
        }
        vector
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

    /// How many values fit before the buffer has to grow.
    #[inline]
    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// The allocator the buffer comes from.
    #[inline]
    pub fn allocator(&self) -> &A {
        &self.allocator
    }

    /// The values as a slice.
    #[inline]
    pub fn as_slice(&self) -> &[T] {
        // SAFETY: the first `len` values are initialized, and `ptr` is aligned and not null.
        unsafe { std::slice::from_raw_parts(self.ptr.as_ptr(), self.len) }
    }

    /// The values as a mutable slice.
    #[inline]
    pub fn as_mut_slice(&mut self) -> &mut [T] {
        // SAFETY: as in `as_slice`, and `self` is borrowed mutably.
        unsafe { std::slice::from_raw_parts_mut(self.ptr.as_ptr(), self.len) }
    }

    /// Adds `value` to the end.
    #[inline]
    pub fn push(&mut self, value: T) {
        if self.len == self.capacity {
            self.grow(1);
        }
        // SAFETY: there is room for one more value past the `len` that are initialized.
        unsafe { self.ptr.as_ptr().add(self.len).write(value) };
        self.len += 1;
    }

    /// Adds `value` to the end without looking whether there is room.
    ///
    /// # Safety
    ///
    /// `len()` must be less than `capacity()`.
    #[inline]
    pub unsafe fn push_unchecked(&mut self, value: T) {
        // SAFETY: the caller has made sure that there is room.
        unsafe { self.ptr.as_ptr().add(self.len).write(value) };
        self.len += 1;
    }

    /// Takes the last value.
    #[inline]
    pub fn pop(&mut self) -> Option<T> {
        if self.len == 0 {
            return None;
        }
        self.len -= 1;
        // SAFETY: the value at the new `len` is initialized and no longer counted as ours.
        Some(unsafe { self.ptr.as_ptr().add(self.len).read() })
    }

    /// Puts `value` at `index`, moving what is there and after it up by one.
    ///
    /// # Panics
    ///
    /// If `index > len()`.
    pub fn insert(&mut self, index: usize, value: T) {
        assert!(
            index <= self.len,
            "insertion index {index} out of bounds of {}",
            self.len
        );
        if self.len == self.capacity {
            self.grow(1);
        }
        // SAFETY: `index..len` is initialized and there is room for one more after it.
        unsafe {
            let at = self.ptr.as_ptr().add(index);
            ptr::copy(at, at.add(1), self.len - index);
            at.write(value);
        }
        self.len += 1;
    }

    /// Takes the value at `index`, moving what is after it down by one.
    ///
    /// # Panics
    ///
    /// If `index >= len()`.
    pub fn remove(&mut self, index: usize) -> T {
        assert!(index < self.len, "removal index {index} out of bounds of {}", self.len);
        // SAFETY: `index` is of an initialized value, which is read once and then written over.
        unsafe {
            let at = self.ptr.as_ptr().add(index);
            let value = at.read();
            ptr::copy(at.add(1), at, self.len - index - 1);
            self.len -= 1;
            value
        }
    }

    /// Takes the value at `index` and puts the last one in its place.
    ///
    /// # Panics
    ///
    /// If `index >= len()`.
    pub fn swap_remove(&mut self, index: usize) -> T {
        assert!(index < self.len, "removal index {index} out of bounds of {}", self.len);
        // SAFETY: both `index` and the last are of initialized values. The one at `index` is read
        // once, and the last is moved over it and no longer counted.
        unsafe {
            let at = self.ptr.as_ptr().add(index);
            let value = at.read();
            self.len -= 1;
            ptr::copy(self.ptr.as_ptr().add(self.len), at, 1);
            value
        }
    }

    /// Drops every value past the first `len`.
    pub fn truncate(&mut self, len: usize) {
        if len >= self.len {
            return;
        }
        let cut = self.len - len;
        // The values are no longer counted before they are dropped, so a drop that panics cannot
        // make one be dropped again.
        self.len = len;
        // SAFETY: the `cut` values from `len` on are initialized and no longer counted.
        unsafe { ptr::drop_in_place(ptr::slice_from_raw_parts_mut(self.ptr.as_ptr().add(len), cut)) };
    }

    /// Drops every value and keeps the buffer.
    #[inline]
    pub fn clear(&mut self) {
        self.truncate(0);
    }

    /// Keeps the values for which `keep` is true, in their order.
    pub fn retain(&mut self, mut keep: impl FnMut(&T) -> bool) {
        let values = self.as_mut_slice();
        let mut kept = 0;
        for at in 0..values.len() {
            // Swapping leaves every value in the vector, so a panic in `keep` loses none.
            if keep(&values[at]) {
                values.swap(kept, at);
                kept += 1;
            }
        }
        self.truncate(kept);
    }

    /// Takes the values of `range` out, moving those after it down when the iterator is dropped.
    ///
    /// Leaking the iterator leaks the values from the start of the range on.
    ///
    /// # Panics
    ///
    /// If the range starts after it ends, or ends past `len()`.
    pub fn drain(&mut self, range: impl RangeBounds<usize>) -> Drain<'_, T, A> {
        Drain::new(self, range)
    }

    /// Makes room for at least `additional` values more.
    #[inline]
    pub fn reserve(&mut self, additional: usize) {
        if additional > self.capacity - self.len {
            self.grow(additional);
        }
    }

    /// Gives back the room that no value is in.
    pub fn shrink_to_fit(&mut self) {
        if size_of::<T>() != 0 && self.capacity > self.len {
            self.reallocate(self.len);
        }
    }

    /// Adds clones of `values` to the end. For values that are `Copy`,
    /// [`extend_from_copy_slice`](Self::extend_from_copy_slice) does it in one copy.
    pub fn extend_from_slice(&mut self, values: &[T])
    where
        T: Clone,
    {
        self.reserve(values.len());
        for value in values {
            // SAFETY: room for all of them was reserved above.
            unsafe { self.push_unchecked(value.clone()) };
        }
    }

    /// Adds `values` to the end.
    #[inline]
    pub fn extend_from_copy_slice(&mut self, values: &[T])
    where
        T: Copy,
    {
        self.reserve(values.len());
        // SAFETY: there is room for them past `len`, and `values` cannot be in this buffer, which is
        // borrowed mutably.
        unsafe { ptr::copy_nonoverlapping(values.as_ptr(), self.ptr.as_ptr().add(self.len), values.len()) };
        self.len += values.len();
    }

    /// Grows to hold at least `additional` values more, at least doubling.
    #[cold]
    #[inline(never)]
    fn grow(&mut self, additional: usize) {
        let needed = self
            .len
            .checked_add(additional)
            .expect("a vector cannot hold more than usize::MAX values");
        // A vector of values with no size holds `usize::MAX` of them, so only an overflow gets here.
        assert!(size_of::<T>() != 0, "a vector cannot hold more than usize::MAX values");
        let least = if size_of::<T>() == 1 {
            8
        } else if size_of::<T>() <= 1024 {
            4
        } else {
            1
        };
        self.reallocate(needed.max(self.capacity * 2).max(least));
    }

    /// Moves the buffer to one of `capacity` values, which is not less than `len`. `T` has a size.
    fn reallocate(&mut self, capacity: usize) {
        let new = Layout::array::<T>(capacity).expect("a buffer is at most isize::MAX bytes");
        // SAFETY: this layout was made when the buffer was allocated.
        let old = unsafe { Layout::from_size_align_unchecked(self.capacity * size_of::<T>(), align_of::<T>()) };
        let block = if new.size() == 0 {
            if old.size() != 0 {
                // SAFETY: the buffer came from `allocator` with this layout, and holds no value.
                unsafe { self.allocator.deallocate(self.ptr.cast(), old) };
            }
            self.ptr = NonNull::dangling();
            self.capacity = 0;
            return;
        } else if old.size() == 0 {
            self.allocator.allocate(new)
        } else if new.size() > old.size() {
            // SAFETY: the buffer came from `allocator` with `old`, and `new` is larger.
            unsafe { self.allocator.grow(self.ptr.cast(), old, new) }
        } else {
            // SAFETY: the buffer came from `allocator` with `old`, and `new` is not larger.
            unsafe { self.allocator.shrink(self.ptr.cast(), old, new) }
        };
        let Ok(block) = block else { handle_alloc_error(new) };
        self.ptr = block.cast();
        self.capacity = capacity;
    }
}

impl<T, A: Allocator> Drop for Vector<T, A> {
    fn drop(&mut self) {
        // Frees the buffer even if dropping a value panics.
        struct Free<'a, T, A: Allocator>(&'a mut Vector<T, A>);
        impl<T, A: Allocator> Drop for Free<'_, T, A> {
            fn drop(&mut self) {
                if size_of::<T>() != 0 && self.0.capacity != 0 {
                    self.0.len = 0;
                    self.0.reallocate(0);
                }
            }
        }
        let free = Free(self);
        let len = free.0.len;
        // SAFETY: the first `len` values are initialized, and are not used again.
        unsafe { ptr::drop_in_place(ptr::slice_from_raw_parts_mut(free.0.ptr.as_ptr(), len)) };
    }
}

// Indexing by a number is written here rather than left to the slice: through `Deref` an
// unoptimized build makes a slice for every index. Once there is an `Index` of its own the
// compiler no longer looks to the slice for ranges, so each kind of range is written out below.
impl<T, A: Allocator> Index<usize> for Vector<T, A> {
    type Output = T;

    #[inline]
    fn index(&self, index: usize) -> &T {
        assert!(index < self.len, "index {index} out of bounds of {}", self.len);
        // SAFETY: `index` is of an initialized value.
        unsafe { &*self.ptr.as_ptr().add(index) }
    }
}

impl<T, A: Allocator> IndexMut<usize> for Vector<T, A> {
    #[inline]
    fn index_mut(&mut self, index: usize) -> &mut T {
        assert!(index < self.len, "index {index} out of bounds of {}", self.len);
        // SAFETY: `index` is of an initialized value, and `self` is borrowed mutably.
        unsafe { &mut *self.ptr.as_ptr().add(index) }
    }
}

macro_rules! index_by_range {
    ($($range:ty),*) => {$(
        impl<T, A: Allocator> Index<$range> for Vector<T, A> {
            type Output = [T];

            #[inline]
            fn index(&self, range: $range) -> &[T] {
                &self.as_slice()[range]
            }
        }

        impl<T, A: Allocator> IndexMut<$range> for Vector<T, A> {
            #[inline]
            fn index_mut(&mut self, range: $range) -> &mut [T] {
                &mut self.as_mut_slice()[range]
            }
        }
    )*};
}

index_by_range!(
    Range<usize>,
    RangeFrom<usize>,
    RangeFull,
    RangeInclusive<usize>,
    RangeTo<usize>,
    RangeToInclusive<usize>
);

impl<T, A: Allocator> Deref for Vector<T, A> {
    type Target = [T];

    #[inline]
    fn deref(&self) -> &[T] {
        self.as_slice()
    }
}

impl<T, A: Allocator> DerefMut for Vector<T, A> {
    #[inline]
    fn deref_mut(&mut self) -> &mut [T] {
        self.as_mut_slice()
    }
}

impl<T, A: Allocator + Default> Default for Vector<T, A> {
    #[inline]
    fn default() -> Self {
        Self::new_in(A::default())
    }
}

impl<T: Clone, A: Allocator + Clone> Clone for Vector<T, A> {
    fn clone(&self) -> Self {
        let mut copy = Self::with_capacity_in(self.len, self.allocator.clone());
        copy.extend_from_slice(self);
        copy
    }
}

impl<T: fmt::Debug, A: Allocator> fmt::Debug for Vector<T, A> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.as_slice().fmt(formatter)
    }
}

impl<T: PartialEq, A: Allocator, B: Allocator> PartialEq<Vector<T, B>> for Vector<T, A> {
    fn eq(&self, other: &Vector<T, B>) -> bool {
        self.as_slice() == other.as_slice()
    }
}

impl<T: Eq, A: Allocator> Eq for Vector<T, A> {}

impl<T: PartialEq, A: Allocator, const N: usize> PartialEq<[T; N]> for Vector<T, A> {
    fn eq(&self, other: &[T; N]) -> bool {
        self.as_slice() == other
    }
}

impl<T: PartialEq, A: Allocator> PartialEq<[T]> for Vector<T, A> {
    fn eq(&self, other: &[T]) -> bool {
        self.as_slice() == other
    }
}

impl<T: Hash, A: Allocator> Hash for Vector<T, A> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.as_slice().hash(state);
    }
}

impl<T, A: Allocator> Extend<T> for Vector<T, A> {
    fn extend<I: IntoIterator<Item = T>>(&mut self, values: I) {
        let values = values.into_iter();
        self.reserve(values.size_hint().0);
        for value in values {
            self.push(value);
        }
    }
}

impl<T> FromIterator<T> for Vector<T> {
    fn from_iter<I: IntoIterator<Item = T>>(values: I) -> Self {
        let mut vector = Self::new();
        vector.extend(values);
        vector
    }
}

impl<T, const N: usize> From<[T; N]> for Vector<T> {
    fn from(values: [T; N]) -> Self {
        values.into_iter().collect()
    }
}

impl<'a, T, A: Allocator> IntoIterator for &'a Vector<T, A> {
    type Item = &'a T;
    type IntoIter = std::slice::Iter<'a, T>;

    #[inline]
    fn into_iter(self) -> Self::IntoIter {
        self.as_slice().iter()
    }
}

impl<'a, T, A: Allocator> IntoIterator for &'a mut Vector<T, A> {
    type Item = &'a mut T;
    type IntoIter = std::slice::IterMut<'a, T>;

    #[inline]
    fn into_iter(self) -> Self::IntoIter {
        self.as_mut_slice().iter_mut()
    }
}

/// The values of a [`Vector`], by value. Made by `into_iter`.
pub struct IntoIter<T, A: Allocator> {
    /// The vector the values were in, with a length of 0: it frees the buffer and drops no value.
    buffer: Vector<T, A>,
    /// The values `front..back` are the ones not taken yet.
    front: usize,
    back: usize,
}

impl<T, A: Allocator> IntoIterator for Vector<T, A> {
    type Item = T;
    type IntoIter = IntoIter<T, A>;

    fn into_iter(mut self) -> IntoIter<T, A> {
        let back = self.len;
        self.len = 0;
        IntoIter {
            buffer: self,
            front: 0,
            back,
        }
    }
}

impl<T, A: Allocator> Iterator for IntoIter<T, A> {
    type Item = T;

    #[inline]
    fn next(&mut self) -> Option<T> {
        if self.front == self.back {
            return None;
        }
        // SAFETY: the value at `front` is initialized, and is passed over once read.
        let value = unsafe { self.buffer.ptr.as_ptr().add(self.front).read() };
        self.front += 1;
        Some(value)
    }

    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        let len = self.back - self.front;
        (len, Some(len))
    }
}

impl<T, A: Allocator> DoubleEndedIterator for IntoIter<T, A> {
    #[inline]
    fn next_back(&mut self) -> Option<T> {
        if self.front == self.back {
            return None;
        }
        self.back -= 1;
        // SAFETY: the value at the new `back` is initialized, and is passed over once read.
        Some(unsafe { self.buffer.ptr.as_ptr().add(self.back).read() })
    }
}

impl<T, A: Allocator> ExactSizeIterator for IntoIter<T, A> {}

impl<T, A: Allocator> Drop for IntoIter<T, A> {
    fn drop(&mut self) {
        let (front, len) = (self.front, self.back - self.front);
        self.front = self.back;
        // SAFETY: the values `front..back` are initialized and were not taken. `buffer` is dropped
        // after this, even if a drop panics.
        unsafe { ptr::drop_in_place(ptr::slice_from_raw_parts_mut(self.buffer.ptr.as_ptr().add(front), len)) };
    }
}

/// The values of a range of a [`Vector`], by value. Made by [`Vector::drain`].
pub struct Drain<'a, T, A: Allocator> {
    /// Its length is the start of the range while this lives, so a leaked `Drain` leaks and no more.
    vector: &'a mut Vector<T, A>,
    /// The values `front..back` are the ones of the range not taken yet.
    front: usize,
    back: usize,
    /// Where the range ended, and how many values were after it.
    tail: usize,
    tail_len: usize,
}

impl<'a, T, A: Allocator> Drain<'a, T, A> {
    fn new(vector: &'a mut Vector<T, A>, range: impl RangeBounds<usize>) -> Self {
        let len = vector.len;
        let start = match range.start_bound() {
            Bound::Included(&start) => start,
            Bound::Excluded(&start) => start.checked_add(1).expect("a range out of bounds"),
            Bound::Unbounded => 0,
        };
        let end = match range.end_bound() {
            Bound::Included(&end) => end.checked_add(1).expect("a range out of bounds"),
            Bound::Excluded(&end) => end,
            Bound::Unbounded => len,
        };
        assert!(
            start <= end && end <= len,
            "drain range {start}..{end} out of bounds of {len}"
        );
        vector.len = start;
        Self {
            vector,
            front: start,
            back: end,
            tail: end,
            tail_len: len - end,
        }
    }
}

impl<T, A: Allocator> Iterator for Drain<'_, T, A> {
    type Item = T;

    #[inline]
    fn next(&mut self) -> Option<T> {
        if self.front == self.back {
            return None;
        }
        // SAFETY: the value at `front` is initialized, and is passed over once read.
        let value = unsafe { self.vector.ptr.as_ptr().add(self.front).read() };
        self.front += 1;
        Some(value)
    }

    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        let len = self.back - self.front;
        (len, Some(len))
    }
}

impl<T, A: Allocator> DoubleEndedIterator for Drain<'_, T, A> {
    #[inline]
    fn next_back(&mut self) -> Option<T> {
        if self.front == self.back {
            return None;
        }
        self.back -= 1;
        // SAFETY: the value at the new `back` is initialized, and is passed over once read.
        Some(unsafe { self.vector.ptr.as_ptr().add(self.back).read() })
    }
}

impl<T, A: Allocator> ExactSizeIterator for Drain<'_, T, A> {}

impl<T, A: Allocator> Drop for Drain<'_, T, A> {
    fn drop(&mut self) {
        // Moves the tail down even if dropping a value of the range panics.
        struct Close<'a, 'b, T, A: Allocator>(&'b mut Drain<'a, T, A>);
        impl<T, A: Allocator> Drop for Close<'_, '_, T, A> {
            fn drop(&mut self) {
                let drain = &mut *self.0;
                let start = drain.vector.len;
                // SAFETY: the tail is initialized, and `start` is not past where it begins.
                unsafe {
                    let buffer = drain.vector.ptr.as_ptr();
                    ptr::copy(buffer.add(drain.tail), buffer.add(start), drain.tail_len);
                }
                drain.vector.len = start + drain.tail_len;
            }
        }
        let close = Close(self);
        let (front, len) = (close.0.front, close.0.back - close.0.front);
        close.0.front = close.0.back;
        // SAFETY: the values `front..back` are initialized and were not taken.
        unsafe {
            ptr::drop_in_place(ptr::slice_from_raw_parts_mut(
                close.0.vector.ptr.as_ptr().add(front),
                len,
            ))
        };
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::rc::Rc;

    use super::*;
    use crate::collections::test_support::{Counted, Rng, steps};
    use crate::{Arena, Tracked, memory_tag, usage};

    fn counted(n: u32, drops: &Rc<Cell<usize>>) -> Vector<Counted> {
        (0..n).map(|value| Counted::new(value, drops)).collect()
    }

    fn values(vector: &Vector<Counted>) -> Vec<u32> {
        vector.iter().map(|counted| *counted.value).collect()
    }

    #[test]
    fn it_behaves_like_vec_under_random_operations() {
        let mut rng = Rng::new(1);
        let (mut mine, mut model) = (Vector::<u32>::new(), Vec::<u32>::new());
        for step in 0..steps(20_000) as u32 {
            let at = |rng: &mut Rng, len: usize| rng.below(len as u64 + 1) as usize;
            match rng.below(10) {
                0..=2 => {
                    mine.push(step);
                    model.push(step);
                }
                3 => assert_eq!(mine.pop(), model.pop()),
                4 => {
                    let index = at(&mut rng, model.len());
                    mine.insert(index, step);
                    model.insert(index, step);
                }
                5 if !model.is_empty() => {
                    let index = at(&mut rng, model.len() - 1);
                    assert_eq!(mine.remove(index), model.remove(index));
                }
                6 if !model.is_empty() => {
                    let index = at(&mut rng, model.len() - 1);
                    assert_eq!(mine.swap_remove(index), model.swap_remove(index));
                }
                7 => {
                    let end = at(&mut rng, model.len());
                    let start = at(&mut rng, end);
                    assert!(mine.drain(start..end).eq(model.drain(start..end)));
                }
                8 => {
                    mine.extend_from_slice(&[step, step + 1]);
                    mine.extend_from_copy_slice(&[step + 2]);
                    model.extend_from_slice(&[step, step + 1, step + 2]);
                }
                _ => {
                    if rng.below(20) == 0 {
                        mine.retain(|value| value % 3 != 0);
                        model.retain(|value| value % 3 != 0);
                        mine.shrink_to_fit();
                        let keep = at(&mut rng, model.len());
                        mine.truncate(keep);
                        model.truncate(keep);
                    }
                }
            }
            assert_eq!(mine.len(), model.len());
            assert!(mine.capacity() >= mine.len());
        }
        assert_eq!(mine.as_slice(), model.as_slice());
    }

    #[test]
    fn an_empty_vector_allocates_nothing() {
        memory_tag! { Mine = "vector empty"; }
        let vector: Vector<u64, Tracked<Mine>> = Vector::new_in(Tracked::new());
        assert_eq!((vector.len(), vector.capacity(), vector.is_empty()), (0, 0, true));
        assert_eq!(usage::<Mine>().blocks, 0);
    }

    #[test]
    fn its_buffer_is_counted_and_given_back() {
        memory_tag! { Mine = "vector counted"; }
        let mut vector: Vector<u64, Tracked<Mine>> = Vector::with_capacity_in(8, Tracked::new());
        assert_eq!(usage::<Mine>().bytes, 64);
        vector.extend(0..100);
        assert_eq!(usage::<Mine>().bytes, vector.capacity() * 8);
        vector.truncate(2);
        vector.shrink_to_fit();
        assert_eq!(usage::<Mine>().bytes, 16);
        vector.clear();
        vector.shrink_to_fit();
        assert_eq!((usage::<Mine>().bytes, usage::<Mine>().blocks), (0, 0));
        vector.push(1);
        drop(vector);
        assert_eq!(usage::<Mine>().blocks, 0);
    }

    #[test]
    fn it_lives_in_an_arena() {
        let arena: Arena = Arena::new(4096);
        let mut vector = Vector::new_in(arena.clone());
        vector.extend(0..64u32);
        let copy = vector.clone();
        drop(vector);
        assert!(copy.iter().copied().eq(0..64));
    }

    #[test]
    fn every_element_is_dropped_exactly_once() {
        let drops = Rc::new(Cell::new(0));
        let mut vector = counted(10, &drops);
        drop(vector.pop());
        drop(vector.remove(0));
        assert_eq!(drops.get(), 2);
        vector.truncate(5);
        assert_eq!(drops.get(), 5);
        vector.retain(|counted| *counted.value != 3);
        assert_eq!((drops.get(), values(&vector)), (6, vec![1, 2, 4, 5]));
        let copy = vector.clone();
        drop(vector);
        drop(copy);
        assert_eq!(drops.get(), 14);
    }

    #[test]
    fn a_dropped_drain_removes_the_whole_range() {
        let drops = Rc::new(Cell::new(0));
        let mut vector = counted(8, &drops);
        let mut drain = vector.drain(2..6);
        assert_eq!(drain.next().map(|counted| *counted.value), Some(2));
        assert_eq!(drain.next_back().map(|counted| *counted.value), Some(5));
        assert_eq!(drain.len(), 2);
        drop(drain);
        assert_eq!((drops.get(), values(&vector)), (4, vec![0, 1, 6, 7]));
    }

    #[test]
    fn a_forgotten_drain_leaks_but_leaves_the_front() {
        let mut vector: Vector<u32> = (0..8).collect();
        std::mem::forget(vector.drain(2..6));
        assert_eq!(vector.as_slice(), [0, 1]);
    }

    #[test]
    fn a_partly_consumed_into_iter_drops_the_rest() {
        let drops = Rc::new(Cell::new(0));
        let mut iter = counted(6, &drops).into_iter();
        assert_eq!(iter.len(), 6);
        let first = iter.next().expect("six elements");
        let last = iter.next_back().expect("six elements");
        assert_eq!((*first.value, *last.value, iter.len()), (0, 5, 4));
        drop(iter);
        assert_eq!(drops.get(), 4);
        drop((first, last));
        assert_eq!(drops.get(), 6);
    }

    #[test]
    fn a_panicking_predicate_loses_no_element() {
        let drops = Rc::new(Cell::new(0));
        let mut vector = counted(6, &drops);
        let result = catch_unwind(AssertUnwindSafe(|| {
            vector.retain(|counted| {
                assert!(*counted.value != 3, "stop");
                *counted.value % 2 == 0
            })
        }));
        assert!(result.is_err());
        assert_eq!(vector.len(), 6);
        drop(vector);
        assert_eq!(drops.get(), 6);
    }

    #[test]
    fn values_of_no_size_never_allocate() {
        let mut vector = Vector::new();
        for _ in 0..100 {
            vector.push(());
        }
        assert_eq!((vector.len(), vector.capacity()), (100, usize::MAX));
        assert_eq!(vector.drain(10..20).count(), 10);
        assert_eq!(vector.into_iter().count(), 90);
    }

    #[test]
    #[should_panic(expected = "out of bounds")]
    fn inserting_past_the_end_panics() {
        Vector::<u8>::new().insert(1, 0);
    }

    #[test]
    #[should_panic(expected = "out of bounds")]
    fn removing_past_the_end_panics() {
        Vector::<u8>::new().remove(0);
    }

    #[test]
    #[should_panic(expected = "out of bounds")]
    fn indexing_past_the_end_panics_even_with_room_to_spare() {
        let mut vector = Vector::with_capacity(8);
        vector.push(1u8);
        let _ = vector[1];
    }

    #[test]
    fn values_that_need_a_wide_alignment_keep_it() {
        #[derive(Clone, Copy)]
        #[repr(align(64))]
        struct Wide(u8);
        let mut vector = Vector::new();
        let mut map = crate::HashMap::new();
        for n in 0..40u8 {
            vector.push(Wide(n));
            map.insert(n, Wide(n));
        }
        vector[3] = Wide(99);
        assert_eq!((vector[3].0, vector.as_ptr().addr() % 64), (99, 0));
        assert!((0..40u8).all(|n| (&raw const map[&n]).addr() % 64 == 0 && map[&n].0 == n));
    }

    #[test]
    #[should_panic(expected = "out of bounds")]
    fn draining_past_the_end_panics() {
        Vector::<u8>::new().drain(0..1);
    }

    #[test]
    fn it_compares_formats_and_converts_like_a_slice() {
        let vector = Vector::from([1, 2, 3]);
        assert_eq!(vector, [1, 2, 3]);
        assert_eq!(vector, vector.clone());
        assert_eq!(format!("{vector:?}"), "[1, 2, 3]");
        assert_eq!((&vector).into_iter().sum::<i32>(), 6);
        assert_eq!(vector[1..], [2, 3]);
    }

    #[test]
    fn every_kind_of_range_indexes_it() {
        let mut vector = Vector::from([1, 2, 3, 4]);
        assert_eq!(vector[1..3], [2, 3]);
        assert_eq!(vector[..2], [1, 2]);
        assert_eq!(vector[..=2], [1, 2, 3]);
        assert_eq!(vector[2..=3], [3, 4]);
        assert_eq!(vector[..], [1, 2, 3, 4]);
        vector[2..].fill(0);
        vector[0] += 10;
        let last = vector.len() - 1;
        vector[last] = 7;
        assert_eq!(vector, [11, 2, 0, 7]);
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

    /// `std`'s name for copying a slice onto the end, so that both can be asked the same way.
    trait ExtendCopy {
        fn extend_copy(&mut self, values: &[[f32; 8]]);
    }

    impl ExtendCopy for Vector<[f32; 8]> {
        fn extend_copy(&mut self, values: &[[f32; 8]]) {
            self.extend_from_copy_slice(values);
        }
    }

    impl ExtendCopy for Vec<[f32; 8]> {
        fn extend_copy(&mut self, values: &[[f32; 8]]) {
            self.extend_from_slice(values);
        }
    }

    /// A timing harness, to run by itself in the debug build:
    /// `cargo test -p aimer_alloc vector_timing -- --ignored --nocapture`.
    #[test]
    #[ignore = "a timing harness: run by itself, in the debug build"]
    // Indexing is one of the things timed.
    #[allow(clippy::needless_range_loop)]
    fn vector_timing() {
        use std::hint::black_box;

        const N: usize = 200_000;
        let (mut mine, mut theirs) = (Vector::<[f32; 8]>::with_capacity(N), Vec::<[f32; 8]>::with_capacity(N));
        macro_rules! compare {
            ($label:literal, $values:ident, $body:expr) => {{
                let a = best(N, || {
                    let $values = &mut mine;
                    $body
                });
                let b = best(N, || {
                    let $values = &mut theirs;
                    $body
                });
                println!("{:<28} Vector {a:7.2} ns   Vec {b:7.2} ns", $label);
            }};
        }
        compare!("push (32 bytes, reserved)", values, {
            values.clear();
            for n in 0..N {
                values.push(black_box([n as f32; 8]));
            }
        });
        compare!("index and read", values, {
            let mut sum = 0.0;
            for n in 0..N {
                sum += values[n][0];
            }
            black_box(sum);
        });
        compare!("iterate", values, {
            let mut sum = 0.0;
            for value in values.iter() {
                sum += value[0];
            }
            black_box(sum);
        });
        compare!("extend_from_slice of 16", values, {
            let chunk = [[1.0f32; 8]; 16];
            values.clear();
            for _ in 0..N / 16 {
                values.extend_from_slice(black_box(&chunk));
            }
        });
        compare!("extend_from_copy_slice of 16", values, {
            let chunk = [[1.0f32; 8]; 16];
            values.clear();
            for _ in 0..N / 16 {
                values.extend_copy(black_box(&chunk));
            }
        });
        compare!("pop", values, {
            while let Some(value) = values.pop() {
                black_box(value);
            }
            for n in 0..N {
                values.push([n as f32; 8]);
            }
        });
    }
}
