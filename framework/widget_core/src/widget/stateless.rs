use std::cell::{Cell, UnsafeCell};
use crate::inspect::InspectProperties;
use std::rc::Rc;

use aimer_attribute::position::Vec2d;
use aimer_attribute::size::{ResolvedSize, Size};

use crate::base::*;
use std::hash::Hash;
use crate::{ContentHash, ContentHasher};
use crate::widget::recovery::{BuildPhase, build_or_error};
use crate::widget::stateful::{RebuildCallBack, SyncChild};
use crate::{
    AnyElement, AnyWidget, Drawable, Element, EventElement, EventTreeRole, LayoutElement,
    Rebuildable, VisitorElement, Widget,
};
/// A widget that describes its UI purely from its own fields and the
/// [`BuildContext`], and owns no mutable state of its own.
///
/// Implement [`build`](StatelessWidget::build) and put
/// `#[derive(StatelessWidget)]` on the struct; that is all a stateless widget
/// needs. The derive writes the [`Widget`] impl for you, so there is no
/// `to_element` to implement by hand, prefer it over implementing `Widget`
/// directly. The trait alone does not make a type a `Widget`, which is what
/// lets the derive avoid a blanket impl that would conflict with every
/// hand-written `Widget`. The generated element keeps the widget itself rather
/// than a copy, so it can call `build` again whenever it is marked dirty.
///
/// `build` therefore may run many times, after a parent rebuild, or when the
/// window is resized and `build` read something such as `MediaQuery` from the
/// context. Treat it as a pure description: derive everything from `self` and
/// `ctx`, and leave timers, subscriptions and other side effects out of it. If
/// the widget has to remember something between builds, a counter, a hover
/// flag, an animation controller, it needs a
/// [`StatefulWidget`](crate::StatefulWidget) instead.
///
/// A named struct with a field `key: Option<Key>` has that key forwarded to
/// its element, which gives the widget a stable identity across rebuilds.
///
/// # Examples
///
/// ```rust,ignore
/// use aimer::*;
///
/// #[derive(StatelessWidget)]
/// struct Greeting {
///     name: String,
/// }
///
/// impl StatelessWidget for Greeting {
///     fn build(&self, _ctx: &BuildContext) -> impl Widget {
///         Text::new(format!("Hello, {}", self.name))
///     }
/// }
/// ```
pub trait StatelessWidget {
    /// Describes the UI for the current configuration.
    ///
    /// Called every time the widget's element is built or rebuilt, with `&self`
    /// because the widget is kept for later rebuilds. Keep it cheap and free of
    /// side effects: it sits on the rebuild path and can run on every frame
    /// that invalidates the widget.
    fn build(&self, ctx: &BuildContext) -> impl Widget;

    /// Tells an inspector what this widget is set to, shown beside it in the
    /// tree. The default says nothing.
    ///
    /// Asked only while a tool reads the tree, so it may format freely.
    ///
    /// # Examples
    ///
    /// ```rust,ignore
    /// fn inspect(&self, properties: &mut InspectProperties) {
    ///     properties.add("name", &self.name).add("unread", self.unread);
    /// }
    /// ```
    fn inspect(&self, _properties: &mut InspectProperties) {}
}

/// A [`StatelessWidget`] kept to be asked about itself, whatever its type.
#[cfg(debug_assertions)]
trait InspectWidget {
    fn inspect_widget(&self, properties: &mut InspectProperties);
}

#[cfg(debug_assertions)]
impl<W: StatelessWidget> InspectWidget for W {
    fn inspect_widget(&self, properties: &mut InspectProperties) {
        self.inspect(properties);
    }
}

/// Wraps any [`Widget`] and attaches a static debug name.
///
/// Used by `#[derive(WidgetConstructor)]` to preserve the source widget's
/// identity in the retained tree. It does not change layout, drawing, events,
/// or child identity. If the produced element already reports the requested
/// name, no extra wrapper is created.
pub struct NamedWidget {
    inner: AnyWidget,
    name: &'static str,
}

impl NamedWidget {
    /// Wraps an already type-erased widget with a static debug name.
    ///
    /// The wrapper forwards dirty rebuilding to its child but cannot recreate
    /// the source widget itself because it stores no build closure.
    pub fn new(inner: AnyWidget, name: &'static str) -> Self {
        Self { inner, name }
    }
}

