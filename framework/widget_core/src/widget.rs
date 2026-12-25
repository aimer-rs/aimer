use crate::AnyElement;
use crate::base::BuildContext;
use aimer_rubick::{Rubick, UiAllocator};
use std::ops::Deref;

pub mod child_builder;
pub(crate) mod failure;
mod recovery;
pub mod retain;
pub(crate) use aimer_element::state_slots;
pub mod stateful;
pub mod stateless;
mod std_impls;

/// A configuration value that produces exactly one element.
///
/// # Consuming conversion
///
/// [`Widget::to_element`] takes `self` by value, because a widget is the
/// short-lived side of the tree: it is created inside a `build`, converted on
/// the next line, and dropped immediately afterwards, while the [`AnyElement`]
/// it produced is retained across frames. Nothing reads the widget after the
/// conversion, so an implementation should **move** its fields into the element
/// rather than clone them — a decorated container therefore costs no allocation
/// per build, and a widget does not have to be [`Clone`] at all.
///
/// # Example
///
/// ```
/// use aimer_widget_core::base::BuildContext;
/// use aimer_widget_core::{AnyElement, Widget};
///
/// // Deliberately not `Clone`: nothing copies a widget.
/// struct Label(String);
///
/// impl Widget for Label {
///     fn to_element(self, ctx: &BuildContext) -> AnyElement {
///         // The string is moved into the element that keeps it.
///         aimer_widget_core::ErrorWidget::new(&self.0).to_element(ctx)
///     }
/// }
///
/// let widget = Label(String::from("Aimer")).boxed();
/// assert!(widget.is_inline());
/// ```
pub trait Widget {
    fn key(&self) -> Option<crate::key::Key> {
        None
    }

    /// Consumes this widget and produces its element.
    ///
    /// The widget is gone once this returns, so an implementation moves its
    /// fields into the element instead of cloning them.
    fn to_element(self, ctx: &BuildContext) -> AnyElement
    where
        Self: Sized;

    /// Names the widget's type for diagnostics and reconciliation.
    ///
    /// A short type name such as `"Container"` is conventional. The default,
    /// `"Unknown"`, is only meant for widgets that never take part in
    /// stateful reconciliation.
    fn name(&self) -> &'static str {
        "Unknown"
    }

    /// Returns a cheap content hash of this widget's configuration.
    ///
    /// The framework treats equal `Some` hashes as "configuration unchanged", so
    /// a widget that overrides this must hash every field that influences the
    /// element it builds, its children's hashes included. Build it with a
    /// [`ContentHasher`](crate::ContentHasher) seeded with the widget's own type.
    /// The default, `None`, means "no hash available" and is never assumed equal
    /// to another widget's; a widget holding a closure has to answer `None`,
    /// since a closure cannot be hashed.
    #[inline]
    fn hash(&self) -> Option<crate::ContentHash> {
        None
    }

    /// Erases this widget into an inline-or-heap [`AnyWidget`].
    ///
    /// Values fitting the configured `Rubick` size and alignment are embedded
    /// directly in the returned owner. Other values use one heap allocation.
    /// Despite the historical method name, allocation is therefore not
    /// guaranteed. Moving an inline owner also moves this widget.
    ///
    /// Using [`Widget::notype`] instead because this is not meaningful
    fn boxed(self) -> AnyWidget
    where
        Self: Sized + 'static,
    {
        AnyWidget::new(self)
    }

    /// A shorthand of [`Option::<W>::None.notype()`]
    fn absent() -> AnyWidget
    where
        Self: Sized + 'static,
    {
        Option::<AnyWidget>::None.notype()
    }

    /// Erases this widget into an inline-or-heap [`AnyWidget`].
    ///
    /// Values fitting the configured `Rubick` size and alignment are embedded
    /// directly in the returned owner. Other values use one heap allocation.
    /// Despite the historical method name, allocation is therefore not
    /// guaranteed. Moving an inline owner also moves this widget.
    fn notype(self) -> AnyWidget
    where
        Self: Sized + 'static,
    {
        AnyWidget::new(self)
    }

    /// Wrap the Widget inside the Option<W>
    fn some(self) -> Option<Self>
    where
        Self: Sized + 'static,
    {
        Some(self)
    }

    /// Erases this widget using the supplied application UI allocator.
    ///
    /// The erased owner retains the allocator for as long as its heap payload
    /// exists, even if it is dropped outside the allocator's active scope.
    #[inline]
    fn boxed_in(self, allocator: &UiAllocator) -> AnyWidget
    where
        Self: Sized + 'static,
    {
        AnyWidget::new_in(self, allocator)
    }

    /// Returns the text content if this is a text widget.
    /// Used by the reconciliation system to update text elements in-place.
    fn text_content(&self) -> Option<&str> {
        None
    }
}

