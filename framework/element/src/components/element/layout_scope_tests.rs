//! A subtree replaced during a layout-root pass retires the measurements of its
//! ancestors, up to the nearest relayout boundary, and no others.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::OnceLock;

use aimer_attribute::size::ResolvedSize;

use super::*;
use crate::LayoutCache;
use crate::components::context::WindowHandle;

fn context() -> BuildContext<'static> {
    static RUNTIME: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    let runtime = RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("test runtime builds")
    });
    let _guard = runtime.enter();
    let canvas = {
        let inner = Box::leak(Box::new(aimer_canvas::InnerCanvas::new()));
        aimer_canvas::FrameCanvas::new(inner)
    };
    BuildContext::new(
        canvas,
        ResolvedSize {
            width: 100.0,
            height: 1000.0,
        },
        1.0,
        Default::default(),
        Default::default(),
        WindowHandle::headless(Default::default(), 1.0),
        runtime.handle().clone(),
    )
}

fn height(height: f32) -> ResolvedSize {
    ResolvedSize { width: 100.0, height }
}

/// The smallest element a reconciliation can replace.
struct Marker;

impl VisitorElement for Marker {}
impl Element for Marker {
    fn name(&self) -> &'static str {
        "Marker"
    }
}
impl Drawable for Marker {
    fn update(&self, _ctx: &BuildContext) {}
}
impl EventElement for Marker {}
impl LayoutElement for Marker {}
impl Rebuildable for Marker {}

/// Stands for a stateful element: when told to, its next rebuild replaces its
/// generated subtree, and it measures as tall as it was last told.
#[derive(Clone, Default)]
struct Switch {
    height: Rc<Cell<f32>>,
    pending: Rc<Cell<bool>>,
}

impl Switch {
    fn set_height(&self, height: f32) {
        self.height.set(height);
        self.pending.set(true);
    }
}

struct Replacer(Switch);

impl VisitorElement for Replacer {}
impl Element for Replacer {
    fn name(&self) -> &'static str {
        "Replacer"
    }
}
impl Drawable for Replacer {
    fn update(&self, _ctx: &BuildContext) {}
}
impl EventElement for Replacer {}
impl LayoutElement for Replacer {
    fn computed_size(&self, _ctx: &BuildContext) -> ResolvedSize {
        height(self.0.height.get())
    }
}
impl Rebuildable for Replacer {
    fn rebuild_if_dirty(&self, _ctx: &BuildContext) {
        if self.0.pending.replace(false) {
            reconcile_generated_tree(Marker.boxed().as_ref(), Marker.boxed().as_ref());
        }
    }
}

/// A leaf of a fixed height.
struct Leaf(f32);

impl VisitorElement for Leaf {}
impl Element for Leaf {
    fn name(&self) -> &'static str {
        "Leaf"
    }
}
impl Drawable for Leaf {
    fn update(&self, _ctx: &BuildContext) {}
}
impl EventElement for Leaf {}
impl LayoutElement for Leaf {
    fn computed_size(&self, _ctx: &BuildContext) -> ResolvedSize {
        height(self.0)
    }
}
impl Rebuildable for Leaf {}

/// A parent that memoizes the sum of its children's heights, or a fixed height
/// it never asks them about, and counts how often it really measured.
struct Holder {
    children: Vec<AnyElement>,
    fixed: Option<f32>,
    cache: LayoutCache,
    measured: Rc<Cell<usize>>,
}

impl Holder {
    fn new(children: Vec<AnyElement>) -> (Self, Rc<Cell<usize>>) {
        let measured = Rc::new(Cell::new(0));
        let holder = Self {
            children,
            fixed: None,
            cache: LayoutCache::scoped(),
            measured: measured.clone(),
        };
        (holder, measured)
    }

    fn fixed(mut self, height: f32) -> Self {
        self.fixed = Some(height);
        self
    }
}

impl VisitorElement for Holder {
    fn visit_children<'a>(&'a self, visitor: &mut dyn FnMut(&'a dyn Element)) {
        for child in &self.children {
            visitor(child.as_ref());
        }
    }
}
impl Element for Holder {
    fn name(&self) -> &'static str {
        "Holder"
    }
}
impl Drawable for Holder {
    fn update(&self, _ctx: &BuildContext) {}
}
impl EventElement for Holder {}
impl LayoutElement for Holder {
    fn computed_size(&self, ctx: &BuildContext) -> ResolvedSize {
        let scale_bits = ctx.device_scale.to_bits();
        if let Some(cached) = self.cache.get_computed(ctx.box_constraint, scale_bits) {
            return cached;
        }
        self.measured.set(self.measured.get() + 1);
        let total = match self.fixed {
            Some(fixed) => fixed,
            None => self.children.iter().map(|child| child.computed_size(ctx).height).sum(),
        };
        let size = height(total);
        self.cache.set_computed(ctx.box_constraint, scale_bits, size);
        size
    }

