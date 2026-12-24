//! The pointer gesture of an interactive indicator.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use aimer_animation::AnimInstant;
use aimer_attribute::position::Vec2d;
use aimer_attribute::size::{ResolvedSize, Size};
use aimer_events::element::ElementEvent;
use aimer_events::pointer::PointerButton;
use aimer_widget::base::BuildContext;
use aimer_widget::{
    AnyElement, Drawable, Element, EventElement, EventResult, InteractionBounds, InteractionDisagreement,
    InteractionSource, LayoutElement, PointerKey, Rebuildable, VisitorElement,
};

use crate::controller::IndicatorController;
use crate::track::{AnyIndicatorTrack, IndicatorTrack};

/// Which pointer is dragging, and the slot the indicator was resting on when it
/// went down, so that a drag that comes back there proposes nothing.
#[derive(Clone, Copy)]
struct Grab {
    key: PointerKey,
    /// `None` when the indicator was hidden: nothing was selected, so any slot
    /// the pointer lands on is a choice.
    rest: Option<usize>,
}

/// What the surface does when a press is held on one slot without moving: the
/// callback, and how long the press has to last.
struct LongPress {
    on_long_press: Rc<dyn Fn(usize)>,
    hold: Duration,
}

/// A press that may still become a long press.
#[derive(Clone, Copy)]
struct Hold {
    since: AnimInstant,
    /// Where the pointer went down, in window coordinates.
    origin: (f32, f32),
    /// The slot under the pointer when it went down.
    slot: usize,
    /// Whether the pointer has moved too far to be resting any more.
    travelled: bool,
    /// Whether the long press has been reported, after which the rest of the
    /// gesture chooses nothing.
    reported: bool,
}

/// Owns the pointer gesture over an indicator's content.
///
/// It follows the pattern of the slider: the press is captured, so the moves
/// and the release that follow reach it wherever the pointer goes, even off the
/// content or out of the window. A gesture detector, which only hears moves
/// inside its own bounds, cannot carry a drag that far.
///
/// The content keeps receiving events as usual and is offered a press first, so
/// a button inside it still works; a press nothing takes begins the drag.
pub(crate) struct IndicatorSurfaceElement {
    child: AnyElement,
    controller: IndicatorController,
    track: AnyIndicatorTrack,
    on_select: Rc<dyn Fn(usize)>,
    /// Where the content is in the window, in logical pixels.
    bounds: InteractionBounds,
    grab: Cell<Option<Grab>>,
    long_press: Option<LongPress>,
    hold: Cell<Option<Hold>>,
}

// Safety: widget rendering and the retained element tree are single-threaded.
unsafe impl Send for IndicatorSurfaceElement {}
unsafe impl Sync for IndicatorSurfaceElement {}

impl IndicatorSurfaceElement {
    pub(crate) fn new(
        child: AnyElement,
        controller: IndicatorController,
        track: AnyIndicatorTrack,
        on_select: Rc<dyn Fn(usize)>,
    ) -> Self {
        Self {
            child,
            controller,
            track,
            on_select,
            bounds: InteractionBounds::new(),
            grab: Cell::new(None),
            long_press: None,
            hold: Cell::new(None),
        }
    }

    /// Reports a press held on one slot for `hold` without the pointer moving
    /// away, and from then on takes the gesture as that and not a choice: the
    /// indicator goes back where it was and letting go proposes nothing.
    pub(crate) fn on_long_press(mut self, on_long_press: Rc<dyn Fn(usize)>, hold: Duration) -> Self {
        self.long_press = Some(LongPress { on_long_press, hold });
        self
    }

    /// Puts the indicator back where the press found it, as when the platform
    /// takes the pointer away.
    fn put_back(&self, rest: Option<usize>) {
        match rest {
            Some(rest) => self.controller.select(rest as f32),
            None => self.controller.set_hidden(true),
        }
    }

    /// Reports the long press once the press has lasted long enough, or asks
    /// for another frame to look again while it still may.
    fn poll_long_press(&self) {
        let (Some(long_press), Some(grab), Some(hold)) = (&self.long_press, self.grab.get(), self.hold.get()) else {
            return;
        };
        if hold.reported || hold.travelled {
            return;
        }
        if AnimInstant::now().duration_since(hold.since) < long_press.hold {
            // A finger held still produces no events, so nothing else would
            // bring this back.
            aimer_events::window::request_animation_frame();
            return;
        }
        self.hold.set(Some(Hold { reported: true, ..hold }));
        self.release_drag(grab.rest);
        (long_press.on_long_press)(hold.slot);
    }

    /// Lets go of the drag without choosing anything.
    fn release_drag(&self, rest: Option<usize>) {
        self.controller.end_drag(&self.track);
        self.put_back(rest);
    }

    fn hit_test(&self, x: f32, y: f32) -> bool {
        self.bounds
            .get_bounds()
            .is_some_and(|bounds| bounds.width > 0.0 && bounds.height > 0.0)
            && self.bounds.is_inside(x, y)
    }

