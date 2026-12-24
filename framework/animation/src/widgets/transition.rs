use aimer_widget::CreatedAt;
use aimer_widget::{ContentHash, ContentHasher};
use std::cell::Cell;
use std::hash::Hash;

use aimer_attribute::position::Vec2d;
use aimer_attribute::size::{ResolvedSize, Size};
use aimer_events::element::ElementEvent;
use aimer_widget::base::*;
use aimer_widget::{
    AnyElement, CompositorAnimationDecision, CompositorAnimationFrame, CompositorTransform, Drawable, Element,
    EventElement, EventResult, LayoutElement, Rebuildable, VisitorElement, Widget,
};

use crate::control::PlaybackWatch;
use crate::control::controller::AnimationController;
use crate::primitives::time::AnimInstant;

fn request_next_frame() {
    aimer_events::window::request_animation_frame();
}

/// Updates the child for one sampled frame and keeps the animation running.
///
/// The retained render tree applies the sampled transform and opacity to the
/// child's node, so nothing is drawn or transformed here.
#[inline]
fn update_transition_frame(ctx: &BuildContext, child: &dyn Element, frame: CompositorAnimationFrame) {
    child.update(ctx);
    if frame.active {
        request_next_frame();
    }
}

// ---------------------------------------------------------------------------
// FadeTransition
// ---------------------------------------------------------------------------

/// Animates the opacity of its child based on the controller's value.
///
/// At value `0.0` the child is fully transparent; at `1.0` it is fully opaque.
/// Values are clamped to that range for drawing. Layout and event behavior are
/// delegated to the child.
pub struct FadeTransition<T: Widget + 'static> {
    pub opacity: AnimationController,
    pub child: T,
    /// Where this widget was created, for an inspector.
    created_at: CreatedAt,
}

impl<T: Widget> FadeTransition<T> {
    /// Creates an opacity transition without starting or resetting `opacity`.
    #[track_caller]
    pub fn new(opacity: AnimationController, child: T) -> Self {
        Self {
            created_at: CreatedAt::here(),
            opacity,
            child,
        }
    }
}

impl<T: Widget + 'static> Widget for FadeTransition<T> {
    fn hash(&self) -> Option<ContentHash> {
        let mut hasher = ContentHasher::new::<Self>();
        self.opacity.hash(&mut hasher);
        hasher.write_child(self.child.hash());
        hasher.finish_hash()
    }

    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        let child = self.child.to_element(ctx);
        let controller = self.opacity.clone();
        let animating = Cell::new(self.opacity.is_animating());
        FadeTransitionElement {
            child,
            controller,
            animating,
        }
        .boxed()
        .created_at(self.created_at)
    }
}

