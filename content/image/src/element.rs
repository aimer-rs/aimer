//! The retained element behind a plain [`Image`](crate::Image).

use std::cell::Cell;

use aimer_macro::{EventElement, Rebuildable};
use aimer_widget::base::{BuildContext, ResolvedSize, Size};
use aimer_widget::{
    AnyElement, Drawable, Element, LayoutCache, LayoutElement, VisitorElement,
};

#[cfg(test)]
pub(crate) use crate::image_core::image_paint_geometry;
pub(crate) use crate::image_core::Phase;
use crate::gif::GifSlot;
use crate::image_core::ImageCore;
use crate::source::{DecodeSize, ImageSource};

#[derive(Rebuildable, EventElement)]
pub(crate) struct ImageElement {
    pub(crate) core: ImageCore,
    pub(crate) size: Size,
    pub(crate) layout: LayoutCache,
    pub(crate) loading_element: Option<AnyElement>,
    pub(crate) error_element: Option<AnyElement>,
    /// The core revision last recorded; `u32::MAX` before the first paint.
    painted: Cell<u32>,
    /// The address of the child [`VisitorElement::visit_children`] exposed when
    /// last asked about, zero for none.
    exposed: Cell<usize>,
}

impl ImageElement {
    pub(crate) fn new(
        source: ImageSource,
        size: Size,
        fit: aimer_style::BoxFit,
        scale: f32,
        decode_size: DecodeSize,
        animation: GifSlot,
    ) -> Self {
        Self {
            core: ImageCore::new(source, fit, scale, decode_size, animation),
            size,
            layout: LayoutCache::new(),
            loading_element: None,
            error_element: None,
            painted: Cell::new(u32::MAX),
            exposed: Cell::new(0),
        }
    }

    /// Sets the elements shown while loading and after a failure.
    pub(crate) fn with_fallbacks(
        mut self,
        loading_element: Option<AnyElement>,
        error_element: Option<AnyElement>,
    ) -> Self {
        self.loading_element = loading_element;
        self.error_element = error_element;
        self.exposed.set(self.exposed_address());
        self
    }

    #[cfg(test)]
    pub(crate) fn desired_target(&self, ctx: &BuildContext) -> crate::source::Target {
        self.core.desired_target(&|| self.computed_size(ctx))
    }

    fn refresh(&self, ctx: &BuildContext, check_size: bool) {
        self.core
            .refresh(ctx, check_size, &|| self.computed_size(ctx));
        // The element stays while the child it exposes changes, which nothing
        // else reports: the retained tree would keep drawing the loading
        // widget over the picture.
        let exposed = self.exposed_address();
        if self.exposed.replace(exposed) != exposed {
            aimer_widget::notify_children_changed_in_place(ctx);
        }
    }

    /// The address of [`Self::shown_child`], zero for none.
    fn exposed_address(&self) -> usize {
        self.shown_child().map_or(0, |child| {
            std::ptr::from_ref::<dyn Element>(child.as_ref()).cast::<()>() as usize
        })
    }

    /// The child shown in the current phase, if it has one.
    fn shown_child(&self) -> Option<&AnyElement> {
        match self.core.phase.get() {
            Phase::Unrequested | Phase::Loading => self.loading_element.as_ref(),
            Phase::Failed => self.error_element.as_ref(),
            Phase::Ready => None,
        }
    }
}

impl VisitorElement for ImageElement {
    /// Exposes only the element of the current state, so the retained render
    /// tree has a node for what is actually shown. An image that has not
    /// settled yet counts as loading.
    fn visit_children<'a>(&'a self, visitor: &mut dyn FnMut(&'a dyn Element)) {
        if let Some(element) = self.shown_child() {
            visitor(element.as_ref());
        }
    }
}

impl Element for ImageElement {
    fn name(&self) -> &'static str {
        "ImageElement"
    }
}

impl LayoutElement for ImageElement {
    fn computed_size(&self, ctx: &BuildContext) -> ResolvedSize {
        let scale_bits = ctx.scale.to_bits();
        if let Some(cached) = self.layout.get_computed(ctx.box_constraint, scale_bits) {
            return cached;
        }
        let result = self.size.resolve(&ctx.parent_size, ctx.scale);
        self.layout
            .set_computed(ctx.box_constraint, scale_bits, result);
        result
    }

    fn content_size(&self, ctx: &BuildContext) -> ResolvedSize {
        self.size.resolve(&ctx.parent_size, ctx.scale)
    }

    fn invalidate_layout(&self) {
        self.layout.invalidate();
    }
}

impl Drawable for ImageElement {
    fn update(&self, ctx: &BuildContext) {
        // The image, or the error checkerboard, is painted by `paint`. This
        // traversal keeps the state current and visits the retained loading
        // and error elements, which own their own render nodes.
        self.refresh(ctx, false);
        self.core.await_load(ctx);
        match self.core.phase.get() {
            Phase::Ready => {}
            Phase::Unrequested | Phase::Loading => {
                if let Some(loading_element) = &self.loading_element {
                    loading_element.update(ctx);
                }
            }
            Phase::Failed => {
                if let Some(error_element) = &self.error_element {
                    error_element.update(ctx);
                }
            }
        }
    }

    /// Every state has a local list: the image, the error checkerboard, or
    /// nothing while loading (the loading and error elements are retained
    /// children). Cache work is done by `sync_paint_state`, not here.
    #[inline]
    fn can_paint(&self, _ctx: &BuildContext) -> bool {
        true
    }

    fn sync_paint_state(&self, ctx: &BuildContext) -> bool {
        self.sync_paint_geometry(ctx);
        self.refresh(ctx, true);
        self.core.sync_animation(ctx);
        true
    }

    #[inline]
    fn paint_needs_recording(&self, _ctx: &BuildContext) -> bool {
        self.painted.get() != self.core.revision.get()
    }

    fn paint_outsets(&self, ctx: &BuildContext) -> Option<[f32; 4]> {
        self.core.paint_outsets(ctx, self.computed_size(ctx))
    }

    fn paint(&self, ctx: &BuildContext) {
        self.painted.set(self.core.revision.get());
        self.core.paint(
            ctx,
            self.computed_size(ctx),
            self.error_element.is_none(),
        );
    }
}

#[cfg(test)]
#[path = "element_tests.rs"]
mod tests;
