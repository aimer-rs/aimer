use aimer_widget::CreatedAt;
use std::hash::Hash;

use aimer_attribute::dimension::Dimension;
use aimer_attribute::position::Vec2d;
use aimer_attribute::size::{ResolvedSize, Size};
use aimer_attribute::{BoxConstraint, DimensionRange};
use aimer_macro::Rebuildable;
use aimer_widget::base::BuildContext;
use aimer_widget::{
    AnyElement, AnyWidget, ContentHash, ContentHasher, Drawable, Element, EventElement, EventTreeRole,
    InteractionBounds, LayoutElement, RequiredChild, VisitorElement, Widget,
};

use super::sized_box::with_child_reach;

/// Limits above this are the "no bound" sentinel (`f32::MAX`), not a size.
const LARGEST_LIMIT: f32 = 1_000_000.0;

/// Keeps one child within a smallest and largest size.
///
/// Each limit is a [`Dimension`]: logical pixels, a percentage of what the
/// parent allows at most, or `Auto` for no limit. Where the parent sets no
/// maximum, as along the axis a list scrolls, a percentage limits nothing.
///
/// A `Row` or `Column` measures its children with no maximum along its own
/// direction, so a percentage of a row's width, or of a column's height, limits
/// nothing there either.
///
/// Limits only ever narrow what the parent allows: a box never grows past its parent, so a minimum larger than the room
/// available gives way to the room. A minimum larger than the maximum gives way
/// to the maximum.
///
/// The maximum is what the child is laid out within. The minimum is enforced on
/// the box itself: the box takes at least that much room, but a child that sizes
/// itself to its content stays that size, at the box's top-left corner. Give the
/// child a size of its own if it has to fill the minimum.
///
/// # Examples
///
/// ```
/// use aimer_attribute::BoxConstraint;
/// use aimer_container::{ConstrainedBox, ZeroSizedBox};
///
/// // A column of text no wider than 720.
/// let column = ConstrainedBox::new().width(..720).child(ZeroSizedBox);
///
/// // Half the parent's width, and at least 200 tall.
/// use aimer_attribute::dimension::NumberExt;
/// let panel = ConstrainedBox::new().width(50.pc()).height(200..).child(ZeroSizedBox);
///
/// // The same limits, built beforehand.
/// let limits = BoxConstraint::new().max_width(720.0);
/// let column = ConstrainedBox::new().constraint(limits).child(ZeroSizedBox);
/// ```
pub struct ConstrainedBox<W = RequiredChild> {
    width: DimensionRange,
    height: DimensionRange,
    child: W,
    /// Where this widget was created, for an inspector.
    created_at: CreatedAt,
}

impl Default for ConstrainedBox {
    #[track_caller]
    fn default() -> Self {
        Self::new()
    }
}

impl ConstrainedBox {
    /// Creates a builder that limits nothing yet.
    ///
    /// Finish it with [`ConstrainedBox::child`] or
    /// [`ConstrainedBox::box_child`].
    #[inline]
    #[track_caller]
    pub fn new() -> Self {
        Self {
            created_at: CreatedAt::here(),
            width: DimensionRange::default(),
            height: DimensionRange::default(),
            child: RequiredChild,
        }
    }

    /// Replaces all four limits with those of `constraint`, in logical pixels.
    #[inline]
    pub fn constraint(mut self, constraint: BoxConstraint) -> Self {
        let range = |min: f32, max: f32| DimensionRange {
            min: Dimension::Px(min),
            max: Dimension::Px(max),
        };
        self.width = range(constraint.min_width, constraint.max_width);
        self.height = range(constraint.min_height, constraint.max_height);
        self
    }

    /// Sets how wide the box may be.
    ///
    /// A single size is the exact width and a range gives the narrowest and the
    /// widest, as in `width(..720)`. See [`DimensionRange`] for what is
    /// accepted. It replaces both limits set before.
    #[inline]
    pub fn width(mut self, width: impl Into<DimensionRange>) -> Self {
        self.width = width.into();
        self
    }

    /// Sets how tall the box may be.
    ///
    /// Values are read as by [`ConstrainedBox::width`].
    #[inline]
    pub fn height(mut self, height: impl Into<DimensionRange>) -> Self {
        self.height = height.into();
        self
    }

    /// Attaches the required child and completes this builder.
    #[inline]
    pub fn child<W: Widget>(self, child: W) -> ConstrainedBox<W> {
        ConstrainedBox {
            created_at: self.created_at,
            width: self.width,
            height: self.height,
            child,
        }
    }