macro_rules! impl_transition_element {
    ($name:ident, $debug:expr, $sample:expr) => {
        struct $name {
            child: AnyElement,
            controller: AnimationController,
            animating: Cell<bool>,
        }

        unsafe impl Send for $name {}
        unsafe impl Sync for $name {}

        impl Drawable for $name {
            fn update(&self, ctx: &BuildContext) {
                update_transition_frame(ctx, self.child.as_ref(), self.sample_frame(ctx));
            }

            #[inline]
            fn can_paint(&self, _ctx: &BuildContext) -> bool {
                true
            }

            #[inline]
            fn paint(&self, _ctx: &BuildContext) {}

            #[inline]
            fn update_retained(&self, ctx: &BuildContext) {
                self.child.update(ctx);
            }

            #[inline]
            fn sync_paint_geometry(&self, ctx: &BuildContext) {
                self.child.sync_paint_geometry(ctx);
            }

            #[inline]
            fn compositor_animation(&self, ctx: &BuildContext) -> CompositorAnimationDecision {
                let frame = self.sample_frame(ctx);
                if frame.valid {
                    CompositorAnimationDecision::Compositor(frame)
                } else {
                    CompositorAnimationDecision::Live(frame)
                }
            }
        }

        impl $name {
            #[inline]
            fn sample_frame(&self, ctx: &BuildContext) -> CompositorAnimationFrame {
                let progress = self.controller.tick(AnimInstant::now());
                let active = self.controller.is_animating();
                self.animating.set(active);
                ($sample)(ctx, progress, active)
            }
        }

        impl VisitorElement for $name {
            fn visit_children<'a>(&'a self, visitor: &mut dyn FnMut(&'a dyn Element)) {
                visitor(self.child.as_ref());
            }

            fn event_children<'a>(&'a self, visitor: &mut dyn FnMut(&'a dyn Element)) {
                visitor(self.child.as_ref());
            }
        }

        impl Element for $name {
            fn name(&self) -> &'static str {
                $debug
            }
        }

        impl EventElement for $name {
            fn event_tree_role(&self) -> aimer_widget::EventTreeRole {
                aimer_widget::EventTreeRole::IndexedHitTestBoundary
            }

            fn on_event(&self, event: &ElementEvent) -> EventResult {
                self.child.on_event(event)
            }
        }

        impl Rebuildable for $name {
            fn rebuild_if_dirty(&self, ctx: &BuildContext) {
                self.child.rebuild_if_dirty(ctx);
            }
        }

        impl LayoutElement for $name {
            fn pos(&self) -> Option<Vec2d> {
                self.child.pos()
            }
            fn size(&self) -> Option<Size> {
                self.child.size()
            }
            fn computed_size(&self, ctx: &BuildContext) -> ResolvedSize {
                self.child.computed_size(ctx)
            }
            fn content_size(&self, ctx: &BuildContext) -> ResolvedSize {
                self.child.content_size(ctx)
            }
            fn get_size_from_child(&self) -> Option<Size> {
                self.child.get_size_from_child()
            }
            /// Where the child is. A transition changes how its child is painted,
            /// not where it is laid out, and whoever measures the page it is the
            /// root of (a navigator's swipe zone, say) must find the child's bounds
            /// and not nothing.
            fn pos_start_end(&self) -> Option<(Vec2d, Vec2d)> {
                self.child.pos_start_end()
            }
            fn invalidate_layout(&self) {
                self.child.invalidate_layout();
            }
            #[inline]
            fn is_layout_stable(&self) -> bool {
                self.child.is_layout_stable()
            }
        }
    };
}

impl_transition_element!(
    FadeTransitionElement,
    "FadeTransitionElement",
    |_ctx: &BuildContext, v: f32, active: bool| {
        CompositorAnimationFrame::new(
            v,
            CompositorTransform::Identity,
            Some(v.clamp(0.0, 1.0)),
            None,
            active,
            v.is_finite(),
        )
    }
);

// ---------------------------------------------------------------------------
// SlideTransition
// ---------------------------------------------------------------------------

/// Animates a slide offset for its child.
///
/// The child is translated by `offset * (1.0 - controller_value)` pixels.
/// At value `0.0` the child is at the offset position; at `1.0` it is at its
/// natural position.
pub struct SlideTransition<T: Widget + 'static> {
    pub position: AnimationController,
    /// The offset direction in pixels at value 0.0. At value 1.0 the child is
    /// at (0,0).
    pub offset: (f32, f32),
    pub child: T,
    /// Where this widget was created, for an inspector.
    created_at: CreatedAt,
}

impl<T: Widget> SlideTransition<T> {
    /// Creates a slide transition from the pixel `offset` to the child's
    /// natural position, without starting or resetting `position`.
    #[track_caller]
    pub fn new(position: AnimationController, offset: (f32, f32), child: T) -> Self {
        Self {
            created_at: CreatedAt::here(),
            position,
            offset,
            child,
        }
    }
}

impl<T: Widget + 'static> Widget for SlideTransition<T> {
    fn hash(&self) -> Option<ContentHash> {
        let mut hasher = ContentHasher::new::<Self>();
        self.position.hash(&mut hasher);
        hasher.write_f32(self.offset.0);
        hasher.write_f32(self.offset.1);
        hasher.write_child(self.child.hash());
        hasher.finish_hash()
    }

    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        let child = self.child.to_element(ctx);
        let controller = self.position.clone();
        let animating = Cell::new(self.position.is_animating());
        let offset = self.offset;
        SlideTransitionElement {
            child,
            controller,
            animating,
            offset,
        }
        .boxed()
        .created_at(self.created_at)
    }
}

struct SlideTransitionElement {
    child: AnyElement,
    controller: AnimationController,
    animating: Cell<bool>,
    offset: (f32, f32),
}

unsafe impl Send for SlideTransitionElement {}
unsafe impl Sync for SlideTransitionElement {}

impl Drawable for SlideTransitionElement {
    fn update(&self, ctx: &BuildContext) {
        update_transition_frame(ctx, self.child.as_ref(), self.sample_frame(ctx));
    }

