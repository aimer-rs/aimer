//! Keeping the text caret in view: the focused field says where its caret is, and
//! the scrollable that holds it brings that place into the visible part of its
//! viewport.
//!
//! A field can only keep its caret inside *itself*. When the field sits in a
//! scrollable and the keyboard takes the bottom of the window, or a line of
//! typing moves the caret below the fold, something above the field has to
//! scroll. That something is the nearest enclosing scrollable, and this module is
//! how the two find each other without either knowing the other's type:
//!
//! 1. A scrollable draws its child inside its own `update`, so it brackets that
//!    call with [`enter_scope`]. Whatever the child paints during it has the
//!    scrollable as an ancestor.
//! 2. The focused field [`publish_caret`]s its caret rectangle, in logical window
//!    pixels, every time it paints. The scopes that are open at that moment are
//!    exactly its enclosing scrollables, innermost last, and are recorded with
//!    the rectangle.
//! 3. Something that makes the caret worth showing — the field gaining focus, an
//!    edit moving the caret, the keyboard rising — calls [`request_reveal`].
//! 4. On its next `update` the innermost enclosing scrollable asks
//!    [`pending_for`] and, if it is the one, moves its offset by
//!    [`reveal_delta`] and reports how far in [`consume`].
//!
//! Only the innermost scrollable acts. A request stays pending for a short budget
//! of frames instead of being answered once, because the room the scrollable has
//! to scroll into may not exist yet: the keyboard's animation shrinks the viewport
//! a little more each frame, and the range to scroll grows with it.
//!
//! A field that no scrollable can bring above the on-screen keyboard is brought there by
//! what holds the whole page or dialog, its *layer*: it opens [`enter_layer`] around its
//! content and asks [`caret_in_layer`] after it, which says whether that is needed.
//!
//! Nothing here is read on a frame that has no focused caret and no request.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use aimer_attribute::Bounds;

use crate::components::interaction_bounds::{InteractionBounds, InteractionSource};

/// How many scrollable updates a request stays pending for.
///
/// Long enough to outlast a keyboard animation at any refresh rate (a quarter of
/// a second is 30 frames at 120 Hz), short enough that a request nobody can
/// satisfy is forgotten before the user has had time to scroll away from it.
const REQUEST_FRAMES: u32 = 90;

/// How many consecutive updates may find the caret already in view before the
/// request is considered answered.
///
/// More than one, because the update that answers a request can run before the
/// field has painted at its new place.
const QUIET_FRAMES: u32 = 3;

/// A caret's rectangle in logical window pixels.
///
/// Only the edges a scrollable needs; the field reports its caret as a
/// one-pixel-wide rectangle one line high.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CaretRegion {
    /// The left edge.
    pub left: f32,
    /// The top edge.
    pub top: f32,
    /// The right edge.
    pub right: f32,
    /// The bottom edge.
    pub bottom: f32,
}

