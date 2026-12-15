use aimer_widget::CreatedAt;
use crate::handle::{Provided, ProviderStore, Snapshot};
use aimer_widget::base::{BuildContext, ResolvedSize, Size, Vec2d};
use aimer_widget::{
    AnyElement, AnyWidget, ChildBuilder, Drawable, Element, EventElement, EventTreeRole,
    InheritedStates,
    LayoutElement, Rebuildable, RequiredChild, State, StateView, StateUpdater, StatefulElement,
    VisitorElement, Widget,
};
use std::any::{Any, TypeId, type_name};
use std::cell::RefCell;
use std::marker::PhantomData;
use std::rc::Rc;

struct StoreDispatcher<A>(Rc<dyn Fn(A)>);
type StoreReducer<T, A> = dyn Fn(&mut T, A);

impl<A> Clone for StoreDispatcher<A> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

/// Accesses providers from a [`BuildContext`].
///
/// [`read`](ProviderContext::read) observes a value without registering a
/// dependency, while [`watch`](ProviderContext::watch) rebuilds the current
/// widget after any update. Use [`select`](ProviderContext::select) when only a
/// projection should trigger rebuilding.
pub trait ProviderContext {
    /// Returns a snapshot of the nearest provided `T`, without subscribing, if
    /// one exists.
    fn try_read<T: 'static>(&self) -> Option<Snapshot<T>>;

    /// Returns a snapshot of the nearest provided `T` without subscribing.
    ///
    /// # Panics
    ///
    /// Panics when no matching provider is in the current widget scope.
    fn read<T: 'static>(&self) -> Snapshot<T>;

    /// Returns a copy of the nearest provided `T` without subscribing.
    ///
    /// # Panics
    ///
    /// Panics when no matching provider is in the current widget scope.
    fn copied<T: Copy + 'static>(&self) -> T {
        *self.read::<T>()
    }

    /// Return a copy of `Option<T>` without subscribing
    fn try_copied<T: Copy + 'static>(&self) -> Option<T> {
        self.try_read::<T>().map(|snapshot| *snapshot)
    }

    /// Returns and subscribes to the nearest provided `T`, if one exists.
    ///
    /// # Panics
    ///
    /// Panics when called outside a widget build while a matching provider
    /// exists.
    fn try_watch<T: 'static>(&self) -> Option<Snapshot<T>>;

    /// Returns and subscribes to the nearest provided `T`.
    ///
    /// # Panics
    ///
    /// Panics when no matching provider exists or when called outside a widget
    /// build.
    fn watch<T: 'static>(&self) -> Snapshot<T>;

    /// Returns a projection and rebuilds the current widget only when that
    /// projection changes.
    fn select<T: 'static, R: PartialEq + 'static>(&self, selector: impl Fn(&T) -> R + 'static)
    -> R;

    /// Mutates the nearest provided `T` and notifies its subscribers.
    fn update<T: Clone + 'static>(&self, mutation: impl FnOnce(&mut T));

    /// Dispatches an action to the nearest store accepting `A`.
    fn dispatch<A: 'static>(&self, action: A);
}

impl ProviderContext for BuildContext<'_> {
    fn try_read<T: 'static>(&self) -> Option<Snapshot<T>> {
        self.get_state::<Provided<T>>()
            .map(|provided| provided.0.read())
    }

    #[track_caller]
    fn read<T: 'static>(&self) -> Snapshot<T> {
        let Some(snapshot) = self.try_read::<T>() else {
            panic!(
                "No provider for `{}` found in the current widget scope",
                type_name::<T>()
            )
        };
        snapshot
    }

    #[track_caller]
    fn try_watch<T: 'static>(&self) -> Option<Snapshot<T>> {
        let provided = self.get_state_untracked::<Provided<T>>()?;
        let Some(consumer) = self.current_build_consumer() else {
            panic!(
                "watch::<{}>() must be called while building a widget",
                type_name::<T>()
            )
        };
        provided.0.subscribe_watch(&consumer, &self.window());
        Some(provided.0.read())
    }
    #[track_caller]
    fn watch<T: 'static>(&self) -> Snapshot<T> {
        let Some(snapshot) = self.try_watch::<T>() else {
            panic!(
                "No provider for `{}` found in the current widget scope",
                type_name::<T>()
            )
        };
        snapshot
    }

    #[track_caller]
    fn select<T: 'static, R: PartialEq + 'static>(
        &self,
        selector: impl Fn(&T) -> R + 'static,
    ) -> R {
        let Some(provided) = self.get_state_untracked::<Provided<T>>() else {
            panic!(
                "No provider for `{}` found in the current widget scope",
                type_name::<T>()
            )
        };
        let Some(consumer) = self.current_build_consumer() else {
            panic!(
                "select::<{}>() must be called while building a widget",
                type_name::<T>()
            )
        };
        let selected = selector(&provided.0.read());
        provided
            .0
            .subscribe_selector(&consumer, &self.window(), selector);
        selected
    }

    #[track_caller]
    fn update<T: Clone + 'static>(&self, mutation: impl FnOnce(&mut T)) {
        let Some(provided) = self.get_state::<Provided<T>>() else {
            panic!(
                "No provider for `{}` found in the current widget scope",
                type_name::<T>()
            )
        };
        provided.0.update(mutation);
    }

    #[track_caller]
    fn dispatch<A: 'static>(&self, action: A) {
        let Some(dispatcher) = self.get_state::<StoreDispatcher<A>>() else {
            panic!(
                "No store accepting `{}` found in the current widget scope",
                type_name::<A>()
            )
        };
        dispatcher.0(action);
    }
}

/// Publishes stores to a descendant widget subtree.
///
/// Start with [`Provider::new`], add one store per type with
/// [`Provider::store`] or [`Provider::create`], and attach the subtree with
/// [`Provider::child`]. Descendants reach each value by its type, through
/// [`ProviderContext`] or [`ProviderHandle`](crate::ProviderHandle).
///
/// A mounted provider keeps its stores. When a parent emits it again, the
/// stores it already holds stay, types it did not have are added, and types it
/// no longer lists are released.
///
/// # Examples
///
/// ```
/// use aimer_provider::{Provider, ProviderStore};
/// # use aimer_widget::base::BuildContext;
/// # struct App;
/// # impl aimer_widget::Widget for App {
/// #     fn to_element(self, _ctx: &BuildContext) -> aimer_widget::AnyElement {
/// #         unreachable!("this example only builds the widget")
/// #     }
/// # }
///
/// let cart = ProviderStore::new(Vec::<u32>::new());
/// let app = Provider::new()
///     .store(cart)
///     .create(|| String::from("guest"))
///     .child(App);
/// ```
pub struct Provider<W = RequiredChild> {
    entries: Vec<Entry>,
    child: ChildBuilder,
    marker: PhantomData<W>,
    /// Where this widget was created, for an inspector.
    created_at: CreatedAt,
}

