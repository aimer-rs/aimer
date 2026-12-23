use std::any::Any;
use std::cell::{Cell, RefCell, UnsafeCell};
use std::collections::{HashMap, VecDeque};
use std::marker::PhantomData;
use std::ops::Deref;
use std::panic::Location;
use std::rc::{Rc, Weak};

use aimer_attribute::position::Vec2d;
use aimer_attribute::size::{ResolvedSize, Size};
use aimer_events::element::ElementEvent;
use aimer_events::window::{request_animation_frame, request_scoped_frame};
use aimer_utils::{debug, error};

use crate::inspect::InspectProperties;
use crate::base::*;
use crate::components::element::{
    DirtySource, identities_are_compatible, structural_children,
};
use super::state_slots::{
    StateSlotReadGuard, StateSlotResolutionError, StateStorage, StateUpdaterGeneration,
};
use crate::widget::recovery::{BuildPhase, PanicDiagnostic, recover_operation};
use crate::{
    AnyElement, Drawable, Element, EventElement, EventResult, EventTreeRole, LayoutElement,
    Rebuildable, VisitorElement, Widget,
};

trait FetchAdd {
    fn fetch_add(&self, val: u64) -> u64;
}

impl FetchAdd for Cell<u64> {
    fn fetch_add(&self, val: u64) -> u64 {
        let previous = self.get();
        self.set(previous.wrapping_add(val));
        previous
    }
}

/// A `Send + Sync` wrapper around `UnsafeCell<AnyElement>`.
/// Safety: the rendering pipeline is single-threaded, so concurrent access does
/// not occur.
///
/// `pub(crate)` so `StatelessElement` can reuse the same swappable-child slot
/// (needed so `visit_children<'a>` can hand out `&'a` refs to a child that may
/// be replaced on rebuild).
#[doc(hidden)]
pub struct SyncChild(pub UnsafeCell<AnyElement>);
unsafe impl Send for SyncChild {}
unsafe impl Sync for SyncChild {}

/// A `Send + Sync` wrapper around an optionally-owned state value.
///
/// The value is stored in an option so reconciliation can move a freshly-built
/// state into the preserved live state without leaving `StateUpdater`s that
/// still reference the source cell pointing at invalid memory.
///
/// Safety: the rendering pipeline is single-threaded. Mutations are applied
/// exclusively during `rebuild_if_dirty` on the render thread, and reads
/// happen only on the render thread (event handlers, build).
struct SyncState<S>(UnsafeCell<Option<S>>);
unsafe impl<S: Send> Send for SyncState<S> {}
unsafe impl<S: Send> Sync for SyncState<S> {}

/// A `Sync` wrapper for the rebuild closure so `StatefulElement` can replace
/// it during `adopt_state_from` (reconciliation) without requiring `&mut self`.
/// Safety: the rendering pipeline is single-threaded; the closure is only
/// invoked from `rebuild_if_dirty` on the render thread.
struct SyncRebuildFn(UnsafeCell<Rc<RebuildCallBack>>);
unsafe impl Send for SyncRebuildFn {}
unsafe impl Sync for SyncRebuildFn {}

/// A `Send + Sync` wrapper around the type-erased state cell (`Rc<dyn Any>`,
/// concretely `Rc<SyncState<S>>`). Kept so a reconciling element can
/// hand its freshly-built state to the live element for a config refresh,
/// without `StatefulElement` being generic over `W`.
///
/// Wrapped in `UnsafeCell` so `adopt_state_from` can *repoint* it to the OLD
/// element's state cell alongside `rebuild_fn`: after adoption the live element
/// reads the OLD cell, so its config-refresh machinery (`state_any` +
/// `adopt_config_fn`) must reference that SAME cell, otherwise a later
/// reconcile that uses this element as the `old` side would refresh an
/// orphaned cell while the live `rebuild_fn` keeps reading a stale one.
/// Safety: the rendering pipeline is single-threaded.
struct SyncStateAny(UnsafeCell<Rc<dyn Any>>);

/// Asks the state in `cell`, a `SyncState<S>`, what it holds.
#[cfg(debug_assertions)]
fn inspect_state<W: Widget, S: State<W>>(cell: &dyn Any, properties: &mut InspectProperties) {
    let Some(cell) = cell.downcast_ref::<SyncState<S>>() else {
        return;
    };
    // Safety: single-threaded rendering pipeline; a tree is read between frames,
    // when nothing holds the state mutably.
    if let Some(state) = unsafe { &*cell.0.get() } {
        state.inspect(properties);
    }
}
unsafe impl Send for SyncStateAny {}
unsafe impl Sync for SyncStateAny {}

/// Type-erased "adopt the widget configuration from another element's state
/// into mine" hook. Captures this element's state cell (typed as `S`);
/// downcasts the supplied `&dyn Any` (another element's `SyncState<S>`),
/// takes its state, and calls `State::adopt_config_from`. No-op when the
/// concrete types differ or the source state was already consumed.
type AdoptConfigCallBack = dyn Fn(&dyn Any);

/// A `Send + Sync` wrapper around the config-adoption closure.
///
/// Wrapped in `UnsafeCell` for the same reason as [`SyncStateAny`]: it must be
/// repointed to the OLD element's cell during `adopt_state_from` so it stays in
/// sync with the adopted `rebuild_fn`.
/// Safety: invoked only during single-threaded reconciliation.
struct SyncAdoptConfigFn(UnsafeCell<Rc<AdoptConfigCallBack>>);
unsafe impl Send for SyncAdoptConfigFn {}
unsafe impl Sync for SyncAdoptConfigFn {}

/// Type-erased state mutation applied during the next rebuild.
type StateMutation<S> = Box<dyn FnOnce(&mut S)>;

struct StateMutationQueue<S> {
    mutations: RefCell<VecDeque<StateMutation<S>>>,
}

struct FailureState {
    message: RefCell<Option<String>>,
}

impl FailureState {
    fn record(&self, diagnostic: &PanicDiagnostic) -> bool {
        let mut message = self.message.borrow_mut();
        if message.is_none() {
            *message = Some(diagnostic.to_string());
            true
        } else {
            false
        }
    }

    fn record_message(&self, message: String) {
        let mut current = self.message.borrow_mut();
        if current.is_none() {
            *current = Some(message);
        }
    }

    fn message(&self) -> Option<String> {
        self.message.borrow().clone()
    }

    fn error_element(&self) -> Option<AnyElement> {
        self.message
            .borrow()
            .as_ref()
            .map(|message| crate::ErrorElement::new(message.clone()).boxed())
    }

    fn is_failed(&self) -> bool {
        self.message.borrow().is_some()
    }
}

fn recover_failure(
    failure: &FailureState,
    failed: &Cell<bool>,
    dirty_source: &DirtySource,
    diagnostic: PanicDiagnostic,
) -> AnyElement {
    failed.set(true);
    dirty_source.clear();
    if failure.record(&diagnostic) {
        diagnostic.into_error_element()
    } else {
        failure
            .error_element()
            .expect("a recorded failure should have an error element")
    }
}

#[track_caller]
fn panic_state_updater_resolution(error: StateSlotResolutionError) -> ! {
    let message = match error {
        StateSlotResolutionError::Missing => {
            "StateUpdater refers to a missing state slot"
        }
        StateSlotResolutionError::Stale => {
            "StateUpdater refers to a dropped or stale state slot"
        }
        StateSlotResolutionError::Consumed => {
            "StateUpdater refers to a state consumed during reconciliation"
        }
        StateSlotResolutionError::WrongType => {
            "StateUpdater refers to a state slot with the wrong type"
        }
    };
    error!("{message}: {:?}", error);
    panic!("{message} (see error above)");
}

#[track_caller]
fn panic_consumed_state() -> ! {
    panic!("StateUpdater state was consumed during reconciliation");
}

impl Default for FailureState {
    fn default() -> Self {
        Self {
            message: RefCell::new(None),
        }
    }
}

impl<S> Default for StateMutationQueue<S> {
    fn default() -> Self {
        Self {
            mutations: RefCell::new(VecDeque::new()),
        }
    }
}

impl<S> StateMutationQueue<S> {
    #[inline]
    fn push(&self, mutation: StateMutation<S>) {
        self.mutations.borrow_mut().push_back(mutation);
    }

    #[inline]
    fn pop_front(&self) -> Option<StateMutation<S>> {
        self.mutations.borrow_mut().pop_front()
    }

    fn drain_into(&self, state: &mut S, mut on_applied: impl FnMut()) -> usize {
        let mut applied = 0;
        while let Some(mutation) = self.pop_front() {
            mutation(state);
            on_applied();
            applied += 1;
        }
        applied
    }
}

/// A handle that allows StatefulWidgets to trigger state mutations and
/// rebuilds.
///
/// Mutations are queued as closures and applied on the render thread during
/// the next rebuild. The queue is local to the UI thread, so it needs neither
/// locking nor cross-thread channel storage.
///
/// `StateUpdater` is intentionally confined to the UI thread:
///
/// ```compile_fail
/// fn require_send<T: Send>() {}
/// fn require_sync<T: Sync>() {}
///
/// require_send::<aimer_widget_core::StateUpdater<()>>();
/// require_sync::<aimer_widget_core::StateUpdater<()>>();
/// ```
pub struct StateUpdater<S> {
    slot: Option<StateUpdaterGeneration<UpdaterSlot<S>>>,
    _ui_thread_only: PhantomData<Rc<()>>,
}

impl<S> Copy for StateUpdater<S> {}

impl<S> Clone for StateUpdater<S> {
    #[inline]
    fn clone(&self) -> Self {
        *self
    }
}

/// A synchronous borrow returned by a state updater.
///
/// The guard retains an arena read lease and dereferences to `S`, preserving
/// ordinary `read_state().field` use.
#[doc(hidden)]
pub struct StateReadGuard<'a, S: 'static> {
    state: *const S,
    _slot: StateSlotReadGuard<UpdaterSlot<S>>,
    _marker: PhantomData<&'a S>,
}

impl<S: 'static> std::ops::Deref for StateReadGuard<'_, S> {
    type Target = S;

    #[inline]
    fn deref(&self) -> &Self::Target {
        // SAFETY: the guard owns `_slot`, whose read lease keeps the erased
        // updater slot and its state alive.
        unsafe { &*self.state }
    }
}

struct UpdaterSlot<S> {
    /// Shared UI-thread queue for pending state mutations.
    tx: Rc<StateMutationQueue<S>>,
    /// Shared state for synchronous reads on the render thread.
    state: Rc<SyncState<S>>,
    dirty_source: Rc<DirtySource>,
    failure: Rc<FailureState>,
    /// The window the element was built for, so a state update made later,
    /// by a timer, by a finished request, asks that window for its frame no
    /// matter which window is active when it happens.
    window: aimer_events::window::WindowKey,
}

impl<S: 'static> StateUpdater<S> {
    /// Create a new `StateUpdater` from a channel sender, shared state, and a
    /// tracked dirty source.
    #[inline]
    fn with(
        tx: Rc<StateMutationQueue<S>>,
        state: Rc<SyncState<S>>,
        dirty_source: Rc<DirtySource>,
        failure: Rc<FailureState>,
        window: aimer_events::window::WindowKey,
    ) -> (StateStorage, Self) {
        let (storage, slot) = StateStorage::insert(UpdaterSlot {
            tx,
            state,
            dirty_source,
            failure,
            window,
        });
        (
            storage,
            Self {
                slot: Some(slot),
                _ui_thread_only: PhantomData,
            },
        )
    }

    #[track_caller]
    pub fn read_state(&self) -> StateReadGuard<'_, S> {
        let slot = match self.slot {
            Some(slot) => slot,
            None => {
                let loc = Location::caller();
                error!("Attempted to read state from an uninitialized StateUpdater");
                self.beautiful_error(loc);
                panic!("State is not initialized (see error above)");
            }
        };
        let slot = slot
            .try_read_guard()
            .unwrap_or_else(|error| panic_state_updater_resolution(error));
        let state = unsafe {
            (&*slot.state.0.get())
                .as_ref()
                .unwrap_or_else(|| panic_consumed_state())
                as *const S
        };
        StateReadGuard {
            state,
            _slot: slot,
            _marker: PhantomData,
        }
    }

    /// Reads the current state without checking updater validity.
    ///
    /// The returned guard retains the state slot until it is dropped, just
    /// like [`Self::read_state`]. This method is intended for hot paths that
    /// already establish the updater's lifetime and type invariants.
    ///
    /// # Safety
    ///
    /// The caller must ensure that this updater is initialized, its owning
    /// element is still live, its slot contains the expected state, and the
    /// state has not been consumed or failed. The call must remain on the UI
    /// thread. Violating these requirements is undefined behavior. Prefer [`Self::try_read_state`]
    /// when the updater may outlive its state.
    #[track_caller]
    pub unsafe fn read_state_unchecked(&self) -> StateReadGuard<'_, S> {
        // SAFETY: the caller guarantees that this updater is initialized.
        let slot = unsafe { self.slot.unwrap_unchecked() };
        // SAFETY: the caller guarantees a live, correctly typed slot and a
        // live owner lease while the read guard is acquired.
        let slot = unsafe { slot.read_guard_unchecked() };
        // SAFETY: the caller guarantees that the state exists and has not
        // been consumed or failed.
        let state = unsafe { (&*slot.state.0.get()).as_ref().unwrap_unchecked() as *const S };
        StateReadGuard {
            state,
            _slot: slot,
            _marker: PhantomData,
        }
    }

    /// Returns whether the widget this updater belongs to is still mounted.
    ///
    /// `true` from the moment the state exists, including during its first
    /// build and in [`State::on_mount`], until its element leaves the tree. After
    /// that, or for an updater that was never filled in, a failed state, or one
    /// from another element, it is `false`. Ask it before touching the state from
    /// something that can outlive the element (a timer, a request, a task):
    ///
    /// ```rust,ignore
    /// let updater = this.updater();
    /// spawn(async move {
    ///     let data = fetch().await;
    ///     if updater.mounted() {
    ///         updater.set_state(move |state| state.data = Some(data));
    ///     }
    /// });
    /// ```
    ///
    /// It is the same quiet check as [`has_state`](StateUpdater::has_state) and
    /// never emits a diagnostic. [`try_set_state`](StateUpdater::try_set_state)
    /// and [`try_read`](StateUpdater::try_read) do the check and the work in one
    /// call, so prefer them when there is something to do either way.
    #[inline]
    pub fn mounted(&self) -> bool {
        self.has_state()
    }

    /// Returns whether this updater still resolves to a usable live state.
    ///
    /// This is a quiet check: it returns `false` for an empty, stale,
    /// consumed, failed, or wrong-type slot and never emits a diagnostic.
    #[inline]
    pub fn has_state(&self) -> bool {
        let Some(slot) = self.slot else {
            return false;
        };
        slot.try_resolve(|inner| {
            if inner.failure.is_failed() {
                return false;
            }
            // Safety: the native rendering pipeline is single-threaded.
            unsafe { (&*inner.state.0.get()).is_some() }
        })
        .unwrap_or(false)
    }

    /// Attempts to borrow the current state without panicking when this
    /// updater is empty or no longer resolves to a live slot.
    ///
    /// The callback is not invoked for an empty, stale, consumed, failed, or
    /// wrong-type slot. Use this form for callbacks that may outlive the
    /// element which created the updater.
    #[inline]
    pub fn try_read<R>(&self, read: impl FnOnce(&S) -> R) -> Option<R> {
        let slot = self.slot?;
        slot.try_resolve(|inner| {
            if inner.failure.is_failed() {
                return None;
            }
            // Safety: the native rendering pipeline is single-threaded.
            let state = unsafe { (&*inner.state.0.get()).as_ref()? };
            Some(read(state))
        })
        .ok()
        .flatten()
    }

    /// Create an empty `StateUpdater` that is not yet initialized.
    /// Calling `set_state` or `read` on an empty updater will panic.
    ///
    /// It has the same functionality as `StateUpdater<S>::empty`
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self::empty()
    }

    /// Create an empty `StateUpdater` that is not yet initialized.
    /// Calling `set_state` or `read` on an empty updater will panic.
    ///
    /// It has the same functionality as `StateUpdater<S>::new`
    #[inline]
    pub fn empty() -> Self {
        Self {
            slot: None,
            _ui_thread_only: PhantomData,
        }
    }

    /// Mutate the state using a value that is cloned once and moved into the
    /// mutation closure. This avoids the double-clone that would otherwise be
    /// needed when calling `set_state` from inside an `Fn` closure:
    ///
    /// ```ignore
    /// // Before (two clones):
    /// let id = item.id.clone();          // clone 1 – for the Fn capture
    /// move || {
    ///     let id = id.clone();           // clone 2 – for the 'static FnOnce
    ///     updater.set_state(move |s| { /* use id */ });
    /// }
    ///
    /// // After (one clone):
    /// let id = item.id.clone();          // clone 1 – for the Fn capture
    /// move || {
    ///     updater.set_state_with(id.clone(), |s, id| { /* use id */ });
    /// }
    /// ```
    ///
    /// Wait, that's still `id.clone()`. The real win is that `set_state_with`
    /// accepts a *reference* and clones internally, so from an `Fn` closure you
    /// can write:
    ///
    /// ```ignore
    /// let id = item.id.clone();          // clone 1 – captured by the Fn
    /// move || {
    ///     updater.set_state_with(&id, |s, id| { /* use owned id */ });
    /// }
    /// ```
    #[track_caller]
    pub fn set_state_with<V: Clone + Send + 'static>(
        &self,
        value: &V,
        f: impl FnOnce(&mut S, V) + Send + 'static,
    ) {
        let owned = value.clone();
        self.set_state(move |s| f(s, owned));
    }

    /// Mutate the state by sending a closure through the channel.
    /// The mutation will be applied on the render thread during the next
    /// rebuild. This is deadlock-free: it never acquires a lock.
    ///
    /// Multiple calls between frames are coalesced: the dirty flag is set once,
    /// and only a single rebuild happens during the next `draw`.
    #[track_caller]
    pub fn set_state(&self, f: impl FnOnce(&mut S) + 'static) {
        crate::frame_work_stats::record_state_update();
        let slot = match self.slot {
            Some(slot) => slot,
            None => {
                let loc = Location::caller();
                self.beautiful_error(loc);
                panic!("State is not initialized (see error above)");
            }
        };
        let result = slot.try_resolve(|inner| {
            if inner.failure.is_failed() {
                return;
            }
            inner.tx.push(Box::new(f));
            // Only request a redraw if this is the first set_state since the last rebuild.
            // This coalesces multiple set_state calls into a single redraw request.
            if inner.dirty_source.mark_local() {
                {
                    crate::components::element::note_state_update_marked();
                    request_state_frame(inner.window);
                }
            }
        });
        if let Err(error) = result {
            panic_state_updater_resolution(error);
        }
    }

    /// Says whether a finished task is expected to rebuild this state.
    ///
    /// A `set_state` made by a task asks for a scoped frame, which rebuilds
    /// the state's subtree and revisits it alone, but only once the element's
    /// context is known: the first rebuild of a state otherwise walks the whole
    /// tree to find it. While this is set, every walk keeps that context ready,
    /// so even the first rebuild is scoped. It costs a context copy the first
    /// time and a lookup on each walk, so set it while the rebuild is pending
    /// (an image loading, a request in flight) and clear it once it arrived.
    ///
    /// Does nothing on an empty updater or one whose element is gone.
    #[inline]
    pub fn expect_task_rebuild(&self, expect: bool) {
        if let Some(slot) = self.slot {
            let _ = slot.try_resolve(|inner| inner.dirty_source.expect_task_rebuild(expect));
        }
    }

    /// Attempts to queue a state mutation without panicking when this updater
    /// is empty or no longer resolves to a live slot.
    ///
    /// Returns `Some(())` only when the mutation was accepted. A rejected
    /// mutation is dropped without invoking it, marking the state dirty, or
    /// requesting a frame.
    #[inline]
    pub fn try_set_state(&self, mutation: impl FnOnce(&mut S) + 'static) -> Option<()> {
        let Some(slot) = self.slot else {
            return None;
        };
        slot.try_resolve(|inner| {
            if inner.failure.is_failed() {
                return None;
            }
            // Safety: the native rendering pipeline is single-threaded.
            unsafe { (&*inner.state.0.get()).as_ref() }?;
            inner.tx.push(Box::new(mutation));
            if inner.dirty_source.mark_local() {
                {
                    crate::components::element::note_state_update_marked();
                    request_state_frame(inner.window);
                }
            }
            Some(())
        })
        .ok()
        .flatten()
    }

    /// Queues a state mutation without performing updater validity checks.
    ///
    /// # Safety
    ///
    /// The caller must ensure that this updater is initialized, its owning
    /// element is still live, the updater's state slot has
    /// not been consumed or failed, and the call is made on the UI thread.
    /// Violating those requirements is undefined behavior. Prefer
    /// [`Self::try_set_state`] when the updater may outlive its state.
    #[track_caller]
    pub unsafe fn set_state_unchecked(&self, mutation: impl FnOnce(&mut S) + 'static) {
        crate::frame_work_stats::record_state_update();
        // SAFETY: the caller guarantees that this updater is initialized.
        let slot = unsafe { self.slot.unwrap_unchecked() };
        // SAFETY: the caller guarantees a live, correctly typed slot and a
        // live owner lease for the duration of this lookup.
        unsafe {
            slot.resolve_unchecked(|inner| {
                inner.tx.push(Box::new(mutation));
                if inner.dirty_source.mark_local() {
                    {
                        crate::components::element::note_state_update_marked();
                        request_state_frame(inner.window);
                    }
                }
            });
        }
    }

    /// Read the current state without marking dirty.
    ///
    /// Safety: this reads from the `UnsafeCell` directly. It is safe because
    /// reads only happen on the render thread (event handlers, build methods),
    /// and mutations are also applied exclusively on the render thread during
    /// `rebuild_if_dirty`.
    #[track_caller]
    pub fn read<R>(&self, f: impl FnOnce(&S) -> R) -> R {
        let slot = match self.slot {
            Some(slot) => slot,
            None => {
                let loc = Location::caller();
                #[cfg(not(target_os = "ios"))]
                self.beautiful_error(loc);
                panic!("State is not initialized (see error above)");
            }
        };
        slot.try_resolve(|inner| {
            // Safety: single-threaded rendering pipeline, no concurrent mutation.
            let state = unsafe {
                (&*inner.state.0.get())
                    .as_ref()
                    .unwrap_or_else(|| panic_consumed_state())
            };
            f(state)
        })
        .unwrap_or_else(|error| panic_state_updater_resolution(error))
    }

    /// Resolves the state to a plain reference for [`StateView`]'s `Deref`.
    ///
    /// The slot is checked here, once; the reference then lives as long as the
    /// borrow of `self` with no lease behind it. That is sound only because the
    /// state is mutated and dropped solely from the frame loop, never while a
    /// caller holds this reference (see [`StateView`]).
    #[inline]
    #[track_caller]
    pub(crate) fn state_ref(&self) -> &S {
        let slot = match self.slot {
            Some(slot) => slot,
            None => {
                let loc = Location::caller();
                self.beautiful_error(loc);
                panic!("State is not initialized (see error above)");
            }
        };
        let state = slot
            .try_resolve_unflushed(|inner| {
                // Safety: the native rendering pipeline is single-threaded.
                unsafe { (&*inner.state.0.get()).as_ref().map(|state| state as *const S) }
            })
            .unwrap_or_else(|error| panic_state_updater_resolution(error))
            .unwrap_or_else(|| panic_consumed_state());
        // SAFETY: the pointer was just read from a live slot whose state is
        // `Some`; the caller contract is documented on this method.
        unsafe { &*state }
    }

    /// Attempts to obtain the checked guard used by [`Self::read_state`].
    ///
    /// The returned guard keeps the resolved slot live for as long as its
    /// borrowed state is used. It returns `None` for empty, stale, consumed,
    /// failed, or wrong-type slots and never emits a stale-callback diagnostic.
    #[inline]
    pub fn try_read_state(&self) -> Option<StateReadGuard<'_, S>> {
        let slot = self.slot?;
        let slot = slot.try_read_guard().ok()?;
        if slot.failure.is_failed() {
            return None;
        }
        let state = unsafe { (&*slot.state.0.get()).as_ref()? as *const S };
        Some(StateReadGuard {
            state,
            _slot: slot,
            _marker: PhantomData,
        })
    }

    #[inline]
    fn beautiful_error(&self, loc: &Location) {
        error!(
            "State is not initialized and trying to read or update at {}:{}\n\
             an empty `StateUpdater` was created by hand (`StateUpdater::empty()`) and never \
             replaced with one obtained from a `StateView`",
            loc.file(),
            loc.line(),
        );
    }
}