/// A function pointer that returns a widget is itself a widget.
///
/// Converting it calls the pointer once and converts the widget it returns, so
/// `fn() -> T` stands for "whatever `T` this function builds" wherever a child is
/// expected. That suits a part of the UI that needs no [`BuildContext`] and no
/// captured state: a static header, a divider, a placeholder.
///
/// # Notes
///
/// - Only a plain `fn` pointer qualifies. A function item must be coerced to
///   one first (`let pointer: fn() -> T = item;`), and a closure qualifies only
///   if it captures nothing. Anything that needs captured state should be a
///   widget of its own.
/// - The pointer is called at conversion time, so it runs again on every build
///   that places it. It is not called while the widget is merely held or erased.
/// - The pointer does not forward the returned widget's [`Widget::key`],
///   [`Widget::name`] or [`Widget::text_content`]: it reports the
///   defaults, because the widget does not exist until the pointer is called.
///
/// For a function that reads inherited state, see the `fn(&BuildContext) -> T`
/// implementation.
///
/// # Example
///
/// ```
/// use aimer_widget_core::{ErrorWidget, Widget};
///
/// fn divider() -> ErrorWidget {
///     ErrorWidget::new("divider")
/// }
///
/// // A function item coerces to a function pointer, which is the widget.
/// let pointer: fn() -> ErrorWidget = divider;
/// let widget = pointer.boxed();
/// assert!(widget.is_inline());
/// ```
impl<T: Widget + 'static> Widget for fn() -> T {
    fn to_element(self, ctx: &BuildContext) -> AnyElement
    where
        Self: Sized,
    {
        (self)().to_element(ctx)
    }
}

/// A function pointer that builds a widget from the [`BuildContext`] is itself a
/// widget.
///
/// Converting it calls the pointer once with the context the conversion is
/// running under, then converts the widget it returns. The function can
/// therefore read inherited state (a theme, a provider, the window metrics)
/// without the caller threading it through, and without a widget type of its
/// own.
///
/// The notes on the `fn() -> T` implementation apply here too: only a plain `fn` pointer or a non-capturing closure
/// qualifies, the pointer is called on every build that places it, and the
/// pointer itself reports the default `key`, `name`, `hash` and `text_content`.
///
/// The context is borrowed for the call only; the returned widget must not
/// borrow from it, since the widget is converted after the function returns.
///
/// # Example
///
/// ```
/// use aimer_widget_core::base::BuildContext;
/// use aimer_widget_core::{ErrorWidget, Widget};
///
/// fn banner(ctx: &BuildContext) -> ErrorWidget {
///     // Anything `ctx` can answer may shape the widget that is returned.
///     let _ = ctx;
///     ErrorWidget::new("banner")
/// }
///
/// let pointer: fn(&BuildContext) -> ErrorWidget = banner;
/// let widget = pointer.boxed();
/// assert!(widget.is_inline());
/// ```
impl<T: Widget + 'static> Widget for fn(&BuildContext) -> T {
    fn to_element(self, ctx: &BuildContext) -> AnyElement
    where
        Self: Sized,
    {
        (self)(ctx).to_element(ctx)
    }
}

