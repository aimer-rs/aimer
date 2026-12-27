//! The hold a finger must complete before it starts selecting text.
//!
//! A mouse press means exactly one thing, so it selects at once. A finger press
//! does not: the same gesture starts a scroll, a fling, a tap on a link and a
//! selection, and only what happens next tells them apart. Selecting
//! immediately would therefore steal every scroll that began on top of a
//! paragraph — which is most of them.
//!
//! So a touch press is *recorded* rather than acted upon, and it is left
//! unconsumed so an enclosing scrollable can still claim it. Only once the
//! finger has rested for [`TOUCH_SELECTION_HOLD`] without wandering further
//! than [`TOUCH_SELECTION_SLOP`] does the press become a selection — the same
//! rule [`aimer_dnd`](https://docs.rs/aimer_dnd) applies to a touch drag.
//!
//! Resting is judged against the *text*, not against the window: the press
//! records where the paragraph was painted, and a paragraph that has since
//! travelled further than [`TOUCH_SELECTION_SLOP`] gives the press up. A finger
//! cannot be holding still on content that is moving, and this is what keeps the
//! scrolls that move a page without ever reporting a finger move — a touch
//! browser's scroll deltas, momentum, an animation — from selecting a word half
//! a second in.
//!
//! What a hold *is* — how long, and how much wobble — is not decided here. The
//! press is handed to the recognizer in [`aimer_gesture`], the one behind every
//! `GestureDetector`, and a selection is earned by exactly the long press a
//! button or a drag handle would report. This module only adds what is the
//! selection's own: the offset the finger landed on, and the rule about content
//! that moves.
//!
//! Like that recognizer, everything here is pure with respect to time: nothing
//! reads the clock, so a five-hundred-millisecond threshold is exercised by
//! handing in an instant rather than by sleeping.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use aimer_attribute::position::Vec2d;
use aimer_events::pointer::{PointerButton, PointerEvent, PointerInfo};
use aimer_gesture::recognize::{poll as poll_recognizer, recognize};
use aimer_gesture::state::GestureState;
use aimer_gesture::{GestureEvent, GestureMask};
use aimer_haptics::{Haptics, ImpactStyle};
use aimer_utils::AnimInstant;
use aimer_widget::{EventResult, PointerKey};

use crate::SelectionPoint;
use crate::session::{SelectionSession, SelectionSlot};

/// How long a finger must rest on a text before it starts selecting: the
/// recognizer's own long press, so a hold means the same thing here as on every
/// other widget.
pub const TOUCH_SELECTION_HOLD: Duration = aimer_gesture::LONG_PRESS_DURATION;

/// How far a finger may travel during the hold and still be resting, in logical
/// pixels: the recognizer's touch slop, which is Flutter's `kTouchSlop`. A
/// contact patch centimetres wide rolls as it presses, so a finger that meant
/// to stay still does not.
pub const TOUCH_SELECTION_SLOP: f32 = aimer_gesture::TAP_SLOP;

/// What the recognizer is asked to tell a hold apart from: resting long enough
/// is a long press, travelling past the slop first is a drag — which, for a
/// finger on text inside a page, is a scroll.
const HOLD_GESTURES: GestureMask = GestureMask::LONG_PRESS.union(GestureMask::DRAG);

/// A touch press that has not yet earned a selection.
///
/// Only what the selection adds to the press: the recognizer keeps the time and
/// the travel.
#[derive(Clone, Copy)]
struct PendingTouch {
    pointer: PointerKey,
    offset: usize,
    at: Vec2d,
    origin: Vec2d,
}

/// A hold promoted by a frame while its pointer remains down.
#[derive(Clone, Copy)]
struct PromotedTouch {
    pointer: PointerKey,
    at: Vec2d,
}