    /// The slot nearest to `position`, kept to the slots that exist.
    fn slot_near(&self, position: f32) -> usize {
        let last = self.track.slot_count().saturating_sub(1);
        if position.is_finite() {
            (position.round().max(0.0) as usize).min(last)
        } else {
            0
        }
    }

    fn press(&self, pointer: &aimer_events::pointer::PointerInfo) -> EventResult {
        let Some(bounds) = self.bounds.get_bounds() else {
            return EventResult::ignored();
        };
        let key = PointerKey::new(pointer.source, pointer.id);
        let rest = (!self.controller.is_hidden()).then(|| self.slot_near(self.controller.target()));
        // The indicator comes under the pointer, wherever it rested.
        let pressed = self.slot_near(self.track.nearest((pointer.pos.x - bounds.x, pointer.pos.y - bounds.y)));
        self.grab.set(Some(Grab { key, rest }));
        self.hold.set(self.long_press.as_ref().map(|_| Hold {
            since: AnimInstant::now(),
            origin: (pointer.pos.x, pointer.pos.y),
            slot: pressed,
            travelled: false,
            reported: false,
        }));
        self.controller
            .begin_drag(pressed as f32, (pointer.pos.x, pointer.pos.y));
        EventResult::consumed().with_pointer_capture(key).with_redraw()
    }

    fn release(&self, key: PointerKey, rest: Option<usize>, propose: bool) -> EventResult {
        self.grab.set(None);
        self.hold.set(None);
        let landed = self.controller.end_drag(&self.track);
        if propose && Some(landed) != rest {
            (self.on_select)(landed);
        }
        EventResult::consumed().with_pointer_release(key).with_redraw()
    }
}

impl Drawable for IndicatorSurfaceElement {
    fn update(&self, ctx: &BuildContext) {
        self.save_bounds(ctx);
        self.child.update(ctx);
        self.poll_long_press();
    }

    #[inline]
    fn can_paint(&self, ctx: &BuildContext) -> bool {
        ctx.device_scale.is_finite() && ctx.device_scale > 0.0
    }

    #[inline]
    fn paint(&self, _ctx: &BuildContext) {}

    /// Hit-tested against the size the content reports as its own.
    #[inline]
    fn interaction_size(&self, ctx: &BuildContext) -> Option<ResolvedSize> {
        Some(self.child.computed_size(ctx))
    }

    #[inline]
    fn adopt_interaction_source(&self, source: InteractionSource) {
        self.bounds.adopt(source);
    }

    #[inline]
    fn interaction_disagreement(&self) -> Option<InteractionDisagreement> {
        self.bounds.disagreement("IndicatorSurface")
    }
}

impl IndicatorSurfaceElement {
    fn save_bounds(&self, ctx: &BuildContext) {
        let size = self.child.computed_size(ctx);
        let (x, y) = ctx.canvas.get_transform_translation();
        self.bounds.save(x, y, size.width, size.height);
    }
}

impl VisitorElement for IndicatorSurfaceElement {
    fn visit_children<'a>(&'a self, visitor: &mut dyn FnMut(&'a dyn Element)) {
        visitor(self.child.as_ref());
    }
}

impl Element for IndicatorSurfaceElement {
    fn name(&self) -> &'static str {
        "IndicatorSurfaceElement"
    }
}

impl EventElement for IndicatorSurfaceElement {
    fn event_tree_role(&self) -> aimer_widget::EventTreeRole {
        aimer_widget::EventTreeRole::IndexedHitTestBoundary
    }

    fn on_event(&self, event: &ElementEvent) -> EventResult {
        match event {
            ElementEvent::PointerDown(pointer)
                if pointer.button == PointerButton::Primary
                    && self.grab.get().is_none()
                    && self.hit_test(pointer.pos.x, pointer.pos.y) =>
            {
                self.press(pointer)
            }
            ElementEvent::PointerMove(pointer) => match self.grab.get() {
                Some(grab) if grab.key == PointerKey::new(pointer.source, pointer.id) => {
                    match self.hold.get() {
                        // The press was a long press: the rest of it is not a drag.
                        Some(hold) if hold.reported => return EventResult::consumed(),
                        Some(hold) => {
                            let (dx, dy) = (pointer.pos.x - hold.origin.0, pointer.pos.y - hold.origin.1);
                            let slop = aimer_gesture::tap_slop(pointer.source);
                            if dx * dx + dy * dy > slop * slop {
                                self.hold.set(Some(Hold {
                                    travelled: true,
                                    ..hold
                                }));
                            }
                        }
                        None => {}
                    }
                    self.controller.drag_to((pointer.pos.x, pointer.pos.y), &self.track);
                    EventResult::consumed().with_redraw()
                }
                _ => EventResult::ignored(),
            },
            ElementEvent::PointerUp(pointer) => match self.grab.get() {
                Some(grab) if grab.key == PointerKey::new(pointer.source, pointer.id) => {
                    if self.hold.get().is_some_and(|hold| hold.reported) {
                        self.grab.set(None);
                        self.hold.set(None);
                        return EventResult::consumed().with_pointer_release(grab.key).with_redraw();
                    }
                    self.controller.drag_to((pointer.pos.x, pointer.pos.y), &self.track);
                    self.release(grab.key, grab.rest, true)
                }
                _ => EventResult::ignored(),
            },
            // The platform took the pointer away: nothing was chosen, so the
            // indicator goes back where it was.
            ElementEvent::Cancel => match self.grab.get() {
                Some(grab) => {
                    let result = self.release(grab.key, grab.rest, false);
                    self.put_back(grab.rest);
                    result
                }
                None => EventResult::ignored(),
            },
            _ => EventResult::ignored(),
        }
    }
}