impl Widget for NamedWidget {
    fn hash(&self) -> Option<ContentHash> {
        let mut hasher = ContentHasher::new::<Self>();
        self.name.hash(&mut hasher);
        hasher.write_child(self.inner.hash());
        hasher.finish_hash()
    }

    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        let child = self.inner.into_element(ctx);
        if child.name() == self.name {
            return child;
        }
        // A `NamedWidget` only wraps an already-built element; it has no build
        // closure of its own, so it is not self-rebuildable, it still forwards
        // rebuild/dirty marking to its child.
        StatelessElement::wrapper(child, None, self.name).boxed()
    }

    fn name(&self) -> &'static str {
        self.name
    }
}

impl EventElement for StatelessElement {
    fn event_tree_role(&self) -> EventTreeRole {
        EventTreeRole::Transparent
    }
}

impl Rebuildable for StatelessElement {
    fn rebuild_if_dirty(&self, ctx: &BuildContext) {
        StatelessElement::rebuild_if_dirty(self, ctx);
    }

    fn mark_needs_rebuild(&self) {
        let _mark = crate::components::element::begin_rebuild_mark();
        crate::components::element::with_rebuild_invalidation(|| {
            // Unlike a `State`, a stateless element is built from a closure, and
            // a closure may read anything it captured, so every mark reaches it
            // (see `StatefulElement::mark_needs_rebuild` for the stateful case).
            self.dirty_source.mark();
            // Safety: single-threaded rendering pipeline.
            let child = unsafe { &*self.child.0.get() };
            child.mark_needs_rebuild();
        });
    }

    fn option_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    #[inline]
    fn self_rebuilding(&self) -> Option<&dyn crate::components::rebuildable::SelfRebuilding> {
        Some(self)
    }
}

impl crate::components::rebuildable::SelfRebuilding for StatelessElement {
    #[inline]
    fn is_dirty(&self) -> bool {
        self.dirty.get()
    }

    #[inline]
    fn set_rebuild_path(&self, path: &[crate::ElementId]) {
        self.dirty_source.set_path(path);
    }

    #[inline]
    fn set_rebuild_path_if_missing(&self, path: &[crate::ElementId]) {
        self.dirty_source.set_path_if_missing(path);
    }

    /// A stateless element is always rebuilt on a placement.
    #[inline]
    fn reads_inherited_context(&self) -> bool {
        true
    }
}

pub struct StatelessElement {
    /// Swappable child, so a rebuild can replace the subtree in place while
    /// `visit_children<'a>` can still hand out `&'a` references to it.
    pub(crate) child: SyncChild,
    #[doc(hidden)]
    pub dirty: Rc<Cell<bool>>,
    pub(crate) dirty_source: Rc<crate::components::element::DirtySource>,
    /// Re-runs the source widget's `build()` (re-reading `MediaQuery`).
    /// `None` for pure wrappers (e.g. `NamedWidget`) that cannot rebuild
    /// themselves.
    pub(crate) rebuild_fn: Option<Rc<RebuildCallBack>>,
    /// The widget `rebuild_fn` builds, when the element was made from one.
    ///
    /// Kept only in debug builds, the only ones an inspector can read.
    #[cfg(debug_assertions)]
    inspected: Option<Rc<dyn InspectWidget>>,
    /// Last invalidation generation whose descendant rebuild work was visited.
    /// A clean element can skip the entire retained subtree until a state,
    /// dependency, or explicit dirty mark advances the generation.
    rebuild_invalidation_generation: Cell<u64>,
    pub key: Option<crate::key::Key>,
    pub debug_name: &'static str,
}

impl StatelessElement {
    pub fn from_builder(
        ctx: &BuildContext,
        rebuild_fn: impl Fn(&BuildContext) -> AnyElement + 'static,
        key: Option<crate::key::Key>,
        debug_name: &'static str,
    ) -> Self {
        let dirty = Rc::new(Cell::new(false));
        let consumer = BuildConsumer::new(dirty.clone());
        let dirty_source = consumer.dirty_source();
        let rebuild_fn: Rc<RebuildCallBack> = Rc::new(rebuild_fn);
        let child = ctx.with_build_consumer(consumer.clone(), |ctx| {
            build_or_error(debug_name, BuildPhase::Build, || rebuild_fn(ctx))
        });
        let rebuild = Rc::new(move |ctx: &BuildContext| {
            ctx.with_build_consumer(consumer.clone(), |ctx| {
                build_or_error(debug_name, BuildPhase::Build, || rebuild_fn(ctx))
            })
        });
        Self {
            child: SyncChild(UnsafeCell::new(child)),
            dirty,
            dirty_source,
            rebuild_fn: Some(rebuild),
            #[cfg(debug_assertions)]
            inspected: None,
            rebuild_invalidation_generation: Cell::new(u64::MAX),
            key,
            debug_name,
        }
    }