    #[inline]
    fn can_paint(&self, _ctx: &BuildContext) -> bool {
        true
    }

    #[inline]
    fn paint(&self, _ctx: &BuildContext) {}

    #[inline]
    fn update_retained(&self, ctx: &BuildContext) {
        self.child.update(ctx);
    }

    #[inline]
    fn sync_paint_geometry(&self, ctx: &BuildContext) {
        self.child.sync_paint_geometry(ctx);
    }

    #[inline]
    fn compositor_animation(&self, ctx: &BuildContext) -> CompositorAnimationDecision {
        let frame = self.sample_frame(ctx);
        if frame.valid {
            CompositorAnimationDecision::Compositor(frame)
        } else {
            CompositorAnimationDecision::Live(frame)
        }
    }
}

impl SlideTransitionElement {
    #[inline]
    fn sample_frame(&self, _ctx: &BuildContext) -> CompositorAnimationFrame {
        let progress = self.controller.tick(AnimInstant::now());
        let active = self.controller.is_animating();
        self.animating.set(active);

        let remaining = 1.0 - progress;
        let x = self.offset.0 * remaining;
        let y = self.offset.1 * remaining;
        let valid = progress.is_finite()
            && self.offset.0.is_finite()
            && self.offset.1.is_finite()
            && x.is_finite()
            && y.is_finite();
        CompositorAnimationFrame::new(
            progress,
            CompositorTransform::Translate { x, y },
            None,
            None,
            active,
            valid,
        )
    }
}

impl VisitorElement for SlideTransitionElement {
    fn visit_children<'a>(&'a self, visitor: &mut dyn FnMut(&'a dyn Element)) {
        visitor(self.child.as_ref());
    }

    fn event_children<'a>(&'a self, visitor: &mut dyn FnMut(&'a dyn Element)) {
        visitor(self.child.as_ref());
    }
}

impl Element for SlideTransitionElement {
    fn name(&self) -> &'static str {
        "SlideTransitionElement"
    }
}

impl EventElement for SlideTransitionElement {
    fn event_tree_role(&self) -> aimer_widget::EventTreeRole {
        aimer_widget::EventTreeRole::IndexedHitTestBoundary
    }

    fn on_event(&self, event: &ElementEvent) -> EventResult {
        self.child.on_event(event)
    }
}

impl Rebuildable for SlideTransitionElement {
    fn rebuild_if_dirty(&self, ctx: &BuildContext) {
        self.child.rebuild_if_dirty(ctx);
    }
}

impl LayoutElement for SlideTransitionElement {
    fn pos(&self) -> Option<Vec2d> {
        self.child.pos()
    }
    fn size(&self) -> Option<Size> {
        self.child.size()
    }
    fn computed_size(&self, ctx: &BuildContext) -> ResolvedSize {
        self.child.computed_size(ctx)
    }
    fn content_size(&self, ctx: &BuildContext) -> ResolvedSize {
        self.child.content_size(ctx)
    }
    fn get_size_from_child(&self) -> Option<Size> {
        self.child.get_size_from_child()
    }
    /// Where the child is laid out; the transition only changes how it is painted.
    fn pos_start_end(&self) -> Option<(Vec2d, Vec2d)> {
        self.child.pos_start_end()
    }
    fn invalidate_layout(&self) {
        self.child.invalidate_layout();
    }

    #[inline]
    fn is_layout_stable(&self) -> bool {
        self.child.is_layout_stable()
    }
}

// ---------------------------------------------------------------------------
// ScaleTransition
// ---------------------------------------------------------------------------

/// Animates uniform scale for its child based on the controller's value.
///
/// A value of `1.0` is the child's natural size. The drawing transform is
/// centered in the current box constraints; layout itself is unchanged.
pub struct ScaleTransition<T: Widget + 'static> {
    pub scale: AnimationController,
    pub child: T,
    /// Where this widget was created, for an inspector.
    created_at: CreatedAt,
}

impl<T: Widget> ScaleTransition<T> {
    /// Creates a centered scale transition without starting or resetting
    /// `scale`.
    #[track_caller]
    pub fn new(scale: AnimationController, child: T) -> Self {
        Self {
            created_at: CreatedAt::here(),
            scale,
            child,
        }
    }
}

