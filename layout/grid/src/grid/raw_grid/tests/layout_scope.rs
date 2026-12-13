//! A `setState` in one grid cell, rebuilt by a layout-root pass, lays that grid
//! out again and leaves a sibling grid's layout alone.

use aimer_container::SizedBox;
use aimer_widget::{
    State, StateUpdater, StateView, StatefulElement, Widget, rebuild_layout_root,
};

use super::*;

type Updater = Rc<RefCell<Option<StateUpdater<GrowingState>>>>;

/// Builds a box as tall as its state says.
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
        SizedBox::new().width(10.0).height(this.height)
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

/// A one-cell grid whose single track on each axis sizes to `child`.
fn grid(child: AnyElement) -> RawGrid {
    RawGrid {
        columns: vec![GridTrack::Auto],
        rows: vec![GridTrack::Auto],
        column_gap: 0.0,
        row_gap: 0.0,
        horizontal_alignment: GridAlignment::Start,
        vertical_alignment: GridAlignment::Start,
        overflow: GridOverflow::Visible,
        children: vec![RawGridItem {
            child,
            placement: GridPlacement::default(),
            horizontal_alignment: None,
            vertical_alignment: None,
        }],
        layout_cache: RefCell::new(Vec::new()),
    }
}

/// Two erased siblings under a root that measures neither.
struct Pair {
    changing: AnyElement,
    steady: AnyElement,
}

impl VisitorElement for Pair {
    fn visit_children<'a>(&'a self, visitor: &mut dyn FnMut(&'a dyn Element)) {
        visitor(self.changing.as_ref());
        visitor(self.steady.as_ref());
    }
}
impl Element for Pair {
    fn name(&self) -> &'static str {
        "Pair"
    }
}
impl EventElement for Pair {}
impl LayoutElement for Pair {}
impl Drawable for Pair {
    fn update(&self, _ctx: &BuildContext) {}
}
impl Rebuildable for Pair {}

struct Fixture {
    pair: Pair,
    updater: Updater,
    steady_measured: Rc<RefCell<usize>>,
}

fn fixture(ctx: &BuildContext) -> Fixture {
    let updater = Updater::default();
    let steady_measured = Rc::new(RefCell::new(0));
    let changing = grid(
        Growing {
            updater: updater.clone(),
        }
        .to_element(ctx),
    );
    let steady = grid(
        WorkRecorder {
            computed_count: steady_measured.clone(),
            draw_count: Default::default(),
            size: ResolvedSize {
                width: 10.0,
                height: 20.0,
            },
        }
        .boxed(),
    );
    Fixture {
        pair: Pair {
            changing: changing.boxed(),
            steady: steady.boxed(),
        },
        updater,
        steady_measured,
    }
}

#[test]
fn a_rebuild_inside_a_cell_lays_the_grid_out_again() {
    let canvas = Box::leak(Box::new(InnerCanvas::new()));
    let ctx = build_context(canvas);
    let fixture = fixture(&ctx);
    assert_eq!(fixture.pair.changing.computed_size(&ctx).height, 10.0);

    grow(&fixture.updater, 40.0);
    rebuild_layout_root(&fixture.pair, &ctx);

    assert_eq!(
        fixture.pair.changing.computed_size(&ctx).height,
        40.0,
        "the grid answered with the tracks it resolved before the rebuild"
    );
}

#[test]
fn a_rebuild_inside_one_grid_leaves_its_sibling_laid_out() {
    let canvas = Box::leak(Box::new(InnerCanvas::new()));
    let ctx = build_context(canvas);
    let fixture = fixture(&ctx);
    assert_eq!(fixture.pair.steady.computed_size(&ctx).height, 20.0);
    let before = *fixture.steady_measured.borrow();

    grow(&fixture.updater, 40.0);
    rebuild_layout_root(&fixture.pair, &ctx);

    assert_eq!(fixture.pair.steady.computed_size(&ctx).height, 20.0);
    assert_eq!(
        *fixture.steady_measured.borrow(),
        before,
        "the sibling grid resolved its tracks again"
    );
}

#[test]
fn a_rebuild_outside_a_layout_root_pass_lays_the_grid_out_again() {
    let canvas = Box::leak(Box::new(InnerCanvas::new()));
    let ctx = build_context(canvas);
    let fixture = fixture(&ctx);
    assert_eq!(fixture.pair.changing.computed_size(&ctx).height, 10.0);

    grow(&fixture.updater, 40.0);
    fixture.pair.rebuild_if_dirty(&ctx);

    assert_eq!(fixture.pair.changing.computed_size(&ctx).height, 40.0);
}
