//! A `setState` inside one scrollable, rebuilt by a layout-root pass, retires
//! that scrollable's measured content and leaves a sibling scrollable's alone.

use aimer_container::SizedBox;
use aimer_flex::Column;
use aimer_widget::{
    State, StateUpdater, StateView, StatefulElement, Widget, rebuild_layout_root,
};

use super::*;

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
            height: 300.0,
            updater: widget.updater,
        }
    }

    fn build(this: StateView<Self>, _ctx: &BuildContext) -> impl Widget {
        *this.updater.borrow_mut() = Some(this.updater());
        Column::new().children([
            SizedBox::new().width(100.0).height(this.height).boxed(),
            SizedBox::new().width(100.0).height(10.0).boxed(),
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

fn scrollable(child: AnyElement) -> RawScrollableContainer<AnyElement> {
    let mut state = ScrollState::for_test_at(Vec2d::default());
    state.axis = crate::ScrollAxis::Vertical;
    RawScrollableContainer {
        child,
        ctrl: Rc::new(state),
        vertical_scroll_bar: None,
        horizontal_scroll_bar: None,
        viewport_w: 100.0,
        viewport_h: 100.0,
        vertical_bar_width: 0.0,
        horizontal_bar_height: 0.0,
        bounds: InteractionBounds::new(),
        event_dispatcher: RefCell::new(EventDispatcher::new()),
        bar_dispatcher: Default::default(),
        layout_cache: Default::default(),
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
    steady_measured: Rc<Cell<usize>>,
}

fn fixture(ctx: &BuildContext) -> Fixture {
    let updater = Updater::default();
    let steady_measured = Rc::new(Cell::new(0));
    let changing = scrollable(
        Growing {
            updater: updater.clone(),
        }
        .to_element(ctx),
    );
    let steady = scrollable(
        CountingChild {
            size: ResolvedSize {
                width: 100.0,
                height: 400.0,
            },
            measures: steady_measured.clone(),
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

#[tokio::test]
async fn a_rebuild_inside_a_scrollable_updates_its_content_extent() {
    let ctx = drawing_context(None);
    let fixture = fixture(&ctx);
    assert_eq!(fixture.pair.changing.content_size(&ctx).height, 310.0);

    grow(&fixture.updater, 500.0);
    rebuild_layout_root(&fixture.pair, &ctx);

    assert_eq!(
        fixture.pair.changing.content_size(&ctx).height,
        510.0,
        "the scrollable answered with the content it measured before the rebuild"
    );
}

#[tokio::test]
async fn a_rebuild_inside_one_scrollable_leaves_its_sibling_measured() {
    let ctx = drawing_context(None);
    let fixture = fixture(&ctx);
    assert_eq!(fixture.pair.steady.content_size(&ctx).height, 400.0);
    let before = fixture.steady_measured.get();

    grow(&fixture.updater, 500.0);
    rebuild_layout_root(&fixture.pair, &ctx);

    assert_eq!(fixture.pair.steady.content_size(&ctx).height, 400.0);
    assert_eq!(
        fixture.steady_measured.get(),
        before,
        "the sibling scrollable measured its content again"
    );
}

#[tokio::test]
async fn a_rebuild_outside_a_layout_root_pass_measures_the_sibling_again() {
    let ctx = drawing_context(None);
    let fixture = fixture(&ctx);
    assert_eq!(fixture.pair.steady.content_size(&ctx).height, 400.0);
    let before = fixture.steady_measured.get();

    grow(&fixture.updater, 500.0);
    fixture.pair.rebuild_if_dirty(&ctx);

    assert_eq!(fixture.pair.changing.content_size(&ctx).height, 510.0);
    assert_eq!(fixture.pair.steady.content_size(&ctx).height, 400.0);
    assert!(fixture.steady_measured.get() > before);
}