    /// Attaches `child` and erases the resulting widget's concrete type.
    #[inline]
    pub fn box_child<W: Widget + 'static>(self, child: W) -> AnyWidget {
        self.child(child).boxed()
    }
}

impl<W: Widget + 'static> Widget for ConstrainedBox<W> {
    fn hash(&self) -> Option<ContentHash> {
        let mut hasher = ContentHasher::new::<Self>();
        self.width.hash(&mut hasher);
        self.height.hash(&mut hasher);
        hasher.write_child(self.child.hash());
        hasher.finish_hash()
    }

    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        RawConstrainedBox {
            width: self.width,
            height: self.height,
            child: self.child.to_element(ctx),
            bounds: InteractionBounds::new(),
        }
        .boxed()
        .created_at(self.created_at)
    }
}

#[derive(Rebuildable)]
#[rebuildable(forwards_marks_only)]
struct RawConstrainedBox {
    width: DimensionRange,
    height: DimensionRange,
    child: AnyElement,
    bounds: InteractionBounds,
}

impl RawConstrainedBox {
    /// One axis of this box within the parent's, in logical pixels: the room
    /// the child gets, as a minimum and a maximum, and this box's own minimum.
    #[inline]
    fn axis(range: DimensionRange, outer_min: f32, outer_max: f32) -> (f32, f32, f32) {
        let resolve = |size: Dimension| match size {
            // A number that is no size (`f32::MAX`, infinity, NaN) limits nothing.
            Dimension::Px(value) if value <= LARGEST_LIMIT => Some(value.max(0.0)),
            Dimension::Percent(percent) if outer_max <= LARGEST_LIMIT => Some((outer_max * (percent / 100.0)).max(0.0)),
            _ => None,
        };
        let max = resolve(range.max).map_or(outer_max, |max| max.min(outer_max));
        let own_min = resolve(range.min).map_or(0.0, |min| min.min(max));
        (own_min.max(outer_min).min(max), max, own_min)
    }

    /// This box's size, and the context its child is laid out and drawn in.
    ///
    /// Only this box's own minimum holds it open: a box with no limits is
    /// exactly the size of its child.
    #[inline]
    fn layout_child<'a>(&self, ctx: &BuildContext<'a>) -> (ResolvedSize, BuildContext<'a>) {
        let outer = ctx.box_constraint;
        let (min_width, max_width, own_min_width) = Self::axis(self.width, outer.min_width, outer.max_width);
        let (min_height, max_height, own_min_height) = Self::axis(self.height, outer.min_height, outer.max_height);
        let mut child_ctx = ctx.clone();
        child_ctx.box_constraint = BoxConstraint {
            min_width,
            min_height,
            max_width,
            max_height,
        };
        let child = self.child.computed_size(&child_ctx);
        let size = ResolvedSize {
            width: child.width.max(own_min_width).min(max_width),
            height: child.height.max(own_min_height).min(max_height),
        };
        child_ctx.parent_size = size;
        (size, child_ctx)
    }

    #[inline]
    fn measure(&self, ctx: &BuildContext, size: ResolvedSize) {
        if self.can_paint(ctx) {
            self.bounds.measure(&ctx.canvas, size.width, size.height);
        }
    }
}

impl EventElement for RawConstrainedBox {
    fn event_tree_role(&self) -> EventTreeRole {
        EventTreeRole::IndexedTarget
    }
}

impl Drawable for RawConstrainedBox {
    // The child is laid out from the context and this box's limits alone.
    fn reusable_walk(&self) -> bool {
        true
    }

    fn can_paint(&self, ctx: &BuildContext) -> bool {
        ctx.device_scale.is_finite() && ctx.device_scale > 0.0
    }

    fn paint(&self, _ctx: &BuildContext) {}

    fn child_context<'a>(&self, ctx: &BuildContext<'a>, _child: &dyn Element) -> Option<BuildContext<'a>> {
        Some(self.layout_child(ctx).1)
    }

    fn interaction_size(&self, ctx: &BuildContext) -> Option<ResolvedSize> {
        Some(self.computed_size(ctx))
    }

    fn adopt_interaction_source(&self, source: aimer_widget::InteractionSource) {
        self.bounds.adopt(source);
    }

    fn interaction_disagreement(&self) -> Option<aimer_widget::InteractionDisagreement> {
        self.bounds.disagreement("ConstrainedBox")
    }

    fn sync_paint_geometry(&self, ctx: &BuildContext) {
        self.measure(ctx, self.computed_size(ctx));
    }

    fn update(&self, ctx: &BuildContext) {
        let (size, child_ctx) = self.layout_child(ctx);
        self.measure(ctx, size);
        self.child.update(&child_ctx);
    }
}

