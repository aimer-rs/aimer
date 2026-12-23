//! Tells the frame log what became of a frame after the UI thread, for the
//! Metal presenters. All of it is skipped for a frame that is not timed.

use std::time::Duration;

use aimer_platform::frames;
use aimer_time::Instant;

/// Times the encoding of one frame, if it is timed.
pub(super) struct EncodeClock(Option<(u64, Instant)>);

impl EncodeClock {
    #[inline]
    pub(super) fn start(recorded: Option<u64>) -> Self {
        Self(recorded.map(|index| (index, Instant::now())))
    }

    #[inline]
    pub(super) fn finish(self) {
        if let Some((index, began)) = self.0 {
            frames::encoded(index, began.elapsed());
        }
    }
}

/// What to do with a frame's GPU time, or `None` when nobody wants it: asking
/// Metal for it costs a completion handler on every command buffer.
#[inline]
pub(super) fn gpu_report(recorded: Option<u64>) -> Option<impl Fn(Duration) + Send + Sync + 'static> {
    let probed = cfg!(feature = "frame-stats") || aimer_frame_stats::gpu_probe_enabled();
    (probed || recorded.is_some()).then_some(move |elapsed| {
        if probed {
            aimer_frame_stats::record_gpu_frame_time(elapsed);
        }
        if let Some(index) = recorded {
            frames::gpu_took(index, elapsed);
        }
    })
}

/// Tells when the frame numbered `index` was on the screen: `shown` is Metal's
/// answer, in seconds on the media clock, or 0 for a frame that never was.
pub(super) fn screened(index: u64, shown: f64) {
    frames::shown(index, ago(shown, objc2_quartz_core::CACurrentMediaTime()));
}

fn ago(shown: f64, now: f64) -> Option<Duration> {
    // The handler can run a moment before the time it names.
    (shown > 0.0).then(|| Duration::try_from_secs_f64((now - shown).max(0.0)).unwrap_or_default())
}

/// Says that the frame `recorded` was not rendered.
#[inline]
pub(super) fn dropped(recorded: Option<u64>) {
    if let Some(index) = recorded {
        frames::dropped(index);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_that_was_passed_over_was_never_shown() {
        assert_eq!(ago(0.0, 50.0), None);
        assert_eq!(ago(49.5, 50.0), Some(Duration::from_millis(500)));
        assert_eq!(ago(50.25, 50.0), Some(Duration::ZERO));
    }

    #[test]
    fn the_gpu_is_not_asked_when_nobody_looks() {
        assert_eq!(gpu_report(None).is_some(), cfg!(feature = "frame-stats"));
        assert!(gpu_report(Some(1)).is_some());
    }
}
