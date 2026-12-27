//! The knobs of a field's selection, for a finger to drag.
//!
//! A finger covers the characters it would have to point at, so a selection made by
//! touch is corrected by a knob at either end, as on read-only text. A field inside a
//! selection area leaves this to the area, which has one selection over all its texts;
//! on its own it keeps the knobs here.
//!
//! Dragging a knob is dragging the selection from its other end, so the knob only sets
//! the anchor there and hands the finger's position to the deferred drag the field has
//! anyway.

use std::cell::Cell;
use std::rc::Rc;

use aimer_attribute::bounds::Bounds;
use aimer_attribute::position::Vec2d;
use aimer_events::element::ElementEvent;
use aimer_events::pointer::PointerSource;
use aimer_text_selection::handles::{HandleCircle, HandleSide};
use aimer_text_selection::ui::{HandleLayer, HeldEnd};
use aimer_widget::base::BuildContext;
use aimer_utils::AnimInstant;
use aimer_widget::caret_reveal::ScopeView;
use aimer_widget::{EventResult, PointerKey, claim_pointer, edge_scroll, release_pointer};

use super::{MenuOrigin, RawTextField};

/// How far a finger goes with a knob before it can scroll the text, in logical pixels.
const EDGE_SCROLL_TRAVEL: f32 = 10.0;

/// What the knobs remember, shared by a field and the one that replaces it.
#[derive(Default)]
pub(crate) struct TouchHandles {
    layer: HandleLayer,
    /// Whether the last press on the field was a finger's.
    touch: Cell<bool>,
    /// The finger dragging a knob, and from it to the middle of the caret it drags:
    /// the knob hangs outside its line, so the finger is over another one.
    drag: Cell<Option<(PointerKey, Vec2d)>>,
    /// Where that finger came down and where it is, and whether it went anywhere: a knob
    /// that is grabbed near an edge does not scroll the text at once.
    finger: Cell<Option<(Vec2d, Vec2d, bool)>>,
    /// When the text was last scrolled for a finger at its edge.
    pub(super) stepped: Cell<Option<AnimInstant>>,
    /// Where the text shows, for the knobs of a selection area.
    pub(super) view: ScopeView,
}

impl TouchHandles {
    /// The name of the text as a scrollable: see [`edge_scroll`].
    #[inline]
    pub(super) fn scope(&self) -> usize {
        std::ptr::from_ref(self) as usize
    }

    /// Whether a finger at `pos` is on a knob.
    pub(super) fn has_knob_at(&self, pos: Vec2d) -> bool {
        self.layer.knob_at(pos.x, pos.y).is_some()
    }
}

