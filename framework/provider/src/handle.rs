//! The owning store and the `Copy` handle that reaches it.

use std::any::type_name;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::marker::PhantomData;
use std::ops::Deref;
use std::rc::{Rc, Weak};

use aimer_rubick::ShareRef;
use aimer_widget::base::{BuildConsumer, BuildContext, WindowHandle};
use aimer_widget::state_slots::{StateStorage, StateUpdaterGeneration};

struct Subscriber<T> {
    consumer: Weak<BuildConsumer>,
    should_notify: Box<dyn FnMut(&T) -> bool>,
}

/// A callback registered with [`ProviderHandle::observe`].
type Observer<T> = Box<dyn FnMut(&Snapshot<T>)>;

/// The value and everyone who follows it, shared by the stores that own it.
struct Shared<T> {
    value: RefCell<Rc<T>>,
    subscribers: RefCell<HashMap<u64, Subscriber<T>>>,
    next_subscriber: Cell<u64>,
    observers: RefCell<Vec<(u64, Observer<T>)>>,
    next_observer: Cell<u64>,
}

impl<T: 'static> Shared<T> {
    fn read(&self) -> Snapshot<T> {
        Snapshot(self.value.borrow().clone())
    }

    fn update(&self, mutation: impl FnOnce(&mut T))
    where
        T: Clone,
    {
        {
            let mut value = self
                .value
                .try_borrow_mut()
                .expect("provider value is already borrowed during an update");
            mutation(Rc::make_mut(&mut value));
        }
        self.notify();
    }

    fn observe(self: &Rc<Self>, observer: impl FnMut(&Snapshot<T>) + 'static) -> Observation {
        let id = self.next_observer.get();
        self.next_observer.set(id.wrapping_add(1));
        self.observers.borrow_mut().push((id, Box::new(observer)));
        let shared = Rc::downgrade(self);
        Observation(Some(Box::new(move || {
            if let Some(shared) = shared.upgrade() {
                shared
                    .observers
                    .borrow_mut()
                    .retain(|(observer, _)| *observer != id);
            }
        })))
    }

    fn notify(&self) {
        {
            let value = self.value.borrow();
            self.subscribers.borrow_mut().retain(|_, subscriber| {
                let Some(consumer) = subscriber.consumer.upgrade() else {
                    return false;
                };
                if (subscriber.should_notify)(value.as_ref()) {
                    consumer.mark_needs_rebuild();
                }
                true
            });
        }
        if !self.observers.borrow().is_empty() {
            let snapshot = self.read();
            for (_, observer) in self.observers.borrow_mut().iter_mut() {
                observer(&snapshot);
            }
        }
    }
}

/// Keeps a [`ProviderHandle::observe`] callback registered; dropping it
/// unregisters the callback.
#[must_use = "the observer is removed as soon as the observation is dropped"]
pub struct Observation(Option<Box<dyn FnOnce()>>);

impl Drop for Observation {
    fn drop(&mut self) {
        if let Some(remove) = self.0.take() {
            remove();
        }
    }
}

/// An immutable, cheaply cloneable version of a provided value.
///
/// A snapshot dereferences to `T`, so fields and methods can be accessed
/// directly. It keeps the version observed at read time alive even after the
/// provider is updated.
pub struct Snapshot<T>(Rc<T>);

impl<T> Snapshot<T> {
    /// Creates a read-only handle to a borrowed part of `T`.
    #[inline]
    pub fn project<Field, Select>(&self, select: Select) -> ShareRef<Field>
    where
        T: 'static,
        Field: ?Sized + 'static,
        Select: for<'a> Fn(&'a T) -> &'a Field + 'static,
    {
        ShareRef::from_rc(&self.0).project(select)
    }
}

impl<T> Clone for Snapshot<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T> Deref for Snapshot<T> {
    type Target = T;

    fn deref(&self) -> &Self::Target {
        self.0.as_ref()
    }
}