impl<T: Widget + 'static> Widget for ScaleTransition<T> {
    fn hash(&self) -> Option<ContentHash> {
        let mut hasher = ContentHasher::new::<Self>();
        self.scale.hash(&mut hasher);
        hasher.write_child(self.child.hash());
        hasher.finish_hash()
    }

    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        let child = self.child.to_element(ctx);
        let controller = self.scale.clone();
        let animating = Cell::new(self.scale.is_animating());
        ScaleTransitionElement {
            child,
            controller,
            animating,
        }
        .boxed()
        .created_at(self.created_at)
    }
}

struct ScaleTransitionElement {
    child: AnyElement,
    controller: AnimationController,
    animating: Cell<bool>,
}

unsafe impl Send for ScaleTransitionElement {}
unsafe impl Sync for ScaleTransitionElement {}

impl Drawable for ScaleTransitionElement {
    fn update(&self, ctx: &BuildContext) {
        update_transition_frame(ctx, self.child.as_ref(), self.sample_frame(ctx));
    }

    #[inline]
    fn can_paint(&self, _ctx: &BuildContext) -> bool {
        true
    }

    #[inline]
    fn paint(&self, _ctx: &BuildContext) {}

    #[inline]
    fn update_retained(&self, ctx: &BuildContext) {
        self.child.update(ctx);
    }

    #[inline]
    fn sync_paint_geometry(&self, ctx: &BuildContext) {
        self.child.sync_paint_geometry(ctx);
    }

    #[inline]
    fn compositor_animation(&self, ctx: &BuildContext) -> CompositorAnimationDecision {
        let frame = self.sample_frame(ctx);
        if frame.valid {
            CompositorAnimationDecision::Compositor(frame)
        } else {
            CompositorAnimationDecision::Live(frame)
        }
    }
}

impl ScaleTransitionElement {
    #[inline]
    fn sample_frame(&self, ctx: &BuildContext) -> CompositorAnimationFrame {
        let progress = self.controller.tick(AnimInstant::now());
        let active = self.controller.is_animating();
        self.animating.set(active);

        let cx = ctx.box_constraint.max_width / 2.0;
        let cy = ctx.box_constraint.max_height / 2.0;
        let valid = progress.is_finite() && cx.is_finite() && cy.is_finite();
        CompositorAnimationFrame::new(
            progress,
            CompositorTransform::Scale {
                sx: progress,
                sy: progress,
                origin_x: cx,
                origin_y: cy,
            },
            None,
            None,
            active,
            valid,
        )
    }
}

impl VisitorElement for ScaleTransitionElement {
    fn visit_children<'a>(&'a self, visitor: &mut dyn FnMut(&'a dyn Element)) {
        visitor(self.child.as_ref());
    }

    fn event_children<'a>(&'a self, visitor: &mut dyn FnMut(&'a dyn Element)) {
        visitor(self.child.as_ref());
    }
}

impl Element for ScaleTransitionElement {
    fn name(&self) -> &'static str {
        "ScaleTransitionElement"
    }
}

impl EventElement for ScaleTransitionElement {
    fn event_tree_role(&self) -> aimer_widget::EventTreeRole {
        aimer_widget::EventTreeRole::IndexedHitTestBoundary
    }

    fn on_event(&self, event: &ElementEvent) -> EventResult {
        self.child.on_event(event)
    }
}

impl Rebuildable for ScaleTransitionElement {
    fn rebuild_if_dirty(&self, ctx: &BuildContext) {
        self.child.rebuild_if_dirty(ctx);
    }
}

impl LayoutElement for ScaleTransitionElement {
    fn pos(&self) -> Option<Vec2d> {
        self.child.pos()
    }
    fn size(&self) -> Option<Size> {
        self.child.size()
    }
    fn computed_size(&self, ctx: &BuildContext) -> ResolvedSize {
        self.child.computed_size(ctx)
    }
    fn content_size(&self, ctx: &BuildContext) -> ResolvedSize {
        self.child.content_size(ctx)
    }
    fn get_size_from_child(&self) -> Option<Size> {
        self.child.get_size_from_child()
    }
    /// Where the child is laid out; the transition only changes how it is painted.
    fn pos_start_end(&self) -> Option<(Vec2d, Vec2d)> {
        self.child.pos_start_end()
    }
    fn invalidate_layout(&self) {
        self.child.invalidate_layout();
    }

    #[inline]
    fn is_layout_stable(&self) -> bool {
        self.child.is_layout_stable()
    }
}

