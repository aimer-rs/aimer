use aimer_attribute::dimension::Dimension;
use aimer_attribute::position::Vec2d;
use aimer_container::ZeroSizedBox;
use aimer_widget::base::{BuildContext, ResolvedSize};
use aimer_widget::{
    AnyElement, AnyWidget, ContentHash, ContentHasher, CreatedAt, Drawable, Element, EventElement,
    InteractionBounds, LayoutElement, Rebuildable, VisitorElement, Widget,
};
use std::hash::Hash;

use super::sticky_shift::{AxisInsets, Span, shift};

/// Keeps its child in view at the edge of a scroll viewport, like CSS
/// `position: sticky`.
///
/// A sticky box takes its place in normal flow: a `Column` lays it out like any
/// other child, and it scrolls with the content until it reaches the inset set
/// on one of its edges. From then on it stays that far from the viewport edge
/// until the box that contains it (the `Row`, `Column` or `Stack` that laid it
/// out) scrolls out of view, which carries it along. Only painting and hit
/// testing move; layout never sees the shift.
///
/// ```text
///  Scrollable
///   └─ Column                 ← the containing box
///        ├─ StickyBox.top(0)  ← section header: pins to the viewport top
///        ├─ row
///        └─ row
/// ```
///
/// Setting no edge makes the box inert. With an opposite pair of edges the start
/// edge (top or left) wins when the viewport is too small for the child.
/// Percentages are shares of the viewport, as in CSS.
///
/// Outside a scrollable there is no viewport to stick to, and the box stays
/// where layout put it.
///
/// A sticky box paints above its siblings on layer `1` so content that scrolls
/// under it is covered; use [`StickyBox::layer`] to change that.
///
/// # Limits
///
/// * It must be a direct child of the container that lays it out; a wrapper in
///   between hides it from that container's culling and it stops sticking once
///   its natural slot is off screen.
/// * In a windowed list built with `.list(...)` the rows outside the window do
///   not exist, so a sticky row among them cannot stick. Build the sections
///   with eager children.
///
/// # Examples
///
/// ```
/// use aimer_space::StickyBox;
///
/// struct Header;
/// # impl aimer_widget::Widget for Header {
/// #     fn to_element(self, _ctx: &aimer_widget::base::BuildContext) -> aimer_widget::AnyElement {
/// #         unreachable!("this example only builds the widget")
/// #     }
/// # }
///
/// // A section header that pins 8 px below the top of the scroll view.
/// let header = StickyBox::new().top(8.0).child(Header);
/// ```
pub struct StickyBox<W: Widget + 'static = ZeroSizedBox> {
    child: W,
    top: Dimension,
    bottom: Dimension,
    left: Dimension,
    right: Dimension,
    layer: u32,
    /// Where this widget was created, for an inspector.
    created_at: CreatedAt,
}

impl Default for StickyBox {
    #[track_caller]
    fn default() -> Self {
        Self::new()
    }
}

impl StickyBox {
    /// Creates an inert sticky box with no edge set, on layer `1`.
    ///
    /// Set at least one edge with [`StickyBox::top`], [`StickyBox::bottom`],
    /// [`StickyBox::left`] or [`StickyBox::right`], then finish the builder with
    /// [`StickyBox::child`] or [`StickyBox::box_child`].
    #[inline]
    #[track_caller]
    pub fn new() -> Self {
        Self {
            created_at: CreatedAt::here(),
            child: ZeroSizedBox,
            top: Dimension::Auto,
            bottom: Dimension::Auto,
            left: Dimension::Auto,
            right: Dimension::Auto,
            layer: 1,
        }
    }
}

