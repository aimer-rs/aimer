use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use super::*;
use crate::SizedBox;
use aimer_cupid::draw_cmd::Rect;
use aimer_cupid::render_list::DrawCommand;
use aimer_widget::base::WindowHandle;
use aimer_widget::{Drawable, Element, EventElement, LayoutElement, Rebuildable, VisitorElement};

#[tokio::test]
async fn container_accepts_a_backdrop_decoration_without_changing_layout() {
    use aimer_cupid::material::{MaterialKind, MaterialRequest};
    use aimer_decoration::BackdropFilter;

    let ctx = context();
    let element = Container::new()
        .width(80)
        .height(40)
        .decoration(BackdropFilter::new().blur_radius(12.0))
        .padding(LayoutSpacing::all(3))
        .child(SizedBox::new())
        .to_element(&ctx);
    assert_eq!(
        element.computed_size(&ctx),
        ResolvedSize {
            width: 80.0,
            height: 40.0
        }
    );
    assert_eq!(
        element.content_size(&ctx),
        ResolvedSize {
            width: 74.0,
            height: 34.0
        }
    );
    let commands = record_local_v2(&element, &ctx);
    let [aimer_cupid::draw_cmd::DrawCommand::DrawCustom { data, .. }] = commands.as_ref() else {
        panic!("the container must record one backdrop filter");
    };
    let request = MaterialRequest::decode(data).unwrap();
    assert_eq!(request.kind, MaterialKind::BackdropFilter);
    assert_eq!(request.bounds, [0.0, 0.0, 80.0, 40.0]);
    assert_eq!(request.blur_radius, 12.0);
    assert_eq!(element.event_tree_role(), aimer_widget::EventTreeRole::Transparent);
}

struct DrawProbe {
    draws: Rc<Cell<usize>>,
}

impl Drawable for DrawProbe {
    fn update(&self, _ctx: &BuildContext) {
        self.draws.set(self.draws.get() + 1);
    }
}

impl EventElement for DrawProbe {}
impl LayoutElement for DrawProbe {}
impl Rebuildable for DrawProbe {}

impl VisitorElement for DrawProbe {}

impl Element for DrawProbe {
    fn name(&self) -> &'static str {
        "DrawProbe"
    }
}

struct PaintStableProbe;

impl Drawable for PaintStableProbe {
    fn update(&self, _ctx: &BuildContext) {}
}

impl EventElement for PaintStableProbe {}
impl LayoutElement for PaintStableProbe {}
impl Rebuildable for PaintStableProbe {}

impl VisitorElement for PaintStableProbe {}

impl Element for PaintStableProbe {
    fn name(&self) -> &'static str {
        "PaintStableProbe"
    }
}

/// Records the space it is measured in, and answers with the width it was given.
struct ParentSizeProbe {
    seen: Rc<std::cell::RefCell<Vec<(f32, f32)>>>,
}

impl Drawable for ParentSizeProbe {
    fn update(&self, _ctx: &BuildContext) {}
}

impl EventElement for ParentSizeProbe {}
impl Rebuildable for ParentSizeProbe {}

impl LayoutElement for ParentSizeProbe {
    fn computed_size(&self, ctx: &BuildContext) -> ResolvedSize {
        self.seen
            .borrow_mut()
            .push((ctx.box_constraint.max_width, ctx.parent_size.width));
        ResolvedSize {
            width: ctx.box_constraint.max_width,
            height: 10.0,
        }
    }
}

impl VisitorElement for ParentSizeProbe {}

impl Element for ParentSizeProbe {
    fn name(&self) -> &'static str {
        "ParentSizeProbe"
    }
}

/// A child that sizes itself from its parent's size (a `Row` with an automatic
/// width does) must see the same parent whether it is measured or laid out. The
/// layout caches below it are keyed by the constraint alone, so a measurement
/// made with the constraint of the inside and the parent size of the outside is
/// served back to the layout that has the inside's parent size.
#[tokio::test]
async fn a_container_measures_an_unbounded_child_in_the_space_it_lays_it_out_in() {
    for measure in [
        |container: &dyn LayoutElement, ctx: &BuildContext| {
            container.computed_size(ctx);
        },
        |container: &dyn LayoutElement, ctx: &BuildContext| {
            container.content_size(ctx);
        },
    ] {
        let seen = Rc::new(std::cell::RefCell::new(Vec::new()));
        let mut container = RawContainer::new(ParentSizeProbe { seen: seen.clone() });
        container.padding = LayoutSpacing::all(10);
        let mut ctx = context();
        // A scroll view offers an unbounded height, which makes the container
        // measure its child; the width is the container's own 200 and the
        // parent it sits in is 640 wide.
        ctx.parent_size = ResolvedSize {
            width: 640.0,
            height: 800.0,
        };
        ctx.box_constraint = BoxConstraint {
            min_width: 0.0,
            min_height: 0.0,
            max_width: 200.0,
            max_height: f32::MAX,
        };

        measure(&container, &ctx);

        let seen = seen.borrow();
        assert!(!seen.is_empty(), "the child was never measured");
        for (constraint_width, parent_width) in seen.iter() {
            assert_eq!(*constraint_width, 180.0);
            assert_eq!(
                *parent_width, 180.0,
                "the child was measured against a parent {parent_width} wide, but it is laid \
                 out in one {constraint_width} wide"
            );
        }
    }
}

#[tokio::test]
async fn retained_container_paint_includes_its_decoration() {
    let (ctx, inner) = recording_context();
    let mut element = RawContainer::new(PaintStableProbe);
    element.width = Dimension::Px(80.0);
    element.height = Dimension::Px(40.0);
    element.box_decoration = BoxDecoration::new().background_color(Color::BLACK).border_radius(8.0);

    let commands = record_local_v2(&element, &ctx);

    assert!(
        commands
            .iter()
            .any(|command| matches!(command, aimer_cupid::draw_cmd::DrawCommand::FillRect { .. }))
    );
    assert!(
        inner.draw_list().commands().is_empty(),
        "the canvas itself is not painted"
    );
}