    /// The element of a [`StatelessWidget`], as `#[derive(StatelessWidget)]`
    /// makes it: [`from_builder`](Self::from_builder) over its `build`, keeping
    /// the widget to ask it about itself.
    #[doc(hidden)]
    pub fn from_widget<W: StatelessWidget + 'static>(
        ctx: &BuildContext,
        widget: W,
        key: Option<crate::key::Key>,
        debug_name: &'static str,
    ) -> Self {
        // Only a debug build can be inspected, so only it pays for sharing the
        // widget with the element.
        #[cfg(debug_assertions)]
        {
            let widget = Rc::new(widget);
            let built = widget.clone();
            let mut element = Self::from_builder(
                ctx,
                move |ctx| Widget::to_element(built.build(ctx), ctx),
                key,
                debug_name,
            );
            element.inspected = Some(widget);
            element
        }
        #[cfg(not(debug_assertions))]
        Self::from_builder(ctx, move |ctx| Widget::to_element(widget.build(ctx), ctx), key, debug_name)
    }

    /// Create a self-rebuildable stateless element. `rebuild_fn` re-invokes the
    /// widget's `build()` with a fresh `BuildContext`, so
    /// `MediaQuery`-dependent widgets update when marked dirty (e.g. on
    /// window resize).
    pub fn new(
        child: AnyElement,
        rebuild_fn: impl Fn(&BuildContext) -> AnyElement + 'static,
        key: Option<crate::key::Key>,
        debug_name: &'static str,
    ) -> Self {
        let dirty = Rc::new(Cell::new(false));
        Self {
            child: SyncChild(UnsafeCell::new(child)),
            dirty_source: crate::components::element::DirtySource::new(dirty.clone()),
            dirty,
            rebuild_fn: Some(Rc::new(rebuild_fn)),
            #[cfg(debug_assertions)]
            inspected: None,
            rebuild_invalidation_generation: Cell::new(u64::MAX),
            key,
            debug_name,
        }
    }

    /// Create a non-rebuildable wrapper. It never re-runs a `build()` of its
    /// own but still propagates dirty marking and rebuilds to its child.
    pub fn wrapper(
        child: AnyElement,
        key: Option<crate::key::Key>,
        debug_name: &'static str,
    ) -> Self {
        let dirty = Rc::new(Cell::new(false));
        Self {
            child: SyncChild(UnsafeCell::new(child)),
            dirty_source: crate::components::element::DirtySource::new(dirty.clone()),
            dirty,
            rebuild_fn: None,
            #[cfg(debug_assertions)]
            inspected: None,
            rebuild_invalidation_generation: Cell::new(u64::MAX),
            key,
            debug_name,
        }
    }

    /// If dirty, rebuild the child and preserve live state from the old
    /// subtree.
    pub fn rebuild_if_dirty(&self, ctx: &BuildContext) {
        #[cfg(feature = "frame-stats")]
        crate::rebuild_stats::record_stateless_check();
        let invalidation_generation =
            crate::components::element::rebuild_invalidation_generation();
        if !self.dirty.get()
            && self.rebuild_invalidation_generation.get() == invalidation_generation
        {
            return;
        }
        self.rebuild_invalidation_generation
            .set(invalidation_generation);

        let Some(rebuild_fn) = self.rebuild_fn.clone() else {
            // Pure wrapper: cannot rebuild itself, only propagate.
            let child = unsafe { &*self.child.0.get() };
            child.rebuild_if_dirty(ctx);
            self.dirty_source.clear();
            return;
        };

        if !self.dirty.get() {
            let child = unsafe { &*self.child.0.get() };
            child.rebuild_if_dirty(ctx);
            return;
        }

        #[cfg(feature = "frame-stats")]
        crate::rebuild_stats::record_stateless_build();
        aimer_element::note_build();
        // The elements the new child is converted into wait for the carry below
        // before they build; see `DeferredBuilds`.
        let deferred = crate::widget::stateful::DeferredBuilds::enter();
        let keyed = crate::widget::stateful::KeyedWatch::start();
        let new_child = rebuild_fn(ctx);
        let keyed_in_new = !keyed.made_none();
        // The old child is not rebuilt in place first: it is about to be replaced,
        // so what it would build is dropped, and the state of its dirty elements
        // reaches the new child through the carry below, which applies what
        // was queued for it. What the new child shares with it, a retained part,
        // is rebuilt where it now stands, after the install.

        {
            let old_child = unsafe { &*self.child.0.get() };
            // Only the subtree below this element is replaced, and it is
            // registered again below, so the index of dirty paths outside it
            // stays valid and the next pass walks the path to what changed.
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
        }

        unsafe {
            *self.child.0.get() = new_child;
        }

        self.dirty_source.clear();
        let installed = unsafe { &*self.child.0.get() };
        // Whatever the carry left unbuilt is built before this returns.
        deferred.finish(installed.as_ref(), ctx);
        crate::components::element::rebuild_replaced_subtree(installed.as_ref(), ctx);
    }
}

