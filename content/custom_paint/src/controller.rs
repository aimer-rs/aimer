use std::cell::Cell;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicU64, Ordering};

use aimer_widget::PaintRevisionSource;

/// Distinct wake-key namespace so paint controllers never collide with
/// unrelated element wake keys.
static NEXT_WAKE_KEY: AtomicU64 = AtomicU64::new(0x7061_696E_7400_0001);

struct PaintControllerInner {
    revision: Cell<u64>,
    wake_key: u64,
}

impl PaintRevisionSource for PaintControllerInner {
    #[inline]
    fn revision(&self) -> u64 {
        self.revision.get()
    }
}

/// Invalidates a [`CustomPaint`](crate::CustomPaint) so it records a fresh
/// paint pass without rebuilding the widget tree.
///
/// Clones refer to the same controller: hand one to
/// [`CustomPaint::controller`](crate::CustomPaint::controller) and keep another
/// in your state or simulation loop, calling [`invalidate`](Self::invalidate)
/// whenever the painter's inputs change.
#[derive(Clone)]
pub struct PaintController {
    inner: Rc<PaintControllerInner>,
}

impl PaintController {
    /// Creates a new controller starting at revision `0`.
    #[inline]
    pub fn new() -> Self {
        let wake_key = NEXT_WAKE_KEY.fetch_add(1, Ordering::Relaxed);
        Self {
            inner: Rc::new(PaintControllerInner {
                revision: Cell::new(0),
                wake_key,
            }),
        }
    }

    /// Marks the attached [`CustomPaint`](crate::CustomPaint) dirty and
    /// schedules a repaint frame without rebuilding widgets.
    pub fn invalidate(&self) {
        self.inner
            .revision
            .set(self.inner.revision.get().wrapping_add(1));
        aimer_widget::note_paint_revision_changed();
        if !aimer_widget::wake(self.inner.wake_key) {
            aimer_events::window::request_animation_frame();
        }
    }

    /// Returns the current invalidation revision.
    #[inline]
    pub fn revision(&self) -> u64 {
        self.inner.revision.get()
    }

    #[inline]
    pub(crate) fn wake_key(&self) -> u64 {
        self.inner.wake_key
    }

    #[inline]
    pub(crate) fn revision_source(&self) -> Weak<dyn PaintRevisionSource> {
        let source: Rc<dyn PaintRevisionSource> = Rc::clone(&self.inner) as _;
        Rc::downgrade(&source)
    }
}

impl Default for PaintController {
    #[inline]
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for PaintController {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PaintController")
            .field("revision", &self.inner.revision.get())
            .finish()
    }
}

impl PartialEq for PaintController {
    #[inline]
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.inner, &other.inner)
    }
}

impl Eq for PaintController {}

impl Hash for PaintController {
    #[inline]
    fn hash<H: Hasher>(&self, state: &mut H) {
        (Rc::as_ptr(&self.inner) as usize).hash(state);
    }
}
