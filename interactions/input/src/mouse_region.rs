use aimer_widget::CreatedAt;
use std::cell::Cell;
use std::rc::Rc;

use aimer_attribute::CacheBounds;
use aimer_events::element::{ElementEvent, PressureStage};
use aimer_events::pointer::PointerSource;
use aimer_events::window::request_animation_frame;
use aimer_widget::InteractionBounds;
use aimer_widget::base::*;
use aimer_widget::{
    AnyElement, AnyWidget, Drawable, Element, EventDispatchContext, EventElement, EventResult,
    EventTreeRole, LayoutElement, PointerKey, Rebuildable, RequiredChild, VisitorElement, Widget,
};

use crate::callback::{CallbackExecutor, VoidCallback};

/// Whether a mouse pointer is currently inside a [`MouseRegion`].
#[derive(Debug, Copy, Clone, Default)]
pub enum PointerState {
    /// The pointer is within the region's laid-out bounds.
    Inside,
    /// The pointer is outside the region's laid-out bounds.
    #[default]
    Outside,
}

/// A shared pointer state.
///
/// This is a type alias of `Rc<Cell<PointerState>>` and can be passed to
/// [`MouseRegion::current_state`] so other code can observe transitions.
pub type SharedPointerState = Rc<Cell<PointerState>>;

/// A callback for pointer activity, with the kind of pointer it came from.
pub type PointerActivityCallback = Rc<dyn Fn(PointerSource)>;

/// What a region calls when it is force-clicked, with where, in logical window coordinates.
pub type ForcePressCallback = Rc<dyn Fn(aimer_attribute::position::Vec2d)>;

/// A region's callback for the force click of a pressure-sensitive trackpad, and how deep the press that is going on has
/// got: a deep press is one force click, however many reports of its pressure there are.
pub(crate) struct ForcePress {
    callback: ForcePressCallback,
    stage: Cell<PressureStage>,
}

impl ForcePress {
    pub(crate) fn new(callback: ForcePressCallback) -> Self {
        Self { callback, stage: Cell::new(PressureStage::None) }
    }
}

/// A transparent widget that tracks mouse hover over its child.
///
/// Touch events do not change hover state. Enter and exit callbacks run only on
/// actual state transitions; asynchronous callbacks are currently ignored. The
/// default cursor is unchanged and the initial state is
/// [`PointerState::Outside`].
///
/// # Example
///
/// ```
/// use aimer_input::mouse_region::MouseRegion;
/// use aimer_text::Text;
///
/// let region = MouseRegion::new().cursor(winit::window::CursorIcon::Pointer)
///                                .on_hover_enter(|| println!("entered"))
///                                .child(Text::new("Hover me"));
/// ```
pub struct MouseRegion<W = RequiredChild> {
    pub on_hover_enter: VoidCallback,
    pub on_hover_exit: VoidCallback,
    pub on_pointer_activity: Option<PointerActivityCallback>,
    pub on_force_press: Option<ForcePressCallback>,
    pub cursor: Option<winit::window::CursorIcon>,
    pub current_state: SharedPointerState,
    pub cached_bounds: CacheBounds,
    pub child: W,
    /// Where this widget was created, for an inspector.
    created_at: CreatedAt,
}

impl Default for MouseRegion {
    #[track_caller]
    fn default() -> Self {
        Self::new()
    }
}

impl MouseRegion {
    /// Creates a region with no-op callbacks, no cursor override, and outside
    /// pointer state.
    #[track_caller]
    pub fn new() -> Self {
        Self {
            created_at: CreatedAt::here(),
            on_hover_enter: VoidCallback::default(),
            on_hover_exit: VoidCallback::default(),
            on_pointer_activity: None,
            on_force_press: None,
            cursor: None,
            current_state: Rc::new(Cell::new(PointerState::Outside)),
            cached_bounds: CacheBounds::new(),
            child: RequiredChild,
        }
    }
}

impl<W> MouseRegion<W> {
    /// Sets the callback fired when the mouse transitions from outside to
    /// inside the child bounds.
    pub fn on_hover_enter(mut self, on_hover_enter: impl Into<VoidCallback>) -> Self {
        self.on_hover_enter = on_hover_enter.into();
        self
    }

    /// Sets the callback fired when the mouse transitions from inside to
    /// outside the child bounds.
    pub fn on_hover_exit(mut self, on_hover_exit: impl Into<VoidCallback>) -> Self {
        self.on_hover_exit = on_hover_exit.into();
        self
    }

    /// Sets a callback fired for every pointer move or press inside the
    /// region, from a mouse, a pen or a finger, with the pointer's source.
    ///
    /// Unlike hover, this reports touch too, and keeps firing while the
    /// pointer moves inside: a video player uses it to show its controls on
    /// any activity and to tell a touch screen from a mouse. The event still
    /// reaches the child; the callback only observes it.
    pub fn on_pointer_activity(mut self, on_pointer_activity: impl Fn(PointerSource) + 'static) -> Self {
        self.on_pointer_activity = Some(Rc::new(on_pointer_activity));
        self
    }

    /// Sets what is called when the region is force-clicked: the trackpad is pressed down hard in it, which a macOS Force
    /// Touch trackpad reports as a deep stage. It is called once for each deep press, with where the pointer is, and
    /// again only after the press has been let go.
    ///
    /// A widget inside the region that takes the pressure comes first, and then this is not called. The event is taken
    /// when this is called, so that what is behind the region does not also act on it.
    pub fn on_force_press(mut self, on_force_press: impl Fn(aimer_attribute::position::Vec2d) + 'static) -> Self {
        self.on_force_press = Some(Rc::new(on_force_press));
        self
    }

    /// Sets the cursor shown while the mouse is inside the region.
    ///
    /// Pass `None` to leave the cursor unchanged. On exit, a configured cursor
    /// resets to the platform default.
    pub fn cursor(mut self, cursor: impl Into<Option<winit::window::CursorIcon>>) -> Self {
        self.cursor = cursor.into();
        self
    }

    /// Replaces the shared cell in which hover transitions are recorded.
    pub fn current_state(mut self, current_state: SharedPointerState) -> Self {
        self.current_state = current_state;
        self
    }

    /// Supplies the terminal child and returns a statically typed region.
    ///
    /// Existing callbacks, cursor, and shared state are preserved. A region
    /// without a child is only an intermediate builder and does not
    /// implement [`Widget`].
    pub fn child<C: Widget>(self, child: C) -> MouseRegion<C> {
        MouseRegion {
            created_at: self.created_at,
            on_hover_enter: self.on_hover_enter,
            on_hover_exit: self.on_hover_exit,
            on_pointer_activity: self.on_pointer_activity,
            on_force_press: self.on_force_press,
            cursor: self.cursor,
            current_state: self.current_state,
            cached_bounds: self.cached_bounds,
            child,
        }
    }

    /// Supplies the terminal child and erases the completed region's concrete
    /// type.
    ///
    /// This is exactly equivalent to `self.child(child).boxed()`, combining
    /// [`MouseRegion::child`] with [`Widget::boxed`]. Use it when branching
    /// APIs need one [`AnyWidget`] return type despite using different
    /// concrete child types.
    pub fn box_child<C: Widget + 'static>(self, child: C) -> AnyWidget {
        self.child(child).boxed()
    }
}

