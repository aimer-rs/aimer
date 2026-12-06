//! The user asking a single window to close.
//!
//! Pressing `Alt+F4` on Windows, clicking the system close button or taskbar
//! "Close window" entry, or closing a window from the OS chrome sends a
//! close request for that window. Left alone, the window closes at once. A
//! window with something to lose [`subscribe`]s (or calls
//! [`WindowId::on_close_request`]) instead: the request is then held back and
//! handed to its subscriber(s), and the window closes when the application
//! calls [`WindowId::close`].
//!
//! Only the OS close request is held back. Calling [`WindowId::close`] or
//! [`crate::quit`] still closes the window immediately.
//!
//! # Examples
//!
//! ```
//! use aimer_window::{WindowId, close_request};
//!
//! let subscription = close_request::subscribe(WindowId::MAIN, || {
//!     // Ask the user, then call `WindowId::MAIN.close()` if confirmed.
//! });
//! // Closing is held back until `subscription` is dropped.
//! drop(subscription);
//! ```

use std::cell::RefCell;
use std::marker::PhantomData;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use crate::WindowId;

static NEXT_ID: AtomicU32 = AtomicU32::new(1);

type Handler = Rc<dyn Fn()>;

aimer_tls::thread_local! {
    /// Per-window close-request handlers on the UI thread, in subscription order.
    static HANDLERS: RefCell<Vec<(u32, WindowId, Handler)>> = const { RefCell::new(Vec::new()) };
}

/// A handler waiting for OS close requests on one window. Dropping it
/// unsubscribes.
///
/// Stays on the UI thread that created it because the handler is not required
/// to be `Send`.
#[must_use = "the handler is removed as soon as the subscription is dropped"]
pub struct CloseRequestSubscription {
    id: u32,
    _not_send: PhantomData<*const ()>,
}

impl Drop for CloseRequestSubscription {
    fn drop(&mut self) {
        // Torn down while the thread is exiting, the list may already be gone.
        let _ = HANDLERS.try_with(|handlers| {
            if let Ok(mut handlers) = handlers.try_borrow_mut() {
                handlers.retain(|(id, _, _)| *id != self.id);
            }
        });
    }
}

/// Registers `handler` for OS close requests targeting `window_id`, holding
/// that window open when a close request arrives for as long as the
/// subscription lives.
///
/// The event loop invokes `handler` on the UI thread.
pub fn subscribe(window_id: WindowId, handler: impl Fn() + 'static) -> CloseRequestSubscription {
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    HANDLERS.with_borrow_mut(|handlers| handlers.push((id, window_id, Rc::new(handler))));
    CloseRequestSubscription {
        id,
        _not_send: PhantomData,
    }
}

/// Runs every handler subscribed for `window_id`. Returns `true` if at least
/// one handler ran (meaning the close request was held back).
///
/// The event loop calls this on the UI thread when `WindowEvent::CloseRequested`
/// arrives, and closes the window when it returns `false`.
pub fn dispatch(window_id: WindowId) -> bool {
    // Release the RefCell borrow before running handlers so a handler may
    // subscribe, unsubscribe, or close the window re-entrantly.
    let handlers: Vec<Handler> = HANDLERS.with_borrow(|handlers| {
        handlers
            .iter()
            .filter(|(_, id, _)| *id == window_id)
            .map(|(_, _, handler)| Rc::clone(handler))
            .collect()
    });
    for handler in &handlers {
        handler();
    }
    !handlers.is_empty()
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;
    use crate::request;

    #[test]
    fn close_request_routes_only_to_matching_window() {
        let other = request::next_id();
        let main_hits = Rc::new(Cell::new(0));
        let other_hits = Rc::new(Cell::new(0));

        let main_cb = Rc::clone(&main_hits);
        let other_cb = Rc::clone(&other_hits);
        let _main_sub = subscribe(WindowId::MAIN, move || main_cb.set(main_cb.get() + 1));
        let _other_sub = subscribe(other, move || other_cb.set(other_cb.get() + 1));

        assert!(dispatch(WindowId::MAIN));
        assert_eq!(main_hits.get(), 1);
        assert_eq!(other_hits.get(), 0);

        assert!(dispatch(other));
        assert_eq!(main_hits.get(), 1);
        assert_eq!(other_hits.get(), 1);

        let unsubscribed = request::next_id();
        assert!(!dispatch(unsubscribed));
    }

    #[test]
    fn dropping_subscription_allows_window_to_close_again() {
        let id = request::next_id();
        assert!(!dispatch(id));

        let sub = id.on_close_request(|| {});
        assert!(dispatch(id));

        drop(sub);
        assert!(!dispatch(id));
    }

    #[test]
    fn handler_may_unsubscribe_while_running() {
        let id = request::next_id();
        let slot = Rc::new(RefCell::new(None));
        let held = Rc::clone(&slot);
        let sub = subscribe(id, move || drop(held.borrow_mut().take()));
        *slot.borrow_mut() = Some(sub);

        assert!(dispatch(id));
        assert!(!dispatch(id));
    }
}