/// Owns one provided value.
///
/// Clones share the value, and dropping the last of them frees it. Give a store
/// to a `Provider` to publish it to a subtree, and give callbacks a
/// [`ProviderHandle`], which is `Copy`.
///
/// # Examples
///
/// ```
/// use aimer_provider::ProviderStore;
///
/// let cart = ProviderStore::new(Vec::<u32>::new());
/// let handle = cart.handle();
///
/// let add = move || handle.update(|items| items.push(1));
/// let clear = move || handle.update(Vec::clear);
///
/// add();
/// assert_eq!(cart.read().len(), 1);
/// clear();
/// assert!(cart.read().is_empty());
/// ```
pub struct ProviderStore<T> {
    // Declared before `shared`, so the slot is released while `shared` is still
    // held and `T`'s destructor never runs inside the arena.
    slot: StateStorage,
    handle: ProviderHandle<T>,
    shared: Rc<Shared<T>>,
}

impl<T> Clone for ProviderStore<T> {
    fn clone(&self) -> Self {
        Self {
            // The lease is counted: the slot lives as long as any store does.
            slot: self.slot.clone_for_reconciliation(),
            handle: self.handle,
            shared: self.shared.clone(),
        }
    }
}

impl<T: 'static> ProviderStore<T> {
    /// Creates a store owning `value`.
    pub fn new(value: T) -> Self {
        let shared = Rc::new(Shared {
            value: RefCell::new(Rc::new(value)),
            subscribers: RefCell::new(HashMap::new()),
            next_subscriber: Cell::new(0),
            observers: RefCell::new(Vec::new()),
            next_observer: Cell::new(0),
        });
        let (slot, generation) = StateStorage::insert(shared.clone());
        Self {
            slot,
            handle: ProviderHandle { slot: generation, _ui_thread_only: PhantomData },
            shared,
        }
    }

    /// The `Copy` handle to this store, for callbacks to capture.
    #[inline]
    pub fn handle(&self) -> ProviderHandle<T> {
        self.handle
    }

    /// Returns an immutable snapshot of the current value. See
    /// [`ProviderHandle::read`].
    #[inline]
    pub fn read(&self) -> Snapshot<T> {
        self.shared.read()
    }

    /// Mutates the value and notifies subscribed widgets. See
    /// [`ProviderHandle::update`].
    #[inline]
    pub fn update(&self, mutation: impl FnOnce(&mut T))
    where
        T: Clone,
    {
        self.shared.update(mutation);
    }

    /// Applies an action through a reducer and notifies subscribed widgets.
    #[inline]
    pub fn dispatch<A>(&self, action: A, reducer: impl FnOnce(&mut T, A))
    where
        T: Clone,
    {
        self.shared.update(|value| reducer(value, action));
    }

    /// Calls `observer` with the new value after every update. See
    /// [`ProviderHandle::observe`].
    #[inline]
    pub fn observe(&self, observer: impl FnMut(&Snapshot<T>) + 'static) -> Observation {
        self.shared.observe(observer)
    }

    fn add_subscriber(
        &self,
        consumer: &Rc<BuildConsumer>,
        window: &WindowHandle,
        should_notify: impl FnMut(&T) -> bool + 'static,
    ) {
        let id = self.shared.next_subscriber.get();
        self.shared.next_subscriber.set(id.wrapping_add(1));
        let window = window.clone();
        let mut should_notify = should_notify;
        self.shared.subscribers.borrow_mut().insert(
            id,
            Subscriber {
                consumer: Rc::downgrade(consumer),
                should_notify: Box::new(move |value| {
                    let notify = should_notify(value);
                    if notify {
                        window.request_redraw();
                    }
                    notify
                }),
            },
        );
        let shared = Rc::downgrade(&self.shared);
        consumer.add_cleanup(move || {
            if let Some(shared) = shared.upgrade() {
                shared.subscribers.borrow_mut().remove(&id);
            }
        });
    }

    pub(crate) fn subscribe_watch(&self, consumer: &Rc<BuildConsumer>, window: &WindowHandle) {
        let identity = Rc::as_ptr(&self.shared) as usize;
        if consumer.register_dependency(identity) {
            self.add_subscriber(consumer, window, |_| true);
        }
    }

    pub(crate) fn subscribe_selector<R: PartialEq + 'static>(
        &self,
        consumer: &Rc<BuildConsumer>,
        window: &WindowHandle,
        selector: impl Fn(&T) -> R + 'static,
    ) {
        let mut selected = selector(self.shared.value.borrow().as_ref());
        self.add_subscriber(consumer, window, move |value| {
            let next = selector(value);
            if next == selected {
                false
            } else {
                selected = next;
                true
            }
        });
    }

    #[cfg(test)]
    pub(crate) fn subscriber_count(&self) -> usize {
        self.shared.subscribers.borrow().len()
    }
}