impl Drawable for StatelessElement {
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
        // Safety: single-threaded rendering pipeline.
        let child = unsafe { &*self.child.0.get() };
        child.update(ctx);
    }

    #[inline]
    fn paints_nothing(&self) -> bool {
        true
    }

    fn can_paint(&self, _ctx: &BuildContext) -> bool {
        // Stateless elements rebuild and forward to a child; their retained
        // node is transparent and the child owns its own paint list.
        true
    }

    fn paint(&self, ctx: &BuildContext) {
        let canvas = aimer_canvas::Canvas::of(ctx);
        canvas.finish();
    }

    #[inline]
    fn paint_bounds(&self, ctx: &BuildContext) -> Option<ResolvedSize> {
        unsafe { &*self.child.0.get() }.paint_bounds(ctx)
    }

    #[inline]
    fn paint_outsets(&self, ctx: &BuildContext) -> Option<[f32; 4]> {
        unsafe { &*self.child.0.get() }.paint_outsets(ctx)
    }

    #[inline]
    fn child_geometry(
        &self,
        ctx: &BuildContext,
        child: &dyn Element,
    ) -> Option<(aimer_cupid::draw_cmd::Rect, Option<aimer_cupid::draw_cmd::Rect>)> {
        unsafe { &*self.child.0.get() }.child_geometry(ctx, child)
    }

    #[inline]
    fn child_geometry_at(
        &self,
        ctx: &BuildContext,
        child: &dyn Element,
        child_index: usize,
    ) -> Option<(aimer_cupid::draw_cmd::Rect, Option<aimer_cupid::draw_cmd::Rect>)> {
        unsafe { &*self.child.0.get() }
            .child_geometry_at(ctx, child, child_index)
    }

    #[inline]
    fn child_context_at<'a>(
        &self,
        ctx: &BuildContext<'a>,
        child: &dyn Element,
        child_index: usize,
    ) -> Option<BuildContext<'a>> {
        unsafe { &*self.child.0.get() }
            .child_context_at(ctx, child, child_index)
    }

    #[inline]
    fn sync_paint_geometry(&self, ctx: &BuildContext) {
        let child = unsafe { &*self.child.0.get() };
        child.forward_paint_geometry(ctx);
    }

}

impl LayoutElement for StatelessElement {
    #[inline]
    fn is_layout_stable(&self) -> bool {
        self.rebuild_fn.is_none()
            && unsafe { &*self.child.0.get() }.is_layout_stable()
    }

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
    fn pos_start_end(&self) -> Option<(Vec2d, Vec2d)> {
        unsafe { &*self.child.0.get() }.pos_start_end()
    }
}

impl VisitorElement for StatelessElement {
    fn visit_children<'a>(&'a self, visitor: &mut dyn FnMut(&'a dyn Element)) {
        // Safety: single-threaded rendering pipeline; the returned reference is
        // valid for `'a` because the child lives inside `self`.
        let child = unsafe { &*self.child.0.get() };
        visitor(child.as_ref());
    }


    fn reconciliation_key(&self) -> Option<&crate::Key> {
        self.key.as_ref()
    }
}

