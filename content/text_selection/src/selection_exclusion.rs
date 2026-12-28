use std::any::TypeId;

use aimer_attribute::{ResolvedSize, Size, Vec2d};
use aimer_widget::base::BuildContext;
use aimer_widget::{
    AnyElement, CreatedAt, Drawable, Element, EventElement, LayoutElement, Rebuildable, RequiredChild, VisitorElement,
    Widget,
};

use crate::selectable::SelectionScope;

/// Keeps the texts in it out of the [`SelectionArea`](crate::SelectionArea) around it.
///
/// A selectable text takes the press of a mouse for the start of a selection, so a
/// card or a button whose words are in a region cannot be pressed on them. Inside
/// this widget texts are as they are outside any region: a press goes to whatever
/// they are part of, and a selection drawn across them leaves them out.
///
/// # Examples
///
/// ```no_run
/// use aimer_text::{SelectionExclusion, Text};
///
/// # fn ui() -> impl aimer_widget::Widget {
/// SelectionExclusion::new().child(Text::new("Not selectable"))
/// # }
/// ```
pub struct SelectionExclusion<W = RequiredChild> {
    child: W,
    /// Where this widget was created, for an inspector.
    created_at: CreatedAt,
}

impl SelectionExclusion {
    /// Creates the widget, which needs a [`child`](Self::child).
    #[inline]
    #[track_caller]
    pub fn new() -> Self {
        Self {
            child: RequiredChild,
            created_at: CreatedAt::here(),
        }
    }
}

impl Default for SelectionExclusion {
    #[inline]
    #[track_caller]
    fn default() -> Self {
        Self::new()
    }
}

impl<W> SelectionExclusion<W> {
    /// Sets what is kept out of the region.
    #[inline]
    pub fn child<C: Widget>(self, child: C) -> SelectionExclusion<C> {
        SelectionExclusion {
            child,
            created_at: self.created_at,
        }
    }
}

impl<W: Widget + 'static> Widget for SelectionExclusion<W> {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        let child = self.child.to_element(&outside(ctx));
        SelectionExclusionElement { child }.boxed().created_at(self.created_at)
    }

    fn name(&self) -> &'static str {
        "SelectionExclusion"
    }
}

/// `ctx` as it is where there is no region.
fn outside<'a>(ctx: &BuildContext<'a>) -> BuildContext<'a> {
    let context = ctx.with_private_inherited_states();
    context
        .inherited_states()
        .borrow_mut()
        .remove(&TypeId::of::<SelectionScope>());
    context
}

/// The element of a [`SelectionExclusion`], which is its child in every way but for
/// the region the child sees.
struct SelectionExclusionElement {
    child: AnyElement,
}

impl VisitorElement for SelectionExclusionElement {
    fn visit_children<'a>(&'a self, visitor: &mut dyn FnMut(&'a dyn Element)) {
        visitor(self.child.as_ref());
    }
}

impl Element for SelectionExclusionElement {
    fn name(&self) -> &'static str {
        "SelectionExclusion"
    }
}

impl EventElement for SelectionExclusionElement {}

impl Drawable for SelectionExclusionElement {
    fn child_context<'a>(&self, ctx: &BuildContext<'a>, _child: &dyn Element) -> Option<BuildContext<'a>> {
        Some(outside(ctx))
    }

    fn update(&self, ctx: &BuildContext) {
        self.child.update(&outside(ctx));
    }

    fn can_paint(&self, _ctx: &BuildContext) -> bool {
        true
    }

    fn paint(&self, _ctx: &BuildContext) {}
}

impl LayoutElement for SelectionExclusionElement {
    fn pos(&self) -> Option<Vec2d> {
        self.child.pos()
    }

    fn size(&self) -> Option<Size> {
        self.child.size()
    }

    fn layout(&self, ctx: &BuildContext) -> ResolvedSize {
        self.child.layout(&outside(ctx))
    }

    fn computed_size(&self, ctx: &BuildContext) -> ResolvedSize {
        self.child.computed_size(&outside(ctx))
    }

    fn content_size(&self, ctx: &BuildContext) -> ResolvedSize {
        self.child.content_size(&outside(ctx))
    }

    fn layer(&self) -> u32 {
        self.child.layer()
    }

    fn flex(&self) -> Option<f32> {
        self.child.flex()
    }

    fn get_size_from_child(&self) -> Option<Size> {
        self.child.get_size_from_child()
    }

    fn invalidate_layout(&self) {
        self.child.invalidate_layout();
    }

    /// The child moves with a scroll without a new layout, so its place is asked for
    /// at every press; see the region's own.
    fn event_tree_bounds(&self) -> Option<(Vec2d, Vec2d)> {
        None
    }

    fn pos_start_end(&self) -> Option<(Vec2d, Vec2d)> {
        self.child.pos_start_end()
    }
}

impl Rebuildable for SelectionExclusionElement {
    fn rebuild_if_dirty(&self, ctx: &BuildContext) {
        self.child.rebuild_if_dirty(&outside(ctx));
    }

    fn with_rebuild_context(&self, ctx: &BuildContext, callback: &mut dyn FnMut(&BuildContext)) {
        callback(&outside(ctx));
    }

    fn forwards_marks_only(&self) -> bool {
        true
    }

    fn is_carry_state(&self) -> bool {
        self.child.is_carry_state()
    }

    fn mark_needs_rebuild(&self) {
        self.child.mark_needs_rebuild();
    }

    fn option_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }
}
