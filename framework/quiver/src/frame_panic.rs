//! What happens when the application panics while a frame is drawn.

use std::cell::Cell;
use std::panic::{AssertUnwindSafe, catch_unwind};

use aimer_utils::{PanicSite, panic_message};

aimer_tls::thread_local! {
    static HANDLER: Cell<Option<fn(&str)>> = const { Cell::new(None) };
}

/// Lets the application survive a panic while it is drawn on this thread, or with `None` end from one again.
///
/// For hot reload, which can start the application again. That frame is given up: what was on screen stays, and
/// `handler` gets the message of the panic with its source line, after the panic has left every widget. The
/// widgets are still mounted then and are drawn again in the next frame, so the handler has to replace what
/// panicked. Without a handler, which is the default, such a panic ends the application.
#[doc(hidden)]
pub fn on_frame_panic(handler: Option<fn(&str)>) {
    HANDLER.set(handler)
}

/// Draws a frame, and catches its panic when there is a handler.
///
/// The handler has not been called yet then: see [`Panicked::report`].
#[inline]
pub(crate) fn guard<R>(draw: impl FnOnce() -> R) -> Result<R, Panicked> {
    let Some(handler) = HANDLER.get() else {
        return Ok(draw());
    };
    let watch = PanicSite::watch();
    // What the panic leaves half done belongs to the widgets, which the handler replaces, or to the frame, which
    // the caller cleans up.
    catch_unwind(AssertUnwindSafe(draw)).map_err(|payload| {
        let mut message = panic_message(payload.as_ref());
        if let Some(site) = watch.take_site() {
            message.push_str(&format!("\n{site}"));
        }
        Panicked { handler, message }
    })
}

/// A panic that was caught, for the handler.
pub(crate) struct Panicked {
    handler: fn(&str),
    message: String,
}

impl Panicked {
    /// Tells the handler. Called once the frame is cleaned up, as it may change widgets.
    pub(crate) fn report(self) {
        (self.handler)(&self.message)
    }
}
