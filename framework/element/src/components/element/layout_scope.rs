//! Which measurements a replaced subtree retires.
//!
//! Every cached measurement used to be keyed by the [element-tree
//! generation](super::element_tree_generation), so replacing one generated
//! subtree — one row's `setState` — retired the measurement of every element in
//! the window, and the next pass measured the whole tree again.
//!
//! A replacement only changes what its ancestors measured. During a rebuild
//! pass started from a window root with [`rebuild_layout_root`], each ancestor
//! of a replaced subtree is on the stack of `ElementNode::rebuild_if_dirty`
//! calls that reached it, so the replacement raises a flag instead of a global
//! generation, and each ancestor clears its own measurements as the pass
//! returns through it (see
//! [`LayoutElement::invalidate_own_layout`](crate::LayoutElement::invalidate_own_layout)).
//! An ancestor that is a [relayout
//! boundary](crate::LayoutElement::is_relayout_boundary) sizes itself without
//! its descendants, so the flag stops there and everything above it keeps what
//! it measured.
//!
//! Caches that opt into this ([`LayoutCache::scoped`](crate::LayoutCache::scoped))
//! key on [`layout_tree_generation`] instead, which still advances for every
//! change no ancestor chain can describe: an unscoped tree change, or a
//! replacement made outside a layout-root pass (while drawing, or under a
//! traversal whose root may have measuring ancestors of its own).

use std::cell::Cell;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use super::{DRAW_DEPTH, DirtySource, REBUILD_PATH, REBUILD_TRAVERSAL_DEPTH};
use crate::components::context::BuildContext;
use crate::components::element::Element;

/// Advances whenever a tree change retires every scoped measurement.
static LAYOUT_TREE_GENERATION: AtomicU64 = AtomicU64::new(0);

/// Advances with every layout invalidation that retires every measurement;
/// see [`layout_reset_generation`].
static LAYOUT_RESET_GENERATION: AtomicU64 = AtomicU64::new(0);

/// Advances with every layout change no single subtree describes; see
/// [`unplaced_layout_generation`].
static LAYOUT_UNPLACED_GENERATION: AtomicU64 = AtomicU64::new(0);

aimer_tls::thread_local! {
    /// Set by a replacement the ancestor chain on the stack will retire; read
    /// and reset by each `ElementNode` as the rebuild pass returns through it.
    static LAYOUT_CHANGED_BELOW: Cell<bool> = const { Cell::new(false) };
    /// Non-zero while a pass started by [`rebuild_layout_root`] runs.
    static LAYOUT_ROOT_DEPTH: Cell<usize> = const { Cell::new(0) };
}

/// Returns the generation scoped layout caches are keyed by.
///
/// It advances with every change of the element tree that the ancestors of the
/// change cannot retire themselves. A subtree replaced during a
/// [`rebuild_layout_root`] pass does not advance it: the elements on the path
/// to the replacement drop their own measurements instead.
#[inline]
pub fn layout_tree_generation() -> u64 {
    LAYOUT_TREE_GENERATION.load(Ordering::Acquire)
}

/// Returns a generation that advances with every layout change a render
/// synchronization cannot attribute to one subtree.
///
/// It advances with every [reset](layout_reset_generation), and when the owner
/// of a [`LayoutMark`] resizes outside a rebuild pass, where nothing locates
/// it. A change confined to one subtree leaves it alone, even one that
/// advances the [layout tree generation](layout_tree_generation): a
/// replacement is logged as the subtree it replaced, a visited mark as its
/// owner changed in place
/// ([`notify_subtree_changed_in_place`](super::notify_subtree_changed_in_place)),
/// and a synchronization that finds such a subtree's root moved continues from
/// its parent.
#[doc(hidden)]
#[inline]
pub fn unplaced_layout_generation() -> u64 {
    LAYOUT_UNPLACED_GENERATION.load(Ordering::Acquire)
}

#[inline]
fn advance_unplaced_layout_generation() {
    LAYOUT_UNPLACED_GENERATION
        .try_update(Ordering::Release, Ordering::Relaxed, |generation| {
            generation.checked_add(1)
        })
        .expect("exhausted all unplaced layout generations");
}

