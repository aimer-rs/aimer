//! Pins down what `StateUpdater::set_state` costs a `StatefulElement`.
//!
//! `set_state` re-runs `State::build` and converts the *entire* returned widget
//! tree into fresh elements; the old child subtree is then dropped and replaced.
//! These tests count that work so the behaviour is measured rather than assumed.

use super::*;
use crate::AnyWidget;

#[derive(Default)]
struct Counts {
    builds: Cell<usize>,
    leaf_to_elements: Cell<usize>,
    leaf_drops: Cell<usize>,
}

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
        dummy_async_handle(),
    )
}

/// A leaf whose conversion into an element and whose destruction are counted.
struct CountedLeaf {
    counts: Rc<Counts>,
}

struct CountedLeafElement {
    counts: Rc<Counts>,
}

impl Widget for CountedLeaf {
    fn to_element(self, _ctx: &BuildContext) -> AnyElement {
        self.counts
            .leaf_to_elements
            .set(self.counts.leaf_to_elements.get() + 1);
        CountedLeafElement { counts: self.counts }.boxed()
    }
}

impl Drop for CountedLeafElement {
    fn drop(&mut self) {
        self.counts.leaf_drops.set(self.counts.leaf_drops.get() + 1);
    }
}

impl VisitorElement for CountedLeafElement {}

impl Element for CountedLeafElement {
    fn name(&self) -> &'static str {
        "CountedLeaf"
    }
}
impl Drawable for CountedLeafElement {
    fn update(&self, _ctx: &BuildContext) {}
}
impl LayoutElement for CountedLeafElement {}
impl EventElement for CountedLeafElement {}
impl Rebuildable for CountedLeafElement {}

/// A container so the built subtree has more than one node.
struct Group {
    children: Vec<AnyWidget>,
}

struct GroupElement {
    children: Vec<AnyElement>,
}

impl Widget for Group {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        GroupElement {
            children: self
                .children
                .into_iter()
                .map(|child| child.to_element(ctx))
                .collect(),
        }
        .boxed()
    }
}

impl VisitorElement for GroupElement {
    fn visit_children<'a>(&'a self, visitor: &mut dyn FnMut(&'a dyn Element)) {
        for child in &self.children {
            visitor(child.as_ref());
        }
    }
}

impl Element for GroupElement {
    fn name(&self) -> &'static str {
        "Group"
    }
}
impl Drawable for GroupElement {
    fn update(&self, _ctx: &BuildContext) {}
}
impl LayoutElement for GroupElement {}
impl EventElement for GroupElement {}
impl Rebuildable for GroupElement {
    fn rebuild_if_dirty(&self, ctx: &BuildContext) {
        for child in &self.children {
            child.rebuild_if_dirty(ctx);
        }
    }
}

const LEAVES: usize = 5;

struct Counter {
    counts: Rc<Counts>,
    leaves: usize,
}

struct CounterState {
    counts: Rc<Counts>,
    leaves: usize,
    taps: usize,
}

impl Widget for Counter {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        StatefulElement::from_widget::<Self, CounterState>(self, ctx, "Counter", None)
    }
}

impl State<Counter> for CounterState {
    fn create(widget: Counter) -> Self {
        CounterState {
            counts: widget.counts,
            leaves: widget.leaves,
            taps: 0,
        }
    }

    /// Deliberately ignores `taps`: none of the leaves depend on the state that
    /// `set_state` mutates below.
    fn build(this: StateView<Self>, _ctx: &BuildContext) -> impl Widget {
        this.counts.builds.set(this.counts.builds.get() + 1);
        Group {
            children: (0..this.leaves)
                .map(|_| {
                    CountedLeaf {
                        counts: this.counts.clone(),
                    }
                    .boxed()
                })
                .collect(),
        }
    }
}

#[test]
fn set_state_rebuilds_and_replaces_the_whole_child_subtree() {
    let context = dummy_build_context();
    let counts = Rc::new(Counts::default());
    let (element, updater) = StatefulElement::new_with_name::<Counter, CounterState>(
        Counter {
            counts: counts.clone(),
            leaves: LEAVES,
        },
        &context,
        "Counter",
        None,
    );

    // Initial build: `build` ran once and produced every leaf.
    assert_eq!(counts.builds.get(), 1);
    assert_eq!(counts.leaf_to_elements.get(), LEAVES);
    assert_eq!(counts.leaf_drops.get(), 0);

    // Nothing is dirty yet, so a rebuild pass is a no-op.
    element.rebuild_if_dirty(&context);
    assert_eq!(counts.builds.get(), 1);

    // `set_state` itself only queues the mutation; it does not build anything.
    updater.set_state(|state| state.taps += 1);
    assert_eq!(counts.builds.get(), 1, "set_state must not build inline");
    assert!(element.is_dirty());

    element.rebuild_if_dirty(&context);

    // One more `build`, and every leaf was converted to an element again even
    // though none of them depends on `taps`.
    assert_eq!(counts.builds.get(), 2);
    assert_eq!(counts.leaf_to_elements.get(), 2 * LEAVES);
    // The previous subtree was dropped and a new one installed, not patched.
    // (Comparing addresses would prove nothing: `AnyElement` stores small
    // elements inline, so the replacement lands in the same slot.)
    assert_eq!(counts.leaf_drops.get(), LEAVES);
    assert!(!element.is_dirty());
    // The mutation itself was applied exactly once.
    assert_eq!(updater.read(|state| state.taps), 1);
}

