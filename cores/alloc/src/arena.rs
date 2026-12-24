//! Blocks cut from large chunks, which are given back together.

use std::alloc::{AllocError, Allocator, Layout};
use std::cell::{Cell, RefCell};
use std::ptr::NonNull;
use std::rc::Rc;

use crate::{ArenaMemory, Tracked};

/// An allocator that cuts blocks from chunks and frees the chunks together, when the last of its
/// handles is dropped.
///
/// A handle is cheap to clone, and clones are the same arena. Each container holds one, so the
/// memory lives as long as anything that is in it. Freeing a block gives nothing back unless it is
/// the latest one, so an arena suits blocks that are made together and dropped together, and not
/// ones that come and go for as long as it lives. It belongs to one thread.
///
/// ```
/// use aimer_alloc::Arena;
///
/// let arena: Arena = Arena::new(4096);
/// let mut line = Vec::new_in(arena.clone());
/// line.extend_from_slice(b"let x = 1;");
/// assert!(arena.committed_bytes() >= 4096);
/// ```
pub struct Arena<A: Allocator = Tracked<ArenaMemory>> {
    inner: Rc<Inner<A>>,
}

/// What the handles of an arena share.
struct Inner<A: Allocator> {
    backing: A,
    chunk_bytes: usize,
    /// Every chunk, to be freed with the arena.
    chunks: RefCell<Vec<(NonNull<u8>, Layout)>>,
    /// The chunk that blocks are cut from now: where it starts, how long it is, and how much of it
    /// is given out. It is of no length before the first chunk.
    start: Cell<*mut u8>,
    len: Cell<usize>,
    used: Cell<usize>,
}

impl<A: Allocator> Inner<A> {
    /// Takes a chunk of `layout` from the backing allocator and keeps it.
    fn chunk(&self, layout: Layout) -> Result<NonNull<u8>, AllocError> {
        let mut chunks = self.chunks.try_borrow_mut().map_err(|_| AllocError)?;
        // Room to remember the chunk first, so that it cannot be lost, and nothing here panics.
        chunks.try_reserve(1).map_err(|_| AllocError)?;
        let chunk = self.backing.allocate(layout)?.cast::<u8>();
        chunks.push((chunk, layout));
        Ok(chunk)
    }

    /// Where `ptr` begins in the chunk in use, if the block of `size` bytes at it is the latest one
    /// that was cut from it.
    fn latest(&self, ptr: NonNull<u8>, size: usize) -> Option<usize> {
        let offset = ptr.addr().get().checked_sub(self.start.get().addr())?;
        (offset < self.len.get() && offset + size == self.used.get()).then_some(offset)
    }

    /// Cuts a block of `layout` from the chunk in use, if it fits.
    fn cut(&self, layout: Layout) -> Option<NonNull<u8>> {
        let start = self.start.get();
        let free = start.addr().checked_add(self.used.get())?;
        let offset = free.checked_next_multiple_of(layout.align())? - start.addr();
        let end = offset.checked_add(layout.size())?;
        if end > self.len.get() {
            return None;
        }
        self.used.set(end);
        // SAFETY: `offset..end` is within the chunk of `len` bytes that `start` is the beginning of.
        NonNull::new(unsafe { start.add(offset) })
    }
}

impl<A: Allocator> Drop for Inner<A> {
    fn drop(&mut self) {
        for (chunk, layout) in self.chunks.get_mut().drain(..) {
            // SAFETY: the chunk was allocated by `backing` with this layout, and is freed once. No
            // handle is left, so no block cut from it is in use.
            unsafe { self.backing.deallocate(chunk, layout) };
        }
    }
}

impl Arena {
    /// An arena whose chunks of `chunk_bytes` bytes are counted under [`ArenaMemory`].
    pub fn new(chunk_bytes: usize) -> Self {
        Self::over(chunk_bytes, Tracked::new())
    }
}

impl<A: Allocator> Arena<A> {
    /// The least alignment of a chunk, which suits most blocks without leaving a gap before them.
    const CHUNK_ALIGN: usize = 16;

    /// An arena whose chunks of `chunk_bytes` bytes come from `backing`. Nothing is allocated until a
    /// block is asked for. A block larger than a chunk is given a chunk of its own.
    pub fn over(chunk_bytes: usize, backing: A) -> Self {
        Self {
            inner: Rc::new(Inner {
                backing,
                chunk_bytes,
                chunks: RefCell::new(Vec::new()),
                start: Cell::new(std::ptr::null_mut()),
                len: Cell::new(0),
                used: Cell::new(0),
            }),
        }
    }