impl RawTextField {
    /// Offers a pointer event to the knobs, which are drawn over the text.
    pub(super) fn touch_handles_event(&self, event: &ElementEvent) -> Option<EventResult> {
        let handles = self.touch_handles();
        match event {
            ElementEvent::PointerDown(info) => {
                let knob = (info.source == PointerSource::Touch && handles.drag.get().is_none())
                    .then(|| handles.layer.knob_at(info.pos.x, info.pos.y))
                    .flatten();
                let (Some(knob), Some((start, end))) = (knob, self.cursor.selection_range()) else {
                    if self.cached_bounds.is_inside(info.pos.x, info.pos.y) {
                        handles.touch.set(info.source == PointerSource::Touch);
                    }
                    return None;
                };
                let pointer = PointerKey::new(info.source, info.id);
                let (fixed, dragged) = match knob.side {
                    HandleSide::Start => (end, start),
                    HandleSide::End => (start, end),
                };
                let grab = Vec2d {
                    x: knob.caret.x + knob.caret.width * 0.5 - info.pos.x,
                    y: knob.caret.y + knob.caret.height * 0.5 - info.pos.y,
                };
                handles.drag.set(Some((pointer, grab)));
                handles.finger.set(Some((info.pos, info.pos, false)));
                self.dismiss_menu();
                self.cursor.set_selection_anchor(Some(fixed));
                self.cursor.set_offset(dragged);
                self.sync_selection_to_controller();
                self.mouse_held.set(Some(pointer));
                self.drag_origin.set(Some(fixed));
                self.pending_press.borrow_mut().take();
                self.click_count.set(1);
                self.last_click_pos.set(None);
                // An enclosing scrollable leaves a claimed finger alone.
                claim_pointer(pointer);
                Some(EventResult::consumed().with_redraw().with_pointer_capture(pointer))
            }
            ElementEvent::PointerMove(info) => {
                let (pointer, grab) = handles.drag.get()?;
                if pointer != PointerKey::new(info.source, info.id) {
                    return None;
                }
                let (from, _, travelled) = handles.finger.get().unwrap_or((info.pos, info.pos, false));
                let (dx, dy) = (info.pos.x - from.x, info.pos.y - from.y);
                let travelled = travelled || dx * dx + dy * dy >= EDGE_SCROLL_TRAVEL * EDGE_SCROLL_TRAVEL;
                handles.finger.set(Some((from, info.pos, travelled)));
                if travelled {
                    edge_scroll::track(Some(handles.scope()), info.pos);
                }
                self.drag_knob_to(info.pos, grab);
                Some(EventResult::consumed().with_redraw())
            }
            ElementEvent::PointerUp(info) => {
                let (pointer, _) = handles.drag.get()?;
                if pointer != PointerKey::new(info.source, info.id) {
                    return None;
                }
                handles.drag.set(None);
                handles.finger.set(None);
                edge_scroll::end();
                self.mouse_held.set(None);
                release_pointer(pointer);
                self.request_menu(MenuOrigin::Hold);
                Some(EventResult::consumed().with_redraw().with_pointer_release(pointer))
            }
            ElementEvent::Cancel | ElementEvent::FocusLost => {
                if let Some((pointer, _)) = handles.drag.take() {
                    release_pointer(pointer);
                    handles.finger.set(None);
                    edge_scroll::end();
                }
                None
            }
            _ => None,
        }
    }

    /// Moves the end that a finger at `at` drags, `grab` away from it.
    fn drag_knob_to(&self, at: Vec2d, grab: Vec2d) {
        self.queue_drag_position(self.within_text_box(Vec2d {
            x: at.x + grab.x,
            y: at.y + grab.y,
        }));
    }

    /// Looks again at what a finger that drags a knob of this field is over, after the
    /// text was scrolled under it.
    pub(super) fn follow_scrolled_text(&self) {
        let handles = self.touch_handles();
        if let (Some((_, grab)), Some((_, at, _))) = (handles.drag.get(), handles.finger.get()) {
            self.drag_knob_to(at, grab);
        }
    }

    /// Puts the knobs at the ends of the selection as this frame shows it.
    ///
    /// Costs three reads on a frame of a field that no finger selected in.
    pub(crate) fn sync_touch_handles(&self, ctx: &BuildContext) {
        let handles = self.touch_handles();
        let wanted = handles.touch.get() && self.enable && self.is_focused() && self.area_participant().is_none();
        let selection = if wanted { self.cursor.selection_range() } else { None };
        let knobs = selection
            .and_then(|(start, end)| {
                let bounds = self.cached_bounds.get_bounds()?;
                let layout = self.local_v2_layout(ctx)?;
                let left = bounds.x + layout.outline_left + layout.padding_left;
                let top = bounds.y + layout.outline_top + layout.padding_top;
                let knob = |offset: usize, side: HandleSide| {
                    let caret = layout.geometry.caret_geometry(offset)?;
                    let (x, y) = (caret.x - layout.scroll_x, layout.base_y + caret.y - layout.scroll_y);
                    // A caret that is scrolled out of the box of the text has no knob: it
                    // would hang over whatever is next to the field.
                    let middle = y + caret.height * 0.5;
                    let shows = (0.0..=layout.content_height).contains(&middle)
                        && (-1.0..=layout.content_width + 1.0).contains(&x);
                    shows.then(|| HandleCircle::of(Bounds::new(left + x, top + y, 0.0, caret.height), side))
                };
                Some([knob(start, HandleSide::Start), knob(end, HandleSide::End)])
            })
            .unwrap_or_default();
        // What the finger drags is where the cursor is.
        let held = handles.drag.get().zip(handles.finger.get()).and_then(|((_, grab), (_, at, _))| {
            let (start, _) = selection?;
            let [first, second] = knobs;
            let knob = if self.cursor.offset() == start { first } else { second }?;
            Some(HeldEnd {
                caret: knob.caret,
                x: at.x + grab.x,
                finger: at,
            })
        });
        handles.layer.magnify(held);
        handles.layer.show(knobs);
    }