    fn is_relayout_boundary(&self) -> bool {
        self.fixed.is_some()
    }

    fn invalidate_own_layout(&self) {
        self.cache.invalidate();
    }
}
impl Rebuildable for Holder {}

/// `root(changing, steady)`: a holder over a holder of a [`Replacer`] and a
/// holder of a [`Leaf`], each holder counting what it measured.
struct Tree {
    root: AnyElement,
    switch: Switch,
    root_measured: Rc<Cell<usize>>,
    changing_measured: Rc<Cell<usize>>,
    steady_measured: Rc<Cell<usize>>,
}

fn tree(changing_first: bool, changing_fixed: Option<f32>) -> Tree {
    let switch = Switch::default();
    switch.height.set(10.0);
    let (changing, changing_measured) = Holder::new(vec![Replacer(switch.clone()).boxed()]);
    let changing = match changing_fixed {
        Some(fixed) => changing.fixed(fixed),
        None => changing,
    };
    let (steady, steady_measured) = Holder::new(vec![Leaf(20.0).boxed()]);
    let children = if changing_first {
        vec![changing.boxed(), steady.boxed()]
    } else {
        vec![steady.boxed(), changing.boxed()]
    };
    let (root, root_measured) = Holder::new(children);
    Tree {
        root: root.boxed(),
        switch,
        root_measured,
        changing_measured,
        steady_measured,
    }
}

#[test]
fn a_replacement_in_a_layout_root_pass_retires_only_its_ancestors() {
    let ctx = context();
    let tree = tree(false, None);
    assert_eq!(tree.root.computed_size(&ctx).height, 30.0);

    tree.switch.set_height(45.0);
    rebuild_layout_root(tree.root.as_ref(), &ctx);

    assert_eq!(
        tree.root.computed_size(&ctx).height,
        65.0,
        "the root reads the new size"
    );
    assert_eq!(tree.root_measured.get(), 2);
    assert_eq!(tree.changing_measured.get(), 2);
    assert_eq!(
        tree.steady_measured.get(),
        1,
        "the untouched sibling keeps its measurement"
    );
}

#[test]
fn a_replacement_retires_nothing_in_a_sibling_visited_after_it() {
    let ctx = context();
    let tree = tree(true, None);
    assert_eq!(tree.root.computed_size(&ctx).height, 30.0);

    tree.switch.set_height(45.0);
    rebuild_layout_root(tree.root.as_ref(), &ctx);

    assert_eq!(tree.root.computed_size(&ctx).height, 65.0);
    assert_eq!(tree.changing_measured.get(), 2);
    assert_eq!(tree.steady_measured.get(), 1, "the flag leaked into the next sibling");
}

#[test]
fn a_replacement_outside_a_layout_root_pass_retires_every_scoped_measurement() {
    let ctx = context();
    let tree = tree(false, None);
    assert_eq!(tree.root.computed_size(&ctx).height, 30.0);

    tree.switch.set_height(45.0);
    tree.root.rebuild_if_dirty(&ctx);

    assert_eq!(tree.root.computed_size(&ctx).height, 65.0);
    assert_eq!(tree.steady_measured.get(), 2, "no chain is known to cover the change");
}

#[test]
fn a_relayout_boundary_keeps_the_measurements_above_it() {
    let ctx = context();
    let tree = tree(false, Some(50.0));
    assert_eq!(tree.root.computed_size(&ctx).height, 70.0);

    tree.switch.set_height(45.0);
    rebuild_layout_root(tree.root.as_ref(), &ctx);

    assert_eq!(tree.root.computed_size(&ctx).height, 70.0);
    assert_eq!(tree.root_measured.get(), 1, "the root is above a boundary");
    assert_eq!(tree.steady_measured.get(), 1);
}

#[test]
fn a_boundary_still_retires_its_own_measurement() {
    let ctx = context();
    let switch = Switch::default();
    switch.height.set(10.0);
    let (boundary, measured) = Holder::new(vec![Replacer(switch.clone()).boxed()]);
    let boundary = boundary.fixed(50.0).boxed();
    boundary.computed_size(&ctx);

    switch.set_height(45.0);
    rebuild_layout_root(boundary.as_ref(), &ctx);
    boundary.computed_size(&ctx);

    assert_eq!(measured.get(), 2);
}

#[test]
fn a_layout_root_that_is_not_erased_retires_its_own_measurement() {
    let ctx = context();
    let switch = Switch::default();
    switch.height.set(10.0);
    let (root, measured) = Holder::new(vec![Replacer(switch.clone()).boxed()]);
    assert_eq!(root.computed_size(&ctx).height, 10.0);

    switch.set_height(45.0);
    rebuild_layout_root(&root, &ctx);

    assert_eq!(root.computed_size(&ctx).height, 45.0);
    assert_eq!(measured.get(), 2);
}

