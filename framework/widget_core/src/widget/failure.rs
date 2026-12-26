//! What a stateful widget remembers about a panic it was recovered from.

use std::cell::{Cell, RefCell};

use crate::components::element::DirtySource;
use crate::widget::recovery::PanicDiagnostic;
use crate::{AnyElement, Element};

aimer_tls::thread_local! {
    /// How often [`retry_panicked_widgets`] was called on this thread.
    static RETRIES: Cell<u64> = const { Cell::new(0) };
}

/// Lets every widget that panicked before this call build once more.
///
/// A widget that panicked shows its error and is not built again, since the same
/// code would panic again. Once the code was replaced that no longer holds. This
/// rebuilds nothing by itself: the next rebuild that reaches such a widget tries it
/// again, with the state it had, and a second panic stays until the next call.
#[doc(hidden)]
pub fn retry_panicked_widgets() {
    RETRIES.with(|retries| retries.set(retries.get() + 1));
}

fn retries() -> u64 {
    RETRIES.with(Cell::get)
}

/// The panic a state was recovered from, shared by everything that reaches the state.
#[derive(Default)]
pub(crate) struct FailureState {
    message: RefCell<Option<String>>,
    /// Whether the state can be built from again; meaningless without a message.
    keeps_state: Cell<bool>,
    /// The count of [`RETRIES`] when it was recorded.
    recorded: Cell<u64>,
}

impl FailureState {
    /// Records `diagnostic` unless an earlier one is kept; says whether it was recorded.
    pub(crate) fn record(&self, diagnostic: &PanicDiagnostic) -> bool {
        if self.is_failed() {
            if !diagnostic.keeps_state() {
                self.keeps_state.set(false);
            }
            return false;
        }
        self.set(diagnostic.to_string(), diagnostic.keeps_state());
        true
    }

    /// Takes over the message of a failure that lost its state.
    pub(crate) fn record_message(&self, message: String) {
        if !self.is_failed() {
            self.set(message, false);
        }
    }

    fn set(&self, message: String, keeps_state: bool) {
        *self.message.borrow_mut() = Some(message);
        self.keeps_state.set(keeps_state);
        self.recorded.set(retries());
    }

    pub(crate) fn message(&self) -> Option<String> {
        self.message.borrow().clone()
    }

    pub(crate) fn error_element(&self) -> Option<AnyElement> {
        self.message
            .borrow()
            .as_ref()
            .map(|message| crate::ErrorElement::new(message.clone()).boxed())
    }

    #[inline]
    pub(crate) fn is_failed(&self) -> bool {
        self.message.borrow().is_some()
    }

    /// Whether it failed in a way that leaves no state to build from.
    #[inline]
    pub(crate) fn lost_state(&self) -> bool {
        self.is_failed() && !self.keeps_state.get()
    }

    /// Whether [`retry_panicked_widgets`] was called since this was recorded.
    pub(crate) fn retry_is_due(&self) -> bool {
        self.is_failed() && self.recorded.get() != retries()
    }

    /// Whether the state may be built from: it never failed, or it is to be tried again.
    #[inline]
    pub(crate) fn may_build(&self) -> bool {
        !self.is_failed() || (self.keeps_state.get() && self.retry_is_due())
    }

    /// Forgets the failure when the state may be built from again. Call it right before
    /// the build, which records the next one.
    pub(crate) fn begin_build(&self) -> bool {
        let may_build = self.may_build();
        if may_build {
            *self.message.borrow_mut() = None;
        }
        may_build
    }
}

pub(crate) fn recover_failure(
    failure: &FailureState,
    dirty_source: &DirtySource,
    diagnostic: PanicDiagnostic,
) -> AnyElement {
    dirty_source.clear();
    if failure.record(&diagnostic) {
        diagnostic.into_error_element()
    } else {
        failure
            .error_element()
            .expect("a recorded failure should have an error element")
    }
}