#[test]
fn set_state_calls_between_frames_coalesce_into_one_rebuild() {
    let context = dummy_build_context();
    let counts = Rc::new(Counts::default());
    let (element, updater) = StatefulElement::new_with_name::<Counter, CounterState>(
        Counter {
            counts: counts.clone(),
            leaves: LEAVES,
        },
        &context,
        "Counter",
        None,
    );

    for _ in 0..10 {
        updater.set_state(|state| state.taps += 1);
    }
    element.rebuild_if_dirty(&context);

    assert_eq!(counts.builds.get(), 2, "ten set_state calls, one build");
    assert_eq!(counts.leaf_to_elements.get(), 2 * LEAVES);
    assert_eq!(updater.read(|state| state.taps), 10);
}

#[derive(Default)]
struct NestedCounts {
    create_states: Cell<usize>,
    init_states: Cell<usize>,
    builds: Cell<usize>,
    /// The `value` the most recent `build` saw.
    last_built_value: Cell<usize>,
}

type NestedUpdater = Rc<RefCell<Option<StateUpdater<NestedState>>>>;

/// A stateful widget living inside another stateful widget's build output.
struct Nested {
    counts: Rc<NestedCounts>,
    updater: NestedUpdater,
}

struct NestedState {
    counts: Rc<NestedCounts>,
    updater: NestedUpdater,
    value: usize,
}

impl State<Nested> for NestedState {
    fn create(widget: Nested) -> Self {
        widget.counts
            .create_states
            .set(widget.counts.create_states.get() + 1);
        NestedState {
            counts: widget.counts,
            updater: widget.updater,
            value: 0,
        }
    }

    fn init_state(&mut self) {
            self.counts.init_states.set(self.counts.init_states.get() + 1);
        }

    fn build(this: StateView<Self>, _ctx: &BuildContext) -> impl Widget {
        *this.updater.borrow_mut() = Some(this.updater());
        this.counts.builds.set(this.counts.builds.get() + 1);
        this.counts.last_built_value.set(this.value);
        CountedLeaf {
            counts: Rc::new(Counts::default()),
        }
    }
}

impl Widget for Nested {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        StatefulElement::from_widget::<Self, NestedState>(self, ctx, "Nested", None)
    }
}

struct NestingParent {
    nested: Rc<NestedCounts>,
    updater: NestedUpdater,
}

struct NestingParentState {
    nested: Rc<NestedCounts>,
    updater: NestedUpdater,
    taps: usize,
}

impl Widget for NestingParent {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        StatefulElement::from_widget::<Self, NestingParentState>(self, ctx, "NestingParent", None)
    }
}

impl State<NestingParent> for NestingParentState {
    fn create(widget: NestingParent) -> Self {
        NestingParentState {
            nested: widget.nested,
            updater: widget.updater,
            taps: 0,
        }
    }

    /// The nested child does not depend on `taps`.
    fn build(this: StateView<Self>, _ctx: &BuildContext) -> impl Widget {
        Group {
            children: vec![
                Nested {
                    counts: this.nested.clone(),
                    updater: this.updater.clone(),
                }
                .boxed(),
            ],
        }
    }
}

/// Pins today's behaviour for a stateful widget inside another stateful
/// widget's build output: the user-visible state is kept. The widget still has
/// to become an element to be matched with the old one, so a throwaway state is
/// created and initialised for it, but that state never builds: the element's
/// first build waits for the carry, which replaces the state, and only the
/// carried state builds.
#[test]
fn a_nested_stateful_child_keeps_its_state_and_builds_once_when_the_parent_updates() {
    let context = dummy_build_context();
    let nested = Rc::new(NestedCounts::default());
    let updater: NestedUpdater = Rc::default();
    let (element, parent) = StatefulElement::new_with_name::<NestingParent, NestingParentState>(
        NestingParent {
            nested: nested.clone(),
            updater: updater.clone(),
        },
        &context,
        "NestingParent",
        None,
    );
    assert_eq!(nested.create_states.get(), 1);
    assert_eq!(nested.init_states.get(), 1);
    assert_eq!(nested.builds.get(), 1);

    // Give the nested state something a rebuild must not lose, and let its own
    // update settle so only the parent's update is measured below.
    let inner = updater.borrow().expect("nested state initialised");
    inner.set_state(|state| state.value = 7);
    element.rebuild_if_dirty(&context);
    assert_eq!(nested.builds.get(), 2);
    assert_eq!(nested.last_built_value.get(), 7);

    parent.set_state(|state| state.taps += 1);
    element.rebuild_if_dirty(&context);

    // The state the user can see survives the parent's update...
    assert_eq!(nested.last_built_value.get(), 7, "state must be carried over");
    // ...a throwaway state was created and initialised for the new element, but
    // the nested `build` ran once, on the carried state; it used to run a second
    // time, on the throwaway one, in the new element's constructor.
    assert_eq!(nested.create_states.get(), 2);
    assert_eq!(nested.init_states.get(), 2);
    assert_eq!(nested.builds.get(), 3);
}

fn tap(updater: &NestedUpdater) {
    updater
        .borrow()
        .expect("the nested state was built")
        .set_state(|state| state.value += 1);
}