/// An alias for [`Provider`] used when the provided value is updated directly.
pub type NotifierProvider<W = RequiredChild> = Provider<W>;

/// One provided type, keyed the way the build context looks it up.
struct Entry {
    key: TypeId,
    source: Source,
}

enum Source {
    /// Waits for the provider to mount, so `create` runs only for the provider
    /// that stays.
    Create(Box<dyn FnOnce() -> Rc<dyn Any>>),
    Ready(Rc<dyn Any>),
}

/// A published `Provided<T>`, built once and installed by reference count.
type Slot = (TypeId, Rc<dyn Any>);

impl Provider {
    /// Creates a provider with no stores.
    #[inline]
    #[track_caller]
    pub fn new() -> Self {
        Self {
            created_at: CreatedAt::here(),
            entries: Vec::new(),
            child: ChildBuilder::required(),
            marker: PhantomData,
        }
    }
}

impl Default for Provider {
    #[track_caller]
    fn default() -> Self {
        Self::new()
    }
}

impl<W> Provider<W> {
    /// Provides a new value, created once when the provider mounts.
    ///
    /// # Panics
    ///
    /// Panics when `T` is already provided by this provider.
    #[inline]
    #[track_caller]
    pub fn create<T: 'static>(self, create: impl FnOnce() -> T + 'static) -> Self {
        self.entry::<T>(Source::Create(Box::new(move || {
            Rc::new(Provided(ProviderStore::new(create())))
        })))
    }

    /// Provides an existing store.
    ///
    /// # Panics
    ///
    /// Panics when `T` is already provided by this provider.
    #[inline]
    #[track_caller]
    pub fn store<T: 'static>(self, store: ProviderStore<T>) -> Self {
        self.entry::<T>(Source::Ready(Rc::new(Provided(store))))
    }

    #[track_caller]
    fn entry<T: 'static>(mut self, source: Source) -> Self {
        let key = TypeId::of::<Provided<T>>();
        if self.entries.iter().any(|entry| entry.key == key) {
            panic!("`{}` is provided twice by one Provider", type_name::<T>());
        }
        self.entries.push(Entry { key, source });
        self
    }

    /// Attaches the descendant widget subtree and produces a valid widget.
    ///
    /// The child is stored as a [`ChildBuilder`], so the provider can build the
    /// same subtree again on every one of its rebuilds while keeping the key
    /// and the debug name the child was written with.
    #[inline]
    pub fn child<C: Widget + 'static>(self, child: C) -> Provider<C> {
        Provider {
            created_at: self.created_at,
            entries: self.entries,
            child: ChildBuilder::from_widget(child),
            marker: PhantomData,
        }
    }

    /// Attaches the descendant subtree and type-erases the completed provider
    /// widget.
    ///
    /// This is equivalent to calling [`Provider::child`] followed by
    /// [`Widget::boxed`]. Use it when different code paths must return one
    /// [`AnyWidget`] type.
    #[inline]
    pub fn box_child<C: Widget + 'static>(self, child: C) -> AnyWidget {
        self.child(child).boxed()
    }
}

#[doc(hidden)]
pub struct ProviderState<W> {
    entries: Vec<Entry>,
    /// Empty until the state mounts; see [`ProviderState::publish`].
    published: Rc<[Slot]>,
    child: ChildBuilder,
    // The child is erased, so `W` survives here only to keep one `State` impl
    // per provider type; without it `ProviderState` would implement
    // `State<Provider<W>>` for every `W` and no call could be inferred.
    marker: PhantomData<W>,
}

impl<W> ProviderState<W> {
    /// Creates every store still waiting, and lists what the subtree is given.
    fn publish(&mut self) {
        let mut published = Vec::with_capacity(self.entries.len());
        self.entries = std::mem::take(&mut self.entries)
            .into_iter()
            .map(|Entry { key, source }| {
                let value = match source {
                    Source::Create(create) => create(),
                    Source::Ready(value) => value,
                };
                published.push((key, value.clone()));
                Entry { key, source: Source::Ready(value) }
            })
            .collect();
        self.published = published.into();
    }
}

impl<W: Widget + 'static> State<Provider<W>> for ProviderState<W> {
    fn create(widget: Provider<W>) -> Self {
        assert!(
            !widget.entries.is_empty(),
            "Provider::create or Provider::store must be called before child"
        );
        ProviderState {
            entries: widget.entries,
            published: Rc::from([]),
            child: widget.child,
            marker: PhantomData,
        }
    }

    fn init_state(&mut self) {
        self.publish();
    }

    fn adopt_config_from(&mut self, new: Self) {
        self.child = new.child;
        if self.entries.iter().map(|entry| entry.key).eq(new.entries.iter().map(|entry| entry.key)) {
            return;
        }
        let mounted = !self.published.is_empty();
        let mut old = std::mem::take(&mut self.entries);
        self.entries = new
            .entries
            .into_iter()
            .map(|entry| match old.iter().position(|kept| kept.key == entry.key) {
                Some(index) => old.swap_remove(index),
                None => entry,
            })
            .collect();
        // Released here: `published` still holds the dropped stores otherwise.
        drop(old);
        if mounted {
            self.publish();
        }
    }

    fn build(this: StateView<Self>, _ctx: &BuildContext) -> impl Widget {
        ProviderScope {
            slots: this.published.clone(),
            child: this.child.clone(),
        }
    }
}

impl<W: Widget + 'static> Widget for Provider<W> {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        let created_at = self.created_at;
        StatefulElement::new_with_name::<Self, ProviderState<W>>(self, ctx, type_name::<Provider>(), None)
            .0
            .boxed()
            .created_at(created_at)
    }

    fn name(&self) -> &'static str {
        type_name::<Provider>()
    }
}

/// Restores what a slot shadowed, also when the callback unwinds.
struct Shadowed<'a> {
    states: &'a RefCell<InheritedStates>,
    key: TypeId,
    previous: Option<Rc<dyn Any>>,
}

impl Drop for Shadowed<'_> {
    fn drop(&mut self) {
        let mut states = self.states.borrow_mut();
        match self.previous.take() {
            Some(previous) => states.insert(self.key, previous),
            None => states.remove(&self.key),
        };
    }
}

/// Runs `callback` with every slot installed, without allocating.
fn with_slots<'a, R>(
    slots: &[Slot],
    ctx: &BuildContext<'a>,
    callback: impl FnOnce(&BuildContext<'a>) -> R,
) -> R {
    let Some(((key, value), rest)) = slots.split_first() else {
        return callback(ctx);
    };
    let states = ctx.inherited_states();
    let previous = states.borrow_mut().insert(*key, value.clone());
    let _shadowed = Shadowed { states, key: *key, previous };
    with_slots(rest, ctx, callback)
}

