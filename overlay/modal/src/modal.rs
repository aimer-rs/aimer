use aimer_widget::CreatedAt;
use std::cell::RefCell;
use std::rc::Rc;

use aimer_attribute::position::Vec2d;
use aimer_attribute::size::{ResolvedSize, Size};
use aimer_container::{Container, ZeroSizedBox};
use aimer_events::element::{ElementEvent, KeyAction, NamedKey};
use aimer_macro::Rebuildable;
use aimer_space::Alignment;
use aimer_widget::base::{BuildContext, Color};
use aimer_widget::{
    AnyElement, AnyWidget, Drawable, Element, EventElement, EventResult, LayoutElement, RequiredChild, VisitorElement,
    Widget,
};

use crate::ModalAnimation;
use crate::animated_content::wrap_animated_content;
use crate::host::{self, ModalHandle, ModalId, ModalTimeline};
use crate::keyboard_lift::KeyboardLift;
use crate::paint::{contains, overlay_child_context, viewport_constraint};
use crate::scope::ModalScope;

/// Displays content above the entire application render tree.
///
/// Complete the builder with [`Modal::child`], then call [`Modal::show`] from a
/// callback to present it immediately through the framework-level overlay.
/// `AimerApp` installs the required host automatically.
///
/// # Example
///
/// ```rust
/// use std::time::Duration;
///
/// use aimer_animation::curves;
/// use aimer_container::SizedBox;
/// use aimer_modal::{Modal, ModalAnimation};
///
/// let handle =
///     Modal::new().animation(ModalAnimation::new().enter_duration(Duration::from_millis(200))
///                                                 .enter_curve(curves::EASE_OUT))
///                 .child(SizedBox::new().width(320).height(180))
///                 .show();
///
/// handle.dismiss();
/// ```
pub struct Modal<W = RequiredChild> {
    child: W,
    barrier_color: Color,
    alignment: Alignment,
    animation: Option<ModalAnimation>,
    barrier_dismissible: bool,
    escape_dismissible: bool,
    scope: Option<ModalScope>,
    /// Where this widget was created, for an inspector.
    created_at: CreatedAt,
}

impl Default for Modal {
    #[track_caller]
    fn default() -> Self {
        Self::new()
    }
}

impl Modal {
    /// Creates a centered modal with a 45%-opaque black barrier.
    #[track_caller]
    pub fn new() -> Self {
        Self {
            created_at: CreatedAt::here(),
            child: RequiredChild,
            barrier_color: Color::BLACK.with_opacity(115),
            alignment: Alignment::MidCenter,
            animation: None,
            barrier_dismissible: true,
            escape_dismissible: true,
            scope: None,
        }
    }

    /// Sets the viewport-wide barrier color.
    pub fn barrier_color(mut self, barrier_color: Color) -> Self {
        self.barrier_color = barrier_color;
        self
    }

    /// Sets the content alignment within the viewport.
    pub fn alignment(mut self, alignment: Alignment) -> Self {
        self.alignment = alignment;
        self
    }

    /// Enables a paint-only enter and exit transition.
    pub fn animation(mut self, animation: ModalAnimation) -> Self {
        self.animation = Some(animation);
        self
    }

    /// Controls whether pressing outside the content dismisses the modal.
    pub fn barrier_dismissible(mut self, dismissible: bool) -> Self {
        self.barrier_dismissible = dismissible;
        self
    }

    /// Controls whether a pressed Escape key dismisses the modal.
    pub fn escape_dismissible(mut self, dismissible: bool) -> Self {
        self.escape_dismissible = dismissible;
        self
    }

    /// Gives the content what is provided where [`ModalScope::capture`] took
    /// `scope`.
    ///
    /// Without it the content is presented outside of the application's
    /// providers and finds none of them.
    pub fn scope(mut self, scope: ModalScope) -> Self {
        self.scope = Some(scope);
        self
    }

    /// Attaches the required modal content and completes this builder.
    pub fn child<W: Widget>(self, child: W) -> Modal<W> {
        Modal {
            created_at: self.created_at,
            child,
            barrier_color: self.barrier_color,
            alignment: self.alignment,
            animation: self.animation,
            barrier_dismissible: self.barrier_dismissible,
            escape_dismissible: self.escape_dismissible,
            scope: self.scope,
        }
    }

    /// Attaches and erases the required modal content.
    pub fn box_child<W: Widget + 'static>(self, child: W) -> AnyWidget {
        self.child(child).boxed()
    }
}