/// An update of one element must not make the pass walk the ones beside it.
///
/// A rebuild replaces the subtree below the element that updated, and a
/// replacement normally discards the index of dirty paths, since it cannot say
/// which paths it left stale. The next pass then walks the whole tree to find the
/// one element that is dirty, so what a hover costs grows with the size of the
/// window and not with what changed. The replacement keeps the index when the
/// subtree it replaced is the only thing it touched and the paths in the new
/// subtree are registered again, which is what a rebuild of one element is.
#[test]
fn a_set_state_pass_descends_only_the_path_to_the_element_that_changed() {
    const SIBLINGS: usize = 48;
    const ROUNDS: usize = 8;
    let context = dummy_build_context();
    let counts = Rc::new(NestedCounts::default());
    let updaters: Vec<NestedUpdater> = (0..SIBLINGS).map(|_| Rc::default()).collect();
    let root = Group {
        children: updaters
            .iter()
            .map(|updater| {
                Nested {
                    counts: counts.clone(),
                    updater: updater.clone(),
                }
                .boxed()
            })
            .collect(),
    }
    .to_element(&context);

    // The first passes walk everything, to learn where the dirty elements live.
    root.rebuild_if_dirty(&context);
    for round in 0..3 {
        tap(&updaters[round]);
        root.rebuild_if_dirty(&context);
    }

    let mut descents = Vec::new();
    for round in 0..ROUNDS {
        let changed = (round * 5 + 3) % SIBLINGS;
        tap(&updaters[changed]);
        let before = crate::components::element::rebuild_descent_count();
        root.rebuild_if_dirty(&context);
        descents.push(crate::components::element::rebuild_descent_count() - before);
        assert_eq!(
            counts.last_built_value.get(),
            updaters[changed]
                .borrow()
                .expect("the nested state was built")
                .read(|state| state.value),
            "the element that changed was rebuilt from its own state"
        );
    }

    let worst = descents.iter().copied().max().unwrap_or(0);
    assert!(
        worst <= 8,
        "a pass after one update descended {worst} boundaries, per pass: {descents:?}; \
         the {SIBLINGS} siblings alone hold more than that"
    );
}

type OuterUpdater = Rc<RefCell<Option<StateUpdater<OuterState>>>>;

/// A stateful widget whose build output holds a stateful widget, both of which
/// hand out their updater.
struct Outer {
    nested: Rc<NestedCounts>,
    nested_updater: NestedUpdater,
    updater: OuterUpdater,
}

struct OuterState {
    nested: Rc<NestedCounts>,
    nested_updater: NestedUpdater,
    updater: OuterUpdater,
    taps: usize,
}

impl Widget for Outer {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        StatefulElement::from_widget::<Self, OuterState>(self, ctx, "Outer", None)
    }
}

impl State<Outer> for OuterState {
    fn create(widget: Outer) -> Self {
        OuterState {
            nested: widget.nested,
            nested_updater: widget.nested_updater,
            updater: widget.updater,
            taps: 0,
        }
    }

    fn build(this: StateView<Self>, _ctx: &BuildContext) -> impl Widget {
        *this.updater.borrow_mut() = Some(this.updater());
        Group {
            children: vec![
                Nested {
                    counts: this.nested.clone(),
                    updater: this.nested_updater.clone(),
                }
                .boxed(),
            ],
        }
    }
}

/// Keeping the index across a rebuild is only sound if the subtree that was
/// replaced is registered again: the element below a parent that just rebuilt
/// must still be found by the next pass, which prunes everything off the path.
#[test]
fn an_element_below_a_rebuilt_parent_is_still_reached_by_a_pruned_pass() {
    const SIBLINGS: usize = 24;
    const ROUNDS: usize = 12;
    let context = dummy_build_context();
    let counts: Vec<Rc<NestedCounts>> = (0..SIBLINGS).map(|_| Rc::default()).collect();
    let nested: Vec<NestedUpdater> = (0..SIBLINGS).map(|_| Rc::default()).collect();
    let outer: Vec<OuterUpdater> = (0..SIBLINGS).map(|_| Rc::default()).collect();
    let root = Group {
        children: (0..SIBLINGS)
            .map(|index| {
                Outer {
                    nested: counts[index].clone(),
                    nested_updater: nested[index].clone(),
                    updater: outer[index].clone(),
                }
                .boxed()
            })
            .collect(),
    }
    .to_element(&context);
    root.rebuild_if_dirty(&context);

    let tap_outer = |index: usize| {
        outer[index]
            .borrow()
            .expect("the outer state was built")
            .set_state(|state| state.taps += 1);
    };
    let pass = || {
        let before = crate::components::element::rebuild_descent_count();
        root.rebuild_if_dirty(&context);
        crate::components::element::rebuild_descent_count() - before
    };
    // Settle the index, as the first updates of a running tree do.
    for index in 0..3 {
        tap_outer(index);
        pass();
        tap(&nested[index]);
        pass();
    }

    let mut worst = 0;
    for round in 0..ROUNDS {
        let index = (round * 7 + 2) % SIBLINGS;
        // The parent rebuilds and replaces the subtree the nested one lives in...
        tap_outer(index);
        worst = worst.max(pass());
        // ...and the nested one, which now has another element, still updates.
        let builds = counts[index].builds.get();
        tap(&nested[index]);
        worst = worst.max(pass());
        assert_eq!(
            counts[index].builds.get() - builds,
            1,
            "round {round}: the update of the nested element was not reached"
        );
        assert_eq!(
            counts[index].last_built_value.get(),
            nested[index]
                .borrow()
                .expect("the nested state was built")
                .read(|state| state.value),
            "round {round}: the nested element rebuilt from stale state"
        );
    }
    assert!(
        worst <= 12,
        "a pass after one update descended {worst} boundaries; the {SIBLINGS} siblings \
         alone hold more than that"
    );
}