struct ProviderScope {
    slots: Rc<[Slot]>,
    child: ChildBuilder,
}

impl Widget for ProviderScope {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        let child = with_slots(&self.slots, ctx, |ctx| self.child.build(ctx));
        ProviderElement {
            slots: self.slots,
            child,
        }
        .boxed()
    }
}

struct ProviderElement {
    slots: Rc<[Slot]>,
    child: AnyElement,
}

impl ProviderElement {
    fn scoped<'a, R>(&self, ctx: &BuildContext<'a>, callback: impl FnOnce(&BuildContext<'a>) -> R) -> R {
        with_slots(&self.slots, ctx, callback)
    }
}

impl VisitorElement for ProviderElement {
    fn visit_children<'a>(&'a self, visitor: &mut dyn FnMut(&'a dyn Element)) {
        visitor(self.child.as_ref());
    }
}

impl Element for ProviderElement {
    fn name(&self) -> &'static str {
        "ProviderScope"
    }
}

impl Drawable for ProviderElement {
    fn update(&self, ctx: &BuildContext) {
        self.scoped(ctx, |ctx| self.child.update(ctx));
    }

    #[inline]
    fn paints_nothing(&self) -> bool {
        true
    }

    fn can_paint(&self, _ctx: &BuildContext) -> bool {
        true
    }

    fn paint(&self, _ctx: &BuildContext) {}

    fn child_context<'a>(
        &self,
        ctx: &BuildContext<'a>,
        _child: &dyn Element,
    ) -> Option<BuildContext<'a>> {
        let context = ctx.with_private_inherited_states();
        {
            let mut states = context.inherited_states().borrow_mut();
            for (key, value) in self.slots.iter() {
                states.insert(*key, value.clone());
            }
        }
        Some(context)
    }

    fn sync_paint_geometry(&self, ctx: &BuildContext) {
        self.scoped(ctx, |ctx| self.child.forward_paint_geometry(ctx));
    }
}

impl LayoutElement for ProviderElement {
    fn pos(&self) -> Option<Vec2d> {
        self.child.pos()
    }
    fn size(&self) -> Option<Size> {
        self.child.size()
    }
    fn layout(&self, ctx: &BuildContext) -> ResolvedSize {
        self.scoped(ctx, |ctx| self.child.layout(ctx))
    }
    fn computed_size(&self, ctx: &BuildContext) -> ResolvedSize {
        self.scoped(ctx, |ctx| self.child.computed_size(ctx))
    }
    fn content_size(&self, ctx: &BuildContext) -> ResolvedSize {
        self.scoped(ctx, |ctx| self.child.content_size(ctx))
    }
    fn layer(&self) -> u32 {
        self.child.layer()
    }
    #[inline]
    fn is_absent(&self) -> bool {
        self.child.is_absent()
    }

    fn flex(&self) -> Option<f32> {
        self.child.flex()
    }
    fn get_size_from_child(&self) -> Option<Size> {
        self.child.get_size_from_child()
    }
    fn invalidate_layout(&self) {
        self.child.invalidate_layout();
    }
    fn pos_start_end(&self) -> Option<(Vec2d, Vec2d)> {
        self.child.pos_start_end()
    }
}

impl EventElement for ProviderElement {
    fn event_tree_role(&self) -> EventTreeRole {
        EventTreeRole::Transparent
    }
}

impl Rebuildable for ProviderElement {
    fn rebuild_if_dirty(&self, ctx: &BuildContext) {
        self.scoped(ctx, |ctx| self.child.rebuild_if_dirty(ctx));
    }

    fn with_rebuild_context(&self, ctx: &BuildContext, callback: &mut dyn FnMut(&BuildContext)) {
        self.scoped(ctx, callback);
    }

    fn is_carry_state(&self) -> bool {
        true
    }

    fn mark_needs_rebuild(&self) {
        self.child.mark_needs_rebuild();
    }
}

/// Provides reducer-managed state to a descendant widget subtree.
///
/// Descendants read or watch `T` through [`ProviderContext`] and send `A`
/// values with [`ProviderContext::dispatch`].
pub struct StoreProvider<T, A, W = RequiredChild> {
    create: Option<Rc<dyn Fn() -> T>>,
    reducer: Option<Rc<StoreReducer<T, A>>>,
    // Same shape as [`Provider`]: the child is erased into a [`ChildBuilder`],
    // `W` only marks whether one was attached, and the un-attached slot holds
    // the allocation-free [`ChildBuilder::required`] placeholder.
    child: ChildBuilder,
    marker: PhantomData<W>,
    /// Where this widget was created, for an inspector.
    created_at: CreatedAt,
}

impl<T, A> StoreProvider<T, A> {
    /// Creates an unconfigured store provider.
    #[inline]
    #[track_caller]
    pub fn new() -> Self {
        Self {
            created_at: CreatedAt::here(),
            create: None,
            reducer: None,
            child: ChildBuilder::required(),
            marker: PhantomData,
        }
    }
}

impl<T, A> Default for StoreProvider<T, A> {
    #[track_caller]
    fn default() -> Self {
        Self::new()
    }
}

impl<T, A, W> StoreProvider<T, A, W> {
    /// Sets the initializer called once when the store state is created.
    #[inline]
    pub fn create(mut self, create: impl Fn() -> T + 'static) -> Self {
        self.create = Some(Rc::new(create));
        self
    }
    /// Sets the reducer used to apply dispatched actions.
    #[inline]
    pub fn reducer(mut self, reducer: impl Fn(&mut T, A) + 'static) -> Self {
        self.reducer = Some(Rc::new(reducer));
        self
    }
    /// Attaches the descendant widget subtree and produces a valid widget.
    ///
    /// The child is stored as a [`ChildBuilder`], so the store can build the
    /// same subtree again on every one of its rebuilds.
    #[inline]
    pub fn child<C: Widget + 'static>(self, child: C) -> StoreProvider<T, A, C> {
        StoreProvider {
            created_at: self.created_at,
            create: self.create,
            reducer: self.reducer,
            child: ChildBuilder::from_widget(child),
            marker: PhantomData,
        }
    }

    /// Attaches the descendant subtree and type-erases the completed store
    /// provider widget.
    ///
    /// This is equivalent to calling [`StoreProvider::child`] followed by
    /// [`Widget::boxed`]. Use it when different code paths must return one
    /// [`AnyWidget`] type.
    #[inline]
    pub fn box_child<C: Widget + 'static>(self, child: C) -> AnyWidget
    where
        T: Clone + 'static,
        A: 'static,
    {
        self.child(child).boxed()
    }
}

