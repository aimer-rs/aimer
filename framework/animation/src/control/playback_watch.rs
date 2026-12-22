//! Telling the one subtree that follows a controller that it was started or moved.

use std::cell::Cell;
use std::rc::Rc;

use aimer_widget::{ElementId, draw_invalidation_owner, watch_paint_revision};

use super::controller::AnimationController;

/// What an element that follows a controller holds so that its subtree can be left alone while the
/// controller rests, and is walked again once it is changed from outside.
///
/// Such a change rebuilds and invalidates nothing. The element says after each walk what it was
/// drawn from, and the framework marks it, and only it, once the controller has moved past that.
#[doc(hidden)]
#[derive(Default)]
pub struct PlaybackWatch {
    /// The revision the element was last walked at, shared with the framework's watcher.
    recorded: Rc<Cell<Option<u64>>>,
    registered_as: Cell<Option<ElementId>>,
}

impl PlaybackWatch {
    /// Notes that the walk in progress draws from `controller` as it is now.
    ///
    /// Call this only from the element's own `update` or `update_retained`: the element is named by
    /// the walk in progress, and another's walk may sample a controller too.
    #[inline]
    pub fn walked(&self, controller: &AnimationController) {
        let Some(element) = draw_invalidation_owner() else {
            return;
        };
        self.recorded.set(Some(controller.revision()));
        if self.registered_as.get() != Some(element) {
            self.registered_as.set(Some(element));
            watch_paint_revision(element, controller.revision_source(), self.recorded.clone());
        }
    }
}
