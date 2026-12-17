use std::cell::Cell;
use std::rc::Rc;

use aimer_attribute::position::Vec2d;
use aimer_attribute::size::{ResolvedSize, Size};
use aimer_events::element::ElementEvent;
use aimer_events::window::request_animation_frame;
use aimer_widget::CreatedAt;
use aimer_widget::base::{BuildContext, ResolvedSize as BaseResolvedSize};
use aimer_widget::{
    AnyElement, Drawable, Element, EventElement, EventResult, KeepReachable, LayoutElement,
    Rebuildable, VisitorElement, Widget, request_isolated_animation_frame,
};

use crate::control::ticker::{TickerController, TickerFrame};
use crate::primitives::time::AnimInstant;

type TickCallback = dyn Fn(TickerFrame) + 'static;

/// Drives a continuous vsync callback while mounted in the widget tree.
///
/// `Ticker` converts `child` into an element once and never rebuilds it on
/// tick. Each frame while its [`TickerController`] is running, it invokes
/// `on_tick` with the clamped, scaled [`TickerFrame`] and schedules the next
/// frame via an isolated animation pass.
///
/// Pair it with `PaintController::invalidate()` on a `CustomPaint` to drive a
/// 60/120 fps simulation or shader effect without rebuilding the surrounding UI.
pub struct Ticker<W> {
    controller: TickerController,
    on_tick: Rc<TickCallback>,
    child: W,
    created_at: CreatedAt,
}

impl<W: Widget> Ticker<W> {
    /// Creates a `Ticker` that starts running immediately with its own
    /// [`TickerController`].
    #[inline]
    #[track_caller]
    pub fn new<F>(on_tick: F, child: W) -> Self
    where
        F: Fn(TickerFrame) + 'static,
    {
        Self {
            controller: TickerController::running(),
            on_tick: Rc::new(on_tick),
            child,
            created_at: CreatedAt::here(),
        }
    }

    /// Attaches an external [`TickerController`] so callers can start, pause,
    /// reset, or scale the ticker's clock.
    #[inline]
    pub fn controller(mut self, controller: TickerController) -> Self {
        self.controller = controller;
        self
    }
}

impl<W: Widget + 'static> Widget for Ticker<W> {
    fn name(&self) -> &'static str {
        "Ticker"
    }

    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        TickerElement {
            child: self.child.to_element(ctx),
            controller: self.controller,
            on_tick: self.on_tick,
            reachable: KeepReachable::new(),
            last_ticked_frame: Cell::new(None),
        }
        .boxed()
        .created_at(self.created_at)
    }
}

struct TickerElement {
    child: AnyElement,
    controller: TickerController,
    on_tick: Rc<TickCallback>,
    reachable: KeepReachable,
    last_ticked_frame: Cell<Option<AnimInstant>>,
}

// Safety: widget rendering and the retained element tree are single-threaded.
unsafe impl Send for TickerElement {}
unsafe impl Sync for TickerElement {}

impl TickerElement {
    fn tick_once(&self, now: AnimInstant) {
        if self.last_ticked_frame.get() == Some(now) {
            return;
        }
        if let Some(frame) = self.controller.tick(now) {
            self.last_ticked_frame.set(Some(now));
            (self.on_tick)(frame);
        }
    }
}

impl Drawable for TickerElement {
    fn update(&self, ctx: &BuildContext) {
        self.tick_once(aimer_widget::frame_instant());
        self.child.update(ctx);
        if self.controller.is_running() {
            request_animation_frame();
        } else {
            aimer_widget::await_wake(ctx, self.controller.wake_key());
        }
    }

    #[inline]
    fn can_paint(&self, _ctx: &BuildContext) -> bool {
        true
    }

    #[inline]
    fn paint(&self, _ctx: &BuildContext) {}

    #[inline]
    fn paints_nothing(&self) -> bool {
        true
    }

    fn sync_paint_state(&self, ctx: &BuildContext) -> bool {
        self.tick_once(aimer_widget::frame_instant());
        if self.controller.is_running() {
            if !self.reachable.is_registered() {
                self.reachable.hold();
            }
            request_isolated_animation_frame(ctx);
        } else {
            self.reachable.release();
            aimer_widget::await_wake(ctx, self.controller.wake_key());
        }
        self.child.sync_paint_geometry(ctx);
        true
    }

