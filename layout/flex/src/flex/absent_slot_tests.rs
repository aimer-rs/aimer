//! A child that stands for no content — a `None` — takes no slot: it adds no
//! gap and is not counted when justification hands out free space.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use aimer_attribute::size::ResolvedSize;
use aimer_style::LayoutSpacing;
use aimer_widget::base::BuildContext;
use aimer_widget::{
    AnyElement, Drawable, Element, ErrorWidget, EventElement, LayoutElement, Rebuildable, State,
    StateUpdater, StateView, StatefulElement, StatelessElement, VisitorElement, Widget,
};

use crate::flex::flex_layout::FlexLayout;
use crate::flex::raw_flex::RawFlex;
use crate::flex::test_support::{
    CountingChild, dummy_build_context, replace_a_generated_subtree,
};
use crate::flex::{Column, FlexDirection, JustifyContent, OverflowBehavior};

const GAP: f32 = 8.0;

fn gaps() -> LayoutSpacing {
    LayoutSpacing::new().top(GAP).left(GAP)
}

fn present(width: f32, height: f32) -> AnyElement {
    CountingChild::boxed_new(width, height, &Rc::new(Cell::new(0)), &Rc::new(Cell::new(0)))
}

fn absent(ctx: &BuildContext) -> AnyElement {
    None::<ErrorWidget>.to_element(ctx)
}

fn flex(direction: FlexDirection, children: Vec<AnyElement>) -> RawFlex {
    let mut flex = RawFlex::new(direction, children, "Flex");
    flex.gaps = gaps();
    flex
}

/// The main-axis start the retained tree is given for the eager child `index`.
fn y(flex: &RawFlex, ctx: &BuildContext, index: usize) -> f32 {
    let mut found = None;
    let mut ordinal = 0;
    flex.visit_children(&mut |child| {
        if ordinal == index {
            found = flex
                .child_geometry_at(ctx, child, ordinal)
                .map(|(rect, _)| rect.y);
        }
        ordinal += 1;
    });
    found.expect("the child is placed")
}

#[test]
fn only_a_vacant_element_is_absent() {
    let ctx = dummy_build_context(100.0, 100.0, None);
    assert!(absent(&ctx).is_absent());
    assert!(!present(0.0, 0.0).is_absent());
    assert!(!Some(ErrorWidget::new("a")).to_element(&ctx).is_absent());
}

#[test]
fn erasure_and_stateless_wrappers_forward_absence() {
    let ctx = dummy_build_context(100.0, 100.0, None);
    assert!(None::<ErrorWidget>.boxed().to_element(&ctx).is_absent());
    let stateless = StatelessElement::new(
        absent(&ctx),
        |ctx| None::<ErrorWidget>.to_element(ctx),
        None,
        "Empty",
    );
    assert!(stateless.boxed().is_absent());
}

#[test]
fn an_absent_child_between_two_others_leaves_one_gap() {
    let ctx = dummy_build_context(100.0, 100.0, None);
    let column = flex(
        FlexDirection::Column,
        vec![present(10.0, 10.0), absent(&ctx), present(10.0, 10.0)],
    );

    assert_eq!(column.computed_size(&ctx).height, 28.0);
    assert_eq!(y(&column, &ctx, 2), 18.0);
}

#[test]
fn leading_and_trailing_absent_children_leave_no_gap() {
    let ctx = dummy_build_context(100.0, 100.0, None);
    let column = flex(
        FlexDirection::Column,
        vec![
            absent(&ctx),
            present(10.0, 10.0),
            present(10.0, 20.0),
            absent(&ctx),
        ],
    );

    assert_eq!(column.computed_size(&ctx).height, 38.0);
    assert_eq!(y(&column, &ctx, 1), 0.0);
    assert_eq!(y(&column, &ctx, 2), 18.0);
}