// ---------------------------------------------------------------------------
// RotationTransition
// ---------------------------------------------------------------------------

/// Animates rotation for its child based on the controller's value.
///
/// By default, a controller value of 0.0 means 0 turns and a value of 1.0
/// means one full turn (2π radians). Use [`Self::turn_range`] when the
/// transition should cover a different range, such as a disclosure chevron's
/// 0.0 to -0.25 turns.
pub struct RotationTransition<T: Widget + 'static> {
    pub turns: AnimationController,
    begin_turns: f32,
    end_turns: f32,
    pub child: T,
    /// Where this widget was created, for an inspector.
    created_at: CreatedAt,
}

impl<T: Widget> RotationTransition<T> {
    /// Creates a centered rotation transition without starting or resetting
    /// `turns`.
    #[track_caller]
    pub fn new(turns: AnimationController, child: T) -> Self {
        Self {
            created_at: CreatedAt::here(),
            turns,
            begin_turns: 0.0,
            end_turns: 1.0,
            child,
        }
    }

    /// Sets the rotation range, in full turns, represented by controller
    /// values 0.0 and 1.0.
    ///
    /// Negative values rotate counterclockwise. For example,
    /// `turn_range(0.0, -0.25)` rotates a child 90° counterclockwise as the
    /// controller advances.
    #[inline]
    pub fn turn_range(mut self, begin_turns: f32, end_turns: f32) -> Self {
        self.begin_turns = begin_turns;
        self.end_turns = end_turns;
        self
    }
}

impl<T: Widget + 'static> Widget for RotationTransition<T> {
    fn hash(&self) -> Option<ContentHash> {
        let mut hasher = ContentHasher::new::<Self>();
        self.turns.hash(&mut hasher);
        hasher.write_f32(self.begin_turns);
        hasher.write_f32(self.end_turns);
        hasher.write_child(self.child.hash());
        hasher.finish_hash()
    }

    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        let child = self.child.to_element(ctx);
        let controller = self.turns.clone();
        let animating = Cell::new(self.turns.is_animating());
        RotationTransitionElement {
            child,
            controller,
            begin_turns: self.begin_turns,
            end_turns: self.end_turns,
            animating,
            watch: PlaybackWatch::default(),
        }
        .boxed()
        .created_at(self.created_at)
    }
}

struct RotationTransitionElement {
    child: AnyElement,
    controller: AnimationController,
    begin_turns: f32,
    end_turns: f32,
    animating: Cell<bool>,
    watch: PlaybackWatch,
}

unsafe impl Send for RotationTransitionElement {}
unsafe impl Sync for RotationTransitionElement {}

impl Drawable for RotationTransitionElement {
    // The rotation follows the controller, so it is repeatable only at rest. The
    // flag covers the walk that notices the controller has stopped.
    #[inline]
    fn reusable_walk(&self) -> bool {
        !self.controller.is_animating() && !self.animating.get()
    }

    fn update(&self, ctx: &BuildContext) {
        let frame = self.sample_frame(ctx);
        self.watch.walked(&self.controller);
        update_transition_frame(ctx, self.child.as_ref(), frame);
    }

    #[inline]
    fn can_paint(&self, _ctx: &BuildContext) -> bool {
        true
    }

    #[inline]
    fn paint(&self, _ctx: &BuildContext) {}

    #[inline]
    fn update_retained(&self, ctx: &BuildContext) {
        self.watch.walked(&self.controller);
        self.child.update(ctx);
    }

    #[inline]
    fn sync_paint_geometry(&self, ctx: &BuildContext) {
        self.child.sync_paint_geometry(ctx);
    }

    #[inline]
    fn compositor_animation(&self, ctx: &BuildContext) -> CompositorAnimationDecision {
        let frame = self.sample_frame(ctx);
        if frame.valid {
            CompositorAnimationDecision::Compositor(frame)
        } else {
            CompositorAnimationDecision::Live(frame)
        }
    }
}

impl RotationTransitionElement {
    #[inline]
    fn sample_frame(&self, ctx: &BuildContext) -> CompositorAnimationFrame {
        let progress = self.controller.tick(AnimInstant::now());
        let active = self.controller.is_animating();
        self.animating.set(active);

        self.frame_at(ctx, progress, active)
    }