/// The object-safe half of [`Widget`].
///
/// A consuming `fn to_element(self, ..)` cannot appear in a vtable: `dyn Widget`
/// has no size, so it cannot be passed by value. The erased handle still has to
/// convert whatever it holds, which leaves one way out — move the concrete value
/// out of its storage behind the erasure, then call the concrete method on the
/// moved value. [`DynWidget::to_element_in_place`] performs that move, because
/// it is implemented for every *sized* `W: Widget` and therefore knows the type
/// `dyn Widget` has forgotten.
///
/// This trait is an implementation detail of the erasure and is never written by
/// hand: the blanket implementation below covers every widget.
#[doc(hidden)]
pub trait DynWidget: 'static {
    /// Moves the widget out of `self` and converts it.
    ///
    /// # Safety
    ///
    /// The pointee is left uninitialized and must never be read or dropped
    /// again. The only caller is [`AnyWidget::into_element`], which marks the
    /// storage vacant before this runs.
    unsafe fn to_element_in_place(&mut self, ctx: &BuildContext) -> AnyElement;

    /// Forwards [`Widget::key`].
    ///
    /// The forwarding methods are named apart from the ones they forward to, so
    /// that a widget reached through an [`AnyWidget`] never makes a plain
    /// `widget.key()` ambiguous at a call site that has both traits in scope.
    fn dyn_key(&self) -> Option<crate::key::Key>;

    /// Forwards [`Widget::name`].
    fn dyn_name(&self) -> &'static str;

    /// Forwards [`Widget::hash`].
    fn dyn_hash(&self) -> Option<crate::ContentHash>;

    /// Forwards [`Widget::text_content`].
    fn dyn_text_content(&self) -> Option<&str>;
}

impl<W: Widget + 'static> DynWidget for W {
    #[inline]
    unsafe fn to_element_in_place(&mut self, ctx: &BuildContext) -> AnyElement {
        // SAFETY: The caller marked the storage vacant, so this bit copy is the
        // single remaining owner of the widget and the value is never dropped
        // in place. The borrow is exclusive, so nothing observes the
        // uninitialized bytes left behind.
        let widget = unsafe { std::ptr::read(self as *mut W) };
        widget.to_element(ctx)
    }

    #[inline]
    fn dyn_key(&self) -> Option<crate::key::Key> {
        Widget::key(self)
    }

    #[inline]
    fn dyn_name(&self) -> &'static str {
        Widget::name(self)
    }

    #[inline]
    fn dyn_hash(&self) -> Option<crate::ContentHash> {
        Widget::hash(self)
    }

    #[inline]
    fn dyn_text_content(&self) -> Option<&str> {
        Widget::text_content(self)
    }
}

// SAFETY: The template is `null::<W>()` coerced to the target, so it carries
// exactly `W`'s vtable and a null data address.
unsafe impl<W: DynWidget> aimer_rubick::ErasedFrom<W> for dyn DynWidget {
    const TEMPLATE: *const Self = std::ptr::null::<W>() as *const dyn DynWidget;
}