impl CaretRegion {
    /// Creates a region from its edges.
    #[inline]
    pub const fn new(left: f32, top: f32, right: f32, bottom: f32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    /// The region moved by `dx` and `dy`.
    #[inline]
    pub fn shifted(self, dx: f32, dy: f32) -> Self {
        Self::new(self.left + dx, self.top + dy, self.right + dx, self.bottom + dy)
    }
}

/// How far content has to move toward its end for `target` to lie inside
/// `view`, keeping `margin` clear of both edges.
///
/// Positive is "scroll forward" (the target is past the end of the view),
/// negative is "scroll back". `0.0` when the target already fits, and when the
/// view is too small to hold it the target's start is aligned with the view's, so
/// the part a person is about to type at is the part that shows. Anything that is
/// not a number moves nothing.
///
/// # Examples
///
/// ```
/// use aimer_element::caret_reveal::reveal_delta;
///
/// // A caret 20 px below a view that ends at 500, with a 10 px margin.
/// assert_eq!(reveal_delta(100.0, 500.0, 505.0, 525.0, 10.0), 35.0);
/// // One already inside it.
/// assert_eq!(reveal_delta(100.0, 500.0, 200.0, 220.0, 10.0), 0.0);
/// ```
pub fn reveal_delta(view_start: f32, view_end: f32, target_start: f32, target_end: f32, margin: f32) -> f32 {
    let finite = view_start.is_finite()
        && view_end.is_finite()
        && target_start.is_finite()
        && target_end.is_finite()
        && margin.is_finite();
    if !finite || view_end <= view_start || target_end < target_start {
        return 0.0;
    }
    let margin = margin.max(0.0);
    let lead = target_start - margin - view_start;
    let trail = target_end + margin - view_end;
    if (target_end - target_start) + 2.0 * margin > view_end - view_start {
        // Cannot all fit: the start is what a person is typing at.
        return lead;
    }
    if lead < 0.0 {
        lead
    } else if trail > 0.0 {
        trail
    } else {
        0.0
    }
}

/// What the focused field last said about its caret.
#[derive(Default)]
struct Published {
    region: CaretRegion,
    /// The whole field.
    field: CaretRegion,
    /// What it was painted in.
    around: Around,
    /// The scopes open when it was painted, outermost first.
    ancestors: Vec<usize>,
    present: bool,
}

/// What the content that is updating now is in, as far as the keyboard goes.
#[derive(Clone, Copy, Default)]
struct Around {
    /// The layer, and how far it is lifted.
    layer: Option<(usize, f32)>,
    /// Whether something in the layer keeps the content clear of the keyboard: room that is
    /// left for it, or the innermost scrollable.
    sheltered: bool,
    /// The same without the innermost scrollable, for what is in another one.
    room_left: bool,
}

aimer_tls::thread_local! {
    static AROUND: Cell<Around> = const {
        Cell::new(Around {
            layer: None,
            sheltered: false,
            room_left: false,
        })
    };
    /// The scopes currently open, outermost first.
    static SCOPES: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) };
    /// Where the viewport of each scope is, for as long as its [`ScopeView`] lives.
    static VIEWS: RefCell<Vec<(usize, Weak<View>)>> = const { RefCell::new(Vec::new()) };
    static CARET: RefCell<Published> = RefCell::new(Published::default());
    /// Scrollable updates the current request has left.
    static PENDING: Cell<u32> = const { Cell::new(0) };
    /// Consecutive updates that found nothing to move.
    static QUIET: Cell<u32> = const { Cell::new(0) };
}

/// Closes the scope [`enter_scope`] opened when dropped.
#[must_use = "the scope closes as soon as the guard is dropped"]
pub struct ScopeGuard(());

impl Drop for ScopeGuard {
    fn drop(&mut self) {
        SCOPES.with(|scopes| {
            scopes.borrow_mut().pop();
        });
    }
}

/// Opens a scope named `id` for as long as the guard lives.
///
/// A scrollable holds it around the call that draws its child, with an `id` that
/// is stable for as long as the scrollable is — the address of its state is.
pub fn enter_scope(id: usize) -> ScopeGuard {
    SCOPES.with(|scopes| scopes.borrow_mut().push(id));
    ScopeGuard(())
}

/// Restores what was around the content before it when dropped.
#[must_use = "it ends as soon as the guard is dropped"]
pub struct AroundGuard(Around);

impl Drop for AroundGuard {
    fn drop(&mut self) {
        AROUND.set(self.0);
    }
}

/// Opens the layer `id`: a page or a dialog, which is drawn `lift` logical pixels above its
/// place to keep the field in it clear of the on-screen keyboard.
pub fn enter_layer(id: usize, lift: f32) -> AroundGuard {
    AroundGuard(AROUND.replace(Around {
        layer: Some((id, lift)),
        ..Around::default()
    }))
}

/// Says that what updates while the guard lives is laid out in the room the keyboard
/// leaves, so that no layer has to be lifted for it.
pub fn leave_room() -> AroundGuard {
    let around = AROUND.get();
    AROUND.set(Around {
        sheltered: true,
        room_left: true,
        ..around
    });
    AroundGuard(around)
}

/// Says that what updates while the guard lives is in a scrollable, and whether that one
/// can scroll it above the keyboard.
pub fn enter_scrollable(clears_keyboard: bool) -> AroundGuard {
    let around = AROUND.get();
    AROUND.set(Around {
        sheltered: clears_keyboard || around.room_left,
        ..around
    });
    AroundGuard(around)
}

