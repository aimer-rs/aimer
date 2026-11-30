//! A short list of an element's children, for the walks that pair two trees by position.
//!
//! Such a walk needs one side as a list it can index. Most elements have a handful of
//! children, so the first eight are kept in an array on the stack and only a longer list
//! spills into a vector. In the unoptimized build this takes a fraction of the calls per
//! child of a general small vector, which counted for a walk that runs once per element.

use std::mem::MaybeUninit;

use super::Element;

/// How many children are kept without allocating.
const INLINE: usize = 8;

/// The children of one element, collected for random access.
pub(crate) struct ChildList<'a> {
    /// The first [`INLINE`] children. Only the slots below `len` hold a child; the rest are
    /// left unwritten, since writing them was most of what it cost to make a list that
    /// most elements fill with one or two.
    inline: [MaybeUninit<&'a dyn Element>; INLINE],
    len: usize,
    /// The children past the first [`INLINE`] ones.
    spill: Vec<&'a dyn Element>,
}

impl<'a> ChildList<'a> {
    /// An empty list.
    #[inline]
    pub(crate) fn new() -> Self {
        Self {
            inline: [const { MaybeUninit::uninit() }; INLINE],
            len: 0,
            spill: Vec::new(),
        }
    }

    /// Adds a child after the ones already there.
    #[inline]
    pub(crate) fn push(&mut self, child: &'a dyn Element) {
        if self.len < INLINE {
            self.inline[self.len].write(child);
        } else {
            self.spill.push(child);
        }
        self.len += 1;
    }

    /// Collects the structural children of `element`, in order.
    pub(crate) fn of(element: &'a dyn Element) -> Self {
        let mut list = Self::new();
        element.structural_children(&mut |child| list.push(child));
        list
    }

    /// How many children there are.
    #[inline]
    pub(crate) fn len(&self) -> usize {
        self.len
    }

    /// Whether there are no children.
    #[inline]
    pub(crate) fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The child at `index`, if there is one.
    #[inline]
    pub(crate) fn get(&self, index: usize) -> Option<&'a dyn Element> {
        if index >= self.len {
            None
        } else if index < INLINE {
            // SAFETY: `push` writes slot `i` before it raises `len` past `i`, for every
            // `i` below `INLINE`, and `index < len` here. A shared reference is `Copy`,
            // so reading the slot leaves nothing behind to drop twice.
            Some(unsafe { self.inline[index].assume_init() })
        } else {
            self.spill.get(index - INLINE).copied()
        }
    }

    /// The children, in order.
    pub(crate) fn iter(&self) -> impl Iterator<Item = &'a dyn Element> + '_ {
        (0..self.len).filter_map(|index| self.get(index))
    }
}