impl<W: Widget + 'static> Modal<W> {
    /// Presents this modal through the application-wide host immediately.
    ///
    /// Calls made before the first application frame are queued and presented
    /// as soon as the root host is built.
    pub fn show(self) -> ModalHandle {
        let animation = self.animation.clone();
        // A dialog is a mode even where its barrier is clear.
        host::show(
            animation,
            true,
            Box::new(move |ctx, id, timeline| self.to_raw_element(ctx, Some(id), timeline)),
        )
    }

    fn to_raw_element(
        self,
        ctx: &BuildContext,
        id: Option<ModalId>,
        timeline: Rc<RefCell<ModalTimeline>>,
    ) -> AnyElement {
        let barrier = Container::new()
            .color(self.barrier_color)
            .child(ZeroSizedBox)
            .to_element(ctx);
        let barrier = wrap_animated_content(
            barrier,
            (self.barrier_color.to_rgba().3 != 0)
                .then(|| self.animation.clone())
                .flatten(),
            timeline.clone(),
            false,
        );
        // The content is built and, later, rebuilt and repainted by the overlay,
        // which has no providers of its own, so it is given the scope each time.
        let content = match &self.scope {
            Some(scope) => scope.wrap(scope.with(ctx, |ctx| self.child.to_element(ctx))),
            None => self.child.to_element(ctx),
        };
        let child = wrap_animated_content(content, self.animation.clone(), timeline.clone(), true);
        RawModal {
            barrier,
            child,
            alignment: self.alignment,
            id,
            barrier_dismissible: self.barrier_dismissible,
            escape_dismissible: self.escape_dismissible,
            child_bounds: RefCell::new(None),
            lift: KeyboardLift::default(),
        }
        .boxed()
    }

    #[cfg(test)]
    pub(crate) fn animation_config(&self) -> Option<ModalAnimation> {
        self.animation.clone()
    }

    #[cfg(test)]
    pub(crate) fn alignment_value(&self) -> Alignment {
        self.alignment
    }

    #[cfg(test)]
    pub(crate) fn barrier_color_value(&self) -> Color {
        self.barrier_color
    }
}

impl<W: Widget + 'static> Widget for Modal<W> {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        let created_at = self.created_at;
        self.to_raw_element(ctx, None, Rc::new(RefCell::new(ModalTimeline::new_static())))
            .created_at(created_at)
    }

    fn name(&self) -> &'static str {
        "Modal"
    }
}

#[derive(Rebuildable)]
struct RawModal {
    barrier: AnyElement,
    child: AnyElement,
    alignment: Alignment,
    id: Option<ModalId>,
    barrier_dismissible: bool,
    escape_dismissible: bool,
    child_bounds: RefCell<Option<(Vec2d, Vec2d)>>,
    /// How far the content is moved up for a field in it that the on-screen keyboard would cover.
    lift: KeyboardLift,
}

impl Drawable for RawModal {
    fn update(&self, ctx: &BuildContext) {
        self.barrier.update(ctx);
        let (_, moved) = self.lift.tick(ctx.device_scale);
        let child_size = self.child.computed_size(ctx);
        let (offset_x, offset_y) = self.content_offset(ctx, child_size);
        if moved {
            let place = aimer_cupid::draw_cmd::Rect::new(offset_x, offset_y, child_size.width, child_size.height);
            aimer_widget::update_v2_render_node_geometry(self.child.id(), place, None);
        }
        let child_ctx = overlay_child_context(
            ctx,
            child_size,
            Vec2d {
                x: offset_x,
                y: offset_y,
            },
            &self.child_bounds,
        );
        ctx.canvas.save();
        ctx.canvas.translate(Vec2d {
            x: offset_x,
            y: offset_y,
        });
        {
            let _layer = self.lift.enter();
            self.child.update(&child_ctx);
        }
        ctx.canvas.restore();
        // A dialog that fits over the keyboard goes there as a whole, with its buttons.
        self.lift.follow(ctx, |room| {
            (child_size.height <= room).then(|| {
                let left = ResolvedSize {
                    width: ctx.parent_size.width,
                    height: ctx.parent_size.height - aimer_widget::keyboard_insets().bottom,
                };
                let (_, rest) = alignment_offset(self.alignment, ctx.parent_size, child_size);
                // Not under the status bar, unless that is where it was.
                let status_bar = aimer_widget::safe_area_insets().top.min(rest);
                rest - alignment_offset(self.alignment, left, child_size).1.max(status_bar)
            })
        });
    }

    fn can_paint(&self, _ctx: &BuildContext) -> bool {
        true
    }

    fn paint(&self, ctx: &BuildContext) {
        let canvas = aimer_canvas::Canvas::of(ctx);
        canvas.finish();
    }

    fn child_context_at<'a>(
        &self,
        ctx: &BuildContext<'a>,
        child: &dyn Element,
        child_index: usize,
    ) -> Option<BuildContext<'a>> {
        if child_index != 1 || !std::ptr::eq(child, self.child.as_ref()) {
            return None;
        }
        self.retained_child_layout(ctx)
            .map(|(_, _, child_context)| child_context)
    }

    fn child_geometry_at(
        &self,
        ctx: &BuildContext,
        child: &dyn Element,
        child_index: usize,
    ) -> Option<(aimer_cupid::draw_cmd::Rect, Option<aimer_cupid::draw_cmd::Rect>)> {
        if child_index != 1 || !std::ptr::eq(child, self.child.as_ref()) {
            return None;
        }
        let (size, offset, _) = self.retained_child_layout(ctx)?;
        Some((
            aimer_cupid::draw_cmd::Rect::new(offset.x, offset.y, size.width, size.height),
            None,
        ))
    }
}