impl<W: Widget + 'static> Widget for MouseRegion<W> {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        let child = self.child.to_element(ctx);
        RawMouseRegion {
            on_hover_enter: self.on_hover_enter.clone(),
            on_hover_exit: self.on_hover_exit.clone(),
            on_pointer_activity: self.on_pointer_activity.clone(),
            on_force_press: self.on_force_press.clone().map(ForcePress::new),
            cursor: self.cursor,
            current_state: self.current_state.clone(),
            cached_bounds: seeded_interaction_bounds(&self.cached_bounds),
            window: ctx.window().clone(),
            cursor_claim: aimer_utils::cursor::CursorClaim::new(),
            child,
        }
        .boxed()
        .created_at(self.created_at)
    }
}

/// ##### A transparent wrapper that tracks the mouse hover state.
///
/// `MouseRegion` only responds to mouse-originated pointer events — touch
/// input is ignored for hover purposes. It writes to a shared
/// `Rc<Cell<PointerState>>` so that a child element (e.g. `GestureDetector`)
/// can read the hover state for decoration switching without knowing about
/// `MouseRegion` at all.
///
/// Event dispatch is handled manually: `event_children` returns empty so that
/// the region's handler runs first, then the child is forwarded through the
/// parent [`aimer_widget::EventDispatchContext`]. This keeps capture and path
/// state shared with the enclosing dispatcher.
pub struct RawMouseRegion<E: Element> {
    pub(crate) on_hover_enter: VoidCallback,
    pub(crate) on_hover_exit: VoidCallback,
    pub(crate) on_pointer_activity: Option<PointerActivityCallback>,
    pub(crate) on_force_press: Option<ForcePress>,
    pub(crate) cursor: Option<winit::window::CursorIcon>,
    pub(crate) current_state: Rc<Cell<PointerState>>,
    pub(crate) cached_bounds: InteractionBounds,
    pub(crate) child: E,
    pub(crate) window: WindowHandle,
    /// Taken when this region set its icon. Leaving gives the default cursor
    /// back only if the claim is still the latest, so a neighbour that set its
    /// own icon first is not undone by this region being told it left late.
    pub(crate) cursor_claim: aimer_utils::cursor::CursorClaim,
}

impl<E: Element> RawMouseRegion<E> {
    /// Fires one hover callback.
    ///
    /// The region holds no runtime handle of its own, so an async callback goes
    /// to whichever runtime the frame is being built on — which is how it
    /// reaches the application's. Before the spawning policy moved into
    /// [`CallbackExecutor::execute`] this arm did nothing at all, silently.
    #[inline]
    fn execute_void_callback(cb: &VoidCallback) {
        cb.execute(());
    }

    /// Reconcile the stored hover state with `is_inside`, firing the
    /// enter/exit callbacks, updating the cursor icon this region configures,
    /// and requesting a redraw so the decoration can update — all only on an
    /// actual transition, so the moves between two crossings cost nothing.
    ///
    /// Edge-triggering is what the frame budget rests on: pointer moves no
    /// longer buy a repaint each, so the one frame a hover decoration needs is
    /// scheduled here, by the move that crossed the edge. The same goes for
    /// the platform cursor — setting it per move was a syscall per mouse
    /// event; setting it per crossing is two per visit.
    ///
    /// This is shared by `on_event` (driven by pointer events) and `draw`
    /// (driven by the last-known cursor position). Evaluating it in `draw`
    /// is what keeps the hover state alive across rebuilds — e.g. after a
    /// click triggers a parent `set_state`, the region is rebuilt with a
    /// fresh `Outside` state and, without a new pointer event, would
    /// otherwise stay un-hovered until the mouse moved again.
    /// Restores the default cursor if this region's icon is still the one showing.
    ///
    /// The pointer can move straight onto another region, which is entered, and
    /// sets its icon, before this one is told it left; the default is not
    /// restored over that icon.
    #[inline]
    fn give_cursor_back(&self) {
        if self.cursor_claim.release() {
            self.window.set_cursor(winit::window::CursorIcon::Default);
        }
    }

    #[inline]
    fn sync_hover(&self, is_inside: bool) {
        if is_inside {
            if matches!(self.current_state.get(), PointerState::Outside) {
                if let Some(icon) = self.cursor {
                    self.window.set_cursor(icon);
                    self.cursor_claim.take();
                }
                aimer_utils::pointer_trace!(
                    "region enter, bounds {:?}",
                    self.cached_bounds.get_bounds()
                );
                Self::execute_void_callback(&self.on_hover_enter);
                self.current_state.set(PointerState::Inside);
                request_animation_frame()
            }
        } else if matches!(self.current_state.get(), PointerState::Inside) {
            self.give_cursor_back();
            aimer_utils::pointer_trace!(
                "region exit, bounds {:?}",
                self.cached_bounds.get_bounds()
            );
            Self::execute_void_callback(&self.on_hover_exit);
            self.current_state.set(PointerState::Outside);
            request_animation_frame()
        }
    }

    /// The pointer, for the one thing hover does with it: compare it with this region's bounds.
    ///
    /// Reported to the walk as a comparison with those bounds, so that a pointer gliding somewhere else
    /// does not make this subtree a different walk every frame: it is the same until the pointer reaches
    /// the region. Without bounds nothing is inside, and the pointer does not matter.
    #[inline]
    fn pointer_for_hover(&self, ctx: &BuildContext) -> Vec2d {
        match self.cached_bounds.get_bounds() {
            Some(bounds) => ctx.cursor_pos_in((bounds.x, bounds.y, bounds.width, bounds.height)),
            None => ctx.cursor_pos_unobserved(),
        }
    }

    /// Reconciles hover with the last-known cursor while painting.
    ///
    /// A region the cursor is over must not *start* hovering while a pointer
    /// capture is active. The pointer belongs to the capturing element then —
    /// a resize handle being dragged across a list, say — and the moves that
    /// carry it away from this region go to that element, not here. Nothing would
    /// ever end the hover, and the region stayed lit for good. Leaving a hover
    /// already begun is still reconciled, and the region enters on the first
    /// pointer move after the capture ends.
    #[inline]
    fn sync_hover_from_paint(&self, cursor: Vec2d) {
        if aimer_widget::mouse_region_hover_reconciliation_deferred() {
            return;
        }
        let inside = self.cached_bounds.is_inside(cursor.x, cursor.y);
        if inside
            && aimer_widget::pointer_capture_active()
            && matches!(self.current_state.get(), PointerState::Outside)
        {
            return;
        }
        self.sync_hover(inside);
    }
}

impl<E: Element> RawMouseRegion<E> {
    /// The pressure of the trackpad, at the cursor `pos`: the child comes first, and then the region takes the press
    /// that goes deep, once.
    fn handle_pressure<'dispatcher, 'tree>(
        &self,
        pos: Vec2d,
        stage: PressureStage,
        event: &ElementEvent,
        mut context: Option<&mut EventDispatchContext<'dispatcher, 'tree>>,
    ) -> EventResult {
        let inside = self.cached_bounds.is_inside(pos.x, pos.y);
        let result = match context.as_mut() {
            Some(context) if inside => context.dispatch_child(&self.child, pos, event),
            _ => EventResult::ignored(),
        };
        let Some(force) = &self.on_force_press else {
            return result;
        };
        // The depth is kept wherever the pointer is: a press that is held deep while the pointer leaves and comes back is
        // the press that began, and not another.
        let before = force.stage.replace(stage);
        // A press that the window saw go deep before this region was under the pointer is not its own, as it is not for a
        // text: what a force click opened is not clicked by the press that opened it.
        if inside
            && !result.is_consumed()
            && stage == PressureStage::Force
            && before != PressureStage::Force
            && PressureStage::previous() != PressureStage::Force
        {
            (force.callback)(pos);
            return EventResult::consumed();
        }
        result
    }

