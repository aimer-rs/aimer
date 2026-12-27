use aimer_widget::CreatedAt;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use aimer_attribute::bounds::Bounds;
use aimer_attribute::position::Vec2d;
use aimer_attribute::size::{ResolvedSize, Size};
use aimer_container::{Container, ZeroSizedBox};
use aimer_events::element::{ElementEvent, KeyAction, NamedKey};
use aimer_macro::Rebuildable;
use aimer_widget::SafeAreaInsets;
use aimer_widget::base::{BuildContext, Color};
use aimer_widget::{
    AnyElement, AnyWidget, Drawable, Element, EventElement, EventResult, LayoutElement, RequiredChild, VisitorElement,
    Widget,
};

use crate::anchor::AnchorHandle;
use crate::animated_content::wrap_animated_content;
use crate::host::{self, ModalHandle, ModalId, ModalTimeline};
use crate::paint::{contains, overlay_child_context, viewport_constraint};
use crate::placement::{FloatingAlign, FloatingSide, OverflowPolicy, PlacementSpec};
use crate::scope::ModalScope;
use crate::{ModalAnimation, resolve_placement};

/// Displays content pinned to an [`crate::Anchor`] above the entire
/// application render tree.
///
/// `Floating` is the anchored placement primitive of the framework: it reuses
/// the same overlay entry stack as [`crate::Modal`] — and therefore the same
/// stacking order, pointer routing, `Escape` handling and enter/exit
/// animation — but resolves its position from the anchor rectangle instead of
/// the viewport. Dropdown menus, tooltips, selects and context menus are meant
/// to be composed from it rather than to reimplement it.
///
/// The panel is re-positioned on every frame, so it keeps following its anchor
/// while the anchor moves, resizes or scrolls. When the resolved position would
/// leave the viewport, the configured [`OverflowPolicy`] flips the panel to the
/// opposite side or slides it back inside.
///
/// Unlike a modal, the barrier defaults to [`Color::Transparent`]: the content
/// below stays visible while pointer presses outside the panel still dismiss
/// it.
///
/// # Example
///
/// ```rust
/// use aimer_container::SizedBox;
/// use aimer_modal::{Anchor, AnchorHandle, Floating, FloatingAlign, FloatingSide};
///
/// let anchor = AnchorHandle::new();
/// let _trigger = Anchor::new().handle(anchor.clone())
///                             .child(SizedBox::new().width(120).height(32));
///
/// let handle = Floating::new().anchor(anchor)
///                             .side(FloatingSide::Bottom)
///                             .align(FloatingAlign::Start)
///                             .gap(4.0)
///                             .child(SizedBox::new().width(180).height(240))
///                             .show();
///
/// handle.dismiss();
/// ```
pub struct Floating<W = RequiredChild> {
    child: W,
    anchor: AnchorHandle,
    placement: PlacementSpec,
    barrier_color: Color,
    animation: Option<ModalAnimation>,
    barrier_dismissible: bool,
    escape_dismissible: bool,
    on_escape: Option<Rc<dyn Fn()>>,
    press_through: Option<Rc<dyn Fn(Vec2d) -> bool>>,
    viewport_margin: f32,
    respect_safe_area: bool,
    scope: Option<ModalScope>,
    /// Where this widget was created, for an inspector.
    created_at: CreatedAt,
}

impl Default for Floating {
    #[track_caller]
    fn default() -> Self {
        Self::new()
    }
}

impl Floating {
    /// Creates a panel placed below an untracked anchor, with a transparent
    /// barrier that dismisses on an outside press or `Escape`.
    #[inline]
    #[track_caller]
    pub fn new() -> Self {
        Self {
            created_at: CreatedAt::here(),
            child: RequiredChild,
            anchor: AnchorHandle::new(),
            placement: PlacementSpec::new(),
            barrier_color: Color::Transparent,
            animation: None,
            barrier_dismissible: true,
            escape_dismissible: true,
            on_escape: None,
            press_through: None,
            viewport_margin: 0.0,
            respect_safe_area: true,
            scope: None,
        }
    }