/// Returns the layout tree generation a measurement taken now may be stored
/// under.
///
/// A measurement taken while a layout-root pass is rebuilding is provisional:
/// it may describe a subtree that is about to be committed, whose elements then
/// take over the state of the ones they replace — a decoded picture, a scroll
/// position — and with it a different size. Nothing on the unwind reaches
/// those elements, because they are below the replacement, not above it. Such
/// a measurement is stored under a generation no pass ever reaches, so it is
/// used for nothing but the pass that took it.
///
/// Stores into scoped caches use this; reads compare with
/// [`layout_tree_generation`].
#[doc(hidden)]
#[inline]
pub fn layout_tree_generation_to_store() -> u64 {
    if LAYOUT_ROOT_DEPTH.with(Cell::get) > 0 && REBUILD_TRAVERSAL_DEPTH.with(Cell::get) > 0 {
        u64::MAX
    } else {
        layout_tree_generation()
    }
}

/// Returns the generation scoped layout caches key their layout inputs by.
///
/// It advances with every invalidation that retires every measurement — a
/// window resize, [`notify_layout_changed`](super::notify_layout_changed) —
/// and not when one element's own size changes through a [`LayoutMark`]: the
/// elements above it retire what they measured themselves.
/// [`layout_invalidation_generation`](super::layout_invalidation_generation)
/// advances for both.
#[doc(hidden)]
#[inline]
pub fn layout_reset_generation() -> u64 {
    LAYOUT_RESET_GENERATION.load(Ordering::Acquire)
}

#[inline]
pub(super) fn advance_layout_reset_generation() {
    LAYOUT_RESET_GENERATION
        .try_update(Ordering::Release, Ordering::Relaxed, |generation| {
            generation.checked_add(1)
        })
        .expect("exhausted all layout reset generations");
    advance_unplaced_layout_generation();
}

#[inline]
pub(super) fn advance_layout_tree_generation() {
    LAYOUT_TREE_GENERATION
        .try_update(Ordering::Release, Ordering::Relaxed, |generation| {
            generation.checked_add(1)
        })
        .expect("exhausted all layout tree generations");
}

/// Records that a subtree was replaced, retiring the measurements that
/// described it.
///
/// Inside a layout-root rebuild pass the replacement is below the innermost
/// element on the rebuild path, and every ancestor up to the root is on the
/// stack, so raising the flag is enough. Anywhere else no chain is known to
/// reach every element that measured the subtree, and the global generation
/// moves.
#[inline]
pub(super) fn note_layout_subtree_replaced() {
    let covered = LAYOUT_ROOT_DEPTH.with(Cell::get) > 0
        && DRAW_DEPTH.with(Cell::get) == 0
        && REBUILD_PATH.with(|path| !path.borrow().is_empty());
    if covered {
        LAYOUT_CHANGED_BELOW.with(|changed| changed.set(true));
    } else {
        advance_layout_tree_generation();
    }
}

/// Opens one element's share of the unwind: the flag raised by whatever was
/// below an earlier sibling must not be charged to this element.
///
/// Returns the flag as it was, for [`end_layout_scope`].
#[inline]
pub(super) fn begin_layout_scope() -> bool {
    LAYOUT_CHANGED_BELOW.with(|changed| changed.replace(false))
}

/// Closes one element's share of the unwind started by [`begin_layout_scope`].
///
/// When something below `element` was replaced, `element` drops its own
/// measurements, and the flag goes on to its parent unless `element` is a
/// relayout boundary, whose size does not depend on what changed.
#[inline]
pub(super) fn end_layout_scope(outer: bool, element: &dyn Element) {
    let changed = LAYOUT_CHANGED_BELOW.with(Cell::get);
    if changed {
        element.invalidate_own_layout();
    }
    let propagate = changed && !element.is_relayout_boundary();
    LAYOUT_CHANGED_BELOW.with(|flag| flag.set(outer || propagate));
}

struct LayoutRootGuard {
    outer: bool,
}

