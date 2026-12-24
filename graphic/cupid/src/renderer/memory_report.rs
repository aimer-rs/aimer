//! What the renderer holds, for a thread that does not own it to ask.
//!
//! The renderer lives where frames are drawn. A request is left here, the next frame that is drawn
//! answers it, and whoever asked reads the answer when it is there. A frame that nothing was asked of
//! pays two relaxed loads.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use super::RendererMemoryStats;

/// The latest request and the latest answer.
struct Mailbox {
    asked: AtomicU64,
    answered: AtomicU64,
    answer: Mutex<Option<RendererMemoryStats>>,
}

impl Mailbox {
    const fn new() -> Self {
        Self {
            asked: AtomicU64::new(0),
            answered: AtomicU64::new(0),
            answer: Mutex::new(None),
        }
    }

    /// Makes a request and returns its number. Numbers only grow, so a newer answer serves an older
    /// request too.
    fn request(&self) -> u64 {
        self.asked.fetch_add(1, Ordering::Relaxed) + 1
    }

    /// Gathers the statistics only when a request has no answer yet, and stores them for the requests
    /// up to the one that was asked.
    fn answer_if_asked(&self, stats: impl FnOnce() -> RendererMemoryStats) {
        // Two relaxed loads on a frame that nothing asked of: the common case stops here.
        let asked = self.asked.load(Ordering::Relaxed);
        if asked == self.answered.load(Ordering::Relaxed) {
            return;
        }
        let stats = stats();
        *self.answer.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(stats);
        // The answer is written before the number that publishes it, so a reader that sees the
        // number also sees the answer.
        self.answered.store(asked, Ordering::Release);
    }

    /// The answer, once it is for `request` or a later one.
    fn since(&self, request: u64) -> Option<RendererMemoryStats> {
        if self.answered.load(Ordering::Acquire) < request {
            return None;
        }
        *self.answer.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

static MAILBOX: Mailbox = Mailbox::new();

/// Asks for the memory statistics of the renderer that next draws a frame. Returns the number of the
/// request, for [`renderer_memory_stats_since`]. Ask for a frame to be drawn after this, as nothing
/// answers while nothing is drawn.
pub fn request_renderer_memory_stats() -> u64 {
    MAILBOX.request()
}

/// The statistics a frame gave for `request`, or `None` while no frame has been drawn since it.
pub fn renderer_memory_stats_since(request: u64) -> Option<RendererMemoryStats> {
    MAILBOX.since(request)
}

/// Called at the end of a frame: `stats` is only run when something asked.
pub(super) fn publish(stats: impl FnOnce() -> RendererMemoryStats) {
    MAILBOX.answer_if_asked(stats);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stats(bytes: u64) -> RendererMemoryStats {
        RendererMemoryStats {
            render_target_bytes: bytes,
            ..Default::default()
        }
    }

    #[test]
    fn a_request_is_answered_by_the_next_frame_and_only_by_a_frame_after_it() {
        let mailbox = Mailbox::new();
        mailbox.answer_if_asked(|| panic!("nothing was asked: the statistics are not gathered"));

        let first = mailbox.request();
        assert_eq!(mailbox.since(first), None, "no frame yet");
        mailbox.answer_if_asked(|| stats(1));
        assert_eq!(mailbox.since(first), Some(stats(1)));
        mailbox.answer_if_asked(|| panic!("it was answered: the statistics are not gathered again"));

        let second = mailbox.request();
        assert!(second > first);
        assert_eq!(mailbox.since(second), None, "the old answer is not for the new request");
        assert_eq!(mailbox.since(first), Some(stats(1)));
        mailbox.answer_if_asked(|| stats(2));
        assert_eq!(mailbox.since(second), Some(stats(2)));
        assert_eq!(
            mailbox.since(first),
            Some(stats(2)),
            "a newer answer serves an older request"
        );
    }
}