    /// Gives the panel what is provided where [`ModalScope::capture`] took
    /// `scope`.
    ///
    /// Without it the panel is presented outside of the application's
    /// providers and finds none of them.
    #[inline]
    pub fn scope(mut self, scope: ModalScope) -> Self {
        self.scope = Some(scope);
        self
    }

    /// Pins the panel to the rectangle reported by `anchor`.
    #[inline]
    pub fn anchor(mut self, anchor: AnchorHandle) -> Self {
        self.anchor = anchor;
        self
    }

    /// Replaces the whole placement request at once.
    #[inline]
    pub fn placement(mut self, placement: PlacementSpec) -> Self {
        self.placement = placement;
        self
    }

    /// Sets the preferred side of the anchor.
    #[inline]
    pub fn side(mut self, side: FloatingSide) -> Self {
        self.placement = self.placement.side(side);
        self
    }

    /// Sets the cross-axis alignment against the anchor.
    #[inline]
    pub fn align(mut self, align: FloatingAlign) -> Self {
        self.placement = self.placement.align(align);
        self
    }

    /// Sets the distance kept between the anchor and the panel.
    #[inline]
    pub fn gap(mut self, gap: f32) -> Self {
        self.placement = self.placement.gap(gap);
        self
    }

    /// Sets an additional translation applied to the resolved position.
    #[inline]
    pub fn offset(mut self, offset: Vec2d) -> Self {
        self.placement = self.placement.offset(offset);
        self
    }

    /// Sets what happens when the panel does not fit inside the viewport.
    #[inline]
    pub fn overflow(mut self, overflow: OverflowPolicy) -> Self {
        self.placement = self.placement.overflow(overflow);
        self
    }

    /// Sets the viewport-wide barrier color.
    #[inline]
    pub fn barrier_color(mut self, barrier_color: Color) -> Self {
        self.barrier_color = barrier_color;
        self
    }

    /// Enables a paint-only enter and exit transition.
    #[inline]
    pub fn animation(mut self, animation: ModalAnimation) -> Self {
        self.animation = Some(animation);
        self
    }

    /// Controls whether pressing outside the panel dismisses it.
    #[inline]
    pub fn barrier_dismissible(mut self, dismissible: bool) -> Self {
        self.barrier_dismissible = dismissible;
        self
    }

    /// Controls whether a pressed Escape key dismisses the panel.
    #[inline]
    pub fn escape_dismissible(mut self, dismissible: bool) -> Self {
        self.escape_dismissible = dismissible;
        self
    }

    /// Calls `on_escape` when the Escape key is what dismisses the panel, before it goes.
    ///
    /// Escape is the panel's and does not reach its content, so this is how a
    /// panel that applies what is done in it as it is done takes it back: a
    /// press outside of it keeps what was done.
    #[inline]
    pub fn on_escape(mut self, on_escape: impl Fn() + 'static) -> Self {
        self.on_escape = Some(Rc::new(on_escape));
        self
    }

    /// Lets a press outside the panel reach what is under it where `press_through`
    /// says so, in the logical pixels of the window.
    ///
    /// The press still dismisses the panel. Without this it does only that, and what is
    /// under the finger needs a second one. It is for what the panel is about and leaves
    /// in sight, such as the knobs of the selection that a callout belongs to: answer
    /// `false` for anything that does not take the pointer itself.
    #[inline]
    pub fn press_through(mut self, press_through: impl Fn(Vec2d) -> bool + 'static) -> Self {
        self.press_through = Some(Rc::new(press_through));
        self
    }

    /// Sets a margin the panel keeps from every edge of the viewport.
    ///
    /// It is folded into the region the system already reserves, so it only
    /// applies where the system asks for less: a panel is held off the bare
    /// window edge without being pushed twice away from a status bar.
    ///
    /// In logical pixels, like [`Floating::gap`].
    #[inline]
    pub fn viewport_margin(mut self, margin: f32) -> Self {
        self.viewport_margin = if margin.is_finite() && margin > 0.0 {
            margin
        } else {
            0.0
        };
        self
    }