/// A `Copy` handle for reading and updating one provided value outside a widget
/// build.
///
/// Because it is `Copy`, any number of `move` closures can capture it without
/// cloning. It owns nothing: the value lives as long as its [`ProviderStore`],
/// which for a `Provider` widget means as long as its subtree. Code that can
/// outlive the provider, such as a timer or a task, uses [`try_read`] and
/// [`try_update`], or holds a clone of the store.
///
/// Like a `StateUpdater` it is confined to the UI thread:
///
/// ```compile_fail
/// fn require_send<T: Send>() {}
/// require_send::<aimer_provider::ProviderHandle<u32>>();
/// ```
///
/// [`try_read`]: ProviderHandle::try_read
/// [`try_update`]: ProviderHandle::try_update
pub struct ProviderHandle<T> {
    slot: StateUpdaterGeneration<Rc<Shared<T>>>,
    _ui_thread_only: PhantomData<Rc<()>>,
}

impl<T> Copy for ProviderHandle<T> {}

impl<T> Clone for ProviderHandle<T> {
    #[inline]
    fn clone(&self) -> Self {
        *self
    }
}

impl<T: 'static> ProviderHandle<T> {
    /// Returns the nearest handle for `T`, or `None` when no matching provider
    /// is in scope.
    pub fn try_of(context: &BuildContext) -> Option<Self> {
        context
            .get_state::<Provided<T>>()
            .map(|provided| provided.0.handle())
    }

    /// Returns the nearest handle for `T`.
    ///
    /// # Panics
    ///
    /// Panics when no matching provider is in the current widget scope.
    ///
    /// The panic is raised in the body of this `#[track_caller]` method rather
    /// than inside a closure: a closure is an untracked frame, so panicking
    /// there blames this file instead of the widget that asked for the value.
    #[track_caller]
    pub fn of(context: &BuildContext) -> Self {
        let Some(handle) = Self::try_of(context) else {
            panic!(
                "No provider for `{}` found in the current widget scope",
                type_name::<T>()
            )
        };
        handle
    }

    /// The store's value, unless every store that owned it is gone.
    ///
    /// The returned `Rc` keeps it alive for the operation, and the arena is not
    /// borrowed while user code runs.
    #[inline]
    fn shared(&self) -> Option<Rc<Shared<T>>> {
        self.slot.try_resolve_unflushed(Rc::clone).ok()
    }

    #[inline]
    #[track_caller]
    fn live_shared(&self) -> Rc<Shared<T>> {
        let Some(shared) = self.shared() else {
            panic!(
                "The provider store for `{}` is gone; code that can outlive its provider \
                 must use `try_read` or `try_update`",
                type_name::<T>()
            )
        };
        shared
    }

    /// Returns an immutable snapshot of the current value without subscribing a
    /// widget.
    ///
    /// # Panics
    ///
    /// Panics when the store is gone.
    #[track_caller]
    pub fn read(&self) -> Snapshot<T> {
        self.live_shared().read()
    }

    /// Like [`read`](Self::read), but returns `None` when the store is gone.
    pub fn try_read(&self) -> Option<Snapshot<T>> {
        self.shared().map(|shared| shared.read())
    }

    /// Mutates the current value and notifies subscribed widgets.
    ///
    /// The value is cloned only when an existing [`Snapshot`] still shares the
    /// previous version.
    ///
    /// # Panics
    ///
    /// Panics when the store is gone.
    #[track_caller]
    pub fn update(&self, mutation: impl FnOnce(&mut T))
    where
        T: Clone,
    {
        self.live_shared().update(mutation);
    }

    /// Like [`update`](Self::update), but does nothing and returns `None` when
    /// the store is gone.
    pub fn try_update(&self, mutation: impl FnOnce(&mut T)) -> Option<()>
    where
        T: Clone,
    {
        self.shared().map(|shared| shared.update(mutation))
    }

    /// Applies an action through a reducer and notifies subscribed widgets.
    ///
    /// # Panics
    ///
    /// Panics when the store is gone.
    #[track_caller]
    pub fn dispatch<A>(&self, action: A, reducer: impl FnOnce(&mut T, A))
    where
        T: Clone,
    {
        self.live_shared().update(|value| reducer(value, action));
    }

    /// Calls `observer` with the new value after every update, whichever handle
    /// made it, including the handle a widget gets from its build context.
    ///
    /// Unlike a widget subscription, an observer is not tied to a build: it is
    /// how state outside the widget tree, such as a saver that persists the
    /// value, follows a provider. The callback runs synchronously inside the
    /// update, so it must be quick and must not update or observe this provider
    /// itself; hand the snapshot to a task instead. It stays registered until
    /// the returned [`Observation`] is dropped, and does not keep the value
    /// alive.
    ///
    /// # Panics
    ///
    /// Panics when the store is gone.
    #[track_caller]
    pub fn observe(&self, observer: impl FnMut(&Snapshot<T>) + 'static) -> Observation {
        self.live_shared().observe(observer)
    }
}