impl LayoutElement for RawConstrainedBox {
    fn is_layout_stable(&self) -> bool {
        self.child.is_layout_stable()
    }

    fn computed_size(&self, ctx: &BuildContext) -> ResolvedSize {
        self.layout_child(ctx).0
    }

    /// What the child declares for itself, held to the limits, so that a parent
    /// that hugs its content hugs the limited size.
    fn get_size_from_child(&self) -> Option<Size> {
        let mut size = self.child.get_size_from_child()?;
        // Only pixel limits can be applied here: a percentage needs the parent.
        let hold = |declared: Dimension, limits: DimensionRange| match declared {
            Dimension::Px(mut value) if value > 0.0 => {
                if let Dimension::Px(min) = limits.min {
                    value = value.max(min);
                }
                if let Dimension::Px(max) = limits.max {
                    value = value.min(max);
                }
                Dimension::Px(value)
            }
            other => other,
        };
        size.width = hold(size.width, self.width);
        size.height = hold(size.height, self.height);
        Some(size)
    }

    fn layer(&self) -> u32 {
        self.child.layer()
    }

    fn invalidate_layout(&self) {
        self.child.invalidate_layout();
    }

    fn event_tree_bounds(&self) -> Option<(Vec2d, Vec2d)> {
        // These bounds follow paint transforms such as scroll offsets, so the
        // cached event index keeps the box as a candidate and dispatch checks
        // the live ones.
        None
    }

    fn pos_start_end(&self) -> Option<(Vec2d, Vec2d)> {
        with_child_reach(&self.bounds, &self.child)
    }
}

impl VisitorElement for RawConstrainedBox {
    fn visit_children<'a>(&'a self, visitor: &mut dyn FnMut(&'a dyn Element)) {
        visitor(self.child.as_ref());
    }
}

impl Element for RawConstrainedBox {
    fn name(&self) -> &'static str {
        "ConstrainedBox"
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use aimer_attribute::dimension::NumberExt;
    use aimer_widget::Rebuildable;
    use aimer_widget::base::WindowHandle;

    use super::*;

    /// A child of a natural size, or one that fills what it is given, which
    /// remembers the room it was last given.
    struct Probe {
        natural: Option<(f32, f32)>,
        room: Rc<Cell<(f32, f32)>>,
    }