    /// Controls whether the panel stays out of the region the system draws
    /// over.
    ///
    /// On by default, and it is what keeps a panel out of the status bar, the
    /// notch and the home indicator — where a press never reaches the
    /// application at all. Turn it off only for content that is *meant* to run
    /// under them, such as a full-bleed backdrop.
    #[inline]
    pub fn respect_safe_area(mut self, respect: bool) -> Self {
        self.respect_safe_area = respect;
        self
    }

    /// Attaches the required panel content and completes this builder.
    #[inline]
    pub fn child<W: Widget>(self, child: W) -> Floating<W> {
        Floating {
            created_at: self.created_at,
            child,
            anchor: self.anchor,
            placement: self.placement,
            barrier_color: self.barrier_color,
            animation: self.animation,
            barrier_dismissible: self.barrier_dismissible,
            escape_dismissible: self.escape_dismissible,
            on_escape: self.on_escape,
            press_through: self.press_through,
            viewport_margin: self.viewport_margin,
            respect_safe_area: self.respect_safe_area,
            scope: self.scope,
        }
    }

    /// Attaches and erases the required panel content.
    #[inline]
    pub fn box_child<W: Widget + 'static>(self, child: W) -> AnyWidget {
        self.child(child).boxed()
    }
}

impl<W: Widget + 'static> Floating<W> {
    /// Presents this panel through the application-wide host immediately.
    ///
    /// Calls made before the first application frame are queued and presented
    /// as soon as the root host is built.
    pub fn show(self) -> ModalHandle {
        let animation = self.animation.clone();
        host::show(
            animation,
            self.barrier_color.to_rgba().3 != 0,
            Box::new(move |ctx, id, timeline| self.to_raw_element(ctx, Some(id), timeline)),
        )
    }

    fn to_raw_element(
        self,
        ctx: &BuildContext,
        id: Option<ModalId>,
        timeline: Rc<RefCell<ModalTimeline>>,
    ) -> AnyElement {
        let barrier_animation = (self.barrier_color.to_rgba().3 != 0)
            .then(|| self.animation.clone())
            .flatten();
        let barrier = Container::new()
            .color(self.barrier_color)
            .child(ZeroSizedBox)
            .to_element(ctx);
        let animate_barrier = barrier_animation.is_some();
        let barrier = wrap_animated_content(barrier, barrier_animation, timeline.clone(), false);
        // The content is rebuilt and repainted by the overlay, which has no
        // providers of its own, so it is given the scope each time.
        let content = match &self.scope {
            Some(scope) => scope.wrap(scope.with(ctx, |ctx| self.child.to_element(ctx))),
            None => self.child.to_element(ctx),
        };
        let child = wrap_animated_content(content, self.animation.clone(), timeline.clone(), true);
        RawFloating {
            barrier,
            animate_barrier,
            timeline,
            last_barrier_progress: Cell::new(f32::NAN),
            child,
            anchor: self.anchor.clone(),
            placement: self.placement,
            id,
            barrier_dismissible: self.barrier_dismissible,
            escape_dismissible: self.escape_dismissible,
            on_escape: self.on_escape,
            press_through: self.press_through,
            viewport_margin: self.viewport_margin,
            respect_safe_area: self.respect_safe_area,
            child_bounds: RefCell::new(None),
            placed: Cell::new(Vec2d::default()),
        }
        .boxed()
    }

    /// Returns the handle this panel is pinned to.
    #[inline]
    pub fn anchor_value(&self) -> AnchorHandle {
        self.anchor.clone()
    }

    /// Returns the placement request resolved on every frame.
    #[inline]
    pub fn placement_value(&self) -> PlacementSpec {
        self.placement
    }

    /// Returns the barrier color painted below the panel.
    #[inline]
    pub fn barrier_color_value(&self) -> Color {
        self.barrier_color
    }

    #[cfg(test)]
    pub(crate) fn animation_config(&self) -> Option<ModalAnimation> {
        self.animation.clone()
    }
}