/// An owned, type-erased [`Widget`] with inline storage and heap fallback.
///
/// Widgets are the throwaway side of the tree: they are rebuilt every frame
/// and are small, so avoiding their allocation is worth spending owner bytes
/// on. `AnyWidget` reserves eight words of inline capacity, which covers the
/// common containers — a `Row` or `Column` is eight words — and leaves the
/// owner itself at nine words. Larger or over-aligned widgets transparently
/// take one pooled heap block.
///
/// `AnyWidget` is a thin wrapper around an [`aimer_rubick::Rubick`] owner, and
/// is exactly its size. `Deref` and `AsRef` expose the stored widget as
/// [`DynWidget`], the object-safe half of [`Widget`], and
/// [`AnyWidget::is_inline`] and [`AnyWidget::is_heap`] report the selected
/// mode. The conversion itself consumes the handle: [`AnyWidget::into_element`]
/// moves the widget out of this storage, so the erased path copies no more than
/// the direct one.
///
/// Moving an inline `AnyWidget` changes the address of its concrete widget. The
/// owner does not provide implicit unsizing or a stable-address guarantee;
/// construct it through [`Widget::boxed`] or [`AnyWidget::new`].
///
/// ```
/// use aimer_widget_core::base::BuildContext;
/// use aimer_widget_core::{AnyElement, Widget};
///
/// struct Badge;
///
/// impl Widget for Badge {
///     fn to_element(self, _ctx: &BuildContext) -> AnyElement {
///         unreachable!("this example only erases the widget")
///     }
/// }
///
/// let widget = Badge.boxed();
/// assert!(widget.is_inline());
/// ```
#[repr(transparent)]
pub struct AnyWidget(Rubick<dyn DynWidget, 8>);

impl AnyWidget {
    /// Payload bytes a widget may occupy and still be stored inside the handle.
    ///
    /// A wider or more strictly aligned widget takes one pooled heap block.
    pub const INLINE_CAPACITY: usize = Rubick::<dyn DynWidget, 8>::INLINE_CAPACITY;

    /// Erases `widget`, embedding it when it fits and pooling it otherwise.
    ///
    /// This is what [`Widget::boxed`] calls; it exists so a widget can be erased
    /// without importing the trait.
    #[inline]
    pub fn new<W: Widget + 'static>(widget: W) -> Self {
        Self(Rubick::erase(widget))
    }

    /// Erases `widget` using the supplied application UI allocator.
    ///
    /// The owner retains the allocator for as long as its heap payload exists,
    /// even if it is dropped outside the allocator's active scope.
    #[inline]
    pub fn new_in<W: Widget + 'static>(widget: W, allocator: &UiAllocator) -> Self {
        Self(Rubick::erase_in(widget, allocator))
    }

    /// Returns whether the widget is stored inside this handle, with no
    /// separate allocation.
    #[inline]
    pub fn is_inline(&self) -> bool {
        self.0.is_inline()
    }

    /// Returns whether the widget lives in a separate heap block.
    #[inline]
    pub fn is_heap(&self) -> bool {
        self.0.is_heap()
    }

    /// Consumes this handle and builds the widget's element.
    ///
    /// The widget is moved out of its storage, converted, and the storage is
    /// returned to the pool. Nothing is cloned, and the widget's destructor runs
    /// exactly once — inside [`Widget::to_element`], on whatever that method
    /// chooses not to keep — including when the conversion unwinds.
    #[inline]
    pub fn into_element(self, ctx: &BuildContext) -> AnyElement {
        // SAFETY: `take` installs the vacant operation table before the closure
        // runs and releases the pooled block afterwards, on both the normal and
        // the unwinding path. The closure moves the widget out exactly once and
        // never drops it in place, which is the contract `take` requires.
        return unsafe { self.0.take(|widget| (*widget).to_element_in_place(ctx)) };
    }
}

impl Deref for AnyWidget {
    type Target = dyn DynWidget;

    #[inline]
    fn deref(&self) -> &Self::Target {
        &*self.0
    }
}

impl AsRef<dyn DynWidget> for AnyWidget {
    #[inline]
    fn as_ref(&self) -> &(dyn DynWidget + 'static) {
        &*self.0
    }
}

impl Widget for AnyWidget {
    fn key(&self) -> Option<crate::key::Key> {
        self.as_ref().dyn_key()
    }