/// The view of a state that [`State::build`] receives.
///
/// Derefs to the state, so `build` reads its fields directly (`this.count`), and
/// carries the [`StateUpdater`] that callbacks use to change it.
///
/// Like [`StateUpdater`] the view borrows nothing: it holds a generation-checked
/// handle to the element's state slot. It is therefore `Copy` and `'static`, and
/// a `move` closure can capture `this` and call `this.set_state(..)`,
/// `this.read(..)` or `this.count` when it runs, with no `updater()` first.
///
/// Every `Deref` looks the slot up, so a view whose element is gone panics on
/// field access instead of reading freed memory, and the `try_*` methods report
/// that case as `None`. Inside `build` that lookup is the price of the handle
/// being freely copyable; a field read many times in one build is worth binding
/// once (`let count = this.count;`).
///
/// # The reference `Deref` returns
///
/// The `&S` is checked when it is created, not while it is held. It is sound
/// because state is only ever mutated by queued mutations and reconciliation, and
/// only ever dropped with its element, all of which run from the frame loop and
/// never from inside a callback or `build` that holds such a reference. Do not
/// keep the reference across anything that can run the frame loop. When in
/// doubt, copy the field out or use [`StateView::read`], whose closure bounds the
/// borrow.
///
/// Like [`StateUpdater`], the view is confined to the UI thread:
///
/// ```compile_fail
/// fn require_send<T: Send>() {}
/// fn require_sync<T: Sync>() {}
///
/// require_send::<aimer_widget_core::StateView<()>>();
/// require_sync::<aimer_widget_core::StateView<()>>();
/// ```
pub struct StateView<S: 'static> {
    // Named so no user state's own field (`state`, `updater`) is shadowed when a
    // module can see these privately.
    view_updater: StateUpdater<S>,
    /// Null for a mounted view. A [`detached`](StateView::detached) view reads the
    /// caller's state through this instead of a slot.
    view_detached: *const S,
}

impl<S: 'static> Copy for StateView<S> {}

impl<S: 'static> Clone for StateView<S> {
    #[inline]
    fn clone(&self) -> Self {
        *self
    }
}

impl<S: 'static> StateView<S> {
    #[inline]
    fn new(updater: StateUpdater<S>) -> Self {
        Self { view_updater: updater, view_detached: std::ptr::null() }
    }

    /// The handle callbacks use to change this state later.
    ///
    /// `Copy`, so it can be moved into any number of `'static` closures. The view
    /// is `Copy` and `'static` too, so this is only needed to hand a callback the
    /// narrower, state-less handle.
    #[inline]
    pub fn updater(&self) -> StateUpdater<S> {
        self.view_updater
    }

    /// Whether the widget is mounted. Always `true` while it is being built by its
    /// element; `false` only for a [`detached`](StateView::detached) view. See
    /// [`StateUpdater::mounted`], which is what a callback that outlives this
    /// build asks.
    #[inline]
    pub fn mounted(&self) -> bool {
        self.view_updater.mounted()
    }

    /// Whether the updater still resolves to a usable live state. See
    /// [`StateUpdater::has_state`].
    #[inline]
    pub fn has_state(&self) -> bool {
        self.view_updater.has_state()
    }

    /// Queues a mutation, applied before the next build. See
    /// [`StateUpdater::set_state`], which this forwards to.
    ///
    /// The view borrows the state for one `build` call and so cannot be captured
    /// by a `'static` callback; this is for the code that runs *inside* `build`.
    /// A callback copies [`StateView::updater`] and calls the same method on it.
    ///
    /// # Panics
    ///
    /// Panics on a [`detached`](StateView::detached) view, like the updater.
    #[inline]
    #[track_caller]
    pub fn set_state(&self, f: impl FnOnce(&mut S) + 'static) {
        self.view_updater.set_state(f);
    }

    /// Queues a mutation that receives a clone of `value`. See
    /// [`StateUpdater::set_state_with`].
    ///
    /// # Panics
    ///
    /// Panics on a [`detached`](StateView::detached) view.
    #[inline]
    #[track_caller]
    pub fn set_state_with<V: Clone + Send + 'static>(
        &self,
        value: &V,
        f: impl FnOnce(&mut S, V) + Send + 'static,
    ) {
        self.view_updater.set_state_with(value, f);
    }

    /// Queues a mutation unless the state is gone, returning `Some(())` when it
    /// was accepted. See [`StateUpdater::try_set_state`].
    #[inline]
    pub fn try_set_state(&self, mutation: impl FnOnce(&mut S) + 'static) -> Option<()> {
        self.view_updater.try_set_state(mutation)
    }

    /// Queues a mutation without validity checks. See
    /// [`StateUpdater::set_state_unchecked`].
    ///
    /// # Safety
    ///
    /// The requirements of [`StateUpdater::set_state_unchecked`] apply. A view
    /// handed to `build` by its element satisfies them for the duration of that
    /// call; a [`detached`](StateView::detached) view never does.
    #[inline]
    #[track_caller]
    pub unsafe fn set_state_unchecked(&self, mutation: impl FnOnce(&mut S) + 'static) {
        // SAFETY: forwarded to the caller, who upholds the updater's contract.
        unsafe { self.view_updater.set_state_unchecked(mutation) }
    }

    /// Reads the state through the updater. See [`StateUpdater::read`].
    ///
    /// Inside `build` the view already derefs to the state, so plain field
    /// access is cheaper; this exists so a call site can be moved between the
    /// view and an updater unchanged.
    ///
    /// # Panics
    ///
    /// Panics on a [`detached`](StateView::detached) view.
    #[inline]
    #[track_caller]
    pub fn read<R>(&self, f: impl FnOnce(&S) -> R) -> R {
        self.view_updater.read(f)
    }

    /// Reads the state unless it is gone. See [`StateUpdater::try_read`].
    #[inline]
    pub fn try_read<R>(&self, read: impl FnOnce(&S) -> R) -> Option<R> {
        self.view_updater.try_read(read)
    }

    /// Borrows the state through a guard. See [`StateUpdater::read_state`].
    ///
    /// # Panics
    ///
    /// Panics on a [`detached`](StateView::detached) view.
    #[inline]
    #[track_caller]
    pub fn read_state(&self) -> StateReadGuard<'_, S> {
        self.view_updater.read_state()
    }

    /// Borrows the state through a guard unless it is gone. See
    /// [`StateUpdater::try_read_state`].
    #[inline]
    pub fn try_read_state(&self) -> Option<StateReadGuard<'_, S>> {
        self.view_updater.try_read_state()
    }

    /// Borrows the state without validity checks. See
    /// [`StateUpdater::read_state_unchecked`].
    ///
    /// # Safety
    ///
    /// The requirements of [`StateUpdater::read_state_unchecked`] apply.
    #[inline]
    #[track_caller]
    pub unsafe fn read_state_unchecked(&self) -> StateReadGuard<'_, S> {
        // SAFETY: forwarded to the caller, who upholds the updater's contract.
        unsafe { self.view_updater.read_state_unchecked() }
    }
}

impl<S: 'static> StateView<S> {
    /// A view of a state that is not mounted in an element, for tests that build
    /// a state directly.
    ///
    /// Its updater is empty: reading or changing state through it panics, so use
    /// it only to read fields and build. Field reads go straight to `state`.
    ///
    /// # Safety
    ///
    /// The view is `Copy` and carries no lifetime, so nothing stops it outliving
    /// `state`. The caller must not use the view, or any copy of it, once `state`
    /// has been moved or dropped.
    #[doc(hidden)]
    #[inline]
    pub unsafe fn detached(state: &S) -> Self {
        Self { view_updater: StateUpdater::empty(), view_detached: state }
    }
}

/// Test support: creates a state from its widget with the state type named, since
/// a widget no longer says which state it creates.
///
/// ```rust,ignore
/// let state = Focusable::new().child(child()).create_state::<FocusableState<_>>();
/// ```
#[doc(hidden)]
pub trait CreateState: Widget + Sized {
    #[inline]
    fn create_state<S: State<Self>>(self) -> S {
        S::create(self)
    }
}

impl<W: Widget> CreateState for W {}

/// Test support: builds a state that is not mounted in an element and converts
/// the result to an element at once.
#[doc(hidden)]
pub trait BuildElement<W: Widget>: State<W> {
    /// The built widget may borrow the view, so it is converted before the view
    /// goes away.
    fn build_element(&self, ctx: &BuildContext) -> AnyElement {
        // SAFETY: `self` outlives the view, which is dropped before this returns.
        let view = unsafe { StateView::detached(self) };
        Widget::to_element(Self::build(view, ctx), ctx)
    }
}

impl<W: Widget, S: State<W>> BuildElement<W> for S {}

impl<S: 'static> Deref for StateView<S> {
    type Target = S;

    /// Reads the state, panicking if the element is gone. See the type-level
    /// notes on the reference this returns.
    #[inline]
    #[track_caller]
    fn deref(&self) -> &S {
        if !self.view_detached.is_null() {
            // SAFETY: `StateView::detached` makes its caller keep the state alive.
            return unsafe { &*self.view_detached };
        }
        self.view_updater.state_ref()
    }
}

/// A widget whose UI depends on data that changes while it is on screen.
///
/// The split is deliberate. The widget is only *configuration*: the immutable
/// props a parent passes down, rebuilt freely and thrown away. Everything that
/// must survive a rebuild, a counter, hover or focus flags, scroll offsets,
/// animation progress, lives in a type that implements [`State`] for that
/// widget. The element owns the state and keeps it alive for as long as the
/// widget stays in the tree.
///
/// Put `#[derive(StatefulWidget)]` and `#[state(MyState)]` on the widget struct
/// and implement [`State`] for `MyState`; that is all a stateful widget needs.
/// The derive writes the [`Widget`] impl for you. It names the state only inside
/// the body of `to_element`, never in a signature, so the state type can stay
/// private to its module. A named struct with a field `key: Option<Key>` has
/// that key forwarded to the element, which keeps the state attached to the
/// same widget when siblings are reordered. A widget with nothing to remember
/// should be a [`StatelessWidget`](crate::StatelessWidget).
///
/// When a parent rebuilds and emits this widget again, [`State::create`] runs
/// for the new widget, but the framework keeps the *live* state so runtime data
/// is not lost, and hands the fresh one to [`State::adopt_config_from`] so the
/// live state picks up the new props. `create` can therefore run on every parent
/// rebuild: keep it cheap and move the props into the state instead of cloning
/// them.
///
/// This trait is the mutable half of a stateful widget `W`: the data that changes,
/// and the UI built from it.
///
/// # Lifecycle
///
/// 1. [`create`](State::create) builds the state from the widget.
/// 2. [`init_state`](State::init_state) runs once, before the first build, and
///    then [`on_mount`](State::on_mount), which receives the updater.
/// 3. [`build`](State::build) describes the UI, and runs again after every
///    mutation applied through the [`StateUpdater`].
/// 4. When a parent re-emits the widget, the live state is kept and
///    [`adopt_config_from`](State::adopt_config_from) copies the new props into
///    it.
///
/// # Changing state
///
/// `build` receives a [`StateView`]: it derefs to the state for reading, and
/// [`StateView::updater`] returns the [`StateUpdater`] a callback uses to
/// describe a change as a closure with [`StateUpdater::set_state`]. The closure
/// is queued and applied on the render thread at the next rebuild, and several
/// calls in one frame cause a single rebuild. The updater is `Copy` but belongs
/// to the UI thread: it is neither `Send` nor `Sync`.
///
/// Never call `set_state` while building: it queues a mutation, which marks the
/// state dirty again, so the widget would rebuild every frame.
///
/// # Examples
///
/// ```rust,ignore
/// use aimer::*;
///
/// #[derive(StatefulWidget)]
/// #[state(CounterState)]
/// struct Counter {
///     start: i32,
/// }
///
/// // Private: the widget names it only inside the derived `to_element`.
/// struct CounterState {
///     count: i32,
/// }
///
/// impl State<Counter> for CounterState {
///     fn create(widget: Counter) -> Self {
///         Self { count: widget.start }
///     }
///
///     fn build(this: StateView<Self>, _ctx: &BuildContext) -> impl Widget {
///         // Hand this to a button's press handler: it rebuilds with `count + 1`.
///         let updater = this.updater();
///         let _increment = move || updater.set_state(|state| state.count += 1);
///         Text::new(format!("Count: {}", this.count))
///     }
/// }
/// ```
pub trait State<W: Widget>: Sized + 'static {
    /// Consumes the widget and creates the state it configures.
    ///
    /// The widget is gone once this returns, so an implementation moves its
    /// props into the state rather than cloning them.
    fn create(widget: W) -> Self;

    /// Called once, before the first build, on the state that is mounted. Mutate
    /// `self` directly; there is nothing to queue yet.
    ///
    /// A rebuild above creates a state for this widget only to hand its
    /// configuration to the one already mounted (see
    /// [`adopt_config_from`](State::adopt_config_from)). That state is never
    /// mounted, so neither this hook nor [`on_mount`](State::on_mount) runs for
    /// it.
    fn init_state(&mut self) {}

    /// Called once, right after [`init_state`](State::init_state) and before the
    /// first build, with the [`StateUpdater`] for this state. At that point
    /// [`StateUpdater::mounted`] is already `true`.
    ///
    /// Only for handing the updater to something that outlives this call and has
    /// to reach back into the state later: a registered back or link handler, a
    /// subscription, a repaint callback. A state that merely wants to change
    /// itself from a button press gets its updater from the [`StateView`] in
    /// [`build`](State::build) and needs neither this hook nor a field.
    ///
    /// The updater is `Copy` and `'static`. Prefer
    /// [`try_set_state`](StateUpdater::try_set_state) and
    /// [`try_read`](StateUpdater::try_read) in what you register, since it may
    /// run after the element is gone.
    fn on_mount(&mut self, _updater: StateUpdater<Self>) {}

    /// Called during reconciliation when a parent rebuild produces a freshly
    /// built element for the *same* stateful widget (e.g. a window resize, or a
    /// parent `set_state` that re-emits this widget with new props).
    ///
    /// The framework preserves this (the *live*) state object, keeping runtime
    /// fields such as hover/focus/scroll/animation progress, but the freshly
    /// built `new` state carries the up-to-date widget *configuration* (the
    /// props passed down from the parent, e.g. a `TextButton`'s `style` /
    /// `hover_style` / `on_press`, or a selected/disabled flag). Move those
    /// configuration fields out of the freshly-built `new` state into `self` so
    /// the widget renders with the current configuration while retaining its
    /// runtime state.
    ///
    /// `new` has been through [`create`](State::create) and nothing else:
    /// [`init_state`](State::init_state) and [`on_mount`](State::on_mount) did
    /// not run for it, so what they set up is only ever in `self`. Do not move
    /// such a field out of `new`; it holds what `create` left there.
    fn adopt_config_from(&mut self, _new: Self) {}

    /// Tells an inspector what this state holds, shown beside its widget in the
    /// tree. The default says nothing.
    ///
    /// Asked only while a tool reads the tree, so it may format freely.
    ///
    /// # Examples
    ///
    /// ```rust,ignore
    /// fn inspect(&self, properties: &mut InspectProperties) {
    ///     properties.add("count", self.count).add("expanded", self.expanded);
    /// }
    /// ```
    fn inspect(&self, _properties: &mut InspectProperties) {}

    /// Describes the UI for the current state.
    fn build(this: StateView<Self>, ctx: &BuildContext) -> impl Widget;
}

pub type RebuildCallBack = dyn Fn(&BuildContext) -> AnyElement;

struct KeyedStateEntry {
    rebuild_fn: Weak<RebuildCallBack>,
    dirty: Weak<Cell<bool>>,
    dirty_source: Weak<DirtySource>,
    failed: Weak<Cell<bool>>,
    failure: Weak<FailureState>,
    state_revision: Weak<Cell<u64>>,
    state_any: Weak<dyn Any>,
    state_sender: Weak<dyn Any>,
    state_owner: Weak<super::state_slots::SlotOwner>,
    adopt_config_fn: Weak<AdoptConfigCallBack>,
}

struct LiveKeyedState {
    rebuild_fn: Rc<RebuildCallBack>,
    dirty: Rc<Cell<bool>>,
    dirty_source: Rc<DirtySource>,
    failed: Rc<Cell<bool>>,
    failure: Rc<FailureState>,
    state_revision: Rc<Cell<u64>>,
    state_any: Rc<dyn Any>,
    state_sender: Rc<dyn Any>,
    state_storage: StateStorage,
    adopt_config_fn: Rc<AdoptConfigCallBack>,
}

fn consumed_state_panic_message(debug_name: &'static str, key: Option<&crate::Key>) -> String {
    match key {
        Some(key) => format!(
            "Live state was consumed during reconciliation for widget `{debug_name}` with key {}. \
             Check where this key is created and used: keys for stateful widgets must be stable \
             and unique; do not reuse one key for multiple widgets.",
            key.diagnostic_description()
        ),
        None => format!(
            "Live state was consumed during reconciliation for widget `{debug_name}`. Check \
             where this widget's key is created and used: keys for stateful widgets must be stable \
             and unique; do not reuse one key for multiple widgets."
        ),
    }
}