#[test]
fn containers_are_transparent_unless_they_occlude_scroll_and_never_cache_draw_bounds() {
    let child = DrawProbe {
        draws: Rc::new(Cell::new(0)),
    }
    .boxed();
    let mut container = RawContainer::new(child);

    assert_eq!(container.event_tree_role(), aimer_widget::EventTreeRole::Transparent);
    assert_eq!(container.event_tree_bounds(), None);

    container.box_decoration.update_color(Color::BLACK);
    assert_eq!(container.event_tree_role(), aimer_widget::EventTreeRole::IndexedTarget);
}

/// Counts every call that reaches the system allocator on this thread.
///
/// The count is what makes the migration's claim checkable: a widget hands
/// its fields to its element instead of copying them, so a warm rebuild of a
/// decorated tree must not reach the allocator at all.
struct RecordingAllocator;

aimer_tls::thread_local! {
    static ALLOCATIONS: Cell<usize> = const { Cell::new(0) };
}

// SAFETY: Every method forwards to `System` unchanged; the counter only
// observes the call.
unsafe impl GlobalAlloc for RecordingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        record();
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        unsafe { System.dealloc(pointer, layout) };
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        record();
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        record();
        unsafe { System.realloc(pointer, layout, new_size) }
    }
}

#[global_allocator]
static ALLOCATOR: RecordingAllocator = RecordingAllocator;

fn record() {
    let _ = ALLOCATIONS.try_with(|count| count.set(count.get() + 1));
}

fn allocations() -> usize {
    ALLOCATIONS.with(Cell::get)
}

fn context() -> BuildContext<'static> {
    let canvas = {
        let inner = Box::leak(Box::new(aimer_canvas::InnerCanvas::new()));
        aimer_canvas::FrameCanvas::new(inner)
    };
    BuildContext::new(
        canvas,
        ResolvedSize::default(),
        1.0,
        Default::default(),
        Default::default(),
        WindowHandle::headless(Default::default(), 1.0),
        tokio::runtime::Handle::current(),
    )
}

fn recording_context() -> (BuildContext<'static>, &'static aimer_canvas::InnerCanvas) {
    let inner = Box::leak(Box::new(aimer_canvas::InnerCanvas::new()));
    let ctx = BuildContext::new(
        aimer_canvas::FrameCanvas::new(inner),
        ResolvedSize {
            width: 200.0,
            height: 160.0,
        },
        1.0,
        Default::default(),
        Default::default(),
        WindowHandle::headless(Default::default(), 1.0),
        tokio::runtime::Handle::current(),
    );
    (ctx, inner)
}

/// Records `element`'s own retained list, as the frame loop does for a node.
fn record_local_v2(
    element: &impl Drawable,
    ctx: &BuildContext<'_>,
) -> std::sync::Arc<[aimer_cupid::draw_cmd::DrawCommand]> {
    let tree = aimer_cupid::draw_cmd::RenderTree::new();
    let root = tree
        .add_root(aimer_cupid::draw_cmd::Rect::new(0.0, 0.0, 400.0, 300.0))
        .unwrap();
    let node_context = tree.context(root).unwrap();
    ctx.with_local_v2_paint_context(node_context, |ctx| {
        assert!(element.can_paint(ctx));
        element.paint(ctx);
    });
    tree.draw_list_snapshot(root).unwrap().commands
}