#[doc(hidden)]
pub struct StoreState<T, A, W> {
    store: ProviderStore<T>,
    reducer: Rc<StoreReducer<T, A>>,
    child: ChildBuilder,
    // See [`ProviderState`]: kept only so the `State` impl stays unique.
    marker: PhantomData<W>,
}

impl<T: Clone + 'static, A: 'static, W: Widget + 'static> State<StoreProvider<T, A, W>>
    for StoreState<T, A, W>
{
    fn create(widget: StoreProvider<T, A, W>) -> Self {
        let create = widget.create.as_ref().unwrap_or_else(|| {
            panic!(
                "StoreProvider::<{}>::create must be called before child",
                type_name::<T>()
            )
        });
        let reducer = widget.reducer.as_ref().unwrap_or_else(|| {
            panic!(
                "StoreProvider::<{}>::reducer must be called before child",
                type_name::<T>()
            )
        });
        StoreState {
            store: ProviderStore::new(create()),
            reducer: reducer.clone(),
            child: widget.child.clone(),
            marker: PhantomData,
        }
    }

    fn adopt_config_from(&mut self, new: Self) {
        self.reducer = new.reducer;
        self.child = new.child;
    }
    fn build(this: StateView<Self>, _ctx: &BuildContext) -> impl Widget {
        StoreScope {
            store: this.store.clone(),
            reducer: this.reducer.clone(),
            child: this.child.clone(),
        }
    }
}

impl<T: Clone + 'static, A: 'static, W: Widget + 'static> Widget for StoreProvider<T, A, W> {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        let created_at = self.created_at;
        StatefulElement::new_with_name::<Self, StoreState<T, A, W>>(self, ctx, type_name::<StoreProvider<T, A>>(), None)
            .0
            .boxed()
            .created_at(created_at)
    }

    fn name(&self) -> &'static str {
        type_name::<StoreProvider<T, A>>()
    }
}

struct StoreScope<T, A> {
    store: ProviderStore<T>,
    reducer: Rc<StoreReducer<T, A>>,
    child: ChildBuilder,
}

impl<T: Clone + 'static, A: 'static> Widget for StoreScope<T, A> {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        let store = self.store.clone();
        let reducer = self.reducer.clone();
        let dispatcher = StoreDispatcher(Rc::new(move |action| {
            let reducer = reducer.clone();
            store.update(|state| reducer(state, action));
        }));
        let child = ctx.with_state(Provided(self.store.clone()), |ctx| {
            ctx.with_state(dispatcher.clone(), |ctx| self.child.build(ctx))
        });
        StoreElement {
            store: self.store.clone(),
            dispatcher,
            child,
            marker: PhantomData,
        }
        .boxed()
    }
}

struct StoreElement<T, A> {
    store: ProviderStore<T>,
    dispatcher: StoreDispatcher<A>,
    child: AnyElement,
    marker: PhantomData<A>,
}

impl<T: 'static, A: 'static> StoreElement<T, A> {
    fn scoped<R>(&self, ctx: &BuildContext, callback: impl FnOnce(&BuildContext) -> R) -> R {
        ctx.with_state(Provided(self.store.clone()), |ctx| {
            ctx.with_state(self.dispatcher.clone(), callback)
        })
    }
}

impl<T: 'static, A: 'static> VisitorElement for StoreElement<T, A> {
    fn visit_children<'a>(&'a self, visitor: &mut dyn FnMut(&'a dyn Element)) {
        visitor(self.child.as_ref());
    }
}

impl<T: 'static, A: 'static> Element for StoreElement<T, A> {
    fn name(&self) -> &'static str {
        "StoreProviderScope"
    }
}
impl<T: 'static, A: 'static> Drawable for StoreElement<T, A> {
    fn update(&self, ctx: &BuildContext) {
        self.scoped(ctx, |ctx| self.child.update(ctx));
    }

    fn can_paint(&self, _ctx: &BuildContext) -> bool {
        true
    }

    fn paint(&self, _ctx: &BuildContext) {}

    fn child_context<'a>(
        &self,
        ctx: &BuildContext<'a>,
        _child: &dyn Element,
    ) -> Option<BuildContext<'a>> {
        Some(
            ctx.fork_with_state(Provided(self.store.clone()))
                .fork_with_state(self.dispatcher.clone()),
        )
    }

    fn sync_paint_geometry(&self, ctx: &BuildContext) {
        self.scoped(ctx, |ctx| self.child.forward_paint_geometry(ctx));
    }
}
impl<T: 'static, A: 'static> LayoutElement for StoreElement<T, A> {
    fn pos(&self) -> Option<Vec2d> {
        self.child.pos()
    }
    fn size(&self) -> Option<Size> {
        self.child.size()
    }
    fn layout(&self, ctx: &BuildContext) -> ResolvedSize {
        self.scoped(ctx, |ctx| self.child.layout(ctx))
    }
    fn computed_size(&self, ctx: &BuildContext) -> ResolvedSize {
        self.scoped(ctx, |ctx| self.child.computed_size(ctx))
    }
    fn content_size(&self, ctx: &BuildContext) -> ResolvedSize {
        self.scoped(ctx, |ctx| self.child.content_size(ctx))
    }
    fn layer(&self) -> u32 {
        self.child.layer()
    }
    #[inline]
    fn is_absent(&self) -> bool {
        self.child.is_absent()
    }

    fn flex(&self) -> Option<f32> {
        self.child.flex()
    }
    fn get_size_from_child(&self) -> Option<Size> {
        self.child.get_size_from_child()
    }
    fn invalidate_layout(&self) {
        self.child.invalidate_layout();
    }
    fn pos_start_end(&self) -> Option<(Vec2d, Vec2d)> {
        self.child.pos_start_end()
    }
}
impl<T: 'static, A: 'static> EventElement for StoreElement<T, A> {
    fn event_tree_role(&self) -> EventTreeRole {
        EventTreeRole::Transparent
    }
}
impl<T: 'static, A: 'static> Rebuildable for StoreElement<T, A> {
    fn rebuild_if_dirty(&self, ctx: &BuildContext) {
        self.scoped(ctx, |ctx| self.child.rebuild_if_dirty(ctx));
    }

    fn with_rebuild_context(&self, ctx: &BuildContext, callback: &mut dyn FnMut(&BuildContext)) {
        self.scoped(ctx, callback);
    }

    fn is_carry_state(&self) -> bool {
        true
    }

    fn mark_needs_rebuild(&self) {
        self.child.mark_needs_rebuild();
    }
}

#[cfg(test)]
mod tests {
    use aimer_widget::BuildElement;
    use aimer_widget::CreateState;
    use std::cell::{Cell, RefCell};
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::rc::Rc;