/// What a pending touch press has become.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TouchHold {
    /// Nothing is pending for this pointer; the caller handles the event as it
    /// otherwise would.
    Idle,
    /// The finger is resting, but not for long enough yet.
    Waiting,
    /// The finger wandered before the hold elapsed: it was a scroll, not a
    /// selection, and the press is forgotten.
    Abandoned,
    /// The hold completed. The selection starts at this offset — the one under
    /// the *press*, not under the finger now, because that is the character the
    /// user aimed at.
    Entered(usize),
}

/// The per-element gate that keeps a finger from selecting text until it has
/// rested.
///
/// One press is pending at a time: a second finger landing on the same text
/// replaces the first, which is what a user reaching for a two-finger scroll
/// means.
///
/// # Examples
///
/// ```ignore
/// let gate = TouchHoldGate::new();
/// let now = AnimInstant::now();
/// gate.press(pointer, 4, pos, origin, now);
///
/// assert_eq!(gate.poll(pointer, pos, now), TouchHold::Waiting);
/// assert_eq!(
///     gate.poll(pointer, pos, now + TOUCH_SELECTION_HOLD),
///     TouchHold::Entered(4),
/// );
/// ```
pub struct TouchHoldGate {
    pending: Cell<Option<PendingTouch>>,
    promoted: Cell<Option<PromotedTouch>>,
    /// The shared recognizer's view of the pending press. Only read while
    /// `pending` is set, so an idle gate still costs one [`Cell`] read.
    recognizer: RefCell<GestureState>,
}

impl TouchHoldGate {
    /// Creates a gate with nothing pending.
    #[inline]
    pub fn new() -> Self {
        Self {
            pending: Cell::new(None),
            promoted: Cell::new(None),
            recognizer: RefCell::new(GestureState::default()),
        }
    }

    /// The pending press as the recognizer sees a pointer: at `pos`, with the
    /// identity it went down with.
    #[inline]
    fn contact(pointer: PointerKey, pos: Vec2d) -> PointerInfo {
        PointerInfo::new(pos, pointer.source, pointer.id, PointerButton::Primary)
    }

    /// Drops the pending press and the recognizer's memory of it.
    #[inline]
    fn forget(&self) {
        self.pending.set(None);
        *self.recognizer.borrow_mut() = GestureState::default();
    }

    /// Records a touch press on `offset` that may become a selection.
    ///
    /// `origin` is where the text was painted when the finger landed, in
    /// absolute logical pixels. A hold is a finger resting on a *glyph*, not on
    /// a place in the window, so the press remembers where that glyph was: the
    /// frames that follow compare it against the origin they paint at, and a
    /// paragraph that has since slid — the page it sits in is being scrolled —
    /// forgets the press. See [`Self::poll_stationary`].
    ///
    /// The first animation frame is requested here. Each frame that observes a
    /// still-waiting hold requests one successor through
    /// [`Self::poll_stationary`], keeping the application idle outside the
    /// finite hold interval.
    #[inline]
    pub fn press(&self, pointer: PointerKey, offset: usize, at: Vec2d, origin: Vec2d, now: AnimInstant) {
        self.promoted.set(None);
        self.pending.set(Some(PendingTouch {
            pointer,
            offset,
            at,
            origin,
        }));
        // A fresh recognizer per press: a second finger replaces the first
        // rather than turning the pair into a pinch.
        let mut recognizer = GestureState::default();
        recognize(
            &mut recognizer,
            &PointerEvent::Down(Self::contact(pointer, at)),
            now,
            HOLD_GESTURES,
        );
        *self.recognizer.borrow_mut() = recognizer;
        aimer_events::window::request_animation_frame();
    }

