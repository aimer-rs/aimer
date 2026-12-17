use std::fmt;
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use crate::local_cell::LocalCell;
use crate::primitives::time::AnimInstant;

/// Distinct wake-key namespace so ticker controllers never collide with other
/// element wake keys.
static NEXT_WAKE_KEY: AtomicU64 = AtomicU64::new(0x7469_636B_6572_0001);

/// Default upper bound on a single frame's delta time (`100 ms`), preventing
/// large physics jumps after a pause or window hide.
pub const DEFAULT_MAX_DT: Duration = Duration::from_millis(100);

/// Timing information delivered to a [`Ticker`](crate::Ticker) callback on each
/// frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TickerFrame {
    /// Scaled, clamped elapsed time since the previous tick.
    ///
    /// The first tick after starting or resuming reports `Duration::ZERO`.
    pub dt: Duration,
    /// Total scaled time accumulated while the ticker has been running.
    pub elapsed: Duration,
}

impl TickerFrame {
    /// Returns [`dt`](Self::dt) in seconds as `f32`.
    #[inline]
    pub fn dt_secs(self) -> f32 {
        self.dt.as_secs_f32()
    }

    /// Returns [`elapsed`](Self::elapsed) in seconds as `f32`.
    #[inline]
    pub fn elapsed_secs(self) -> f32 {
        self.elapsed.as_secs_f32()
    }
}

#[derive(Debug)]
struct TickerState {
    running: bool,
    time_scale: f32,
    max_dt: Duration,
    elapsed: Duration,
    last_tick: Option<AnimInstant>,
}

/// Controls a continuous vsync [`Ticker`](crate::Ticker).
///
/// Unlike [`AnimationController`](crate::AnimationController), which runs over
/// a bounded `[0.0, 1.0]` interval, `TickerController` drives an unbounded
/// per-frame loop with delta-time clamping, time scaling, and pause/resume.
///
/// Clones refer to the same controller: attach one to a [`Ticker`](crate::Ticker)
/// widget and keep another in your state to start, pause, or scale time.
#[derive(Clone)]
pub struct TickerController {
    state: Rc<LocalCell<TickerState>>,
    wake_key: u64,
}

impl TickerController {
    /// Creates a new controller that starts paused.
    #[inline]
    pub fn new() -> Self {
        Self::with_running(false)
    }

    /// Creates a new controller that starts running immediately.
    #[inline]
    pub fn running() -> Self {
        Self::with_running(true)
    }

    fn with_running(running: bool) -> Self {
        let wake_key = NEXT_WAKE_KEY.fetch_add(1, Ordering::Relaxed);
        Self {
            state: Rc::new(LocalCell::new(TickerState {
                running,
                time_scale: 1.0,
                max_dt: DEFAULT_MAX_DT,
                elapsed: Duration::ZERO,
                last_tick: None,
            })),
            wake_key,
        }
    }

    /// Starts or resumes ticking and wakes any attached [`Ticker`](crate::Ticker).
    pub fn start(&self) {
        let woke = self.state.with_mut(|state| {
            if state.running {
                return false;
            }
            state.running = true;
            state.last_tick = None;
            true
        });
        if woke && !aimer_widget::wake(self.wake_key) {
            aimer_events::window::request_animation_frame();
        }
    }

    /// Alias for [`start`](Self::start).
    #[inline]
    pub fn resume(&self) {
        self.start();
    }

    /// Stops ticking and clears the last-tick timestamp so resuming will not
    /// emit a large `dt` spike.
    pub fn stop(&self) {
        self.state.with_mut(|state| {
            state.running = false;
            state.last_tick = None;
        });
    }

    /// Alias for [`stop`](Self::stop).
    #[inline]
    pub fn pause(&self) {
        self.stop();
    }

    /// Toggles between running and paused.
    pub fn toggle(&self) {
        if self.is_running() {
            self.stop();
        } else {
            self.start();
        }
    }

    /// Returns whether the ticker is currently running.
    #[inline]
    pub fn is_running(&self) -> bool {
        self.state.with(|state| state.running)
    }

    /// Returns the current time-scale multiplier (`1.0` is real time).
    #[inline]
    pub fn time_scale(&self) -> f32 {
        self.state.with(|state| state.time_scale)
    }