aimer_tls::thread_local! {
    static KEYED_STATE_REGISTRY: RefCell<HashMap<(crate::key::Key, &'static str), KeyedStateEntry>> =
        RefCell::new(HashMap::new());
    static KEYED_STATE_SCOPE_DEPTH: Cell<usize> = const { Cell::new(0) };
}

/// Isolates the keyed-state registry while it is alive: elements created inside
/// the scope can find each other's live state by key, and nothing outside sees it.
///
/// The framework enters one for every rebuild. Exposed (hidden) so tests of the
/// stateful machinery can reproduce that.
#[doc(hidden)]
pub struct KeyedStateScope {
    owns_registry: bool,
}

impl KeyedStateScope {
    #[doc(hidden)]
    pub fn enter() -> Self {
        let owns_registry = KEYED_STATE_SCOPE_DEPTH.with(|depth| {
            let owns_registry = depth.get() == 0;
            if owns_registry {
                KEYED_STATE_REGISTRY.with(|registry| registry.borrow_mut().clear());
            }
            depth.set(depth.get() + 1);
            owns_registry
        });
        Self { owns_registry }
    }

    fn is_active() -> bool {
        KEYED_STATE_SCOPE_DEPTH.with(|depth| depth.get() > 0)
    }
}

impl Drop for KeyedStateScope {
    fn drop(&mut self) {
        KEYED_STATE_SCOPE_DEPTH.with(|depth| depth.set(depth.get() - 1));
    }
}

aimer_tls::thread_local! {
    static DEFERRED_BUILD_DEPTH: Cell<usize> = const { Cell::new(0) };
    /// Elements created under a [`DeferredBuilds`] scope that have not built yet.
    static DEFERRED_BUILD_PENDING: Cell<usize> = const { Cell::new(0) };
    /// How many keyed stateful elements this thread has made; see [`KeyedWatch`].
    static KEYED_STATEFUL_MADE: Cell<u64> = const { Cell::new(0) };
}

/// Says whether a build made any keyed stateful element.
///
/// A state carry looks for keyed elements in the tree a rebuild produced, by key, and walks the
/// whole tree to do so. When the build made none there is nothing for that pass to find, and the
/// rebuild may skip it ([`reconcile_carried_tree_skipping_keyed`]).
///
/// Every keyed element passes one of two constructors in [`StatefulElement`]: the ordinary one,
/// and the one that reuses a live state of the same key. Both count here, and a third must as
/// well. An element that was alive before the build and is placed into the new tree again (a
/// retained part) is not made by the build and is not counted. That is sound because the carry
/// skips a pair that is one element twice over, and keys are unique among the live elements.
///
/// [`reconcile_carried_tree_skipping_keyed`]: crate::components::element::reconcile_carried_tree_skipping_keyed
pub(crate) struct KeyedWatch(u64);

impl KeyedWatch {
    /// Starts watching; call it before the build.
    #[inline]
    pub(crate) fn start() -> Self {
        Self(KEYED_STATEFUL_MADE.with(Cell::get))
    }

    /// Whether no keyed stateful element was made since [`start`](Self::start).
    #[inline]
    pub(crate) fn made_none(&self) -> bool {
        KEYED_STATEFUL_MADE.with(Cell::get) == self.0
    }
}

#[inline]
fn note_keyed_stateful_made() {
    KEYED_STATEFUL_MADE.with(|made| made.set(made.get() + 1));
}

/// While one is alive, a stateful element created from a widget creates its state
/// but neither mounts it nor builds its child yet.
///
/// A rebuild converts the child widget it describes into elements, and a stateful
/// element used to build its own child on the spot, from the fresh state it was
/// created with. Right after, the carry replaces that state with the live state of
/// the element it stands in for and builds again. For a chain of nested stateful
/// widgets each level built a fresh copy of everything below it, then built it
/// again from the live state: the work grew with the square of the depth.
///
/// Inside a scope the first build waits. If the carry adopts a live state into
/// the element, the build never happens and the live state is built once.
/// [`finish`](DeferredBuilds::finish) then builds whatever is still waiting
/// (elements with nothing to adopt) before the rebuild returns, so no element
/// outside of a rebuild is ever left without a child.
///
/// Mounting (`init_state`, then `on_mount`) waits with the first build, so it
/// happens only for a state that stays. Every place that converts a widget in
/// order to carry live state into the result must do so inside a scope.
#[doc(hidden)]
#[must_use = "the scope lasts as long as this value"]
pub struct DeferredBuilds;

impl DeferredBuilds {
    pub fn enter() -> Self {
        DEFERRED_BUILD_DEPTH.with(|depth| depth.set(depth.get() + 1));
        Self
    }

    fn active() -> bool {
        DEFERRED_BUILD_DEPTH.with(|depth| depth.get() > 0)
    }

    /// Leaves the scope, and if it was the outermost one, builds every element
    /// under `root` that is still waiting for its first build.
    pub fn finish(self, root: &dyn Element, ctx: &BuildContext) {
        // Walk while the scope is still entered: what the walk builds converts
        // more widgets into elements, and those wait too, until the walk reaches
        // them. Leaving first would reset the count of what is waiting.
        if DEFERRED_BUILD_DEPTH.with(|depth| depth.get() == 1) {
            build_pending_subtree(root, ctx);
        }
        drop(self);
    }
}

impl Drop for DeferredBuilds {
    fn drop(&mut self) {
        DEFERRED_BUILD_DEPTH.with(|depth| {
            depth.set(depth.get() - 1);
            if depth.get() == 0 {
                // Whatever is left was dropped with a discarded subtree.
                DEFERRED_BUILD_PENDING.with(|pending| pending.set(0));
            }
        });
    }
}

/// Builds the elements under `root` that were created in a [`DeferredBuilds`]
/// scope and never adopted a live state, top down.
///
/// Each element is entered through its own rebuild scope, as the carry walk does,
/// so a state it provides to its descendants is in the context they build in.
fn build_pending_subtree(root: &dyn Element, ctx: &BuildContext) {
    if DEFERRED_BUILD_PENDING.with(|pending| pending.get()) == 0 {
        return;
    }
    root.with_rebuild_context(ctx, &mut |ctx| {
        if let Some(stateful) = root
            .option_any()
            .and_then(|element| element.downcast_ref::<StatefulElement>())
        {
            stateful.build_pending(ctx);
        }
        for child in structural_children(root) {
            build_pending_subtree(child, ctx);
        }
    });
}

/// Stands where the child of a stateful element will be until its first build.
struct PendingChild;

impl VisitorElement for PendingChild {}

impl Element for PendingChild {
    fn name(&self) -> &'static str {
        "PendingChild"
    }
}
impl Drawable for PendingChild {
    fn update(&self, _ctx: &BuildContext) {}
}
impl LayoutElement for PendingChild {}
impl EventElement for PendingChild {}
impl Rebuildable for PendingChild {}

pub struct StatefulElement {
    child: SyncChild,
    /// Created under a [`DeferredBuilds`] scope and not built yet: `child` is a
    /// [`PendingChild`] until the carry adopts a live state into this element or
    /// the scope builds it.
    pending: Cell<bool>,
    /// The old carrier the elements below this one were last carried from, and when; see
    /// `StateCarrier::carried_below_from`.
    carried_below_from: Cell<Option<(usize, u64)>>,
    /// The old element whose child the adoption carried the keyed states of this one's
    /// child from, and when; see `StateCarrier::keyed_carried_below_from`.
    keyed_carried_below_from: Cell<Option<(usize, u64)>>,
    /// Marked when this element (or its state's own `set_state`) requests a
    /// rebuild. Wrapped in `RefCell` so `adopt_state_from` can *repoint* it to
    /// the OLD element's flag during reconciliation, see `adopt_state_from`
    /// for why the live element must share the flag the preserved state's
    /// captured updater flips.
    pub dirty: RefCell<Rc<Cell<bool>>>,
    pub(crate) dirty_source: RefCell<Rc<DirtySource>>,
    rebuild_fn: SyncRebuildFn,
    /// Monotonically increasing generation counter. Incremented on each rebuild
    /// so that multiple `set_state` calls between frames only trigger one
    /// rebuild.
    rebuild_generation: Cell<u64>,
    /// The generation at which the last rebuild was performed.
    last_rebuilt_generation: Cell<u64>,
    /// Last invalidation generation whose descendant rebuild work was visited.
    /// Clean stateful elements can skip their retained subtree until a state,
    /// dependency, or explicit dirty mark advances the generation.
    rebuild_invalidation_generation: Cell<u64>,
    /// Shared revision incremented whenever a queued state mutation is applied.
    /// Used to disambiguate duplicate keyed copies retained by transitions.
    state_revision: RefCell<Rc<Cell<u64>>>,
    // #[cfg(debug_assertions)]
    debug_name: Cell<&'static str>,
    pub key: Option<crate::key::Key>,
    /// This element's own state cell, type-erased, so a reconciling element can
    /// hand it to the live element's `adopt_config_fn` for a config refresh.
    state_any: SyncStateAny,
    state_sender: SyncStateAny,
    /// [`inspect_state`] for the type of `state_any`. Only a debug build can be
    /// inspected, so only it keeps this.
    #[cfg(debug_assertions)]
    inspect_state: fn(&dyn Any, &mut InspectProperties),
    /// Copies widget configuration from another element's state (passed as
    /// `&dyn Any`) into this element's live state via
    /// `State::adopt_config_from`.
    ///
    /// This element-side lease is the only strong owner of the updater slot
    /// during ordinary native operation; copied updaters do not keep it alive.
    state_storage: RefCell<StateStorage>,
    adopt_config_fn: SyncAdoptConfigFn,
    /// Set after a recovered reconciliation failure so later queued updates do
    /// not touch a state cell that reconciliation has already consumed.
    failed: Rc<Cell<bool>>,
    failure: Rc<FailureState>,
}

impl StatefulElement {
    #[inline]
    pub fn boxed(self) -> AnyElement {
        Element::boxed(self)
    }
}

impl StatefulElement {
    /// Converts a stateful widget into an element while containing lifecycle
    /// panics to this widget subtree in unwind-enabled builds.
    #[doc(hidden)]
    pub fn from_widget<W: Widget + 'static, S: State<W>>(
        widget: W,
        ctx: &BuildContext,
        debug_name: &'static str,
        key: Option<crate::key::Key>,
    ) -> AnyElement {
        match recover_operation(debug_name, BuildPhase::KeyedState, || {
            Self::try_new_with_identity::<W, S>(widget, ctx, debug_name, key)
        }) {
            Ok(Ok((element, _updater))) => element.boxed(),
            Ok(Err(diagnostic)) | Err(diagnostic) => diagnostic.into_error_element(),
        }
    }

    /// Create a new StatefulElement from a stateful widget and its state type.
    /// Returns the element and a StateUpdater that can be used in callbacks.
    pub fn new_with_name<W: Widget + 'static, S: State<W>>(
        widget: W,
        ctx: &BuildContext,
        debug_name: &'static str,
        key: Option<crate::key::Key>,
    ) -> (Self, StateUpdater<S>) {
        Self::try_new_with_identity::<W, S>(widget, ctx, debug_name, key)
            .unwrap_or_else(|diagnostic| panic!("{diagnostic}"))
    }

    pub fn new<W: Widget + 'static, S: State<W>>(
        widget: W,
        ctx: &BuildContext,
    ) -> (Self, StateUpdater<S>) {
        Self::try_new_with_identity::<W, S>(widget, ctx, "Unknown", None)
            .unwrap_or_else(|diagnostic| panic!("{diagnostic}"))
    }

    fn try_new_with_identity<W: Widget + 'static, S: State<W>>(
        widget: W,
        ctx: &BuildContext,
        debug_name: &'static str,
        key: Option<crate::key::Key>,
    ) -> Result<(Self, StateUpdater<S>), PanicDiagnostic> {
        let state = recover_operation(debug_name, BuildPhase::CreateState, || {
            S::create(widget)
        })?;

        if KeyedStateScope::is_active()
            && let Some(key_ref) = key.as_ref()
            && let Some(live) = lookup_keyed_state(key_ref, debug_name){
            let fresh_state = Rc::new(SyncState(UnsafeCell::new(Some(state))));
            let fresh_state_any: Rc<dyn Any> = fresh_state;
            if let Err(diagnostic) = recover_operation(debug_name, BuildPhase::AdoptConfig, || {
                (live.adopt_config_fn)(fresh_state_any.as_ref())
            }) {
                live.failed.set(true);
                live.dirty_source.clear();
                let diagnostic = diagnostic.with_site(key_ref.diagnostic_site());
                live.failure.record(&diagnostic);
                return Err(diagnostic);
            }

            let child = (live.rebuild_fn)(ctx);
            // Built from the live state, mutations applied: what the shared flag said was left to
            // do is done. Left set, the pass over the replaced subtree built it again, and
            // then again for every level of keyed elements above.
            live.dirty_source.clear();
            // The second way to make a keyed element; see `KeyedWatch`.
            note_keyed_stateful_made();
            return recover_operation(debug_name, BuildPhase::KeyedState, || {
                let element = StatefulElement {
                    child: SyncChild(UnsafeCell::new(child)),
                    dirty: RefCell::new(live.dirty),
                    dirty_source: RefCell::new(live.dirty_source),
                    rebuild_fn: SyncRebuildFn(UnsafeCell::new(live.rebuild_fn)),
                    rebuild_generation: Cell::new(0),
                    last_rebuilt_generation: Cell::new(0),
                    rebuild_invalidation_generation: Cell::new(u64::MAX),
                    state_revision: RefCell::new(live.state_revision),
                    debug_name: Cell::new(debug_name),
                    key,
                    state_any: SyncStateAny(UnsafeCell::new(live.state_any)),
                    #[cfg(debug_assertions)]
            inspect_state: inspect_state::<W, S>,
                    state_sender: SyncStateAny(UnsafeCell::new(live.state_sender)),
                    state_storage: RefCell::new(live.state_storage),
                    adopt_config_fn: SyncAdoptConfigFn(UnsafeCell::new(live.adopt_config_fn)),
                    failed: live.failed,
                    failure: live.failure,
                    pending: Cell::new(false),
                    carried_below_from: Cell::new(None),
                    keyed_carried_below_from: Cell::new(None),
                };
                let updater = element
                    .state_updater()
                    .expect("keyed state registry contained a state of the wrong type");
                register_keyed_state(&element);
                (element, updater)
            });
        }

        let dirty = Rc::new(Cell::new(false));
        let build_consumer = BuildConsumer::new(dirty.clone());
        let dirty_source = build_consumer.dirty_source();

        let tx = Rc::new(StateMutationQueue::default());

        let state_cell = Rc::new(SyncState(UnsafeCell::new(Some(state))));
        let state_revision = Rc::new(Cell::new(0));
        let failure = Rc::new(FailureState::default());
        let failed = Rc::new(Cell::new(false));

        // The updater is created before the first build: `build` receives it through
        // its `StateView`, so the state never has to store it.
        let (state_storage, init_updater) = StateUpdater::with(
            tx.clone(),
            state_cell.clone(),
            dirty_source.clone(),
            failure.clone(),
            ctx.window().key(),
        );

        // Inside a rebuild the first build waits for the carry, and mounting waits
        // with it; see `DeferredBuilds`.
        let defer_first_build = DeferredBuilds::active();
        if !defer_first_build {
            // Safety: single-threaded, we are the only accessor during construction.
            let s = unsafe {
                (&mut *state_cell.0.get())
                    .as_mut()
                    .expect("State was consumed before initialization")
            };
            recover_operation(debug_name, BuildPhase::InitState, || {
                s.init_state();
                s.on_mount(init_updater);
            })?;
        }

        let state_for_build = state_cell.clone();
        let revision_for_rebuild = state_revision.clone();
        let mutations_for_rebuild = tx.clone();
        let consumer_for_rebuild = build_consumer.clone();
        let failure_for_rebuild = failure.clone();
        let failed_for_rebuild = failed.clone();
        let dirty_source_for_rebuild = dirty_source.clone();
        // Owned by the closure, which follows the state wherever it is adopted.
        let unmounted = Cell::new(defer_first_build);
        let rebuild_fn: Rc<RebuildCallBack> = Rc::new(move |ctx| {
            if let Some(error) = failure_for_rebuild.error_element() {
                return error;
            }
            if unmounted.replace(false) {
                let mounted = ctx.with_current(|| {
                    recover_operation(debug_name, BuildPhase::InitState, || {
                        // Safety: single-threaded, and the state is not borrowed
                        // before its first build.
                        let s = unsafe {
                            (&mut *state_for_build.0.get())
                                .as_mut()
                                .expect("State was consumed before initialization")
                        };
                        s.init_state();
                        s.on_mount(init_updater);
                    })
                });
                if let Err(diagnostic) = mounted {
                    return recover_failure(
                        &failure_for_rebuild,
                        &failed_for_rebuild,
                        &dirty_source_for_rebuild,
                        diagnostic,
                    );
                }
            }
            // Drain all pending mutations before rebuilding.
            let mutation_result =
                recover_operation(debug_name, BuildPhase::ApplyStateMutation, || {
                    let s = unsafe {
                        (&mut *state_for_build.0.get())
                            .as_mut()
                            .expect("State has already been consumed during reconciliation")
                    };
                    mutations_for_rebuild.drain_into(s, || {
                        revision_for_rebuild.fetch_add(1);
                    });
                });
            if let Err(diagnostic) = mutation_result {
                return recover_failure(
                    &failure_for_rebuild,
                    &failed_for_rebuild,
                    &dirty_source_for_rebuild,
                    diagnostic,
                );
            }
            ctx.with_build_consumer(consumer_for_rebuild.clone(), |ctx| {
                let view = StateView::new(init_updater);
                let child_widget =
                    match recover_operation(debug_name, BuildPhase::Build, || S::build(view, ctx)) {
                        Ok(widget) => widget,
                        Err(diagnostic) => {
                            return recover_failure(
                                &failure_for_rebuild,
                                &failed_for_rebuild,
                                &dirty_source_for_rebuild,
                                diagnostic,
                            )
                        }
                    };
                match recover_operation(debug_name, BuildPhase::ToElement, || {
                    Widget::to_element(child_widget, ctx)
                })
                {
                    Ok(element) => element,
                    Err(diagnostic) => recover_failure(
                        &failure_for_rebuild,
                        &failed_for_rebuild,
                        &dirty_source_for_rebuild,
                        diagnostic,
                    ),
                }
            })
        });

        let child = if defer_first_build {
            PendingChild.boxed()
        } else {
            let view = StateView::new(init_updater);
            ctx.with_build_consumer(build_consumer, |ctx| {
                let child_widget =
                    recover_operation(debug_name, BuildPhase::Build, || S::build(view, ctx))?;
                recover_operation(debug_name, BuildPhase::ToElement, || {
                    Widget::to_element(child_widget, ctx)
                })
            })?
        };

        // Type-erased handle to this element's state, plus a closure that can
        // pull configuration out of *another* element's state (of the same
        // `S` type) into this one. Together these let reconciliation
        // refresh a preserved live state's widget props without
        // `StatefulElement` being generic over `W`.
        let state_any: Rc<dyn Any> = state_cell.clone();
        let state_sender: Rc<dyn Any> = Rc::new(init_updater);
        let state_for_config = state_cell.clone();
        let key_for_config = key.clone();
        let adopt_config_fn: Rc<AdoptConfigCallBack> = Rc::new(move |new_any: &dyn Any| {
            if let Some(new_cell) = new_any.downcast_ref::<SyncState<S>>() {
                // Safety: single-threaded reconciliation; the live state is not
                // otherwise borrowed while we move the fresh config into it.
                let old_state = unsafe {
                    (&mut *state_for_config.0.get())
                        .as_mut()
                        .unwrap_or_else(|| {
                            panic!(
                                "{}",
                                consumed_state_panic_message(debug_name, key_for_config.as_ref())
                            )
                        })
                };
                let new_state = unsafe { (&mut *new_cell.0.get()).take() };
                if let Some(new_state) = new_state {
                    old_state.adopt_config_from(new_state);
                }
            }
        });
        let updater = init_updater;

        let element = StatefulElement {
            child: SyncChild(UnsafeCell::new(child)),
            dirty: RefCell::new(dirty),
            dirty_source: RefCell::new(dirty_source),
            rebuild_fn: SyncRebuildFn(UnsafeCell::new(rebuild_fn)),
            rebuild_generation: Cell::new(0),
            last_rebuilt_generation: Cell::new(0),
            rebuild_invalidation_generation: Cell::new(u64::MAX),
            state_revision: RefCell::new(state_revision),
            debug_name: Cell::new(debug_name),
            key,
            state_any: SyncStateAny(UnsafeCell::new(state_any)),
            #[cfg(debug_assertions)]
            inspect_state: inspect_state::<W, S>,
            state_sender: SyncStateAny(UnsafeCell::new(state_sender)),
            state_storage: RefCell::new(state_storage),
            adopt_config_fn: SyncAdoptConfigFn(UnsafeCell::new(adopt_config_fn)),
            failed,
            failure,
            pending: Cell::new(defer_first_build),
            carried_below_from: Cell::new(None),
            keyed_carried_below_from: Cell::new(None),
        };
        if defer_first_build {
            DEFERRED_BUILD_PENDING.with(|pending| pending.set(pending.get() + 1));
        }
        if element.key.is_some() {
            note_keyed_stateful_made();
        }

        let element = if KeyedStateScope::is_active() {
            recover_operation(debug_name, BuildPhase::KeyedState, || {
                register_keyed_state(&element);
                element
            })?
        } else {
            element
        };

        Ok((element, updater))
    }

    /// Check if this element needs a rebuild and perform it if so.
    ///
    /// Uses element reconciliation: before replacing the child, tries to update
    /// it in-place via `try_update_element`. If the child's type and key
    /// match the new element's, the child is updated without replacement,
    /// preserving nested `StatefulElement` state, GPU resources, and
    /// reducing allocations.
    ///
    /// Before rebuilding itself, this method first walks the existing child
    /// tree to let any nested `StatefulElement`s rebuild independently.
    /// This avoids destroying and recreating the entire subtree when only a
    /// deeply-nested element's state has changed.
    /// Builds the child this element has not built yet, the way a rebuild would.
    ///
    /// A no-op unless the element was created under a [`DeferredBuilds`] scope and
    /// has neither adopted a live state nor been built since.
    fn build_pending(&self, ctx: &BuildContext) {
        if !self.pending.replace(false) {
            return;
        }
        DEFERRED_BUILD_PENDING.with(|pending| pending.set(pending.get().saturating_sub(1)));
        self.dirty.borrow().set(true);
        self.rebuild_if_dirty(ctx);
    }

    pub fn rebuild_if_dirty(&self, ctx: &BuildContext) {
        if self.pending.get() {
            self.build_pending(ctx);
            return;
        }
        #[cfg(feature = "frame-stats")]
        crate::rebuild_stats::record_stateful_check();
        let invalidation_generation =
            crate::components::element::rebuild_invalidation_generation();
        let dirty = self.dirty.borrow().get();
        if !dirty
            && self.rebuild_invalidation_generation.get() == invalidation_generation
        {
            return;
        }
        self.rebuild_invalidation_generation
            .set(invalidation_generation);

        if self.failed.get() {
            self.dirty_source.borrow().clear();
            if let Some(error) = self.failure.error_element() {
                unsafe {
                    *self.child.0.get() = error;
                }
            }
            return;
        }
        if !self.dirty.borrow().get() {
            // A clean ancestor does not participate in reconciliation, so avoid
            // scanning its entire subtree solely to populate the keyed-state
            // registry. Any dirty descendant enters its own scope when reached.
            let child = unsafe { &*self.child.0.get() };
            Self::propagate_rebuild(child.as_ref(), ctx);
            return;
        }

        let keyed_state_scope = KeyedStateScope::enter();
        if keyed_state_scope.owns_registry {
            register_keyed_state(self);
            let existing_child = unsafe { &*self.child.0.get() };
            register_keyed_subtree(existing_child.as_ref());
        }

        // Coalesce: only rebuild once per generation bump.
        let current_gen = self.rebuild_generation.get();
        let last = self.last_rebuilt_generation.get();
        if current_gen == last && !self.dirty.borrow().get() {
            return;
        }

        // Build the new child element FIRST. Running our own `build` before
        // propagating the rebuild downward ensures any inherited state this
        // element provides via `ctx.insert_state` (e.g. a `Navigator` inserting
        // its `NavigatorController`) is re-published into the *current* frame's
        // context before descendants rebuild and look it up.
        //
        // Otherwise a nested consumer rebuilt during `propagate_rebuild`, such
        // as a header calling `NavigatorController::of` on a window resize,
        // where `mark_needs_rebuild` dirties the whole tree and the frame's
        // `BuildContext` starts with an empty `inherited_states` map, would
        // look up state the provider has not re-inserted yet this frame and
        // panic ("No Navigator found in context").
        // Elements the new child is converted into wait for the carry below before
        // they build; see `DeferredBuilds`.
        let deferred = DeferredBuilds::enter();
        let keyed = KeyedWatch::start();
        // Only this rebuild may leave a retained part with an unchanged hash alone, and only
        // when nothing but this element's own state updates asked for it; see
        // `DirtySource::begin_local_rebuild`. An adoption or a first build never gets here. What
        // was skipped is made up for below if anything was published meanwhile.
        let skipped_marks = crate::widget::child_builder::SkippedMarks::open();
        let _local = self.dirty_source.borrow().begin_local_rebuild();
        let new_child = {
            #[cfg(feature = "frame-stats")]
            crate::rebuild_stats::record_stateful_build();
            aimer_element::note_build();
            let rf = unsafe { &*self.rebuild_fn.0.get() };
            rf(ctx)
        };
        let keyed_in_new = !keyed.made_none();

        // The nested dirty elements of the existing subtree are not rebuilt in
        // place first: the subtree is about to be replaced, so what they would
        // build is dropped. Their state reaches the new child through the carry
        // below, which applies what was queued for it, and what the new child
        // shares with the old one, a retained part, is rebuilt where it now
        // stands, after the install.

        // Carry live state from nested StatefulElements in the old tree into the
        // freshly-built new tree before replacing. This preserves runtime state
        // (e.g. selected tab index, scroll position) across the rebuild.
        let child_reconciliation = recover_operation(
            self.debug_name.get(),
            BuildPhase::ReconcileChildren,
            || {
                let old_child = unsafe { &*self.child.0.get() };
                // Only the subtree below this element is replaced, and it is
                // registered again below, so the index of dirty paths outside
                // it stays valid: the next pass then walks the path to what
                // changed and not the whole tree.
                crate::components::element::preserving_dirty_paths(|| {
                    if keyed_in_new {
                        crate::components::element::reconcile_carried_tree(
                            old_child.as_ref(),
                            new_child.as_ref(),
                            ctx,
                        );
                    } else {
                        crate::components::element::reconcile_carried_tree_skipping_keyed(
                            old_child.as_ref(),
                            new_child.as_ref(),
                            ctx,
                        );
                    }
                });
            },
        );
        if let Err(diagnostic) = child_reconciliation {
            // The reconciliation stopped half way, so what it left in the index
            // cannot be trusted.
            crate::components::element::invalidate_dirty_paths();
            let error = {
                let dirty_source = self.dirty_source.borrow();
                recover_failure(
                    &self.failure,
                    &self.failed,
                    &dirty_source,
                    diagnostic,
                )
            };
            unsafe {
                *self.child.0.get() = error;
            }
            return;
        }

        // Install the newly-built child, replacing the old subtree.
        // Safety: single-threaded rendering pipeline; old_child is not used past this
        // point.
        unsafe {
            *self.child.0.get() = new_child;
        }

        self.dirty_source.borrow().clear();
        self.rebuild_generation.fetch_add(1);
        self.last_rebuilt_generation
            .set(self.rebuild_generation.get());

        // Whatever the carry left unbuilt is built before this returns.
        let installed = unsafe { &*self.child.0.get() };
        deferred.finish(installed.as_ref(), ctx);
        // Before the pass below, which rebuilds what these marks reach.
        skipped_marks.finish();
        crate::components::element::rebuild_replaced_subtree(installed.as_ref(), ctx);
    }

    /// Walk the element tree and rebuild any nested dirty `StatefulElement`s.
    /// This is called on the *existing* child tree so that inner stateful
    /// widgets can update in-place without the parent having to reconstruct
    /// the whole subtree.
    fn propagate_rebuild(element: &dyn Element, ctx: &BuildContext) {
        element.rebuild_if_dirty(ctx);
    }
}