#[tokio::test]
async fn margin_keeps_outline_and_border_inside_the_decorated_box() {
    let (mut ctx, inner) = recording_context();
    ctx.box_constraint = aimer_attribute::BoxConstraint {
        min_width: 0.0,
        min_height: 0.0,
        max_width: 200.0,
        max_height: 160.0,
    };
    let border = BorderSlice::new().style(BorderStyle::Solid).stroke(4.0);
    let outline = BorderSlice::new().style(BorderStyle::Solid).stroke(6.0);

    let element = Container::new()
        .margin(LayoutSpacing::all(30))
        .padding(LayoutSpacing::all(8))
        .box_decoration(
            BoxDecoration::new()
                .border(BoxBorder::all(border))
                .outline(BoxOutline::all(outline)),
        )
        .child(crate::ZeroSizedBox)
        .to_element(&ctx);

    assert_eq!(
        element.content_size(&ctx),
        ResolvedSize {
            width: 116.0,
            height: 76.0,
        }
    );
    element.update(&ctx);

    let commands = inner.draw_list();
    assert!(matches!(
        commands.commands().first(),
        Some(DrawCommand::PushTransform { .. })
    ));
    let margin_transform = commands.commands().get(1).and_then(|command| match command {
        DrawCommand::SetTransform { matrix } => Some(*matrix),
        _ => None,
    });
    assert_eq!(margin_transform.map(|matrix| matrix.cols[2]), Some([30.0, 30.0, 1.0]));

    // The decorated box is recorded in the node's own list, offset by the
    // margin, so the margin itself is never filled.
    let recorded = record_local_v2(&element, &ctx);
    let fill = recorded.iter().find_map(|command| match command {
        aimer_cupid::draw_cmd::DrawCommand::FillRect {
            rect,
            border_width,
            outline_width,
            ..
        } => Some((*rect, *border_width, *outline_width)),
        _ => None,
    });
    let (fill, border_width, outline_width) = fill.expect("the decorated container should record one fill rectangle");
    // The list is relative to the node, which starts at the outline's outer edge
    // (6 px outside the box), so the box lies margin plus outline inside it.
    assert_eq!(
        (fill.x, fill.y),
        (36.0, 36.0),
        "the box starts after the margin and the outline's reach"
    );
    assert_eq!((fill.width, fill.height), (140.0, 100.0));
    assert_eq!(border_width, [4.0; 4]);
    assert_eq!(outline_width, [6.0; 4]);

    let transforms = commands
        .commands()
        .iter()
        .filter_map(|command| match command {
            DrawCommand::SetTransform { matrix } => Some(matrix.cols[2]),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(transforms, vec![[30.0, 30.0, 1.0], [42.0, 42.0, 1.0]]);
}

/// A decoration owning a shadow list, the field this migration is about.
fn shadowed() -> BoxDecoration {
    BoxDecoration {
        box_shadow: vec![BoxShadow::default(), BoxShadow::default()],
        ..BoxDecoration::default()
    }
}

/// A 100x60 container with `decoration`, plus the radii it reports for its
/// child's clip and whether it can paint locally.
fn rounded_child_clip(decoration: BoxDecoration, scale: f32) -> (bool, [f32; 4]) {
    let (mut ctx, _inner) = recording_context();
    ctx.device_scale = scale;
    ctx.box_constraint = aimer_attribute::BoxConstraint {
        min_width: 0.0,
        min_height: 0.0,
        max_width: 400.0,
        max_height: 300.0,
    };
    let element = Container::new()
        .width(Dimension::Px(100.0))
        .height(Dimension::Px(60.0))
        .box_decoration(decoration)
        .child(crate::ZeroSizedBox)
        .to_element(&ctx);
    // The render tree walker asks the inner node, not the `AnyElement`
    // wrapper, which does not forward `can_paint`.
    let node: &dyn Element = element.as_ref();
    let mut child = None;
    node.visit_children(&mut |element| child = Some(element));
    let child = child.expect("the container exposes its child");
    (node.can_paint(&ctx), node.child_clip_radius(&ctx, child))
}

#[tokio::test]
async fn a_rounded_container_paints_locally_and_rounds_its_childs_clip() {
    let (local, radii) = rounded_child_clip(BoxDecoration::new().border_radius(12), 1.0);
    assert!(local, "a border radius must not force the legacy path");
    assert_eq!(radii, [12.0; 4]);
}

#[tokio::test]
async fn a_square_container_reports_a_square_child_clip() {
    let (local, radii) = rounded_child_clip(BoxDecoration::new(), 1.0);
    assert!(local);
    assert_eq!(radii, [0.0; 4]);
}

#[tokio::test]
async fn the_child_clip_radius_shrinks_by_the_border_like_the_live_path() {
    let border = BorderSlice::new().style(BorderStyle::Solid).stroke(4.0);
    let decoration = BoxDecoration::new().border(BoxBorder::all(border)).border_radius(12);
    let (local, radii) = rounded_child_clip(decoration, 1.0);
    assert!(local);
    assert_eq!(radii, [8.0; 4]);
}

#[tokio::test]
async fn a_radius_smaller_than_the_border_clamps_the_child_clip_to_square() {
    let border = BorderSlice::new().style(BorderStyle::Solid).stroke(4.0);
    let decoration = BoxDecoration::new().border(BoxBorder::all(border)).border_radius(3);
    let (_, radii) = rounded_child_clip(decoration, 1.0);
    assert_eq!(radii, [0.0; 4]);
}

#[tokio::test]
async fn the_child_clip_radius_is_reported_in_logical_pixels_at_any_scale() {
    let border = BorderSlice::new().style(BorderStyle::Solid).stroke(4.0);
    let decoration = BoxDecoration::new().border(BoxBorder::all(border)).border_radius(12);
    let (_, radii) = rounded_child_clip(decoration, 2.0);
    assert_eq!(radii, [8.0; 4]);
}

/// A container with `decoration` whose parent leaves both axes unbounded in
/// the given way, plus what its v2 geometry reports for its child.
struct UnboundedProbe {
    can_paint: bool,
    clip: Option<aimer_cupid::draw_cmd::Rect>,
    child_max: Option<(f32, f32)>,
    outsets: Option<[f32; 4]>,
}

fn unbounded_container(max_width: f32, max_height: f32) -> UnboundedProbe {
    let (mut ctx, _inner) = recording_context();
    ctx.box_constraint = aimer_attribute::BoxConstraint {
        min_width: 0.0,
        min_height: 0.0,
        max_width,
        max_height,
    };
    let element = Container::new()
        .box_decoration(BoxDecoration::new().background_color(Color::BLUE))
        .child(crate::ZeroSizedBox)
        .to_element(&ctx);
    let node: &dyn Element = element.as_ref();
    let mut child = None;
    node.visit_children(&mut |element| child = Some(element));
    let child = child.expect("the container exposes its child");
    UnboundedProbe {
        can_paint: node.can_paint(&ctx),
        clip: node.child_geometry(&ctx, child).and_then(|(_, clip)| clip),
        child_max: node
            .child_context(&ctx, child)
            .map(|ctx| (ctx.box_constraint.max_width, ctx.box_constraint.max_height)),
        outsets: node.paint_outsets(&ctx),
    }
}

#[tokio::test]
async fn an_auto_height_container_in_a_scroll_view_paints_locally() {
    // A scrollable offers an unbounded height as `f32::MAX`.
    let probe = unbounded_container(400.0, f32::MAX);
    assert!(probe.can_paint, "an unbounded axis must not force the legacy path");

    // The render tree gets finite, sane rectangles: `f32::MAX` doubles to
    // infinity when scaled to device pixels.
    let clip = probe.clip.expect("the child is clipped");
    assert!(clip.width.is_finite() && clip.height.is_finite());
    assert!(clip.height <= LOCAL_V2_CONTAINER_EXTENT_LIMIT, "{clip:?}");
    assert!(
        probe
            .outsets
            .is_some_and(|outsets| outsets.iter().all(|v| v.is_finite()))
    );
}

#[tokio::test]
async fn the_child_still_sees_an_unbounded_axis_as_unbounded() {
    // Clamping the *render tree's* rectangles must not change layout: a
    // child sizes itself to its content only while its constraint stays
    // above the unbounded threshold.
    let probe = unbounded_container(400.0, f32::MAX);
    let (_, max_height) = probe.child_max.expect("child context");
    assert!(
        max_height > LOCAL_V2_CONTAINER_EXTENT_LIMIT,
        "child max height was clamped to {max_height}"
    );
}

#[tokio::test]
async fn an_auto_width_container_under_an_unbounded_width_paints_locally() {
    // Row-like parents offer a quarter of `f32::MAX` per child.
    let probe = unbounded_container(f32::MAX / 4.0, 120.0);
    assert!(probe.can_paint);
    let clip = probe.clip.expect("the child is clipped");
    assert!(clip.width.is_finite() && clip.width <= LOCAL_V2_CONTAINER_EXTENT_LIMIT);
    let (max_width, _) = probe.child_max.expect("child context");
    assert!(max_width > LOCAL_V2_CONTAINER_EXTENT_LIMIT);
}

fn fit_probe(fit: bool, max_width: f32, max_height: f32) -> (ResolvedSize, ResolvedSize) {
    let mut ctx = context();
    ctx.box_constraint = BoxConstraint {
        min_width: 0.0,
        min_height: 0.0,
        max_width,
        max_height,
    };
    let mut container = Container::new()
        .padding(LayoutSpacing::all(5))
        .margin(LayoutSpacing::all(2));
    if fit {
        container = container.fit_content();
    }
    let element = container.child(SizedBox::new().width(30).height(20)).to_element(&ctx);
    (element.computed_size(&ctx), element.content_size(&ctx))
}

#[tokio::test]
async fn an_auto_container_fills_a_bounded_constraint_unless_it_fits_its_content() {
    let (filled, _) = fit_probe(false, 200.0, 100.0);
    assert_eq!((filled.width, filled.height), (200.0, 100.0));

    // 30 x 20 child + 5 padding and 2 margin on every side.
    let (fitted, content) = fit_probe(true, 200.0, 100.0);
    assert_eq!((fitted.width, fitted.height), (44.0, 34.0));
    assert_eq!((content.width, content.height), (30.0, 20.0));
}

/// What a decorated container fills when it is given `max_width` x `max_height`:
/// the box its background is painted into, and the node-relative origin of it.
fn painted_fill(fit: bool, max_width: f32, max_height: f32) -> (f32, f32, f32, f32) {
    let (mut ctx, _inner) = recording_context();
    ctx.box_constraint = BoxConstraint {
        min_width: 0.0,
        min_height: 0.0,
        max_width,
        max_height,
    };
    let mut container = Container::new()
        .padding(LayoutSpacing::all(5))
        .margin(LayoutSpacing::all(2))
        .box_decoration(BoxDecoration::new().background_color(Color::BLUE));
    if fit {
        container = container.fit_content();
    }
    let element = container.child(SizedBox::new().width(30).height(20)).to_element(&ctx);
    let fill = record_local_v2(&element, &ctx)
        .iter()
        .find_map(|command| match command {
            aimer_cupid::draw_cmd::DrawCommand::FillRect { rect, .. } => Some(*rect),
            _ => None,
        })
        .expect("a decorated container records one fill rectangle");
    (fill.x, fill.y, fill.width, fill.height)
}

/// The box a fitted container paints is the box it measured and answers
/// pointer events in. Painting the whole constraint instead left the visible
/// button larger than the area that reacts to it whenever the slot it was
/// given was roomier than its content.
#[tokio::test]
async fn a_fitted_container_paints_the_box_it_hugs() {
    // Filling is unchanged: the margin is outside the box, the rest is filled.
    assert_eq!(painted_fill(false, 200.0, 100.0), (2.0, 2.0, 196.0, 96.0));

    // 30 x 20 child + 5 padding on every side, in a slot far larger than that.
    assert_eq!(painted_fill(true, 200.0, 100.0), (2.0, 2.0, 40.0, 30.0));
}

#[tokio::test]
async fn a_fitted_container_never_outgrows_its_constraint() {
    let (fitted, _) = fit_probe(true, 30.0, 20.0);
    assert_eq!((fitted.width, fitted.height), (30.0, 20.0));
}

#[tokio::test]
async fn a_fitted_container_falls_back_when_the_child_reports_no_extent() {
    for (max_width, max_height, expected) in [
        // A row offers an unbounded width and a bounded height.
        (f32::MAX / 4.0, 100.0, (200.0 + 14.0, 60.0 + 14.0)),
        (400.0, 300.0, (200.0 + 14.0, 60.0 + 14.0)),
        // The fallback is still capped by what the constraint allows.
        (100.0, 40.0, (100.0, 40.0)),
    ] {
        let mut ctx = context();
        ctx.box_constraint = BoxConstraint {
            min_width: 0.0,
            min_height: 0.0,
            max_width,
            max_height,
        };
        let element = Container::new()
            .padding(LayoutSpacing::all(5))
            .margin(LayoutSpacing::all(2))
            .fit_content()
            .child(SizedBox::new())
            .to_element(&ctx);
        let size = element.computed_size(&ctx);
        assert_eq!((size.width, size.height), expected, "{max_width} x {max_height}");
    }
}

/// A button's label usually sits in an automatic container of its own for
/// padding. That inner container fills whatever it is offered, so the fitted
/// one has to measure it without a bound or it would hug nothing.
#[tokio::test]
async fn a_fitted_container_hugs_an_automatic_container_child() {
    let mut ctx = context();
    ctx.box_constraint = BoxConstraint {
        min_width: 0.0,
        min_height: 0.0,
        max_width: 400.0,
        max_height: 300.0,
    };
    let element = Container::new()
        .fit_content()
        .child(
            Container::new()
                .padding(LayoutSpacing::new().left(24).right(24).top(12).bottom(12))
                .child(SizedBox::new().width(50).height(10)),
        )
        .to_element(&ctx);
    let size = element.computed_size(&ctx);
    assert_eq!((size.width, size.height), (98.0, 34.0));
    let content = element.content_size(&ctx);
    assert_eq!((content.width, content.height), (98.0, 34.0));

    // Content wider than the room is capped, and is measured against that room.
    ctx.box_constraint.max_width = 60.0;
    let size = element.computed_size(&ctx);
    assert_eq!((size.width, size.height), (60.0, 34.0));
}

#[tokio::test]
async fn a_fitted_container_keeps_an_explicit_size_and_hugs_the_other_axis() {
    let mut ctx = context();
    ctx.box_constraint = BoxConstraint {
        min_width: 0.0,
        min_height: 0.0,
        max_width: 200.0,
        max_height: 100.0,
    };
    let element = Container::new()
        .width(120)
        .fit_content()
        .child(SizedBox::new().width(30).height(20))
        .to_element(&ctx);
    let size = element.computed_size(&ctx);
    assert_eq!((size.width, size.height), (120.0, 20.0));
}

#[tokio::test]
async fn a_bounded_container_is_unchanged_by_the_unbounded_handling() {
    let probe = unbounded_container(400.0, 300.0);
    assert!(probe.can_paint);
    let clip = probe.clip.expect("the child is clipped");
    assert_eq!((clip.width, clip.height), (400.0, 300.0));
    assert_eq!(probe.child_max, Some((400.0, 300.0)));
}

#[tokio::test]
async fn offscreen_container_skips_unknown_child_draw_but_keeps_traversal_views() {
    let draws = Rc::new(Cell::new(0));
    let container = RawContainer::new(DrawProbe { draws: draws.clone() });
    let mut ctx = context();
    ctx.parent_size = ResolvedSize {
        width: 100.0,
        height: 100.0,
    };
    ctx.box_constraint = aimer_attribute::BoxConstraint {
        min_width: 0.0,
        min_height: 0.0,
        max_width: 100.0,
        max_height: 100.0,
    };
    ctx.set_visible_rect(Some((0.0, 101.0, 100.0, 20.0)));

    container.update(&ctx);

    assert_eq!(
        draws.get(),
        0,
        "a clipped container must not dynamically dispatch an offscreen child"
    );

    let mut structural = 0;
    container.structural_children(&mut |_| structural += 1);
    assert_eq!(structural, 1);

    let mut events = 0;
    container.event_children(&mut |_| events += 1);
    assert_eq!(events, 1);

    let mut hit_test = 0;
    container.hit_test_children(&mut |_| hit_test += 1);
    assert_eq!(hit_test, 1);

    ctx.set_visible_rect(Some((0.0, 0.0, 100.0, 100.0)));
    container.update(&ctx);
    assert_eq!(
        draws.get(),
        1,
        "an unknown-bounds child remains drawable when its clipping parent is visible"
    );
}

#[test]
fn the_counter_counts() {
    let before = allocations();
    let allocated = vec![0u8; 64];

    assert!(
        allocations() > before,
        "a test asserting zero allocations is worthless if nothing is counted"
    );
    drop(allocated);
}

#[tokio::test]
async fn converting_a_decorated_container_adds_no_allocation() {
    let ctx = context();
    let memory = aimer_rubick::UiMemory::new(2 * 1024 * 1024);
    let allocator = memory.allocator();

    allocator.scope(|| {
        // App builds use the UI heap, including Rubick's provenance header.
        // Warm its storage before measuring the steady-state conversion.
        for _ in 0..4 {
            drop(
                Container::new()
                    .box_decoration(shadowed())
                    .child(SizedBox::new())
                    .to_element(&ctx),
            );
        }

        let before_decoration = allocations();
        let decoration = shadowed();
        let describing = allocations() - before_decoration;

        let committed_before_build = memory.committed_bytes();
        let before_build = allocations();
        drop(
            Container::new()
                .box_decoration(decoration)
                .child(SizedBox::new())
                .to_element(&ctx),
        );
        let building = allocations() - before_build;
        assert_eq!(memory.committed_bytes(), committed_before_build);

        assert_eq!(
            describing, 1,
            "the shadow list is the one allocation a decorated container costs, \
             and it is paid when the decoration is described"
        );
        assert_eq!(
            building, 0,
            "the conversion must hand the shadow list to the element rather than \
             copy it, and must reuse the UI heap: a warm build of a decorated \
             container reaches the global allocator zero times"
        );
    });
}

/// Keep the container payload within its 512-byte size budget. Rubick's
/// provenance header is additional storage; the app-owned UI heap serves
/// the combined allocation, as checked by the conversion test above.
///
/// The element is dominated by its [`BoxDecoration`], which is dominated by
/// its eight border and outline colors. That is why a color is stored as one
/// packed word: with a color wide enough to carry HSLA components this
/// element measured 576 bytes and spilled out of the pool.
#[test]
fn a_container_element_stays_within_its_size_budget() {
    eprintln!("Container Size : {}", size_of::<Container>());
    eprintln!("Container element size: {}", size_of::<RawContainer<AnyElement>>());

    assert!(
        size_of::<RawContainer<AnyElement>>() <= 512,
        "a container element grew past its payload size budget: {} bytes",
        size_of::<RawContainer<AnyElement>>()
    );
}

/// The element is stored behind a 16-byte provenance header, and its node adds
/// an 8-byte identity, so a payload this size is what keeps an ordinary
/// container inside the pool's largest class instead of the global allocator.
#[test]
fn a_container_node_with_its_header_fits_the_largest_pool_class() {
    const POOL_LARGEST_CLASS: usize = 512;
    const HEAP_HEADER: usize = 16;
    const NODE_IDENTITY: usize = 8;
    let block = HEAP_HEADER + NODE_IDENTITY + size_of::<RawContainer<AnyElement>>();
    assert!(
        block <= POOL_LARGEST_CLASS,
        "a container block is {block} bytes and spills out of the pool"
    );
}

struct CustomDecoration {
    insets: [f32; 4],
    clip: Option<[f32; 4]>,
    revision: Rc<Cell<u64>>,
}

impl Decoration for CustomDecoration {
    fn paint(&self, canvas: &aimer_canvas::Canvas, origin: Vec2d, size: ResolvedSize, _scale: f32) {
        let color = if self.revision.get() == 0 {
            Color::RED
        } else {
            Color::BLUE
        };
        canvas.fill_color_rect(origin, size, color);
    }

    fn content_insets(&self, _size: ResolvedSize, _scale: f32) -> [f32; 4] {
        self.insets
    }

    fn child_clip_radius(&self, _size: ResolvedSize, _scale: f32) -> Option<[f32; 4]> {
        self.clip
    }

    fn revision(&self) -> u64 {
        self.revision.get()
    }
}

#[tokio::test]
async fn custom_decoration_geometry_is_applied_in_logical_pixels_through_trait_objects() {
    use aimer_cupid::draw_cmd::Rect;
    let (mut ctx, _) = recording_context();
    ctx.device_scale = 2.0;
    let decoration: Rc<dyn Decoration> = Rc::new(CustomDecoration {
        insets: [2.0, 4.0, 6.0, 8.0],
        clip: Some([5.0, 6.0, 7.0, 8.0]),
        revision: Rc::new(Cell::new(0)),
    });
    let element = Container::new()
        .decoration(decoration)
        .width(80)
        .height(40)
        .margin(LayoutSpacing::all(5))
        .padding(LayoutSpacing::all(3))
        .child(SizedBox::new().width(24).height(12))
        .to_element(&ctx);
    assert_eq!(
        element.computed_size(&ctx),
        ResolvedSize {
            width: 90.0,
            height: 50.0
        }
    );
    assert_eq!(
        element.content_size(&ctx),
        ResolvedSize {
            width: 66.0,
            height: 22.0
        }
    );
    element.visit_children(&mut |child| {
        assert_eq!(element.child_clip_radius(&ctx, child), [5.0, 6.0, 7.0, 8.0]);
        let (bounds, clip) = element.child_geometry(&ctx, child).unwrap();
        assert_eq!(bounds, Rect::new(10.0, 12.0, 24.0, 12.0));
        assert_eq!(clip, Some(Rect::new(-3.0, -3.0, 72.0, 28.0)));
    });
}

#[tokio::test]
async fn custom_decoration_revisions_refresh_paint_and_invalid_insets_are_sanitized() {
    let (ctx, _) = recording_context();
    let revision = Rc::new(Cell::new(0));
    let decoration: Box<dyn Decoration> = Box::new(CustomDecoration {
        insets: [f32::NAN, -1.0, f32::INFINITY, 3.0],
        clip: None,
        revision: revision.clone(),
    });
    let element = Container::new()
        .decoration(decoration)
        .width(80)
        .height(40)
        .child(SizedBox::new())
        .to_element(&ctx);
    assert_eq!(
        element.content_size(&ctx),
        ResolvedSize {
            width: 80.0,
            height: 37.0
        }
    );
    element.visit_children(&mut |child| {
        assert_eq!(element.child_geometry(&ctx, child).unwrap().1, None);
    });
    record_local_v2(&element, &ctx);
    assert!(!element.paint_needs_recording(&ctx));
    for next in [1, 1 << 32, u64::MAX, 0] {
        revision.set(next);
        assert!(element.paint_needs_recording(&ctx));
        let commands = record_local_v2(&element, &ctx);
        let expected = if next == 0 { (255, 0) } else { (0, 255) };
        assert!(
            matches!(commands.as_ref(), [aimer_cupid::draw_cmd::DrawCommand::FillRect { color, .. }]
            if (color.r, color.b) == expected)
        );
        assert!(!element.paint_needs_recording(&ctx));
    }
}

#[tokio::test]
async fn decoration_method_preserves_box_borders_clipping_and_fallback_color() {
    let (mut ctx, _) = recording_context();
    ctx.device_scale = 2.0;
    let element = Container::new()
        .width(80)
        .height(40)
        .color(Color::BLUE)
        .decoration(
            BoxDecoration::new()
                .border_radius(12)
                .border(BoxBorder::all(BorderSlice::new().style(BorderStyle::Solid).stroke(4))),
        )
        .child(SizedBox::new())
        .to_element(&ctx);
    assert_eq!(
        element.content_size(&ctx),
        ResolvedSize {
            width: 72.0,
            height: 32.0
        }
    );
    element.visit_children(&mut |child| {
        assert_eq!(element.child_clip_radius(&ctx, child), [8.0; 4]);
    });
    let commands = record_local_v2(&element, &ctx);
    assert!(
        matches!(commands.as_ref(), [aimer_cupid::draw_cmd::DrawCommand::FillRect {
        color, border_radius, border_width, ..
    }] if color.b == 255 && color.a == 255 && *border_radius == [12.0; 4] && *border_width == [4.0; 4])
    );
    assert_eq!(element.event_tree_role(), EventTreeRole::IndexedTarget);
}

#[tokio::test]
async fn generic_decoration_conversion_and_retained_checks_allocate_nothing_after_warmup() {
    use aimer_decoration::Magnification;
    let (ctx, _) = recording_context();
    for _ in 0..4 {
        drop(
            Container::new()
                .decoration(Magnification::new())
                .width(80)
                .height(40)
                .child(SizedBox::new())
                .to_element(&ctx),
        );
    }
    let before = allocations();
    let element = Container::new()
        .decoration(Magnification::new())
        .width(80)
        .height(40)
        .child(SizedBox::new())
        .to_element(&ctx);
    let building = allocations() - before;
    assert_eq!(
        building, 0,
        "concrete decorations must remain in pooled element storage"
    );
    record_local_v2(&element, &ctx);
    let before = allocations();
    let unchanged = (0..1_024).all(|_| !element.paint_needs_recording(&ctx));
    let checking = allocations() - before;
    assert!(unchanged);
    assert_eq!(checking, 0);
}

/// The two clamps are spelled as comparisons for debug-build speed; they must
/// keep returning what `is_finite` plus `max(0.0)` returned, including for the
/// values a bad constraint can produce.
#[test]
fn geometry_clamps_match_the_float_methods_they_replace() {
    let samples = [
        0.0,
        -0.0,
        1.0,
        -1.0,
        0.5,
        f32::MAX,
        f32::MIN,
        f32::MIN_POSITIVE,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::NAN,
    ];
    for value in samples {
        let finite = if value.is_finite() { value.max(0.0) } else { 0.0 };
        assert_eq!(finite_nonnegative(value), finite, "finite_nonnegative({value})");
        assert_eq!(at_least_zero(value), value.max(0.0), "at_least_zero({value})");
    }
}

/// What the render-tree sync asks of a container for its one child, taken as
/// three separate hooks. A debug build pays for the geometry behind each of them.
fn separate_child_inputs(
    node: &dyn Element,
    ctx: &BuildContext<'static>,
    child: &dyn Element,
) -> (
    BuildContext<'static>,
    Option<(aimer_cupid::draw_cmd::Rect, Option<aimer_cupid::draw_cmd::Rect>)>,
    [f32; 4],
) {
    let context = node
        .child_context_at(ctx, child, 0)
        .expect("the container places its child");
    let geometry = node.child_geometry_at(ctx, child, 0);
    let radius = if geometry.is_some() {
        node.child_clip_radius(ctx, child)
    } else {
        [0.0; 4]
    };
    (context, geometry, radius)
}

/// The sync computes a container's geometry once and takes the child's context,
/// bounds, clip and clip radius from it, instead of four times through four hooks;
/// the answers must not move.
#[tokio::test]
async fn one_pass_places_the_child_as_the_separate_hooks_do() {
    let border = BorderSlice::new().style(BorderStyle::Solid).stroke(3.0);
    for scale in [1.0, 2.0, 3.0] {
        for (max_width, max_height) in [(400.0, 300.0), (120.0, 40.0), (400.0, f32::MAX)] {
            for rounded in [false, true] {
                let (mut ctx, _inner) = recording_context();
                ctx.device_scale = scale;
                ctx.box_constraint = aimer_attribute::BoxConstraint {
                    min_width: 0.0,
                    min_height: 0.0,
                    max_width,
                    max_height,
                };
                let mut decoration = BoxDecoration::new().background_color(Color::BLUE);
                if rounded {
                    decoration = decoration.border(BoxBorder::all(border)).border_radius(12);
                }
                let element = Container::new()
                    .padding(LayoutSpacing::all(5))
                    .margin(LayoutSpacing::all(7))
                    .box_decoration(decoration)
                    .child(crate::ZeroSizedBox)
                    .to_element(&ctx);
                let node: &dyn Element = element.as_ref();
                let mut child = None;
                node.visit_children(&mut |element| child = Some(element));
                let child = child.expect("the container exposes its child");

                let (want_ctx, want_geometry, want_radius) = separate_child_inputs(node, &ctx, child);
                reset_geometry_passes();
                let placement = node
                    .child_placement_at(&ctx, child, 0)
                    .expect("a container places its own child in one pass");

                assert_eq!(geometry_passes(), 1, "scale {scale}, {max_width}x{max_height}");
                assert_eq!(
                    placement.geometry, want_geometry,
                    "scale {scale}, {max_width}x{max_height}"
                );
                assert_eq!(
                    placement.clip_radius, want_radius,
                    "scale {scale}, {max_width}x{max_height}"
                );
                assert_eq!(placement.context.box_constraint, want_ctx.box_constraint);
                assert_eq!(placement.context.parent_size, want_ctx.parent_size);
                assert_eq!(placement.context.paint_background(), want_ctx.paint_background());
                assert_eq!(placement.context.visible_rect(), want_ctx.visible_rect());
            }
        }
    }
}

/// Anything but the container's own child is not placed by it.
#[tokio::test]
async fn a_container_places_nothing_but_its_own_child() {
    let (ctx, _inner) = recording_context();
    let element = Container::new().child(crate::ZeroSizedBox).to_element(&ctx);
    let other = crate::ZeroSizedBox.to_element(&ctx);
    let node: &dyn Element = element.as_ref();

    assert!(node.child_placement_at(&ctx, other.as_ref(), 0).is_none());
}

#[cfg(debug_assertions)]
#[tokio::test]
async fn a_container_says_its_size_spacing_and_decoration() {
    let element = Container::new()
        .width(120)
        .height(40)
        .padding(LayoutSpacing::all(4))
        .decoration(
            aimer_decoration::BoxDecoration::new()
                .background_color(aimer_color::prelude::Color::Rgb(1, 2, 3))
                .border_radius(6),
        )
        .child(SizedBox::new())
        .to_element(&context());
    let said: Vec<(String, String)> = aimer_widget::inspect::collect_inspect_tree(&*element, &mut |_, _| None)
        .nodes
        .into_iter()
        .flat_map(|node| node.properties)
        .collect();
    let said: Vec<(&str, &str)> = said
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_str()))
        .filter(|(name, _)| *name != "source")
        .collect();
    assert_eq!(
        said,
        [
            ("width", "120px"),
            ("height", "40px"),
            ("padding", "4px"),
            ("background", "#010203"),
            ("radius", "6px")
        ]
    );
}