    fn handle_event<'dispatcher, 'tree>(
        &self,
        event: &ElementEvent,
        mut context: Option<&mut EventDispatchContext<'dispatcher, 'tree>>,
    ) -> EventResult {
        if let ElementEvent::Pressure { pos, stage, .. } = event {
            return self.handle_pressure(*pos, *stage, event, context);
        }
        let pointer = match event {
            ElementEvent::PointerDown(info)
            | ElementEvent::PointerUp(info)
            | ElementEvent::PointerMove(info) => Some(PointerKey::new(info.source, info.id)),
            ElementEvent::PointerExited(source, id) => Some(PointerKey::new(*source, *id)),
            _ => None,
        };
        let was_captured = pointer.is_some_and(|pointer| {
            context
                .as_ref()
                .is_some_and(|context| context.is_captured(pointer))
        });

        if matches!(event, ElementEvent::PointerExited(PointerSource::Mouse, _)) {
            self.give_cursor_back();
            self.sync_hover(false);
        }

        // A wheel has no position of its own: the dispatcher says where the pointer is. It is the child's when the pointer is over the
        // region, which is what lets a region hold something that scrolls.
        if matches!(event, ElementEvent::Scroll { .. }) {
            return match context.as_mut() {
                Some(context) => {
                    let at = context.position();
                    if self.cached_bounds.is_inside(at.x, at.y) {
                        context.dispatch_child(&self.child, at, event)
                    } else {
                        EventResult::ignored()
                    }
                }
                None => EventResult::ignored(),
            };
        }
        let pos = match event {
            ElementEvent::PointerDown(info)
            | ElementEvent::PointerUp(info)
            | ElementEvent::PointerMove(info) => info.pos,
            ElementEvent::PointerExited(_, _) | ElementEvent::Cancel => Vec2d::default(),
            _ => return EventResult::ignored(),
        };

        // An exit carries no position, only the placeholder origin above, which
        // a region at the corner of the window would find itself under and so
        // re-enter the moment it was told the pointer had gone.
        let is_inside = !matches!(event, ElementEvent::PointerExited(..))
            && self.cached_bounds.is_inside(pos.x, pos.y);

        let is_mouse = matches!(
            pointer,
            Some(PointerKey {
                source: PointerSource::Mouse,
                ..
            })
        );
        if is_mouse {
            self.sync_hover(is_inside);
        }
        if is_inside
            && let Some(on_activity) = self.on_pointer_activity.as_ref()
            && let ElementEvent::PointerMove(info) | ElementEvent::PointerDown(info) = event
        {
            on_activity(info.source);
        }
        if !is_inside && !was_captured && !matches!(event, ElementEvent::Cancel) {
            return EventResult::ignored();
        }
        let result = if let Some(context) = context.as_mut() {
            context.dispatch_child(&self.child, pos, event)
        } else {
            EventResult::ignored()
        };
        let is_captured = pointer.is_some_and(|pointer| {
            context
                .as_ref()
                .is_some_and(|context| context.is_captured(pointer))
        });
        let result = match event {
            // A child claiming a hover move is not a child changing pixels:
            // upgrading every consumed move to a redraw repainted the window
            // at input rate while the cursor merely crossed the UI. Whoever
            // changes state on a move schedules its own frame. A region with
            // an icon claims the move itself, because the application
            // restores the default cursor whenever a move goes unconsumed.
            ElementEvent::PointerMove(_) => {
                if is_mouse && is_inside && self.cursor.is_some() {
                    result.merge(EventResult::consumed())
                } else {
                    result
                }
            }
            _ if result.is_consumed() => result.with_redraw(),
            _ => result,
        };
        match (pointer, was_captured, is_captured) {
            (Some(pointer), false, true) => result.with_pointer_capture(pointer),
            (Some(pointer), true, false) => result.with_pointer_release(pointer),
            _ => result,
        }
    }
}

impl<E: Element + 'static> Rebuildable for RawMouseRegion<E> {
    #[inline]
    fn option_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    /// Keeps knowing whether the cursor is already inside.
    ///
    /// A region is usually built by a widget whose `build` runs again whenever
    /// its state changes, and a hover callback that changes that state, to fade
    /// a bar in or light a row, rebuilds it. A replacement that began as
    /// "outside" would find the cursor inside on its first frame, announce an
    /// enter the cursor made long before, and have its callback change the state
    /// again: the widget would rebuild every frame for as long as the cursor
    /// rested on it, and replace the elements under the cursor so that a press
    /// could never be released on the one it began on.
    ///
    /// The shared cell a caller passes to [`MouseRegion::current_state`] is
    /// already the same cell on both sides and is left alone.
    fn adopt_runtime_state_from(&self, old: &dyn Element) {
        let Some(old) = old
            .option_any()
            .and_then(|value| value.downcast_ref::<Self>())
        else {
            return;
        };
        if !Rc::ptr_eq(&self.current_state, &old.current_state) {
            self.current_state.set(old.current_state.get());
        }
        // The icon this region's predecessor set is still the one showing.
        self.cursor_claim.inherit(&old.cursor_claim);
        // A press that is deep when the region is built again is still the press that went deep.
        if let (Some(new), Some(old)) = (&self.on_force_press, &old.on_force_press) {
            new.stage.set(old.stage.get());
        }
    }
}

impl<E: Element> VisitorElement for RawMouseRegion<E> {
    fn visit_children<'b>(&'b self, visitor: &mut dyn FnMut(&'b dyn Element)) {
        visitor(&self.child);
    }


    fn event_children<'b>(&'b self, visitor: &mut dyn FnMut(&'b dyn Element)) {
        visitor(&self.child);
    }

    fn hit_test_children_at<'b>(&'b self, _pos: Vec2d, _visitor: &mut dyn FnMut(&'b dyn Element)) {}

    /// The region routes its child by hand, so the child is hidden from the
    /// hit-test view; an occluder inside it, a button with a background say, is
    /// still an occluder.
    fn occlusion_children_at<'b>(&'b self, _pos: Vec2d, visitor: &mut dyn FnMut(&'b dyn Element)) {
        visitor(&self.child);
    }
}

impl<E: Element + 'static> Element for RawMouseRegion<E> {
    fn name(&self) -> &'static str {
        "MouseRegion"
    }
}

impl<E: Element> EventElement for RawMouseRegion<E> {
    fn event_tree_role(&self) -> EventTreeRole {
        EventTreeRole::IndexedHitTestBoundary
    }

    fn on_event(&self, event: &ElementEvent) -> EventResult {
        self.handle_event(event, None)
    }

    fn on_event_with_context(
        &self,
        event: &ElementEvent,
        context: &mut EventDispatchContext<'_, '_>,
    ) -> EventResult {
        self.handle_event(event, Some(context))
    }
}

impl<E: Element> LayoutElement for RawMouseRegion<E> {
    fn layout(&self, ctx: &BuildContext) -> ResolvedSize {
        let size = self.child.layout(ctx);
        // Cache our own bounds from the canvas transform for hit-testing
        self.cached_bounds.measure(&ctx.canvas, ctx.scale, size.width, size.height);
        size
    }