impl EventElement for RawModal {
    fn event_tree_role(&self) -> aimer_widget::EventTreeRole {
        aimer_widget::EventTreeRole::IndexedHitTestBoundary
    }

    fn on_event(&self, event: &ElementEvent) -> EventResult {
        let dismiss = match event {
            ElementEvent::PointerDown(pointer) if self.barrier_dismissible && !self.contains_child(pointer.pos) => true,
            ElementEvent::KeyInput {
                key: NamedKey::Escape,
                action: KeyAction::Pressed,
                ..
            } if self.escape_dismissible => true,
            _ => false,
        };
        if dismiss && let Some(id) = self.id {
            host::dismiss(id);
        }
        EventResult::consumed()
    }
}

impl RawModal {
    /// Where the content is in the window, with the lift of this frame.
    fn content_offset(&self, ctx: &BuildContext, child_size: ResolvedSize) -> (f32, f32) {
        let (x, y) = alignment_offset(self.alignment, ctx.parent_size, child_size);
        (x, y - self.lift.lift())
    }

    fn contains_child(&self, position: Vec2d) -> bool {
        contains(&self.child_bounds, position)
    }

    fn retained_child_layout<'a>(&self, ctx: &BuildContext<'a>) -> Option<(ResolvedSize, Vec2d, BuildContext<'a>)> {
        if !ctx.device_scale.is_finite() || ctx.device_scale <= 0.0 {
            return None;
        }

        let child_size = self.child.computed_size(ctx);
        if !child_size.width.is_finite()
            || !child_size.height.is_finite()
            || child_size.width < 0.0
            || child_size.height < 0.0
        {
            return None;
        }
        let (offset_x, offset_y) = self.content_offset(ctx, child_size);
        if !offset_x.is_finite() || !offset_y.is_finite() {
            return None;
        }
        let offset = Vec2d {
            x: offset_x,
            y: offset_y,
        };

        // As in `overlay_child_context`: the content is a child of the viewport,
        // so `parent_size` stays the viewport's and a share of it is resolved
        // against that once, and not again against the content itself.
        let mut child_context = ctx.clone();
        child_context.set_parent_pos(Vec2d {
            x: ctx.parent_pos().x + offset.x,
            y: ctx.parent_pos().y + offset.y,
        });
        child_context.box_constraint = viewport_constraint(ctx);
        child_context.set_visible_rect(
            ctx.visible_rect()
                .map(|(x, y, width, height)| (x - offset.x, y - offset.y, width, height)),
        );
        Some((child_size, offset, child_context))
    }
}

impl LayoutElement for RawModal {
    fn size(&self) -> Option<Size> {
        None
    }

    fn computed_size(&self, ctx: &BuildContext) -> ResolvedSize {
        ctx.parent_size
    }

    fn content_size(&self, ctx: &BuildContext) -> ResolvedSize {
        ctx.parent_size
    }
}

impl VisitorElement for RawModal {
    fn visit_children<'a>(&'a self, visitor: &mut dyn FnMut(&'a dyn Element)) {
        visitor(self.barrier.as_ref());
        visitor(self.child.as_ref());
    }

    fn visit_retained_children<'a>(&'a self, visitor: &mut dyn FnMut(usize, &'a dyn Element)) {
        visitor(0, self.barrier.as_ref());
        visitor(1, self.child.as_ref());
    }

    fn event_children<'a>(&'a self, visitor: &mut dyn FnMut(&'a dyn Element)) {
        visitor(self.barrier.as_ref());
        visitor(self.child.as_ref());
    }
}

impl Element for RawModal {
    fn name(&self) -> &'static str {
        "Modal"
    }
}

fn alignment_offset(alignment: Alignment, parent: ResolvedSize, child: ResolvedSize) -> (f32, f32) {
    let remaining_width = (parent.width - child.width).max(0.0);
    let remaining_height = (parent.height - child.height).max(0.0);
    let x = match alignment {
        Alignment::TopLeft | Alignment::MidLeft | Alignment::BotLeft => 0.0,
        Alignment::TopCenter | Alignment::MidCenter | Alignment::BotCenter => remaining_width / 2.0,
        Alignment::TopRight | Alignment::MidRight | Alignment::BotRight => remaining_width,
    };
    let y = match alignment {
        Alignment::TopLeft | Alignment::TopCenter | Alignment::TopRight => 0.0,
        Alignment::MidLeft | Alignment::MidCenter | Alignment::MidRight => remaining_height / 2.0,
        Alignment::BotLeft | Alignment::BotCenter | Alignment::BotRight => remaining_height,
    };
    (x, y)
}
