//! Scrolling a field while a finger holds a selection at its edge.
//!
//! The text of a field that scrolls is a scrollable of its own to the drag, as a code
//! block in a page is: see [`edge_scroll`]. It is asked before the page around it, and
//! leaves an axis to the page once there is no more text that way.
//!
//! The view does not follow the caret meanwhile. The caret goes where the finger points,
//! which can be at the line that is half out of view, and bringing that one into view
//! puts another under the finger: the field would run on, at the speed of the frames.

use aimer_attribute::bounds::Bounds;
use aimer_attribute::position::Vec2d;
use aimer_widget::edge_scroll::{self, edge_velocity, hand_over, scrolled};

use super::RawTextField;

/// The time a first step is taken for, in seconds.
const FIRST_STEP: f32 = 1.0 / 120.0;
/// The most a late frame counts for, so that a stall does not throw the text.
const MAX_STEP: f32 = 0.05;

impl RawTextField {
    /// The name the field has as a scrollable, which the one that replaces it keeps.
    #[inline]
    pub(super) fn edge_scope(&self) -> usize {
        self.touch_handles.borrow().scope()
    }

    /// Whether a finger is dragging a selection over the text of this field.
    #[inline]
    pub(super) fn is_edge_held(&self) -> bool {
        edge_scroll::held_scope() == Some(self.edge_scope())
    }

    /// The box the text shows in, as the last layout placed it, in window pixels.
    pub(super) fn text_box(&self) -> Option<Bounds> {
        let (x, y, ..) = self.cached_bounds.get_bounds().map(|bounds| (bounds.x, bounds.y))?;
        let (left, top) = self.caret_origin.get();
        let (width, height) = self.caret_viewport.get()?;
        Some(Bounds::new(x + left, y + top, width, height))
    }

    /// Scrolls the text if a finger is held at its edge.
    ///
    /// Called when a frame begins to lay the field out, before anything reads where it is
    /// scrolled to. One read of a cell while no selection is dragged.
    pub(super) fn scroll_at_edge(&self) {
        let Some(drag) = edge_scroll::pending_for(self.edge_scope()) else {
            return;
        };
        let Some(view) = self.text_box() else {
            hand_over(true, None);
            hand_over(false, None);
            return;
        };
        let handles = self.touch_handles();
        let now = self.now();
        let elapsed = handles
            .stepped
            .replace(Some(now))
            .map(|last| now.duration_since(last).as_secs_f32())
            .filter(|elapsed| *elapsed <= MAX_STEP)
            .unwrap_or(FIRST_STEP);

        let (view_x, view_y) = ((view.x, view.x + view.width), (view.y, view.y + view.height));
        let velocity = |asked: bool, (start, end): (f32, f32), at: f32| {
            if asked { edge_velocity(start, end, at) } else { 0.0 }
        };
        let across = velocity(drag.horizontal, view_x, drag.at.x);
        let down = velocity(drag.vertical, view_y, drag.at.y);
        let (moves_x, moves_y) = (self.has_text_beyond_x(across), self.has_text_beyond_y(down));
        if drag.vertical && !moves_y {
            hand_over(true, self.scrolls_vertically().then_some(view_y));
        }
        if drag.horizontal && !moves_x {
            hand_over(false, self.scrolls_horizontally().then_some(view_x));
        }
        if !moves_x && !moves_y {
            return;
        }
        // These take the delta of a wheel, which counts the other way.
        if moves_y {
            self.scroll_vertical(-down * elapsed);
        }
        if moves_x {
            self.shift_horizontal(-across * elapsed);
        }
        self.reveal_caret.set(false);
        scrolled();
        self.follow_scrolled_text();
        // Nothing marked the field, so a frame alone would not come back to it.
        self.caret_context().request_repaint();
        aimer_events::window::request_animation_frame();
    }

    /// Whether the text goes on past the end of the view, or the start for a negative `way`.
    fn has_text_beyond_y(&self, way: f32) -> bool {
        self.scrolls_vertically() && has_room(way, self.scroll_y.get(), self.scroll_y_extent.get())
    }

    fn has_text_beyond_x(&self, way: f32) -> bool {
        self.scrolls_horizontally()
            && self
                .horizontal_extent()
                .is_some_and(|extent| has_room(way, self.scroll_x.get(), extent))
    }

    /// `at` for a finger that drags a selection: past the edge it means the last text that
    /// shows, and not what is scrolled away there.
    pub(super) fn within_text_box(&self, at: Vec2d) -> Vec2d {
        match self.text_box() {
            Some(view) => Vec2d {
                x: at.x.max(view.x).min(view.x + view.width - 1.0),
                y: at.y.max(view.y).min(view.y + view.height - 1.0),
            },
            None => at,
        }
    }
}

/// Whether a text scrolled to `at` of `extent` can go further in the direction of `way`.
fn has_room(way: f32, at: f32, extent: f32) -> bool {
    (way > 0.0 && at < extent) || (way < 0.0 && at > 0.0)
}