/// How far the layer that is updating now is lifted.
///
/// What decides whether a lift is needed adds this to where it is, or the answer would
/// depend on the lift that follows from it.
#[inline]
pub fn layer_lift() -> f32 {
    AROUND.get().layer.map_or(0.0, |(_, lift)| lift)
}

/// The focused field, as a layer sees it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LayerCaret {
    /// There is none, or it is in another layer.
    Elsewhere,
    /// Something in the layer keeps it clear of the keyboard.
    Sheltered,
    /// Only the layer can. Both are where they would be without the lift.
    Exposed {
        /// The caret.
        caret: CaretRegion,
        /// The whole field.
        field: CaretRegion,
    },
}

/// Where the focused field is for the layer `id`.
pub fn caret_in_layer(id: usize) -> LayerCaret {
    CARET.with(|published| {
        let published = published.borrow();
        match published.around.layer {
            Some((layer, lift)) if published.present && layer == id => {
                if published.around.sheltered {
                    return LayerCaret::Sheltered;
                }
                LayerCaret::Exposed {
                    caret: published.region.shifted(0.0, lift),
                    field: published.field.shifted(0.0, lift),
                }
            }
            _ => LayerCaret::Elsewhere,
        }
    })
}

/// Where the viewport of a scrollable is, for what paints above every clip and has to
/// leave out what is scrolled away. Kept by the scrollable, and forgotten with it.
///
/// The viewport is kept by its place in the scrollable. A page that slides in is drawn
/// somewhere else in every frame without being updated, so where it was at its last
/// update says nothing.
#[derive(Default)]
pub struct ScopeView {
    view: Rc<View>,
    /// The scope it is known as, so that a frame does not look it up again.
    known_as: Cell<Option<usize>>,
}

struct View {
    /// The scrollable itself, which moves with its render node.
    place: InteractionBounds,
    /// The viewport as it was measured together with `place`.
    measured: Cell<Bounds>,
    /// The scope around the scrollable, which clips it.
    around: Cell<Option<usize>>,
}

impl Default for View {
    fn default() -> Self {
        Self {
            place: InteractionBounds::new(),
            measured: Cell::new(Bounds::new(0.0, 0.0, 0.0, 0.0)),
            around: Cell::new(None),
        }
    }
}

impl ScopeView {
    /// Says that the scope `id` shows its content at `view`, while the scrollable itself
    /// is at `place`, both in logical window pixels.
    ///
    /// Called before the scope is entered: only the part inside the scrollables around
    /// it shows.
    pub fn publish(&self, id: usize, place: Bounds, view: Bounds) {
        self.view.place.set_bounds(place);
        self.view.measured.set(view);
        self.view.around.set(innermost_scope());
        if self.known_as.replace(Some(id)) == Some(id) {
            return;
        }
        VIEWS.with(|views| {
            let mut views = views.borrow_mut();
            views.retain(|(known, view)| *known != id && view.strong_count() > 0);
            views.push((id, Rc::downgrade(&self.view)));
        });
    }

    /// Follows the render node of the scrollable: `source` is the one its own
    /// [`InteractionBounds`] adopts.
    #[inline]
    pub fn adopt(&self, source: InteractionSource) {
        self.view.place.adopt(source);
    }
}

/// The part of the window the scope `id` shows its content in, in logical pixels.
pub fn view_of(id: usize) -> Option<Bounds> {
    let view = VIEWS.with(|views| {
        let views = views.borrow();
        views.iter().find(|(known, _)| *known == id)?.1.upgrade()
    })?;
    let (measured, (dx, dy)) = (view.measured.get(), view.place.origin_shift());
    let shown = Bounds::new(measured.x + dx, measured.y + dy, measured.width, measured.height);
    // A scope is never around itself; the check keeps a stale name from looping.
    match view.around.get().filter(|around| *around != id).and_then(view_of) {
        Some(around) => Some(overlap(shown, around)),
        None => Some(shown),
    }
}

fn overlap(one: Bounds, other: Bounds) -> Bounds {
    let (x, y) = (one.x.max(other.x), one.y.max(other.y));
    let right = (one.x + one.width).min(other.x + other.width);
    let bottom = (one.y + one.height).min(other.y + other.height);
    Bounds::new(x, y, (right - x).max(0.0), (bottom - y).max(0.0))
}