    #[inline]
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        self.into_element(ctx)
    }

    fn name(&self) -> &'static str {
        self.as_ref().dyn_name()
    }

    #[inline]
    fn hash(&self) -> Option<crate::ContentHash> {
        self.as_ref().dyn_hash()
    }

    fn text_content(&self) -> Option<&str> {
        self.as_ref().dyn_text_content()
    }

    /// Returns this owner unchanged.
    ///
    /// An [`AnyWidget`] is already erased, so wrapping it again would store an
    /// owner inside an owner: one extra indirection on every borrow and, since
    /// the inner owner is larger than the inline capacity, one guaranteed
    /// allocation per rebuild.
    #[inline]
    fn boxed(self) -> AnyWidget
    where
        Self: Sized + 'static,
    {
        self
    }

    /// Returns this owner unchanged, for the same reason as
    /// [`Widget::boxed`].
    #[inline]
    fn notype(self) -> AnyWidget
    where
        Self: Sized + 'static,
    {
        self
    }

    #[inline]
    fn boxed_in(self, _allocator: &UiAllocator) -> AnyWidget
    where
        Self: Sized + 'static,
    {
        self
    }
}

/// The widget of an expression that never produces a value.
///
/// This is what lets `todo!()`, `unimplemented!()`, `panic!()` and any other
/// diverging expression stand in for a widget. In edition 2024 a function body
/// that only diverges is inferred to return `!`, so without this impl a stubbed
/// `-> impl Widget` does not compile while the screen is still being written.
///
/// No value of type `!` exists, so [`Widget::to_element`] can never run.
///
/// # Examples
///
/// ```
/// use aimer_widget_core::Widget;
///
/// fn settings_page() -> impl Widget {
///     todo!("the settings page")
/// }
/// # let _ = settings_page;
/// ```
impl Widget for ! {
    #[inline]
    fn to_element(self, _ctx: &BuildContext) -> AnyElement {
        self
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use super::*;
    use crate::{Drawable, Element, EventElement, LayoutElement, Rebuildable, VisitorElement};

    /// Payload bytes an [`AnyWidget`] holds without allocating.
    const WIDGET_CAPACITY: usize = AnyWidget::INLINE_CAPACITY;

    // The functions below are never called: what is checked is that they
    // compile. In edition 2024 a body that is only `todo!()` is inferred as
    // `!`, which has to be a `Widget` for `-> impl Widget` to accept it.

    #[allow(dead_code)]
    fn stub_with_todo() -> impl Widget {
        todo!()
    }

    #[allow(dead_code)]
    fn stub_with_unimplemented() -> impl Widget {
        unimplemented!("a placeholder while the screen is being written")
    }

    #[allow(dead_code)]
    fn stub_with_panic() -> impl Widget {
        panic!("not reachable yet")
    }

    #[allow(dead_code)]
    fn stub_that_diverges_in_one_branch(ready: bool) -> impl Widget {
        if ready {
            crate::ErrorWidget::new("ready")
        } else {
            todo!()
        }
    }

    /// A stubbed widget keeps working as a child, wherever a `Widget` is taken.
    #[test]
    fn a_diverging_expression_can_stand_in_for_a_widget() {
        fn takes_a_widget(_widget: impl Widget + 'static) {}
        #[allow(dead_code)]
        fn as_a_child() {
            takes_a_widget(todo!());
        }
        // Compiling is the check.
    }

    #[test]
    fn the_wrapper_is_exactly_as_large_as_the_owner_it_wraps() {
        assert_eq!(
            size_of::<AnyWidget>(),
            size_of::<Rubick<dyn DynWidget, 8>>(),
            "wrapping the owner must not add a word to every child handle"
        );
        assert_eq!(size_of::<AnyWidget>(), 9 * size_of::<usize>());
        assert_eq!(align_of::<AnyWidget>(), align_of::<Rubick<dyn DynWidget, 8>>());
    }

    #[test]
    fn new_and_boxed_erase_identically_and_a_boxed_handle_is_not_wrapped_again() {
        let direct = AnyWidget::new(StorageWidget([0; 1]));
        let boxed = StorageWidget([0; 1]).boxed();
        assert_eq!(direct.is_inline(), boxed.is_inline());
        assert_eq!(direct.name(), boxed.name());

        let rebox = direct.boxed();
        assert!(rebox.is_inline(), "boxing a handle returns it unchanged");
    }

    struct StorageWidget<const N: usize>([u8; N]);

    impl<const N: usize> Widget for StorageWidget<N> {
        fn to_element(self, _ctx: &BuildContext) -> AnyElement {
            panic!("storage contract test does not build an element")
        }

        fn name(&self) -> &'static str {
            "StorageWidget"
        }
    }

    #[test]
    fn erased_widgets_select_inline_or_heap_storage_and_dispatch_after_moves() {
        let inline = StorageWidget([]).boxed();
        let heap = StorageWidget([0; WIDGET_CAPACITY + 1]).boxed();

        assert!(inline.is_inline());
        assert!(heap.is_heap());

        let owners = std::hint::black_box([inline, heap]);
        assert_eq!(Widget::name(&owners[0]), "StorageWidget");
        assert_eq!(Widget::name(&owners[1]), "StorageWidget");
    }

    struct HashedWidget(u32);

    impl Widget for HashedWidget {
        fn to_element(self, _ctx: &BuildContext) -> AnyElement {
            panic!("hash contract test does not build an element")
        }

        fn hash(&self) -> Option<crate::ContentHash> {
            use std::hash::Hash;
            let mut hasher = crate::ContentHasher::new::<Self>();
            self.0.hash(&mut hasher);
            hasher.finish_hash()
        }
    }

    #[test]
    fn hash_defaults_to_none_and_is_forwarded_through_erasure() {
        assert_eq!(Widget::hash(&StorageWidget([0; 1])), None);
        assert_eq!(Widget::hash(&StorageWidget([0; 1]).boxed()), None);

        let expected = Widget::hash(&HashedWidget(0xA11CE));
        assert!(expected.is_some());
        let inline = HashedWidget(0xA11CE).boxed();
        assert_eq!(Widget::hash(&inline), expected);
        let moved = std::hint::black_box(inline);
        assert_eq!(Widget::hash(&moved), expected);
        assert_eq!(Widget::name(&moved), "Unknown");
    }

    #[test]
    fn boxed_in_uses_the_supplied_ui_memory() {
        let memory = aimer_rubick::UiMemory::new(2 * 1024 * 1024);
        let allocator = memory.allocator();
        let widget = StorageWidget([0; WIDGET_CAPACITY + 1]).boxed_in(&allocator);

        assert!(widget.is_heap());
        assert_eq!(allocator.committed_bytes(), 2 * 1024 * 1024);
    }

    #[test]
    fn an_erased_widget_costs_its_capacity_plus_one_word() {
        assert_eq!(WIDGET_CAPACITY / size_of::<usize>(), 8);
        assert_eq!(size_of::<AnyWidget>(), 9 * size_of::<usize>());
        assert_eq!(size_of::<AnyElement>(), 5 * size_of::<usize>());
    }

    #[test]
    fn container_sized_widgets_are_erased_without_allocating() {
        let container = StorageWidget([0; WIDGET_CAPACITY]).boxed();

        assert!(
            container.is_inline(),
            "a container sized widget must fit the erased owner"
        );
        assert!(container.0.is_direct(), "erasing must not store projection adapters");
    }

    #[test]
    fn erasing_an_already_erased_widget_returns_the_same_owner() {
        let inline = StorageWidget([0; WIDGET_CAPACITY]).boxed();
        let inline = inline.boxed();

        assert!(
            inline.is_inline(),
            "re-erasing must not wrap the owner in another owner"
        );
        assert_eq!(Widget::name(&inline), "StorageWidget");

        // A heap payload keeps its allocation across owner moves, so its
        // address proves that no second erasure took place.
        let heap = StorageWidget([0; WIDGET_CAPACITY + 1]).boxed();
        let address = heap.as_ref() as *const dyn DynWidget as *const u8;
        let heap = heap.boxed();

        assert!(heap.is_heap());
        assert_eq!(
            heap.as_ref() as *const dyn DynWidget as *const u8,
            address,
            "the payload must not be re-erased into a new allocation"
        );

        let heap = heap.notype();
        assert!(heap.is_heap());
        assert_eq!(
            heap.as_ref() as *const dyn DynWidget as *const u8,
            address,
            "`notype` on an erased widget must not re-erase it either"
        );
    }

    struct DroppingWidget<const N: usize> {
        drops: Rc<Cell<usize>>,
        _bytes: [u8; N],
    }

    impl<const N: usize> Drop for DroppingWidget<N> {
        fn drop(&mut self) {
            self.drops.set(self.drops.get() + 1);
        }
    }

    impl<const N: usize> Widget for DroppingWidget<N> {
        fn to_element(self, _ctx: &BuildContext) -> AnyElement {
            panic!("drop contract test does not build an element")
        }
    }

    #[test]
    fn erased_widgets_drop_inline_and_heap_values_exactly_once() {
        let drops = Rc::new(Cell::new(0));
        {
            let inline = DroppingWidget {
                drops: Rc::clone(&drops),
                _bytes: [],
            }
            .boxed();
            let heap = DroppingWidget {
                drops: Rc::clone(&drops),
                _bytes: [0; WIDGET_CAPACITY],
            }
            .boxed();

            assert!(inline.is_inline());
            assert!(heap.is_heap());
        }

        assert_eq!(drops.get(), 2);
    }

    /// Records its own destruction, so a test can count how many times the
    /// value behind an erased widget is destroyed.
    struct DropRecorder {
        drops: Rc<Cell<usize>>,
    }

    impl Drop for DropRecorder {
        fn drop(&mut self) {
            self.drops.set(self.drops.get() + 1);
        }
    }

    fn recorder(drops: &Rc<Cell<usize>>) -> DropRecorder {
        DropRecorder {
            drops: Rc::clone(drops),
        }
    }

    /// A widget that is deliberately neither [`Clone`] nor [`Copy`], so the
    /// conversion has no way to reproduce it: whatever the element ends up
    /// holding must be the very value that was erased.
    struct Moved {
        recorder: DropRecorder,
        label: String,
        observed: Rc<Cell<*const u8>>,
    }

    /// Keeps the widget's fields alive, which is all the ownership tests ask of
    /// an element.
    struct MovedElement {
        _recorder: DropRecorder,
        _label: String,
    }

    impl VisitorElement for MovedElement {}

    impl Element for MovedElement {
        fn name(&self) -> &'static str {
            "MovedElement"
        }
    }