/// What a provider installs in its subtree's build context. It holds a store,
/// so reading or watching through the context needs no handle lookup.
pub(crate) struct Provided<T>(pub(crate) ProviderStore<T>);

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use super::*;

    #[test]
    fn a_handle_is_copied_into_closures_and_reaches_the_store() {
        fn assert_copy<T: Copy>() {}
        assert_copy::<ProviderHandle<String>>();

        let store = ProviderStore::new(1_u32);
        let handle = store.handle();
        let add = move || handle.update(|value| *value += 1);
        let double = move || handle.update(|value| *value *= 2);
        add();
        double();

        assert_eq!(*store.read(), 4);
        assert_eq!(*handle.read(), 4);
    }

    #[test]
    fn a_handle_stays_usable_while_any_clone_of_the_store_lives() {
        let store = ProviderStore::new(1_u32);
        let handle = store.handle();
        let second = store.clone();

        drop(store);
        assert_eq!(handle.try_update(|value| *value = 2), Some(()));
        assert_eq!(*second.read(), 2);
    }

    #[test]
    fn a_handle_owns_nothing_and_reports_a_gone_store() {
        struct Dropped(Rc<Cell<bool>>);
        impl Drop for Dropped {
            fn drop(&mut self) {
                self.0.set(true);
            }
        }
        let dropped = Rc::new(Cell::new(false));
        let store = ProviderStore::new(Dropped(dropped.clone()));
        let handle = store.handle();

        drop(store);

        assert!(dropped.get(), "the last store frees the value");
        assert!(handle.try_read().is_none());
    }

    #[test]
    fn a_reused_slot_does_not_answer_an_old_handle() {
        let old = ProviderStore::new(1_u32).handle();
        let store = ProviderStore::new(2_u32);

        assert!(old.try_read().is_none());
        assert_eq!(old.try_update(|value| *value = 9), None);
        assert_eq!(*store.read(), 2);
    }

    #[test]
    #[should_panic(expected = "is gone")]
    fn updating_through_a_stale_handle_panics() {
        let handle = ProviderStore::new(1_u32).handle();
        handle.update(|value| *value = 2);
    }

    #[test]
    fn a_value_may_use_a_handle_while_it_is_dropped() {
        struct Unregisters(ProviderHandle<u32>);
        impl Drop for Unregisters {
            fn drop(&mut self) {
                self.0.update(|count| *count -= 1);
            }
        }
        let registered = ProviderStore::new(1_u32);
        let member = ProviderStore::new(Unregisters(registered.handle()));

        drop(member);

        assert_eq!(*registered.read(), 0);
    }
}