#[doc(hidden)]
pub use crate::components::element::{carry_child_state, carry_stateful};

fn element_children(element: &dyn Element) -> smallvec::SmallVec<[&dyn Element; 8]> {
    crate::components::element::structural_children(element)
}

impl StatefulElement {
    fn state_updater<S: 'static>(&self) -> Option<StateUpdater<S>> {
        let sender_any = unsafe { (&*self.state_sender.0.get()).clone() };
        let sender = sender_any.downcast::<StateUpdater<S>>().ok()?;
        Some(*sender)
    }

    /// Returns true if this element is marked dirty.
    pub fn is_dirty(&self) -> bool {
        self.dirty.borrow().get()
    }

    /// Adopt the live state from another `StatefulElement` of the same widget
    /// type.
    ///
    /// Transfers the `rebuild_fn` (which captures the state cell and mutation
    /// channel), inherits the `debug_name`, and marks this element dirty so
    /// `rebuild_if_dirty` re-generates the child tree from the preserved state
    /// on the next frame.
    ///
    /// Called by `update_from_widget` when a parent's reconciliation replaces
    /// an entire subtree, without this, a freshly-constructed
    /// `StatefulElement` (with `current_index: 0`) would shadow the live
    /// one (with `current_index: 2`).
    pub(crate) fn adopt_state_from(&self, old: &StatefulElement, ctx: &BuildContext) {
        // A retained child reaches the walk from both trees, so the element it
        // is asked to adopt from can be itself. Its state never left, and the
        // borrows below would collide with themselves.
        if std::ptr::eq(self, old) {
            return;
        }
        if self.failed.get()
            || old.failed.get()
            || self.failure.is_failed()
            || old.failure.is_failed()
        {
            if let Some(message) = self.failure.message().or_else(|| old.failure.message()) {
                self.failure.record_message(message.clone());
                old.failure.record_message(message);
                self.failed.set(true);
                self.dirty_source.borrow().clear();
                if let Some(error) = self.failure.error_element() {
                    unsafe {
                        *self.child.0.get() = error;
                    }
                }
            }
            return;
        }
        // Keyed construction can already reuse the live element's state cell
        // before the replacement enters the general tree walk. In that case
        // the fresh element has already adopted its configuration, and taking
        // the shared cell here would alias the live mutable state.
        let self_state = unsafe { &*self.state_any.0.get() };
        let old_state = unsafe { &*old.state_any.0.get() };
        if Rc::ptr_eq(self_state, old_state) {
            return;
        }
        // A name and a key say which element a state *was*, not what it holds.
        // Generic widgets share one name across their type parameters (every
        // `Provider<W>` is "Provider"), so a replaced subtree can pair an
        // element with one whose state is another type entirely. Taking over
        // that rebuild closure would make this element build from a state that
        // is not its own — here, with the old provider's handle under the new
        // subtree — so a state of another kind stays where it is, as the
        // configuration hook below already assumes.
        if Any::type_id(&**self_state) != Any::type_id(&**old_state) {
            return;
        }
        // From here this element takes the live state, so the first build it was
        // waiting for would run on a state about to be replaced: it never happens.
        let was_pending = self.pending.replace(false);
        if was_pending {
            DEFERRED_BUILD_PENDING.with(|pending| pending.set(pending.get().saturating_sub(1)));
        }
        // Safety: called only from `update_from_widget` during single-threaded
        // reconciliation, before the new element is visible to any other code.
        unsafe {
            // The rebuild closure captures the state cell and mutation channel.
            // Replacing it makes this element's build() read from the live state.
            // println!("adopt_state_from casting raw ptr");
            *self.rebuild_fn.0.get() = (*old.rebuild_fn.0.get()).clone();
        }
        // Inherit the name so future reconciliation still matches.
        self.debug_name.set(old.debug_name.get());

        // Adopt the OLD element's dirty flag so the *live* element
        *self.dirty.borrow_mut() = old.dirty.borrow().clone();
        *self.dirty_source.borrow_mut() = old.dirty_source.borrow().clone();
        *self.state_revision.borrow_mut() = old.state_revision.borrow().clone();

        // Refresh the *configuration* stored in the preserved live state from
        // the freshly-built element. We keep `old`'s state cell (its runtime
        // state, hover, scroll offset, selected tab, animation progress, …),
        // but that same cell also holds whatever props the widget copied from
        // its parent at `create_state` time (e.g. a `TextButton`'s `style` /
        // `hover_style` / `on_press`, a selected/disabled flag). Without this
        // refresh a widget re-emitted with different props after a parent
        // rebuild (a window resize, a parent `set_state`) would keep rendering
        // its *stale* props, the classic symptom being a tab whose highlight
        // stays stuck on the initially-selected button even though the live
        // selection moved on. `self` is the fresh element and carries the
        // up-to-date config in its state; hand it to `old`'s config hook.
        //
        // NOTE: this MUST run before we repoint `self.state_any` below, because
        // it uses `self`'s own (freshly-built) state as the *source* of the new
        // config.
        {
            // Safety: single-threaded reconciliation.
            let fresh_state: &dyn Any = unsafe { &*self.state_any.0.get() }.as_ref();
            let old_adopt = unsafe { &*old.adopt_config_fn.0.get() };
            if let Err(diagnostic) = recover_operation(
                self.debug_name.get(),
                BuildPhase::AdoptConfig,
                || old_adopt(fresh_state),
            ) {
                let diagnostic = match self.key.as_ref().or(old.key.as_ref()) {
                    Some(key) => diagnostic.with_site(key.diagnostic_site()),
                    None => diagnostic,
                };
                self.failure.record(&diagnostic);
                old.failure.record(&diagnostic);
                unsafe {
                    *self.child.0.get() = diagnostic.into_error_element();
                }
                old.failed.set(true);
                self.failed.set(true);
                self.dirty_source.borrow().clear();
                let cur_gen = self.rebuild_generation.get();
                self.last_rebuilt_generation.set(cur_gen);
                return;
            }
        }

        // Keep the live slot owner before dropping this element's candidate
        // storage. The candidate updater is only a temporary configuration
        // value; the preserved state and updater must continue to resolve the
        // old live slot after adoption.
        let live_storage = old.state_storage.borrow().clone_for_reconciliation();

        // Repoint this element's config-refresh machinery at the OLD state cell,
        // matching the `rebuild_fn` we just adopted. `rebuild_fn` now reads
        // `old`'s cell, but `self` was constructed with `state_any` /
        // `adopt_config_fn` bound to its OWN (now-orphaned) fresh cell. If we
        // left them pointing there, a *subsequent* reconcile that uses `self` as
        // the `old` side, which a single window resize does trigger (the eager
        // rebuild below reconciles this subtree, and the follow-up
        // `carry_child_state` pass reconciles it again), would refresh the
        // ORPHANED cell while the live `rebuild_fn` keeps reading `old`'s cell,
        // so the freshly-built config would never reach what actually renders
        // and the selected/highlight styling would freeze on a stale value.
        // Safety: single-threaded reconciliation; not otherwise borrowed here.
        unsafe {
            *self.state_any.0.get() = (*old.state_any.0.get()).clone();
            *self.state_sender.0.get() = (*old.state_sender.0.get()).clone();
            *self.adopt_config_fn.0.get() = (*old.adopt_config_fn.0.get()).clone();
        }
        *self.state_storage.borrow_mut() = live_storage;

        // Materialize the adopted state *immediately*, during reconciliation,
        // do not defer to the next `draw`.
        //
        // The child we were constructed with was built from this widget's
        // *initial* state (e.g. `current_index: 0`). Merely flagging `dirty` and
        // waiting for `draw` → `rebuild_if_dirty` to regenerate it is not
        // enough: on a window resize the rebuilt element is frequently *culled*
        // by a scroll viewport (its `draw`, and hence `rebuild_if_dirty`, never
        // runs) or sits behind a wrapper whose rebuild cascade, which walks
        // `visit_children`, never reaches it (containers such as `Container`
        // and `Row`/`Column` expose their children only through
        // `event_children`). In those cases the adopted `rebuild_fn` would never
        // execute and the user's state would silently snap back to the initial
        // value. Regenerating the child here, against the current
        // `BuildContext`, guarantees the live state is reflected regardless of
        // whether this element is ever drawn.
        // No scope is opened here: this runs inside a walk it does not own, which
        // may still have nested pairs to adopt. If a `rebuild_if_dirty` enclosing
        // the walk opened one, the elements this converts wait like any others and
        // that rebuild builds what is left once its carry is done; if none did, they
        // are built now, as they always were.
        let keyed = KeyedWatch::start();
        let new_child = {
            let rf = unsafe { &*self.rebuild_fn.0.get() };
            // The child placed here is new content, so no placement may skip it;
            // see `without_placement_skip`.
            crate::components::element::without_placement_skip(|| rf(ctx))
        };
        // A child that holds no keyed element has no keyed state to be handed anything.
        let keyed_in_new = !keyed.made_none();
        // Carry what only the old subtree knows into the new one.
        //
        // If this element built its child when it was created, that child came from
        // the fresh state the live one has just replaced, and it is what `new_child`
        // is paired with: the keyed pass over the whole tree already carried keyed
        // states into it, and this hands them on. Its unkeyed stateful states are
        // fresh, so they are not adopted; the live state of those elements is carried
        // by the walk that called this, against the real old subtree.
        //
        // If the first build was deferred there is no such child, and the old child
        // takes its place: the keyed states below it are found by key, and the
        // positional pairs are left to the caller's walk as before.
        let child_reconciliation = recover_operation(
            self.debug_name.get(),
            BuildPhase::ReconcileChildren,
            || {
                if was_pending {
                    if keyed_in_new {
                        let old_child = unsafe { &*old.child.0.get() };
                        crate::components::element::carry_candidate_keyed_state(
                            old_child.as_ref(),
                            new_child.as_ref(),
                            ctx,
                        );
                    }
                } else {
                    let old_child = unsafe { &*self.child.0.get() };
                    if keyed_in_new {
                        crate::components::element::reconcile_carried_candidate_tree(
                            old_child.as_ref(),
                            new_child.as_ref(),
                            ctx,
                        );
                    } else {
                        crate::components::element::reconcile_carried_candidate_tree_skipping_keyed(
                            old_child.as_ref(),
                            new_child.as_ref(),
                            ctx,
                        );
                    }
                }
            },
        );
        if let Err(diagnostic) = child_reconciliation {
            let diagnostic = match self.key.as_ref().or(old.key.as_ref()) {
                Some(key) => diagnostic.with_site(key.diagnostic_site()),
                None => diagnostic,
            };
            // The old child and old state owner remain installed. The candidate
            // subtree is discarded below, while the diagnostic makes the
            // failed handoff visible and prevents either element from being
            // treated as a healthy future source of state.
            self.failure.record(&diagnostic);
            old.failure.record(&diagnostic);
            self.failed.set(true);
            old.failed.set(true);
            self.dirty_source.borrow().clear();
            old.dirty_source.borrow().clear();
            unsafe {
                *self.child.0.get() = diagnostic.into_error_element();
            }
            let cur_gen = self.rebuild_generation.get();
            self.last_rebuilt_generation.set(cur_gen);
            return;
        }
        // The keyed states of the new child were carried from the old child just now, pair
        // for pair; `carry_state_below_keyed` need not look for them again.
        if was_pending {
            self.keyed_carried_below_from.set(Some((
                old as *const StatefulElement as *const () as usize,
                crate::components::element::element_tree_generation(),
            )));
        }
        // Install the newly-built child, replacing the old subtree.
        // Safety: single-threaded reconciliation; old child is not used past this
        // point.
        unsafe {
            *self.child.0.get() = new_child;
        }

        // The adopted state has already been materialized with the current
        // context. Leaving it dirty would rebuild the replacement again while
        // its ancestors are still reconciling, producing fresh nested state
        // that can overwrite the live subtree.
        self.dirty_source.borrow().clear();
        let cur_gen = self.rebuild_generation.get();
        self.last_rebuilt_generation.set(cur_gen);
    }
}

fn lookup_keyed_state(key: &crate::key::Key, debug_name: &'static str) -> Option<LiveKeyedState> {
    KEYED_STATE_REGISTRY.with(|registry| {
        let registry = registry.borrow();
        let entry = registry.get(&(key.clone(), debug_name))?;
        let failed = entry.failed.upgrade()?;
        if failed.get() {
            return None;
        }
        let failure = entry.failure.upgrade()?;
        if failure.is_failed() {
            return None;
        }
        Some(LiveKeyedState {
            rebuild_fn: entry.rebuild_fn.upgrade()?,
            dirty: entry.dirty.upgrade()?,
            dirty_source: entry.dirty_source.upgrade()?,
            failed,
            failure,
            state_revision: entry.state_revision.upgrade()?,
            state_any: entry.state_any.upgrade()?,
            state_sender: entry.state_sender.upgrade()?,
            state_storage: StateStorage::from_owner(entry.state_owner.upgrade()?),
            adopt_config_fn: entry.adopt_config_fn.upgrade()?,
        })
    })
}