    /// The box of the field, grown to cover its knobs, which a press has to reach.
    pub(super) fn bounds_with_handles(&self) -> Option<(Vec2d, Vec2d)> {
        self.touch_handles().layer.hit_bounds(self.cached_bounds.pos_start_end())
    }

    /// The knobs of this field.
    #[inline]
    pub(super) fn touch_handles(&self) -> Rc<TouchHandles> {
        Rc::clone(&self.touch_handles.borrow())
    }
}

#[cfg(test)]
mod tests {
    use aimer_events::pointer::{PointerButton, PointerInfo};
    use aimer_widget::{Drawable, EventElement, Rebuildable, is_pointer_claimed};

    use super::super::test_support::{commit, dummy_build_context, focused_multiline_field};
    use super::*;
    use crate::TextEditingController;

    const TEXT: &str = "first line\nother line\nthird line";

    fn touch(x: f32, y: f32) -> PointerInfo {
        PointerInfo::new(Vec2d { x, y }, PointerSource::Touch, 0, PointerButton::Primary)
    }

    fn frame(field: &RawTextField, ctx: &BuildContext) {
        field.update(ctx);
        field.sync_touch_handles(ctx);
    }

    /// Three lines, with `start..end` selected and the field last pressed by a finger.
    fn selected(ctx: &BuildContext, start: usize, end: usize) -> RawTextField {
        let field = focused_multiline_field(TextEditingController::with_text(TEXT), 3);
        frame(&field, ctx);
        field.touch_handles().touch.set(true);
        field.cursor.set_selection_anchor(Some(start));
        field.cursor.set_offset(end);
        field.sync_selection_to_controller();
        frame(&field, ctx);
        field
    }

    fn drag(field: &RawTextField, ctx: &BuildContext, knob: HandleCircle, by: &[(f32, f32)]) {
        assert!(field.on_event(&ElementEvent::PointerDown(touch(knob.center_x, knob.center_y))).is_consumed());
        for (dx, dy) in by {
            let _ = field.on_event(&ElementEvent::PointerMove(touch(knob.center_x + dx, knob.center_y + dy)));
            frame(field, ctx);
        }
    }

    #[test]
    fn a_finger_gets_knobs_and_a_mouse_does_not() {
        let ctx = dummy_build_context(300.0, 200.0);
        let field = selected(&ctx, 0, 5);
        let [start, end] = field.touch_handles().layer.knobs();
        let (start, end) = (start.expect("the start shows"), end.expect("the end shows"));
        assert!(start.center_x < end.center_x);
        assert!(start.center_y < end.center_y, "one hangs above the line and one below");

        let mouse = PointerInfo::new(Vec2d { x: 20.0, y: 10.0 }, PointerSource::Mouse, 0, PointerButton::Primary);
        let _ = field.on_event(&ElementEvent::PointerDown(mouse));
        field.cursor.set_selection_anchor(Some(0));
        frame(&field, &ctx);
        assert_eq!(field.touch_handles().layer.knobs(), [None, None]);
    }

    #[test]
    fn a_dragged_knob_follows_the_travel_of_the_finger_and_not_the_line_under_it() {
        let ctx = dummy_build_context(300.0, 200.0);
        let field = selected(&ctx, 0, 5);
        let end = field.touch_handles().layer.knobs()[1].expect("the end shows");

        drag(&field, &ctx, end, &[(0.5, 0.0)]);
        assert_eq!(field.cursor.selection_range(), Some((0, 5)), "the finger is over the next line");

        let down = ElementEvent::PointerMove(touch(end.center_x, end.center_y + end.caret.height));
        let _ = field.on_event(&down);
        frame(&field, &ctx);
        let (from, to) = field.cursor.selection_range().expect("still selected");
        assert_eq!(from, 0);
        assert!((11..=21).contains(&to), "one line down is the second line: {to}");
    }