    #[inline]
    fn update_retained(&self, ctx: &BuildContext) {
        self.child.update(ctx);
    }
}

impl VisitorElement for TickerElement {
    fn visit_children<'a>(&'a self, visitor: &mut dyn FnMut(&'a dyn Element)) {
        visitor(self.child.as_ref());
    }

    fn event_children<'a>(&'a self, visitor: &mut dyn FnMut(&'a dyn Element)) {
        visitor(self.child.as_ref());
    }
}

impl Element for TickerElement {
    fn name(&self) -> &'static str {
        "TickerElement"
    }
}

impl EventElement for TickerElement {
    fn event_tree_role(&self) -> aimer_widget::EventTreeRole {
        aimer_widget::EventTreeRole::IndexedHitTestBoundary
    }

    fn on_event(&self, event: &ElementEvent) -> EventResult {
        self.child.on_event(event)
    }
}

impl Rebuildable for TickerElement {
    #[inline]
    fn forwards_marks_only(&self) -> bool {
        true
    }

    fn rebuild_if_dirty(&self, ctx: &BuildContext) {
        self.tick_once(aimer_widget::frame_instant());
        if self.controller.is_running() {
            self.reachable.hold();
        } else {
            self.reachable.release();
        }
        self.child.rebuild_if_dirty(ctx);
    }
}

impl LayoutElement for TickerElement {
    fn pos(&self) -> Option<Vec2d> {
        self.child.pos()
    }

    fn size(&self) -> Option<Size> {
        self.child.size()
    }

    fn computed_size(&self, ctx: &BuildContext) -> BaseResolvedSize {
        self.child.computed_size(ctx)
    }

    fn content_size(&self, ctx: &BuildContext) -> ResolvedSize {
        self.child.content_size(ctx)
    }

    fn get_size_from_child(&self) -> Option<Size> {
        self.child.get_size_from_child()
    }

    fn invalidate_layout(&self) {
        self.child.invalidate_layout();
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use aimer_widget::{Drawable, Rebuildable, Widget};

    use super::*;
    use crate::widgets::mount_probe::{Mounting, context};
    use crate::widgets::test_frame_requester;

    #[test]
    fn ticker_invokes_callback_once_per_frame_without_remounting_child() {
        test_frame_requester::install();
        test_frame_requester::reset();

        let ctx = context();
        let mounts = Rc::new(Cell::new(0));
        let frames = Rc::new(RefCell::new(Vec::new()));
        let recorded = Rc::clone(&frames);
        let controller = TickerController::running();

        let element = Ticker::new(
            move |frame| recorded.borrow_mut().push(frame),
            Mounting(Rc::clone(&mounts)),
        )
        .controller(controller.clone())
        .to_element(&ctx);

        // First frame: rebuild_if_dirty and sync_paint_state share the same
        // pinned frame_instant(), so the callback runs once.
        aimer_widget::begin_paint_frame(100, 100);
        element.rebuild_if_dirty(&ctx);
        assert!(element.sync_paint_state(&ctx));
        let _ = aimer_widget::take_paint_frame_damage(100, 100);
        assert_eq!(frames.borrow().len(), 1);
        assert_eq!(mounts.get(), 1);
        assert!(test_frame_requester::count() >= 1);

        // Second frame: ticks again, child is still mounted only once.
        std::thread::sleep(std::time::Duration::from_millis(2));
        aimer_widget::begin_paint_frame(100, 100);
        element.rebuild_if_dirty(&ctx);
        assert!(element.sync_paint_state(&ctx));
        let _ = aimer_widget::take_paint_frame_damage(100, 100);
        assert_eq!(frames.borrow().len(), 2);
        assert!(frames.borrow()[1].dt > std::time::Duration::ZERO);
        assert_eq!(mounts.get(), 1);

        // Pausing stops further ticks and frame requests.
        controller.pause();
        test_frame_requester::reset();
        std::thread::sleep(std::time::Duration::from_millis(2));
        aimer_widget::begin_paint_frame(100, 100);
        element.rebuild_if_dirty(&ctx);
        assert!(element.sync_paint_state(&ctx));
        let _ = aimer_widget::take_paint_frame_damage(100, 100);
        assert_eq!(frames.borrow().len(), 2);
        assert_eq!(test_frame_requester::count(), 0);
    }
}