#[test]
fn a_row_of_equal_children_ignores_an_absent_one() {
    let ctx = dummy_build_context(100.0, 100.0, None);
    let row = flex(
        FlexDirection::Row,
        vec![present(10.0, 10.0), absent(&ctx), present(10.0, 10.0)],
    );

    assert_eq!(row.computed_size(&ctx).width, 28.0);
}

#[test]
fn a_flex_of_only_absent_children_is_empty() {
    let ctx = dummy_build_context(100.0, 100.0, None);
    let column = flex(FlexDirection::Column, vec![absent(&ctx), absent(&ctx)]);

    assert_eq!(column.computed_size(&ctx).height, 0.0);
}

#[test]
fn a_present_child_of_no_size_keeps_its_slot() {
    let ctx = dummy_build_context(100.0, 100.0, None);
    let column = flex(
        FlexDirection::Column,
        vec![present(10.0, 10.0), present(0.0, 0.0), present(10.0, 10.0)],
    );

    assert_eq!(column.computed_size(&ctx).height, 36.0);
}

#[test]
fn justification_does_not_count_an_absent_child() {
    let ctx = dummy_build_context(100.0, 100.0, None);
    for children in [
        vec![present(10.0, 10.0), absent(&ctx), present(10.0, 10.0)],
        vec![present(10.0, 10.0), present(10.0, 10.0), absent(&ctx)],
        vec![absent(&ctx), present(10.0, 10.0), present(10.0, 10.0)],
    ] {
        let present_indices: Vec<usize> = children
            .iter()
            .enumerate()
            .filter(|(_, child)| !child.is_absent())
            .map(|(index, _)| index)
            .collect();
        let mut column = flex(FlexDirection::Column, children);
        column.justify_content = Some(JustifyContent::SpaceBetween);

        assert_eq!(y(&column, &ctx, present_indices[0]), 0.0);
        assert_eq!(y(&column, &ctx, present_indices[1]), 90.0);
    }
}

#[test]
fn a_flex_child_takes_the_space_an_absent_sibling_gave_up() {
    let ctx = dummy_build_context(100.0, 100.0, None);
    let expanded = crate::flex::flex_child::Expanded::new()
        .child(ErrorWidget::new("rest"))
        .to_element(&ctx);
    let column = flex(
        FlexDirection::Column,
        vec![present(10.0, 10.0), absent(&ctx), expanded],
    );

    assert_eq!(column.computed_size(&ctx).height, 100.0);
    assert_eq!(y(&column, &ctx, 2), 18.0);
}

/// A leaf of no size that can switch between standing for nothing and being a
/// real, empty box, which no size comparison can tell apart.
struct Toggle {
    absent: Rc<Cell<bool>>,
}

impl VisitorElement for Toggle {}

impl Element for Toggle {
    fn name(&self) -> &'static str {
        "Toggle"
    }
}

impl EventElement for Toggle {}
impl Rebuildable for Toggle {}

impl Drawable for Toggle {
    fn update(&self, _ctx: &BuildContext) {}
}

impl LayoutElement for Toggle {
    fn computed_size(&self, _ctx: &BuildContext) -> ResolvedSize {
        ResolvedSize::default()
    }

    fn is_absent(&self) -> bool {
        self.absent.get()
    }
}

fn toggled_column(state: &Rc<Cell<bool>>) -> RawFlex {
    flex(
        FlexDirection::Column,
        vec![
            present(10.0, 10.0),
            Toggle {
                absent: state.clone(),
            }
            .boxed(),
            present(10.0, 10.0),
        ],
    )
}

#[test]
fn a_cached_table_notices_a_child_becoming_absent_after_a_rebuild() {
    let ctx = dummy_build_context(100.0, 100.0, None);
    let state = Rc::new(Cell::new(false));
    let column = toggled_column(&state);
    assert_eq!(column.computed_size(&ctx).height, 36.0);

    state.set(true);
    replace_a_generated_subtree(&ctx);
    assert_eq!(column.computed_size(&ctx).height, 28.0);

    state.set(false);
    replace_a_generated_subtree(&ctx);
    assert_eq!(column.computed_size(&ctx).height, 36.0);
}