    /// Forgets a pending press whose text has slid out from under the finger.
    ///
    /// `origin` is where the text is painted now. A press further than
    /// [`TOUCH_SELECTION_SLOP`] from where it was made is not a finger resting
    /// on a glyph: the content is travelling, and this finger is what is moving
    /// it. Judging it as a hold instead selects a word half a second into a
    /// scroll, which is the whole reason every judgement below passes through
    /// here first.
    ///
    /// A cancelled capture is the *other* way a hold ends, and it covers only
    /// the pages a scroll view moves by winning the finger's drag. Nothing tells
    /// this text about the rest: a touch browser reports a finger scrolling the
    /// page as scroll deltas and no pointer moves at all, momentum carries a
    /// page on by itself, and an animation moves a paragraph for reasons of its
    /// own. In each of those the press must judge itself.
    ///
    /// Costs one read of a [`Cell`] when nothing is pending, which is almost
    /// always.
    #[inline]
    pub fn forget_if_content_moved(&self, origin: Vec2d) {
        let Some(pending) = self.pending.get() else {
            return;
        };
        let dx = origin.x - pending.origin.x;
        let dy = origin.y - pending.origin.y;
        if dx * dx + dy * dy >= TOUCH_SELECTION_SLOP * TOUCH_SELECTION_SLOP {
            self.forget();
        }
    }

    /// Forgets whatever was pending, as a cancelled gesture must.
    #[inline]
    pub fn clear(&self) {
        if self.pending.get().is_some() {
            self.forget();
        }
        self.promoted.set(None);
    }

    /// Judges the pending press against where `pointer` is now.
    ///
    /// [`TouchHold::Entered`] is reported once and only once: the press is
    /// consumed by it, so the caller may act on it without guarding against a
    /// second promotion.
    pub fn poll(&self, pointer: PointerKey, pos: Vec2d, now: AnimInstant) -> TouchHold {
        let Some(pending) = self.pending.get() else {
            return TouchHold::Idle;
        };
        if pending.pointer != pointer {
            return TouchHold::Idle;
        }
        // The hold is judged before the travel, as the recognizer's release
        // does: a finger that rested for the whole threshold earned the
        // selection, whatever it has done since.
        let held = {
            let mut recognizer = self.recognizer.borrow_mut();
            poll_recognizer(&mut recognizer, now, HOLD_GESTURES)
                .iter()
                .any(|gesture| matches!(gesture, GestureEvent::LongPressStart { .. }))
        };
        if held {
            self.forget();
            return TouchHold::Entered(pending.offset);
        }
        let wandered = {
            let mut recognizer = self.recognizer.borrow_mut();
            recognize(
                &mut recognizer,
                &PointerEvent::Move(Self::contact(pointer, pos)),
                now,
                HOLD_GESTURES,
            )
            .iter()
            .any(|gesture| matches!(gesture, GestureEvent::DragStart { .. }))
        };
        if wandered {
            self.forget();
            return TouchHold::Abandoned;
        }
        TouchHold::Waiting
    }

    /// Advances a pending hold while its finger remains stationary.
    ///
    /// A pointer does not emit move events while it rests, so selectable text
    /// calls this once per requested frame. Waiting schedules only the next
    /// frame; completing the hold returns the pointer and pressed offset once.
    ///
    /// The completed pointer is remembered until release so lifting at the
    /// original position preserves the selected word. `None` therefore means
    /// either that no hold completed or that the next frame has been requested.
    ///
    /// `origin` is where this frame paints the text, so a press whose paragraph
    /// has travelled is forgotten here rather than ripening — see
    /// [`Self::forget_if_content_moved`]. A page scrolling *is* frames, so this
    /// is where a scroll that never reports a finger move is caught.
    pub fn poll_stationary(&self, now: AnimInstant, origin: Vec2d) -> Option<(PointerKey, usize)> {
        self.forget_if_content_moved(origin);
        let pending = self.pending.get()?;
        match self.poll(pending.pointer, pending.at, now) {
            TouchHold::Waiting => {
                aimer_events::window::request_animation_frame();
                None
            }
            TouchHold::Entered(offset) => {
                self.promoted.set(Some(PromotedTouch {
                    pointer: pending.pointer,
                    at: pending.at,
                }));
                Some((pending.pointer, offset))
            }
            TouchHold::Idle | TouchHold::Abandoned => None,
        }
    }