impl<W: Widget + 'static> Widget for Floating<W> {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        let created_at = self.created_at;
        self.to_raw_element(ctx, None, Rc::new(RefCell::new(ModalTimeline::new_static())))
            .created_at(created_at)
    }

    fn name(&self) -> &'static str {
        "Floating"
    }
}

#[derive(Rebuildable)]
struct RawFloating {
    barrier: AnyElement,
    animate_barrier: bool,
    timeline: Rc<RefCell<ModalTimeline>>,
    last_barrier_progress: Cell<f32>,
    child: AnyElement,
    anchor: AnchorHandle,
    placement: PlacementSpec,
    id: Option<ModalId>,
    barrier_dismissible: bool,
    escape_dismissible: bool,
    on_escape: Option<Rc<dyn Fn()>>,
    press_through: Option<Rc<dyn Fn(Vec2d) -> bool>>,
    viewport_margin: f32,
    respect_safe_area: bool,
    child_bounds: RefCell<Option<(Vec2d, Vec2d)>>,
    /// Where the panel was drawn last.
    placed: Cell<Vec2d>,
}

impl RawFloating {
    /// Returns the anchor rectangle in the painted coordinate space.
    ///
    /// An anchor that has never been painted collapses to the viewport
    /// origin, which places the panel in the top-left corner instead of an
    /// arbitrary position.
    fn anchor_bounds(&self, ctx: &BuildContext) -> Bounds {
        self.anchor
            .bounds()
            .unwrap_or_else(|| Bounds::new(ctx.parent_pos().x, ctx.parent_pos().y, 0.0, 0.0))
    }

    /// Returns this frame's placement request, in the painted coordinate space.
    ///
    /// A gap of `8.0` is eight logical pixels on every screen, the unit the
    /// anchor, the panel and the viewport are in too.
    ///
    /// The region the system reserves is read per frame rather than captured at
    /// build time, because a rotation moves it without rebuilding anything.
    fn frame_placement(&self, ctx: &BuildContext) -> PlacementSpec {
        let system = if self.respect_safe_area {
            // A panel under the on-screen keyboard is no more use than one under the status bar.
            let mut system = aimer_widget::safe_area_insets();
            system.bottom = system.bottom.max(aimer_widget::keyboard_insets().bottom);
            system
        } else {
            SafeAreaInsets::ZERO
        };
        let reserved = reserved_edges(system, self.viewport_margin, self.placement.safe_area_value());
        let offset = self.placement.offset_value();
        self.placement
            .gap(self.placement.gap_value())
            .offset(Vec2d {
                x: offset.x,
                y: offset.y,
            })
            .safe_area(reserved)
    }

    /// Moves the panel in the retained tree if it is drawn somewhere else than before.
    ///
    /// The keyboard, or an anchor on a page that rises with it, moves the panel without a
    /// layout that would carry it there.
    fn place(&self, offset: Vec2d, size: ResolvedSize) {
        if self.placed.replace(offset) != offset {
            let place = aimer_cupid::draw_cmd::Rect::new(offset.x, offset.y, size.width, size.height);
            aimer_widget::update_v2_render_node_geometry(self.child.id(), place, None);
        }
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
        let placement = resolve_placement(
            self.frame_placement(ctx),
            self.anchor_bounds(ctx),
            child_size,
            ctx.parent_size,
        );
        let offset = Vec2d {
            x: placement.origin.x - ctx.parent_pos().x,
            y: placement.origin.y - ctx.parent_pos().y,
        };
        if !offset.x.is_finite() || !offset.y.is_finite() {
            return None;
        }

        // As in `overlay_child_context`: the panel is a child of the viewport,
        // so what it resolves a share of is the viewport, once.
        let mut child_ctx = ctx.clone();
        child_ctx.set_parent_pos(Vec2d {
            x: ctx.parent_pos().x + offset.x,
            y: ctx.parent_pos().y + offset.y,
        });
        child_ctx.box_constraint = viewport_constraint(ctx);
        child_ctx.set_visible_rect(
            ctx.visible_rect()
                .map(|(x, y, width, height)| (x - offset.x, y - offset.y, width, height)),
        );
        Some((child_size, offset, child_ctx))
    }
}

