//! A wrapping flex paints through the retained v2 tree like any other flex:
//! it records no paint of its own, and tells the tree where every wrapped child
//! sits so the children keep their own render nodes.

use std::cell::Cell;
use std::rc::Rc;

use aimer_cupid::draw_cmd::Rect;
use aimer_widget::base::{BuildContext, ResolvedSize};
use aimer_widget::{AnyElement, Drawable, Element, EventElement, LayoutElement, Rebuildable, VisitorElement, Widget};

use crate::flex::test_support::dummy_build_context;
use crate::flex::{OverflowBehavior, Row};

/// A leaf with a fixed size.
struct Fixed(f32, f32);

impl Widget for Fixed {
    fn to_element(self, _ctx: &BuildContext) -> AnyElement {
        FixedElement { size: self }.boxed()
    }
}

struct FixedElement {
    size: Fixed,
}

impl VisitorElement for FixedElement {}

impl Element for FixedElement {
    fn name(&self) -> &'static str {
        "Fixed"
    }
}
impl EventElement for FixedElement {}
impl Rebuildable for FixedElement {}
impl Drawable for FixedElement {
    fn update(&self, _ctx: &BuildContext) {}
}
impl LayoutElement for FixedElement {
    fn computed_size(&self, _ctx: &BuildContext) -> ResolvedSize {
        ResolvedSize {
            width: self.size.0,
            height: self.size.1,
        }
    }
}

fn wrapped_row(ctx: &BuildContext) -> AnyElement {
    Row::new()
        .overflow(OverflowBehavior::Wrap)
        .children([Fixed(60.0, 10.0), Fixed(50.0, 20.0), Fixed(40.0, 15.0)])
        .to_element(ctx)
}

#[test]
fn a_wrapping_row_paints_locally() {
    let ctx = dummy_build_context(100.0, 100.0, None);
    let row = wrapped_row(&ctx);

    assert!(
        row.as_ref().can_paint(&ctx),
        "a wrapping flex must not fall back to a legacy island"
    );
}

#[test]
fn wrapped_children_are_placed_on_their_lines() {
    let ctx = dummy_build_context(100.0, 100.0, None);
    let row = wrapped_row(&ctx);

    let mut children = Vec::new();
    row.visit_retained_children(&mut |index, child| children.push((index, child)));
    assert_eq!(children.len(), 3);

    let rects: Vec<Rect> = children
        .iter()
        .map(|(index, child)| {
            row.child_geometry_at(&ctx, *child, *index)
                .expect("a wrapped child reports retained geometry")
                .0
        })
        .collect();
    // 60 + 50 does not fit in 100, so the second line holds the last two.
    assert_eq!(
        rects,
        vec![
            Rect::new(0.0, 0.0, 60.0, 10.0),
            Rect::new(0.0, 10.0, 50.0, 20.0),
            Rect::new(50.0, 10.0, 40.0, 15.0),
        ]
    );
}

#[test]
fn a_wrapped_child_is_given_exactly_its_own_size() {
    let ctx = dummy_build_context(100.0, 100.0, None);
    let row = wrapped_row(&ctx);

    let mut children = Vec::new();
    row.visit_retained_children(&mut |index, child| children.push((index, child)));
    let child_ctx = row
        .child_context_at(&ctx, children[1].1, 1)
        .expect("a wrapped child gets a retained context");

    assert_eq!(child_ctx.box_constraint.max_width, 50.0);
    assert_eq!(child_ctx.box_constraint.max_height, 20.0);
}

#[test]
fn a_stranger_is_not_given_wrapped_geometry() {
    let ctx = dummy_build_context(100.0, 100.0, None);
    let row = wrapped_row(&ctx);
    let stranger = Fixed(1.0, 1.0).to_element(&ctx);

    assert!(row.child_geometry_at(&ctx, stranger.as_ref(), 0).is_none());
}

/// A leaf that counts how often it is measured.
struct Counted(Rc<Cell<usize>>);

impl Widget for Counted {
    fn to_element(self, _ctx: &BuildContext) -> AnyElement {
        CountedElement { measured: self.0 }.boxed()
    }
}

struct CountedElement {
    measured: Rc<Cell<usize>>,
}

impl VisitorElement for CountedElement {}

