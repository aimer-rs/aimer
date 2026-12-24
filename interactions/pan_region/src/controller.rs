//! The zoom and the offset of a [`crate::PanRegion`], and the arithmetic that keeps them right.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

/// The zoom and the offset of a pan region.
///
/// Positions are in logical pixels from the top left of the region. The child, which is as large as the region when fitted, is
/// drawn at `offset + scale * point`, so `scale == 1.0` and `offset == (0, 0)` is the child as fitted. A controller is cheap to
/// clone and every clone is the same controller.
///
/// The region tells the controller how large it is and where it is on the window as it is laid out. Until it has, the offset
/// cannot be bounded, and the child cannot be moved.
#[derive(Clone)]
pub struct PanController {
    inner: Rc<Inner>,
}

struct Inner {
    scale: Cell<f32>,
    offset: Cell<(f32, f32)>,
    min_scale: Cell<f32>,
    max_scale: Cell<f32>,
    /// The size of the region.
    size: Cell<(f32, f32)>,
    /// Where the top left of the region is on the window.
    origin: Cell<(f32, f32)>,
    listeners: RefCell<Vec<(u64, Rc<dyn Fn()>)>>,
    next_listener: Cell<u64>,
}

/// Keeps a function called when a [`PanController`] changes, until it is dropped.
#[must_use = "the function is not called after the listener is dropped"]
pub struct PanListener {
    inner: Weak<Inner>,
    id: u64,
}

impl Default for PanController {
    fn default() -> Self {
        Self::new()
    }
}

impl PanController {
    /// The most the child is zoomed unless [`PanController::with_scale_range`] says otherwise.
    pub const DEFAULT_MAX_SCALE: f32 = 32.0;

    /// A controller for the child as fitted, which may be zoomed from fitted to 32 times that.
    pub fn new() -> Self {
        Self::with_scale_range(1.0, Self::DEFAULT_MAX_SCALE)
    }

    /// A controller for the child as fitted, which may be zoomed from `min` to `max` times that. A range that is not positive and
    /// finite, or is the wrong way round, is the default.
    pub fn with_scale_range(min: f32, max: f32) -> Self {
        let valid = min.is_finite() && max.is_finite() && min > 0.0 && max >= min;
        let (min, max) = if valid {
            (min, max)
        } else {
            (1.0, Self::DEFAULT_MAX_SCALE)
        };
        Self {
            inner: Rc::new(Inner {
                scale: Cell::new(1f32.clamp(min, max)),
                offset: Cell::new((0.0, 0.0)),
                min_scale: Cell::new(min),
                max_scale: Cell::new(max),
                size: Cell::new((0.0, 0.0)),
                origin: Cell::new((0.0, 0.0)),
                listeners: RefCell::new(Vec::new()),
                next_listener: Cell::new(0),
            }),
        }
    }

    /// How far the child is zoomed: `1.0` is as fitted.
    pub fn scale(&self) -> f32 {
        self.inner.scale.get()
    }

    /// Where the top left of the child is, in logical pixels from the top left of the region.
    pub fn offset(&self) -> (f32, f32) {
        self.inner.offset.get()
    }

    /// The size of the region, which is nothing until it has been laid out.
    pub fn size(&self) -> (f32, f32) {
        self.inner.size.get()
    }

    /// Whether the child is as fitted: not zoomed and not moved.
    pub fn is_fitted(&self) -> bool {
        self.scale() == 1.0 && self.offset() == (0.0, 0.0)
    }

    /// Zooms by `factor` about `focal`, a point of the region: what is under it stays under it, as far as the region stays covered.
    /// A factor or a point that is not a number changes nothing, and the zoom stays within its range.
    pub fn zoom_at(&self, factor: f32, focal: (f32, f32)) {
        if !(factor.is_finite() && factor > 0.0 && focal.0.is_finite() && focal.1.is_finite()) {
            return;
        }
        let before = self.scale();
        let after = (before * factor).clamp(self.inner.min_scale.get(), self.inner.max_scale.get());
        let (x, y) = self.offset();
        // A point of the child, `c`, is drawn at `offset + scale * c`, and the one under `focal` is to stay there.
        let ratio = after / before;
        let moved = self.bounded(
            (focal.0 - (focal.0 - x) * ratio, focal.1 - (focal.1 - y) * ratio),
            after,
        );
        self.set(after, moved);
    }