    /// Reports whether `pointer` is releasing a frame-promoted hold where it
    /// began.
    ///
    /// The promotion marker is consumed for the matching pointer. A release
    /// outside the touch slop returns `false`, allowing the caller to extend the
    /// selection to the release position instead of preserving the initial
    /// word.
    pub fn release_was_stationary(&self, pointer: PointerKey, pos: Vec2d) -> bool {
        let Some(promoted) = self.promoted.get() else {
            return false;
        };
        if promoted.pointer != pointer {
            return false;
        }
        self.promoted.set(None);
        let dx = pos.x - promoted.at.x;
        let dy = pos.y - promoted.at.y;
        dx * dx + dy * dy < TOUCH_SELECTION_SLOP * TOUCH_SELECTION_SLOP
    }

    /// Rewinds the pending press so a test can reach the far side of the hold
    /// without waiting for it.
    #[cfg(any(test, feature = "test-support"))]
    pub fn backdate(&self, by: Duration) {
        if let Some(press) = self.recognizer.borrow_mut().press.as_mut() {
            press.down_at = press.down_at - by;
        }
    }
}

/// The word around `offset`, as a hold selects it.
///
/// A completed hold that only placed a caret would look like nothing happened,
/// so it selects the word under the finger — the behaviour every touch platform
/// has. Whitespace between words is a "word" of its own here, which is what
/// keeps a hold on a gap from selecting the paragraph.
///
/// Offsets that fall inside a character, or past the end of the text, collapse
/// to an empty range rather than panicking.
pub fn word_range_at(text: &str, offset: usize) -> std::ops::Range<usize> {
    use unicode_segmentation::UnicodeSegmentation;

    if offset > text.len() || !text.is_char_boundary(offset) {
        return offset..offset;
    }
    for (start, word) in text.split_word_bound_indices() {
        let end = start + word.len();
        if offset < end {
            return start..end;
        }
    }
    // Past the last word: the caret sits at the end of the text, so the word
    // that ends there is the one the user is pointing at.
    text.split_word_bound_indices()
        .next_back()
        .map_or(offset..offset, |(start, word)| start..start + word.len())
}

/// Answers a finger landing on `offset` of a selectable text.
///
/// The press itself is only recorded — what follows tells a scroll from a hold —
/// but two things are settled here all the same.
///
/// Whatever was selected is dismissed, unless a gesture of this session is still
/// running. Tapping is how every touch platform drops a selection, and inside a
/// [`Scrollable`](https://docs.rs/aimer_scroll) the text is the only thing a tap
/// can land on: a region spanning the whole page is under the finger wherever it
/// touches, so a press elsewhere — the notification the session otherwise waits
/// for — never comes.
///
/// The pointer is *captured*, and deliberately left unclaimed. A capture decides
/// only where the events of that pointer go, so an enclosing scrollable is still
/// free to read the drag that follows as a scroll; and when it does, it cancels
/// the capture it took the gesture from, which is the one way this text ever
/// learns that its hold is off. Without it the hold would go on ripening and
/// select a word on some later frame — a fling still paints them — from a finger
/// that left the glass long ago, opening a gesture no release will ever close.
///
/// A cancelled capture is not the only way a hold ends, because it is not the
/// only way a page moves: `origin` — where this text is painted now — is
/// remembered with the press so the frames that follow can tell that the content
/// has slid out from under a finger that never moved at all. See
/// [`TouchHoldGate::poll_stationary`].
///
/// The result is left unconsumed, so the press goes on reaching the region
/// behind the text.
pub fn press_touch(
    session: &Rc<SelectionSession>,
    gate: &TouchHoldGate,
    pointer: PointerKey,
    offset: usize,
    at: Vec2d,
    origin: Vec2d,
) -> EventResult {
    if session.active_pointer().is_none() {
        session.dismiss();
    }
    gate.press(pointer, offset, at, origin, AnimInstant::now());
    EventResult::ignored().with_pointer_capture(pointer)
}

