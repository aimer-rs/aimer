//! Keeping an application alive when one of its event handlers panics.

use std::any::Any;
use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};

/// The text a panic was raised with.
pub fn panic_message(payload: &(dyn Any + Send)) -> String {
    if let Some(message) = payload.downcast_ref::<&str>() {
        (*message).to_owned()
    } else if let Some(message) = payload.downcast_ref::<String>() {
        message.clone()
    } else {
        "non-string panic payload".to_owned()
    }
}

/// Runs an event handler, and in a debug build survives its panic.
///
/// The panic is logged with the source line it came from and [`None`] is returned, so the
/// application goes on and its code can be fixed while it runs. What the handler changed
/// before it panicked stays changed: only a debug build may go on from there. A release
/// build calls `handler` directly, and a panic ends the application as any other does.
///
/// Wrap the smallest piece that runs the application's code, so that the framework's own
/// bookkeeping around it is finished as usual.
///
/// # Examples
///
/// ```
/// use aimer_utils::recover_handler;
///
/// assert_eq!(recover_handler(|| 5), Some(5));
/// # #[cfg(debug_assertions)]
/// assert_eq!(recover_handler(|| -> i32 { panic!("a bug") }), None);
/// ```
#[inline(always)]
pub fn recover_handler<T>(handler: impl FnOnce() -> T) -> Option<T> {
    #[cfg(all(debug_assertions, panic = "unwind"))]
    {
        use std::panic::{AssertUnwindSafe, catch_unwind};

        let watch = super::PanicSite::watch();
        catch_unwind(AssertUnwindSafe(handler))
            .map_err(|payload| report(payload.as_ref(), watch.take_site()))
            .ok()
    }
    #[cfg(not(all(debug_assertions, panic = "unwind")))]
    Some(handler())
}

#[cfg(all(debug_assertions, panic = "unwind"))]
#[cold]
fn report(payload: &(dyn Any + Send), site: Option<super::PanicSite>) {
    let mut message = format!("An event handler panicked: {}", panic_message(payload));
    if let Some(site) = site {
        message.push_str(&format!("\n\n{site}"));
    }
    crate::log::error(&message);
}

/// The body of an asynchronous event handler: a panic in it ends the body alone, under the
/// same terms as [`recover_handler`].
pub(crate) struct RecoveredHandler(pub Pin<Box<dyn Future<Output = ()>>>);

impl Future for RecoveredHandler {
    type Output = ();

    #[inline]
    fn poll(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<()> {
        recover_handler(|| self.0.as_mut().poll(context)).unwrap_or(Poll::Ready(()))
    }
}

#[cfg(all(test, debug_assertions, panic = "unwind"))]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;
    use std::task::Waker;

    use super::*;

    #[test]
    fn a_handler_that_panics_has_no_result() {
        assert_eq!(recover_handler(|| 5), Some(5));
        assert_eq!(recover_handler(|| -> i32 { panic!("a bug") }), None);
        assert_eq!(
            recover_handler(|| recover_handler(|| -> i32 { panic!("a bug") })),
            Some(None)
        );
    }

    #[test]
    fn an_async_handler_that_panics_is_over_and_dropped() {
        struct Dropped(Rc<Cell<bool>>);
        impl Drop for Dropped {
            fn drop(&mut self) {
                self.0.set(true)
            }
        }
        let dropped = Rc::new(Cell::new(false));
        let held = Dropped(dropped.clone());
        let mut body = RecoveredHandler(Box::pin(async move {
            let _held = held;
            panic!("a bug")
        }));
        let mut context = Context::from_waker(Waker::noop());
        assert!(Pin::new(&mut body).poll(&mut context).is_ready());
        assert!(dropped.get());
    }

    #[test]
    fn the_text_of_a_panic_is_kept() {
        assert_eq!(panic_message(&"borrowed"), "borrowed");
        assert_eq!(panic_message(&"owned".to_owned()), "owned");
        assert_eq!(panic_message(&5), "non-string panic payload");
    }
}
