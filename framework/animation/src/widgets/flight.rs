//! Page elements that travel from where an item sits to where they rest.
//!
//! A page that opens out of an item (see [`ExpandSpec`](crate::ExpandSpec)) can
//! let some of what the item shows, such as a title, move into its place on the
//! page instead of fading in there. The page and the transition that drives it
//! live in different subtrees, so they meet through a tag, as a
//! [`SharedElement`](crate::SharedElement) does: the transition publishes how far
//! each tagged element has travelled with [`set_flight`], and a [`FlightPaint`]
//! around the element on the page presents it there, from the item's place to
//! its own.

use aimer_widget::CreatedAt;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use aimer_attribute::position::Vec2d;
use aimer_attribute::size::{ResolvedSize, Size};
use aimer_canvas::Mat3;
use aimer_events::element::ElementEvent;
use aimer_widget::base::*;
use aimer_widget::{
    AnyElement, ContentHash, ContentHasher, Drawable, Element, EventElement, EventResult, Key, LayoutElement,
    Rebuildable, VisitorElement, Widget, request_isolated_animation_frame,
};

use super::animated_paint::{PaintPresentation, PresentationClip};
use super::container_transform::ElementBounds;

/// How far a tagged element has travelled, and from where.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Flight {
    /// Where the element starts, in logical pixels from the window's top-left
    /// corner: the place on the item that it leaves.
    pub from: ElementBounds,
    /// `0.0` with the element on `from`, `1.0` with it at rest. Values outside
    /// that range, or that are not numbers, are treated as at rest.
    pub progress: f32,
    /// How big the element is where it starts, as a fraction of its size at
    /// rest, since text on an item is usually smaller than on the page.
    pub scale_from: f32,
}

impl Flight {
    /// How the element, which rests with its top-left corner at `home` in the
    /// window, is shown on this flight.
    ///
    /// It scales and moves from `from` to `home` together, about its top-left
    /// corner. It is not faded: it is a part of the page, which fades in as it
    /// is, so that it takes over from the item's own part, drawn just under it.
    pub fn presentation(&self, home: (f32, f32)) -> PaintPresentation {
        let t = if self.progress.is_finite() {
            self.progress.clamp(0.0, 1.0)
        } else {
            1.0
        };
        let scale_from = if self.scale_from.is_finite() && self.scale_from > 0.0 {
            self.scale_from
        } else {
            1.0
        };
        let scale = scale_from + (1.0 - scale_from) * t;
        let dx = (self.from.x - home.0) * (1.0 - t);
        let dy = (self.from.y - home.1) * (1.0 - t);
        PaintPresentation {
            transform: Mat3::translate(dx, dy).mul(&Mat3::scale(scale, scale)),
            ..PaintPresentation::IDENTITY_OPAQUE
        }
    }
}

aimer_tls::thread_local! {
    static FLIGHTS: RefCell<HashMap<Key, Flight>> = RefCell::new(HashMap::new());
}

/// Publishes how far the element tagged `tag` has travelled.
///
/// A transition calls this on every frame it plays; see [`clear_flight`] for the
/// end of the flight.
pub fn set_flight(tag: &Key, flight: Flight) {
    FLIGHTS.with(|flights| {
        flights.borrow_mut().insert(tag.clone(), flight);
    });
}

/// Ends the flight of the element tagged `tag`, which then rests where the page
/// put it.
pub fn clear_flight(tag: &Key) {
    FLIGHTS.with(|flights| {
        flights.borrow_mut().remove(tag);
    });
}

/// How far the element tagged `tag` has travelled, or `None` if it is at rest.
pub fn flight(tag: &Key) -> Option<Flight> {
    FLIGHTS.with(|flights| flights.borrow().get(tag).copied())
}

/// Presents its child on the flight published for `tag`, and unchanged when
/// there is none.
///
/// It changes nothing about layout or input: the child is laid out and hit as at
/// rest, and only what is drawn moves. Like [`AnimatedPaint`](crate::AnimatedPaint)
/// it never rebuilds or records the child again, and it asks for frames only
/// while a flight is published.
///
/// # Examples
///
/// ```
/// use aimer_animation::FlightPaint;
/// use aimer_widget::ErrorWidget;
///
/// let title = FlightPaint::new("post-title-42", ErrorWidget::new("A title"));
/// ```
pub struct FlightPaint<W> {
    tag: Key,
    child: W,
    /// Where this widget was created, for an inspector.
    created_at: CreatedAt,
}

impl<W: Widget> FlightPaint<W> {
    /// Wraps `child`, which flies on the flight published for `tag`.
    #[inline]
    #[track_caller]
    pub fn new(tag: impl Into<Key>, child: W) -> Self {
        Self {
            created_at: CreatedAt::here(),
            tag: tag.into(),
            child,
        }
    }
}

impl<W: Widget + 'static> Widget for FlightPaint<W> {
    fn hash(&self) -> Option<ContentHash> {
        let mut hasher = ContentHasher::named("FlightPaint");
        std::hash::Hash::hash(&self.tag, &mut hasher);
        hasher.write_child(self.child.hash());
        hasher.finish_hash()
    }

    fn name(&self) -> &'static str {
        "FlightPaint"
    }

    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        FlightPaintElement {
            child: self.child.to_element(ctx),
            tag: self.tag,
            flying: Cell::new(false),
            clip: PresentationClip::default(),
        }
        .boxed()
        .created_at(self.created_at)
    }
}

/// Retained implementation behind [`FlightPaint`].
struct FlightPaintElement {
    child: AnyElement,
    tag: Key,
    /// Whether the last frame presented a flight, so that the frame after it
    /// ends puts the child back.
    flying: Cell<bool>,
    clip: PresentationClip,
}