/// Merges the three reservations a panel has to respect — the system's, the
/// panel's own margin and whatever its spec already asked for — by keeping the
/// largest of each edge.
///
/// Adding them would push a panel twice away from a status bar that already
/// leaves room for the margin.
fn reserved_edges(system: SafeAreaInsets, margin: f32, requested: SafeAreaInsets) -> SafeAreaInsets {
    system.max(SafeAreaInsets::all(margin)).max(requested)
}

impl Drawable for RawFloating {
    fn update(&self, ctx: &BuildContext) {
        self.barrier.update(ctx);
        let child_size = self.child.computed_size(ctx);
        let placement = resolve_placement(
            self.frame_placement(ctx),
            self.anchor_bounds(ctx),
            child_size,
            ctx.parent_size,
        );
        let offset = Vec2d {
            x: placement.origin.x - ctx.parent_pos().x,
            y: placement.origin.y - ctx.parent_pos().y,
        };
        self.place(offset, child_size);
        let child_ctx = overlay_child_context(ctx, child_size, offset, &self.child_bounds);
        ctx.canvas.save();
        ctx.canvas.translate(offset);
        self.child.update(&child_ctx);
        ctx.canvas.restore();
    }

    fn can_paint(&self, _ctx: &BuildContext) -> bool {
        true
    }

    fn paint(&self, ctx: &BuildContext) {
        let canvas = aimer_canvas::Canvas::of(ctx);
        canvas.finish();
    }