#[test]
fn an_unscoped_tree_change_retires_a_scoped_measurement() {
    let cache = LayoutCache::scoped();
    let constraint = aimer_attribute::BoxConstraint::new();
    let scale_bits = 1.0_f32.to_bits();
    cache.set_computed(constraint, scale_bits, height(10.0));

    notify_element_tree_changed();

    assert_eq!(cache.get_computed(constraint, scale_bits), None);
}

#[test]
fn a_scoped_cache_stays_scoped_after_it_is_invalidated() {
    let ctx = context();
    let cache = LayoutCache::scoped();
    let constraint = aimer_attribute::BoxConstraint::new();
    let scale_bits = 1.0_f32.to_bits();
    cache.set_computed(constraint, scale_bits, height(10.0));
    cache.invalidate();
    cache.set_computed(constraint, scale_bits, height(10.0));

    // A replacement elsewhere in a layout-root pass leaves the cache alone.
    let tree = tree(false, None);
    tree.root.computed_size(&ctx);
    tree.switch.set_height(45.0);
    rebuild_layout_root(tree.root.as_ref(), &ctx);

    assert_eq!(cache.get_computed(constraint, scale_bits), Some(height(10.0)));
}

/// Stands for a stateful element whose rebuild measures the subtree it builds
/// before committing it, after which the subtree takes over state that changes
/// its size, as a replacement adopting a decoded picture does.
struct MeasuringBuilder {
    child: std::cell::RefCell<AnyElement>,
    carried: Rc<Cell<f32>>,
    pending: Rc<Cell<bool>>,
}

/// A leaf as tall as a shared cell says.
struct Carried(Rc<Cell<f32>>);

impl VisitorElement for Carried {}
impl Element for Carried {
    fn name(&self) -> &'static str {
        "Carried"
    }
}
impl Drawable for Carried {
    fn update(&self, _ctx: &BuildContext) {}
}
impl EventElement for Carried {}
impl LayoutElement for Carried {
    fn computed_size(&self, _ctx: &BuildContext) -> ResolvedSize {
        height(self.0.get())
    }
}
impl Rebuildable for Carried {}

impl VisitorElement for MeasuringBuilder {
    fn visit_children<'a>(&'a self, visitor: &mut dyn FnMut(&'a dyn Element)) {
        // The child is only replaced inside `rebuild_if_dirty`, never while a
        // visitor holds it.
        visitor(unsafe { &*self.child.as_ptr() }.as_ref());
    }
}
impl Element for MeasuringBuilder {
    fn name(&self) -> &'static str {
        "MeasuringBuilder"
    }
}
impl Drawable for MeasuringBuilder {
    fn update(&self, _ctx: &BuildContext) {}
}
impl EventElement for MeasuringBuilder {}
impl LayoutElement for MeasuringBuilder {
    fn computed_size(&self, ctx: &BuildContext) -> ResolvedSize {
        self.child.borrow().computed_size(ctx)
    }
}
impl Rebuildable for MeasuringBuilder {
    fn rebuild_if_dirty(&self, ctx: &BuildContext) {
        if !self.pending.replace(false) {
            return;
        }
        let fresh = Rc::new(Cell::new(10.0));
        let (built, _) = Holder::new(vec![Carried(fresh.clone()).boxed()]);
        let built = built.boxed();
        // Measured before it is committed, as a parent sizing what it built.
        built.computed_size(ctx);
        reconcile_generated_tree(self.child.borrow().as_ref(), built.as_ref());
        // Then the new subtree takes over the state of the old one.
        fresh.set(self.carried.get());
        *self.child.borrow_mut() = built;
    }
}

#[test]
fn a_subtree_measured_before_its_commit_is_measured_again_after_it() {
    let ctx = context();
    let carried = Rc::new(Cell::new(45.0));
    let pending = Rc::new(Cell::new(false));
    let (initial, _) = Holder::new(vec![Leaf(10.0).boxed()]);
    let builder = MeasuringBuilder {
        child: std::cell::RefCell::new(initial.boxed()),
        carried: carried.clone(),
        pending: pending.clone(),
    };
    let (root, _) = Holder::new(vec![builder.boxed()]);
    let root = root.boxed();
    assert_eq!(root.computed_size(&ctx).height, 10.0);

    pending.set(true);
    rebuild_layout_root(root.as_ref(), &ctx);

    assert_eq!(root.computed_size(&ctx).height, 45.0);
}

/// Stands for an element that sizes itself from runtime state, as a dragged
/// panel does, and tells its ancestors through a [`LayoutMark`].
#[derive(Clone)]
struct Sizer {
    height: Rc<Cell<f32>>,
    mark: Rc<LayoutMark>,
}