// Safety: widget rendering and the retained element tree are single-threaded.
unsafe impl Send for FlightPaintElement {}
unsafe impl Sync for FlightPaintElement {}

impl Drawable for FlightPaintElement {
    fn update(&self, ctx: &BuildContext) {
        self.child.update(ctx);
    }

    #[inline]
    fn can_paint(&self, ctx: &BuildContext) -> bool {
        ctx.device_scale.is_finite() && ctx.device_scale > 0.0
    }

    #[inline]
    fn paint(&self, _ctx: &BuildContext) {}

    fn sync_paint_state(&self, ctx: &BuildContext) -> bool {
        let flight = flight(&self.tag);
        if flight.is_none() && !self.flying.get() {
            // At rest and was at rest: nothing to present, and nothing to ask for.
            return true;
        }
        self.child.sync_paint_geometry(ctx);
        let size = self.child.computed_size(ctx);
        let presentation = match flight {
            Some(flight) => {
                // The next frame must come back here to follow the flight on,
                // or to see it end. Everything a frame changes is the child's
                // presentation set below, so it may revisit this element alone.
                request_isolated_animation_frame(ctx);
                let home = ctx
                    .local_v2_node_handle()
                    .and_then(|node| node.world_bounds())
                    .map_or((0.0, 0.0), |(x, y, _, _)| (x, y));
                flight.presentation(home)
            }
            None => PaintPresentation::IDENTITY_OPAQUE,
        };
        self.flying.set(flight.is_some());
        presentation.apply_to_child(ctx, 0, size, &self.clip)
    }

    #[inline]
    fn update_retained(&self, ctx: &BuildContext) {
        self.child.update(ctx);
    }
}

impl VisitorElement for FlightPaintElement {
    fn visit_children<'a>(&'a self, visitor: &mut dyn FnMut(&'a dyn Element)) {
        visitor(self.child.as_ref());
    }

    fn event_children<'a>(&'a self, visitor: &mut dyn FnMut(&'a dyn Element)) {
        visitor(self.child.as_ref());
    }

    fn structural_children<'a>(&'a self, visitor: &mut dyn FnMut(&'a dyn Element)) {
        visitor(self.child.as_ref());
    }

    fn focus_children<'a>(&'a self, visitor: &mut dyn FnMut(&'a dyn Element)) {
        visitor(self.child.as_ref());
    }
}

impl Element for FlightPaintElement {
    fn name(&self) -> &'static str {
        "FlightPaintElement"
    }
}

impl EventElement for FlightPaintElement {
    fn event_tree_role(&self) -> aimer_widget::EventTreeRole {
        aimer_widget::EventTreeRole::IndexedHitTestBoundary
    }

    fn on_event(&self, event: &ElementEvent) -> EventResult {
        self.child.on_event(event)
    }
}

impl Rebuildable for FlightPaintElement {
    fn rebuild_if_dirty(&self, ctx: &BuildContext) {
        self.child.rebuild_if_dirty(ctx);
    }
}

impl LayoutElement for FlightPaintElement {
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
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flight_at(progress: f32) -> Flight {
        Flight {
            from: ElementBounds::new(30.0, 200.0, 300.0, 20.0),
            progress,
            scale_from: 0.5,
        }
    }

    fn close(a: Mat3, b: Mat3) {
        for (a, b) in a.cols.iter().flatten().zip(b.cols.iter().flatten()) {
            assert!((a - b).abs() < 1e-4, "{a:?} != {b:?}");
        }
    }

    #[test]
    fn it_starts_on_the_item_and_ends_at_rest() {
        let home = (20.0, 80.0);

        let start = flight_at(0.0).presentation(home);
        close(
            start.transform,
            Mat3::translate(10.0, 120.0).mul(&Mat3::scale(0.5, 0.5)),
        );

        let end = flight_at(1.0).presentation(home);
        close(end.transform, Mat3::identity());
        assert_eq!(end.opacity, 1.0);
    }

    #[test]
    fn it_scales_and_moves_together_and_leaves_fading_to_the_page() {
        let middle = flight_at(0.5).presentation((20.0, 80.0));

        close(
            middle.transform,
            Mat3::translate(5.0, 60.0).mul(&Mat3::scale(0.75, 0.75)),
        );
        for progress in [0.0, 0.2, 0.5, 1.0] {
            assert_eq!(flight_at(progress).presentation((20.0, 80.0)).opacity, 1.0);
        }
    }

    #[test]
    fn a_flight_that_is_not_a_number_is_at_rest() {
        for progress in [f32::NAN, f32::INFINITY, 4.0, -2.0] {
            assert!(flight_at(progress).presentation((20.0, 80.0)).is_finite());
        }
        close(
            flight_at(f32::NAN).presentation((20.0, 80.0)).transform,
            Mat3::identity(),
        );
        // A start size that is nothing is no scaling at all.
        let flat = Flight {
            scale_from: 0.0,
            ..flight_at(0.0)
        };
        assert!(flat.presentation((20.0, 80.0)).is_finite());
    }

    #[test]
    fn a_flight_is_published_by_tag_and_ends_when_cleared() {
        let tag = Key::from("flight-test-title");
        assert_eq!(flight(&tag), None);

        set_flight(&tag, flight_at(0.25));
        assert_eq!(flight(&tag), Some(flight_at(0.25)));
        assert_eq!(flight(&Key::from("flight-test-other")), None);

        set_flight(&tag, flight_at(0.75));
        assert_eq!(flight(&tag), Some(flight_at(0.75)));
        clear_flight(&tag);
        assert_eq!(flight(&tag), None);
    }
}