/// The innermost scope that is open, which is the scrollable around whatever is
/// updating now.
#[inline]
pub fn innermost_scope() -> Option<usize> {
    SCOPES.with(|scopes| scopes.borrow().last().copied())
}

/// Records where the focused field's caret is, and which scopes enclose it.
///
/// Called from the field's paint. A caret that merely moved because something
/// scrolled asks for nothing, or the scroll would start over; only the first
/// caret after there was none asks, and only while a keyboard is up.
pub fn publish_caret(region: CaretRegion) {
    publish_field(region, region);
}

/// Like [`publish_caret`], with the box of the `field` as well: over the on-screen keyboard
/// all of a field shows that fits there, and not only the line of its caret.
pub fn publish_field(region: CaretRegion, field: CaretRegion) {
    let first = CARET.with(|caret| {
        let mut caret = caret.borrow_mut();
        let first = !caret.present;
        caret.region = region;
        caret.field = field;
        caret.around = AROUND.get();
        caret.present = true;
        caret.ancestors.clear();
        SCOPES.with(|scopes| caret.ancestors.extend_from_slice(&scopes.borrow()));
        first
    });
    // A field that takes focus while the keyboard is up. The keyboard may even have announced
    // itself inside the event that focused the field, before there was a caret for that
    // announcement to reveal, so the first caret asks for itself.
    if first && crate::keyboard_inset::keyboard_insets().is_visible() {
        request_reveal();
    }
}

/// Forgets the caret, because the field lost focus, and any request for it.
pub fn clear_caret() {
    CARET.with(|caret| caret.borrow_mut().present = false);
    PENDING.set(0);
    QUIET.set(0);
}

/// Asks the enclosing scrollable to bring the caret into view, and for the
/// frames that takes.
pub fn request_reveal() {
    if CARET.with(|caret| caret.borrow().present) {
        PENDING.set(REQUEST_FRAMES);
        QUIET.set(0);
        aimer_events::window::request_animation_frame();
    }
}

/// Forgets a pending request, as when the user takes over the scrolling.
pub fn cancel_reveal() {
    PENDING.set(0);
}

/// The caret to reveal, if a request is pending and the scope `id` is the
/// innermost one that encloses the caret.
pub fn pending_for(id: usize) -> Option<CaretRegion> {
    if PENDING.get() == 0 {
        return None;
    }
    CARET.with(|caret| {
        let caret = caret.borrow();
        (caret.present && caret.ancestors.last() == Some(&id)).then_some(caret.region)
    })
}

/// The box of the field that [`pending_for`] gave the caret of.
pub fn published_field() -> CaretRegion {
    CARET.with(|caret| caret.borrow().field)
}

/// Reports that the scope the caret is in moved its content `moved` logical
/// pixels toward its end along the vertical (`vertical`) or horizontal axis.
///
/// The published caret is shifted the same way, because the field is not
/// guaranteed to paint again before the scrollable's next update, and a caret
/// that is believed to be where it was would be revealed twice. Spends one frame
/// of the request's budget.
pub fn consume(vertical: bool, moved: f32) {
    if vertical {
        consume_by(0.0, moved);
    } else {
        consume_by(moved, 0.0);
    }
}

/// Like [`consume`], for a scope that moved its content along both axes in the
/// same update: `dx` logical pixels toward its right end and `dy` toward its
/// bottom end.
///
/// A single call spends one frame of the request's budget, however many axes
/// moved.
pub fn consume_by(dx: f32, dy: f32) {
    PENDING.set(PENDING.get().saturating_sub(1));
    QUIET.set(0);
    if !dx.is_finite() || !dy.is_finite() {
        return;
    }
    CARET.with(|caret| {
        let mut caret = caret.borrow_mut();
        caret.region = caret.region.shifted(-dx, -dy);
        caret.field = caret.field.shifted(-dx, -dy);
    });
}

/// Reports that the caret is already inside the view, so nothing needed to move.
///
/// A few of these in a row end the request, and the frames it would otherwise
/// keep asking for. Not to be confused with `consume(_, 0.0)`: that is a caret
/// that is still out of view but could not be moved yet, as when the keyboard has
/// not finished making room, and it keeps the request alive.
pub fn settled() {
    PENDING.set(PENDING.get().saturating_sub(1));
    let quiet = QUIET.get() + 1;
    QUIET.set(quiet);
    if quiet >= QUIET_FRAMES {
        PENDING.set(0);
    }
}