    /// The bytes of the chunks the arena holds.
    pub fn committed_bytes(&self) -> usize {
        self.inner.chunks.borrow().iter().map(|(_, layout)| layout.size()).sum()
    }
}

impl<A: Allocator> Clone for Arena<A> {
    fn clone(&self) -> Self {
        Self {
            inner: Rc::clone(&self.inner),
        }
    }
}

// SAFETY: a block is a part of a chunk that no other live block is: `cut` gives out only what is past
// `used`, and `used` goes back only over the latest block, when that one is freed or made smaller. The
// chunks are freed when the last handle is dropped, and not before, so a block stays valid as long
// as a handle lives, and moving or cloning a handle moves no chunk. No method unwinds: a chunk that
// cannot be had or remembered is an `AllocError`.
unsafe impl<A: Allocator> Allocator for Arena<A> {
    fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
        let inner = &*self.inner;
        let block = if layout.size() == 0 {
            // No memory is needed, only an address that is aligned and not null.
            NonNull::new(std::ptr::without_provenance_mut(layout.align())).ok_or(AllocError)?
        } else if let Some(block) = inner.cut(layout) {
            block
        } else {
            let align = layout.align().max(Self::CHUNK_ALIGN);
            if layout.size() > inner.chunk_bytes {
                inner.chunk(Layout::from_size_align(layout.size(), align).map_err(|_| AllocError)?)?
            } else {
                let chunk = Layout::from_size_align(inner.chunk_bytes, align).map_err(|_| AllocError)?;
                inner.start.set(inner.chunk(chunk)?.as_ptr());
                inner.len.set(inner.chunk_bytes);
                inner.used.set(0);
                inner.cut(layout).ok_or(AllocError)?
            }
        };
        Ok(NonNull::slice_from_raw_parts(block, layout.size()))
    }

    unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) {
        // Only the latest block can be given out again; the others go with their chunk.
        if let Some(offset) = self.inner.latest(ptr, layout.size()) {
            self.inner.used.set(offset);
        }
    }

    unsafe fn grow(&self, ptr: NonNull<u8>, old: Layout, new: Layout) -> Result<NonNull<[u8]>, AllocError> {
        let inner = &*self.inner;
        if ptr.addr().get().is_multiple_of(new.align())
            && let Some(offset) = inner.latest(ptr, old.size())
            && let Some(end) = offset.checked_add(new.size())
            && end <= inner.len.get()
        {
            inner.used.set(end);
            return Ok(NonNull::slice_from_raw_parts(ptr, new.size()));
        }
        let block = self.allocate(new)?;
        // SAFETY: the old block holds `old.size()` bytes, the new one at least as many, and they are
        // different blocks, which do not overlap.
        unsafe {
            std::ptr::copy_nonoverlapping(ptr.as_ptr(), block.cast::<u8>().as_ptr(), old.size());
            self.deallocate(ptr, old);
        }
        Ok(block)
    }

    unsafe fn grow_zeroed(&self, ptr: NonNull<u8>, old: Layout, new: Layout) -> Result<NonNull<[u8]>, AllocError> {
        // SAFETY: the caller keeps the contract of `grow_zeroed`, which is that of `grow`.
        let block = unsafe { self.grow(ptr, old, new)? };
        // SAFETY: the block is `new.size()` bytes long, of which the first `old.size()` are kept.
        unsafe {
            block
                .cast::<u8>()
                .add(old.size())
                .write_bytes(0, new.size() - old.size())
        };
        Ok(block)
    }

    unsafe fn shrink(&self, ptr: NonNull<u8>, old: Layout, new: Layout) -> Result<NonNull<[u8]>, AllocError> {
        if ptr.addr().get().is_multiple_of(new.align()) {
            if let Some(offset) = self.inner.latest(ptr, old.size()) {
                self.inner.used.set(offset + new.size());
            }
            return Ok(NonNull::slice_from_raw_parts(ptr, new.size()));
        }
        let block = self.allocate(new)?;
        // SAFETY: both blocks hold at least `new.size()` bytes and do not overlap.
        unsafe {
            std::ptr::copy_nonoverlapping(ptr.as_ptr(), block.cast::<u8>().as_ptr(), new.size());
            self.deallocate(ptr, old);
        }
        Ok(block)
    }
}

#[cfg(test)]
mod tests;