/// A whole-tree rebuild builds every element once.
///
/// Marking the root marks everything under it. The root rebuilds, and each
/// stateful element it creates takes the state of the one it stands for. Building
/// each of them first from fresh state, and the dirty old ones in place before
/// they were discarded, built every element several times: the cost of a window
/// resize grew with the depth of the tree as well as with its size.
#[test]
fn a_whole_tree_rebuild_builds_every_stateful_element_once() {
    const SIBLINGS: usize = 6;
    let context = dummy_build_context();
    let counts: Vec<Rc<NestedCounts>> = (0..SIBLINGS).map(|_| Rc::default()).collect();
    let nested: Vec<NestedUpdater> = (0..SIBLINGS).map(|_| Rc::default()).collect();
    let outer: Vec<OuterUpdater> = (0..SIBLINGS).map(|_| Rc::default()).collect();
    let (shared_counts, shared_nested, shared_outer) =
        (counts.clone(), nested.clone(), outer.clone());
    let root = crate::widget::stateless::StatelessElement::from_builder(
        &context,
        move |ctx| {
            Group {
                children: (0..SIBLINGS)
                    .map(|index| {
                        Outer {
                            nested: shared_counts[index].clone(),
                            nested_updater: shared_nested[index].clone(),
                            updater: shared_outer[index].clone(),
                        }
                        .boxed()
                    })
                    .collect(),
            }
            .to_element(ctx)
        },
        None,
        "Root",
    )
    .boxed();
    root.rebuild_if_dirty(&context);
    // Give each nested element something a rebuild must not lose.
    for (index, updater) in nested.iter().enumerate() {
        updater
            .borrow()
            .expect("the nested state was built")
            .set_state(move |state| state.value = index + 1);
    }
    root.rebuild_if_dirty(&context);
    let before: Vec<usize> = counts.iter().map(|counts| counts.builds.get()).collect();

    root.mark_needs_rebuild();
    root.rebuild_if_dirty(&context);

    for index in 0..SIBLINGS {
        assert_eq!(
            counts[index].builds.get() - before[index],
            1,
            "nested element {index} was built more than once by one whole-tree rebuild"
        );
        assert_eq!(
            counts[index].last_built_value.get(),
            index + 1,
            "nested element {index} lost its state"
        );
    }
}

/// What was queued for an element that is dirty when its parent rebuilds is
/// applied once, and the element is built from it.
#[test]
fn a_queued_update_of_a_dirty_child_is_applied_when_its_parent_rebuilds() {
    let context = dummy_build_context();
    let counts = Rc::new(NestedCounts::default());
    let (nested, outer): (NestedUpdater, OuterUpdater) = (Rc::default(), Rc::default());
    let element = Outer {
        nested: counts.clone(),
        nested_updater: nested.clone(),
        updater: outer.clone(),
    }
    .to_element(&context);
    element.rebuild_if_dirty(&context);
    let builds = counts.builds.get();

    tap(&nested);
    tap(&nested);
    outer
        .borrow()
        .expect("the outer state was built")
        .set_state(|state| state.taps += 1);
    element.rebuild_if_dirty(&context);

    assert_eq!(counts.builds.get() - builds, 1, "built once, from the updated state");
    assert_eq!(
        counts.last_built_value.get(),
        2,
        "both queued updates were applied before the nested element built"
    );
}

/// An element in a part its owner retains is not replaced when the owner
/// rebuilds, so the rebuild of the owner must still reach it.
#[test]
fn a_dirty_element_in_a_retained_part_is_rebuilt_with_its_owner() {
    use crate::widget::retain::BuildContextRetain;

    struct Retaining {
        counts: Rc<NestedCounts>,
        nested: NestedUpdater,
    }
    struct RetainingState {
        counts: Rc<NestedCounts>,
        nested: NestedUpdater,
        taps: usize,
    }
    impl Widget for Retaining {
        fn to_element(self, ctx: &BuildContext) -> AnyElement {
            StatefulElement::from_widget::<Self, RetainingState>(self, ctx, "Retaining", None)
        }
    }
    impl State<Retaining> for RetainingState {
        fn create(widget: Retaining) -> Self {
            RetainingState {
                counts: widget.counts,
                nested: widget.nested,
                taps: 0,
            }
        }

        fn build(this: StateView<Self>, ctx: &BuildContext) -> impl Widget {
            let (counts, nested) = (this.counts.clone(), this.nested.clone());
            ctx.retain("part", move || Nested { counts, updater: nested })
        }
    }

    let context = dummy_build_context();
    let counts = Rc::new(NestedCounts::default());
    let nested: NestedUpdater = Rc::default();
    let (element, owner_updater) = StatefulElement::new_with_name::<Retaining, RetainingState>(
        Retaining {
            counts: counts.clone(),
            nested: nested.clone(),
        },
        &context,
        "Retaining",
        None,
    );
    element.rebuild_if_dirty(&context);
    let builds = counts.builds.get();

    tap(&nested);
    owner_updater.set_state(|state| state.taps += 1);
    element.rebuild_if_dirty(&context);

    assert_eq!(
        counts.builds.get() - builds,
        1,
        "the retained element, dirty when its owner rebuilt, was rebuilt once"
    );
    assert_eq!(counts.last_built_value.get(), 1);
}