    #[test]
    fn a_knob_dragged_past_the_other_leaves_that_one_where_it_was() {
        let ctx = dummy_build_context(300.0, 200.0);
        let field = selected(&ctx, 4, 8);
        let end = field.touch_handles().layer.knobs()[1].expect("the end shows");

        drag(&field, &ctx, end, &[(-20.0, 0.0), (-60.0, 0.0), (-300.0, 0.0)]);

        assert_eq!(field.cursor.selection_range(), Some((0, 4)));
    }

    #[test]
    fn a_dragging_finger_is_claimed_until_it_lifts_and_then_the_menu_is_asked_for() {
        let ctx = dummy_build_context(300.0, 200.0);
        let field = selected(&ctx, 0, 5);
        let end = field.touch_handles().layer.knobs()[1].expect("the end shows");
        let finger = PointerKey::new(PointerSource::Touch, 0);

        drag(&field, &ctx, end, &[(1.0, 0.0)]);
        assert!(is_pointer_claimed(finger), "a scroll view must not take it");

        let _ = field.on_event(&ElementEvent::PointerUp(touch(end.center_x, end.center_y)));
        assert!(!is_pointer_claimed(finger));
        assert!(field.mouse_held.get().is_none());
        assert!(matches!(field.pending_menu.get(), Some(MenuOrigin::Hold)));
        assert_eq!(field.cursor.selection_range(), Some((0, 5)));
    }

    #[test]
    fn typing_or_losing_the_focus_takes_the_knobs_away() {
        let ctx = dummy_build_context(300.0, 200.0);
        let field = selected(&ctx, 0, 5);
        let _ = field.on_event(&commit("x"));
        frame(&field, &ctx);
        assert_eq!(field.touch_handles().layer.knobs(), [None, None]);

        let field = selected(&ctx, 0, 5);
        let _ = field.on_event(&ElementEvent::FocusLost);
        frame(&field, &ctx);
        assert_eq!(field.touch_handles().layer.knobs(), [None, None]);
    }

    #[test]
    fn a_field_that_is_made_again_during_a_drag_goes_on_with_it() {
        let ctx = dummy_build_context(300.0, 200.0);
        let old = selected(&ctx, 0, 5);
        let end = old.touch_handles().layer.knobs()[1].expect("the end shows");
        drag(&old, &ctx, end, &[(1.0, 0.0)]);

        let field = focused_multiline_field(old.controller.clone(), 3);
        field.adopt_runtime_state_from(&old);
        drop(old);
        frame(&field, &ctx);
        let _ = field.on_event(&ElementEvent::PointerMove(touch(end.center_x + 300.0, end.center_y)));
        frame(&field, &ctx);

        assert_eq!(field.cursor.selection_range(), Some((0, 10)));
    }

    #[test]
    fn the_end_a_finger_drags_is_magnified_until_it_lifts() {
        let ctx = dummy_build_context(300.0, 200.0);
        let field = selected(&ctx, 0, 5);
        let magnified = |field: &RawTextField| field.touch_handles().layer.magnified();
        assert_eq!(magnified(&field), None, "nothing is dragged");
        let end = field.touch_handles().layer.knobs()[1].expect("the end shows");

        drag(&field, &ctx, end, &[(1.0, 0.0)]);
        let held = magnified(&field).expect("the finger is down");
        assert_eq!(held.finger.x, end.center_x + 1.0);
        assert_eq!(held.x, end.caret.x + 1.0, "between two characters, where the finger wants it");
        assert_eq!(held.caret, end.caret);

        let _ = field.on_event(&ElementEvent::PointerUp(touch(end.center_x, end.center_y)));
        frame(&field, &ctx);
        assert_eq!(magnified(&field), None);
    }
}
