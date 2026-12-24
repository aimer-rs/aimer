//! The user asking the whole application to quit.
//!
//! On macOS that is `Cmd+Q`, `Quit` in the application or Dock menu, and the
//! system logging out. Left alone, the application ends at once, with every
//! window in it. An application with something to lose [`subscribe`]s instead:
//! the request is then held back and handed to it, and it ends by closing its
//! windows (or calling `aimer::windows::quit`) when it is ready. [`install`]
//! teaches the native application to ask.
//!
//! Only the platform's own request is held back. `aimer::windows::quit` and a
//! shutdown signal still end the application at once. Other platforms have no
//! such request, so nothing is ever delivered there.
//!
//! # Examples
//!
//! ```
//! use aimer_platform::quit_request;
//!
//! let subscription = quit_request::subscribe(|| {
//!     // Ask the user, then close the windows.
//! });
//! // Quitting is held back until `subscription` is dropped.
//! drop(subscription);
//! ```

use std::cell::RefCell;
use std::marker::PhantomData;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use crate::{AimerNativePlatformEvent, EVENT_PROXY};

static NEXT_ID: AtomicU32 = AtomicU32::new(1);

type Handler = Rc<dyn Fn()>;

aimer_tls::thread_local! {
    /// The handlers of this thread, the UI thread, in subscription order.
    static HANDLERS: RefCell<Vec<(u32, Handler)>> = const { RefCell::new(Vec::new()) };
}

/// A handler waiting for quit requests. Dropping it unsubscribes.
///
/// It stays on the thread that created it, the UI thread, because the handler
/// is not required to be `Send`.
#[must_use = "the handler is removed as soon as the subscription is dropped"]
pub struct QuitRequestSubscription {
    id: u32,
    _not_send: PhantomData<*const ()>,
}

impl Drop for QuitRequestSubscription {
    fn drop(&mut self) {
        // Torn down while the thread is exiting, the list may be gone already.
        let _ = HANDLERS.try_with(|handlers| {
            if let Ok(mut handlers) = handlers.try_borrow_mut() {
                handlers.retain(|(id, _)| *id != self.id);
            }
        });
    }
}

/// Registers `handler` for quit requests, and holds the application open when
/// one arrives for as long as the subscription lives.
///
/// The event loop calls it on the UI thread. Each window that has something to
/// lose subscribes for itself.
pub fn subscribe(handler: impl Fn() + 'static) -> QuitRequestSubscription {
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    HANDLERS.with_borrow_mut(|handlers| handlers.push((id, Rc::new(handler))));
    QuitRequestSubscription {
        id,
        _not_send: PhantomData,
    }
}

/// Runs every subscribed handler. Returns whether there was one.
///
/// The event loop calls this on the UI thread when it receives
/// [`AimerNativePlatformEvent::QuitRequested`], and ends when it returns
/// `false`.
pub fn dispatch() -> bool {
    // The list is released before the handlers run, so a handler may subscribe
    // or unsubscribe.
    let handlers: Vec<Handler> =
        HANDLERS.with_borrow(|handlers| handlers.iter().map(|(_, handler)| Rc::clone(handler)).collect());
    for handler in &handlers {
        handler();
    }
    !handlers.is_empty()
}

/// Whether a request to quit is to be held back: someone is subscribed, and
/// `deliver` could hand the request to them. Otherwise the application must
/// quit, so that nothing can trap the user in it.
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
fn holds_back(deliver: impl FnOnce() -> bool) -> bool {
    HANDLERS.with_borrow(|handlers| !handlers.is_empty()) && deliver()
}

/// Makes the native application ask before quitting.
///
/// Call it once on the main thread after the native application exists; calling
/// it again, or on a platform without the request, does nothing. winit's
/// application delegate has no answer to `applicationShouldTerminate:`, so the
/// method is added to it here; a delegate that already has one is left alone.
#[cfg(target_os = "macos")]
pub fn install() {
    use objc::runtime::{Object, Sel, class_addMethod};
    use objc::{class, msg_send, sel, sel_impl};

    /// `NSApplicationTerminateReply`'s values.
    const TERMINATE_CANCEL: usize = 0;
    const TERMINATE_NOW: usize = 1;

    extern "C" fn should_terminate(_this: &Object, _selector: Sel, _sender: *mut Object) -> usize {
        let post = || {
            EVENT_PROXY
                .get()
                .is_some_and(|proxy| proxy.send_event(AimerNativePlatformEvent::QuitRequested).is_ok())
        };
        if holds_back(post) {
            TERMINATE_CANCEL
        } else {
            TERMINATE_NOW
        }
    }

    // SAFETY: called on the main thread, where `NSApplication` may be used.
    // `class_addMethod` is given a function whose signature matches the
    // message — object, selector, object, returning `NSUInteger` — and a
    // NUL-terminated type encoding. Adding to a class that already answers the
    // selector fails and changes nothing.
    #[allow(unexpected_cfgs)]
    unsafe {
        let app: *mut Object = msg_send![class!(NSApplication), sharedApplication];
        let delegate: *mut Object = msg_send![app, delegate];
        if delegate.is_null() {
            return;
        }
        let class = (*delegate).class() as *const _ as *mut objc::runtime::Class;
        let types: &[u8] = if cfg!(target_pointer_width = "64") {
            b"Q@:@\0"
        } else {
            b"I@:@\0"
        };
        let implementation: objc::runtime::Imp =
            std::mem::transmute(should_terminate as extern "C" fn(&Object, Sel, *mut Object) -> usize);
        let added = class_addMethod(
            class,
            sel!(applicationShouldTerminate:),
            implementation,
            types.as_ptr().cast(),
        );
        if added != objc::runtime::NO {
            // AppKit may have looked at what its delegate answers when it was
            // set, so it is set again to be asked afresh.
            let _: () = msg_send![app, setDelegate: delegate];
        }
    }
}

/// Makes the native application ask before quitting. This platform never does.
#[cfg(not(target_os = "macos"))]
pub fn install() {}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    #[test]
    fn a_quit_request_reaches_every_subscriber() {
        let seen = Rc::new(Cell::new(0));
        let (a, b) = (Rc::clone(&seen), Rc::clone(&seen));
        let _first = subscribe(move || a.set(a.get() + 1));
        let _second = subscribe(move || b.set(b.get() + 10));

        assert!(dispatch());
        assert_eq!(seen.get(), 11);
    }

    #[test]
    fn nobody_subscribed_means_the_application_quits() {
        assert!(!dispatch());
        assert!(!holds_back(|| panic!("there is nobody to deliver to")));
    }

    #[test]
    fn a_request_is_held_back_only_while_it_can_be_delivered() {
        let subscription = subscribe(|| {});
        assert!(holds_back(|| true));
        assert!(!holds_back(|| false), "an undeliverable request must not trap the user");

        drop(subscription);
        assert!(!holds_back(|| true));
        assert!(!dispatch());
    }

    #[test]
    fn a_handler_may_unsubscribe_while_it_runs() {
        let slot = Rc::new(RefCell::new(None));
        let held = Rc::clone(&slot);
        let subscription = subscribe(move || drop(held.borrow_mut().take()));
        *slot.borrow_mut() = Some(subscription);

        assert!(dispatch());
        assert!(!dispatch());
    }
}