/// A mark that reaches more sources than registering their paths is worth leaves the
/// index to the pass, and the pass must leave it complete: nothing that was dirty is
/// missed, and the update after it prunes again.
#[test]
fn a_whole_tree_mark_leaves_an_index_that_still_finds_the_next_update() {
    // Two sources for each, well past what one mark registers paths for.
    const SIBLINGS: usize = 64;
    let context = dummy_build_context();
    let counts: Vec<Rc<NestedCounts>> = (0..SIBLINGS).map(|_| Rc::default()).collect();
    let nested: Vec<NestedUpdater> = (0..SIBLINGS).map(|_| Rc::default()).collect();
    let outer: Vec<OuterUpdater> = (0..SIBLINGS).map(|_| Rc::default()).collect();
    let root = Group {
        children: (0..SIBLINGS)
            .map(|index| {
                Outer {
                    nested: counts[index].clone(),
                    nested_updater: nested[index].clone(),
                    updater: outer[index].clone(),
                }
                .boxed()
            })
            .collect(),
    }
    .to_element(&context);
    root.rebuild_if_dirty(&context);
    for round in 0..3 {
        root.mark_needs_rebuild();
        root.rebuild_if_dirty(&context);
        let rebuilt = counts.iter().filter(|counts| counts.builds.get() > round + 1).count();
        assert_eq!(rebuilt, SIBLINGS, "round {round}: every nested element rebuilt");
    }

    // The elements that were dirty are clean now, and one that is marked next is found
    // by walking its path alone.
    let mut worst = 0;
    for round in 0..6 {
        let index = (round * 11 + 5) % SIBLINGS;
        let builds = counts[index].builds.get();
        let others: usize = counts.iter().map(|counts| counts.builds.get()).sum();
        tap(&nested[index]);
        let before = crate::components::element::rebuild_descent_count();
        root.rebuild_if_dirty(&context);
        worst = worst.max(crate::components::element::rebuild_descent_count() - before);
        assert_eq!(
            counts[index].builds.get() - builds,
            1,
            "round {round}: the update after a whole-tree mark was not reached"
        );
        assert_eq!(
            counts.iter().map(|counts| counts.builds.get()).sum::<usize>() - others,
            1,
            "round {round}: only the element that updated rebuilt"
        );
    }
    assert!(
        worst <= 12,
        "an update after a whole-tree mark descended {worst} boundaries; the {SIBLINGS} \
         siblings alone hold more than that"
    );
}

/// A leaf that counts how often the walks over the tree ask it for its children.
struct WalkProbe {
    walks: Rc<Cell<usize>>,
}

struct WalkProbeElement {
    walks: Rc<Cell<usize>>,
}

impl Widget for WalkProbe {
    fn to_element(self, _ctx: &BuildContext) -> AnyElement {
        WalkProbeElement { walks: self.walks }.boxed()
    }
}

impl VisitorElement for WalkProbeElement {
    fn structural_children<'a>(&'a self, _visitor: &mut dyn FnMut(&'a dyn Element)) {
        self.walks.set(self.walks.get() + 1);
    }
}
impl Element for WalkProbeElement {
    fn name(&self) -> &'static str {
        "WalkProbe"
    }
}
impl Drawable for WalkProbeElement {
    fn update(&self, _ctx: &BuildContext) {}
}
impl LayoutElement for WalkProbeElement {}
impl EventElement for WalkProbeElement {}
impl Rebuildable for WalkProbeElement {}

/// One level of a chain of keyed stateful widgets, each holding the next.
struct KeyedLevel {
    depth: usize,
    keyed: bool,
    walks: Rc<Cell<usize>>,
    builds: Rc<Cell<usize>>,
}

struct KeyedLevelState {
    depth: usize,
    keyed: bool,
    walks: Rc<Cell<usize>>,
    builds: Rc<Cell<usize>>,
}

impl Widget for KeyedLevel {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        let key = self
            .keyed
            .then(|| crate::key::Key::from(format!("level-{}", self.depth)));
        StatefulElement::from_widget::<Self, KeyedLevelState>(self, ctx, "KeyedLevel", key)
    }
}

impl State<KeyedLevel> for KeyedLevelState {
    fn create(widget: KeyedLevel) -> Self {
        KeyedLevelState {
            depth: widget.depth,
            keyed: widget.keyed,
            walks: widget.walks,
            builds: widget.builds,
        }
    }

    fn build(this: StateView<Self>, _ctx: &BuildContext) -> impl Widget {
        this.builds.set(this.builds.get() + 1);
        let next: AnyWidget = if this.depth == 0 {
            WalkProbe {
                walks: this.walks.clone(),
            }
            .boxed()
        } else {
            KeyedLevel {
                depth: this.depth - 1,
                keyed: this.keyed,
                walks: this.walks.clone(),
                builds: this.builds.clone(),
            }
            .boxed()
        };
        Group { children: vec![next] }
    }
}

/// How many times the walks of one whole-tree rebuild asked the probe at the bottom of a
/// chain of `levels` keyed stateful widgets for its children.
fn probe_walks_for_chain(levels: usize, keyed: bool) -> usize {
    let context = dummy_build_context();
    let walks = Rc::new(Cell::new(0));
    let shared = walks.clone();
    let root = crate::widget::stateless::StatelessElement::from_builder(
        &context,
        move |ctx| {
            KeyedLevel {
                depth: levels,
                keyed,
                walks: shared.clone(),
                builds: Rc::default(),
            }
            .to_element(ctx)
        },
        None,
        "Root",
    )
    .boxed();
    root.rebuild_if_dirty(&context);
    // Settle, so the measured rebuild is an ordinary one.
    root.mark_needs_rebuild();
    root.rebuild_if_dirty(&context);
    let before = walks.get();
    root.mark_needs_rebuild();
    root.rebuild_if_dirty(&context);
    walks.get() - before
}