impl Sizer {
    fn new(height: f32) -> Self {
        Self {
            height: Rc::new(Cell::new(height)),
            mark: Rc::new(LayoutMark::new()),
        }
    }

    fn resize(&self, height: f32) {
        self.height.set(height);
        self.mark.mark();
    }
}

impl VisitorElement for Sizer {}
impl Element for Sizer {
    fn name(&self) -> &'static str {
        "Sizer"
    }
}
impl Drawable for Sizer {
    fn update(&self, _ctx: &BuildContext) {}
}
impl EventElement for Sizer {}
impl LayoutElement for Sizer {
    fn computed_size(&self, _ctx: &BuildContext) -> ResolvedSize {
        height(self.height.get())
    }
}
impl Rebuildable for Sizer {
    fn rebuild_if_dirty(&self, _ctx: &BuildContext) {
        self.mark.visit();
    }
}

/// `root(changing(sizer), steady(leaf))`, each holder counting what it
/// measured, as [`tree`] builds with a replacer.
struct SizerTree {
    root: AnyElement,
    sizer: Sizer,
    root_measured: Rc<Cell<usize>>,
    changing_measured: Rc<Cell<usize>>,
    steady_measured: Rc<Cell<usize>>,
}

fn sizer_tree() -> SizerTree {
    let sizer = Sizer::new(10.0);
    let (changing, changing_measured) = Holder::new(vec![sizer.clone().boxed()]);
    let (steady, steady_measured) = Holder::new(vec![Leaf(20.0).boxed()]);
    let (root, root_measured) = Holder::new(vec![steady.boxed(), changing.boxed()]);
    SizerTree {
        root: root.boxed(),
        sizer,
        root_measured,
        changing_measured,
        steady_measured,
    }
}

#[test]
fn a_layout_mark_retires_only_the_ancestors_of_its_owner() {
    let ctx = context();
    let tree = sizer_tree();
    // A first pass shows the owner where it is, and leaves an index the next
    // pass prunes by.
    rebuild_layout_root(tree.root.as_ref(), &ctx);
    mark_dirty_paths_ready();
    assert_eq!(tree.root.computed_size(&ctx).height, 30.0);

    tree.sizer.resize(45.0);
    rebuild_layout_root(tree.root.as_ref(), &ctx);

    assert_eq!(
        tree.root.computed_size(&ctx).height,
        65.0,
        "the root reads the new size"
    );
    assert_eq!(tree.root_measured.get(), 2);
    assert_eq!(tree.changing_measured.get(), 2);
    assert_eq!(
        tree.steady_measured.get(),
        1,
        "the untouched sibling keeps its measurement"
    );
}

#[test]
fn a_layout_mark_retires_nothing_until_the_pass_reaches_its_owner() {
    let ctx = context();
    let tree = sizer_tree();
    rebuild_layout_root(tree.root.as_ref(), &ctx);
    assert_eq!(tree.root.computed_size(&ctx).height, 30.0);
    let signal = layout_invalidation_generation();
    let reset = layout_reset_generation();

    tree.sizer.resize(45.0);

    assert_ne!(layout_invalidation_generation(), signal, "layout changed");
    assert_eq!(layout_reset_generation(), reset, "but not every measurement");
}

#[test]
fn a_layout_mark_on_an_owner_no_pass_has_seen_still_reaches_its_ancestors() {
    let ctx = context();
    let tree = sizer_tree();
    assert_eq!(tree.root.computed_size(&ctx).height, 30.0);

    tree.sizer.resize(45.0);
    rebuild_layout_root(tree.root.as_ref(), &ctx);

    assert_eq!(tree.root.computed_size(&ctx).height, 65.0);
}

#[test]
fn a_layout_mark_seen_outside_a_layout_root_pass_retires_every_scoped_measurement() {
    let ctx = context();
    let tree = sizer_tree();
    rebuild_layout_root(tree.root.as_ref(), &ctx);
    assert_eq!(tree.root.computed_size(&ctx).height, 30.0);

    tree.sizer.resize(45.0);
    tree.root.rebuild_if_dirty(&ctx);

    assert_eq!(tree.root.computed_size(&ctx).height, 65.0);
    assert_eq!(tree.steady_measured.get(), 2, "no chain is known to cover the change");
}

#[test]
fn a_layout_mark_is_retired_once() {
    let ctx = context();
    let tree = sizer_tree();
    rebuild_layout_root(tree.root.as_ref(), &ctx);
    mark_dirty_paths_ready();
    tree.root.computed_size(&ctx);

    tree.sizer.resize(45.0);
    rebuild_layout_root(tree.root.as_ref(), &ctx);
    tree.root.computed_size(&ctx);
    rebuild_layout_root(tree.root.as_ref(), &ctx);
    tree.root.computed_size(&ctx);

    assert_eq!(tree.changing_measured.get(), 2, "a later pass retired it again");
}