    fn computed_size(&self, ctx: &BuildContext) -> ResolvedSize {
        self.child.computed_size(ctx)
    }

    fn event_tree_bounds(&self) -> Option<(Vec2d, Vec2d)> {
        None
    }
}

/// Starts an element's interaction bounds from the rectangle the widget was
/// built with, if it was given one. The rectangle is already in logical pixels.
fn seeded_interaction_bounds(seed: &CacheBounds) -> InteractionBounds {
    let bounds = InteractionBounds::new();
    if let Some(seed) = seed.get_bounds() {
        bounds.save(1.0, seed.x, seed.y, seed.width, seed.height);
    }
    bounds
}

impl<E: Element> Drawable for RawMouseRegion<E> {
    // `update` saves the child's bounds and compares the pointer with them. The
    // pointer is part of the context key and the region's place in the world is
    // part of the subtree key, so an identical key means an identical comparison.
    #[inline]
    fn reusable_walk(&self) -> bool {
        true
    }

    fn update(&self, ctx: &BuildContext<'_>) {
        let child_size = self.child.computed_size(ctx);
        self.cached_bounds.measure(&ctx.canvas, ctx.scale, child_size.width, child_size.height);
        self.sync_hover_from_paint(self.pointer_for_hover(ctx));
        self.child.update(ctx);
    }

    #[inline]
    fn paints_nothing(&self) -> bool {
        true
    }

    fn can_paint(&self, _ctx: &BuildContext) -> bool {
        true
    }

    fn paint(&self, ctx: &BuildContext) {
        let canvas = aimer_canvas::Canvas::of(ctx);
        canvas.finish();
    }

    /// The region hit-tests the border box its child reports, which can be
    /// larger than the content box the render node is laid out as.
    #[inline]
    fn interaction_size(&self, ctx: &BuildContext) -> Option<ResolvedSize> {
        Some(self.child.computed_size(ctx))
    }

    #[inline]
    fn adopt_interaction_source(&self, source: aimer_widget::InteractionSource) {
        self.cached_bounds.adopt(source);
    }

    #[inline]
    fn interaction_disagreement(
        &self,
    ) -> Option<aimer_widget::InteractionDisagreement> {
        self.cached_bounds.disagreement("MouseRegion")
    }

    fn sync_paint_geometry(&self, ctx: &BuildContext<'_>) {
        let child_size = self.child.computed_size(ctx);
        self.cached_bounds.measure(&ctx.canvas, ctx.scale, child_size.width, child_size.height);

        self.sync_hover_from_paint(self.pointer_for_hover(ctx));
        self.child.forward_paint_geometry(ctx);
    }
}

#[cfg(test)]
mod tests {
    use std::any::Any;

    use aimer_events::pointer::{PointerButton, PointerInfo};
    use aimer_widget::base::WindowHandle;
    use aimer_widget::{EventDispatcher, EventResult, PointerKey, Rebuildable};
    use winit::dpi::PhysicalSize;

    use super::*;

    struct TestElement;

    struct TestWidget;

    impl Widget for TestWidget {
        fn to_element(self, _ctx: &BuildContext) -> AnyElement {
            panic!("not needed for builder tests")
        }
    }

    impl VisitorElement for TestElement {}