/// Handing a stateful element's state to its replacement carries the elements below it once.
///
/// Each stateful element carries the subtree it rebuilt from the state it took, and the
/// stateful elements inside that subtree carry theirs in turn. When the walk that comes
/// after an adoption went through the same elements again, every level did the work of
/// the levels below it more than once, and the walks of a deep tree grew with the square
/// of its depth.
fn assert_walks_do_not_grow_with_depth(keyed: bool) {
    let shallow = probe_walks_for_chain(2, keyed);
    let deep = probe_walks_for_chain(8, keyed);
    println!("keyed: {keyed}, probe walks: depth 2 = {shallow}, depth 8 = {deep}");

    // The probe is one element at the bottom, so how often the walks reach it cannot depend
    // on how many levels are above it: six more levels may add a few visits, not a few for
    // each of them.
    assert!(
        deep <= shallow + 6,
        "the bottom of a chain of 8 levels (keyed: {keyed}) was walked {deep} times and a \
         chain of 2 walked it {shallow} times: each level above adds {} more",
        deep.saturating_sub(shallow) as f64 / 6.0
    );
}

#[test]
fn a_chain_of_keyed_elements_is_walked_a_fixed_number_of_times_per_level() {
    assert_walks_do_not_grow_with_depth(true);
}

#[test]
fn a_chain_of_unkeyed_elements_is_walked_a_fixed_number_of_times_per_level() {
    assert_walks_do_not_grow_with_depth(false);
}

type TaggedUpdaters = Rc<RefCell<std::collections::HashMap<String, StateUpdater<TaggedState>>>>;

/// A keyed stateful widget of a chain, named by its branch and its depth, that hands out its
/// updater when it builds.
struct Tagged {
    branch: &'static str,
    depth: usize,
    updaters: TaggedUpdaters,
}

struct TaggedState {
    branch: &'static str,
    depth: usize,
    value: usize,
    updaters: TaggedUpdaters,
}

impl Widget for Tagged {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        let key = crate::key::Key::from(format!("{}-{}", self.branch, self.depth));
        StatefulElement::from_widget::<Self, TaggedState>(self, ctx, "Tagged", Some(key))
    }
}

impl State<Tagged> for TaggedState {
    fn create(widget: Tagged) -> Self {
        TaggedState {
            branch: widget.branch,
            depth: widget.depth,
            value: 0,
            updaters: widget.updaters,
        }
    }

    fn build(this: StateView<Self>, _ctx: &BuildContext) -> impl Widget {
        this.updaters
            .borrow_mut()
            .insert(format!("{}-{}", this.branch, this.depth), this.updater());
        let below: Vec<AnyWidget> = if this.depth == 0 {
            Vec::new()
        } else {
            vec![
                Tagged {
                    branch: this.branch,
                    depth: this.depth - 1,
                    updaters: this.updaters.clone(),
                }
                .boxed(),
            ]
        };
        Group { children: below }
    }
}

/// Two chains of keyed elements swap places. Each element is found by its key wherever it is, and
/// so is every keyed element below it, so no level of either chain loses the state it held.
#[test]
fn moved_chains_of_keyed_elements_keep_the_state_of_every_level() {
    const DEPTH: usize = 4;
    let context = dummy_build_context();
    let updaters: TaggedUpdaters = Rc::default();
    let swapped = Rc::new(Cell::new(false));
    let (shared_updaters, shared_swapped) = (updaters.clone(), swapped.clone());
    let root = crate::widget::stateless::StatelessElement::from_builder(
        &context,
        move |ctx| {
            let chain = |branch| {
                Tagged {
                    branch,
                    depth: DEPTH,
                    updaters: shared_updaters.clone(),
                }
                .boxed()
            };
            let children = if shared_swapped.get() {
                vec![chain("b"), chain("a")]
            } else {
                vec![chain("a"), chain("b")]
            };
            Group { children }.to_element(ctx)
        },
        None,
        "Root",
    )
    .boxed();
    root.rebuild_if_dirty(&context);

    // Every level of both chains holds a value of its own.
    let keys: Vec<String> = ["a", "b"]
        .iter()
        .flat_map(|branch| (0..=DEPTH).map(move |depth| format!("{branch}-{depth}")))
        .collect();
    for (number, key) in keys.iter().enumerate() {
        let updater = *updaters.borrow().get(key).expect("every level built");
        updater.set_state(move |state| state.value = 100 + number);
    }
    root.rebuild_if_dirty(&context);

    swapped.set(true);
    root.mark_needs_rebuild();
    root.rebuild_if_dirty(&context);

    for (number, key) in keys.iter().enumerate() {
        let updater = *updaters.borrow().get(key).expect("every level built");
        assert_eq!(
            updater.read(|state| state.value),
            100 + number,
            "{key} lost its state when its chain moved"
        );
    }
}

/// A stateful root that builds a chain of keyed levels, so a rebuild of it runs inside the
/// keyed-state scope of a stateful rebuild.
struct ChainRoot {
    levels: usize,
    keyed: bool,
    builds: Rc<Cell<usize>>,
}