#[cfg(debug_assertions)]
fn source(element: &aimer_widget::AnyElement) -> Option<String> {
    let mut properties = aimer_widget::InspectProperties::default();
    element.inspect(&mut properties);
    properties
        .entries()
        .iter()
        .find(|(name, _)| name == "source")
        .map(|(_, place)| place.clone())
}

#[cfg(debug_assertions)]
#[tokio::test]
async fn a_container_says_where_it_was_created() {
    let (container, line) = (Container::new(), line!());

    let element = container
        .width(120)
        .box_decoration(aimer_decoration::BoxDecoration::new())
        .color(aimer_color::prelude::Color::Rgb(1, 2, 3))
        .child(SizedBox::new())
        .to_element(&context());

    assert_eq!(source(&element), Some(format!("{}:{line}", file!())));
}

/// A child with a clip of its own, in its own pixels, that records what it is given.
struct ClippedProbe {
    clip: Option<Rect>,
    seen: Rc<RefCell<Vec<aimer_attribute::BoxConstraint>>>,
}

impl Drawable for ClippedProbe {
    fn update(&self, ctx: &BuildContext) {
        self.seen.borrow_mut().push(ctx.box_constraint);
    }

    fn sync_paint_geometry(&self, ctx: &BuildContext) {
        self.seen.borrow_mut().push(ctx.box_constraint);
    }

