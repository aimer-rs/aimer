//! A `setState` under a flex container, rebuilt by a layout-root pass, retires
//! the measurements on the path to it and nothing else.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use aimer_attribute::size::ResolvedSize;
use aimer_container::SizedBox;
use aimer_widget::base::BuildContext;
use aimer_widget::{
    AnyElement, AnyWidget, Drawable, Element, EventElement, LayoutElement, Rebuildable, State, StateUpdater, StateView,
    StatefulElement, VisitorElement, Widget, rebuild_layout_root,
};

use crate::flex::Column;
use crate::flex::test_support::dummy_build_context;

type Updater = Rc<RefCell<Option<StateUpdater<GrowingState>>>>;

/// Builds a column of a box as tall as its state says over a 10-pixel box.
struct Growing {
    updater: Updater,
}

struct GrowingState {
    height: f32,
    updater: Updater,
}

impl State<Growing> for GrowingState {
    fn create(widget: Growing) -> Self {
        Self {
            height: 10.0,
            updater: widget.updater,
        }
    }

    fn build(this: StateView<Self>, _ctx: &BuildContext) -> impl Widget {
        *this.updater.borrow_mut() = Some(this.updater());
        Column::new().children([
            SizedBox::new().width(10.0).height(this.height).boxed(),
            SizedBox::new().width(10.0).height(10.0).boxed(),
        ])
    }
}

impl Widget for Growing {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        StatefulElement::from_widget::<Self, GrowingState>(self, ctx, "Growing", None)
    }
}

fn grow(updater: &Updater, height: f32) {
    updater
        .borrow()
        .expect("the stateful child was built")
        .set_state(move |state| state.height = height);
}

/// A leaf that cannot vouch for its own size, so a container revalidating its
/// table has to ask it again, and that counts how often it is asked.
struct Unstable {
    measured: Rc<Cell<usize>>,
}

impl Widget for Unstable {
    fn to_element(self, _ctx: &BuildContext) -> AnyElement {
        UnstableElement {
            measured: self.measured,
        }
        .boxed()
    }
}

struct UnstableElement {
    measured: Rc<Cell<usize>>,
}

impl VisitorElement for UnstableElement {}
impl Element for UnstableElement {
    fn name(&self) -> &'static str {
        "Unstable"
    }
}
impl EventElement for UnstableElement {}
impl Rebuildable for UnstableElement {}
impl Drawable for UnstableElement {
    fn update(&self, _ctx: &BuildContext) {}
}
impl LayoutElement for UnstableElement {
    fn computed_size(&self, _ctx: &BuildContext) -> ResolvedSize {
        self.measured.set(self.measured.get() + 1);
        ResolvedSize {
            width: 10.0,
            height: 5.0,
        }
    }
}

fn root(children: Vec<AnyWidget>, ctx: &BuildContext) -> AnyElement {
    Column::new().children(children).to_element(ctx)
}

#[test]
fn a_rebuilt_column_does_not_answer_with_the_table_of_the_one_it_replaced() {
    let ctx = dummy_build_context(100.0, 1000.0, None);
    let updater = Updater::default();
    let root = root(
        vec![
            Growing {
                updater: updater.clone(),
            }
            .boxed(),
        ],
        &ctx,
    );
    assert_eq!(root.computed_size(&ctx).height, 20.0);

    grow(&updater, 40.0);
    rebuild_layout_root(root.as_ref(), &ctx);

    assert_eq!(root.computed_size(&ctx).height, 50.0);
}

#[test]
fn a_rebuild_leaves_a_sibling_column_measured() {
    let ctx = dummy_build_context(100.0, 1000.0, None);
    let updater = Updater::default();
    let measured = Rc::new(Cell::new(0));
    let sibling = Column::new()
        .children([Unstable {
            measured: measured.clone(),
        }
        .boxed()])
        .boxed();
    let root = root(
        vec![
            Growing {
                updater: updater.clone(),
            }
            .boxed(),
            sibling,
        ],
        &ctx,
    );
    assert_eq!(root.computed_size(&ctx).height, 25.0);
    let before = measured.get();

    grow(&updater, 40.0);
    rebuild_layout_root(root.as_ref(), &ctx);

    assert_eq!(root.computed_size(&ctx).height, 55.0);
    assert_eq!(measured.get(), before, "the sibling column was measured again");
}

#[test]
fn a_rebuild_outside_a_layout_root_pass_measures_the_sibling_again() {
    let ctx = dummy_build_context(100.0, 1000.0, None);
    let updater = Updater::default();
    let measured = Rc::new(Cell::new(0));
    let sibling = Column::new()
        .children([Unstable {
            measured: measured.clone(),
        }
        .boxed()])
        .boxed();
    let root = root(
        vec![
            Growing {
                updater: updater.clone(),
            }
            .boxed(),
            sibling,
        ],
        &ctx,
    );
    root.computed_size(&ctx);
    let before = measured.get();

    grow(&updater, 40.0);
    root.rebuild_if_dirty(&ctx);

    assert_eq!(root.computed_size(&ctx).height, 55.0);
    assert!(measured.get() > before, "the global fallback retires every measurement");
}

#[test]
fn a_fixed_size_box_keeps_the_column_above_it_measured() {
    let ctx = dummy_build_context(100.0, 1000.0, None);
    let updater = Updater::default();
    let measured = Rc::new(Cell::new(0));
    let boundary = SizedBox::new().width(50.0).height(50.0).box_child(Growing {
        updater: updater.clone(),
    });
    let root = root(
        vec![
            boundary,
            Unstable {
                measured: measured.clone(),
            }
            .boxed(),
        ],
        &ctx,
    );
    assert_eq!(root.computed_size(&ctx).height, 55.0);
    let before = measured.get();

    grow(&updater, 40.0);
    rebuild_layout_root(root.as_ref(), &ctx);

    assert_eq!(root.computed_size(&ctx).height, 55.0);
    assert_eq!(
        measured.get(),
        before,
        "the column above a fixed-size box was measured again"
    );
}

#[test]
fn a_box_sized_by_its_child_passes_the_change_up() {
    let ctx = dummy_build_context(100.0, 1000.0, None);
    let updater = Updater::default();
    let wrapper = SizedBox::new().width(50.0).box_child(Growing {
        updater: updater.clone(),
    });
    let root = root(vec![wrapper], &ctx);
    assert_eq!(root.computed_size(&ctx).height, 20.0);

    grow(&updater, 40.0);
    rebuild_layout_root(root.as_ref(), &ctx);

    assert_eq!(root.computed_size(&ctx).height, 50.0);
}