impl Element for CountedElement {
    fn name(&self) -> &'static str {
        "Counted"
    }
}
impl EventElement for CountedElement {}
impl Rebuildable for CountedElement {}
impl Drawable for CountedElement {
    fn update(&self, _ctx: &BuildContext) {}
}
impl LayoutElement for CountedElement {
    fn computed_size(&self, _ctx: &BuildContext) -> ResolvedSize {
        self.measured.set(self.measured.get() + 1);
        ResolvedSize {
            width: 30.0,
            height: 10.0,
        }
    }
}

/// The retained tree asks for every child's slot in turn. Re-wrapping the whole
/// list per child would measure `O(n²)` times; one layout pass serves them all.
#[test]
fn syncing_every_wrapped_child_measures_the_list_once() {
    const CHILDREN: usize = 300;
    let ctx = dummy_build_context(1000.0, 1000.0, None);
    let measured = Rc::new(Cell::new(0));
    let row = Row::new()
        .overflow(OverflowBehavior::Wrap)
        .children((0..CHILDREN).map(|_| Counted(measured.clone())))
        .to_element(&ctx);

    let mut children = Vec::new();
    row.visit_retained_children(&mut |index, child| children.push((index, child)));
    for (index, child) in &children {
        row.child_geometry_at(&ctx, *child, *index).unwrap();
        row.child_context_at(&ctx, *child, *index).unwrap();
    }

    assert!(
        measured.get() < 4 * CHILDREN,
        "{} measurements for {CHILDREN} children is not linear",
        measured.get()
    );
}

/// The retained tree asks a flex for each child's context and geometry. Both
/// come from one slot layout, so the flex answers them together, and the answer
/// is the one the separate hooks give.
#[test]
fn a_flex_places_each_child_in_one_answer_that_matches_the_separate_hooks() {
    let ctx = dummy_build_context(100.0, 100.0, None);
    for wrap in [false, true] {
        let mut row = Row::new();
        if wrap {
            row = row.overflow(OverflowBehavior::Wrap);
        }
        let row = row
            .children([Fixed(60.0, 10.0), Fixed(50.0, 20.0), Fixed(40.0, 15.0)])
            .to_element(&ctx);
        let mut children = Vec::new();
        row.visit_retained_children(&mut |index, child| children.push((index, child)));
        assert_eq!(children.len(), 3);
        for (index, child) in children {
            let placement = row
                .child_placement_at(&ctx, child, index)
                .unwrap_or_else(|| panic!("wrap {wrap}: child {index} has no placement"));
            let context = row
                .child_context_at(&ctx, child, index)
                .expect("a placed child has a context");
            assert_eq!(
                placement.geometry,
                row.child_geometry_at(&ctx, child, index),
                "wrap {wrap}, child {index}"
            );
            assert_eq!(
                placement.clip_radius,
                row.child_clip_radius(&ctx, child),
                "wrap {wrap}, child {index}"
            );
            assert_eq!(
                placement.context.box_constraint, context.box_constraint,
                "wrap {wrap}, child {index}"
            );
            assert_eq!(
                placement.context.visible_rect(),
                context.visible_rect(),
                "wrap {wrap}, child {index}"
            );
        }
        let stranger = Fixed(1.0, 1.0).to_element(&ctx);
        assert!(
            row.child_placement_at(&ctx, stranger.as_ref(), 0).is_none(),
            "wrap {wrap}"
        );
    }
}

/// A seam between two children that lands inside a device pixel is blurred, so
/// a child starts on a whole one whatever the scale of the display.
#[test]
fn children_start_on_whole_device_pixels() {
    for (name, overflow) in [("wrap", OverflowBehavior::Wrap), ("visible", OverflowBehavior::Visible)] {
        for scale in [1.0, 1.25, 1.5, 2.0, 3.0] {
            let mut ctx = dummy_build_context(100.0, 100.0, None);
            ctx.device_scale = scale;
            let row = Row::new()
                .overflow(overflow)
                .children([Fixed(20.3, 10.1), Fixed(30.4, 10.1), Fixed(60.2, 10.1)])
                .to_element(&ctx);
            let mut starts = Vec::new();
            row.visit_retained_children(&mut |index, child| {
                let (bounds, _) = row
                    .child_geometry_at(&ctx, child, index)
                    .expect("a child of a flex has a place");
                starts.push(bounds.x);
                for value in [bounds.x * scale, bounds.y * scale] {
                    assert!((value - value.round()).abs() < 1e-3, "{name} at {scale}: {bounds:?}");
                }
            });
            let half = 0.5 / scale + 1e-3;
            assert!((starts[1] - 20.3).abs() <= half, "{name} at {scale}: {starts:?}");
        }
    }
}