    /// Sets the time-scale multiplier. Non-finite or negative values clamp to `0.0`.
    pub fn set_time_scale(&self, scale: f32) {
        let clamped = if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            0.0
        };
        self.state.with_mut(|state| state.time_scale = clamped);
    }

    /// Returns the maximum raw per-frame `dt` before scaling.
    #[inline]
    pub fn max_dt(&self) -> Duration {
        self.state.with(|state| state.max_dt)
    }

    /// Sets the maximum raw per-frame `dt` before scaling.
    pub fn set_max_dt(&self, max_dt: Duration) {
        self.state.with_mut(|state| state.max_dt = max_dt);
    }

    /// Returns the total scaled elapsed time accumulated while running.
    #[inline]
    pub fn elapsed(&self) -> Duration {
        self.state.with(|state| state.elapsed)
    }

    /// Resets accumulated [`elapsed`](Self::elapsed) time to zero and clears
    /// the last-tick timestamp.
    pub fn reset(&self) {
        self.state.with_mut(|state| {
            state.elapsed = Duration::ZERO;
            state.last_tick = None;
        });
    }

    /// Advances the ticker to `now`, returning the frame delta and elapsed time
    /// when running, or `None` while paused.
    pub fn tick(&self, now: AnimInstant) -> Option<TickerFrame> {
        self.state.with_mut(|state| {
            if !state.running {
                return None;
            }
            let raw_dt = match state.last_tick {
                Some(previous) => now.duration_since(previous).min(state.max_dt),
                None => Duration::ZERO,
            };
            state.last_tick = Some(now);
            let dt = scale_duration(raw_dt, state.time_scale);
            state.elapsed = state.elapsed.saturating_add(dt);
            Some(TickerFrame {
                dt,
                elapsed: state.elapsed,
            })
        })
    }

    #[inline]
    pub(crate) fn wake_key(&self) -> u64 {
        self.wake_key
    }
}

fn scale_duration(duration: Duration, scale: f32) -> Duration {
    if scale <= 0.0 || !scale.is_finite() || duration.is_zero() {
        return Duration::ZERO;
    }
    let secs = duration.as_secs_f64() * f64::from(scale);
    if !secs.is_finite() || secs <= 0.0 {
        return Duration::ZERO;
    }
    Duration::from_secs_f64(secs)
}

impl Default for TickerController {
    #[inline]
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for TickerController {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.state.with(|state| {
            f.debug_struct("TickerController")
                .field("running", &state.running)
                .field("time_scale", &state.time_scale)
                .field("max_dt", &state.max_dt)
                .field("elapsed", &state.elapsed)
                .finish()
        })
    }
}

impl PartialEq for TickerController {
    #[inline]
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.state, &other.state)
    }
}

impl Eq for TickerController {}

impl Hash for TickerController {
    #[inline]
    fn hash<H: Hasher>(&self, state: &mut H) {
        (Rc::as_ptr(&self.state) as usize).hash(state);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paused_controller_does_not_emit_frames() {
        let controller = TickerController::new();
        let t0 = AnimInstant::now();
        assert!(!controller.is_running());
        assert_eq!(controller.tick(t0), None);
        assert_eq!(controller.elapsed(), Duration::ZERO);
    }

    #[test]
    fn running_controller_emits_zero_on_first_tick_then_scaled_clamped_dt() {
        let controller = TickerController::running();
        controller.set_max_dt(Duration::from_millis(50));
        controller.set_time_scale(2.0);

        let t0 = AnimInstant::now();
        let first = controller.tick(t0).unwrap();
        assert_eq!(first.dt, Duration::ZERO);
        assert_eq!(first.elapsed, Duration::ZERO);

        let second = controller.tick(t0 + Duration::from_millis(16)).unwrap();
        assert_eq!(second.dt, Duration::from_millis(32));
        assert_eq!(second.elapsed, Duration::from_millis(32));

        // Raw dt of 500ms is clamped to max_dt (50ms) then scaled by 2.0 = 100ms.
        let third = controller.tick(t0 + Duration::from_millis(516)).unwrap();
        assert_eq!(third.dt, Duration::from_millis(100));
        assert_eq!(third.elapsed, Duration::from_millis(132));
    }

    #[test]
    fn pausing_and_resuming_avoids_dt_spike() {
        let controller = TickerController::running();
        let t0 = AnimInstant::now();
        controller.tick(t0);
        controller.tick(t0 + Duration::from_millis(16));

        controller.pause();
        assert_eq!(controller.tick(t0 + Duration::from_secs(10)), None);

        controller.resume();
        let resumed = controller.tick(t0 + Duration::from_secs(11)).unwrap();
        assert_eq!(resumed.dt, Duration::ZERO);
        assert_eq!(resumed.elapsed, Duration::from_millis(16));
    }
}