impl Rebuildable for IndicatorSurfaceElement {
    fn rebuild_if_dirty(&self, ctx: &BuildContext) {
        self.child.rebuild_if_dirty(ctx);
    }
}

impl LayoutElement for IndicatorSurfaceElement {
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

    fn invalidate_layout(&self) {
        self.child.invalidate_layout();
    }

    fn pos_start_end(&self) -> Option<(Vec2d, Vec2d)> {
        self.bounds.pos_start_end()
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::time::Duration;

    use aimer_attribute::position::Vec2d;
    use aimer_events::pointer::{PointerInfo, PointerSource};
    use aimer_widget::Widget;

    use super::*;
    use crate::test_support::{Slot, context};
    use crate::track::tracks;

    struct Probe {
        surface: IndicatorSurfaceElement,
        controller: IndicatorController,
        chosen: Rc<RefCell<Vec<usize>>>,
        held: Rc<RefCell<Vec<usize>>>,
    }

    /// A surface over one slot, whose long press has to be held for `hold`.
    fn probe(hold: Duration) -> Probe {
        let ctx = context();
        let controller = IndicatorController::default();
        let chosen = Rc::new(RefCell::new(Vec::new()));
        let held = Rc::new(RefCell::new(Vec::new()));
        let surface = IndicatorSurfaceElement::new(
            Slot.to_element(&ctx),
            controller.clone(),
            tracks::row(3, 10.0, 10.0).into_any(),
            {
                let chosen = chosen.clone();
                Rc::new(move |slot| chosen.borrow_mut().push(slot))
            },
        )
        .on_long_press(
            {
                let held = held.clone();
                Rc::new(move |slot| held.borrow_mut().push(slot))
            },
            hold,
        );
        surface.update(&ctx);
        Probe {
            surface,
            controller,
            chosen,
            held,
        }
    }

    fn at(x: f32, y: f32) -> PointerInfo {
        PointerInfo::new(Vec2d { x, y }, PointerSource::Touch, 1, PointerButton::Primary)
    }

    #[test]
    fn a_press_held_past_the_time_is_a_long_press_on_the_slot_under_it() {
        let probe = probe(Duration::ZERO);
        probe.surface.on_event(&ElementEvent::PointerDown(at(5.0, 5.0)));
        probe.surface.update(&context());

        assert_eq!(*probe.held.borrow(), [0]);
    }

    #[test]
    fn a_long_press_is_reported_once() {
        let probe = probe(Duration::ZERO);
        probe.surface.on_event(&ElementEvent::PointerDown(at(5.0, 5.0)));
        probe.surface.update(&context());
        probe.surface.update(&context());

        assert_eq!(probe.held.borrow().len(), 1);
    }

    #[test]
    fn a_press_not_yet_held_long_enough_is_not_a_long_press() {
        let probe = probe(Duration::from_secs(60));
        probe.surface.on_event(&ElementEvent::PointerDown(at(5.0, 5.0)));
        probe.surface.update(&context());

        assert!(probe.held.borrow().is_empty());
    }

    #[test]
    fn a_long_press_chooses_nothing_when_the_finger_lifts() {
        let probe = probe(Duration::ZERO);
        probe.surface.on_event(&ElementEvent::PointerDown(at(5.0, 5.0)));
        probe.surface.update(&context());
        probe.surface.on_event(&ElementEvent::PointerUp(at(5.0, 5.0)));

        assert!(probe.chosen.borrow().is_empty());
        assert!(!probe.controller.is_dragging(), "the indicator is let go");
    }

    #[test]
    fn a_drag_that_has_travelled_is_not_a_long_press() {
        let probe = probe(Duration::ZERO);
        probe.surface.on_event(&ElementEvent::PointerDown(at(5.0, 5.0)));
        probe.surface.on_event(&ElementEvent::PointerMove(at(5.0 + 60.0, 5.0)));
        probe.surface.update(&context());

        assert!(probe.held.borrow().is_empty());
    }

    #[test]
    fn a_press_released_before_the_time_is_still_a_choice() {
        let probe = probe(Duration::from_secs(60));
        probe.surface.on_event(&ElementEvent::PointerDown(at(5.0, 5.0)));
        probe.surface.update(&context());
        probe.surface.on_event(&ElementEvent::PointerUp(at(5.0, 5.0)));

        assert!(probe.held.borrow().is_empty());
    }
}