impl<W: Widget + 'static> StickyBox<W> {
    /// Sticks to the top of the viewport, this far from it.
    ///
    /// The default is [`Dimension::Auto`]: the top edge does not stick. A
    /// percentage is a share of the viewport's height.
    #[inline]
    pub fn top(mut self, top: impl Into<Dimension>) -> Self {
        self.top = top.into();
        self
    }

    /// Sticks to the bottom of the viewport, this far from it.
    ///
    /// The default is [`Dimension::Auto`]. A percentage is a share of the
    /// viewport's height.
    #[inline]
    pub fn bottom(mut self, bottom: impl Into<Dimension>) -> Self {
        self.bottom = bottom.into();
        self
    }

    /// Sticks to the left of the viewport, this far from it.
    ///
    /// The default is [`Dimension::Auto`]. A percentage is a share of the
    /// viewport's width.
    #[inline]
    pub fn left(mut self, left: impl Into<Dimension>) -> Self {
        self.left = left.into();
        self
    }

    /// Sticks to the right of the viewport, this far from it.
    ///
    /// The default is [`Dimension::Auto`]. A percentage is a share of the
    /// viewport's width.
    #[inline]
    pub fn right(mut self, right: impl Into<Dimension>) -> Self {
        self.right = right.into();
        self
    }

    /// Sets the z-order layer among the container's children.
    ///
    /// The default is `1`, above ordinary children, so scrolled content passes
    /// under the sticky box rather than over it.
    #[inline]
    pub fn layer(mut self, layer: u32) -> Self {
        self.layer = layer;
        self
    }

    /// Attaches or replaces the child while preserving the edges.
    #[inline]
    pub fn child<C: Widget + 'static>(self, child: C) -> StickyBox<C> {
        StickyBox {
            created_at: self.created_at,
            child,
            top: self.top,
            bottom: self.bottom,
            left: self.left,
            right: self.right,
            layer: self.layer,
        }
    }

    /// Attaches `child` and erases the resulting widget's concrete type.
    #[inline]
    pub fn box_child<C: Widget + 'static>(self, child: C) -> AnyWidget {
        self.child(child).boxed()
    }
}

impl<W: Widget + 'static> Widget for StickyBox<W> {
    fn hash(&self) -> Option<ContentHash> {
        let mut hasher = ContentHasher::named("StickyBox");
        self.top.hash(&mut hasher);
        self.bottom.hash(&mut hasher);
        self.left.hash(&mut hasher);
        self.right.hash(&mut hasher);
        self.layer.hash(&mut hasher);
        hasher.write_child(self.child.hash());
        hasher.finish_hash()
    }

    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        RawStickyElement {
            child: self.child.to_element(ctx),
            top: self.top,
            bottom: self.bottom,
            left: self.left,
            right: self.right,
            layer: self.layer,
            bounds: InteractionBounds::new(),
        }
        .boxed()
        .created_at(self.created_at)
    }
}

/// The element behind [`StickyBox`].
#[doc(hidden)]
pub struct RawStickyElement<E: Element> {
    pub(crate) child: E,
    pub(crate) top: Dimension,
    pub(crate) bottom: Dimension,
    pub(crate) left: Dimension,
    pub(crate) right: Dimension,
    pub(crate) layer: u32,
    pub(crate) bounds: InteractionBounds,
}

/// Room used for a container that never said how large it is: effectively none
/// of the box's bounds apply.
const UNBOUNDED: f32 = 1.0e9;

impl<E: Element> RawStickyElement<E> {
    /// Whether any edge sticks.
    #[inline]
    fn sticks(&self) -> bool {
        self.top != Dimension::Auto
            || self.bottom != Dimension::Auto
            || self.left != Dimension::Auto
            || self.right != Dimension::Auto
    }

    /// How far the child is shifted from its natural slot in `ctx`, in physical
    /// pixels. Zero without a scroll viewport.
    fn shift_in(&self, ctx: &BuildContext, size: ResolvedSize) -> Vec2d {
        if !self.sticks() {
            return Vec2d::ZERO;
        }
        let Some((vx, vy, vw, vh)) = ctx.scroll_viewport() else {
            return Vec2d::ZERO;
        };
        let (cx, cy, cw, ch) = ctx
            .container_rect()
            .unwrap_or((-UNBOUNDED, -UNBOUNDED, 2.0 * UNBOUNDED, 2.0 * UNBOUNDED));
        let scale = ctx.scale;
        Vec2d {
            x: shift(
                size.width,
                AxisInsets::resolve(self.left, self.right, vw, scale),
                Span { start: vx, len: vw },
                Span { start: cx, len: cw },
            ),
            y: shift(
                size.height,
                AxisInsets::resolve(self.top, self.bottom, vh, scale),
                Span { start: vy, len: vh },
                Span { start: cy, len: ch },
            ),
        }
    }