#[cfg(test)]
pub(crate) fn is_pending() -> bool {
    PENDING.get() > 0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reset() {
        clear_caret();
        SCOPES.with(|scopes| scopes.borrow_mut().clear());
    }

    fn caret_in(scopes: &[usize], region: CaretRegion) {
        let guards: Vec<_> = scopes.iter().map(|id| enter_scope(*id)).collect();
        publish_caret(region);
        drop(guards);
    }

    #[test]
    fn a_layer_is_told_of_its_own_caret_unless_something_in_it_makes_room() {
        reset();
        let (caret, field) = (CaretRegion::new(0.0, 310.0, 1.0, 330.0), CaretRegion::new(0.0, 300.0, 90.0, 340.0));
        assert_eq!(caret_in_layer(1), LayerCaret::Elsewhere);
        let publish = || {
            publish_field(caret, field);
            caret_in_layer(1)
        };
        let exposed = LayerCaret::Exposed {
            caret: caret.shifted(0.0, 25.0),
            field: field.shifted(0.0, 25.0),
        };
        {
            let _layer = enter_layer(1, 25.0);
            assert_eq!(layer_lift(), 25.0);
            assert_eq!(publish(), exposed, "where it would be without the lift");
            assert_eq!(caret_in_layer(2), LayerCaret::Elsewhere);
            {
                let _page = enter_scrollable(true);
                assert_eq!(publish(), LayerCaret::Sheltered);
                let _row = enter_scrollable(false);
                assert_eq!(publish(), exposed, "only the innermost one acts");
            }
            let _room = leave_room();
            assert_eq!(publish(), LayerCaret::Sheltered);
            let _row = enter_scrollable(false);
            assert_eq!(publish(), LayerCaret::Sheltered, "the room is around the row too");
        }
        assert_eq!(layer_lift(), 0.0);
        reset();
        assert_eq!(caret_in_layer(1), LayerCaret::Elsewhere);
    }

    #[test]
    fn a_target_below_the_view_scrolls_forward_by_what_hangs_out_and_the_margin() {
        assert_eq!(reveal_delta(100.0, 500.0, 505.0, 525.0, 10.0), 35.0);
    }

    #[test]
    fn a_target_above_the_view_scrolls_back() {
        assert_eq!(reveal_delta(100.0, 500.0, 60.0, 80.0, 10.0), -50.0);
    }

    #[test]
    fn a_target_inside_the_margins_moves_nothing() {
        assert_eq!(reveal_delta(100.0, 500.0, 200.0, 220.0, 10.0), 0.0);
        assert_eq!(reveal_delta(100.0, 500.0, 110.0, 490.0, 10.0), 0.0);
    }

    #[test]
    fn a_target_the_view_cannot_hold_is_aligned_by_its_start() {
        // 300 px tall in a 200 px view: show where it begins.
        assert_eq!(reveal_delta(100.0, 300.0, 250.0, 550.0, 10.0), 140.0);
    }

    #[test]
    fn nonsense_moves_nothing() {
        assert_eq!(reveal_delta(f32::NAN, 500.0, 505.0, 525.0, 10.0), 0.0);
        assert_eq!(reveal_delta(100.0, 500.0, f32::INFINITY, 525.0, 10.0), 0.0);
        assert_eq!(reveal_delta(500.0, 100.0, 505.0, 525.0, 10.0), 0.0, "an inverted view");
    }

    #[test]
    fn a_view_is_clipped_by_the_one_around_it_and_forgotten_with_its_scrollable() {
        reset();
        let (outer, inner) = (ScopeView::default(), ScopeView::default());
        let page = Bounds::new(0.0, 100.0, 300.0, 200.0);
        outer.publish(71, page, page);
        {
            let _outer = enter_scope(71);
            let block = Bounds::new(10.0, 250.0, 100.0, 100.0);
            inner.publish(72, block, block);
        }
        let shows = view_of(72).expect("just published");
        assert_eq!((shows.x, shows.y, shows.width, shows.height), (10.0, 250.0, 100.0, 50.0));
        drop(inner);
        assert!(view_of(72).is_none());
        assert!(view_of(71).is_some());
    }

    #[test]
    fn only_the_innermost_enclosing_scope_is_asked() {
        reset();
        caret_in(&[7, 9], CaretRegion::new(0.0, 600.0, 1.0, 620.0));

        request_reveal();

        assert_eq!(pending_for(9), Some(CaretRegion::new(0.0, 600.0, 1.0, 620.0)));
        assert_eq!(pending_for(7), None, "the outer scrollable leaves it to the inner one");
        assert_eq!(pending_for(3), None, "an unrelated scrollable is not asked");
        reset();
    }

    #[test]
    fn nothing_is_pending_until_it_is_requested() {
        reset();
        caret_in(&[7], CaretRegion::new(0.0, 600.0, 1.0, 620.0));

        assert_eq!(pending_for(7), None);
        reset();
    }

    #[test]
    fn a_request_without_a_caret_is_ignored() {
        reset();

        request_reveal();

        assert!(!is_pending());
    }

    #[test]
    fn a_caret_in_no_scrollable_is_never_pending_for_one() {
        reset();
        caret_in(&[], CaretRegion::new(0.0, 600.0, 1.0, 620.0));

        request_reveal();

        assert_eq!(pending_for(7), None);
        reset();
    }

    #[test]
    fn consuming_shifts_the_caret_the_way_the_content_moved() {
        reset();
        caret_in(&[7], CaretRegion::new(10.0, 600.0, 11.0, 620.0));
        request_reveal();

        consume(true, 80.0);

        assert_eq!(pending_for(7), Some(CaretRegion::new(10.0, 520.0, 11.0, 540.0)));
        consume(false, 5.0);
        assert_eq!(pending_for(7), Some(CaretRegion::new(5.0, 520.0, 6.0, 540.0)));
        reset();
    }

    #[test]
    fn consuming_both_axes_shifts_the_caret_and_spends_one_frame() {
        reset();
        caret_in(&[7], CaretRegion::new(10.0, 600.0, 11.0, 620.0));
        request_reveal();

        consume_by(4.0, 80.0);

        assert_eq!(pending_for(7), Some(CaretRegion::new(6.0, 520.0, 7.0, 540.0)));
        assert_eq!(PENDING.get(), REQUEST_FRAMES - 1);
        reset();
    }

    #[test]
    fn a_request_is_forgotten_after_its_budget_of_frames() {
        reset();
        caret_in(&[7], CaretRegion::new(0.0, 600.0, 1.0, 620.0));
        request_reveal();

        for _ in 0..REQUEST_FRAMES {
            assert!(pending_for(7).is_some());
            // Out of view, but with no room to scroll into yet.
            consume(true, 0.0);
        }

        assert_eq!(pending_for(7), None);
        reset();
    }

    #[test]
    fn a_caret_that_is_already_in_view_ends_the_request_after_a_few_quiet_frames() {
        reset();
        caret_in(&[7], CaretRegion::new(0.0, 100.0, 1.0, 120.0));
        request_reveal();

        for _ in 0..QUIET_FRAMES - 1 {
            settled();
            assert!(pending_for(7).is_some(), "one quiet frame is not an answer");
        }
        settled();

        assert_eq!(pending_for(7), None);
        reset();
    }

    #[test]
    fn moving_the_content_restarts_the_quiet_count() {
        reset();
        caret_in(&[7], CaretRegion::new(0.0, 600.0, 1.0, 620.0));
        request_reveal();

        for _ in 0..QUIET_FRAMES - 1 {
            settled();
        }
        consume(true, 4.0);
        for _ in 0..QUIET_FRAMES - 1 {
            settled();
        }

        assert!(pending_for(7).is_some());
        reset();
    }

    #[test]
    fn a_new_request_starts_the_quiet_count_again() {
        reset();
        caret_in(&[7], CaretRegion::new(0.0, 600.0, 1.0, 620.0));
        request_reveal();
        for _ in 0..QUIET_FRAMES - 1 {
            settled();
        }

        request_reveal();
        for _ in 0..QUIET_FRAMES - 1 {
            settled();
        }

        assert!(pending_for(7).is_some());
        reset();
    }

    #[test]
    fn a_published_caret_does_not_ask_for_anything() {
        reset();
        caret_in(&[7], CaretRegion::new(0.0, 600.0, 1.0, 620.0));
        request_reveal();
        consume(true, 0.0);
        cancel_reveal();

        // A caret that moved because the content scrolled.
        caret_in(&[7], CaretRegion::new(0.0, 500.0, 1.0, 520.0));

        assert_eq!(pending_for(7), None);
        reset();
    }

    #[test]
    fn losing_focus_forgets_the_caret_and_the_request() {
        reset();
        caret_in(&[7], CaretRegion::new(0.0, 600.0, 1.0, 620.0));
        request_reveal();

        clear_caret();

        assert_eq!(pending_for(7), None);
        assert!(!is_pending());
        reset();
    }

    #[test]
    fn a_scope_closes_when_its_guard_is_dropped() {
        reset();
        {
            let _outer = enter_scope(1);
            let _inner = enter_scope(2);
        }

        caret_in(&[], CaretRegion::default());

        request_reveal();
        assert_eq!(pending_for(1), None);
        assert_eq!(pending_for(2), None);
        reset();
    }

    #[test]
    fn a_caret_that_first_shows_while_the_keyboard_is_up_asks_to_be_revealed() {
        reset();
        // The keyboard can announce itself inside the very event that focused the field, before
        // the field has painted a caret to reveal: the request has nothing to act on yet.
        crate::set_keyboard_insets(crate::KeyboardInsets::new(300.0, std::time::Duration::ZERO));
        assert!(!is_pending());

        caret_in(&[7], CaretRegion::new(0.0, 600.0, 1.0, 620.0));

        assert!(pending_for(7).is_some());
        crate::set_keyboard_insets(crate::KeyboardInsets::HIDDEN);
        reset();
    }

    #[test]
    fn a_caret_that_first_shows_without_a_keyboard_asks_for_nothing() {
        reset();
        crate::set_keyboard_insets(crate::KeyboardInsets::HIDDEN);

        caret_in(&[7], CaretRegion::new(0.0, 600.0, 1.0, 620.0));

        assert_eq!(pending_for(7), None);
        reset();
    }

    #[test]
    fn repainting_a_caret_that_is_already_shown_asks_for_nothing() {
        reset();
        crate::set_keyboard_insets(crate::KeyboardInsets::new(300.0, std::time::Duration::ZERO));
        caret_in(&[7], CaretRegion::new(0.0, 600.0, 1.0, 620.0));
        cancel_reveal();

        // A scroll moves it and the field paints again: that is not a new caret.
        caret_in(&[7], CaretRegion::new(0.0, 500.0, 1.0, 520.0));

        assert_eq!(pending_for(7), None);
        crate::set_keyboard_insets(crate::KeyboardInsets::HIDDEN);
        reset();
    }

    #[test]
    fn the_keyboard_rising_asks_for_the_caret_to_be_shown() {
        reset();
        caret_in(&[7], CaretRegion::new(0.0, 600.0, 1.0, 620.0));

        crate::set_keyboard_insets(crate::KeyboardInsets::new(300.0, std::time::Duration::ZERO));

        assert!(pending_for(7).is_some());
        crate::set_keyboard_insets(crate::KeyboardInsets::HIDDEN);
        reset();
    }

    /// A page that is pushed updates once, off screen, and is then only drawn elsewhere.
    #[test]
    fn a_view_goes_where_its_scrollable_is_drawn() {
        use aimer_cupid::draw_cmd::{Rect, RenderTree};
        reset();
        let tree = RenderTree::new();
        let node = tree.add_root(Rect::new(400.0, 50.0, 300.0, 200.0)).unwrap();
        let view = ScopeView::default();
        // The text begins ten pixels into the field.
        view.publish(73, Bounds::new(400.0, 50.0, 300.0, 200.0), Bounds::new(410.0, 60.0, 280.0, 180.0));
        view.adopt(InteractionSource::new(tree.clone(), node, (300.0, 200.0)));
        assert_eq!(view_of(73).map(|view| (view.x, view.y)), Some((410.0, 60.0)));
        tree.set_bounds(node, Rect::new(0.0, 50.0, 300.0, 200.0)).unwrap();
        assert_eq!(view_of(73).map(|view| (view.x, view.y)), Some((10.0, 60.0)));
    }
}