    /// Zooms by `factor` about a point of the window, such as where a pinch happens.
    pub fn zoom_at_window(&self, factor: f32, point: (f32, f32)) {
        let (ox, oy) = self.inner.origin.get();
        self.zoom_at(factor, (point.0 - ox, point.1 - oy));
    }

    /// Zooms by `factor` about the middle of the region.
    pub fn zoom_by(&self, factor: f32) {
        let (width, height) = self.size();
        self.zoom_at(factor, (width / 2.0, height / 2.0));
    }

    /// Moves the child by `dx` and `dy`, as far as the region stays covered. A move that is not a number changes nothing.
    pub fn pan_by(&self, dx: f32, dy: f32) {
        if !(dx.is_finite() && dy.is_finite()) {
            return;
        }
        let scale = self.scale();
        let (x, y) = self.offset();
        self.set(scale, self.bounded((x + dx, y + dy), scale));
    }

    /// Puts the child back as fitted.
    pub fn reset(&self) {
        self.set(
            1f32.clamp(self.inner.min_scale.get(), self.inner.max_scale.get()),
            (0.0, 0.0),
        );
    }

    /// Sets where the region is and how large: what the region does as it is laid out. The offset is kept within the new size, and
    /// listeners are told only if that changed it: where the region is on the window is not part of what they see.
    pub fn set_viewport(&self, origin: (f32, f32), size: (f32, f32)) {
        let valid = |value: f32| value.is_finite() && value >= 0.0;
        if !(valid(size.0) && valid(size.1) && origin.0.is_finite() && origin.1.is_finite()) {
            return;
        }
        self.inner.origin.set(origin);
        self.inner.size.set(size);
        let scale = self.scale();
        self.set(scale, self.bounded(self.offset(), scale));
    }

    /// Calls `listener` whenever the zoom or the offset changes, until the returned guard is dropped.
    pub fn listen(&self, listener: Rc<dyn Fn()>) -> PanListener {
        let id = self.inner.next_listener.get();
        self.inner.next_listener.set(id + 1);
        self.inner.listeners.borrow_mut().push((id, listener));
        PanListener {
            inner: Rc::downgrade(&self.inner),
            id,
        }
    }

    /// `offset` brought to where the child covers the region at `scale`: the child is not moved past an edge. A child that is
    /// smaller than the region, which is zoomed out below fitted, is in the middle. Nothing but zero is possible before the region
    /// is known.
    fn bounded(&self, offset: (f32, f32), scale: f32) -> (f32, f32) {
        let (width, height) = self.size();
        let axis = |value: f32, extent: f32| {
            let low = extent * (1.0 - scale);
            if low >= 0.0 { low / 2.0 } else { value.clamp(low, 0.0) }
        };
        (axis(offset.0, width), axis(offset.1, height))
    }

    /// Sets the zoom and the offset, and tells the listeners if either changed.
    fn set(&self, scale: f32, offset: (f32, f32)) {
        if scale == self.scale() && offset == self.offset() {
            return;
        }
        self.inner.scale.set(scale);
        self.inner.offset.set(offset);
        // Cloned out first: a listener may use the controller, or drop its own guard.
        let listeners: Vec<Rc<dyn Fn()>> = self
            .inner
            .listeners
            .borrow()
            .iter()
            .map(|(_, listener)| Rc::clone(listener))
            .collect();
        for listener in listeners {
            listener();
        }
    }
}