    /// The child's offset in `ctx`, and the context the child lays out and
    /// paints in. `None` for a scale or size the layout cannot place.
    fn placement<'a>(&self, ctx: &BuildContext<'a>) -> Option<(Vec2d, BuildContext<'a>)> {
        if !ctx.scale.is_finite() || ctx.scale <= 0.0 {
            return None;
        }
        let size = self.child.computed_size(ctx);
        if !size.width.is_finite() || !size.height.is_finite() {
            return None;
        }
        let offset = self.shift_in(ctx, size);
        if offset == Vec2d::ZERO {
            return Some((offset, ctx.clone()));
        }
        let mut child_ctx = ctx.clone();
        // The child is drawn `offset` away from its slot, so what it sees of the
        // window moves the other way.
        child_ctx.set_visible_rect(
            ctx.visible_rect()
                .map(|(vx, vy, vw, vh)| (vx - offset.x, vy - offset.y, vw, vh)),
        );
        Some((offset, child_ctx))
    }
}

impl<E: Element> Drawable for RawStickyElement<E> {
    fn interaction_size(&self, ctx: &BuildContext) -> Option<ResolvedSize> {
        let (_, child_ctx) = self.placement(ctx)?;
        Some(self.child.computed_size(&child_ctx))
    }

    /// Zero: the container places this element's node where it shows (see
    /// [`LayoutElement::sticky_offset`]), so its box starts at the node.
    fn interaction_offset(&self, _ctx: &BuildContext) -> (f32, f32) {
        (0.0, 0.0)
    }

    #[inline]
    fn adopt_interaction_source(&self, source: aimer_widget::InteractionSource) {
        self.bounds.adopt(source);
    }

    #[inline]
    fn interaction_disagreement(&self) -> Option<aimer_widget::InteractionDisagreement> {
        self.bounds.disagreement("StickyBox")
    }

    fn can_paint(&self, ctx: &BuildContext) -> bool {
        self.placement(ctx).is_some()
    }

    fn paint(&self, _ctx: &BuildContext) {}

    #[inline]
    fn paints_nothing(&self) -> bool {
        true
    }

    fn child_context_at<'a>(
        &self,
        ctx: &BuildContext<'a>,
        _child: &dyn Element,
        _child_index: usize,
    ) -> Option<BuildContext<'a>> {
        self.placement(ctx).map(|(_, child_ctx)| child_ctx)
    }

    fn child_geometry_at(
        &self,
        ctx: &BuildContext,
        child: &dyn Element,
        _child_index: usize,
    ) -> Option<(
        aimer_cupid::draw_cmd::Rect,
        Option<aimer_cupid::draw_cmd::Rect>,
    )> {
        // The node is already where the child shows, so the child starts at it.
        let (_, child_ctx) = self.placement(ctx)?;
        let position = child.pos().unwrap_or_default();
        let size = child
            .paint_bounds(&child_ctx)
            .unwrap_or_else(|| child.content_size(&child_ctx));
        let bounds = aimer_cupid::draw_cmd::Rect::new(
            position.x / ctx.scale,
            position.y / ctx.scale,
            size.width / ctx.scale,
            size.height / ctx.scale,
        );
        if !bounds.x.is_finite()
            || !bounds.y.is_finite()
            || !bounds.width.is_finite()
            || !bounds.height.is_finite()
            || bounds.width < 0.0
            || bounds.height < 0.0
        {
            return None;
        }
        Some((bounds, child.retained_clip(&child_ctx)))
    }

    fn sync_paint_geometry(&self, ctx: &BuildContext) {
        let Some((offset, child_ctx)) = self.placement(ctx) else {
            self.bounds.clear_canvas();
            return;
        };
        let size = self.child.computed_size(&child_ctx);
        let (start_x, start_y) = ctx.canvas.get_transform_translation();
        self.bounds.save(
            ctx.scale,
            start_x + offset.x,
            start_y + offset.y,
            size.width,
            size.height,
        );
        ctx.canvas.save();
        ctx.canvas.translate(offset);
        self.child.sync_paint_geometry(&child_ctx);
        ctx.canvas.restore();
    }

    fn update(&self, ctx: &BuildContext) {
        self.bounds.clear_canvas();
        let Some((offset, child_ctx)) = self.placement(ctx) else {
            return;
        };
        ctx.canvas.save();
        ctx.canvas.translate(offset);
        let size = self.child.computed_size(&child_ctx);
        let (start_x, start_y) = ctx.canvas.get_transform_translation();
        self.bounds
            .save(ctx.scale, start_x, start_y, size.width, size.height);
        self.child.update(&child_ctx);
        ctx.canvas.restore();
    }
}