fn register_keyed_state(element: &StatefulElement) {
    let Some(key) = element.key.clone() else {
        return;
    };
    let rebuild_fn = unsafe { (&*element.rebuild_fn.0.get()).clone() };
    let state_any = unsafe { (&*element.state_any.0.get()).clone() };
    let state_sender = unsafe { (&*element.state_sender.0.get()).clone() };
    let state_owner = element.state_storage.borrow().downgrade();
    let adopt_config_fn = unsafe { (&*element.adopt_config_fn.0.get()).clone() };
    let failed = element.failed.clone();
    let failure = element.failure.clone();
    KEYED_STATE_REGISTRY.with(|registry| {
        let mut registry = registry.borrow_mut();
        let existing_failed = registry
            .get(&(key.clone(), element.debug_name.get()))
            .and_then(|entry| entry.failed.upgrade())
            .is_some_and(|failed| failed.get());
        if !existing_failed
            && registry
            .get(&(key.clone(), element.debug_name.get()))
            .and_then(|entry| entry.state_revision.upgrade())
            .is_some_and(|revision| revision.get() >= element.state_revision.borrow().get())
        {
            return;
        }
        registry.insert(
            (key, element.debug_name.get()),
            KeyedStateEntry {
                rebuild_fn: Rc::downgrade(&rebuild_fn),
                dirty: Rc::downgrade(&element.dirty.borrow()),
                dirty_source: Rc::downgrade(&element.dirty_source.borrow()),
                failed: Rc::downgrade(&failed),
                failure: Rc::downgrade(&failure),
                state_revision: Rc::downgrade(&element.state_revision.borrow()),
                state_any: Rc::downgrade(&state_any),
                state_sender: Rc::downgrade(&state_sender),
                state_owner,
                adopt_config_fn: Rc::downgrade(&adopt_config_fn),
            },
        );
    });
}

/// Registers the live state of every keyed stateful element at or below `element`, in preorder.
///
/// The order decides which of two states of one key and equal revision is kept, so it is part of
/// the contract. Children are visited in place: nothing here needs a list of them, and building
/// one for every node of the subtree was a measurable share of a rebuild.
fn register_keyed_subtree(element: &dyn Element) {
    if element.is_stateful_element()
        && let Some(stateful) = element
            .option_any()
            .and_then(|value| value.downcast_ref::<StatefulElement>())
    {
        register_keyed_state(stateful);
    }
    element.structural_children(&mut |child| register_keyed_subtree(child));
}

impl Drawable for StatefulElement {
    // Walking a state owner again rebuilds its child only if it is dirty, which
    // is a change a recorded subtree notices through the generations; what else
    // it holds that moves has to ask for frames, and a frame request counts
    // against the subtree.
    #[inline]
    fn reusable_walk(&self) -> bool {
        true
    }

    fn update(&self, ctx: &BuildContext) {
        self.rebuild_if_dirty(ctx);
        // Safety: single-threaded rendering pipeline
        let child = unsafe { &*self.child.0.get() };
        // A rebuild replaces the child, which is given this same context.
        if self.dirty_source.borrow().expects_task_rebuild()
            && let Some(child_id) = child.element_id()
        {
            aimer_element::remember_rebuild_context(child_id, ctx);
        }

        // The retained tree draws the generated child through its own render
        // nodes; this element only keeps the state owner's subtree current.
        // `child.update` follows, so the child may be spared the forward when
        // it will sync its own geometry there.
        {
            let _promise = aimer_element::ChildUpdateFollows::enter(true);
            child.forward_paint_geometry(ctx);
        }
        child.update(ctx);
    }

    #[inline]
    fn paints_nothing(&self) -> bool {
        true
    }

    fn can_paint(&self, _ctx: &BuildContext) -> bool {
        // This wrapper owns state and rebuilds its child, but paints nothing.
        true
    }

    fn paint(&self, ctx: &BuildContext) {
        let canvas = aimer_canvas::Canvas::of(ctx);
        canvas.finish();
    }

    #[inline]
    fn paint_bounds(&self, ctx: &BuildContext) -> Option<ResolvedSize> {
        // A state owner is visually transparent. Preserve a child's
        // viewport-sized render bounds instead of expanding the wrapper to
        // the child's scrollable content extent.
        unsafe { &*self.child.0.get() }.paint_bounds(ctx)
    }

    #[inline]
    fn paint_outsets(&self, ctx: &BuildContext) -> Option<[f32; 4]> {
        unsafe { &*self.child.0.get() }.paint_outsets(ctx)
    }

    #[inline]
    fn painted_offset(&self) -> (f32, f32) {
        unsafe { &*self.child.0.get() }.painted_offset()
    }

    #[inline]
    fn child_geometry(
        &self,
        ctx: &BuildContext,
        child: &dyn aimer_widget::Element,
    ) -> Option<(
        aimer_cupid::draw_cmd::Rect,
        Option<aimer_cupid::draw_cmd::Rect>,
    )> {
        unsafe { &*self.child.0.get() }.child_geometry(ctx, child)
    }

    #[inline]
    fn child_geometry_at(
        &self,
        ctx: &BuildContext,
        child: &dyn aimer_widget::Element,
        child_index: usize,
    ) -> Option<(
        aimer_cupid::draw_cmd::Rect,
        Option<aimer_cupid::draw_cmd::Rect>,
    )> {
        unsafe { &*self.child.0.get() }
            .child_geometry_at(ctx, child, child_index)
    }

    #[inline]
    fn child_context_at<'a>(
        &self,
        ctx: &aimer_widget::base::BuildContext<'a>,
        child: &dyn aimer_widget::Element,
        child_index: usize,
    ) -> Option<aimer_widget::base::BuildContext<'a>> {
        unsafe { &*self.child.0.get() }
            .child_context_at(ctx, child, child_index)
    }

    #[inline]
    fn sync_paint_geometry(&self, ctx: &BuildContext) {
        let child = unsafe { &*self.child.0.get() };
        child.forward_paint_geometry(ctx);
    }

}

impl VisitorElement for StatefulElement {
    fn visit_children<'a>(&self, visitor: &mut dyn FnMut(&'a dyn Element)) {
        // Safety: single-threaded rendering pipeline
        let child = unsafe { &*self.child.0.get() };
        visitor(child.as_ref());
    }


    fn element_type_id(&self) -> std::any::TypeId {
        std::any::TypeId::of::<StatefulElement>()
    }

    fn reconciliation_key(&self) -> Option<&crate::Key> {
        self.key.as_ref()
    }

    fn event_children<'a>(&'a self, visitor: &mut dyn FnMut(&'a dyn Element)) {
        // The generated child is the ordinary event child. Stateful elements
        // are retained wrappers, not forwarding boundaries; routing it again
        // from `on_event_with_context` would deliver every pointer event twice.
        let child = unsafe { &*self.child.0.get() };
        visitor(child.as_ref());
    }
}

impl Element for StatefulElement {
    fn name(&self) -> &'static str {
        self.debug_name.get()
    }

    #[cfg(debug_assertions)]
    fn inspect(&self, properties: &mut InspectProperties) {
        // Safety: single-threaded rendering pipeline; see `inspect_state`.
        let state = unsafe { &*self.state_any.0.get() };
        (self.inspect_state)(state.as_ref(), properties);
    }
}

impl EventElement for StatefulElement {
    fn event_tree_role(&self) -> EventTreeRole {
        EventTreeRole::Transparent
    }

    fn on_event(&self, _event: &ElementEvent) -> EventResult {
        EventResult::ignored()
    }
}

impl LayoutElement for StatefulElement {
    fn pos(&self) -> Option<Vec2d> {
        unsafe { &*self.child.0.get() }.pos()
    }

    fn size(&self) -> Option<Size> {
        unsafe { &*self.child.0.get() }.size()
    }

    fn computed_size(&self, ctx: &BuildContext) -> ResolvedSize {
        unsafe { &*self.child.0.get() }.computed_size(ctx)
    }

    fn content_size(&self, ctx: &BuildContext) -> ResolvedSize {
        unsafe { &*self.child.0.get() }.content_size(ctx)
    }
    #[inline]
    fn is_absent(&self) -> bool {
        unsafe { &*self.child.0.get() }.is_absent()
    }

    fn flex(&self) -> Option<f32> {
        unsafe { &*self.child.0.get() }.flex()
    }
    fn get_size_from_child(&self) -> Option<Size> {
        unsafe { &*self.child.0.get() }.get_size_from_child()
    }
    fn invalidate_layout(&self) {
        unsafe { &*self.child.0.get() }.invalidate_layout();
    }
    fn pos_start_end(&self) -> Option<(Vec2d, Vec2d)> {
        unsafe { &*self.child.0.get() }.pos_start_end()
    }
}

impl crate::components::element::StateCarrier for StatefulElement {
    #[inline]
    fn carrier_key(&self) -> Option<&crate::key::Key> {
        self.key.as_ref()
    }

    #[inline]
    fn carrier_name(&self) -> &'static str {
        self.debug_name.get()
    }

    #[inline]
    fn carrier_revision(&self) -> u64 {
        self.state_revision.borrow().get()
    }

    fn adopt_state_from(&self, old: &dyn crate::components::element::StateCarrier, ctx: &BuildContext) {
        // A carrier is only ever paired with one of its own kind.
        if let Some(old) = old.as_any().downcast_ref::<StatefulElement>() {
            StatefulElement::adopt_state_from(self, old, ctx);
        }
    }

    #[inline]
    fn as_element(&self) -> &dyn Element {
        self
    }

    #[inline]
    fn as_any(&self) -> &dyn Any {
        self
    }

    #[inline]
    fn carried_below_from(&self) -> Option<(usize, u64)> {
        self.carried_below_from.get()
    }

    #[inline]
    fn set_carried_below_from(&self, old: usize, generation: u64) {
        self.carried_below_from.set(Some((old, generation)));
    }
    #[inline]
    fn keyed_carried_below_from(&self) -> Option<(usize, u64)> {
        self.keyed_carried_below_from.get()
    }

    #[inline]
    fn set_keyed_carried_below_from(&self, old: usize, generation: u64) {
        self.keyed_carried_below_from.set(Some((old, generation)));
    }
}

impl crate::components::rebuildable::SelfRebuilding for StatefulElement {
    #[inline]
    fn is_dirty(&self) -> bool {
        self.dirty.borrow().get()
    }

    #[inline]
    fn set_rebuild_path(&self, path: &[crate::ElementId]) {
        self.dirty_source.borrow().set_path(path);
    }

    #[inline]
    fn set_rebuild_path_if_missing(&self, path: &[crate::ElementId]) {
        self.dirty_source.borrow().set_path_if_missing(path);
    }

    #[inline]
    fn reads_inherited_context(&self) -> bool {
        self.dirty_source.borrow().reads_context()
    }
}

impl Rebuildable for StatefulElement {
    fn rebuild_if_dirty(&self, ctx: &BuildContext) {
        StatefulElement::rebuild_if_dirty(self, ctx);
    }

    fn option_any(&self) -> Option<&dyn Any> {
        Some(self)
    }

    fn is_stateful_element(&self) -> bool {
        true
    }

    #[inline]
    fn self_rebuilding(&self) -> Option<&dyn crate::components::rebuildable::SelfRebuilding> {
        Some(self)
    }

    #[inline]
    fn state_carrier(&self) -> Option<&dyn crate::components::element::StateCarrier> {
        Some(self)
    }

    fn mark_needs_rebuild(&self) {
        let _mark = crate::components::element::begin_rebuild_mark();
        crate::components::element::with_rebuild_invalidation(|| {
            // Safety: single-threaded rendering pipeline.
            let child = unsafe { &*self.child.0.get() };
            let carries_child_state = child.is_carry_state();
            if !carries_child_state {
                let source = self.dirty_source.borrow();
                // A placement only needs to reach builds that observed inherited
                // context; this one read none, so it cannot differ from last time.
                if !(crate::components::element::placement_mark_active()
                    && !source.reads_context())
                {
                    source.mark();
                }
            }
            child.mark_needs_rebuild();
            if carries_child_state {
                // The child owns the rebuildable state, but custom carrying
                // elements do not publish a path for their own dirty work.
                // Explicit recursive marks therefore use the safe fallback.
                crate::components::element::invalidate_dirty_paths();
            }
        });
    }
}

#[cfg(test)]
mod keyed_pass_tests;
#[cfg(test)]
mod rebuild_scope_tests;

#[cfg(test)]
mod tests {
    #[test]
    fn public_updater_is_copy_without_a_copy_state_bound() {
        struct NonCopyState(#[allow(dead_code)] String);
        fn assert_copy<T: Copy>() {}
        assert_copy::<StateUpdater<NonCopyState>>();
    }

    use std::panic::AssertUnwindSafe;

    use aimer_events::pointer::{PointerButton, PointerInfo};

    use super::*;
    use crate::{EventDispatcher, StatelessElement};

    #[cfg(not(target_arch = "wasm32"))]
    fn dummy_async_handle() -> tokio::runtime::Handle {
        use std::sync::OnceLock;

        static RUNTIME: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
        let runtime = RUNTIME.get_or_init(|| {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap()
        });
        let _guard = runtime.enter();
        tokio::runtime::Handle::current()
    }

    fn dummy_build_context() -> BuildContext<'static> {
        let canvas = {
            let inner = Box::leak(Box::new(aimer_canvas::InnerCanvas::new()));
            aimer_canvas::FrameCanvas::new(inner)
        };
        BuildContext::new(
            canvas,
            Default::default(),
            1.0,
            Default::default(),
            Default::default(),
            WindowHandle::headless(Default::default(), 1.0),
            #[cfg(not(target_arch = "wasm32"))]
            dummy_async_handle(),
        )
    }

    struct TestLeaf;
    impl VisitorElement for TestLeaf {}