/// The origin a frame paints at, from the translation its canvas carries.
///
/// Logical pixels, to match the bounds a text saves while drawing and the
/// positions its pointer events arrive in — a press and the frames that judge it
/// must not disagree because the window is on a retina display.
#[inline]
pub fn frame_origin(abs_x: f32, abs_y: f32) -> Vec2d {
    Vec2d { x: abs_x, y: abs_y }
}

/// Opens the selection a completed hold earned, with the word under the finger
/// already highlighted.
///
/// The gesture stays open and owned by `pointer`, so the finger can go on to
/// extend the selection into the next participant. A light haptic confirms the
/// single transition from waiting to active selection.
pub fn enter_hold(session: &Rc<SelectionSession>, slot: &Rc<SelectionSlot>, offset: usize, pointer: PointerKey) {
    let word = word_range_at(&slot.text(), offset);
    session.begin_word(
        SelectionPoint::new(Rc::clone(slot), word.start),
        SelectionPoint::new(Rc::clone(slot), word.end),
        pointer,
    );
    Haptics::impact(ImpactStyle::Light);
}

#[cfg(test)]
mod tests {
    use aimer_events::pointer::PointerSource;

    use super::*;

    fn pointer(id: u64) -> PointerKey {
        PointerKey::new(PointerSource::Touch, id)
    }

    fn at(x: f32, y: f32) -> Vec2d {
        Vec2d { x, y }
    }

    #[test]
    fn content_that_slid_under_the_finger_was_a_scroll() {
        let gate = TouchHoldGate::new();
        let now = AnimInstant::now();
        gate.press(pointer(0), 3, at(10.0, 10.0), at(0.0, 0.0), now);
        gate.backdate(TOUCH_SELECTION_HOLD);

        assert_eq!(
            gate.poll_stationary(AnimInstant::now(), at(0.0, -TOUCH_SELECTION_SLOP)),
            None,
            "the page scrolled out from under the finger, so the press was a scroll"
        );
        assert_eq!(
            gate.poll_stationary(AnimInstant::now(), at(0.0, 0.0)),
            None,
            "and a page scrolled back must not bring the forgotten press back with it"
        );
    }

    #[test]
    fn a_page_that_held_still_earns_the_hold() {
        let gate = TouchHoldGate::new();
        let now = AnimInstant::now();
        gate.press(pointer(0), 3, at(10.0, 10.0), at(0.0, 0.0), now);
        gate.backdate(TOUCH_SELECTION_HOLD);

        assert_eq!(
            gate.poll_stationary(AnimInstant::now(), at(0.0, -1.0)),
            Some((pointer(0), 3)),
            "a page that barely moved is still the page the finger rested on"
        );
    }

    #[test]
    fn a_fresh_press_is_not_a_selection_yet() {
        let gate = TouchHoldGate::new();
        let now = AnimInstant::now();
        gate.press(pointer(0), 3, at(10.0, 10.0), at(0.0, 0.0), now);

        assert_eq!(gate.poll(pointer(0), at(10.0, 10.0), now), TouchHold::Waiting);
    }

    #[test]
    fn resting_long_enough_enters_the_selection_at_the_pressed_offset() {
        let gate = TouchHoldGate::new();
        let now = AnimInstant::now();
        gate.press(pointer(0), 3, at(10.0, 10.0), at(0.0, 0.0), now);

        assert_eq!(
            gate.poll(pointer(0), at(12.0, 10.0), now + TOUCH_SELECTION_HOLD),
            TouchHold::Entered(3),
            "the offset is the one under the press, not under the finger now"
        );
    }