impl<E: Element> VisitorElement for RawStickyElement<E> {
    fn visit_children<'a>(&'a self, _visitor: &mut dyn FnMut(&'a dyn Element)) {
        // The child is drawn by `update` at its shifted place; exposing it here
        // would draw it a second time at the slot.
    }

    fn visit_retained_children<'a>(&'a self, visitor: &mut dyn FnMut(usize, &'a dyn Element)) {
        visitor(0, &self.child);
    }

    #[inline]
    fn structural_children<'a>(&'a self, visitor: &mut dyn FnMut(&'a dyn Element)) {
        visitor(&self.child);
    }

    fn event_children<'a>(&'a self, visitor: &mut dyn FnMut(&'a dyn Element)) {
        visitor(&self.child);
    }
}

impl<E: Element + 'static> Element for RawStickyElement<E> {
    fn name(&self) -> &'static str {
        "RawStickyElement"
    }
}

impl<E: Element> EventElement for RawStickyElement<E> {}

impl<E: Element> LayoutElement for RawStickyElement<E> {
    /// The child's size: a sticky box takes the room its child asks for.
    fn computed_size(&self, ctx: &BuildContext) -> ResolvedSize {
        self.child.computed_size(ctx)
    }

    fn content_size(&self, ctx: &BuildContext) -> ResolvedSize {
        self.child.content_size(ctx)
    }

    fn layer(&self) -> u32 {
        self.layer
    }

    #[inline]
    fn is_sticky(&self) -> bool {
        self.sticks()
    }

    fn sticky_offset(&self, ctx: &BuildContext) -> (f32, f32) {
        let size = self.child.computed_size(ctx);
        let offset = self.shift_in(ctx, size);
        (offset.x, offset.y)
    }

    #[inline]
    fn pos_start_end(&self) -> Option<(Vec2d, Vec2d)> {
        self.bounds.pos_start_end()
    }
}

// `visit_children` is empty, so the default dirty propagation would stop here
// and the resize cascade would never reach a stateful child. See the same note
// on `RawPositionedElement`.
impl<E: Element + 'static> Rebuildable for RawStickyElement<E> {
    fn rebuild_if_dirty(&self, ctx: &BuildContext) {
        self.child.rebuild_if_dirty(ctx);
    }

    fn mark_needs_rebuild(&self) {
        self.child.mark_needs_rebuild();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn element(top: Dimension) -> RawStickyElement<ZeroSizedBox> {
        RawStickyElement {
            child: ZeroSizedBox,
            top,
            bottom: Dimension::Auto,
            left: Dimension::Auto,
            right: Dimension::Auto,
            layer: 1,
            bounds: InteractionBounds::new(),
        }
    }

    #[test]
    fn an_element_with_no_edge_is_not_sticky() {
        assert!(!element(Dimension::Auto).is_sticky());
        assert!(element(Dimension::Px(0.0)).is_sticky());
    }

    #[test]
    fn a_sticky_box_paints_above_its_siblings() {
        assert_eq!(element(Dimension::Px(0.0)).layer(), 1);
    }
}