struct ChainRootState {
    levels: usize,
    keyed: bool,
    builds: Rc<Cell<usize>>,
}

impl Widget for ChainRoot {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        StatefulElement::from_widget::<Self, ChainRootState>(self, ctx, "ChainRoot", None)
    }
}

impl State<ChainRoot> for ChainRootState {
    fn create(widget: ChainRoot) -> Self {
        ChainRootState {
            levels: widget.levels,
            keyed: widget.keyed,
            builds: widget.builds,
        }
    }

    fn build(this: StateView<Self>, _ctx: &BuildContext) -> impl Widget {
        KeyedLevel {
            depth: this.levels,
            keyed: this.keyed,
            walks: Rc::default(),
            builds: this.builds.clone(),
        }
    }
}

/// Keyed elements a stateful rebuild creates share the live state of the ones they stand for,
/// dirty flag included. They are built from it as they are created, so they are clean, and
/// the pass over the new subtree has nothing left to build again.
#[test]
fn a_whole_tree_rebuild_under_a_stateful_root_builds_each_keyed_level_once() {
    const LEVELS: usize = 4;
    let context = dummy_build_context();
    let builds = Rc::new(Cell::new(0));
    let root = ChainRoot {
        levels: LEVELS,
        keyed: true,
        builds: builds.clone(),
    }
    .to_element(&context);
    root.rebuild_if_dirty(&context);
    root.mark_needs_rebuild();
    root.rebuild_if_dirty(&context);

    let before = builds.get();
    root.mark_needs_rebuild();
    root.rebuild_if_dirty(&context);

    assert_eq!(
        builds.get() - before,
        LEVELS + 1,
        "one whole-tree rebuild must build each of the {} keyed levels once",
        LEVELS + 1
    );
}

/// A stateless widget whose build output is one counted leaf.
struct StatelessRow {
    counts: Rc<Counts>,
}

impl Widget for StatelessRow {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        let counts = self.counts;
        crate::widget::stateless::StatelessElement::from_builder(
            ctx,
            move |ctx| {
                CountedLeaf {
                    counts: counts.clone(),
                }
                .to_element(ctx)
            },
            None,
            "StatelessRow",
        )
        .boxed()
    }
}

/// The stateless half of
/// `a_set_state_pass_descends_only_the_path_to_the_element_that_changed`: a
/// stateless element that rebuilds replaces its subtree the same way, and a
/// screen is mostly stateless widgets that rebuild when something they read
/// changes.
#[test]
fn a_stateless_pass_descends_only_the_path_to_the_element_that_changed() {
    const SIBLINGS: usize = 48;
    const ROUNDS: usize = 8;
    let context = dummy_build_context();
    let counts = Rc::new(Counts::default());
    let root = Group {
        children: (0..SIBLINGS)
            .map(|_| {
                StatelessRow {
                    counts: counts.clone(),
                }
                .boxed()
            })
            .collect(),
    }
    .to_element(&context);
    let mut rows = Vec::new();
    root.visit_children(&mut |row| rows.push(row));
    assert_eq!(rows.len(), SIBLINGS);

    // The first passes walk everything, to learn where the dirty elements live.
    root.rebuild_if_dirty(&context);
    for row in rows.iter().take(3) {
        row.mark_needs_rebuild();
        root.rebuild_if_dirty(&context);
    }

    let mut descents = Vec::new();
    for round in 0..ROUNDS {
        rows[(round * 5 + 3) % SIBLINGS].mark_needs_rebuild();
        let (builds, before) = (
            counts.leaf_to_elements.get(),
            crate::components::element::rebuild_descent_count(),
        );
        root.rebuild_if_dirty(&context);
        descents.push(crate::components::element::rebuild_descent_count() - before);
        assert_eq!(
            counts.leaf_to_elements.get() - builds,
            1,
            "only the element that was marked rebuilt"
        );
    }

    let worst = descents.iter().copied().max().unwrap_or(0);
    assert!(
        worst <= 8,
        "a pass after one mark descended {worst} boundaries, per pass: {descents:?}; \
         the {SIBLINGS} siblings alone hold more than that"
    );
}

/// Cost of `set_state` as a function of subtree size. Debug-mode numbers are the
/// ones that matter for this repository, so run it unoptimised:
///
/// ```text
/// cargo nextest run -p aimer_widget rebuild_scope_profile --run-ignored only --no-capture
/// ```
mod rebuild_scope_profile {
    use aimer_time::{Duration, Instant};

    use super::*;

    const SIZES: [usize; 5] = [1, 10, 100, 1_000, 5_000];

    /// Fewer iterations for bigger trees so every row takes a similar time.
    fn iterations(size: usize) -> usize {
        (200_000 / size.max(1)).clamp(20, 2_000)
    }

    fn median(mut samples: Vec<Duration>) -> Duration {
        samples.sort();
        samples[samples.len() / 2]
    }

    fn per_leaf_ns(total: Duration, leaves: usize) -> f64 {
        total.as_nanos() as f64 / leaves.max(1) as f64
    }

    /// Experiment A: the dirty element itself returns `size` leaves.
    fn set_state_cost(size: usize) -> (Duration, Duration) {
        let context = dummy_build_context();
        let counts = Rc::new(Counts::default());
        let (element, updater) = StatefulElement::new_with_name::<Counter, CounterState>(
            Counter {
                counts,
                leaves: size,
            },
            &context,
            "Counter",
            None,
        );
        let mut dirty_pass = Vec::new();
        let mut clean_pass = Vec::new();
        for _ in 0..iterations(size) {
            let start = Instant::now();
            updater.set_state(|state| state.taps += 1);
            element.rebuild_if_dirty(&context);
            dirty_pass.push(start.elapsed());

            // Nothing is dirty now: the pass should be (nearly) free.
            let start = Instant::now();
            element.rebuild_if_dirty(&context);
            clean_pass.push(start.elapsed());
        }
        (median(dirty_pass), median(clean_pass))
    }

