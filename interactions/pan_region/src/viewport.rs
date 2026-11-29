//! The element that tells a [`PanController`] where its region is, and cuts what lies outside of it.

use aimer_attribute::size::Size;
use aimer_widget::base::{BuildContext, ResolvedSize};
use aimer_widget::{
    AnyElement, AnyWidget, Drawable, Element, EventElement, LayoutElement, Rebuildable, VisitorElement, Widget,
};

use crate::PanController;

/// Wraps `child`, reports the size of the space it is given and where that is on the window to `controller` as it is laid out, and
/// clips the child to that space. The child is laid out as it would be without the wrapper.
pub(crate) struct PanViewport {
    controller: PanController,
    child: AnyWidget,
}

impl PanViewport {
    pub(crate) fn new(controller: PanController, child: impl Widget + 'static) -> Self {
        Self {
            controller,
            child: child.notype(),
        }
    }
}

impl Widget for PanViewport {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        RawPanViewport {
            controller: self.controller,
            child: self.child.to_element(ctx),
        }
        .boxed()
    }

    fn name(&self) -> &'static str {
        "PanViewport"
    }
}

struct RawPanViewport {
    controller: PanController,
    child: AnyElement,
}

// SAFETY: Aimer renders and mutates retained elements on one UI thread.
unsafe impl Send for RawPanViewport {}
unsafe impl Sync for RawPanViewport {}

impl RawPanViewport {
    /// Tells the controller what the layout of this frame says, in logical pixels.
    fn record(&self, ctx: &BuildContext, size: ResolvedSize) {
        let scale = if ctx.scale > 0.0 { ctx.scale } else { 1.0 };
        let (x, y) = ctx.canvas.get_transform_translation();
        self.controller
            .set_viewport((x / scale, y / scale), (size.width / scale, size.height / scale));
    }
}

impl VisitorElement for RawPanViewport {
    fn visit_children<'a>(&'a self, visitor: &mut dyn FnMut(&'a dyn Element)) {
        visitor(self.child.as_ref());
    }

    fn visit_retained_children<'a>(&'a self, visitor: &mut dyn FnMut(usize, &'a dyn Element)) {
        visitor(0, self.child.as_ref());
    }

    fn event_children<'a>(&'a self, visitor: &mut dyn FnMut(&'a dyn Element)) {
        visitor(self.child.as_ref());
    }
}

impl Element for RawPanViewport {
    fn name(&self) -> &'static str {
        "PanViewport"
    }
}

impl EventElement for RawPanViewport {}

impl LayoutElement for RawPanViewport {
    #[inline]
    fn size(&self) -> Option<Size> {
        None
    }

    fn layout(&self, ctx: &BuildContext) -> ResolvedSize {
        let size = self.child.layout(ctx);
        self.record(ctx, size);
        size
    }

    fn computed_size(&self, ctx: &BuildContext) -> ResolvedSize {
        self.child.computed_size(ctx)
    }
}

impl Drawable for RawPanViewport {
    fn update(&self, ctx: &BuildContext) {
        let size = self.child.computed_size(ctx);
        self.record(ctx, size);
        self.child.update(ctx);
    }

    #[inline]
    fn can_paint(&self, _ctx: &BuildContext) -> bool {
        true
    }

    #[inline]
    fn paint(&self, _ctx: &BuildContext) {}

    fn sync_paint_state(&self, ctx: &BuildContext) -> bool {
        let size = self.child.computed_size(ctx);
        self.record(ctx, size);
        self.child.sync_paint_geometry(ctx);
        true
    }

    /// The space the viewport is given: what a zoomed child draws outside of it is cut.
    fn retained_clip(&self, ctx: &BuildContext) -> Option<aimer_cupid::draw_cmd::Rect> {
        let size = self.child.computed_size(ctx);
        Some(aimer_cupid::draw_cmd::Rect::new(0.0, 0.0, size.width, size.height))
    }

    fn child_context<'a>(&self, ctx: &BuildContext<'a>, child: &dyn Element) -> Option<BuildContext<'a>> {
        std::ptr::eq(child, self.child.as_ref()).then(|| ctx.clone())
    }
}

impl Rebuildable for RawPanViewport {}