impl Drop for LayoutRootGuard {
    fn drop(&mut self) {
        LAYOUT_ROOT_DEPTH.with(|depth| depth.set(depth.get() - 1));
        // Whatever reached the root has been handled by the root itself.
        LAYOUT_CHANGED_BELOW.with(|changed| changed.set(self.outer));
    }
}

/// Rebuilds the dirty part of the tree under `root`, a window root that no
/// element measures.
///
/// A subtree replaced during this pass retires only the measurements of the
/// elements between `root` and the replacement, up to the nearest [relayout
/// boundary](crate::LayoutElement::is_relayout_boundary), instead of every
/// measurement in the window. Calling `root.rebuild_if_dirty` directly is
/// always correct as well, but any replacement then retires every scoped
/// measurement.
///
/// `root` must not be measured by an element outside it: its ancestors, if it
/// has any, would not learn that its size changed.
pub fn rebuild_layout_root(root: &dyn Element, ctx: &BuildContext) {
    LAYOUT_ROOT_DEPTH.with(|depth| depth.set(depth.get() + 1));
    let guard = LayoutRootGuard {
        outer: begin_layout_scope(),
    };
    root.rebuild_if_dirty(ctx);
    // A root that is not an erased node has no `ElementNode` to retire its own
    // measurements on the way back; one that is has already done so.
    if LAYOUT_CHANGED_BELOW.with(Cell::get) {
        root.invalidate_own_layout();
    }
    drop(guard);
}

/// Retires what the ancestors of one element measured when that element's own
/// size changes without anything being rebuilt.
///
/// An element that sizes itself from runtime state — a panel the user drags
/// wider — used to call [`notify_layout_changed`](super::notify_layout_changed),
/// which retires every measurement in every window. An element that owns a
/// mark calls [`mark`](LayoutMark::mark) instead, and
/// [`visit`](LayoutMark::visit) from its `rebuild_if_dirty`: the mark makes the
/// next rebuild pass reach the element, and the visit retires the measurements
/// of the elements between it and the root, up to the nearest [relayout
/// boundary](crate::LayoutElement::is_relayout_boundary), exactly as a subtree
/// replaced there would.
///
/// The owner must not itself be a relayout boundary: the change is its own
/// size, which its parent measured.
///
/// Outside a [`rebuild_layout_root`] pass, or before any pass has visited the
/// owner, the mark falls back to retiring every scoped measurement, so it is
/// never less correct than the global notification.
#[doc(hidden)]
pub struct LayoutMark {
    /// Whether the owner's size changed since the last visit. Shared with
    /// `source`, which keeps the owner on the dirty-path index while it is set.
    pending: Rc<Cell<bool>>,
    source: Rc<DirtySource>,
}

impl Default for LayoutMark {
    fn default() -> Self {
        Self::new()
    }
}

impl LayoutMark {
    /// Creates a mark with no change pending.
    pub fn new() -> Self {
        let pending = Rc::new(Cell::new(false));
        Self {
            source: DirtySource::new(pending.clone()),
            pending,
        }
    }

    /// Records that the owner's size changed.
    ///
    /// Consumers of
    /// [`layout_invalidation_generation`](super::layout_invalidation_generation)
    /// and unscoped caches see the change at once; scoped measurements above the
    /// owner are retired when the next rebuild pass reaches it.
    pub fn mark(&self) {
        super::advance_layout_change_signal();
        self.source.mark();
    }

    /// Records where the owner is, and retires what its ancestors measured if
    /// its size changed. Call from the owner's `rebuild_if_dirty`.
    ///
    /// A visit that finds a change also logs the owner as a subtree changed in
    /// place, so a render synchronization revisits it, and from there whatever
    /// its new size moved, without collecting the rest of the window.
    pub fn visit(&self) {
        let owner = REBUILD_PATH.with(|path| {
            let path = path.borrow();
            if !path.is_empty() {
                self.source.set_path(&path);
            }
            path.last().copied()
        });
        if self.pending.get() {
            self.source.clear();
            note_layout_subtree_replaced();
            match owner {
                Some(owner) => super::notify_subtree_changed_in_place(owner),
                // Not reached by a rebuild pass: nothing locates the owner.
                None => advance_unplaced_layout_generation(),
            }
        }
    }
}