    impl Element for TestLeaf {
        fn name(&self) -> &'static str {
            "TestLeaf"
        }
    }
    impl Drawable for TestLeaf {
        fn update(&self, _ctx: &BuildContext) {}
    }
    impl LayoutElement for TestLeaf {}
    impl EventElement for TestLeaf {}
    impl Rebuildable for TestLeaf {}

    // ─── Mount hooks run for the state that stays, and no other ────────────

    #[derive(Default)]
    struct HookJournal {
        lines: Vec<String>,
        states: u32,
        updaters: Vec<StateUpdater<HookedState>>,
    }

    impl HookJournal {
        fn take(journal: &Rc<RefCell<Self>>) -> Vec<String> {
            std::mem::take(&mut journal.borrow_mut().lines)
        }
    }

    #[derive(Clone, Copy, Default)]
    struct HookPlan {
        panics_on_init: bool,
        bumps_on_mount: bool,
    }

    struct Hooked {
        journal: Rc<RefCell<HookJournal>>,
        label: u32,
        plan: HookPlan,
    }

    struct HookedState {
        journal: Rc<RefCell<HookJournal>>,
        label: u32,
        count: u32,
        plan: HookPlan,
        number: u32,
    }

    impl HookedState {
        fn log(&self, what: &str) {
            self.journal.borrow_mut().lines.push(format!("{what} {}", self.number));
        }
    }

    impl Widget for Hooked {
        fn to_element(self, ctx: &BuildContext) -> AnyElement {
            StatefulElement::from_widget::<Self, HookedState>(self, ctx, "Hooked", None)
        }
    }

    impl State<Hooked> for HookedState {
        fn create(widget: Hooked) -> Self {
            let number = {
                let mut journal = widget.journal.borrow_mut();
                journal.states += 1;
                journal.states
            };
            let state = HookedState {
                journal: widget.journal,
                label: widget.label,
                count: 0,
                plan: widget.plan,
                number,
            };
            state.log("create");
            state
        }

        fn init_state(&mut self) {
            assert!(BuildContext::try_current().is_ok(), "init_state needs the current context");
            if self.plan.panics_on_init {
                panic!("state initialization failed");
            }
            self.log("init");
        }

        fn on_mount(&mut self, updater: StateUpdater<Self>) {
            assert!(updater.mounted());
            self.log("mount");
            self.journal.borrow_mut().updaters.push(updater);
            if self.plan.bumps_on_mount {
                updater.set_state(|state| state.count += 100);
            }
        }

        fn adopt_config_from(&mut self, new: Self) {
            self.journal
                .borrow_mut()
                .lines
                .push(format!("adopt {} from {}", self.number, new.number));
            self.label = new.label;
        }

        fn build(this: StateView<Self>, _ctx: &BuildContext) -> impl Widget {
            this.journal.borrow_mut().lines.push(format!(
                "build {} count={} label={}",
                this.number, this.count, this.label
            ));
            TestLeafWidget
        }
    }

    struct TestLeafWidget;
    impl Widget for TestLeafWidget {
        fn to_element(self, _ctx: &BuildContext) -> AnyElement {
            TestLeaf.boxed()
        }
    }

    struct HookParent {
        journal: Rc<RefCell<HookJournal>>,
        shows_child: bool,
        plan: HookPlan,
    }

    struct HookParentState {
        journal: Rc<RefCell<HookJournal>>,
        shows_child: bool,
        label: u32,
        plan: HookPlan,
    }

    impl Widget for HookParent {
        fn to_element(self, ctx: &BuildContext) -> AnyElement {
            StatefulElement::from_widget::<Self, HookParentState>(self, ctx, "HookParent", None)
        }
    }

    impl State<HookParent> for HookParentState {
        fn create(widget: HookParent) -> Self {
            HookParentState {
                journal: widget.journal,
                shows_child: widget.shows_child,
                label: 1,
                plan: widget.plan,
            }
        }

        fn build(this: StateView<Self>, _ctx: &BuildContext) -> impl Widget {
            if this.shows_child {
                Hooked { journal: this.journal.clone(), label: this.label, plan: this.plan }.boxed()
            } else {
                TestLeafWidget.boxed()
            }
        }
    }

    fn mount_hook_parent(
        ctx: &BuildContext,
        shows_child: bool,
        plan: HookPlan,
    ) -> (Rc<RefCell<HookJournal>>, StatefulElement, StateUpdater<HookParentState>) {
        let journal = Rc::new(RefCell::new(HookJournal::default()));
        let (element, updater) = StatefulElement::new_with_name::<HookParent, HookParentState>(
            HookParent { journal: journal.clone(), shows_child, plan },
            ctx,
            "HookParent",
            None,
        );
        (journal, element, updater)
    }

    #[test]
    fn a_parent_rebuild_runs_no_mount_hook_for_the_state_it_discards() {
        let ctx = dummy_build_context();
        let (journal, parent, updater) = mount_hook_parent(&ctx, true, HookPlan::default());
        assert_eq!(
            HookJournal::take(&journal),
            ["create 1", "init 1", "mount 1", "build 1 count=0 label=1"]
        );
        let child = journal.borrow().updaters[0];
        child.set_state(|state| state.count = 5);
        parent.rebuild_if_dirty(&ctx);
        HookJournal::take(&journal);

        for label in 2..4 {
            updater.set_state(move |state| state.label = label);
            parent.rebuild_if_dirty(&ctx);
        }

        assert_eq!(
            HookJournal::take(&journal),
            [
                "create 2", "adopt 1 from 2", "build 1 count=5 label=2",
                "create 3", "adopt 1 from 3", "build 1 count=5 label=3",
            ]
        );
        assert_eq!(journal.borrow().updaters.len(), 1);
        assert!(child.try_set_state(|_| {}).is_some());
    }

    #[test]
    fn a_stateless_parent_rebuild_runs_no_mount_hook_for_the_state_it_discards() {
        let ctx = dummy_build_context();
        let journal = Rc::new(RefCell::new(HookJournal::default()));
        let hooked = {
            let journal = journal.clone();
            move |ctx: &BuildContext| {
                Hooked { journal: journal.clone(), label: 1, plan: HookPlan::default() }.to_element(ctx)
            }
        };
        // The first mount is inside a build, as it is in an application.
        let first = ctx.with_current(|| hooked(&ctx));
        let parent = StatelessElement::new(first, hooked, None, "HookStateless");
        HookJournal::take(&journal);

        parent.mark_needs_rebuild();
        parent.rebuild_if_dirty(&ctx);

        let lines = HookJournal::take(&journal);
        assert!(
            !lines.iter().any(|line| line.starts_with("init") || line.starts_with("mount")),
            "{lines:?}"
        );
        assert!(lines.iter().any(|line| line.starts_with("adopt 1 from")), "{lines:?}");
        assert_eq!(journal.borrow().updaters.len(), 1);
    }

    #[test]
    fn a_state_that_first_appears_in_a_rebuild_is_mounted_once_before_it_builds() {
        let ctx = dummy_build_context();
        let (journal, parent, updater) = mount_hook_parent(&ctx, false, HookPlan::default());
        assert!(HookJournal::take(&journal).is_empty());

        updater.set_state(|state| state.shows_child = true);
        parent.rebuild_if_dirty(&ctx);

        assert_eq!(
            HookJournal::take(&journal),
            ["create 1", "init 1", "mount 1", "build 1 count=0 label=1"]
        );
        let child = journal.borrow().updaters[0];
        child.set_state(|state| state.count = 7);
        parent.rebuild_if_dirty(&ctx);
        assert_eq!(HookJournal::take(&journal), ["build 1 count=7 label=1"]);
    }

    #[test]
    fn a_mutation_queued_while_mounting_in_a_rebuild_is_in_the_first_build() {
        let ctx = dummy_build_context();
        let plan = HookPlan { bumps_on_mount: true, ..HookPlan::default() };
        let (journal, parent, updater) = mount_hook_parent(&ctx, false, plan);

        updater.set_state(|state| state.shows_child = true);
        parent.rebuild_if_dirty(&ctx);

        assert_eq!(
            HookJournal::take(&journal),
            ["create 1", "init 1", "mount 1", "build 1 count=100 label=1"]
        );
    }

    #[test]
    fn a_panic_while_mounting_in_a_rebuild_is_contained() {
        let ctx = dummy_build_context();
        let plan = HookPlan { panics_on_init: true, ..HookPlan::default() };
        let (journal, parent, updater) = mount_hook_parent(&ctx, false, plan);

        updater.set_state(|state| state.shows_child = true);
        parent.rebuild_if_dirty(&ctx);

        fn has_error(element: &dyn Element) -> bool {
            element.name() == "ErrorWidget"
                || crate::components::element::structural_children(element)
                    .into_iter()
                    .any(has_error)
        }
        assert!(has_error(&parent));
        assert_eq!(HookJournal::take(&journal), ["create 1"]);
    }

    #[allow(dead_code)]
    struct PaintCountWidget {
        draws: Rc<Cell<usize>>,
        paints: Rc<Cell<usize>>,
    }

    #[allow(dead_code)]
    struct PaintCountElement {
        draws: Rc<Cell<usize>>,
        paints: Rc<Cell<usize>>,
    }

    impl Widget for PaintCountWidget {
        fn to_element(self, _ctx: &BuildContext) -> AnyElement {
            PaintCountElement {
                draws: self.draws,
                paints: self.paints,
            }
            .boxed()
        }
    }

    impl VisitorElement for PaintCountElement {}

    impl Element for PaintCountElement {
        fn name(&self) -> &'static str {
            "PaintCountElement"
        }
    }

    impl Drawable for PaintCountElement {
        fn update(&self, _ctx: &BuildContext) {
            self.draws.set(self.draws.get() + 1);
        }

    }

    impl LayoutElement for PaintCountElement {
        fn is_layout_stable(&self) -> bool {
            true
        }
    }

    impl EventElement for PaintCountElement {}
    impl Rebuildable for PaintCountElement {}

    #[allow(dead_code)]
    struct PaintCountState {
        draws: Rc<Cell<usize>>,
        paints: Rc<Cell<usize>>,
    }

    #[allow(dead_code)]
    struct PaintCountStateful {
        draws: Rc<Cell<usize>>,
        paints: Rc<Cell<usize>>,
    }

    impl Widget for PaintCountStateful {
        fn to_element(self, ctx: &BuildContext) -> AnyElement {
            StatefulElement::from_widget::<Self, PaintCountState>(self, ctx, "PaintCountStateful", None)
        }
    }

    impl State<PaintCountStateful> for PaintCountState {
        fn create(widget: PaintCountStateful) -> Self {
            PaintCountState {
                draws: widget.draws,
                paints: widget.paints,
            }
        }

        fn build(this: StateView<Self>, _ctx: &BuildContext) -> impl Widget {
            PaintCountWidget {
                draws: this.draws.clone(),
                paints: this.paints.clone(),
            }
        }
    }

    struct RebuildCountLeaf {
        rebuilds: Rc<Cell<usize>>,
    }

    impl VisitorElement for RebuildCountLeaf {}

    impl Element for RebuildCountLeaf {
        fn name(&self) -> &'static str {
            "RebuildCountLeaf"
        }
    }

    impl Drawable for RebuildCountLeaf {
        fn update(&self, _ctx: &BuildContext) {}
    }

    impl LayoutElement for RebuildCountLeaf {}
    impl EventElement for RebuildCountLeaf {}

    impl Rebuildable for RebuildCountLeaf {
        fn rebuild_if_dirty(&self, _ctx: &BuildContext) {
            self.rebuilds.set(self.rebuilds.get() + 1);
        }
    }

    struct DirtyStateWidget {
        builds: Rc<Cell<usize>>,
    }

    struct DirtyState {
        builds: Rc<Cell<usize>>,
    }

    impl Widget for DirtyStateWidget {
        fn to_element(self, ctx: &BuildContext) -> AnyElement {
            StatefulElement::from_widget::<Self, DirtyState>(self, ctx, "DirtyStateWidget", None)
        }
    }

    impl State<DirtyStateWidget> for DirtyState {
        fn create(widget: DirtyStateWidget) -> Self {
            DirtyState {
                builds: widget.builds,
            }
        }

        fn build(this: StateView<Self>, _ctx: &BuildContext) -> impl Widget {
            this.builds.set(this.builds.get() + 1);
            crate::ErrorWidget::new("state").boxed()
        }
    }

    /// An unkeyed stateful widget that records which of its states built the
    /// subtree that is live.
    ///
    /// Each state takes the next identity from `next_id`, so a state created by
    /// a rebuild is distinguishable from the one it was meant to replace.
    #[derive(Clone)]
    struct InnerProbe {
        next_id: Rc<Cell<usize>>,
        built_by: Rc<Cell<usize>>,
    }

    struct InnerProbeState {
        id: usize,
        built_by: Rc<Cell<usize>>,
    }

    impl State<InnerProbe> for InnerProbeState {
        fn create(widget: InnerProbe) -> Self {
            let id = widget.next_id.get();
            widget.next_id.set(id + 1);
            InnerProbeState {
                id,
                built_by: widget.built_by.clone(),
            }
        }

        fn build(this: StateView<Self>, _ctx: &BuildContext) -> impl Widget {
            this.built_by.set(this.id);
            LeafProbe
        }
    }

    impl Widget for InnerProbe {
        fn to_element(self, ctx: &BuildContext) -> AnyElement {
            StatefulElement::from_widget::<Self, InnerProbeState>(self, ctx, "InnerProbe", None)
        }
    }

    struct LeafProbe;

    impl Widget for LeafProbe {
        fn to_element(self, _ctx: &BuildContext) -> AnyElement {
            TestLeaf.boxed()
        }
    }

    /// One of two interchangeable "pages" below the keyed element, distinguished
    /// only by the name it builds under, the shape a route's pages have.
    #[derive(Clone)]
    struct ProbePage {
        name: &'static str,
        inner: InnerProbe,
    }

    impl Widget for ProbePage {
        fn to_element(self, ctx: &BuildContext) -> AnyElement {
            let inner = self.inner;
            StatelessElement::from_builder(
                ctx,
                // The builder may run again on every rebuild, so each build
                // needs its own copy of the widget the conversion consumes.
                move |ctx| inner.clone().to_element(ctx),
                None,
                self.name,
            )
            .boxed()
        }

        fn name(&self) -> &'static str {
            self.name
        }
    }

    /// A keyed stateful widget standing where a route transition stands: it
    /// keeps its own state by key, and everything below it does not.
    struct KeyedOuter {
        page: ProbePage,
    }

    struct KeyedOuterState {
        page: ProbePage,
    }

    impl State<KeyedOuter> for KeyedOuterState {
        fn create(widget: KeyedOuter) -> Self {
            KeyedOuterState {
                page: widget.page.clone(),
            }
        }

        fn adopt_config_from(&mut self, new: Self) {
            self.page = new.page;
        }

        fn build(this: StateView<Self>, _ctx: &BuildContext) -> impl Widget {
            this.page.clone()
        }
    }

    impl Widget for KeyedOuter {
        fn to_element(self, ctx: &BuildContext) -> AnyElement {
            StatefulElement::from_widget::<Self, KeyedOuterState>(
                self,
                ctx,
                "KeyedOuter",
                Some(crate::key::Key::from("keyed-outer")),
            )
        }
    }

    struct EventProbeWidget {
        events: Rc<Cell<usize>>,
    }

    struct EventProbeState {
        events: Rc<Cell<usize>>,
    }

    struct EventProbeChild {
        events: Rc<Cell<usize>>,
    }

    struct EventProbeElement {
        events: Rc<Cell<usize>>,
    }

    impl Widget for EventProbeWidget {
        fn to_element(self, ctx: &BuildContext) -> AnyElement {
            StatefulElement::from_widget::<Self, EventProbeState>(self, ctx, "EventProbeWidget", None)
        }
    }

    impl State<EventProbeWidget> for EventProbeState {
        fn create(widget: EventProbeWidget) -> Self {
            EventProbeState {
                events: widget.events.clone(),
            }
        }

        fn build(this: StateView<Self>, _ctx: &BuildContext) -> impl Widget {
            EventProbeChild {
                events: this.events.clone(),
            }
        }
    }

    impl Widget for EventProbeChild {
        fn to_element(self, _ctx: &BuildContext) -> AnyElement {
            EventProbeElement {
                events: self.events.clone(),
            }
            .boxed()
        }
    }

    impl VisitorElement for EventProbeElement {}

    impl Element for EventProbeElement {
        fn name(&self) -> &'static str {
            "EventProbeElement"
        }
    }

    impl EventElement for EventProbeElement {
        fn event_tree_role(&self) -> EventTreeRole {
            EventTreeRole::IndexedTarget
        }

        fn on_event(&self, _event: &ElementEvent) -> EventResult {
            self.events.set(self.events.get() + 1);
            EventResult::ignored()
        }
    }

    impl LayoutElement for EventProbeElement {}
    impl Drawable for EventProbeElement {
        fn update(&self, _ctx: &BuildContext) {}
    }
    impl Rebuildable for EventProbeElement {}

    #[test]
    fn stateful_generated_child_receives_each_routed_event_once() {
        let events = Rc::new(Cell::new(0));
        let element = StatefulElement::from_widget::<EventProbeWidget, EventProbeState>(
            EventProbeWidget {
                events: events.clone(),
            },
            &dummy_build_context(),
            "EventProbeWidget",
            None,
        );
        assert_eq!(element.event_tree_role(), EventTreeRole::Transparent);

        let _ = EventDispatcher::new().dispatch(
            &element,
            Vec2d::default(),
            &ElementEvent::PointerMove(PointerInfo::mouse(
                Vec2d::default(),
                PointerButton::Primary,
            )),
        );

        assert_eq!(events.get(), 1);
    }

    struct TraversalElement {
        id: usize,
        children: Vec<AnyElement>,
        visits: Rc<RefCell<Vec<usize>>>,
    }

    impl VisitorElement for TraversalElement {
        fn visit_children<'a>(&'a self, visitor: &mut dyn FnMut(&'a dyn Element)) {
            for child in &self.children {
                visitor(child.as_ref());
            }
        }
    }

    impl Element for TraversalElement {
        fn name(&self) -> &'static str {
            "TraversalElement"
        }
    }

    impl Drawable for TraversalElement {
        fn update(&self, _ctx: &BuildContext) {}
    }

    impl LayoutElement for TraversalElement {}
    impl EventElement for TraversalElement {}

    impl Rebuildable for TraversalElement {
        fn rebuild_if_dirty(&self, ctx: &BuildContext) {
            for child in &self.children {
                child.rebuild_if_dirty(ctx);
            }
        }

        fn is_stateful_element(&self) -> bool {
            self.visits.borrow_mut().push(self.id);
            false
        }
    }

    fn traversal_element(
        id: usize,
        children: Vec<AnyElement>,
        visits: &Rc<RefCell<Vec<usize>>>,
    ) -> AnyElement {
        TraversalElement {
            id,
            children,
            visits: visits.clone(),
        }
        .boxed()
    }

    #[test]
    fn state_updater_rebuilds_only_its_dirty_subtree() {
        let context = dummy_build_context();
        let builds = Rc::new(Cell::new(0));
        let (stateful, updater) = StatefulElement::new_with_name::<DirtyStateWidget, DirtyState>(
            DirtyStateWidget {
                builds: builds.clone(),
            },
            &context,
            "DirtyStateWidget",
            None,
        );
        let clean_rebuilds = Rc::new(Cell::new(0));
        let visits = Rc::new(RefCell::new(Vec::new()));
        let root = TraversalElement {
            id: 0,
            children: vec![
                StatelessElement::wrapper(
                    RebuildCountLeaf {
                        rebuilds: clean_rebuilds.clone(),
                    }
                    .boxed(),
                    None,
                    "CleanSibling",
                )
                .boxed(),
                stateful.boxed(),
            ],
            visits,
        }
        .boxed();

        root.rebuild_if_dirty(&context);
        clean_rebuilds.set(0);
        builds.set(0);

        updater.set_state(|_| {});
        root.rebuild_if_dirty(&context);

        assert_eq!(clean_rebuilds.get(), 0);
        assert_eq!(builds.get(), 1);
    }

    #[derive(Clone, Copy, Eq, PartialEq)]
    enum PanicPhase {
        None,
        CreateState,
        InitState,
        Build,
        ToElement,
        AdoptConfig,
        ChildRuntimeAdoption,
    }

    struct LifecycleWidget {
        phase: PanicPhase,
        updater: Rc<RefCell<Option<StateUpdater<LifecycleState>>>>,
        builds: Rc<Cell<usize>>,
    }

    struct LifecycleState {
        phase: PanicPhase,
        updater: Rc<RefCell<Option<StateUpdater<LifecycleState>>>>,
        builds: Rc<Cell<usize>>,
    }

    struct LifecycleChild {
        panic_in_to_element: bool,
        panic_in_runtime_adoption: bool,
    }

    struct LifecycleChildElement {
        panic_in_runtime_adoption: bool,
    }

    impl Widget for LifecycleChild {
        fn to_element(self, _ctx: &BuildContext) -> AnyElement {
            if self.panic_in_to_element {
                panic!("child conversion failed");
            }
            LifecycleChildElement {
                panic_in_runtime_adoption: self.panic_in_runtime_adoption,
            }
            .boxed()
        }
    }

    impl VisitorElement for LifecycleChildElement {}

    impl Element for LifecycleChildElement {
        fn name(&self) -> &'static str {
            "LifecycleChildElement"
        }
    }

    impl Drawable for LifecycleChildElement {
        fn update(&self, _ctx: &BuildContext) {}
    }

    impl LayoutElement for LifecycleChildElement {}
    impl EventElement for LifecycleChildElement {}

    impl Rebuildable for LifecycleChildElement {
        fn adopt_runtime_state_from(&self, _old: &dyn Element) {
            if self.panic_in_runtime_adoption {
                panic!("child runtime-state adoption failed");
            }
        }
    }

    impl Widget for LifecycleWidget {
        fn to_element(self, ctx: &BuildContext) -> AnyElement {
            StatefulElement::from_widget::<Self, LifecycleState>(self, ctx, "LifecycleWidget", None)
        }
    }

    impl State<LifecycleWidget> for LifecycleState {
        fn create(widget: LifecycleWidget) -> Self {
            if widget.phase == PanicPhase::CreateState {
                panic!("state creation failed");
            }
            LifecycleState {
                phase: widget.phase,
                updater: widget.updater.clone(),
                builds: widget.builds.clone(),
            }
        }

        fn init_state(&mut self) {
            if self.phase == PanicPhase::InitState {
                panic!("state initialization failed");
            }
        }

        fn adopt_config_from(&mut self, new: Self) {
            if new.phase == PanicPhase::AdoptConfig {
                panic!("keyed configuration failed");
            }
            self.phase = new.phase;
        }

        fn build(this: StateView<Self>, _ctx: &BuildContext) -> impl Widget {
            // Tests reach the updater through this slot; the state no longer stores it.
            this.updater.replace(Some(this.updater()));
            this.builds.set(this.builds.get() + 1);
            if this.phase == PanicPhase::Build {
                panic!("state build failed");
            }
            LifecycleChild {
                panic_in_to_element: this.phase == PanicPhase::ToElement,
                panic_in_runtime_adoption: this.phase == PanicPhase::ChildRuntimeAdoption,
            }
        }
    }

    fn lifecycle_widget(phase: PanicPhase) -> LifecycleWidget {
        LifecycleWidget {
            phase,
            updater: Rc::new(RefCell::new(None)),
            builds: Rc::new(Cell::new(0)),
        }
    }

    fn assert_initial_phase_recovers(phase: PanicPhase) {
        let context = dummy_build_context();
        let element = StatefulElement::from_widget::<LifecycleWidget, LifecycleState>(
            lifecycle_widget(phase),
            &context,
            "LifecycleWidget",
            None,
        );
        assert_eq!(element.name(), "ErrorWidget");
    }

    fn has_error_child(element: &dyn Element) -> bool {
        let mut found = false;
        element.visit_children(&mut |child| found |= child.name() == "ErrorWidget");
        found
    }

    #[test]
    fn create_state_panic_becomes_error_element() {
        assert_initial_phase_recovers(PanicPhase::CreateState);
    }

    #[test]
    fn init_state_panic_becomes_error_element() {
        assert_initial_phase_recovers(PanicPhase::InitState);
    }

    #[test]
    fn initial_state_build_panic_becomes_error_element() {
        assert_initial_phase_recovers(PanicPhase::Build);
    }

    #[test]
    fn initial_child_conversion_panic_becomes_error_element() {
        assert_initial_phase_recovers(PanicPhase::ToElement);
    }

    #[test]
    fn child_reconciliation_failure_keeps_the_old_owner_and_rejects_the_candidate() {
        let context = dummy_build_context();
        let (old, old_updater) = StatefulElement::new_with_name::<LifecycleWidget, LifecycleState>(
            lifecycle_widget(PanicPhase::None),
            &context,
            "LifecycleWidget",
            None,
        );
        let (new, candidate_updater) = StatefulElement::new_with_name::<LifecycleWidget, LifecycleState>(
            lifecycle_widget(PanicPhase::ChildRuntimeAdoption),
            &context,
            "LifecycleWidget",
            None,
        );

        let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
            carry_stateful(&old, &new, &context);
        }));

        assert!(result.is_ok(), "child reconciliation failure must be recovered");
        assert!(has_error_child(&new));
        assert_eq!(candidate_updater.try_read(|_| ()), None);
        drop(new);

        assert!(old_updater.read(|state| state.phase == PanicPhase::ChildRuntimeAdoption));
        assert_eq!(old_updater.try_read(|_| ()), None);
    }

    #[test]
    fn rebuild_child_reconciliation_failure_becomes_a_stable_error_element() {
        let context = dummy_build_context();
        let widget = lifecycle_widget(PanicPhase::None);
        let updater_slot = widget.updater.clone();
        let element = StatefulElement::from_widget::<LifecycleWidget, LifecycleState>(widget, &context, "LifecycleWidget", None);
        let updater = updater_slot.borrow().as_ref().unwrap().clone();
        updater.set_state(|state| state.phase = PanicPhase::ChildRuntimeAdoption);

        let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
            element.rebuild_if_dirty(&context);
        }));

        assert!(result.is_ok(), "child reconciliation failure must be recovered");
        assert!(has_error_child(element.as_ref()));
        assert_eq!(updater.try_read(|_| ()), None);
        element.rebuild_if_dirty(&context);
        assert!(has_error_child(element.as_ref()));
    }

    #[test]
    fn queued_mutation_panic_installs_stable_error_child() {
        let context = dummy_build_context();
        let widget = lifecycle_widget(PanicPhase::None);
        let updater_slot = widget.updater.clone();
        let mutation_attempts = Rc::new(Cell::new(0));
        let observed_attempts = mutation_attempts.clone();
        let element = StatefulElement::from_widget::<LifecycleWidget, LifecycleState>(widget, &context, "LifecycleWidget", None);
        let updater = updater_slot.borrow().as_ref().unwrap().clone();
        updater.set_state(move |_| {
            observed_attempts.set(observed_attempts.get() + 1);
            panic!("queued mutation failed");
        });

        element.rebuild_if_dirty(&context);
        assert!(has_error_child(element.as_ref()));
        element.rebuild_if_dirty(&context);
        assert_eq!(
            mutation_attempts.get(),
            1,
            "recovered mutation must not be retried"
        );
    }

    #[test]
    fn stale_rebuild_after_queued_panic_reuses_the_recovery_element() {
        let context = dummy_build_context();
        let widget = lifecycle_widget(PanicPhase::None);
        let updater_slot = widget.updater.clone();
        let element = StatefulElement::from_widget::<LifecycleWidget, LifecycleState>(widget, &context, "LifecycleWidget", None);
        let stateful = element
            .option_any()
            .and_then(|value| value.downcast_ref::<StatefulElement>())
            .expect("element should be stateful");
        let updater = updater_slot.borrow().as_ref().unwrap().clone();
        updater.set_state(|_| panic!("queued mutation failed"));

        let rebuild = unsafe { (&*stateful.rebuild_fn.0.get()).clone() };
        let first = rebuild(&context);
        assert_eq!(first.name(), "ErrorWidget");

        let second = rebuild(&context);
        assert_eq!(
            second.name(),
            "ErrorWidget",
            "stale callbacks must not rebuild the failed state again"
        );
    }

    #[test]
    fn dirty_state_build_panic_installs_stable_error_child() {
        let context = dummy_build_context();
        let widget = lifecycle_widget(PanicPhase::None);
        let updater_slot = widget.updater.clone();
        let builds = widget.builds.clone();
        let element = StatefulElement::from_widget::<LifecycleWidget, LifecycleState>(widget, &context, "LifecycleWidget", None);
        updater_slot
            .borrow()
            .as_ref()
            .unwrap()
            .set_state(|state| state.phase = PanicPhase::Build);

        element.rebuild_if_dirty(&context);
        assert!(has_error_child(element.as_ref()));
        element.rebuild_if_dirty(&context);
        assert_eq!(
            builds.get(),
            2,
            "recovered build must not be retried while clean"
        );
    }

    #[test]
    fn keyed_config_panic_becomes_error_element() {
        let context = dummy_build_context();
        let _scope = KeyedStateScope::enter();
        let key = crate::Key::Value("panic-recovery-key".to_owned());
        let live = StatefulElement::from_widget::<LifecycleWidget, LifecycleState>(
            lifecycle_widget(PanicPhase::None),
            &context,
            "LifecycleWidget",
            Some(key.clone()),
        );
        assert_eq!(live.name(), "LifecycleWidget");

        let recovered = StatefulElement::from_widget::<LifecycleWidget, LifecycleState>(
            lifecycle_widget(PanicPhase::AdoptConfig),
            &context,
            "LifecycleWidget",
            Some(key),
        );
        assert_eq!(recovered.name(), "ErrorWidget");
    }

    #[test]
    fn failed_keyed_reconciliation_does_not_retry_the_live_state() {
        let context = dummy_build_context();
        let _scope = KeyedStateScope::enter();
        let key = crate::Key::Value("consumed-live-state-key".to_owned());
        let live = StatefulElement::from_widget::<LifecycleWidget, LifecycleState>(
            lifecycle_widget(PanicPhase::None),
            &context,
            "LifecycleWidget",
            Some(key.clone()),
        );
        let live_stateful = live
            .option_any()
            .and_then(|value| value.downcast_ref::<StatefulElement>())
            .expect("live element should be stateful");
        let updater = live_stateful
            .state_updater::<LifecycleState>()
            .expect("live element should expose its state updater");
        let live_state = unsafe { &*live_stateful.state_any.0.get() }
            .downcast_ref::<SyncState<LifecycleState>>()
            .expect("live state should have the expected type");
        unsafe {
            (&mut *live_state.0.get()).take();
        }

        let recovered = StatefulElement::from_widget::<LifecycleWidget, LifecycleState>(
            lifecycle_widget(PanicPhase::None),
            &context,
            "LifecycleWidget",
            Some(key),
        );

        assert_eq!(recovered.name(), "ErrorWidget");
        updater.set_state(|_| {});
        live_stateful.rebuild_if_dirty(&context);
        assert!(has_error_child(live.as_ref()));
    }

    #[test]
    fn carried_config_panic_becomes_error_child_with_key_hint() {
        let context = dummy_build_context();
        let key = crate::Key::Value("carry-panic-key".to_owned());
        let old = StatefulElement::from_widget::<LifecycleWidget, LifecycleState>(
            lifecycle_widget(PanicPhase::None),
            &context,
            "LifecycleWidget",
            Some(key.clone()),
        );
        let old_stateful = old
            .option_any()
            .and_then(|value| value.downcast_ref::<StatefulElement>())
            .expect("old element should be stateful");
        let old_state = unsafe { &*old_stateful.state_any.0.get() }
            .downcast_ref::<SyncState<LifecycleState>>()
            .expect("old state should have the expected type");
        unsafe {
            (&mut *old_state.0.get()).take();
        }

        let new = StatefulElement::from_widget::<LifecycleWidget, LifecycleState>(
            lifecycle_widget(PanicPhase::None),
            &context,
            "LifecycleWidget",
            Some(key),
        );

        carry_stateful(old.as_ref(), new.as_ref(), &context);

        assert!(has_error_child(new.as_ref()));
    }

    #[test]
    fn failed_unkeyed_adoption_keeps_the_old_owner_and_rejects_the_candidate() {
        let context = dummy_build_context();
        let (old, old_updater) = StatefulElement::new_with_name::<LifecycleWidget, LifecycleState>(
            lifecycle_widget(PanicPhase::None),
            &context,
            "LifecycleWidget",
            None,
        );
        let (new, candidate_updater) = StatefulElement::new_with_name::<LifecycleWidget, LifecycleState>(
            lifecycle_widget(PanicPhase::AdoptConfig),
            &context,
            "LifecycleWidget",
            None,
        );

        carry_stateful(&old, &new, &context);

        assert!(has_error_child(&new));
        assert_eq!(candidate_updater.try_read(|_| ()), None);
        drop(new);

        assert!(old_updater.read(|state| state.phase) == PanicPhase::None);
        assert_eq!(old_updater.try_read(|_| ()), None);
    }

    struct AlphaWidget;
    struct AlphaState;

    impl Widget for AlphaWidget {
        fn to_element(self, ctx: &BuildContext) -> AnyElement {
            StatefulElement::from_widget::<Self, AlphaState>(self, ctx, "AlphaWidget", None)
        }
    }

    impl State<AlphaWidget> for AlphaState {
        fn create(widget: AlphaWidget) -> Self {
            AlphaState
        }

        fn build(this: StateView<Self>, _ctx: &BuildContext) -> impl Widget {
            state_view_edge::remember_alpha_view(this);
            LeafProbe
        }
    }

    struct BetaWidget;
    struct BetaState;

    impl Widget for BetaWidget {
        fn to_element(self, ctx: &BuildContext) -> AnyElement {
            StatefulElement::from_widget::<Self, BetaState>(self, ctx, "BetaWidget", None)
        }
    }

    impl State<BetaWidget> for BetaState {
        fn create(widget: BetaWidget) -> Self {
            BetaState
        }

        fn build(this: StateView<Self>, _ctx: &BuildContext) -> impl Widget {
            LeafProbe
        }
    }

    /// A shared name and key say which element a state *was*, not what it holds.
    /// Generic widgets reuse one name for every type parameter, so a replaced
    /// subtree pairs elements whose states are different types; neither may take
    /// the other's state.
    #[test]
    fn elements_with_the_same_name_but_another_state_type_keep_their_own_state() {
        let context = dummy_build_context();
        let (old, old_updater) =
            StatefulElement::new_with_name::<AlphaWidget, AlphaState>(AlphaWidget, &context, "Shared", None);
        let (new, new_updater) =
            StatefulElement::new_with_name::<BetaWidget, BetaState>(BetaWidget, &context, "Shared", None);

        carry_stateful(&old, &new, &context);

        assert_eq!(new_updater.try_read(|_: &BetaState| ()), Some(()));
        assert_eq!(old_updater.try_read(|_: &AlphaState| ()), Some(()));
        // Still its own element after the walk: a later pairing would not
        // mistake it for the other widget either.
        new.rebuild_if_dirty(&context);
        old.rebuild_if_dirty(&context);
        assert_eq!(new_updater.try_read(|_: &BetaState| ()), Some(()));
    }

    #[test]
    fn failed_state_reconciliation_does_not_report_a_second_internal_panic() {
        let context = dummy_build_context();
        let key = crate::Key::Value("carry-panic-key".to_owned());
        let old = StatefulElement::from_widget::<LifecycleWidget, LifecycleState>(
            lifecycle_widget(PanicPhase::None),
            &context,
            "LifecycleWidget",
            Some(key.clone()),
        );
        let old_stateful = old
            .option_any()
            .and_then(|value| value.downcast_ref::<StatefulElement>())
            .expect("old element should be stateful");
        let updater = old_stateful
            .state_updater::<LifecycleState>()
            .expect("old element should expose its state updater");
        updater.set_state(|_| {});
        let old_state = unsafe { &*old_stateful.state_any.0.get() }
            .downcast_ref::<SyncState<LifecycleState>>()
            .expect("old state should have the expected type");
        unsafe {
            (&mut *old_state.0.get()).take();
        }

        let new = StatefulElement::from_widget::<LifecycleWidget, LifecycleState>(
            lifecycle_widget(PanicPhase::None),
            &context,
            "LifecycleWidget",
            Some(key),
        );

        carry_stateful(old.as_ref(), new.as_ref(), &context);

        assert!(has_error_child(new.as_ref()));
        updater.set_state(|_| {});
        old_stateful.rebuild_if_dirty(&context);
        assert!(has_error_child(old.as_ref()));
    }

    #[test]
    fn stale_keyed_rebuild_reuses_the_original_recovery_diagnostic() {
        let context = dummy_build_context();
        let _scope = KeyedStateScope::enter();
        let key = crate::Key::Value("stale-rebuild-key".to_owned());
        let live = StatefulElement::from_widget::<LifecycleWidget, LifecycleState>(
            lifecycle_widget(PanicPhase::None),
            &context,
            "LifecycleWidget",
            Some(key.clone()),
        );
        let live_stateful = live
            .option_any()
            .and_then(|value| value.downcast_ref::<StatefulElement>())
            .expect("live element should be stateful");
        let live_state = unsafe { &*live_stateful.state_any.0.get() }
            .downcast_ref::<SyncState<LifecycleState>>()
            .expect("live state should have the expected type");
        unsafe {
            (&mut *live_state.0.get()).take();
        }

        let recovered = StatefulElement::from_widget::<LifecycleWidget, LifecycleState>(
            lifecycle_widget(PanicPhase::None),
            &context,
            "LifecycleWidget",
            Some(key),
        );
        assert_eq!(recovered.name(), "ErrorWidget");

        let rebuild = unsafe { (&*live_stateful.rebuild_fn.0.get()).clone() };
        let stale_child = rebuild(&context);
        let stale_debug = stale_child
            .option_any()
            .and_then(|value| value.downcast_ref::<crate::ErrorElement>())
            .map(|error| format!("{error:?}"))
            .expect("stale rebuild should return an error element");

        assert!(stale_debug.contains("adopt_config_from"), "{stale_debug}");
        assert!(!stale_debug.contains("queued state mutation"), "{stale_debug}");
        assert!(stale_debug.contains("stale-rebuild-key"), "{stale_debug}");
    }

    #[test]
    fn consumed_keyed_state_panic_explains_where_to_check_the_key() {
        let key = crate::Key::Value("duplicate-key".to_owned());

        let message = consumed_state_panic_message("LifecycleWidget", Some(&key));

        assert!(message.contains("LifecycleWidget"));
        assert!(message.contains("duplicate-key"));
        assert!(message.contains("value Value(\"duplicate-key\")"));
        assert!(!message.contains("create_location"));
        assert!(!message.contains(file!()));
        assert!(message.contains("key is created and used"));
        assert!(message.contains("stable and unique"));
    }

    #[test]
    fn consumed_keyed_state_diagnostic_points_to_key_creation() {
        let key = crate::Key::Value("creation-site-key".to_owned());
        let diagnostic = recover_operation("LifecycleWidget", BuildPhase::AdoptConfig, || {
            panic!("{}", consumed_state_panic_message("LifecycleWidget", Some(&key)))
        })
        .expect_err("the consumed-state diagnostic should be recovered");

        let message = diagnostic.with_site(key.diagnostic_site()).to_string();

        assert!(message.contains("at "), "{message}");
        assert!(message.contains(file!()), "{message}");
        assert!(message.contains("let key = crate::Key::Value"), "{message}");
        assert!(message.contains("^"), "{message}");
        assert!(!message.contains("create_location"), "{message}");
    }

    #[test]
    fn keyed_subtree_registration_visits_depth_first_in_child_order() {
        let visits = Rc::new(RefCell::new(Vec::new()));
        let first = traversal_element(
            1,
            vec![
                traversal_element(3, vec![], &visits),
                traversal_element(4, vec![], &visits),
            ],
            &visits,
        );
        let second = traversal_element(2, vec![traversal_element(5, vec![], &visits)], &visits);
        let root = traversal_element(0, vec![first, second], &visits);

        register_keyed_subtree(root.as_ref());

        assert_eq!(*visits.borrow(), vec![0, 1, 3, 4, 2, 5]);
    }

    #[test]
    fn nested_rebuilds_share_one_keyed_subtree_scan() {
        let context = dummy_build_context();
        let visits = Rc::new(RefCell::new(Vec::new()));
        let nested = StatefulElement::from_widget::<LifecycleWidget, LifecycleState>(
            lifecycle_widget(PanicPhase::None),
            &context,
            "NestedLifecycleWidget",
            None,
        );
        let nested_stateful = nested
            .option_any()
            .and_then(|element| element.downcast_ref::<StatefulElement>())
            .unwrap();
        unsafe {
            *nested_stateful.child.0.get() = traversal_element(2, vec![], &visits);
        }

        let outer = StatefulElement::from_widget::<LifecycleWidget, LifecycleState>(
            lifecycle_widget(PanicPhase::None),
            &context,
            "OuterLifecycleWidget",
            None,
        );
        let outer_stateful = outer
            .option_any()
            .and_then(|element| element.downcast_ref::<StatefulElement>())
            .unwrap();
        unsafe {
            *outer_stateful.child.0.get() = traversal_element(1, vec![nested], &visits);
        }
        outer_stateful.dirty.borrow().set(true);

        outer_stateful.rebuild_if_dirty(&context);

        assert_eq!(*visits.borrow(), vec![1, 2, 1]);
    }

    #[test]
    fn clean_stateful_rebuild_skips_keyed_subtree_registration() {
        let context = dummy_build_context();
        let visits = Rc::new(RefCell::new(Vec::new()));
        let outer = StatefulElement::from_widget::<LifecycleWidget, LifecycleState>(
            lifecycle_widget(PanicPhase::None),
            &context,
            "OuterLifecycleWidget",
            None,
        );
        let outer_stateful = outer
            .option_any()
            .and_then(|element| element.downcast_ref::<StatefulElement>())
            .unwrap();
        unsafe {
            *outer_stateful.child.0.get() = traversal_element(1, vec![], &visits);
        }

        outer_stateful.rebuild_if_dirty(&context);

        assert!(visits.borrow().is_empty());
    }

    #[test]
    fn local_mutation_queue_preserves_order_and_accepts_reentrant_updates() {
        let queue: Rc<StateMutationQueue<Vec<i32>>> = Rc::new(StateMutationQueue::default());
        let nested_queue = queue.clone();
        let mut state = Vec::new();

        queue.push(Box::new(move |state| {
            state.push(1);
            nested_queue.push(Box::new(|state| state.push(3)));
        }));
        queue.push(Box::new(|state| state.push(2)));

        assert_eq!(queue.drain_into(&mut state, || {}), 3);
        assert_eq!(state, vec![1, 2, 3]);
        assert_eq!(queue.drain_into(&mut state, || {}), 0);
    }

    /// A keyed element is found by key, so it keeps its state wherever it
    /// reappears, but the subtree it rebuilds from that state is built anew,
    /// and what lives below it is unkeyed.
    ///
    /// This is the route transition an application wraps every page in: a theme
    /// change rebuilds the shell above it, and the request the page completed,
    /// an `AsyncBuilder`'s snapshot, must not start over because the switcher
    /// between them was rebuilt.
    #[test]
    fn state_below_a_keyed_element_outlives_a_rebuild_of_its_ancestor() {
        let context = dummy_build_context();
        let built_by = Rc::new(Cell::new(usize::MAX));
        let page = ProbePage {
            name: "ProbePageOne",
            inner: InnerProbe {
                next_id: Rc::new(Cell::new(0)),
                built_by: built_by.clone(),
            },
        };

        let old = KeyedOuter { page: page.clone() }.to_element(&context);
        assert_eq!(built_by.get(), 0, "the first subtree builds from its state");

        let new = KeyedOuter { page: page.clone() }.to_element(&context);
        assert_eq!(built_by.get(), 1, "a fresh subtree builds from fresh state");

        carry_child_state(old.as_ref(), new.as_ref(), &context);

        assert_eq!(
            built_by.get(),
            0,
            "the state below the keyed element was replaced by a fresh one"
        );
    }

    /// The other half of the same rule: a keyed element outlives changes to what
    /// it contains, so what it contains must be free to change.
    ///
    /// One route transition keeps its identity across every route. When the page
    /// inside it is replaced, the outgoing page's state must stay with the
    /// outgoing page, handing it to the page that replaced it would render the
    /// route that was navigated away from.
    #[test]
    fn a_replaced_page_below_a_keyed_element_keeps_its_own_state() {
        let context = dummy_build_context();
        let built_by = Rc::new(Cell::new(usize::MAX));
        let next_id = Rc::new(Cell::new(0));

        let old = KeyedOuter {
            page: ProbePage {
                name: "ProbePageOne",
                inner: InnerProbe {
                    next_id: next_id.clone(),
                    built_by: built_by.clone(),
                },
            },
        }
        .to_element(&context);
        assert_eq!(built_by.get(), 0);

        let new = KeyedOuter {
            page: ProbePage {
                name: "ProbePageTwo",
                inner: InnerProbe {
                    next_id: next_id.clone(),
                    built_by: built_by.clone(),
                },
            },
        }
        .to_element(&context);
        let page_two_state = built_by.get();
        assert_ne!(page_two_state, 0, "the second page builds from its own state");

        carry_child_state(old.as_ref(), new.as_ref(), &context);

        assert_ne!(
            built_by.get(),
            0,
            "the replaced page's state was handed to the page that replaced it"
        );
    }

    #[test]
    fn test_state_updater_empty_panic() {
        let updater: StateUpdater<i32> = StateUpdater::empty();
        let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
            updater.set_state(|_s| {});
        }));
        assert!(result.is_err());

        let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
            updater.read(|_s| {});
        }));
        assert!(result.is_err());
    }

    #[test]
    fn try_operations_on_an_empty_updater_are_quiet_noops() {
        let updater: StateUpdater<i32> = StateUpdater::empty();
        let callback_called = Rc::new(Cell::new(false));
        let callback_called_by_read = callback_called.clone();
        assert_eq!(
            updater.try_read(move |_| {
                callback_called_by_read.set(true);
                1
            }),
            None,
        );
        let callback_called_by_mutation = callback_called.clone();
        assert_eq!(
            updater.try_set_state(move |_| callback_called_by_mutation.set(true)),
            None,
        );
        assert!(updater.try_read_state().is_none());
        assert!(!callback_called.get());
    }

    struct StaleUpdaterWidget;

    struct StaleUpdaterState {
        value: String,
    }

    impl Widget for StaleUpdaterWidget {
        fn to_element(self, ctx: &BuildContext) -> AnyElement {
            StatefulElement::from_widget::<Self, StaleUpdaterState>(self, ctx, "StaleUpdaterWidget", None)
        }
    }

    impl State<StaleUpdaterWidget> for StaleUpdaterState {
        fn create(widget: StaleUpdaterWidget) -> Self {
            Self {
                value: String::from("live"),
            }
        }

        fn build(this: StateView<Self>, _ctx: &BuildContext) -> impl Widget {
            LeafProbe
        }
    }

    #[test]
    fn try_operations_reject_a_copied_updater_after_unmount() {
        let context = dummy_build_context();
        let (element, updater) = StatefulElement::new_with_name::<StaleUpdaterWidget, StaleUpdaterState>(
            StaleUpdaterWidget,
            &context,
            "StaleUpdaterWidget",
            None,
        );
        let copied = updater;

        assert_eq!(copied.try_read(|state| state.value.clone()), Some(String::from("live")));
        assert_eq!(
            copied.try_set_state(|state| state.value.push_str("-updated")),
            Some(()),
        );
        assert_eq!(
            copied.try_set_state(|state| state.value.push_str("-again")),
            Some(()),
        );
        element.rebuild_if_dirty(&context);
        assert_eq!(updater.try_read(|state| state.value.clone()), Some(String::from("live-updated-again")));

        let guard = copied.try_read_state().expect("live state should be readable");

        drop(element);

        assert_eq!(guard.value, "live-updated-again");
        drop(guard);

        let callback_called = Rc::new(Cell::new(false));
        let callback_called_by_mutation = callback_called.clone();
        assert_eq!(
            copied.try_set_state(move |_| callback_called_by_mutation.set(true)),
            None,
        );
        assert!(!callback_called.get());
        assert_eq!(copied.try_read(|_| String::from("unexpected")), None);
        assert!(copied.try_read_state().is_none());
    }

    #[test]
    fn delayed_callback_rejects_all_state_operations_after_native_unmount() {
        let context = dummy_build_context();
        let (element, updater) = StatefulElement::new_with_name::<StaleUpdaterWidget, StaleUpdaterState>(
            StaleUpdaterWidget,
            &context,
            "StaleUpdaterWidget",
            None,
        );
        let read_called = Rc::new(Cell::new(false));
        let mutation_called = Rc::new(Cell::new(false));
        let delayed: Rc<RefCell<Option<Box<dyn FnOnce()>>>> = Rc::new(RefCell::new(None));
        let delayed_callback = delayed.clone();
        let read_called_by_callback = read_called.clone();
        let mutation_called_by_callback = mutation_called.clone();
        delayed_callback.borrow_mut().replace(Box::new(move || {
            assert!(!updater.has_state());
            assert_eq!(
                updater.try_read(move |_| {
                    read_called_by_callback.set(true);
                }),
                None,
            );
            assert_eq!(
                updater.try_set_state(move |_| mutation_called_by_callback.set(true)),
                None,
            );
            assert!(updater.try_read_state().is_none());
        }));

        drop(element);
        delayed
            .borrow_mut()
            .take()
            .expect("delayed callback should be retained")();

        assert!(!read_called.get());
        assert!(!mutation_called.get());
    }

    /// Records what `mounted()` said on each build and each `on_mount`.
    struct MountedProbe {
        seen: Rc<RefCell<Vec<&'static str>>>,
    }

    struct MountedProbeState {
        seen: Rc<RefCell<Vec<&'static str>>>,
    }

    impl Widget for MountedProbe {
        fn to_element(self, ctx: &BuildContext) -> AnyElement {
            StatefulElement::from_widget::<Self, MountedProbeState>(self, ctx, "MountedProbe", None)
        }
    }

    impl State<MountedProbe> for MountedProbeState {
        fn create(widget: MountedProbe) -> Self {
            Self { seen: widget.seen }
        }

        fn on_mount(&mut self, updater: StateUpdater<Self>) {
            self.seen
                .borrow_mut()
                .push(if updater.mounted() { "on_mount: mounted" } else { "on_mount: not mounted" });
        }

        fn build(this: StateView<Self>, _ctx: &BuildContext) -> impl Widget {
            this.seen
                .borrow_mut()
                .push(if this.mounted() { "build: mounted" } else { "build: not mounted" });
            LeafProbe
        }
    }

    #[test]
    fn an_updater_is_mounted_exactly_while_its_element_lives() {
        let context = dummy_build_context();
        let (element, updater) = StatefulElement::new_with_name::<StaleUpdaterWidget, StaleUpdaterState>(
            StaleUpdaterWidget,
            &context,
            "StaleUpdaterWidget",
            None,
        );
        let copied = updater;
        assert!(updater.mounted());
        assert!(copied.mounted(), "a copy answers the same");

        drop(element);

        assert!(!updater.mounted(), "the element is gone");
        assert!(!copied.mounted());
    }

    #[test]
    fn a_handle_that_was_never_filled_is_not_mounted() {
        let updater: StateUpdater<i32> = StateUpdater::empty();
        assert!(!updater.mounted());
    }

    #[test]
    fn mounted_agrees_with_has_state() {
        let context = dummy_build_context();
        let (element, updater) = StatefulElement::new_with_name::<StaleUpdaterWidget, StaleUpdaterState>(
            StaleUpdaterWidget,
            &context,
            "StaleUpdaterWidget",
            None,
        );
        assert_eq!(updater.mounted(), updater.has_state());
        drop(element);
        assert_eq!(updater.mounted(), updater.has_state());
    }

    #[test]
    fn the_view_and_the_hook_see_a_mounted_state_during_the_first_build() {
        let context = dummy_build_context();
        let seen = Rc::new(RefCell::new(Vec::new()));
        let _element = StatefulElement::from_widget::<MountedProbe, MountedProbeState>(
            MountedProbe { seen: seen.clone() },
            &context,
            "MountedProbe",
            None,
        );

        assert_eq!(*seen.borrow(), ["on_mount: mounted", "build: mounted"]);
    }

    #[test]
    fn a_detached_view_is_not_mounted() {
        let state = MountedProbeState { seen: Rc::default() };
        // SAFETY: `state` outlives the view.
        let view = unsafe { StateView::detached(&state) };
        assert!(!view.mounted());
    }

    /// A chain of nested stateful widgets, `depth` levels deep. Every create,
    /// init and build is counted, so what a rebuild costs can be read off.
    #[derive(Default)]
    struct ChainCounts {
        creates: Cell<u32>,
        builds: Cell<u32>,
        /// The latest updater of the level at each depth (index 0 is depth 1).
        updaters: RefCell<Vec<Option<StateUpdater<ChainState>>>>,
    }

    struct ChainWidget {
        depth: usize,
        counts: Rc<ChainCounts>,
    }

    struct ChainState {
        depth: usize,
        /// Set by a test on a live state; only that state can carry it.
        mark: usize,
        counts: Rc<ChainCounts>,
    }

    impl Widget for ChainWidget {
        fn to_element(self, ctx: &BuildContext) -> AnyElement {
            StatefulElement::from_widget::<Self, ChainState>(self, ctx, "ChainWidget", None)
        }
    }

    impl State<ChainWidget> for ChainState {
        fn create(widget: ChainWidget) -> Self {
            widget.counts.creates.set(widget.counts.creates.get() + 1);
            Self { depth: widget.depth, mark: 0, counts: widget.counts }
        }

        fn adopt_config_from(&mut self, new: Self) {
            self.depth = new.depth;
        }

        fn build(this: StateView<Self>, _ctx: &BuildContext) -> impl Widget {
            this.counts.builds.set(this.counts.builds.get() + 1);
            {
                let mut updaters = this.counts.updaters.borrow_mut();
                if updaters.len() < this.depth {
                    updaters.resize(this.depth, None);
                }
                updaters[this.depth - 1] = Some(this.updater());
            }
            if this.depth > 1 {
                ChainWidget { depth: this.depth - 1, counts: this.counts.clone() }.boxed()
            } else {
                LeafProbe.boxed()
            }
        }
    }

    fn chain(depth: usize, counts: &Rc<ChainCounts>, context: &BuildContext) -> AnyElement {
        ChainWidget { depth, counts: counts.clone() }.to_element(context)
    }

    /// Rebuilding the outermost level of a nested chain builds each level exactly
    /// once: `d` builds for `d` levels, and one state created for each level below
    /// the one that rebuilt.
    ///
    /// A child that the rebuild converts into an element does not build until the
    /// carry has had its say. If the carry adopts the live state of the old
    /// element into it, the first build, which would run on a fresh state that is
    /// about to be replaced, never happens, and the live state is built once.
    /// Whatever is still unbuilt when the carry is done is built before the
    /// rebuild returns.
    ///
    /// Without that, every level built a fresh copy of everything below it and then
    /// built again from the live state, `d(d+1)/2` builds. Before the carry also
    /// stopped adopting the fresh state of that throwaway copy it was `2^d - 1`.
    #[test]
    fn rebuilding_a_nested_chain_builds_each_level_once() {
        let context = dummy_build_context();
        for depth in 1..=8u32 {
            let counts = Rc::new(ChainCounts::default());
            let element = chain(depth as usize, &counts, &context);
            assert_eq!(
                (counts.creates.take(), counts.builds.take()),
                (depth, depth),
                "depth {depth}: first build is one create and one build per level"
            );

            let outermost = counts.updaters.borrow()[depth as usize - 1].expect("the outermost level has built");
            outermost.set_state(|_| {});
            element.rebuild_if_dirty(&context);

            assert_eq!(
                (counts.creates.take(), counts.builds.take()),
                (depth - 1, depth),
                "depth {depth}: set_state on the outermost level"
            );
        }
    }

    /// Levels that did not exist before have no live state to adopt, so nothing
    /// replaces the build that was put off. They must still be built by the time
    /// the rebuild returns, or the tree would have elements with no child in it.
    #[test]
    fn a_rebuild_that_adds_nested_levels_builds_every_new_level() {
        let context = dummy_build_context();
        let counts = Rc::new(ChainCounts::default());
        let element = chain(3, &counts, &context);
        counts.creates.take();
        counts.builds.take();

        let outermost = counts.updaters.borrow()[2].expect("the outermost level has built");
        outermost.set_state(|state| state.depth = 5);
        element.rebuild_if_dirty(&context);

        // Three live levels rebuilt once each, two new ones built once each.
        assert_eq!(counts.builds.take(), 5);
        let updaters = counts.updaters.borrow();
        assert_eq!(updaters.len(), 5);
        assert!(
            updaters.iter().all(Option::is_some),
            "every level, old and new, has built and published its updater"
        );
    }

    #[test]
    fn a_nested_chain_keeps_the_state_of_every_level_across_a_rebuild() {
        let context = dummy_build_context();
        let counts = Rc::new(ChainCounts::default());
        let element = chain(4, &counts, &context);

        // Give each level a distinct mark that only its own state can carry.
        let marks: Vec<StateUpdater<ChainState>> = counts
            .updaters
            .borrow()
            .iter()
            .map(|updater| updater.expect("every level has built"))
            .collect();
        for (index, updater) in marks.iter().enumerate() {
            updater.set_state(move |state| state.mark = 100 + index);
        }
        element.rebuild_if_dirty(&context);

        let outermost = counts.updaters.borrow()[3].expect("the outermost level has built");
        outermost.set_state(|_| {});
        element.rebuild_if_dirty(&context);

        // Every level still answers to the same updater it had before, and the
        // marks set on them are still there: nothing was replaced by a fresh state.
        for (index, updater) in marks.iter().enumerate() {
            assert_eq!(
                updater.try_read(|state| state.mark),
                Some(100 + index),
                "level {} lost its state",
                index + 1
            );
        }
    }

    /// The same chain with a key on every level, to see what the keyed walk costs.
    struct KeyedChainWidget {
        depth: usize,
        counts: Rc<ChainCounts>,
    }

    impl Widget for KeyedChainWidget {
        fn to_element(self, ctx: &BuildContext) -> AnyElement {
            let key = crate::Key::Value(format!("chain-{}", self.depth));
            StatefulElement::from_widget::<Self, KeyedChainState>(self, ctx, "KeyedChainWidget", Some(key))
        }
    }

    struct KeyedChainState {
        depth: usize,
        counts: Rc<ChainCounts>,
    }

    impl State<KeyedChainWidget> for KeyedChainState {
        fn create(widget: KeyedChainWidget) -> Self {
            widget.counts.creates.set(widget.counts.creates.get() + 1);
            Self { depth: widget.depth, counts: widget.counts }
        }

        fn adopt_config_from(&mut self, new: Self) {
            self.depth = new.depth;
        }

        fn build(this: StateView<Self>, _ctx: &BuildContext) -> impl Widget {
            this.counts.builds.set(this.counts.builds.get() + 1);
            if this.depth > 1 {
                KeyedChainWidget { depth: this.depth - 1, counts: this.counts.clone() }.boxed()
            } else {
                LeafProbe.boxed()
            }
        }
    }

    /// A keyed element is found by key and reuses its live state when it is
    /// created, so a chain of them never built a level twice: a rebuild of the
    /// outermost costs one build per level and one state created for each level
    /// below it. Pinned so that the unkeyed chain's cost above is not bought with
    /// this one.
    #[test]
    fn rebuilding_a_keyed_nested_chain_builds_each_level_once() {
        let context = dummy_build_context();
        for depth in 1..=8u32 {
            let counts = Rc::new(ChainCounts::default());
            let (element, updater) = StatefulElement::new_with_name::<KeyedChainWidget, KeyedChainState>(
                KeyedChainWidget { depth: depth as usize, counts: counts.clone() },
                &context,
                "KeyedChainWidget",
                Some(crate::Key::Value(format!("chain-{depth}"))),
            );
            assert_eq!((counts.creates.take(), counts.builds.take()), (depth, depth), "depth {depth}: first build");

            updater.set_state(|_| {});
            element.rebuild_if_dirty(&context);

            assert_eq!(
                (counts.creates.take(), counts.builds.take()),
                (depth - 1, depth),
                "depth {depth}: set_state on the outermost level"
            );
        }
    }

    #[test]
    fn has_state_and_unchecked_updates_require_a_live_updater() {
        let context = dummy_build_context();
        let (element, updater) = StatefulElement::new_with_name::<StaleUpdaterWidget, StaleUpdaterState>(
            StaleUpdaterWidget,
            &context,
            "StaleUpdaterWidget",
            None,
        );
        assert!(updater.has_state());

        unsafe {
            updater.set_state_unchecked(|state| state.value.push_str("-unchecked"));
        }
        element.rebuild_if_dirty(&context);
        assert_eq!(updater.try_read(|state| state.value.clone()), Some(String::from("live-unchecked")));
        let unchecked_guard = unsafe { updater.read_state_unchecked() };
        assert_eq!(unchecked_guard.value, "live-unchecked");

        drop(element);
        assert!(!updater.has_state());
        assert_eq!(unchecked_guard.value, "live-unchecked");
        drop(unchecked_guard);
    }

    struct ViewCallsWidget {
        log: Rc<RefCell<Vec<String>>>,
    }

    struct ViewCallsState {
        value: String,
        log: Rc<RefCell<Vec<String>>>,
        builds: Cell<usize>,
    }

    impl Widget for ViewCallsWidget {
        fn to_element(self, ctx: &BuildContext) -> AnyElement {
            StatefulElement::from_widget::<Self, ViewCallsState>(self, ctx, "ViewCallsWidget", None)
        }
    }

    impl State<ViewCallsWidget> for ViewCallsState {
        fn create(widget: ViewCallsWidget) -> Self {
            Self {
                value: String::from("a"),
                log: widget.log,
                builds: Cell::new(0),
            }
        }

        fn build(this: StateView<Self>, _ctx: &BuildContext) -> impl Widget {
            this.builds.set(this.builds.get() + 1);
            let mut log = this.log.borrow_mut();
            log.push(format!(
                "build {} has={} mounted={} read={} try_read={:?} guard={} try_guard={}",
                this.builds.get(),
                this.has_state(),
                this.mounted(),
                this.read(|state| state.value.clone()),
                this.try_read(|state| state.value.clone()),
                this.read_state().value,
                this.try_read_state().is_some(),
            ));
            if this.builds.get() == 1 {
                this.set_state(|state| state.value.push('b'));
                assert_eq!(this.try_set_state(|state| state.value.push('c')), Some(()));
                this.set_state_with(&String::from("d"), |state, suffix| state.value.push_str(&suffix));
                // SAFETY: the element built this view, so the updater is live and
                // its state is neither consumed nor failed, on the UI thread.
                unsafe { this.set_state_unchecked(|state| state.value.push('e')) };
                // SAFETY: as above.
                let guard = unsafe { this.read_state_unchecked() };
                log.push(format!("unchecked guard={}", guard.value));
            }
            LeafProbe
        }
    }

    #[test]
    fn a_state_view_forwards_every_updater_method_in_order() {
        let context = dummy_build_context();
        let log = Rc::new(RefCell::new(Vec::new()));
        let (element, updater) = StatefulElement::new_with_name::<ViewCallsWidget, ViewCallsState>(
            ViewCallsWidget { log: log.clone() },
            &context,
            "ViewCallsWidget",
            None,
        );
        assert_eq!(
            log.borrow()[0],
            "build 1 has=true mounted=true read=a try_read=Some(\"a\") guard=a try_guard=true"
        );
        assert_eq!(log.borrow()[1], "unchecked guard=a");

        // The four mutations queued from `build` run, in order, before the next one.
        element.rebuild_if_dirty(&context);
        assert_eq!(updater.try_read(|state| state.value.clone()), Some(String::from("abcde")));
        assert_eq!(log.borrow().len(), 3, "one coalesced rebuild, not one per mutation");
        assert_eq!(
            log.borrow()[2],
            "build 2 has=true mounted=true read=abcde try_read=Some(\"abcde\") guard=abcde try_guard=true"
        );
    }

    #[test]
    fn a_detached_state_view_is_quiet_for_try_forms_and_panics_for_the_rest() {
        struct Plain(i32);
        let state = Plain(7);
        // SAFETY: `state` outlives the view.
        let view = unsafe { StateView::detached(&state) };

        assert!(!view.has_state());
        assert!(!view.mounted());
        assert_eq!(view.try_read(|state| state.0), None);
        assert!(view.try_read_state().is_none());
        assert_eq!(view.try_set_state(|_| {}), None);

        assert!(std::panic::catch_unwind(AssertUnwindSafe(|| view.set_state(|_| {}))).is_err());
        assert!(std::panic::catch_unwind(AssertUnwindSafe(|| view.set_state_with(&1, |_, _| {}))).is_err());
        assert!(std::panic::catch_unwind(AssertUnwindSafe(|| view.read(|state| state.0))).is_err());
        assert!(std::panic::catch_unwind(AssertUnwindSafe(|| drop(view.read_state()))).is_err());
        // Plain deref reads are unaffected.
        assert_eq!(view.0, 7);
    }

    struct EscapingViewWidget {
        slot: Rc<RefCell<Option<StateView<EscapingViewState>>>>,
    }

    struct EscapingViewState {
        count: i32,
        slot: Rc<RefCell<Option<StateView<EscapingViewState>>>>,
    }

    impl Widget for EscapingViewWidget {
        fn to_element(self, ctx: &BuildContext) -> AnyElement {
            StatefulElement::from_widget::<Self, EscapingViewState>(self, ctx, "EscapingViewWidget", None)
        }
    }

    impl State<EscapingViewWidget> for EscapingViewState {
        fn create(widget: EscapingViewWidget) -> Self {
            Self { count: 1, slot: widget.slot }
        }

        fn build(this: StateView<Self>, _ctx: &BuildContext) -> impl Widget {
            // The view is `Copy + 'static`, so it can be kept past this call.
            *this.slot.borrow_mut() = Some(this);
            LeafProbe
        }
    }

    #[test]
    fn a_state_view_is_copy_static_and_usable_from_a_callback_until_unmount() {
        fn assert_copy_static<T: Copy + 'static>() {}
        assert_copy_static::<StateView<EscapingViewState>>();

        let context = dummy_build_context();
        let slot = Rc::new(RefCell::new(None));
        let (element, _updater) = StatefulElement::new_with_name::<EscapingViewWidget, EscapingViewState>(
            EscapingViewWidget { slot: slot.clone() },
            &context,
            "EscapingViewWidget",
            None,
        );
        let view = slot.borrow().expect("build stores the view");

        // After `build` returned: reads and writes both work through the copy.
        let callback = move || {
            view.set_state(|state| state.count += 10);
        };
        assert_eq!(view.count, 1);
        callback();
        element.rebuild_if_dirty(&context);
        assert_eq!(view.count, 11);
        assert_eq!(view.read(|state| state.count), 11);

        // Once the element is gone the copy refuses instead of reading freed state.
        drop(element);
        assert!(!view.mounted());
        assert_eq!(view.try_read(|state| state.count), None);
        assert_eq!(view.try_set_state(|_| {}), None);
        assert!(std::panic::catch_unwind(AssertUnwindSafe(|| view.count)).is_err());
    }

    mod state_view_edge;

    struct OwnedConfigWidget;

    struct OwnedConfigState {
        config: String,
    }

    impl State<OwnedConfigWidget> for OwnedConfigState {
        fn create(widget: OwnedConfigWidget) -> Self {
            OwnedConfigState {
                config: String::from("new"),
            }
        }

        fn adopt_config_from(&mut self, new: Self) {
            self.config = new.config;
        }

        fn build(this: StateView<Self>, _ctx: &BuildContext) -> impl Widget {
            LeafProbe
        }
    }

    impl Widget for OwnedConfigWidget {
        fn to_element(self, ctx: &BuildContext) -> AnyElement {
            StatefulElement::from_widget::<Self, OwnedConfigState>(self, ctx, "OwnedConfigWidget", None)
        }
    }

    #[test]
    fn adopt_config_from_consumes_the_new_state() {
        let mut state = OwnedConfigState {
            config: String::from("old"),
        };

        state.adopt_config_from(OwnedConfigState {
            config: String::from("new"),
        });

        assert_eq!(state.config, "new");
    }
}

/// Asks for the frame that applies a state update.
///
/// A state update made by a task (a timer firing, a request finishing) belongs
/// to a frame that exists for nothing else, and it rebuilds exactly one
/// subtree, so that frame may be scoped. Any other state update (from input
/// handling, from the middle of a draw, from code that then goes on to change
/// something else) has no such guarantee about what the rest of the frame must
/// do, and keeps the ordinary full frame it always had.
#[inline]
#[doc(hidden)]
pub fn request_state_frame(window: aimer_events::window::WindowKey) {
    aimer_events::window::with_window_scope(window, || {
        if aimer_venus::is_polling_task() {
            request_scoped_frame();
        } else {
            request_animation_frame();
        }
    });
}