    #[test]
    fn entering_consumes_the_press_so_it_cannot_promote_twice() {
        let gate = TouchHoldGate::new();
        let now = AnimInstant::now();
        gate.press(pointer(0), 3, at(10.0, 10.0), at(0.0, 0.0), now);
        let later = now + TOUCH_SELECTION_HOLD;

        assert_eq!(gate.poll(pointer(0), at(10.0, 10.0), later), TouchHold::Entered(3));
        assert_eq!(gate.poll(pointer(0), at(10.0, 10.0), later), TouchHold::Idle);
    }

    #[test]
    fn a_finger_that_wanders_before_the_hold_was_scrolling() {
        let gate = TouchHoldGate::new();
        let now = AnimInstant::now();
        gate.press(pointer(0), 3, at(10.0, 10.0), at(0.0, 0.0), now);

        assert_eq!(
            gate.poll(
                pointer(0),
                at(10.0, 10.0 + TOUCH_SELECTION_SLOP + 1.0),
                now + Duration::from_millis(50)
            ),
            TouchHold::Abandoned
        );
        assert_eq!(
            gate.poll(pointer(0), at(10.0, 10.0), now + TOUCH_SELECTION_HOLD),
            TouchHold::Idle,
            "an abandoned press must not come back once the hold would have elapsed"
        );
    }

    /// The gate and every `GestureDetector` draw the line in the same place:
    /// travel *past* the slop is a drag, travel of exactly the slop is not. A
    /// hold that gave up a pixel earlier than a button's long press would make
    /// the same finger mean two things on one screen.
    #[test]
    fn the_hold_ends_exactly_where_the_shared_recognizer_starts_a_drag() {
        use aimer_gesture::state::moved_beyond_slop;

        let now = AnimInstant::now();
        for travel in [TOUCH_SELECTION_SLOP, TOUCH_SELECTION_SLOP + 0.5] {
            let gate = TouchHoldGate::new();
            gate.press(pointer(0), 3, at(10.0, 10.0), at(0.0, 0.0), now);
            let moved_to = at(10.0, 10.0 + travel);

            let drags = moved_beyond_slop(
                &TouchHoldGate::contact(pointer(0), at(10.0, 10.0)),
                &TouchHoldGate::contact(pointer(0), moved_to),
            );
            let expected = if drags {
                TouchHold::Abandoned
            } else {
                TouchHold::Waiting
            };

            assert_eq!(
                gate.poll(pointer(0), moved_to, now + Duration::from_millis(50)),
                expected,
                "travel of {travel} px"
            );
        }
    }

    /// The thresholds are the recognizer's, not a copy of them.
    #[test]
    fn the_hold_thresholds_are_the_shared_recognizers() {
        assert_eq!(TOUCH_SELECTION_HOLD, aimer_gesture::LONG_PRESS_DURATION);
        assert_eq!(TOUCH_SELECTION_SLOP, aimer_gesture::tap_slop(PointerSource::Touch));
    }

    #[test]
    fn a_wobble_within_the_slop_keeps_the_press_alive() {
        let gate = TouchHoldGate::new();
        let now = AnimInstant::now();
        gate.press(pointer(0), 3, at(10.0, 10.0), at(0.0, 0.0), now);

        assert_eq!(
            gate.poll(pointer(0), at(14.0, 12.0), now + Duration::from_millis(100)),
            TouchHold::Waiting
        );
    }

    #[test]
    fn another_finger_does_not_promote_this_press() {
        let gate = TouchHoldGate::new();
        let now = AnimInstant::now();
        gate.press(pointer(0), 3, at(10.0, 10.0), at(0.0, 0.0), now);

        assert_eq!(
            gate.poll(pointer(1), at(10.0, 10.0), now + TOUCH_SELECTION_HOLD),
            TouchHold::Idle
        );
        assert_eq!(
            gate.poll(pointer(0), at(10.0, 10.0), now + TOUCH_SELECTION_HOLD),
            TouchHold::Entered(3),
            "the second finger must not have consumed the first one's press"
        );
    }