impl Element for StatelessElement {
    fn name(&self) -> &'static str {
        self.debug_name
    }

    #[cfg(debug_assertions)]
    fn inspect(&self, properties: &mut InspectProperties) {
        if let Some(widget) = &self.inspected {
            widget.inspect_widget(properties);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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

    /// Only a debug build keeps what an inspector asks about.
    #[cfg(debug_assertions)]
    mod inspection {
        use super::*;

        struct LeafWidget;

        impl Widget for LeafWidget {
            fn to_element(self, _ctx: &BuildContext) -> AnyElement {
                Leaf.boxed()
            }
        }

        fn said(element: &dyn Element) -> Vec<(String, String)> {
            let mut properties = crate::inspect::InspectProperties::default();
            element.inspect(&mut properties);
            properties.into_entries()
        }

        fn count_of(count: usize) -> Vec<(String, String)> {
            vec![("count".to_owned(), count.to_string())]
        }

        struct Badge {
            count: usize,
        }

        impl StatelessWidget for Badge {
            fn build(&self, _ctx: &BuildContext) -> impl Widget {
                LeafWidget
            }

            fn inspect(&self, properties: &mut crate::inspect::InspectProperties) {
                properties.add("count", self.count);
            }
        }

        #[test]
        fn a_stateless_widget_says_what_it_is_set_to_and_still_does_after_rebuilding() {
            let ctx = dummy_build_context();
            let element = StatelessElement::from_widget(&ctx, Badge { count: 3 }, None, "Badge");
            assert_eq!(said(&element), count_of(3));
            element.mark_needs_rebuild();
            element.rebuild_if_dirty(&ctx);
            assert_eq!(said(&element.boxed()), count_of(3));
        }

        struct Tally;

        struct TallyState {
            count: usize,
        }

        impl Widget for Tally {
            fn to_element(self, ctx: &BuildContext) -> AnyElement {
                crate::StatefulElement::new::<Self, TallyState>(self, ctx).0.boxed()
            }
        }

        impl crate::State<Tally> for TallyState {
            fn create(_widget: Tally) -> Self {
                Self { count: 2 }
            }

            fn build(_this: crate::StateView<Self>, _ctx: &BuildContext) -> impl Widget {
                LeafWidget
            }

            fn inspect(&self, properties: &mut crate::inspect::InspectProperties) {
                properties.add("count", self.count);
            }
        }

        #[test]
        fn a_state_says_what_it_holds_as_it_is_now() {
            let ctx = dummy_build_context();
            let (element, updater) = crate::StatefulElement::new::<Tally, TallyState>(Tally, &ctx);
            assert_eq!(said(&element), count_of(2));
            updater.set_state(|state| state.count += 1);
            element.rebuild_if_dirty(&ctx);
            assert_eq!(said(&element.boxed()), count_of(3));
        }
    }

    /// Minimal leaf element for exercising the rebuild-marking traversal.
    struct Leaf;
    impl VisitorElement for Leaf {}

    impl Element for Leaf {
        fn name(&self) -> &'static str {
            "Leaf"
        }
    }
    impl Drawable for Leaf {
        fn update(&self, _ctx: &BuildContext) {}
    }
    impl LayoutElement for Leaf {}
    impl EventElement for Leaf {}
    impl Rebuildable for Leaf {}

    struct CountingLeaf {
        rebuilds: Rc<Cell<usize>>,
    }

    impl VisitorElement for CountingLeaf {}

    impl Element for CountingLeaf {
        fn name(&self) -> &'static str {
            "CountingLeaf"
        }
    }

    impl Drawable for CountingLeaf {
        fn update(&self, _ctx: &BuildContext) {}
    }

    impl LayoutElement for CountingLeaf {}
    impl EventElement for CountingLeaf {}

    impl Rebuildable for CountingLeaf {
        fn rebuild_if_dirty(&self, _ctx: &BuildContext) {
            self.rebuilds.set(self.rebuilds.get() + 1);
        }
    }

    struct SiblingBranch {
        children: Vec<AnyElement>,
    }

    impl VisitorElement for SiblingBranch {
        fn visit_children<'a>(&'a self, visitor: &mut dyn FnMut(&'a dyn Element)) {
            for child in &self.children {
                visitor(child.as_ref());
            }
        }
    }

    impl Element for SiblingBranch {
        fn name(&self) -> &'static str {
            "SiblingBranch"
        }
    }

    impl Drawable for SiblingBranch {
        fn update(&self, _ctx: &BuildContext) {}
    }

    impl LayoutElement for SiblingBranch {}
    impl EventElement for SiblingBranch {}
    impl Rebuildable for SiblingBranch {}

    /// A child whose flex factor must remain visible through transparent
    /// element wrappers, as it does for an `Expanded` inside a keyed tree.
    struct FlexibleLeaf;
    impl VisitorElement for FlexibleLeaf {}

    impl Element for FlexibleLeaf {
        fn name(&self) -> &'static str {
            "FlexibleLeaf"
        }
    }
    impl Drawable for FlexibleLeaf {
        fn update(&self, _ctx: &BuildContext) {}
    }
    impl LayoutElement for FlexibleLeaf {
        fn flex(&self) -> Option<f32> {
            Some(2.5)
        }
    }
    impl EventElement for FlexibleLeaf {}
    impl Rebuildable for FlexibleLeaf {}

    // The core "ring the bell" wiring for responsive-on-resize:
    // `mark_needs_rebuild` must flip a rebuildable element's dirty flag AND
    // propagate through a non-rebuildable wrapper (e.g. NamedWidget) down to
    // the child that can rebuild.
    #[test]
    fn mark_needs_rebuild_propagates_through_wrapper() {
        let inner = StatelessElement::new(Leaf.boxed(), |_| Leaf.boxed(), None, "Inner");
        // Rebuildable elements start clean and carry a build closure.
        assert!(inner.rebuild_fn.is_some());
        assert!(!inner.dirty.get());
        let inner_dirty = inner.dirty.clone();

        // A wrapper cannot rebuild itself but must still forward the mark.
        let outer = StatelessElement::wrapper(inner.boxed(), None, "Outer");
        assert!(outer.rebuild_fn.is_none());
        assert!(!outer.dirty.get());

        outer.mark_needs_rebuild();

        assert!(outer.dirty.get(), "wrapper itself is marked");
        assert!(
            inner_dirty.get(),
            "mark reached the nested rebuildable child"
        );
    }

    #[test]
    fn clean_wrapper_does_not_rescan_unchanged_subtree() {
        let rebuilds = Rc::new(Cell::new(0));
        let wrapper = StatelessElement::wrapper(
            CountingLeaf {
                rebuilds: rebuilds.clone(),
            }
            .boxed(),
            None,
            "Wrapper",
        );
        let context = dummy_build_context();

        wrapper.rebuild_if_dirty(&context);
        wrapper.rebuild_if_dirty(&context);
        assert_eq!(rebuilds.get(), 1);

        wrapper.mark_needs_rebuild();
        wrapper.rebuild_if_dirty(&context);
        assert_eq!(rebuilds.get(), 2);
    }

    #[test]
    fn dirty_subtree_does_not_rebuild_clean_sibling() {
        let clean_rebuilds = Rc::new(Cell::new(0));
        let dirty_rebuilds = Rc::new(Cell::new(0));
        let root = SiblingBranch {
            children: vec![
                StatelessElement::wrapper(
                    CountingLeaf {
                        rebuilds: clean_rebuilds.clone(),
                    }
                    .boxed(),
                    None,
                    "CleanSibling",
                )
                .boxed(),
                StatelessElement::wrapper(
                    CountingLeaf {
                        rebuilds: dirty_rebuilds.clone(),
                    }
                    .boxed(),
                    None,
                    "DirtySibling",
                )
                .boxed(),
            ],
        }
        .boxed();
        let context = dummy_build_context();

        root.rebuild_if_dirty(&context);
        clean_rebuilds.set(0);
        dirty_rebuilds.set(0);

        let mut marked = false;
        root.visit_children(&mut |child| {
            if child.name() == "DirtySibling" {
                child.mark_needs_rebuild();
                marked = true;
            }
        });
        assert!(marked, "the test did not find the intended dirty sibling");

        root.rebuild_if_dirty(&context);

        assert_eq!(clean_rebuilds.get(), 0);
        assert_eq!(dirty_rebuilds.get(), 1);
    }

    #[test]
    fn dirty_subtree_index_is_used_by_direct_draw() {
        let clean_rebuilds = Rc::new(Cell::new(0));
        let dirty_rebuilds = Rc::new(Cell::new(0));
        let root = SiblingBranch {
            children: vec![
                StatelessElement::wrapper(
                    CountingLeaf {
                        rebuilds: clean_rebuilds.clone(),
                    }
                    .boxed(),
                    None,
                    "CleanSibling",
                )
                .boxed(),
                StatelessElement::wrapper(
                    CountingLeaf {
                        rebuilds: dirty_rebuilds.clone(),
                    }
                    .boxed(),
                    None,
                    "DirtySibling",
                )
                .boxed(),
            ],
        }
        .boxed();
        let context = dummy_build_context();

        root.update(&context);
        clean_rebuilds.set(0);
        dirty_rebuilds.set(0);

        root.visit_children(&mut |child| {
            if child.name() == "DirtySibling" {
                child.mark_needs_rebuild();
            }
        });
        root.update(&context);

        assert_eq!(clean_rebuilds.get(), 0);
        assert_eq!(dirty_rebuilds.get(), 1);
    }

    #[test]
    fn independent_subtree_walk_does_not_hide_a_dirty_sibling_from_the_root() {
        let clean_rebuilds = Rc::new(Cell::new(0));
        let dirty_rebuilds = Rc::new(Cell::new(0));
        let root = SiblingBranch {
            children: vec![
                StatelessElement::wrapper(
                    CountingLeaf {
                        rebuilds: clean_rebuilds.clone(),
                    }
                    .boxed(),
                    None,
                    "CleanSibling",
                )
                .boxed(),
                StatelessElement::wrapper(
                    CountingLeaf {
                        rebuilds: dirty_rebuilds.clone(),
                    }
                    .boxed(),
                    None,
                    "DirtySibling",
                )
                .boxed(),
            ],
        }
        .boxed();
        let context = dummy_build_context();

        root.rebuild_if_dirty(&context);
        clean_rebuilds.set(0);
        dirty_rebuilds.set(0);

        root.visit_children(&mut |child| {
            if child.name() == "DirtySibling" {
                child.rebuild_if_dirty(&context);
            }
        });
        clean_rebuilds.set(0);
        dirty_rebuilds.set(0);

        root.visit_children(&mut |child| {
            if child.name() == "DirtySibling" {
                child.mark_needs_rebuild();
            }
        });
        root.rebuild_if_dirty(&context);

        // The walk that began below the root saw only the tail of the path the
        // root's walk had registered, which says nothing against it. The index
        // still leads to the dirty sibling, so the root's pass finds it without
        // entering the clean one. It used to discard the index and walk
        // everything, which made two walks of one element undo each other on
        // every frame of an animation.
        assert_eq!(dirty_rebuilds.get(), 1, "the dirty sibling must still be rebuilt");
        assert_eq!(clean_rebuilds.get(), 0, "the clean sibling is not entered");
    }

    #[test]
    fn multiple_dirty_subtrees_release_only_their_own_paths() {
        let clean_rebuilds = Rc::new(Cell::new(0));
        let first_rebuilds = Rc::new(Cell::new(0));
        let second_rebuilds = Rc::new(Cell::new(0));
        let root = SiblingBranch {
            children: vec![
                StatelessElement::wrapper(
                    CountingLeaf {
                        rebuilds: clean_rebuilds.clone(),
                    }
                    .boxed(),
                    None,
                    "CleanSibling",
                )
                .boxed(),
                StatelessElement::wrapper(
                    CountingLeaf {
                        rebuilds: first_rebuilds.clone(),
                    }
                    .boxed(),
                    None,
                    "FirstDirtySibling",
                )
                .boxed(),
                StatelessElement::wrapper(
                    CountingLeaf {
                        rebuilds: second_rebuilds.clone(),
                    }
                    .boxed(),
                    None,
                    "SecondDirtySibling",
                )
                .boxed(),
            ],
        }
        .boxed();
        let context = dummy_build_context();

        root.rebuild_if_dirty(&context);
        clean_rebuilds.set(0);
        first_rebuilds.set(0);
        second_rebuilds.set(0);

        root.visit_children(&mut |child| {
            if matches!(child.name(), "FirstDirtySibling" | "SecondDirtySibling") {
                child.mark_needs_rebuild();
            }
        });
        root.rebuild_if_dirty(&context);
        assert_eq!(clean_rebuilds.get(), 0);
        assert_eq!(first_rebuilds.get(), 1);
        assert_eq!(second_rebuilds.get(), 1);

        clean_rebuilds.set(0);
        first_rebuilds.set(0);
        second_rebuilds.set(0);
        root.visit_children(&mut |child| {
            if child.name() == "FirstDirtySibling" {
                child.mark_needs_rebuild();
            }
        });
        root.rebuild_if_dirty(&context);

        assert_eq!(clean_rebuilds.get(), 0);
        assert_eq!(first_rebuilds.get(), 1);
        assert_eq!(second_rebuilds.get(), 0);
    }

    #[test]
    fn custom_dirty_mark_keeps_the_conservative_fallback() {
        let first_rebuilds = Rc::new(Cell::new(0));
        let second_rebuilds = Rc::new(Cell::new(0));
        let root = SiblingBranch {
            children: vec![
                StatelessElement::wrapper(
                    CountingLeaf {
                        rebuilds: first_rebuilds.clone(),
                    }
                    .boxed(),
                    None,
                    "FirstSibling",
                )
                .boxed(),
                StatelessElement::wrapper(
                    CountingLeaf {
                        rebuilds: second_rebuilds.clone(),
                    }
                    .boxed(),
                    None,
                    "SecondSibling",
                )
                .boxed(),
            ],
        }
        .boxed();
        let context = dummy_build_context();

        root.rebuild_if_dirty(&context);
        first_rebuilds.set(0);
        second_rebuilds.set(0);

        root.mark_needs_rebuild();
        root.rebuild_if_dirty(&context);

        assert_eq!(first_rebuilds.get(), 1);
        assert_eq!(second_rebuilds.get(), 1);
    }

    #[test]
    fn transparent_wrapper_preserves_child_flex_factor() {
        let wrapper = StatelessElement::wrapper(FlexibleLeaf.boxed(), None, "Wrapper");

        assert_eq!(wrapper.flex(), Some(2.5));
        assert_eq!(wrapper.event_tree_role(), EventTreeRole::Transparent);
    }

    #[test]
    fn stateless_wrapper_is_a_transparent_local_v2_node() {
        let wrapper = StatelessElement::wrapper(Leaf.boxed(), None, "Wrapper");
        let context = dummy_build_context();

        assert!(wrapper.can_paint(&context));
    }

    #[test]
    fn dirty_stateless_element_runs_its_rebuild_closure() {
        let rebuilds = Rc::new(Cell::new(0));
        let rebuild_observer = rebuilds.clone();
        let element = StatelessElement::new(
            Leaf.boxed(),
            move |_| {
                rebuild_observer.set(rebuild_observer.get() + 1);
                Leaf.boxed()
            },
            None,
            "Rebuildable",
        );
        element.mark_needs_rebuild();

        let context = dummy_build_context();
        element.rebuild_if_dirty(&context);

        assert_eq!(rebuilds.get(), 1);
        assert!(!element.dirty.get());
    }

    #[test]
    fn compatible_generated_child_keeps_identity_across_rebuild() {
        let element = StatelessElement::new(Leaf.boxed(), |_| Leaf.boxed(), None, "Rebuildable");
        let original_id = unsafe { &*element.child.0.get() }.id();
        let generation = crate::element_tree_generation();
        element.mark_needs_rebuild();

        element.rebuild_if_dirty(&dummy_build_context());

        let rebuilt_id = unsafe { &*element.child.0.get() }.id();
        assert_eq!(rebuilt_id, original_id);
        assert!(crate::element_tree_generation() > generation);
    }

    #[test]
    fn initial_builder_panic_installs_error_child() {
        let context = dummy_build_context();
        let element = StatelessElement::from_builder(
            &context,
            |_| panic!("missing provider during initial build"),
            None,
            "InitialPanicWidget",
        );

        let child = unsafe { &*element.child.0.get() };
        assert_eq!(child.name(), "ErrorWidget");
        assert!(!element.dirty.get());
    }

    #[test]
    fn rebuild_panic_installs_stable_error_child_and_clears_dirty() {
        let builds = Rc::new(Cell::new(0));
        let build_observer = builds.clone();
        let context = dummy_build_context();
        let element = StatelessElement::from_builder(
            &context,
            move |_| {
                build_observer.set(build_observer.get() + 1);
                if build_observer.get() == 1 {
                    Leaf.boxed()
                } else {
                    panic!("missing provider during rebuild")
                }
            },
            None,
            "RebuildPanicWidget",
        );

        element.mark_needs_rebuild();
        element.rebuild_if_dirty(&context);

        let child = unsafe { &*element.child.0.get() };
        assert_eq!(child.name(), "ErrorWidget");
        assert!(!element.dirty.get());

        element.rebuild_if_dirty(&context);
        assert_eq!(
            builds.get(),
            2,
            "recovered subtree must not retry while clean"
        );
    }

    #[test]
    fn builder_runs_initial_and_rebuild_passes_with_a_consumer() {
        let builds_with_consumer = Rc::new(Cell::new(0));
        let observer = builds_with_consumer.clone();
        let context = dummy_build_context();
        let element = StatelessElement::from_builder(
            &context,
            move |context| {
                if context.current_build_consumer().is_some() {
                    observer.set(observer.get() + 1);
                }
                Leaf.boxed()
            },
            None,
            "Reactive",
        );
        element.mark_needs_rebuild();
        element.rebuild_if_dirty(&context);

        assert_eq!(builds_with_consumer.get(), 2);
    }

}
