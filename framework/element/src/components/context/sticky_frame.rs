//! Where the scroll viewport and the enclosing container are, as an element
//! that sticks needs them.
//!
//! [`BuildContext::visible_rect`](super::BuildContext::visible_rect) is not the
//! viewport: a scrollable inflates it so rows are prepared before they are
//! needed. A sticky element has to follow the *real* viewport edge, and it has
//! to stop at the end of its container, so both rectangles travel with the
//! context.
//!
//! Every container that places a child at an offset already shifts the visible
//! rectangle by that offset. The rectangles are therefore stored relative to the
//! visible rectangle's origin: whatever shifts the visible rectangle keeps them
//! correct without knowing they exist, and a context whose visible rectangle is
//! unknown simply has no frame.

use super::BuildContext;

/// `[x, y, width, height]` with `NaN` in the first slot when absent. A sentinel
/// rather than an `Option` keeps the per-child clone of a context at 16 bytes
/// for each rectangle.
pub(super) type Slot = [f32; 4];

/// The value of an unset [`Slot`].
pub(super) const UNSET: Slot = [f32::NAN, 0.0, 0.0, 0.0];

#[inline]
fn is_set(slot: &Slot) -> bool {
    !slot[0].is_nan()
}

/// `rect`, made relative to the origin of `visible`.
#[inline]
pub(super) fn relative(rect: (f32, f32, f32, f32), visible: (f32, f32, f32, f32)) -> Slot {
    [rect.0 - visible.0, rect.1 - visible.1, rect.2, rect.3]
}

/// A relative `slot`, made local again against `visible`.
#[inline]
fn absolute(slot: &Slot, visible: (f32, f32, f32, f32)) -> Option<(f32, f32, f32, f32)> {
    is_set(slot).then(|| (slot[0] + visible.0, slot[1] + visible.1, slot[2], slot[3]))
}

impl BuildContext<'_> {
    /// The scroll viewport this context's descendants are shown through, as
    /// `(x, y, width, height)` in this context's local space, or `None` when no
    /// scrollable is known to show them.
    ///
    /// Unlike [`visible_rect`](Self::visible_rect) this is exactly what the
    /// scrollable shows, not the larger window it prepares. It is `None`
    /// whenever the visible rectangle is.
    #[inline]
    pub fn scroll_viewport(&self) -> Option<(f32, f32, f32, f32)> {
        absolute(&self.scroll_viewport, self.visible_rect?)
    }

    /// Declares `viewport`, in this context's local space, as the scroll
    /// viewport of everything below.
    ///
    /// Call it after [`set_visible_rect`](Self::set_visible_rect): the viewport
    /// is kept relative to the visible rectangle. Without a visible rectangle
    /// there is nothing to be relative to, so the viewport is cleared.
    #[inline]
    pub fn set_scroll_viewport(&mut self, viewport: (f32, f32, f32, f32)) {
        self.scroll_viewport = self
            .visible_rect
            .map_or(UNSET, |visible| relative(viewport, visible));
    }

    /// The box of the container that laid this context's element out, as
    /// `(x, y, width, height)` in local space, or `None` when the container did
    /// not say.
    ///
    /// A sticky element stays inside it, as CSS's containing block.
    #[inline]
    pub fn container_rect(&self) -> Option<(f32, f32, f32, f32)> {
        absolute(&self.container_rect, self.visible_rect?)
    }

    /// Declares `container`, in this context's local space, as the box that
    /// lays out what is below. A container calls it for each child it places,
    /// after setting that child's visible rectangle.
    #[inline]
    pub fn set_container_rect(&mut self, container: (f32, f32, f32, f32)) {
        self.container_rect = self
            .visible_rect
            .map_or(UNSET, |visible| relative(container, visible));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::tests::context as ctx;

    #[test]
    fn without_a_visible_rect_there_is_no_frame() {
        let mut ctx = ctx();
        ctx.set_visible_rect(None);
        ctx.set_scroll_viewport((0.0, 0.0, 100.0, 100.0));
        ctx.set_container_rect((0.0, 0.0, 100.0, 400.0));
        assert_eq!(ctx.scroll_viewport(), None);
        assert_eq!(ctx.container_rect(), None);
    }

    #[test]
    fn the_viewport_is_exact_even_when_the_visible_rect_is_larger() {
        let mut ctx = ctx();
        // A scrollable prepares 200 more on each side than it shows.
        ctx.set_visible_rect(Some((0.0, 300.0, 100.0, 500.0)));
        ctx.set_scroll_viewport((0.0, 500.0, 100.0, 100.0));
        assert_eq!(ctx.scroll_viewport(), Some((0.0, 500.0, 100.0, 100.0)));
    }

    #[test]
    fn shifting_the_visible_rect_moves_the_frame_with_it() {
        let mut ctx = ctx();
        ctx.set_visible_rect(Some((0.0, 300.0, 100.0, 500.0)));
        ctx.set_scroll_viewport((0.0, 500.0, 100.0, 100.0));
        ctx.set_container_rect((0.0, 0.0, 100.0, 1000.0));

        // A container places the child 120 down: its local space is 120 up.
        let mut child = ctx.clone();
        child.set_visible_rect(ctx.visible_rect().map(|(x, y, w, h)| (x, y - 120.0, w, h)));

        assert_eq!(child.scroll_viewport(), Some((0.0, 380.0, 100.0, 100.0)));
        assert_eq!(child.container_rect(), Some((0.0, -120.0, 100.0, 1000.0)));
    }

    #[test]
    fn a_context_without_a_frame_reports_none() {
        let mut ctx = ctx();
        ctx.set_visible_rect(Some((0.0, 0.0, 10.0, 10.0)));
        assert_eq!(ctx.scroll_viewport(), None);
        assert_eq!(ctx.container_rect(), None);
    }
}