    fn retained_clip(&self, _ctx: &BuildContext) -> Option<Rect> {
        self.clip
    }
}

impl EventElement for ClippedProbe {}
impl Rebuildable for ClippedProbe {}
impl VisitorElement for ClippedProbe {}

impl LayoutElement for ClippedProbe {
    fn computed_size(&self, ctx: &BuildContext) -> ResolvedSize {
        self.seen.borrow_mut().push(ctx.box_constraint);
        ResolvedSize {
            width: 10.0,
            height: 10.0,
        }
    }
}

impl Element for ClippedProbe {
    fn name(&self) -> &'static str {
        "ClippedProbe"
    }
}

/// The child as the container itself gives it, which is the one it knows again.
fn only_child(container: &dyn Element) -> &dyn Element {
    let mut child = None;
    container.visit_children(&mut |element| child = Some(element));
    child.expect("the container exposes its child")
}

/// The radii a 100x60 container rounded by 12 reports for a child that starts `padding` in and has `clip`, asked in both ways.
fn narrowed_clip(padding: f32, clip: Option<Rect>) -> [f32; 4] {
    let (mut ctx, _inner) = recording_context();
    ctx.box_constraint = aimer_attribute::BoxConstraint {
        min_width: 0.0,
        min_height: 0.0,
        max_width: 400.0,
        max_height: 300.0,
    };
    let mut container = RawContainer::new(ClippedProbe {
        clip,
        seen: Rc::default(),
    });
    container.width = Dimension::Px(100.0);
    container.height = Dimension::Px(60.0);
    container.padding = LayoutSpacing::all(padding);
    container.box_decoration = BoxDecoration::new().border_radius(12);
    let radii = container.child_clip_radius(&ctx, only_child(&container));
    let placed = container
        .child_placement_at(&ctx, only_child(&container), 0)
        .expect("the container places its child");
    assert_eq!(placed.clip_radius, radii, "the two ways to ask agree");
    radii
}