    impl Drawable for Probe {
        fn update(&self, ctx: &BuildContext) {
            self.room
                .set((ctx.box_constraint.max_width, ctx.box_constraint.max_height));
        }
    }
    impl EventElement for Probe {}
    impl Rebuildable for Probe {}
    impl VisitorElement for Probe {}
    impl Element for Probe {
        fn name(&self) -> &'static str {
            "Probe"
        }
    }
    impl LayoutElement for Probe {
        fn computed_size(&self, ctx: &BuildContext) -> ResolvedSize {
            let (width, height) = self
                .natural
                .unwrap_or((ctx.box_constraint.max_width, ctx.box_constraint.max_height));
            ResolvedSize {
                width: width.min(ctx.box_constraint.max_width),
                height: height.min(ctx.box_constraint.max_height),
            }
        }
    }
    impl Widget for Probe {
        fn to_element(self, _ctx: &BuildContext) -> AnyElement {
            Element::boxed(self)
        }
    }

    fn filling() -> Probe {
        Probe {
            natural: None,
            room: Rc::default(),
        }
    }

    fn sized(width: f32, height: f32) -> Probe {
        Probe {
            natural: Some((width, height)),
            room: Rc::default(),
        }
    }

    /// A context with `width` by `height` logical pixels of room.
    fn context(scale: f32, width: f32, height: f32) -> BuildContext<'static> {
        let canvas = {
            let inner = Box::leak(Box::new(aimer_canvas::InnerCanvas::new()));
            aimer_canvas::FrameCanvas::new(inner)
        };
        let mut ctx = BuildContext::new(
            canvas,
            ResolvedSize { width, height },
            scale,
            Vec2d::default(),
            Vec2d::default(),
            WindowHandle::headless(Default::default(), f64::from(scale)),
            tokio::runtime::Handle::current(),
        );
        ctx.box_constraint = BoxConstraint::new().max_width(width).max_height(height);
        ctx
    }

    fn measured<W: Widget + 'static>(widget: W, ctx: &BuildContext) -> (f32, f32) {
        let size = widget.to_element(ctx).computed_size(ctx);
        (size.width, size.height)
    }

    #[tokio::test]
    async fn with_no_limits_it_is_the_size_of_its_child() {
        let ctx = context(1.0, 800.0, 600.0);

        assert_eq!(
            measured(ConstrainedBox::new().child(sized(50.0, 20.0)), &ctx),
            (50.0, 20.0)
        );
        assert_eq!(measured(ConstrainedBox::new().child(filling()), &ctx), (800.0, 600.0));
    }

    #[tokio::test]
    async fn a_maximum_in_logical_pixels_is_all_the_room_the_child_has() {
        let ctx = context(2.0, 800.0, 600.0);
        let room = Rc::new(Cell::new((0.0, 0.0)));
        let element = ConstrainedBox::new()
            .width(..100.0)
            .height(..=40.0)
            .child(Probe {
                natural: None,
                room: room.clone(),
            })
            .to_element(&ctx);

        ctx.canvas.begin_frame();
        element.update(&ctx);

        assert_eq!(room.get(), (100.0, 40.0));
        assert_eq!(
            element.computed_size(&ctx),
            ResolvedSize {
                width: 100.0,
                height: 40.0
            }
        );
    }

    #[tokio::test]
    async fn a_minimum_holds_the_box_open_around_a_smaller_child() {
        let ctx = context(2.0, 800.0, 600.0);
        let widget = ConstrainedBox::new()
            .width(100.0..)
            .height(50.0..)
            .child(sized(30.0, 10.0));

        assert_eq!(measured(widget, &ctx), (100.0, 50.0));
    }

    #[tokio::test]
    async fn the_parent_wins_over_a_minimum_it_has_no_room_for() {
        let ctx = context(1.0, 80.0, 60.0);
        let widget = ConstrainedBox::new().width(100.0..).child(sized(30.0, 10.0));

        assert_eq!(measured(widget, &ctx), (80.0, 10.0));
    }

    #[tokio::test]
    async fn the_maximum_wins_over_a_larger_minimum_and_a_bad_number_limits_nothing() {
        let ctx = context(1.0, 800.0, 600.0);

        let reversed = BoxConstraint::new().min_width(300.0).max_width(200.0);
        let widget = ConstrainedBox::new().constraint(reversed).child(sized(30.0, 10.0));
        assert_eq!(measured(widget, &ctx), (200.0, 10.0));

        let broken = BoxConstraint::new().min_width(f32::NAN).max_width(f32::NAN);
        let widget = ConstrainedBox::new().constraint(broken).child(sized(30.0, 10.0));
        assert_eq!(measured(widget, &ctx), (30.0, 10.0));
    }

    #[tokio::test]
    async fn a_maximum_closes_an_unbounded_axis() {
        let ctx = context(2.0, 800.0, f32::MAX);
        let widget = ConstrainedBox::new().height(..300.0).child(filling());

        assert_eq!(measured(widget, &ctx), (800.0, 300.0));
    }

    #[tokio::test]
    async fn a_single_value_is_the_exact_size() {
        let ctx = context(2.0, 800.0, 600.0);

        let widget = ConstrainedBox::new()
            .width(100)
            .height(Dimension::Px(40.0))
            .child(filling());
        assert_eq!(measured(widget, &ctx), (100.0, 40.0));
        let widget = ConstrainedBox::new().width(100.0).child(sized(30.0, 10.0));
        assert_eq!(measured(widget, &ctx), (100.0, 10.0));
        let widget = ConstrainedBox::new().width(Dimension::Auto).child(sized(30.0, 10.0));
        assert_eq!(measured(widget, &ctx), (30.0, 10.0));
    }

    #[tokio::test]
    async fn a_percentage_is_of_the_parents_room_and_nothing_where_that_is_unbounded() {
        let ctx = context(2.0, 800.0, f32::MAX);

        let widget = ConstrainedBox::new()
            .width(50.pc())
            .height(50.pc())
            .child(sized(30.0, 10.0));
        assert_eq!(measured(widget, &ctx), (400.0, 10.0));
        let widget = ConstrainedBox::new().width(..25.pc()).child(filling());
        assert_eq!(measured(widget, &ctx).0, 200.0);
        let widget = ConstrainedBox::new().width(75.pc()..).child(sized(30.0, 10.0));
        assert_eq!(measured(widget, &ctx).0, 600.0);
    }

    #[tokio::test]
    async fn it_reports_where_it_is_once_drawn() {
        let ctx = context(1.0, 800.0, 600.0);
        let element = ConstrainedBox::new()
            .width(100.0..)
            .child(sized(30.0, 10.0))
            .to_element(&ctx);
        assert!(element.pos_start_end().is_none());

        ctx.canvas.begin_frame();
        element.update(&ctx);

        let (start, end) = element.pos_start_end().expect("a drawn box has bounds");
        assert_eq!((end.x - start.x, end.y - start.y), (100.0, 10.0));
    }
}