    use aimer_utils::PanicSite;
    use aimer_widget::base::{BuildConsumer, BuildContext, WindowHandle};
    use aimer_widget::{
        Drawable, Element, EventElement, EventTreeRole, LayoutElement, Rebuildable, State, StateView,
        StateUpdater, StatefulElement, StatelessElement, VisitorElement, Widget,
    };

    use super::*;
    use crate::handle::ProviderHandle;

    #[derive(Clone, Debug, Default, PartialEq)]
    struct Counter {
        count: usize,
        label: &'static str,
    }

    struct NonClone {
        value: usize,
    }

    struct Leaf;

    impl VisitorElement for Leaf {}

    impl Element for Leaf {
        fn name(&self) -> &'static str {
            "Leaf"
        }
    }
    impl Drawable for Leaf {
        fn update(&self, _context: &BuildContext) {}
    }
    impl EventElement for Leaf {}
    impl LayoutElement for Leaf {}
    impl Rebuildable for Leaf {}

    #[test]
    fn an_observer_sees_every_update_from_any_clone_of_the_handle() {
        let handle = ProviderStore::new(Counter::default());
        let seen = Rc::new(RefCell::new(Vec::new()));

        let log = seen.clone();
        let observation = handle.observe(move |snapshot| log.borrow_mut().push(snapshot.count));

        handle.update(|counter| counter.count = 1);
        // A widget reaches the provider through a clone; it must be observed too.
        let from_context = handle.clone();
        from_context.dispatch(5, |counter, by| counter.count += by);
        assert_eq!(*seen.borrow(), [1, 6]);

        drop(observation);
        handle.update(|counter| counter.count = 100);
        assert_eq!(
            *seen.borrow(),
            [1, 6],
            "a dropped observation must stay silent"
        );
    }

    #[test]
    fn observers_are_independent_and_unregister_individually() {
        let handle = ProviderStore::new(Counter::default());
        let (first, second) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));

        let counted = first.clone();
        let first_observation = handle.observe(move |_| counted.set(counted.get() + 1));
        let counted = second.clone();
        let _second_observation = handle.observe(move |_| counted.set(counted.get() + 1));

        handle.update(|counter| counter.count += 1);
        drop(first_observation);
        handle.update(|counter| counter.count += 1);

        assert_eq!((first.get(), second.get()), (1, 2));
    }

    #[test]
    fn provider_wrappers_are_transparent_to_event_routing() {
        let provider = ProviderElement {
            slots: Rc::from([]),
            child: Leaf.boxed(),
        };
        let store = StoreElement {
            store: ProviderStore::new(Counter::default()),
            dispatcher: StoreDispatcher(Rc::new(|_: ()| {})),
            child: Leaf.boxed(),
            marker: PhantomData,
        };

        assert_eq!(provider.event_tree_role(), EventTreeRole::Transparent);
        assert_eq!(store.event_tree_role(), EventTreeRole::Transparent);
    }

    struct ReadingWidget {
        observed: Rc<Cell<usize>>,
    }

    impl Widget for ReadingWidget {
        fn to_element(self, context: &BuildContext) -> AnyElement {
            self.observed
                .set(ProviderContext::read::<Counter>(context).count);
            Leaf.boxed()
        }
    }

    struct LeafWidget;

    impl Widget for LeafWidget {
        fn to_element(self, _context: &BuildContext) -> AnyElement {
            Leaf.boxed()
        }
    }

    /// Counts how many times the provider asked for its subtree, and records
    /// the value that was in scope on every one of those builds.
    struct ProbeWidget {
        builds: Rc<Cell<usize>>,
        observed: Rc<RefCell<Vec<usize>>>,
    }

    impl Widget for ProbeWidget {
        fn to_element(self, context: &BuildContext) -> AnyElement {
            self.builds.set(self.builds.get() + 1);
            self.observed
                .borrow_mut()
                .push(ProviderContext::read::<Counter>(context).count);
            Leaf.boxed()
        }

        fn key(&self) -> Option<aimer_widget::Key> {
            Some(aimer_widget::Key::Static("probe"))
        }

        fn name(&self) -> &'static str {
            "ProbeWidget"
        }
    }

    /// A child that rebuilds itself, the way a derived widget does.
    ///
    /// It counts its conversions apart from its builds, because those are now
    /// two different things: a provider that rebuilds reuses its child's element
    /// (one conversion) and asks the subtree inside it to build again (one build
    /// per rebuild), which is how a new provided value reaches it.
    struct RebuildingProbe {
        conversions: Rc<Cell<usize>>,
        observed: Rc<RefCell<Vec<usize>>>,
    }

    impl Widget for RebuildingProbe {
        fn to_element(self, context: &BuildContext) -> AnyElement {
            self.conversions.set(self.conversions.get() + 1);
            let observed = self.observed;
            aimer_widget::Element::boxed(aimer_widget::StatelessElement::from_builder(
                context,
                move |ctx| {
                    observed
                        .borrow_mut()
                        .push(ProviderContext::read::<Counter>(ctx).count);
                    let _ = ctx;
                    Leaf.boxed()
                },
                None,
                "RebuildingProbe",
            ))
        }

        fn name(&self) -> &'static str {
            "RebuildingProbe"
        }
    }

    struct WatchingWidget {
        builds: Rc<Cell<usize>>,
        handle: Rc<RefCell<Option<ProviderHandle<Counter>>>>,
        select_count: bool,
    }

    struct WatchingState {
        builds: Rc<Cell<usize>>,
        handle: Rc<RefCell<Option<ProviderHandle<Counter>>>>,
        select_count: bool,
    }

    struct MultiSelectorWidget {
        builds: Rc<Cell<usize>>,
        handle: Rc<RefCell<Option<ProviderHandle<Counter>>>>,
    }

    struct MultiSelectorState {
        builds: Rc<Cell<usize>>,
        handle: Rc<RefCell<Option<ProviderHandle<Counter>>>>,
    }

    impl State<WatchingWidget> for WatchingState {
        fn create(widget: WatchingWidget) -> Self {
            WatchingState {
                builds: widget.builds.clone(),
                handle: widget.handle.clone(),
                select_count: widget.select_count,
            }
        }

        fn build(this: StateView<Self>, context: &BuildContext) -> impl Widget {
            this.builds.set(this.builds.get() + 1);
            if this.select_count {
                ProviderContext::select::<Counter, usize>(context, |counter| counter.count);
            } else {
                ProviderContext::watch::<Counter>(context);
            }
            *this.handle.borrow_mut() = Some(ProviderHandle::of(context));
            LeafWidget
        }
    }

    impl Widget for WatchingWidget {
        fn to_element(self, context: &BuildContext) -> AnyElement {
            StatefulElement::new_with_name::<Self, WatchingState>(self, context, "WatchingWidget", None)
                .0
                .boxed()
        }
    }

    struct KeyedProviderConsumer;

    struct KeyedProviderConsumerState;

    impl State<KeyedProviderConsumer> for KeyedProviderConsumerState {
        fn create(widget: KeyedProviderConsumer) -> Self {
            KeyedProviderConsumerState
        }

        fn build(this: StateView<Self>, context: &BuildContext) -> impl Widget {
            let _ = ProviderContext::read::<Counter>(context);
            LeafWidget
        }
    }

    impl Widget for KeyedProviderConsumer {
        fn to_element(self, context: &BuildContext) -> AnyElement {
            StatefulElement::new_with_name::<Self, KeyedProviderConsumerState>(
                self,
                context,
                "KeyedProviderConsumer",
                Some(aimer_widget::Key::Static("keyed-provider-consumer")),
            )
            .0
            .boxed()
        }
    }

    impl State<MultiSelectorWidget> for MultiSelectorState {
        fn create(widget: MultiSelectorWidget) -> Self {
            MultiSelectorState {
                builds: widget.builds.clone(),
                handle: widget.handle.clone(),
            }
        }

        fn build(this: StateView<Self>, context: &BuildContext) -> impl Widget {
            this.builds.set(this.builds.get() + 1);
            ProviderContext::select::<Counter, usize>(context, |counter| counter.count);
            ProviderContext::select::<Counter, &'static str>(context, |counter| counter.label);
            *this.handle.borrow_mut() = Some(ProviderHandle::of(context));
            LeafWidget
        }
    }

    impl Widget for MultiSelectorWidget {
        fn to_element(self, context: &BuildContext) -> AnyElement {
            StatefulElement::new_with_name::<Self, MultiSelectorState>(self, context, "MultiSelectorWidget", None)
                .0
                .boxed()
        }
    }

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

    fn context() -> BuildContext<'static> {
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

    fn contains_error_element(element: &dyn Element) -> bool {
        if element.name() == "ErrorWidget" {
            return true;
        }

        let mut found = false;
        element.visit_children(&mut |child| found |= contains_error_element(child));
        found
    }

    #[test]
    fn update_mutates_the_value_and_notifies_a_watcher() {
        let handle = ProviderStore::new(Counter::default());
        let dirty = Rc::new(Cell::new(false));
        let consumer = BuildConsumer::new(dirty.clone());
        let window = WindowHandle::headless(Default::default(), 1.0);
        handle.subscribe_watch(&consumer, &window);

        handle.update(|counter| counter.count += 1);

        assert_eq!(handle.read().count, 1);
        assert!(dirty.get());
        assert!(window.take_redraw_request());
    }

    #[test]
    fn a_missing_provider_is_blamed_on_the_calling_line() {
        let context = context();

        let watch = PanicSite::watch();
        let expected_line = line!() + 2;
        let payload = catch_unwind(AssertUnwindSafe(|| {
            let _ = ProviderContext::read::<Counter>(&context);
        }))
        .expect_err("reading a missing provider should panic");
        let site = watch
            .take_site()
            .expect("the panic site should be recorded");
        let message = payload
            .downcast_ref::<String>()
            .expect("the diagnostic should be an owned message");

        assert_eq!(site.file(), file!());
        assert_eq!(site.line(), expected_line);
        assert_eq!(message.lines().count(), 1, "{message}");
        assert!(message.contains("Counter"), "{message}");
    }

    #[test]
    fn watching_outside_a_build_is_blamed_on_the_calling_line() {
        let context = context();
        let handle = ProviderStore::new(Counter::default());

        context.with_state(Provided(handle), |context| {
            let watch = PanicSite::watch();
            let expected_line = line!() + 2;
            let failed = catch_unwind(AssertUnwindSafe(|| {
                let _ = ProviderContext::watch::<Counter>(context);
            }))
            .is_err();
            let site = watch
                .take_site()
                .expect("the panic site should be recorded");

            assert!(failed);
            assert_eq!(site.file(), file!());
            assert_eq!(site.line(), expected_line);
        });
    }

    #[test]
    fn a_missing_store_is_blamed_on_the_calling_line() {
        let context = context();

        let watch = PanicSite::watch();
        let expected_line = line!() + 2;
        let failed = catch_unwind(AssertUnwindSafe(|| {
            ProviderContext::dispatch(&context, 7_u32);
        }))
        .is_err();
        let site = watch
            .take_site()
            .expect("the panic site should be recorded");

        assert!(failed);
        assert_eq!(site.file(), file!());
        assert_eq!(site.line(), expected_line);
    }

    #[test]
    fn read_returns_a_snapshot_without_requiring_the_value_to_be_clone() {
        let context = context();
        let handle = ProviderStore::new(NonClone { value: 7 });

        context.with_state(Provided(handle), |context| {
            let snapshot: Snapshot<NonClone> = ProviderContext::read(context);

            assert_eq!(snapshot.value, 7);
        });
    }

    #[test]
    fn copied_returns_a_copy_without_subscribing() {
        let context = context();
        let handle = ProviderStore::new(7_u32);

        context.with_state(Provided(handle.clone()), |context| {
            let value = ProviderContext::copied::<u32>(context);

            assert_eq!(value, 7);
            assert_eq!(handle.subscriber_count(), 0);
        });
    }

    #[test]
    fn watch_returns_a_snapshot_without_requiring_the_value_to_be_clone() {
        let context = context();
        let handle = ProviderStore::new(NonClone { value: 7 });
        let consumer = BuildConsumer::new(Rc::new(Cell::new(false)));

        context.with_state(Provided(handle), |context| {
            context.with_build_consumer(consumer, |context| {
                let snapshot: Snapshot<NonClone> = ProviderContext::watch(context);

                assert_eq!(snapshot.value, 7);
            });
        });
    }

    #[test]
    fn snapshot_keeps_the_version_that_was_read_before_an_update() {
        let handle = ProviderStore::new(Counter::default());
        let before = handle.read();

        handle.update(|counter| counter.count = 1);
        let after = handle.read();

        assert_eq!(before.count, 0);
        assert_eq!(after.count, 1);
    }

    #[test]
    fn repeated_watch_in_one_build_is_deduplicated() {
        let handle = ProviderStore::new(Counter::default());
        let consumer = BuildConsumer::new(Rc::new(Cell::new(false)));
        let window = WindowHandle::headless(Default::default(), 1.0);

        handle.subscribe_watch(&consumer, &window);
        handle.subscribe_watch(&consumer, &window);

        assert_eq!(handle.subscriber_count(), 1);
    }

    #[test]
    fn selector_only_notifies_when_its_projection_changes() {
        let handle = ProviderStore::new(Counter::default());
        let dirty = Rc::new(Cell::new(false));
        let consumer = BuildConsumer::new(dirty.clone());
        let window = WindowHandle::headless(Default::default(), 1.0);
        handle.subscribe_selector(&consumer, &window, |counter| counter.count);

        handle.update(|counter| counter.label = "changed");
        assert!(!dirty.get());

        handle.update(|counter| counter.count = 1);
        assert!(dirty.get());
    }

    #[test]
    fn reducer_dispatch_uses_the_same_notification_path() {
        #[derive(Clone, Copy)]
        enum Action {
            Increment,
        }

        let handle = ProviderStore::new(Counter::default());
        let dirty = Rc::new(Cell::new(false));
        let consumer = BuildConsumer::new(dirty.clone());
        let window = WindowHandle::headless(Default::default(), 1.0);
        handle.subscribe_watch(&consumer, &window);

        handle.dispatch(Action::Increment, |counter, action| match action {
            Action::Increment => counter.count += 1,
        });

        assert_eq!(handle.read().count, 1);
        assert!(dirty.get());
    }

    #[test]
    fn lookup_uses_the_nearest_scope_and_restores_the_outer_provider() {
        let context = context();
        let outer = ProviderStore::new(Counter {
            count: 1,
            label: "outer",
        });
        let inner = ProviderStore::new(Counter {
            count: 2,
            label: "inner",
        });

        context.with_state(Provided(outer), |context| {
            assert_eq!(ProviderContext::read::<Counter>(context).label, "outer");
            context.with_state(Provided(inner), |context| {
                assert_eq!(ProviderContext::read::<Counter>(context).label, "inner");
            });
            assert_eq!(ProviderContext::read::<Counter>(context).label, "outer");
        });
        assert!(ProviderContext::try_read::<Counter>(&context).is_none());
    }

    #[test]
    #[should_panic(expected = "No provider for")]
    fn required_lookup_has_a_clear_missing_provider_diagnostic() {
        ProviderContext::read::<Counter>(&context());
    }

    #[test]
    fn missing_handle_diagnostic_highlights_its_external_caller() {
        let watch = PanicSite::watch();
        let rendered = catch_unwind(|| {
            let _ = ProviderHandle::<Counter>::of(&context());
        })
        .err()
        .and_then(|_| watch.take_site())
        .expect("the panic site should be recorded")
        .to_string();

        assert!(rendered.starts_with("at "), "{rendered}");
        assert!(rendered.contains(file!()), "{rendered}");
        assert!(
            rendered.contains("ProviderHandle::<Counter>::of(&context())"),
            "{rendered}"
        );
        assert!(
            rendered.contains("^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^"),
            "{rendered}"
        );
    }

    #[test]
    fn read_does_not_subscribe_and_conditional_watch_is_cleaned_up() {
        let context = context();
        let handle = ProviderStore::new(Counter::default());
        let consumer = BuildConsumer::new(Rc::new(Cell::new(false)));

        context.with_state(Provided(handle.clone()), |context| {
            context.with_build_consumer(consumer.clone(), |context| {
                ProviderContext::read::<Counter>(context);
                ProviderContext::watch::<Counter>(context);
            });
        });
        assert_eq!(handle.subscriber_count(), 1);

        context.with_build_consumer(consumer, |_| {});
        assert_eq!(handle.subscriber_count(), 0);
    }

    #[test]
    fn context_dispatch_resolves_the_scoped_store_by_action_type() {
        #[derive(Clone, Copy)]
        struct Increment;

        let context = context();
        let handle = ProviderStore::new(Counter::default());
        let dispatch_handle = handle.clone();
        let dispatcher = StoreDispatcher(Rc::new(move |Increment| {
            dispatch_handle.update(|counter| counter.count += 1);
        }));

        context.with_state(dispatcher, |context| {
            ProviderContext::dispatch(context, Increment);
        });

        assert_eq!(handle.read().count, 1);
    }

    #[test]
    fn provider_widget_publishes_to_a_non_clone_child() {
        let observed = Rc::new(Cell::new(0));
        let provider = Provider::new()
            .create(|| Counter {
                count: 7,
                label: "provided",
            })
            .child(ReadingWidget {
                observed: observed.clone(),
            });

        let _element = provider.to_element(&context());

        assert_eq!(observed.get(), 7);
    }

    #[test]
    fn provider_supplies_its_value_on_every_build_of_the_child() {
        let conversions = Rc::new(Cell::new(0));
        let observed = Rc::new(RefCell::new(Vec::new()));
        let handle = ProviderStore::new(Counter {
            count: 3,
            label: "provided",
        });
        let provider = Provider::new()
            .store(handle.clone())
            .child(RebuildingProbe {
                conversions: conversions.clone(),
                observed: observed.clone(),
            });
        let context = context();
        let state = mounted(provider);

        let _first = state.build_element(&context);
        handle.update(|counter| counter.count = 4);
        let second = state.build_element(&context);
        second.rebuild_if_dirty(&context);

        assert_eq!(
            conversions.get(),
            1,
            "a rebuilt provider reuses its child's element instead of rebuilding \
             the subtree from the widget"
        );
        assert_eq!(
            observed.borrow().as_slice(),
            [3, 4],
            "every build of the child sees the value that is in scope"
        );
    }

    #[test]
    fn keyed_state_carry_reenters_provider_scope() {
        let handle = ProviderStore::new(Counter::default());
        let initial_context = context();
        let build_handle = handle.clone();
        let root = StatelessElement::from_builder(
            &initial_context,
            move |context| {
                Provider::new()
                    .store(build_handle.clone())
                    .child(KeyedProviderConsumer)
                    .to_element(context)
            },
            None,
            "ProviderParent",
        );

        Rebuildable::mark_needs_rebuild(&root);
        let fresh_context = context();

        // The keyed descendant is rebuilt while state is carried from the old
        // tree. ProviderElement must re-enter its scope for that build.
        root.rebuild_if_dirty(&fresh_context);

        assert!(!contains_error_element(&root));
    }

    #[test]
    fn provider_keeps_the_identity_of_its_child() {
        let provider = Provider::new()
            .create(Counter::default)
            .child(ProbeWidget {
                builds: Rc::new(Cell::new(0)),
                observed: Rc::new(RefCell::new(Vec::new())),
            });

        let state = provider.create_state::<ProviderState<_>>();

        assert_eq!(
            Widget::key(&state.child),
            Some(aimer_widget::Key::Static("probe")),
            "reconciliation matches the child on its own key, not on its holder"
        );
        assert_eq!(Widget::name(&state.child), "ProbeWidget");
    }

    #[test]
    fn provider_owned_value_is_dropped_with_its_element() {
        struct Droppable(Rc<Cell<usize>>);
        impl Drop for Droppable {
            fn drop(&mut self) {
                self.0.set(self.0.get() + 1);
            }
        }
        struct Child;
        impl Widget for Child {
            fn to_element(self, _context: &BuildContext) -> AnyElement {
                Leaf.boxed()
            }
        }

        let drops = Rc::new(Cell::new(0));
        let provider = Provider::new()
            .create({
                let drops = drops.clone();
                move || Droppable(drops.clone())
            })
            .child(Child);
        let element = provider.to_element(&context());
        assert_eq!(drops.get(), 0);

        drop(element);

        assert_eq!(drops.get(), 1);
    }

    #[test]
    fn provider_handle_can_be_captured_for_later_updates() {
        let context = context();
        let store = ProviderStore::new(Counter::default());

        let captured =
            context.with_state(Provided(store.clone()), ProviderHandle::<Counter>::of);
        captured.update(|counter| counter.count = 9);

        assert_eq!(captured.read().count, 9);
    }

    #[test]
    fn watched_descendant_rebuilds_through_the_provider_scope() {
        let builds = Rc::new(Cell::new(0));
        let handle = Rc::new(RefCell::new(None));
        let provider = Provider::new()
            .create(Counter::default)
            .child(WatchingWidget {
                builds: builds.clone(),
                handle: handle.clone(),
                select_count: false,
            });
        let context = context();
        let element = provider.to_element(&context);
        assert_eq!(builds.get(), 1);

        handle
            .borrow()
            .as_ref()
            .unwrap()
            .update(|counter| counter.count += 1);
        element.rebuild_if_dirty(&context);

        assert_eq!(builds.get(), 2);
    }

    #[test]
    fn root_reconciliation_preserves_the_provider_scope_for_descendant_rebuilds() {
        let builds = Rc::new(Cell::new(0));
        let handle = Rc::new(RefCell::new(None));
        let provider = Provider::new()
            .create(Counter::default)
            .child(WatchingWidget {
                builds: builds.clone(),
                handle,
                select_count: false,
            });
        let context = context();
        let element = provider.to_element(&context);
        let root = element
            .option_any()
            .and_then(|element| element.downcast_ref::<StatefulElement>())
            .expect("Provider should create a stateful root element");
        assert!(!root.is_dirty());

        element.mark_needs_rebuild();
        let carries_state = Cell::new(false);
        root.visit_children(&mut |child| carries_state.set(child.is_carry_state()));
        assert!(carries_state.get());
        assert!(!root.is_dirty());
        element.rebuild_if_dirty(&context);

        assert_eq!(builds.get(), 2);
    }

    #[test]
    fn selected_descendant_ignores_unrelated_updates() {
        let builds = Rc::new(Cell::new(0));
        let handle = Rc::new(RefCell::new(None));
        let provider = Provider::new()
            .create(Counter::default)
            .child(WatchingWidget {
                builds: builds.clone(),
                handle: handle.clone(),
                select_count: true,
            });
        let context = context();
        let element = provider.to_element(&context);

        handle
            .borrow()
            .as_ref()
            .unwrap()
            .update(|counter| counter.label = "unrelated");
        element.rebuild_if_dirty(&context);
        assert_eq!(builds.get(), 1);

        handle
            .borrow()
            .as_ref()
            .unwrap()
            .update(|counter| counter.count = 1);
        element.rebuild_if_dirty(&context);
        assert_eq!(builds.get(), 2);
    }

    #[test]
    fn multiple_selectors_from_one_consumer_track_independent_values() {
        let builds = Rc::new(Cell::new(0));
        let handle = Rc::new(RefCell::new(None));
        let provider =
            Provider::new()
                .create(Counter::default)
                .child(MultiSelectorWidget {
                    builds: builds.clone(),
                    handle: handle.clone(),
                });
        let context = context();
        let element = provider.to_element(&context);

        handle
            .borrow()
            .as_ref()
            .unwrap()
            .update(|counter| counter.label = "changed");
        element.rebuild_if_dirty(&context);

        assert_eq!(builds.get(), 2);
    }

    /// Records what every provided type read as on each build.
    type Seen = Rc<RefCell<Vec<(Option<usize>, Option<u8>, Option<u16>)>>>;

    struct ReadsThree {
        seen: Seen,
    }

    impl Widget for ReadsThree {
        fn to_element(self, context: &BuildContext) -> AnyElement {
            self.seen.borrow_mut().push((
                ProviderContext::try_read::<Counter>(context).map(|counter| counter.count),
                ProviderContext::try_copied::<u8>(context),
                ProviderContext::try_copied::<u16>(context),
            ));
            Leaf.boxed()
        }
    }

    fn mounted<W: Widget + 'static>(provider: Provider<W>) -> ProviderState<W> {
        let mut state = provider.create_state::<ProviderState<W>>();
        state.init_state();
        state
    }

    #[test]
    fn one_provider_publishes_several_stores() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let counter = ProviderStore::new(Counter { count: 1, label: "" });
        let provider = Provider::new()
            .store(counter.clone())
            .create(|| 2_u8)
            .store(ProviderStore::new(3_u16))
            .child(ReadsThree { seen: seen.clone() });

        let _element = mounted(provider).build_element(&context());

        assert_eq!(*seen.borrow(), [(Some(1), Some(2), Some(3))]);
    }

    #[test]
    #[should_panic(expected = "provided twice")]
    fn providing_one_type_twice_is_rejected() {
        let _ = Provider::new().create(|| 1_u8).store(ProviderStore::new(2_u8));
    }

    #[test]
    fn create_runs_once_however_often_the_provider_is_emitted_again() {
        let created = Rc::new(Cell::new(0));
        let emit = || {
            let created = created.clone();
            Provider::new()
                .create(move || {
                    created.set(created.get() + 1);
                    Counter::default()
                })
                .child(LeafWidget)
        };
        let mut live = mounted(emit());

        live.adopt_config_from(emit().create_state::<ProviderState<_>>());
        live.adopt_config_from(emit().create_state::<ProviderState<_>>());

        assert_eq!(created.get(), 1);
    }

    #[test]
    fn a_changed_set_of_stores_keeps_the_types_it_shares_with_the_old_one() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let counter = |count| ProviderStore::new(Counter { count, label: "" });
        let context = context();
        let dropped = ProviderStore::new(2_u8);
        let dropped_handle = dropped.handle();
        let mut live = mounted(
            Provider::new()
                .store(counter(1))
                .store(dropped)
                .child(ReadsThree { seen: seen.clone() }),
        );

        live.adopt_config_from(
            Provider::new()
                .create(|| 3_u16)
                .store(counter(99))
                .child(ReadsThree { seen: seen.clone() })
                .create_state::<ProviderState<_>>(),
        );
        let _element = live.build_element(&context);

        assert_eq!(*seen.borrow(), [(Some(1), None, Some(3))]);
        assert!(dropped_handle.try_read().is_none(), "a store no longer provided is released");
    }
}