    fn update_retained(&self, ctx: &BuildContext) {
        // The barrier and hosted content have their own retained nodes. Keep
        // the barrier's full-window background out of compatibility painting
        // when a child such as a menu only changes a local row list.
        let barrier_animation_needs_sync = if self.animate_barrier {
            let (progress, active) = {
                let timeline = self.timeline.borrow();
                (timeline.progress(), timeline.is_active())
            };
            let changed = self.last_barrier_progress.replace(progress) != progress;
            active || changed
        } else {
            false
        };
        if barrier_animation_needs_sync {
            self.barrier.update(ctx);
        }
        if let Some((size, offset, child_ctx)) = self.retained_child_layout(ctx) {
            self.place(offset, size);
            ctx.canvas.save();
            ctx.canvas.translate(offset);
            self.child.update(&child_ctx);
            ctx.canvas.restore();
        } else {
            self.update(ctx);
        }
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

impl EventElement for RawFloating {
    fn event_tree_role(&self) -> aimer_widget::EventTreeRole {
        aimer_widget::EventTreeRole::IndexedHitTestBoundary
    }

    fn on_event(&self, event: &ElementEvent) -> EventResult {
        let dismiss = match event {
            ElementEvent::PointerDown(pointer)
                if self.barrier_dismissible && !contains(&self.child_bounds, pointer.pos) =>
            {
                if self.press_through.as_ref().is_some_and(|through| through(pointer.pos)) {
                    host::let_press_through();
                }
                true
            }
            ElementEvent::KeyInput {
                key: NamedKey::Escape,
                action: KeyAction::Pressed,
                ..
            } if self.escape_dismissible => {
                if let Some(on_escape) = &self.on_escape {
                    on_escape();
                }
                true
            }
            _ => false,
        };
        if dismiss && let Some(id) = self.id {
            host::dismiss(id);
        }
        EventResult::consumed()
    }
}

impl LayoutElement for RawFloating {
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

impl VisitorElement for RawFloating {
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

impl Element for RawFloating {
    fn name(&self) -> &'static str {
        "Floating"
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use aimer_animation::curves;
    use aimer_container::ZeroSizedBox;

    use super::*;
    use crate::anchor::Anchor;

    #[test]
    fn a_new_panel_hangs_below_its_anchor_behind_a_transparent_barrier() {
        let floating = Floating::new().child(ZeroSizedBox);

        assert_eq!(floating.barrier_color_value(), Color::Transparent);
        assert_eq!(floating.placement_value().side_value(), FloatingSide::Bottom);
        assert_eq!(floating.placement_value().align_value(), FloatingAlign::Start);
        assert_eq!(floating.placement_value().overflow_value(), OverflowPolicy::Flip);
    }

    #[test]
    fn configuration_survives_child_attachment() {
        let anchor = Anchor::new().child(ZeroSizedBox).handle_value();
        let animation = ModalAnimation::new()
            .enter_duration(Duration::from_millis(120))
            .enter_curve(curves::EASE_OUT);
        let floating = Floating::new()
            .anchor(anchor.clone())
            .side(FloatingSide::Right)
            .align(FloatingAlign::Center)
            .gap(6.0)
            .offset(Vec2d { x: 2.0, y: -3.0 })
            .overflow(OverflowPolicy::Shift)
            .barrier_color(Color::BLACK.with_opacity(40))
            .animation(animation.clone())
            .child(ZeroSizedBox);

        assert_eq!(floating.anchor_value(), anchor);
        assert_eq!(floating.placement_value().side_value(), FloatingSide::Right);
        assert_eq!(floating.placement_value().align_value(), FloatingAlign::Center);
        assert_eq!(floating.placement_value().gap_value(), 6.0);
        assert_eq!(floating.placement_value().offset_value(), Vec2d { x: 2.0, y: -3.0 });
        assert_eq!(floating.placement_value().overflow_value(), OverflowPolicy::Shift);
        assert_eq!(floating.barrier_color_value(), Color::BLACK.with_opacity(40));
        assert_eq!(floating.animation_config(), Some(animation));
    }

    #[test]
    fn a_margin_only_applies_where_the_system_reserves_less() {
        let reserved = reserved_edges(SafeAreaInsets::new(0.0, 59.0, 0.0, 34.0), 8.0, SafeAreaInsets::ZERO);

        assert_eq!(reserved.top, 59.0);
        assert_eq!(reserved.bottom, 34.0);
        assert_eq!(reserved.left, 8.0);
        assert_eq!(reserved.right, 8.0);
    }

    #[test]
    fn a_spec_that_reserves_more_than_the_system_keeps_its_own_edge() {
        let reserved = reserved_edges(
            SafeAreaInsets::new(0.0, 20.0, 0.0, 0.0),
            0.0,
            SafeAreaInsets::new(0.0, 100.0, 0.0, 0.0),
        );

        assert_eq!(reserved.top, 100.0);
    }

    #[test]
    fn a_panel_that_ignores_the_safe_area_still_keeps_its_margin() {
        let panel = Floating::new()
            .respect_safe_area(false)
            .viewport_margin(12.0)
            .child(ZeroSizedBox);

        assert!(!panel.respect_safe_area);
        assert_eq!(
            reserved_edges(SafeAreaInsets::ZERO, panel.viewport_margin, SafeAreaInsets::ZERO).top,
            12.0
        );
    }

    #[test]
    fn a_nonsense_margin_reserves_nothing() {
        let panel = Floating::new().viewport_margin(f32::NAN).child(ZeroSizedBox);

        assert_eq!(panel.viewport_margin, 0.0);
    }

    #[test]
    fn a_whole_placement_spec_can_replace_the_individual_setters() {
        let spec = PlacementSpec::new()
            .side(FloatingSide::Top)
            .overflow(OverflowPolicy::Fixed);
        let floating = Floating::new().placement(spec).child(ZeroSizedBox);

        assert_eq!(floating.placement_value(), spec);
    }

    #[test]
    fn show_and_dismiss_enqueue_framework_commands_immediately() {
        host::reset_registry_for_test();

        let handle = Floating::new().child(ZeroSizedBox).show();
        assert_eq!(host::pending_command_count_for_test(), 1);

        assert!(handle.dismiss());
        assert!(!handle.dismiss());
        assert_eq!(host::pending_command_count_for_test(), 2);
    }
}
