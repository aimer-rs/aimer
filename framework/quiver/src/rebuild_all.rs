//! Running every widget's `build` again without losing any state.

use std::cell::Cell;

aimer_tls::thread_local! {
    /// How many times [`rebuild_all_widgets`] was called on this thread.
    static REQUESTS: Cell<u64> = const { Cell::new(0) };
}

/// The requests made on this thread so far. A window compares this with the count
/// it last answered, so each one answers every request once, in its own frame.
#[inline]
pub(crate) fn requests() -> u64 {
    REQUESTS.with(Cell::get)
}

/// Rebuilds every widget in every window of this thread on the next frame.
///
/// Each mounted widget runs its `build` again and the result is reconciled with
/// what is on screen, so state, focus and scroll positions stay as they are. A
/// framework update never needs this: it is for code that changed underneath the
/// widgets without any of them being told, which is what a hot reload does.
///
/// A widget that panicked and shows its error is tried again, with the state it had.
/// If that panics as well, the error stays until the next call.
///
/// Calls made before the next frame are answered by one rebuild. Call it on the UI
/// thread; called on any other thread it rebuilds nothing.
///
/// As in any rebuild of a parent, a stateful child gets a new state from
/// `State::create`, which is dropped once the mounted one is found to continue.
///
/// # Examples
///
/// ```
/// // After new code was installed:
/// aimer_quiver::rebuild_all_widgets();
/// ```
pub fn rebuild_all_widgets() {
    aimer_widget::retry_panicked_widgets();
    REQUESTS.with(|requests| requests.set(requests.get() + 1));
    aimer_events::window::request_animation_frame_in_every_window();
}