    #[test]
    fn clearing_forgets_the_press() {
        let gate = TouchHoldGate::new();
        let now = AnimInstant::now();
        gate.press(pointer(0), 3, at(10.0, 10.0), at(0.0, 0.0), now);
        gate.clear();

        assert_eq!(
            gate.poll(pointer(0), at(10.0, 10.0), now + TOUCH_SELECTION_HOLD),
            TouchHold::Idle
        );
    }

    #[test]
    fn a_hold_selects_the_word_under_the_finger() {
        assert_eq!(word_range_at("Hello brave world", 8), 6..11);
        assert_eq!(word_range_at("Hello brave world", 6), 6..11);
        assert_eq!(word_range_at("Hello brave world", 0), 0..5);
    }

    #[test]
    fn a_hold_on_a_gap_selects_only_the_gap() {
        assert_eq!(word_range_at("Hello brave world", 5), 5..6);
    }

    #[test]
    fn a_hold_at_the_very_end_selects_the_last_word() {
        let text = "Hello world";
        assert_eq!(word_range_at(text, text.len()), 6..11);
    }

    #[test]
    fn an_offset_inside_a_character_selects_nothing() {
        // The four bytes of an emoji: only `0` and `4` are boundaries.
        assert_eq!(word_range_at("🙂", 2), 2..2);
    }

    #[test]
    fn an_empty_text_selects_nothing() {
        assert_eq!(word_range_at("", 0), 0..0);
    }

    /// One line of `text`, ten logical pixels a character, at `y = 0`.
    fn held_line(text: &str) -> (Rc<SelectionSession>, Rc<SelectionSlot>, Rc<crate::selectable::TextGeometry>) {
        let window = aimer_widget::base::WindowHandle::headless(winit::dpi::PhysicalSize::new(400, 800), 1.0);
        let session = SelectionSession::new(
            window.clone(),
            Rc::new(crate::selectable::SelectionCoordinator::default()),
            aimer_widget::base::Color::Rgba(51, 153, 255, 96),
        );
        let geometry = Rc::new(crate::selectable::TextGeometry::new(window));
        geometry.bounds.save(0.0, 0.0, text.len() as f32 * 10.0, 16.0);
        *geometry.regions.borrow_mut() = (0..text.len())
            .map(|index| {
                crate::TextHitRegion::new(
                    index..index + 1,
                    aimer_attribute::Bounds::new(index as f32 * 10.0, 0.0, 10.0, 16.0),
                )
            })
            .collect();
        let slot = session.register(Rc::from(text), Rc::downgrade(&geometry) as _);
        slot.stamp();
        session.begin_frame();
        (session, slot, geometry)
    }

    #[test]
    fn a_held_word_stays_selected_whichever_way_the_finger_then_goes() {
        let (session, slot, _geometry) = held_line("one three five");
        enter_hold(&session, &slot, 6, pointer(0));
        assert_eq!(slot.selected_range(), Some(4..9), "the word under the finger");

        for (x, expected) in [(60.0, 4..9), (10.0, 1..9), (120.0, 4..12), (0.0, 0..9), (70.0, 4..9)] {
            assert!(session.extend_to_position(x, 8.0, pointer(0)));
            assert_eq!(slot.selected_range(), Some(expected), "finger at {x}");
        }
        session.end(pointer(0));
        assert_eq!(slot.selected_range(), Some(4..9));
    }

    #[test]
    fn a_word_held_in_an_earlier_gesture_does_not_hold_the_next_one() {
        let (session, slot, _geometry) = held_line("one three five");
        enter_hold(&session, &slot, 6, pointer(0));
        session.end(pointer(0));

        session.begin(SelectionPoint::new(Rc::clone(&slot), 0), pointer(1));
        assert!(session.extend_to_position(20.0, 8.0, pointer(1)));
        assert_eq!(slot.selected_range(), Some(0..2));
    }
}