#[tokio::test]
async fn a_clip_inside_the_corners_is_not_rounded_by_them() {
    // The content box of a padded card, well inside of its corners.
    assert_eq!(narrowed_clip(16.0, Some(Rect::new(0.0, 0.0, 68.0, 28.0))), [0.0; 4]);
    // Four pixels in from both sides, the corner of the content is still within the arc.
    assert_eq!(narrowed_clip(4.0, Some(Rect::new(0.0, 0.0, 92.0, 52.0))), [0.0; 4]);
}

#[tokio::test]
async fn a_clip_keeps_the_corners_that_it_shares_with_the_container() {
    let all = [12.0; 4];
    assert_eq!(narrowed_clip(0.0, None), all);
    assert_eq!(narrowed_clip(0.0, Some(Rect::new(0.0, 0.0, 100.0, 60.0))), all);
    assert_eq!(
        narrowed_clip(0.0, Some(Rect::new(-50.0, -50.0, 500.0, 500.0))),
        all,
        "one that is larger takes nothing"
    );
    // The upper half: its lower corners are in the middle of the sides.
    assert_eq!(
        narrowed_clip(0.0, Some(Rect::new(0.0, 0.0, 100.0, 30.0))),
        [12.0, 12.0, 0.0, 0.0]
    );
    // The right half.
    assert_eq!(
        narrowed_clip(0.0, Some(Rect::new(50.0, 0.0, 50.0, 60.0))),
        [0.0, 12.0, 12.0, 0.0]
    );
}