    impl Drawable for MovedElement {
        fn update(&self, _ctx: &BuildContext) {}
    }

    impl EventElement for MovedElement {}
    impl LayoutElement for MovedElement {}
    impl Rebuildable for MovedElement {}

    impl Widget for Moved {
        fn to_element(self, _ctx: &BuildContext) -> AnyElement {
            self.observed.set(self.label.as_ptr());
            MovedElement {
                _recorder: self.recorder,
                _label: self.label,
            }
            .boxed()
        }
    }

    /// A widget too wide for inline storage, so its payload is pooled.
    struct Wide {
        recorder: DropRecorder,
        _bytes: [usize; 8],
    }

    impl Widget for Wide {
        fn to_element(self, _ctx: &BuildContext) -> AnyElement {
            MovedElement {
                _recorder: self.recorder,
                _label: String::new(),
            }
            .boxed()
        }
    }

    /// A widget whose conversion fails *after* the move has happened, which is
    /// the only window in which the value is owned by neither its storage nor
    /// its element.
    #[cfg(panic = "unwind")]
    struct Failing {
        _recorder: DropRecorder,
    }

    #[cfg(panic = "unwind")]
    impl Widget for Failing {
        fn to_element(self, _ctx: &BuildContext) -> AnyElement {
            panic!("exercise an unwind out of to_element");
        }
    }