    #[inline]
    fn frame_at(&self, ctx: &BuildContext, progress: f32, active: bool) -> CompositorAnimationFrame {
        let turns = interpolate_turns(self.begin_turns, self.end_turns, progress);
        let angle = turns * std::f32::consts::TAU;
        let cx = ctx.box_constraint.max_width / 2.0;
        let cy = ctx.box_constraint.max_height / 2.0;
        let valid = progress.is_finite()
            && self.begin_turns.is_finite()
            && self.end_turns.is_finite()
            && angle.is_finite()
            && cx.is_finite()
            && cy.is_finite();
        CompositorAnimationFrame::new(
            progress,
            CompositorTransform::Rotate {
                radians: angle,
                origin_x: cx,
                origin_y: cy,
            },
            None,
            None,
            active,
            valid,
        )
    }
}

#[inline]
fn interpolate_turns(begin_turns: f32, end_turns: f32, progress: f32) -> f32 {
    begin_turns + (end_turns - begin_turns) * progress
}

impl VisitorElement for RotationTransitionElement {
    fn visit_children<'a>(&'a self, visitor: &mut dyn FnMut(&'a dyn Element)) {
        visitor(self.child.as_ref());
    }

    fn event_children<'a>(&'a self, visitor: &mut dyn FnMut(&'a dyn Element)) {
        visitor(self.child.as_ref());
    }
}

impl Element for RotationTransitionElement {
    fn name(&self) -> &'static str {
        "RotationTransitionElement"
    }
}

impl EventElement for RotationTransitionElement {
    fn event_tree_role(&self) -> aimer_widget::EventTreeRole {
        aimer_widget::EventTreeRole::IndexedHitTestBoundary
    }

    fn on_event(&self, event: &ElementEvent) -> EventResult {
        self.child.on_event(event)
    }
}

impl Rebuildable for RotationTransitionElement {
    fn rebuild_if_dirty(&self, ctx: &BuildContext) {
        self.child.rebuild_if_dirty(ctx);
    }
}

impl LayoutElement for RotationTransitionElement {
    fn pos(&self) -> Option<Vec2d> {
        self.child.pos()
    }
    fn size(&self) -> Option<Size> {
        self.child.size()
    }
    fn computed_size(&self, ctx: &BuildContext) -> ResolvedSize {
        self.child.computed_size(ctx)
    }
    fn content_size(&self, ctx: &BuildContext) -> ResolvedSize {
        self.child.content_size(ctx)
    }
    fn get_size_from_child(&self) -> Option<Size> {
        self.child.get_size_from_child()
    }
    /// Where the child is laid out; the transition only changes how it is painted.
    fn pos_start_end(&self) -> Option<(Vec2d, Vec2d)> {
        self.child.pos_start_end()
    }
    fn invalidate_layout(&self) {
        self.child.invalidate_layout();
    }

    #[inline]
    fn is_layout_stable(&self) -> bool {
        self.child.is_layout_stable()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitives::curve::curves;
    use crate::widgets::test_frame_requester;
    use aimer_attribute::BoxConstraint;

    struct TestWidget;

    struct TestElement;

    impl Drawable for TestElement {
        fn update(&self, _ctx: &BuildContext) {}
    }

    impl EventElement for TestElement {}

    impl LayoutElement for TestElement {}

    impl Rebuildable for TestElement {}

    impl VisitorElement for TestElement {}

    impl Element for TestElement {
        fn name(&self) -> &'static str {
            "TestElement"
        }
    }

    impl Widget for TestWidget {
        fn to_element(self, _ctx: &BuildContext) -> AnyElement {
            TestElement.boxed()
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn dummy_async_handle() -> tokio::runtime::Handle {
        static RUNTIME: std::sync::OnceLock<tokio::runtime::Runtime> = std::sync::OnceLock::new();
        let runtime = RUNTIME.get_or_init(|| {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap()
        });
        let _guard = runtime.enter();
        tokio::runtime::Handle::current()
    }

    fn dummy_build_context() -> BuildContext<'static> {
        let canvas = {
            let leaked: &'static aimer_canvas::InnerCanvas = Box::leak(Box::new(aimer_canvas::InnerCanvas::new()));
            aimer_canvas::FrameCanvas::new(leaked)
        };
        let mut context = BuildContext::new(
            canvas,
            ResolvedSize {
                width: 64.0,
                height: 64.0,
            },
            1.0,
            Default::default(),
            Default::default(),
            WindowHandle::headless(Default::default(), 1.0),
            #[cfg(not(target_arch = "wasm32"))]
            dummy_async_handle(),
        );
        context.box_constraint = BoxConstraint {
            min_width: 0.0,
            min_height: 0.0,
            max_width: 64.0,
            max_height: 64.0,
        };
        context
    }