    impl Element for TestElement {
        fn name(&self) -> &'static str {
            "TestElement"
        }
    }

    impl EventElement for TestElement {}
    impl LayoutElement for TestElement {}
    impl Drawable for TestElement {
        fn update(&self, _ctx: &BuildContext<'_>) {}
    }
    impl Rebuildable for TestElement {
        fn option_any(&self) -> Option<&dyn Any> {
            Some(self)
        }
    }

    struct ResultElement;

    impl VisitorElement for ResultElement {}

    impl Element for ResultElement {
        fn name(&self) -> &'static str {
            "ResultElement"
        }
    }

    impl EventElement for ResultElement {
        fn event_tree_role(&self) -> EventTreeRole {
            EventTreeRole::IndexedHitTestBoundary
        }

        fn on_event(&self, _event: &ElementEvent) -> EventResult {
            EventResult::consumed()
        }
    }

    impl LayoutElement for ResultElement {}
    impl Drawable for ResultElement {
        fn update(&self, _ctx: &BuildContext<'_>) {}
    }
    impl Rebuildable for ResultElement {}

    struct CapturingElement {
        events: Rc<Cell<usize>>,
    }

    impl VisitorElement for CapturingElement {}

    impl Element for CapturingElement {
        fn name(&self) -> &'static str {
            "CapturingElement"
        }
    }

    impl EventElement for CapturingElement {
        fn event_tree_role(&self) -> EventTreeRole {
            EventTreeRole::IndexedHitTestBoundary
        }

        fn on_event(&self, event: &ElementEvent) -> EventResult {
            self.events.set(self.events.get() + 1);
            match event {
                ElementEvent::PointerDown(info) => EventResult::consumed()
                    .with_pointer_capture(PointerKey::new(info.source, info.id)),
                ElementEvent::PointerUp(info) => EventResult::consumed()
                    .with_pointer_release(PointerKey::new(info.source, info.id)),
                _ => EventResult::consumed(),
            }
        }
    }

    impl LayoutElement for CapturingElement {}
    impl Drawable for CapturingElement {
        fn update(&self, _ctx: &BuildContext<'_>) {}
    }
    impl Rebuildable for CapturingElement {}

    #[test]
    fn builder_configures_mouse_region_before_child_is_added() {
        let current_state = Rc::new(Cell::new(PointerState::Inside));

        let region = MouseRegion::new()
            .on_hover_enter(|| {})
            .on_hover_exit(|| {})
            .cursor(winit::window::CursorIcon::Pointer)
            .current_state(current_state.clone())
            .child(TestWidget);

        assert_eq!(region.cursor, Some(winit::window::CursorIcon::Pointer));
        assert!(Rc::ptr_eq(&region.current_state, &current_state));
    }

    #[test]
    fn mouse_region_is_an_indexed_boundary_with_a_routed_child() {
        let events = Rc::new(Cell::new(0));
        let region = capturing_region(events);

        assert_eq!(
            region.event_tree_role(),
            aimer_widget::EventTreeRole::IndexedHitTestBoundary
        );
        assert_eq!(region.event_tree_bounds(), None);

        let mut event_children = 0;
        region.event_children(&mut |_| event_children += 1);
        assert_eq!(event_children, 1);
    }

    #[test]
    fn pointer_activity_reports_moves_and_presses_inside_with_their_source() {
        let seen = Rc::new(std::cell::RefCell::new(Vec::new()));
        let record = seen.clone();
        let bounds = InteractionBounds::new();
        bounds.save(1.0, 0.0, 0.0, 50.0, 50.0);
        let region = RawMouseRegion {
            on_hover_enter: VoidCallback::default(),
            on_hover_exit: VoidCallback::default(),
            on_pointer_activity: Some(Rc::new(move |source| record.borrow_mut().push(source))),
            on_force_press: None,
            cursor: None,
            current_state: Rc::new(Cell::new(PointerState::Outside)),
            cached_bounds: bounds,
            child: TestElement,
            window: WindowHandle::headless(PhysicalSize::new(100, 100), 1.0),
            cursor_claim: aimer_utils::cursor::CursorClaim::new(),
        };
        let at = |x: f32, source: PointerSource| {
            PointerInfo::new(aimer_attribute::position::Vec2d { x, y: 10.0 }, source, 1, PointerButton::Primary)
        };

        let _ = region.on_event(&ElementEvent::PointerMove(at(10.0, PointerSource::Mouse)));
        let _ = region.on_event(&ElementEvent::PointerDown(at(20.0, PointerSource::Touch)));
        let _ = region.on_event(&ElementEvent::PointerUp(at(20.0, PointerSource::Touch)));
        let _ = region.on_event(&ElementEvent::PointerMove(at(400.0, PointerSource::Mouse)));

        // A release is not new activity, and a move outside is not this
        // region's.
        assert_eq!(*seen.borrow(), vec![PointerSource::Mouse, PointerSource::Touch]);
    }

    /// A region over the top-left 50 by 50 that records where it is force-clicked.
    fn force_region() -> (RawMouseRegion<TestElement>, Rc<std::cell::RefCell<Vec<aimer_attribute::position::Vec2d>>>) {
        let seen = Rc::new(std::cell::RefCell::new(Vec::new()));
        let record = seen.clone();
        let region = RawMouseRegion {
            on_hover_enter: VoidCallback::default(),
            on_hover_exit: VoidCallback::default(),
            on_pointer_activity: None,
            on_force_press: Some(ForcePress::new(Rc::new(move |at| record.borrow_mut().push(at)))),
            cursor: None,
            current_state: Rc::new(Cell::new(PointerState::Outside)),
            cached_bounds: InteractionBounds::new(),
            child: TestElement,
            window: WindowHandle::headless(PhysicalSize::new(100, 100), 1.0),
            cursor_claim: aimer_utils::cursor::CursorClaim::new(),
        };
        region.cached_bounds.save(1.0, 0.0, 0.0, 50.0, 50.0);
        (region, seen)
    }

    fn press(x: f32, pressure: f32, stage: aimer_events::element::PressureStage) -> ElementEvent {
        ElementEvent::Pressure { pos: aimer_attribute::position::Vec2d { x, y: 10.0 }, pressure, stage }
    }

    #[test]
    fn a_force_press_calls_the_region_once_for_each_deep_press_with_where_it_was() {
        use aimer_events::element::PressureStage::{Click, Force, None as Off};
        let (region, seen) = force_region();

        // The press goes in: a click, and then deeper.
        assert!(!region.on_event(&press(10.0, 0.3, Click)).is_consumed(), "a click is not a force click");
        let deep = region.on_event(&press(12.0, 0.9, Force));
        assert!(deep.is_consumed(), "the region took it, so what is behind it does not");
        assert_eq!(*seen.borrow(), vec![aimer_attribute::position::Vec2d { x: 12.0, y: 10.0 }]);
        // It stays deep, and moves about in it: that is the same press.
        assert!(!region.on_event(&press(12.0, 1.0, Force)).is_consumed());
        let _ = region.on_event(&press(13.0, 0.95, Force));
        assert_eq!(seen.borrow().len(), 1);
        // Let go, and press again: another.
        let _ = region.on_event(&press(13.0, 0.0, Off));
        let _ = region.on_event(&press(14.0, 0.4, Click));
        let _ = region.on_event(&press(14.0, 0.9, Force));
        assert_eq!(seen.borrow().len(), 2);
        assert_eq!(seen.borrow()[1].x, 14.0);
    }

    #[test]
    fn a_press_that_went_deep_before_the_region_was_under_the_pointer_is_not_its_force_press() {
        use aimer_events::element::PressureStage::{Click, Force, None as Off};
        let (region, seen) = force_region();
        // The window saw the pad go deep, and the region is new under the pointer: what a force press opened.
        Force.record();
        assert!(!region.on_event(&press(10.0, 1.0, Force)).is_consumed());
        assert!(seen.borrow().is_empty());
        // Let go, and press deep again: that one is the region's.
        Off.record();
        let _ = region.on_event(&press(10.0, 0.0, Off));
        Click.record();
        let _ = region.on_event(&press(10.0, 0.4, Click));
        assert!(region.on_event(&press(10.0, 0.9, Force)).is_consumed());
        assert_eq!(seen.borrow().len(), 1);
        Off.record();
    }

    #[test]
    fn a_force_press_outside_the_region_is_not_the_regions_and_a_press_held_on_leaving_and_coming_back_is_not_a_new_one() {
        use aimer_events::element::PressureStage::{Click, Force};
        let (region, seen) = force_region();
        // Beside it: not its press.
        assert!(!region.on_event(&press(400.0, 1.0, Force)).is_consumed());
        assert!(seen.borrow().is_empty());
        let _ = region.on_event(&press(400.0, 0.2, Click));
        // Deep inside, the pointer is moved out and back with the press held.
        let _ = region.on_event(&press(10.0, 0.9, Force));
        assert_eq!(seen.borrow().len(), 1);
        let _ = region.on_event(&press(400.0, 0.9, Force));
        let _ = region.on_event(&press(20.0, 0.9, Force));
        assert_eq!(seen.borrow().len(), 1, "it is the press that began, not another");
    }

    #[test]
    fn a_region_with_no_force_press_leaves_the_pressure_alone() {
        use aimer_events::element::PressureStage::Force;
        let region = region_over(Rc::new(Cell::new(PointerState::Outside)));
        assert!(!region.on_event(&press(10.0, 1.0, Force)).is_consumed());
    }

    fn region_over(current_state: Rc<Cell<PointerState>>) -> RawMouseRegion<TestElement> {
        let region = RawMouseRegion {
            on_hover_enter: VoidCallback::default(),
            on_hover_exit: VoidCallback::default(),
            on_pointer_activity: None,
            on_force_press: None,
            cursor: None,
            current_state,
            cached_bounds: InteractionBounds::new(),
            child: TestElement,
            window: WindowHandle::headless(PhysicalSize::new(100, 100), 1.0),
            cursor_claim: aimer_utils::cursor::CursorClaim::new(),
        };
        region.cached_bounds.save(1.0, 0.0, 0.0, 50.0, 50.0);
        region
    }

    // A drag owns the pointer, so a list the dragged handle sweeps across must
    // not start hovering: the moves that leave it never reach it.
    #[test]
    fn painting_under_a_captured_pointer_does_not_start_a_hover() {
        let state = Rc::new(Cell::new(PointerState::Outside));
        let region = region_over(state.clone());
        aimer_widget::set_pointer_capture_active(true);

        region.sync_hover_from_paint(Vec2d { x: 10.0, y: 10.0 });
        assert!(matches!(state.get(), PointerState::Outside));

        aimer_widget::set_pointer_capture_active(false);
        region.sync_hover_from_paint(Vec2d { x: 10.0, y: 10.0 });
        assert!(matches!(state.get(), PointerState::Inside));
    }

    #[test]
    fn painting_under_a_captured_pointer_still_ends_a_hover() {
        let state = Rc::new(Cell::new(PointerState::Inside));
        let region = region_over(state.clone());
        aimer_widget::set_pointer_capture_active(true);

        region.sync_hover_from_paint(Vec2d { x: 10.0, y: 10.0 });
        assert!(
            matches!(state.get(), PointerState::Inside),
            "the region that owns the press stays hovered"
        );

        region.sync_hover_from_paint(Vec2d { x: 400.0, y: 400.0 });
        aimer_widget::set_pointer_capture_active(false);
        assert!(matches!(state.get(), PointerState::Outside));
    }

    #[test]
    fn pointer_exit_transitions_hover_state_without_a_synthetic_move() {
        let current_state = Rc::new(Cell::new(PointerState::Inside));
        let region = RawMouseRegion {
            on_hover_enter: VoidCallback::default(),
            on_hover_exit: VoidCallback::default(),
            on_pointer_activity: None,
            on_force_press: None,
            cursor: None,
            current_state: current_state.clone(),
            cached_bounds: InteractionBounds::new(),
            child: TestElement,
            window: WindowHandle::headless(PhysicalSize::new(100, 100), 1.0),
            cursor_claim: aimer_utils::cursor::CursorClaim::new(),
        };

        let _ = region.on_event(&ElementEvent::PointerExited(PointerSource::Mouse, 0));

        assert!(matches!(current_state.get(), PointerState::Outside));
    }

    #[test]
    fn forwards_the_child_event_result_without_losing_redraw() {
        let bounds = InteractionBounds::new();
        bounds.save(1.0, 0.0, 0.0, 100.0, 100.0);
        let region = RawMouseRegion {
            on_hover_enter: VoidCallback::default(),
            on_hover_exit: VoidCallback::default(),
            on_pointer_activity: None,
            on_force_press: None,
            cursor: None,
            current_state: Rc::new(Cell::new(PointerState::Outside)),
            cached_bounds: bounds,
            child: ResultElement.boxed(),
            window: WindowHandle::headless(PhysicalSize::new(100, 100), 1.0),
            cursor_claim: aimer_utils::cursor::CursorClaim::new(),
        }
        .boxed();

        let event = ElementEvent::PointerDown(PointerInfo::new(
            aimer_attribute::position::Vec2d { x: 10.0, y: 10.0 },
            PointerSource::Mouse,
            7,
            PointerButton::Primary,
        ));
        let result = EventDispatcher::new().dispatch(
            region.as_ref(),
            event.get_pointer_pos().unwrap(),
            &event,
        );

        assert!(result.is_consumed());
        assert!(result.needs_redraw());
    }

    #[test]
    fn a_wheel_over_the_region_reaches_its_child_and_one_beside_it_does_not() {
        // A region holds what scrolls, such as a card of documentation, and the wheel has to get through it: it is a boundary that
        // hands its child the events by itself, and what it did not name it dropped.
        let bounds = InteractionBounds::new();
        bounds.save(1.0, 0.0, 0.0, 100.0, 100.0);
        let region = RawMouseRegion {
            on_hover_enter: VoidCallback::default(),
            on_hover_exit: VoidCallback::default(),
            on_pointer_activity: None,
            on_force_press: None,
            cursor: None,
            current_state: Rc::new(Cell::new(PointerState::Outside)),
            cached_bounds: bounds,
            child: ResultElement.boxed(),
            window: WindowHandle::headless(PhysicalSize::new(100, 100), 1.0),
            cursor_claim: aimer_utils::cursor::CursorClaim::new(),
        }
        .boxed();
        let wheel = ElementEvent::Scroll {
            delta: aimer_attribute::position::Vec2d { x: 0.0, y: -12.0 },
            kind: aimer_events::element::ScrollDeltaKind::Pixel,
            phase: aimer_events::element::TouchPhase::Moved,
            is_direct_manipulation: false,
        };
        let over = EventDispatcher::new().dispatch(region.as_ref(), aimer_attribute::position::Vec2d { x: 10.0, y: 10.0 }, &wheel);
        assert!(over.is_consumed(), "the child had it");
        let beside = EventDispatcher::new().dispatch(region.as_ref(), aimer_attribute::position::Vec2d { x: 400.0, y: 400.0 }, &wheel);
        assert!(!beside.is_consumed(), "a wheel that is not over the region is not its child's");
    }

    // Regression for "moving the cursor pins a core": a child claiming a hover
    // move is not a child changing pixels. Inventing a redraw for every
    // consumed move repainted the whole window at input rate while the cursor
    // merely crossed the UI — whoever changes state on a move asks for its own
    // frame.
    #[test]
    fn a_consumed_hover_move_is_forwarded_without_inventing_a_redraw() {
        let bounds = InteractionBounds::new();
        bounds.save(1.0, 0.0, 0.0, 100.0, 100.0);
        let region = RawMouseRegion {
            on_hover_enter: VoidCallback::default(),
            on_hover_exit: VoidCallback::default(),
            on_pointer_activity: None,
            on_force_press: None,
            cursor: None,
            current_state: Rc::new(Cell::new(PointerState::Inside)),
            cached_bounds: bounds,
            child: ResultElement.boxed(),
            window: WindowHandle::headless(PhysicalSize::new(100, 100), 1.0),
            cursor_claim: aimer_utils::cursor::CursorClaim::new(),
        }
        .boxed();

        let event = ElementEvent::PointerMove(PointerInfo::new(
            aimer_attribute::position::Vec2d { x: 10.0, y: 10.0 },
            PointerSource::Mouse,
            7,
            PointerButton::Primary,
        ));
        let result = EventDispatcher::new().dispatch(
            region.as_ref(),
            event.get_pointer_pos().unwrap(),
            &event,
        );

        assert!(result.is_consumed());
        assert!(!result.needs_redraw(), "a hover claim is not a repaint");
    }

    // The icon a region sets survives only while the move is consumed: an
    // unconsumed move makes the application restore the platform default
    // cursor. So a region with an icon claims the hover move even when its
    // child ignores it — without asking for a frame, which is what used to
    // make the claim so expensive.
    #[test]
    fn a_cursor_region_claims_the_hover_move_its_icon_depends_on() {
        let bounds = InteractionBounds::new();
        bounds.save(1.0, 0.0, 0.0, 100.0, 100.0);
        let region = RawMouseRegion {
            on_hover_enter: VoidCallback::default(),
            on_hover_exit: VoidCallback::default(),
            on_pointer_activity: None,
            on_force_press: None,
            cursor: Some(winit::window::CursorIcon::Pointer),
            current_state: Rc::new(Cell::new(PointerState::Inside)),
            cached_bounds: bounds,
            child: TestElement,
            window: WindowHandle::headless(PhysicalSize::new(100, 100), 1.0),
            cursor_claim: aimer_utils::cursor::CursorClaim::new(),
        };

        let result = region.on_event(&ElementEvent::PointerMove(PointerInfo::new(
            aimer_attribute::position::Vec2d { x: 10.0, y: 10.0 },
            PointerSource::Mouse,
            7,
            PointerButton::Primary,
        )));

        assert!(
            result.is_consumed(),
            "the icon lives only while the move is claimed"
        );
        assert!(
            !result.needs_redraw(),
            "claiming the cursor repaints nothing"
        );
    }

    // The pointer can move straight from one region to the next, and the first is
    // then told it left only after the second has entered and set its icon. Its
    // reset to the default cursor must not undo the second's icon.
    #[test]
    fn a_region_left_late_does_not_take_back_the_cursor_its_neighbour_just_set() {
        let window = WindowHandle::headless(PhysicalSize::new(200, 100), 1.0);
        let region = |x: f32, icon| {
            let bounds = InteractionBounds::new();
            bounds.save(1.0, x, 0.0, 100.0, 100.0);
            RawMouseRegion {
                on_hover_enter: VoidCallback::default(),
                on_hover_exit: VoidCallback::default(),
                on_pointer_activity: None,
                on_force_press: None,
                cursor: Some(icon),
                current_state: Rc::new(Cell::new(PointerState::Outside)),
                cached_bounds: bounds,
                child: TestElement,
                window: window.clone(),
                cursor_claim: aimer_utils::cursor::CursorClaim::new(),
            }
        };
        let mouse_at = |x: f32| {
            ElementEvent::PointerMove(PointerInfo::new(
                aimer_attribute::position::Vec2d { x, y: 10.0 },
                PointerSource::Mouse,
                7,
                PointerButton::Primary,
            ))
        };
        let left = ElementEvent::PointerExited(PointerSource::Mouse, 7);
        let first = region(0.0, winit::window::CursorIcon::Pointer);
        let second = region(100.0, winit::window::CursorIcon::Text);

        first.on_event(&mouse_at(10.0));
        assert_eq!(window.headless_cursor(), Some(winit::window::CursorIcon::Pointer));
        second.on_event(&mouse_at(110.0));
        assert_eq!(window.headless_cursor(), Some(winit::window::CursorIcon::Text));

        first.on_event(&left);
        assert_eq!(
            window.headless_cursor(),
            Some(winit::window::CursorIcon::Text),
            "the first region was left after the second was entered"
        );

        second.on_event(&left);
        assert_eq!(
            window.headless_cursor(),
            Some(winit::window::CursorIcon::Default),
            "leaving the region that holds the cursor still gives the default back"
        );
    }

    // A region is told the pointer left by an event that has no position, which
    // the region reads as the window origin. One that covers the origin, as a
    // full-window page or a sidebar does, took that for the pointer being over
    // it and entered again at once, so the exit never lasted.
    #[test]
    fn a_region_at_the_window_origin_stays_exited_after_the_pointer_left() {
        let bounds = InteractionBounds::new();
        bounds.save(1.0, 0.0, 0.0, 100.0, 100.0);
        let entered = Rc::new(Cell::new(0));
        let exited = Rc::new(Cell::new(0));
        let region = RawMouseRegion {
            on_hover_enter: {
                let entered = entered.clone();
                (move || entered.set(entered.get() + 1)).into()
            },
            on_hover_exit: {
                let exited = exited.clone();
                (move || exited.set(exited.get() + 1)).into()
            },
            on_pointer_activity: None,
            on_force_press: None,
            cursor: None,
            current_state: Rc::new(Cell::new(PointerState::Inside)),
            cached_bounds: bounds,
            child: TestElement,
            window: WindowHandle::headless(PhysicalSize::new(100, 100), 1.0),
            cursor_claim: aimer_utils::cursor::CursorClaim::new(),
        };

        region.on_event(&ElementEvent::PointerExited(PointerSource::Mouse, 0));

        assert_eq!(exited.get(), 1, "the region was told the pointer left");
        assert_eq!(entered.get(), 0, "it entered again under the placeholder origin");
        assert!(matches!(region.current_state.get(), PointerState::Outside));
    }

    // With per-move redraws gone, the frame that repaints a hover decoration
    // has to come from the transition itself — once per crossing, not once per
    // move.
    #[test]
    fn the_render_tree_rectangle_becomes_the_hover_area() {
        use aimer_cupid::draw_cmd::{Rect, RenderTree};

        let bounds = InteractionBounds::new();
        bounds.save(1.0, 0.0, 0.0, 100.0, 100.0);
        let state = Rc::new(Cell::new(PointerState::Outside));
        let region = RawMouseRegion {
            on_hover_enter: VoidCallback::default(),
            on_hover_exit: VoidCallback::default(),
            on_pointer_activity: None,
            on_force_press: None,
            cursor: None,
            current_state: state.clone(),
            cached_bounds: bounds,
            child: TestElement,
            window: WindowHandle::headless(PhysicalSize::new(100, 100), 1.0),
            cursor_claim: aimer_utils::cursor::CursorClaim::new(),
        };
        let tree = RenderTree::new();
        let node = tree.add_root(Rect::new(200.0, 200.0, 10.0, 10.0)).unwrap();
        region.adopt_interaction_source(aimer_widget::InteractionSource::new(
            tree,
            node,
            (50.0, 50.0),
        ));
        let moved_to = |x: f32, y: f32| {
            ElementEvent::PointerMove(PointerInfo::new(
                aimer_attribute::position::Vec2d { x, y },
                PointerSource::Mouse,
                7,
                PointerButton::Primary,
            ))
        };

        let _ = region.on_event(&moved_to(10.0, 10.0));
        assert!(
            matches!(state.get(), PointerState::Outside),
            "the old area no longer hovers"
        );
        let _ = region.on_event(&moved_to(210.0, 210.0));
        assert!(matches!(state.get(), PointerState::Inside));
    }

    #[tokio::test]
    async fn a_region_opts_in_with_the_size_its_child_reports() {
        let region = RawMouseRegion {
            on_hover_enter: VoidCallback::default(),
            on_hover_exit: VoidCallback::default(),
            on_pointer_activity: None,
            on_force_press: None,
            cursor: None,
            current_state: Rc::new(Cell::new(PointerState::Outside)),
            cached_bounds: InteractionBounds::new(),
            child: TestElement,
            window: WindowHandle::headless(PhysicalSize::new(100, 100), 1.0),
            cursor_claim: aimer_utils::cursor::CursorClaim::new(),
        };
        let canvas = aimer_canvas::InnerCanvas::new();
        let ctx = aimer_widget::base::BuildContext::new(
            aimer_canvas::FrameCanvas::new(Box::leak(Box::new(canvas))),
            ResolvedSize::default(),
            1.0,
            Default::default(),
            Default::default(),
            WindowHandle::headless(Default::default(), 1.0),
            tokio::runtime::Handle::current(),
        );

        assert_eq!(
            region.interaction_size(&ctx),
            Some(region.child.computed_size(&ctx))
        );
    }

    #[test]
    fn a_hover_transition_schedules_exactly_one_frame() {
        let frames = Rc::new(Cell::new(0usize));
        let counted = frames.clone();
        let previous = aimer_events::window::set_thread_redraw_requester(move || {
            counted.set(counted.get() + 1);
        });

        let bounds = InteractionBounds::new();
        bounds.save(1.0, 0.0, 0.0, 100.0, 100.0);
        let region = RawMouseRegion {
            on_hover_enter: VoidCallback::default(),
            on_hover_exit: VoidCallback::default(),
            on_pointer_activity: None,
            on_force_press: None,
            cursor: None,
            current_state: Rc::new(Cell::new(PointerState::Outside)),
            cached_bounds: bounds,
            child: TestElement,
            window: WindowHandle::headless(PhysicalSize::new(100, 100), 1.0),
            cursor_claim: aimer_utils::cursor::CursorClaim::new(),
        };
        let move_inside = |x: f32, y: f32| {
            ElementEvent::PointerMove(PointerInfo::new(
                aimer_attribute::position::Vec2d { x, y },
                PointerSource::Mouse,
                7,
                PointerButton::Primary,
            ))
        };

        let _ = region.on_event(&move_inside(10.0, 10.0));
        assert_eq!(frames.get(), 1, "entering schedules the repaint");

        let _ = region.on_event(&move_inside(20.0, 20.0));
        assert_eq!(frames.get(), 1, "moving within schedules nothing further");

        aimer_events::window::restore_thread_redraw_requester(previous);
    }

    #[test]
    fn captured_child_receives_move_and_up_outside_region() {
        let bounds = InteractionBounds::new();
        bounds.save(1.0, 0.0, 0.0, 100.0, 100.0);
        let events = Rc::new(Cell::new(0));
        let region = RawMouseRegion {
            on_hover_enter: VoidCallback::default(),
            on_hover_exit: VoidCallback::default(),
            on_pointer_activity: None,
            on_force_press: None,
            cursor: None,
            current_state: Rc::new(Cell::new(PointerState::Outside)),
            cached_bounds: bounds,
            child: CapturingElement {
                events: events.clone(),
            }
            .boxed(),
            window: WindowHandle::headless(PhysicalSize::new(100, 100), 1.0),
            cursor_claim: aimer_utils::cursor::CursorClaim::new(),
        }
        .boxed();
        let pointer = PointerKey::new(PointerSource::Touch, 2);
        let mut dispatcher = EventDispatcher::new();

        let _ = dispatcher.dispatch(
            region.as_ref(),
            Vec2d { x: 10.0, y: 10.0 },
            &ElementEvent::PointerDown(PointerInfo::touch(Vec2d { x: 10.0, y: 10.0 }, pointer.id)),
        );
        assert!(dispatcher.is_captured(pointer));

        let _ = dispatcher.dispatch(
            region.as_ref(),
            Vec2d { x: 200.0, y: 200.0 },
            &ElementEvent::PointerMove(PointerInfo::touch(
                Vec2d { x: 200.0, y: 200.0 },
                pointer.id,
            )),
        );
        let _ = dispatcher.dispatch(
            region.as_ref(),
            Vec2d { x: 200.0, y: 200.0 },
            &ElementEvent::PointerUp(PointerInfo::touch(Vec2d { x: 200.0, y: 200.0 }, pointer.id)),
        );

        assert_eq!(events.get(), 3);
        assert!(!dispatcher.is_captured(pointer));
    }

    #[test]
    fn nested_regions_share_one_capture_state_across_the_boundary_chain() {
        let events = Rc::new(Cell::new(0));
        let inner = capturing_region(events.clone()).boxed();
        let bounds = InteractionBounds::new();
        bounds.save(1.0, 0.0, 0.0, 100.0, 100.0);
        let root = RawMouseRegion {
            on_hover_enter: VoidCallback::default(),
            on_hover_exit: VoidCallback::default(),
            on_pointer_activity: None,
            on_force_press: None,
            cursor: None,
            current_state: Rc::new(Cell::new(PointerState::Outside)),
            cached_bounds: bounds,
            child: inner,
            window: WindowHandle::headless(PhysicalSize::new(100, 100), 1.0),
            cursor_claim: aimer_utils::cursor::CursorClaim::new(),
        }
        .boxed();
        let pointer = PointerKey::new(PointerSource::Touch, 3);
        let mut dispatcher = EventDispatcher::new();

        let _ = dispatcher.dispatch(
            root.as_ref(),
            Vec2d { x: 10.0, y: 10.0 },
            &ElementEvent::PointerDown(PointerInfo::touch(Vec2d { x: 10.0, y: 10.0 }, pointer.id)),
        );
        let _ = dispatcher.dispatch(
            root.as_ref(),
            Vec2d { x: 200.0, y: 200.0 },
            &ElementEvent::PointerMove(PointerInfo::touch(
                Vec2d { x: 200.0, y: 200.0 },
                pointer.id,
            )),
        );
        let _ = dispatcher.dispatch(
            root.as_ref(),
            Vec2d { x: 200.0, y: 200.0 },
            &ElementEvent::PointerUp(PointerInfo::touch(Vec2d { x: 200.0, y: 200.0 }, pointer.id)),
        );

        assert_eq!(events.get(), 3);
        assert!(!dispatcher.is_captured(pointer));
    }

    #[test]
    fn cancelling_a_nested_region_delivers_once_and_clears_shared_capture_state() {
        let events = Rc::new(Cell::new(0));
        let root = capturing_region(events.clone()).boxed();
        let pointer = PointerKey::new(PointerSource::Touch, 4);
        let mut dispatcher = EventDispatcher::new();

        let _ = dispatcher.dispatch(
            root.as_ref(),
            Vec2d { x: 10.0, y: 10.0 },
            &ElementEvent::PointerDown(PointerInfo::touch(Vec2d { x: 10.0, y: 10.0 }, pointer.id)),
        );
        let _ = dispatcher.dispatch(root.as_ref(), Vec2d::default(), &ElementEvent::Cancel);

        assert_eq!(events.get(), 2);
        assert!(!dispatcher.is_captured(pointer));
    }

    /// A region laid out over the top-left 100x100 corner, wrapping a child that
    /// captures the pointer it is pressed with.
    fn capturing_region(events: Rc<Cell<usize>>) -> RawMouseRegion<AnyElement> {
        let cached_bounds = InteractionBounds::new();
        cached_bounds.save(1.0, 0.0, 0.0, 100.0, 100.0);

        RawMouseRegion {
            on_hover_enter: VoidCallback::default(),
            on_hover_exit: VoidCallback::default(),
            on_pointer_activity: None,
            on_force_press: None,
            cursor: None,
            current_state: Rc::new(Cell::new(PointerState::Outside)),
            cached_bounds,
            child: CapturingElement { events }.boxed(),
            window: WindowHandle::headless(PhysicalSize::new(100, 100), 1.0),
            cursor_claim: aimer_utils::cursor::CursorClaim::new(),
        }
    }

    // A rebuild triggered by the press itself — a `Button` darkening under the
    // finger — replaces this region. The shared dispatcher keeps both the
    // boundary capture and the nested child owner, so the replacement still
    // receives the release outside its bounds.
    #[test]
    fn a_rebuild_during_a_press_keeps_the_capture_so_a_release_outside_still_lands() {
        let events = Rc::new(Cell::new(0));
        let pressed_region = capturing_region(events.clone());
        let pressed_child_id = pressed_region.child.id();
        let pressed = pressed_region.boxed();
        let pointer = PointerKey::new(PointerSource::Touch, 2);
        let mut dispatcher = EventDispatcher::new();

        let _ = dispatcher.dispatch(
            pressed.as_ref(),
            Vec2d { x: 10.0, y: 10.0 },
            &ElementEvent::PointerDown(PointerInfo::touch(Vec2d { x: 10.0, y: 10.0 }, pointer.id)),
        );
        assert!(dispatcher.is_captured(pointer));

        let rebuilt_region = capturing_region(events.clone());
        rebuilt_region.child.set_element_id(pressed_child_id);
        let rebuilt = rebuilt_region.boxed();
        rebuilt.set_element_id(pressed.id());

        let _ = dispatcher.dispatch(
            rebuilt.as_ref(),
            Vec2d { x: 200.0, y: 200.0 },
            &ElementEvent::PointerUp(PointerInfo::touch(Vec2d { x: 200.0, y: 200.0 }, pointer.id)),
        );

        assert_eq!(
            events.get(),
            2,
            "the child must hear the release it is owed"
        );
        assert!(!dispatcher.is_captured(pointer));
    }
}