#[test]
fn painting_notices_a_child_becoming_absent_without_a_rebuild() {
    let ctx = dummy_build_context(100.0, 100.0, None);
    let state = Rc::new(Cell::new(false));
    let column = toggled_column(&state);
    column.update(&ctx);

    state.set(true);
    column.update(&ctx);

    assert_eq!(y(&column, &ctx, 2), 18.0);
}

struct Optional {
    shown: bool,
    updater: Rc<RefCell<Option<StateUpdater<OptionalState>>>>,
}

struct OptionalState {
    shown: bool,
    updater: Rc<RefCell<Option<StateUpdater<OptionalState>>>>,
}

impl State<Optional> for OptionalState {
    fn create(widget: Optional) -> Self {
        Self {
            shown: widget.shown,
            updater: widget.updater,
        }
    }

    fn build(this: StateView<Self>, _ctx: &BuildContext) -> impl Widget {
        *this.updater.borrow_mut() = Some(this.updater());
        this.shown.then(|| ErrorWidget::new("shown"))
    }
}

impl Widget for Optional {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        StatefulElement::from_widget::<Self, OptionalState>(self, ctx, "Optional", None)
    }
}

#[test]
fn a_stateful_child_gives_up_its_slot_while_it_builds_nothing() {
    let ctx = dummy_build_context(100.0, 1000.0, None);
    let updater = Rc::new(RefCell::new(None));
    let stateful = Optional {
        shown: false,
        updater: updater.clone(),
    }
    .to_element(&ctx);
    let column = flex(
        FlexDirection::Column,
        vec![present(10.0, 10.0), stateful, present(10.0, 10.0)],
    );
    assert_eq!(column.computed_size(&ctx).height, 28.0);

    updater
        .borrow()
        .expect("the child was built")
        .set_state(|state| state.shown = true);
    column.rebuild_if_dirty(&ctx);
    assert!(column.computed_size(&ctx).height > 28.0);
}

#[test]
fn a_wrapped_flex_gives_an_absent_child_no_gap_and_no_line() {
    let ctx = dummy_build_context(100.0, 100.0, None);
    let wrapped = |children: Vec<AnyElement>| {
        let mut row = flex(FlexDirection::Row, children);
        row.overflow_behavior = OverflowBehavior::Wrap;
        row.computed_size(&ctx)
    };

    let middle = wrapped(vec![present(10.0, 10.0), absent(&ctx), present(10.0, 10.0)]);
    assert_eq!((middle.width, middle.height), (28.0, 10.0));
    let trailing = wrapped(vec![present(100.0, 10.0), absent(&ctx)]);
    assert_eq!((trailing.width, trailing.height), (100.0, 10.0));
    let between_lines = wrapped(vec![present(60.0, 10.0), absent(&ctx), present(60.0, 10.0)]);
    assert_eq!((between_lines.width, between_lines.height), (60.0, 28.0));
}

#[test]
fn a_wrapped_line_does_not_count_an_absent_child_when_justifying() {
    let ctx = dummy_build_context(100.0, 100.0, None);
    let mut row = flex(
        FlexDirection::Row,
        vec![present(10.0, 10.0), present(10.0, 10.0), absent(&ctx)],
    );
    row.overflow_behavior = OverflowBehavior::Wrap;
    row.justify_content = Some(JustifyContent::SpaceBetween);

    let wrapped = row.wrapped_layout_cached(&ctx);
    assert_eq!(wrapped.1.offset(1).0, 90.0);
}