    fn controller() -> AnimationController {
        let controller = AnimationController::with_millis(100, curves::LINEAR);
        controller.forward_from_first_tick();
        controller
    }

    /// A child that has been laid out: it knows where it is.
    const BOUNDS: (Vec2d, Vec2d) = (Vec2d { x: 10.0, y: 20.0 }, Vec2d { x: 110.0, y: 220.0 });

    struct PlacedWidget;

    struct PlacedElement;

    impl Drawable for PlacedElement {
        fn update(&self, _ctx: &BuildContext) {}
    }

    impl EventElement for PlacedElement {}

    impl LayoutElement for PlacedElement {
        fn pos_start_end(&self) -> Option<(Vec2d, Vec2d)> {
            Some(BOUNDS)
        }
    }

    impl Rebuildable for PlacedElement {}

    impl VisitorElement for PlacedElement {}

    impl Element for PlacedElement {
        fn name(&self) -> &'static str {
            "PlacedElement"
        }
    }

    impl Widget for PlacedWidget {
        fn to_element(self, _ctx: &BuildContext) -> AnyElement {
            PlacedElement.boxed()
        }
    }

    #[test]
    fn every_transition_reports_where_its_child_is() {
        // A host that measures the page it presents, such as the navigator's swipe
        // zone, asks the page's root for its bounds. A transition wrapping the
        // root is transparent to layout, so it has to answer with its child's.
        let ctx = dummy_build_context();
        let bounds = Some(BOUNDS);

        assert_eq!(
            FadeTransition::new(controller(), PlacedWidget)
                .to_element(&ctx)
                .pos_start_end(),
            bounds
        );
        assert_eq!(
            SlideTransition::new(controller(), (10.0, 10.0), PlacedWidget)
                .to_element(&ctx)
                .pos_start_end(),
            bounds
        );
        assert_eq!(
            ScaleTransition::new(controller(), PlacedWidget)
                .to_element(&ctx)
                .pos_start_end(),
            bounds
        );
        assert_eq!(
            RotationTransition::new(controller(), PlacedWidget)
                .to_element(&ctx)
                .pos_start_end(),
            bounds
        );
    }

    #[test]
    fn rotation_transition_interpolates_a_custom_turn_range() {
        assert_eq!(interpolate_turns(0.0, -0.25, 0.0), 0.0);
        assert_eq!(interpolate_turns(0.0, -0.25, 0.5), -0.125);
        assert_eq!(interpolate_turns(0.0, -0.25, 1.0), -0.25);
    }

    #[test]
    fn a_valid_sample_goes_to_the_compositor_and_an_invalid_one_stays_live() {
        let ctx = dummy_build_context();

        let controller = AnimationController::with_millis(100, curves::LINEAR);
        controller.set_value(0.5);
        let element = FadeTransition::new(controller, TestWidget).to_element(&ctx);
        assert!(matches!(
            element.compositor_animation(&ctx),
            CompositorAnimationDecision::Compositor(frame) if frame.valid
        ));

        let controller = AnimationController::with_millis(100, curves::LINEAR);
        controller.set_value(f32::NAN);
        let element = FadeTransition::new(controller, TestWidget).to_element(&ctx);
        assert!(matches!(
            element.compositor_animation(&ctx),
            CompositorAnimationDecision::Live(frame) if !frame.valid
        ));
    }

    fn assert_defers_next_frame(widget: impl Widget + 'static) {
        test_frame_requester::reset();
        let ctx = dummy_build_context();
        let element = widget.to_element(&ctx);

        element.update(&ctx);

        assert_eq!(test_frame_requester::count(), 1);
        assert!(!ctx.window().take_redraw_request());
    }

    #[test]
    #[cfg(not(target_os = "ios"))]
    fn active_explicit_transitions_defer_their_next_frame_request() {
        test_frame_requester::install();

        assert_defers_next_frame(FadeTransition::new(controller(), TestWidget));
        assert_defers_next_frame(SlideTransition::new(controller(), (10.0, 10.0), TestWidget));
        assert_defers_next_frame(ScaleTransition::new(controller(), TestWidget));
        assert_defers_next_frame(RotationTransition::new(controller(), TestWidget));
    }
}