    /// Address of the payload behind an erased widget.
    fn payload_address(widget: &AnyWidget) -> *const u8 {
        widget.as_ref() as *const dyn DynWidget as *const u8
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
            crate::base::WindowHandle::headless(Default::default(), 1.0),
            tokio::runtime::Handle::current(),
        )
    }

    #[tokio::test]
    async fn building_an_erased_widget_moves_it_instead_of_copying_it() {
        let drops = Rc::new(Cell::new(0));
        let observed = Rc::new(Cell::new(std::ptr::null()));
        let widget = Moved {
            recorder: recorder(&drops),
            label: String::from("Aimer"),
            observed: Rc::clone(&observed),
        };
        let buffer = widget.label.as_ptr();

        let element = widget.boxed().into_element(&context());

        assert_eq!(element.name(), "MovedElement");
        assert_eq!(
            observed.get(),
            buffer,
            "the string buffer travelled through the erasure without being copied"
        );
        assert_eq!(
            drops.get(),
            0,
            "the widget's fields were moved into the element, not copied and destroyed"
        );
    }

    #[tokio::test]
    async fn building_a_pooled_widget_returns_its_block() {
        let drops = Rc::new(Cell::new(0));
        let widget = Wide {
            recorder: recorder(&drops),
            _bytes: [0; 8],
        }
        .boxed();
        assert!(widget.is_heap(), "the fixture must exercise pooled storage");
        let block = payload_address(&widget);

        let element = widget.into_element(&context());
        assert_eq!(element.name(), "MovedElement");

        let rebuilt = Wide {
            recorder: recorder(&drops),
            _bytes: [0; 8],
        }
        .boxed();

        assert_eq!(
            payload_address(&rebuilt),
            block,
            "a consumed widget must hand its block back to the pool"
        );
        assert_eq!(drops.get(), 0);
    }

    #[tokio::test]
    async fn a_built_widget_is_destroyed_exactly_once() {
        let drops = Rc::new(Cell::new(0));
        let element = Moved {
            recorder: recorder(&drops),
            label: String::from("built"),
            observed: Rc::new(Cell::new(std::ptr::null())),
        }
        .boxed()
        .into_element(&context());

        assert_eq!(drops.get(), 0, "the element owns the moved value");
        drop(element);
        assert_eq!(drops.get(), 1, "the moved value is destroyed exactly once");
    }

    #[cfg(panic = "unwind")]
    #[tokio::test]
    async fn a_panicking_conversion_destroys_the_widget_exactly_once() {
        use std::panic::{AssertUnwindSafe, catch_unwind};

        let drops = Rc::new(Cell::new(0));
        let ctx = context();
        let result = catch_unwind(AssertUnwindSafe(|| {
            Failing {
                _recorder: recorder(&drops),
            }
            .boxed()
            .into_element(&ctx)
        }));

        assert!(result.is_err());
        assert_eq!(
            drops.get(),
            1,
            "the moved widget is destroyed by the unwind and never again by its storage"
        );
    }

    #[tokio::test]
    async fn nested_handles_collapse_into_one_element() {
        let drops = Rc::new(Cell::new(0));
        let widget = Moved {
            recorder: recorder(&drops),
            label: String::from("nested"),
            observed: Rc::new(Cell::new(std::ptr::null())),
        }
        .boxed()
        .boxed();

        let element = widget.into_element(&context());

        assert_eq!(element.name(), "MovedElement");
        assert_eq!(drops.get(), 0);
        drop(element);
        assert_eq!(
            drops.get(),
            1,
            "re-erasing must not add a second owner of the same value"
        );
    }
}
