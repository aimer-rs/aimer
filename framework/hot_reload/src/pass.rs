//! An element that adds nothing to its child except passing rebuild marks on.
use aimer_widget::base::{BuildContext, ResolvedSize, Size, Vec2d};
use aimer_widget::{
    AnyElement, Drawable, Element, EventElement, EventTreeRole, LayoutElement, Rebuildable, VisitorElement, Widget,
};

/// Aimer does not rebuild a widget itself for a mark when its child carries state, and passes
/// the mark down instead. Placed directly below the hot reload root, this keeps a rebuild of
/// everything from making the app's root again, which for Saltty would start another shell.
pub(crate) struct Pass<W>(pub W);
struct PassElement(AnyElement);

impl<W: Widget + 'static> Widget for Pass<W> {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        PassElement(self.0.to_element(ctx)).boxed()
    }
}
impl VisitorElement for PassElement {
    fn visit_children<'a>(&'a self, visitor: &mut dyn FnMut(&'a dyn Element)) {
        visitor(self.0.as_ref())
    }
}
impl Element for PassElement {
    fn name(&self) -> &'static str {
        "Pass"
    }
}
impl EventElement for PassElement {
    fn event_tree_role(&self) -> EventTreeRole {
        EventTreeRole::Transparent
    }
}
impl Rebuildable for PassElement {
    fn rebuild_if_dirty(&self, ctx: &BuildContext) {
        self.0.rebuild_if_dirty(ctx)
    }
    fn is_carry_state(&self) -> bool {
        true
    }
    fn mark_needs_rebuild(&self) {
        self.0.mark_needs_rebuild()
    }
}
impl Drawable for PassElement {
    fn update(&self, ctx: &BuildContext) {
        self.0.update(ctx)
    }
    fn paints_nothing(&self) -> bool {
        true
    }
    fn can_paint(&self, _ctx: &BuildContext) -> bool {
        true
    }
    fn paint(&self, _ctx: &BuildContext) {}
    fn sync_paint_geometry(&self, ctx: &BuildContext) {
        self.0.forward_paint_geometry(ctx)
    }
}
impl LayoutElement for PassElement {
    fn pos(&self) -> Option<Vec2d> {
        self.0.pos()
    }
    fn size(&self) -> Option<Size> {
        self.0.size()
    }
    fn layout(&self, ctx: &BuildContext) -> ResolvedSize {
        self.0.layout(ctx)
    }
    fn computed_size(&self, ctx: &BuildContext) -> ResolvedSize {
        self.0.computed_size(ctx)
    }
    fn content_size(&self, ctx: &BuildContext) -> ResolvedSize {
        self.0.content_size(ctx)
    }
    fn layer(&self) -> u32 {
        self.0.layer()
    }
    fn is_absent(&self) -> bool {
        self.0.is_absent()
    }
    fn flex(&self) -> Option<f32> {
        self.0.flex()
    }
    fn get_size_from_child(&self) -> Option<Size> {
        self.0.get_size_from_child()
    }
    fn invalidate_layout(&self) {
        self.0.invalidate_layout()
    }
    fn pos_start_end(&self) -> Option<(Vec2d, Vec2d)> {
        self.0.pos_start_end()
    }
}