impl Drop for PanListener {
    fn drop(&mut self) {
        if let Some(inner) = self.inner.upgrade() {
            inner.listeners.borrow_mut().retain(|(id, _)| *id != self.id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EPS: f32 = 1e-3;

    fn near(a: (f32, f32), b: (f32, f32)) -> bool {
        (a.0 - b.0).abs() < EPS && (a.1 - b.1).abs() < EPS
    }

    /// A controller whose region is 200 by 100, at (10, 20) of the window.
    fn controller() -> PanController {
        let controller = PanController::new();
        controller.set_viewport((10.0, 20.0), (200.0, 100.0));
        controller
    }

    #[test]
    fn a_new_controller_is_fitted() {
        let controller = PanController::new();
        assert_eq!(controller.scale(), 1.0);
        assert_eq!(controller.offset(), (0.0, 0.0));
        assert!(controller.is_fitted());
    }

    #[test]
    fn zooming_about_a_point_keeps_what_is_under_it_under_it() {
        let controller = controller();
        controller.zoom_at(2.0, (150.0, 40.0));
        assert!((controller.scale() - 2.0).abs() < EPS);
        // The point of the child that was at (150, 40) is at 150 * 2 + ox: ox = 150 - 300 = -150, oy = 40 - 80 = -40.
        assert!(near(controller.offset(), (-150.0, -40.0)), "{:?}", controller.offset());
        controller.zoom_at(1.5, (50.0, 60.0));
        // The child's point under (50, 60) is ((50 + 150) / 2, (60 + 40) / 2) = (100, 50), and stays there at scale 3.
        assert!((controller.scale() - 3.0).abs() < EPS);
        assert!(
            near(controller.offset(), (50.0 - 300.0, 60.0 - 150.0)),
            "{:?}",
            controller.offset()
        );
    }

    #[test]
    fn the_child_never_leaves_an_empty_edge_so_a_zoom_at_a_corner_keeps_that_corner() {
        let controller = controller();
        controller.zoom_at(4.0, (0.0, 0.0));
        assert!(near(controller.offset(), (0.0, 0.0)));
        // Moved all the way to the bottom right, which the zoom keeps there: at 8 times, the bottom right of the child is still at
        // the bottom right of the region.
        controller.pan_by(-1e9, -1e9);
        controller.zoom_at(2.0, (200.0, 100.0));
        assert!((controller.scale() - 8.0).abs() < EPS);
        assert!(
            near(controller.offset(), (200.0 * (1.0 - 8.0), 100.0 * (1.0 - 8.0))),
            "{:?}",
            controller.offset()
        );
        // Zooming out about the middle would leave an edge, so the offset is pulled in.
        controller.zoom_at(0.125, (100.0, 50.0));
        assert_eq!(controller.scale(), 1.0);
        assert_eq!(controller.offset(), (0.0, 0.0));
    }

    #[test]
    fn zooming_stays_between_the_least_and_the_most_and_ignores_what_is_not_a_factor() {
        let controller = controller();
        controller.zoom_at(1000.0, (10.0, 10.0));
        assert_eq!(controller.scale(), PanController::DEFAULT_MAX_SCALE);
        controller.zoom_at(0.0001, (10.0, 10.0));
        assert_eq!(controller.scale(), 1.0);
        assert_eq!(controller.offset(), (0.0, 0.0), "fitted again, so in the middle");
        controller.zoom_at(2.0, (10.0, 10.0));
        let (scale, offset) = (controller.scale(), controller.offset());
        for factor in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.0, -2.0] {
            controller.zoom_at(factor, (10.0, 10.0));
            assert_eq!((controller.scale(), controller.offset()), (scale, offset), "{factor}");
        }
        controller.zoom_at(2.0, (f32::NAN, 10.0));
        assert_eq!(
            (controller.scale(), controller.offset()),
            (scale, offset),
            "a focal that is not a point"
        );
    }

    #[test]
    fn a_window_point_is_taken_from_the_origin_of_the_region() {
        let a = controller();
        let b = controller();
        a.zoom_at_window(2.0, (160.0, 60.0));
        b.zoom_at(2.0, (150.0, 40.0));
        assert!(near(a.offset(), b.offset()));
    }

    #[test]
    fn zooming_by_a_factor_is_about_the_middle_of_the_region() {
        let a = controller();
        let b = controller();
        a.zoom_by(2.0);
        b.zoom_at(2.0, (100.0, 50.0));
        assert!(near(a.offset(), b.offset()));
        assert!(near(a.offset(), (-100.0, -50.0)));
    }

    #[test]
    fn moving_is_by_what_it_is_told_and_stops_where_the_edge_of_the_child_meets_the_region() {
        let controller = controller();
        controller.pan_by(30.0, 30.0);
        assert_eq!(controller.offset(), (0.0, 0.0), "a fitted child has nowhere to go");
        controller.zoom_at(2.0, (100.0, 50.0));
        controller.pan_by(40.0, -10.0);
        assert!(near(controller.offset(), (-60.0, -60.0)), "{:?}", controller.offset());
        controller.pan_by(1e9, 1e9);
        assert!(near(controller.offset(), (0.0, 0.0)));
        controller.pan_by(-1e9, -1e9);
        assert!(near(controller.offset(), (-200.0, -100.0)));
        controller.pan_by(f32::NAN, 5.0);
        assert!(near(controller.offset(), (-200.0, -100.0)));
    }

    #[test]
    fn a_child_cannot_be_moved_before_the_region_is_known() {
        let controller = PanController::new();
        controller.zoom_by(2.0);
        controller.pan_by(10.0, 10.0);
        assert_eq!(controller.offset(), (0.0, 0.0));
    }

    #[test]
    fn a_smaller_region_pulls_the_offset_in_and_a_fitted_child_stays_put() {
        let controller = controller();
        controller.zoom_at(4.0, (100.0, 50.0));
        controller.pan_by(-1e9, -1e9);
        assert!(near(controller.offset(), (-600.0, -300.0)));
        controller.set_viewport((10.0, 20.0), (100.0, 50.0));
        assert!(near(controller.offset(), (-300.0, -150.0)), "{:?}", controller.offset());
    }

    #[test]
    fn a_child_that_is_zoomed_out_below_fitted_is_in_the_middle() {
        let controller = PanController::with_scale_range(0.5, 4.0);
        controller.set_viewport((0.0, 0.0), (200.0, 100.0));
        controller.zoom_at(0.5, (0.0, 0.0));
        assert!((controller.scale() - 0.5).abs() < EPS);
        assert!(near(controller.offset(), (50.0, 25.0)), "{:?}", controller.offset());
    }

    #[test]
    fn a_range_that_cannot_be_is_the_default() {
        for (min, max) in [
            (0.0, 4.0),
            (-1.0, 4.0),
            (4.0, 2.0),
            (f32::NAN, 4.0),
            (1.0, f32::INFINITY),
        ] {
            let controller = PanController::with_scale_range(min, max);
            controller.set_viewport((0.0, 0.0), (10.0, 10.0));
            controller.zoom_at(1000.0, (0.0, 0.0));
            assert_eq!(controller.scale(), PanController::DEFAULT_MAX_SCALE, "{min} {max}");
        }
    }

    #[test]
    fn resetting_fits_the_child() {
        let controller = controller();
        controller.zoom_at(3.0, (20.0, 20.0));
        controller.reset();
        assert!(controller.is_fitted());
        assert_eq!(controller.offset(), (0.0, 0.0));
    }

    #[test]
    fn a_listener_is_told_of_each_change_and_of_none_that_changes_nothing_and_stops_when_dropped() {
        let controller = controller();
        let told = Rc::new(Cell::new(0));
        let counted = Rc::clone(&told);
        let listener = controller.listen(Rc::new(move || counted.set(counted.get() + 1)));
        controller.reset();
        assert_eq!(told.get(), 0, "already fitted");
        controller.zoom_by(2.0);
        controller.pan_by(-5.0, -5.0);
        assert_eq!(told.get(), 2);
        controller.pan_by(0.0, 0.0);
        controller.zoom_by(f32::NAN);
        assert_eq!(told.get(), 2);
        controller.set_viewport((10.0, 20.0), (200.0, 100.0));
        assert_eq!(told.get(), 2, "the same viewport");
        controller.reset();
        assert_eq!(told.get(), 3);
        drop(listener);
        controller.zoom_by(2.0);
        assert_eq!(told.get(), 3);
    }

    #[test]
    fn a_listener_may_use_the_controller_that_called_it() {
        let controller = controller();
        let seen = Rc::new(Cell::new(0.0));
        let (reader, store) = (controller.clone(), Rc::clone(&seen));
        let _listener = controller.listen(Rc::new(move || store.set(reader.scale())));
        controller.zoom_by(2.0);
        assert!((seen.get() - 2.0).abs() < EPS);
    }

    #[test]
    fn the_region_moving_on_the_window_changes_nothing_that_is_seen_so_nobody_is_told() {
        let controller = controller();
        let told = Rc::new(Cell::new(0));
        let counted = Rc::clone(&told);
        let _listener = controller.listen(Rc::new(move || counted.set(counted.get() + 1)));
        controller.set_viewport((500.0, 20.0), (200.0, 100.0));
        assert_eq!(told.get(), 0);
    }
}