#[test]
fn a_later_wrapped_line_justifies_around_its_own_absent_children() {
    let ctx = dummy_build_context(100.0, 100.0, None);
    let mut row = flex(
        FlexDirection::Row,
        vec![
            present(60.0, 10.0),
            absent(&ctx),
            present(60.0, 10.0),
            absent(&ctx),
            present(10.0, 10.0),
        ],
    );
    row.overflow_behavior = OverflowBehavior::Wrap;
    row.justify_content = Some(JustifyContent::SpaceBetween);

    let wrapped = row.wrapped_layout_cached(&ctx);
    assert_eq!(wrapped.1.offset(2), (0.0, 18.0));
    assert_eq!(wrapped.1.offset(4), (90.0, 18.0));
}

/// The context a `Scrollable` hands its child.
fn scrolled_context(offset: f32) -> BuildContext<'static> {
    let mut ctx = dummy_build_context(100.0, 100.0, Some((0.0, offset, 100.0, 100.0)));
    ctx.box_constraint.max_height = f32::MAX;
    ctx
}

/// Rows of height 10, of which `hidden` build nothing.
fn lazy_column(len: u32, hidden: fn(u32) -> bool) -> impl Widget {
    Column::new()
        .list(0..len)
        .gaps(gaps())
        .builder(move |index: &u32| {
            (!hidden(*index)).then(|| aimer_container::SizedBox::new().height(10.0))
        })
}

#[test]
fn a_lazy_list_of_only_hidden_rows_is_empty() {
    let ctx = scrolled_context(0.0);
    let list = lazy_column(20, |_| true).to_element(&ctx);
    list.update(&ctx);

    assert_eq!(list.computed_size(&ctx).height, 0.0);
}

#[test]
fn a_justified_column_culls_by_the_positions_it_paints_at() {
    let drawn: Vec<Rc<Cell<usize>>> = (0..4).map(|_| Rc::new(Cell::new(0))).collect();
    let child = |index: usize| {
        CountingChild::boxed_new(10.0, 10.0, &Rc::new(Cell::new(0)), &drawn[index])
    };
    // Only the bottom of the column is on screen.
    let ctx = dummy_build_context(100.0, 100.0, Some((0.0, 85.0, 100.0, 15.0)));
    let mut column = flex(
        FlexDirection::Column,
        vec![child(0), absent(&ctx), absent(&ctx), child(1)],
    );
    column.justify_content = Some(JustifyContent::SpaceBetween);

    column.update(&ctx);

    assert_eq!((drawn[0].get(), drawn[1].get()), (0, 1));
}

#[test]
fn a_lazy_list_gives_a_hidden_row_no_slot() {
    let ctx = scrolled_context(0.0);
    let list = lazy_column(10, |index| index == 3).to_element(&ctx);
    list.update(&ctx);

    assert_eq!(list.computed_size(&ctx).height, 9.0 * 10.0 + 8.0 * GAP);
}

#[test]
fn a_lazy_list_whose_first_rows_are_hidden_predicts_from_a_shown_one() {
    let ctx = scrolled_context(0.0);
    let list = lazy_column(1_000, |index| index < 3).to_element(&ctx);
    list.update(&ctx);

    assert_eq!(list.computed_size(&ctx).height, 997.0 * 10.0 + 996.0 * GAP);
}

#[test]
fn a_predicted_row_can_go_hidden_and_come_back() {
    let row = ResolvedSize {
        width: 10.0,
        height: 10.0,
    };
    let layout = FlexLayout::estimated(4, row, false, GAP);
    let full = layout.total().height;

    layout.refine(1, ResolvedSize::default(), true);
    layout.refine(1, ResolvedSize::default(), true);
    assert_eq!(layout.total().height, full - 18.0);
    assert_eq!(layout.present_len(), 3);
    assert_eq!(layout.offset(2), 18.0);

    layout.refine(1, row, false);
    assert_eq!(layout.total().height, full);
    assert_eq!(layout.present_len(), 4);
    assert_eq!(layout.offset(2), 36.0);
}
