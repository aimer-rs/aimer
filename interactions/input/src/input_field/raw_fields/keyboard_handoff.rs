//! Keeps the soft keyboard up while focus moves from one field to another.
//!
//! Moving focus is two steps inside one event: the field that had it is blurred,
//! then the field that takes it is focused. A blur that dismisses the keyboard on
//! the spot therefore hides it for the instant between the two, and the focus
//! raises it again: the keyboard drops and comes back, and the page scrolls with it.
//!
//! So a blur only *asks* for the keyboard to go, and the request is carried out a
//! moment later, once the event is over. A field that takes focus in between
//! [`cancel`]s it, and the keyboard never moves.

use std::cell::Cell;

/// What is waiting to be dismissed.
#[derive(Default)]
pub(super) struct Handoff {
    generation: Cell<u64>,
    pending: Cell<bool>,
}

impl Handoff {
    /// Asks for the keyboard to be dismissed, returning the ticket to present
    /// to [`Handoff::take`] when the request comes due.
    ///
    /// A later request replaces an earlier one: only the newest ticket is honoured.
    pub(super) fn request(&self) -> u64 {
        let ticket = self.generation.get().wrapping_add(1);
        self.generation.set(ticket);
        self.pending.set(true);
        ticket
    }

    /// Withdraws the request, because a field took the keyboard over.
    pub(super) fn cancel(&self) {
        self.pending.set(false);
    }

    /// Whether the request `ticket` stands, consuming it if so.
    ///
    /// `false` when it was cancelled or superseded, and for a ticket already taken.
    pub(super) fn take(&self, ticket: u64) -> bool {
        self.pending.get() && self.generation.get() == ticket && self.pending.replace(false)
    }
}

/// How long a blur waits for another field to take the keyboard over.
///
/// Focus moving between fields happens inside one event, so anything later than
/// that does; short enough that a person who really dismisses it feels no lag.
#[cfg(any(target_os = "ios", target_os = "android"))]
const HANDOFF_WINDOW: std::time::Duration = std::time::Duration::from_millis(60);

#[cfg(any(target_os = "ios", target_os = "android"))]
thread_local! {
    static HANDOFF: Handoff = Handoff::default();
}

/// Runs `dismiss` once the event that blurred a field is over, unless a field
/// has called [`keep_keyboard`] by then.
///
/// Without a scheduler there is nobody to wait for, and it runs at once.
#[cfg(any(target_os = "ios", target_os = "android"))]
pub(super) fn dismiss_later(dismiss: fn()) {
    let ticket = HANDOFF.with(Handoff::request);
    let Some(venus) = aimer_venus::Venus::current() else {
        HANDOFF.with(|handoff| handoff.take(ticket));
        dismiss();
        return;
    };
    venus.spawn(async move {
        tokio::time::sleep(HANDOFF_WINDOW).await;
        if HANDOFF.with(|handoff| handoff.take(ticket)) {
            dismiss();
        }
    });
}

/// Called by a field that is taking the keyboard: whatever a blurred field asked
/// to dismiss is called off.
#[cfg(any(target_os = "ios", target_os = "android"))]
pub(super) fn keep_keyboard() {
    HANDOFF.with(Handoff::cancel);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_that_nobody_cancels_is_carried_out() {
        let handoff = Handoff::default();

        let ticket = handoff.request();

        assert!(handoff.take(ticket));
    }

    #[test]
    fn a_field_that_takes_focus_in_between_keeps_the_keyboard_up() {
        let handoff = Handoff::default();
        let ticket = handoff.request();

        handoff.cancel();

        assert!(!handoff.take(ticket));
    }

    #[test]
    fn a_request_is_carried_out_once() {
        let handoff = Handoff::default();
        let ticket = handoff.request();

        assert!(handoff.take(ticket));
        assert!(!handoff.take(ticket));
    }

    #[test]
    fn only_the_newest_request_is_honoured() {
        let handoff = Handoff::default();
        let first = handoff.request();
        let second = handoff.request();

        assert!(!handoff.take(first), "superseded by a later blur");
        assert!(handoff.take(second));
    }

    #[test]
    fn a_blur_after_a_cancel_dismisses_again() {
        let handoff = Handoff::default();
        let first = handoff.request();
        handoff.cancel();
        assert!(!handoff.take(first));

        let second = handoff.request();

        assert!(handoff.take(second), "the field that took over was blurred in turn");
    }

    #[test]
    fn cancelling_with_nothing_pending_changes_nothing() {
        let handoff = Handoff::default();

        handoff.cancel();

        let ticket = handoff.request();
        assert!(handoff.take(ticket));
    }
}
