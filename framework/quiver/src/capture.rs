//! Taking an application out of a `main` instead of starting it.

use std::cell::RefCell;

use aimer_widget::{AnyWidget, Widget};

use crate::{aimer_app::AimerApp, handler::StartupHook};

/// An application that was about to start.
#[doc(hidden)]
pub struct Captured {
    /// Everything that was configured, without a root widget and startup hooks.
    pub app: AimerApp,
    pub widget: AnyWidget,
    pub startup_hooks: Vec<StartupHook>,
}

enum Capture {
    Off,
    Waiting,
    Done(Box<Captured>),
}

aimer_tls::thread_local! {
    static CAPTURE: RefCell<Capture> = const { RefCell::new(Capture::Off) };
}

/// Runs `main`, in which [`AimerApp::run`] and its relatives hand over the application and return at once.
///
/// For hot reload, whose own event loop runs already or is about to. As when an application starts for real, only
/// the first one counts. Returns `None` when `main` starts none.
#[doc(hidden)]
pub fn capture_app(main: impl FnOnce()) -> Option<Captured> {
    /// Ends the capture even when `main` panics.
    struct End;
    impl Drop for End {
        fn drop(&mut self) {
            CAPTURE.set(Capture::Off)
        }
    }
    let _end = End;
    CAPTURE.set(Capture::Waiting);
    main();
    match CAPTURE.replace(Capture::Off) {
        Capture::Done(captured) => Some(*captured),
        _ => None,
    }
}

/// Lets the window the application started with take the attributes of `app` that are not the ones it has.
#[doc(hidden)]
pub fn restyle_window(app: &AimerApp) {
    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    aimer_window::host::leave_attributes(app.window_attributes().clone());
    #[cfg(any(target_os = "ios", target_os = "android"))]
    let _ = app;
}

/// Lets the open windows take the settings that `main` or a startup hook installed again. With `or_plain`, windows
/// for which none were installed become ordinary ones. Does something on macOS only.
#[doc(hidden)]
pub fn restyle_windows(or_plain: bool) {
    aimer_clipboard::macos_windowing::restyle_open_windows(or_plain)
}

/// Whether applications are captured on this thread.
// Not inlined: an interpreted caller could not reach the thread-local variable of the compiled program.
#[doc(hidden)]
#[inline(never)]
pub fn is_capturing() -> bool {
    CAPTURE.with_borrow(|c| !matches!(c, Capture::Off))
}

/// Hands over an application. The caller made sure that [`is_capturing`].
#[doc(hidden)]
#[inline(never)]
pub fn hand_over(app: AimerApp<AnyWidget>) {
    if CAPTURE.with_borrow(|c| matches!(c, Capture::Waiting)) {
        let captured = Box::new(app.into_captured());
        CAPTURE.set(Capture::Done(captured));
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use aimer_container::ZeroSizedBox;

    use super::*;
    use crate::RenderMode;

    #[test]
    fn an_application_is_handed_over_instead_of_started() {
        let ran = Rc::new(Cell::new(0));
        let hook = ran.clone();
        let captured = capture_app(|| {
            AimerApp::new()
                .render_mode(RenderMode::default())
                .ui_memory_limit(1234)
                .setup(move || hook.set(hook.get() + 1))
                .child(ZeroSizedBox)
                .run()
        })
        .expect("an application was started");
        assert_eq!(captured.app.ui_memory_limit, 1234);
        assert_eq!((captured.startup_hooks.len(), ran.get()), (1, 0));
        for hook in captured.startup_hooks {
            hook();
        }
        assert_eq!(ran.get(), 1);
        assert!(!is_capturing());
    }

    #[test]
    fn a_setup_given_at_the_start_comes_last() {
        let order = Rc::new(RefCell::new(vec![]));
        let (first, second) = (order.clone(), order.clone());
        let captured = capture_app(|| {
            AimerApp::new()
                .setup(move || first.borrow_mut().push(1))
                .child(ZeroSizedBox)
                .run_with_setup(move || second.borrow_mut().push(2))
        });
        for hook in captured.expect("an application was started").startup_hooks {
            hook();
        }
        assert_eq!(*order.borrow(), [1, 2]);
    }

    #[test]
    fn only_the_first_application_counts() {
        let captured = capture_app(|| {
            AimerApp::new().ui_memory_limit(1).child(ZeroSizedBox).run();
            AimerApp::new().ui_memory_limit(2).child(ZeroSizedBox).run();
        });
        assert_eq!(captured.expect("two were started").app.ui_memory_limit, 1);
    }

    #[test]
    fn a_main_without_an_application_or_with_a_panic_leaves_nothing_behind() {
        assert!(capture_app(|| {}).is_none());
        assert!(std::panic::catch_unwind(|| capture_app(|| panic!("on purpose")).is_some()).is_err());
        assert!(!is_capturing());
    }
}