    /// A small stateful widget that hands its updater to the test.
    struct Inner {
        counts: Rc<Counts>,
        updater: Rc<RefCell<Option<StateUpdater<InnerState>>>>,
    }

    struct InnerState {
        counts: Rc<Counts>,
        updater: Rc<RefCell<Option<StateUpdater<InnerState>>>>,
        taps: usize,
    }

    impl State<Inner> for InnerState {
        fn create(widget: Inner) -> Self {
            InnerState {
                counts: widget.counts,
                updater: widget.updater,
                taps: 0,
            }
        }


        fn build(this: StateView<Self>, _ctx: &BuildContext) -> impl Widget {
        *this.updater.borrow_mut() = Some(this.updater());
            Group {
                children: (0..LEAVES)
                    .map(|_| {
                        CountedLeaf {
                            counts: this.counts.clone(),
                        }
                        .boxed()
                    })
                    .collect(),
            }
        }
    }

    impl Widget for Inner {
        fn to_element(self, ctx: &BuildContext) -> AnyElement {
            StatefulElement::from_widget::<Self, InnerState>(self, ctx, "Inner", None)
        }
    }

    /// A clean outer stateful holding `size` leaves next to one small dirty
    /// stateful child.
    struct Outer {
        counts: Rc<Counts>,
        inner_counts: Rc<Counts>,
        updater: Rc<RefCell<Option<StateUpdater<InnerState>>>>,
        size: usize,
    }

    struct OuterState {
        counts: Rc<Counts>,
        inner_counts: Rc<Counts>,
        updater: Rc<RefCell<Option<StateUpdater<InnerState>>>>,
        size: usize,
    }

    impl Widget for Outer {
        fn to_element(self, ctx: &BuildContext) -> AnyElement {
            StatefulElement::from_widget::<Self, OuterState>(self, ctx, "Outer", None)
        }
    }

    impl State<Outer> for OuterState {
        fn create(widget: Outer) -> Self {
            OuterState {
                counts: widget.counts,
                inner_counts: widget.inner_counts,
                updater: widget.updater,
                size: widget.size,
            }
        }

        fn build(this: StateView<Self>, _ctx: &BuildContext) -> impl Widget {
            let mut children: Vec<AnyWidget> = (0..this.size)
                .map(|_| {
                    CountedLeaf {
                        counts: this.counts.clone(),
                    }
                    .boxed()
                })
                .collect();
            children.push(
                Inner {
                    counts: this.inner_counts.clone(),
                    updater: this.updater.clone(),
                }
                .boxed(),
            );
            Group { children }
        }
    }

    /// Experiment B: only the small inner element is dirty, the outer one and its
    /// `size` leaves are not.
    fn scoped_cost(size: usize) -> (Duration, usize, usize) {
        let context = dummy_build_context();
        let outer_counts = Rc::new(Counts::default());
        let inner_counts = Rc::new(Counts::default());
        let updater = Rc::new(RefCell::new(None));
        let (element, _) = StatefulElement::new_with_name::<Outer, OuterState>(
            Outer {
                counts: outer_counts.clone(),
                inner_counts: inner_counts.clone(),
                updater: updater.clone(),
                size,
            },
            &context,
            "Outer",
            None,
        );
        let inner = updater.borrow().expect("inner state initialised");
        let outer_before = outer_counts.leaf_to_elements.get();
        let inner_before = inner_counts.leaf_to_elements.get();
        let mut samples = Vec::new();
        for _ in 0..iterations(size) {
            let start = Instant::now();
            inner.set_state(|state| state.taps += 1);
            element.rebuild_if_dirty(&context);
            samples.push(start.elapsed());
        }
        let rebuilt = iterations(size);
        // The outer leaves were never rebuilt; the inner ones were, every time.
        assert_eq!(outer_counts.leaf_to_elements.get(), outer_before);
        assert_eq!(
            inner_counts.leaf_to_elements.get() - inner_before,
            rebuilt * LEAVES
        );
        (median(samples), outer_counts.builds.get(), rebuilt)
    }

    #[test]
    #[ignore = "profiling harness; run explicitly with --run-ignored only"]
    fn set_state_cost_by_subtree_size() {
        println!("\nA. set_state on an element whose build() returns N leaves (median)");
        println!("{:>7} {:>14} {:>12} {:>16}", "N", "set_state+rebuild", "ns/leaf", "clean pass");
        for size in SIZES {
            let (dirty, clean) = set_state_cost(size);
            println!(
                "{size:>7} {:>14.1?} {:>12.0} {:>16.1?}",
                dirty,
                per_leaf_ns(dirty, size),
                clean
            );
        }

        println!("\nB. one small dirty element (5 leaves) inside a clean parent holding N leaves");
        println!("{:>7} {:>14} {:>14}", "N", "set_state+rebuild", "outer builds");
        for size in SIZES {
            let (cost, outer_builds, _) = scoped_cost(size);
            println!("{size:>7} {:>14.1?} {outer_builds:>14}", cost);
        }
    }
}