#[tokio::test]
async fn a_corner_that_is_cut_a_little_is_rounded_less() {
    let radii = narrowed_clip(1.0, Some(Rect::new(0.0, 0.0, 98.0, 58.0)));
    // What the arc cuts from the corner along its diagonal: 12·(√2 − 1) from the corner of the box, less √2.
    let left = 12.0 - 2.0f32.sqrt() / (2.0f32.sqrt() - 1.0);
    assert!(
        radii.iter().all(|radius| (radius - left).abs() < 1e-3),
        "{radii:?} is not {left}"
    );
}

/// What is taken from the most a child may have is taken from the least too.
#[tokio::test]
async fn a_padded_container_takes_its_insets_off_the_least_as_off_the_most() {
    let (mut ctx, _inner) = recording_context();
    // A cell of a grid that is stretched.
    ctx.box_constraint = aimer_attribute::BoxConstraint {
        min_width: 312.0,
        min_height: 100.0,
        max_width: 312.0,
        max_height: 100.0,
    };
    let seen: Rc<RefCell<Vec<aimer_attribute::BoxConstraint>>> = Rc::default();
    let border = BorderSlice::new().style(BorderStyle::Solid).stroke(2.0);
    let probe = || ClippedProbe {
        clip: None,
        seen: seen.clone(),
    };
    let mut container = RawContainer::new(probe());
    container.margin = LayoutSpacing::all(3.0);
    container.padding = LayoutSpacing::all(16.0);
    container.box_decoration = BoxDecoration::new().border(BoxBorder::all(border));

    let child = container
        .child_context(&ctx, only_child(&container))
        .expect("the container places its child")
        .box_constraint;
    container.update(&ctx);
    container.sync_paint_geometry(&ctx);
    let inside = 2.0 * (3.0 + 16.0 + 2.0);
    let expected = (312.0 - inside, 100.0 - inside);
    assert!(seen.borrow().len() >= 2, "drawn and placed");
    for constraint in seen.borrow().iter().chain([&child]) {
        assert_eq!((constraint.min_width, constraint.min_height), expected);
        assert_eq!((constraint.max_width, constraint.max_height), expected);
    }

    // A container that is smaller than the least leaves its child no more than it has.
    seen.borrow_mut().clear();
    let mut small = RawContainer::new(probe());
    small.width = Dimension::Px(50.0);
    small.height = Dimension::Px(40.0);
    let child = small
        .child_context(&ctx, only_child(&small))
        .expect("the container places its child")
        .box_constraint;
    assert_eq!((child.min_width, child.max_width), (50.0, 50.0));
    assert_eq!((child.min_height, child.max_height), (40.0, 40.0));

    // Nor is there anything below nothing, for one that hugs its child and measures it.
    ctx.box_constraint = aimer_attribute::BoxConstraint {
        min_width: 10.0,
        min_height: 0.0,
        max_width: 300.0,
        max_height: f32::MAX,
    };
    let mut hugging = RawContainer::new(probe());
    hugging.padding = LayoutSpacing::all(16.0);
    hugging.computed_size(&ctx);
    let measured = *seen.borrow().last().expect("the child is measured");
    assert_eq!((measured.min_width, measured.min_height), (0.0, 0.0));
}
