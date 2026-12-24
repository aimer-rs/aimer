//! The last frames' timings, kept for an inspector that asks for them.
//!
//! The UI thread times a frame with a [`FrameClock`], which exists only while
//! [`is_recording`] is true: otherwise a frame costs one atomic load. Only a
//! debug build records.
//!
//! A frame's later part, on the raster thread, the GPU and the screen, is told
//! by its number. A renderer that can tell says so once with
//! [`expect_rendering`]; its frames are then given out when all of it is known,
//! or after [`PATIENCE`].

use std::cell::Cell;
use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use aimer_utils::AnimInstant;

pub use aimer_inspect::{Frame, Frames};

/// How many frames are kept: five seconds at 120 Hz. An inspector asks several
/// times a second, so it misses none.
pub const CAPACITY: usize = 600;

/// How long a frame waits to hear when it was shown. A window that is covered
/// may never be told.
const PATIENCE: Duration = Duration::from_millis(250);

static RENDERING_TELLS: AtomicBool = AtomicBool::new(false);
static RECORDING: AtomicBool = AtomicBool::new(false);
static LOG: Mutex<Log> = Mutex::new(Log::new());

/// Whether frames are being timed.
#[inline]
pub fn is_recording() -> bool {
    cfg!(debug_assertions) && RECORDING.load(Ordering::Relaxed)
}

/// Starts or stops timing frames. Stopping forgets the ones that were kept.
pub fn set_recording(recording: bool) {
    RECORDING.store(recording, Ordering::Relaxed);
    if !recording {
        lock().frames.clear();
    }
}

/// The kept frames after the one numbered `index`, or all of them, up to the
/// first that is still being rendered. A number no
/// frame has had yet is from another run of the app, and gets all of them too.
pub fn since(index: Option<u64>) -> Frames {
    let now = AnimInstant::now();
    lock().since(index, now)
}

/// Says that this app's renderer tells what becomes of the frames it is given:
/// [`encoded`], [`gpu_took`] and [`shown`], or [`dropped`].
pub fn expect_rendering() {
    RENDERING_TELLS.store(true, Ordering::Relaxed);
}

thread_local! {
    static FINISHED: Cell<Option<u64>> = const { Cell::new(None) };
}

/// The number of the frame this thread has just recorded, once. The renderer
/// takes it along with the frame.
#[inline]
pub fn take_finished() -> Option<u64> {
    if cfg!(debug_assertions) { FINISHED.take() } else { None }
}

/// The frame numbered `index` took `taken` to encode.
pub fn encoded(index: u64, taken: Duration) {
    lock().tell(index, |kept| kept.frame.encode = Some(taken));
}

/// The GPU took `taken` for the frame numbered `index`.
pub fn gpu_took(index: u64, taken: Duration) {
    lock().tell(index, |kept| kept.frame.gpu = Some(taken));
}

/// The frame numbered `index` came on the screen `ago`, or was passed over for
/// a later one.
pub fn shown(index: u64, ago: Option<Duration>) {
    let now = AnimInstant::now();
    lock().shown_at(index, ago, now);
}

/// The frame numbered `index` was not rendered.
pub fn dropped(index: u64) {
    lock().tell(index, |kept| kept.awaited = false);
}

fn lock() -> std::sync::MutexGuard<'static, Log> {
    // Nothing leaves the log half changed, so a panic elsewhere spoils nothing.
    LOG.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// A step of a frame, in the order they happen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Building and laying out what changed.
    Rebuild,
    /// Bringing the render tree up to date.
    Sync,
    /// Walking the elements that paint.
    Draw,
}

/// Times one frame. Dropping it without [`FrameClock::finish`] records nothing.
#[derive(Debug)]
pub struct FrameClock {
    started: AnimInstant,
    lap: AnimInstant,
    frame: Frame,
}

impl FrameClock {
    /// A clock for the frame that begins now, or `None` while nothing records.
    #[inline]
    pub fn start() -> Option<Self> {
        is_recording().then(|| Self::start_at(AnimInstant::now()))
    }

    fn start_at(now: AnimInstant) -> Self {
        Self {
            started: now,
            lap: now,
            frame: Frame::default(),
        }
    }

    /// Gives the time since the last step to `step`, which has just ended.
    #[inline]
    pub fn lap(&mut self, step: Step) {
        self.lap_at(step, AnimInstant::now());
    }

    fn lap_at(&mut self, step: Step, now: AnimInstant) {
        let taken = self.next(now);
        match step {
            Step::Rebuild => self.frame.rebuild += taken,
            Step::Sync => self.frame.sync += taken,
            Step::Draw => self.frame.draw += taken,
        }
    }

    fn next(&mut self, now: AnimInstant) -> Duration {
        let taken = now.duration_since(self.lap);
        self.lap = now;
        taken
    }

    /// Ends the frame, in which `builds` widgets were built, and keeps it. What
    /// followed the last step was recording the commands.
    pub fn finish(self, builds: u32) {
        let now = AnimInstant::now();
        // Asked again, so that a frame under way when recording stopped does not
        // reappear in the emptied log.
        if is_recording() {
            let index = lock().finish_at(self, builds, now, RENDERING_TELLS.load(Ordering::Relaxed));
            FINISHED.set(Some(index));
        }
    }
}

struct Kept {
    frame: Frame,
    began: AnimInstant,
    finished: AnimInstant,
    /// Whether the renderer has yet to tell all.
    awaited: bool,
    /// Whether it told what came of showing it.
    screened: bool,
}

impl Kept {
    fn is_settled(&self, now: AnimInstant) -> bool {
        !self.awaited || (self.screened && self.frame.gpu.is_some()) || now.duration_since(self.finished) >= PATIENCE
    }
}

struct Log {
    /// When the first frame ever recorded began.
    epoch: Option<AnimInstant>,
    /// The number of the last frame.
    last: u64,
    frames: VecDeque<Kept>,
}

impl Log {
    const fn new() -> Self {
        Self {
            epoch: None,
            last: 0,
            frames: VecDeque::new(),
        }
    }

    fn finish_at(&mut self, mut clock: FrameClock, builds: u32, now: AnimInstant, awaited: bool) -> u64 {
        clock.frame.record = clock.next(now);
        clock.frame.builds = builds;
        clock.frame.start = clock.started.duration_since(*self.epoch.get_or_insert(clock.started));
        self.last += 1;
        clock.frame.index = self.last;
        if self.frames.len() == CAPACITY {
            self.frames.pop_front();
        }
        self.frames.push_back(Kept {
            frame: clock.frame,
            began: clock.started,
            finished: now,
            awaited,
            screened: false,
        });
        self.last
    }

    /// Changes the frame numbered `index`, if it is still kept.
    fn tell(&mut self, index: u64, change: impl FnOnce(&mut Kept)) {
        // The numbers of the kept frames have no gaps.
        let place = self
            .frames
            .front()
            .and_then(|first| index.checked_sub(first.frame.index));
        if let Some(kept) = place.and_then(|place| self.frames.get_mut(usize::try_from(place).ok()?)) {
            change(kept);
        }
    }

    fn shown_at(&mut self, index: u64, ago: Option<Duration>, now: AnimInstant) {
        self.tell(index, |kept| {
            kept.screened = true;
            kept.frame.shown = ago.map(|ago| now.duration_since(kept.began).saturating_sub(ago));
        });
    }

    fn since(&self, index: Option<u64>, now: AnimInstant) -> Frames {
        let after = index.filter(|&index| index <= self.last).unwrap_or(0);
        let from = self.frames.partition_point(|kept| kept.frame.index <= after);
        let settled = self.frames.range(from..).take_while(|kept| kept.is_settled(now));
        Frames {
            frames: settled.map(|kept| kept.frame).collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: Duration = Duration::from_millis(1);

    fn record(log: &mut Log, began: AnimInstant) {
        log.finish_at(FrameClock::start_at(began), 0, began + MS, false);
    }

    #[test]
    fn each_step_gets_the_time_since_the_one_before() {
        let began = AnimInstant::now();
        let mut log = Log::new();
        let mut clock = FrameClock::start_at(began);
        clock.lap_at(Step::Rebuild, began + 4 * MS);
        clock.lap_at(Step::Sync, began + 5 * MS);
        clock.lap_at(Step::Draw, began + 7 * MS);
        log.finish_at(clock, 9, began + 10 * MS, false);

        let frame = log.since(None, began).frames[0];
        assert_eq!(
            (frame.rebuild, frame.sync, frame.draw, frame.record),
            (4 * MS, MS, 2 * MS, 3 * MS)
        );
        assert_eq!((frame.index, frame.start, frame.builds), (1, Duration::ZERO, 9));
    }

    #[test]
    fn only_the_frames_not_seen_yet_are_given() {
        let began = AnimInstant::now();
        let mut log = Log::new();
        for n in 0..4 {
            record(&mut log, began + n * 8 * MS);
        }
        let indexes = |since| {
            log.since(since, began)
                .frames
                .iter()
                .map(|frame| frame.index)
                .collect::<Vec<_>>()
        };
        assert_eq!(indexes(None), [1, 2, 3, 4]);
        assert_eq!(indexes(Some(2)), [3, 4]);
        assert_eq!(indexes(Some(4)), [0u64; 0]);
        assert_eq!(indexes(Some(99)), [1, 2, 3, 4], "a number from another run");
        assert_eq!(log.since(Some(3), began).frames[0].start, 24 * MS);
    }

    #[test]
    fn the_oldest_frames_make_room() {
        let began = AnimInstant::now();
        let mut log = Log::new();
        for _ in 0..CAPACITY + 3 {
            record(&mut log, began);
        }
        let kept = log.since(None, began).frames;
        assert_eq!((kept.len(), kept[0].index), (CAPACITY, 4));
    }

    /// Three frames that began 8 ms apart, on a renderer that tells.
    fn rendering() -> (Log, AnimInstant) {
        let began = AnimInstant::now();
        let mut log = Log::new();
        for n in 0..3 {
            let began = began + n * 8 * MS;
            log.finish_at(FrameClock::start_at(began), 0, began + MS, true);
        }
        (log, began)
    }

    #[test]
    fn a_frame_is_given_once_all_of_it_is_known() {
        let (mut log, began) = rendering();
        let now = began + 40 * MS;
        assert!(log.since(None, now).frames.is_empty());
        for index in [2, 1] {
            log.tell(index, |kept| kept.frame.gpu = Some(3 * MS));
        }
        // Heard of out of order: the second is known first.
        log.shown_at(2, Some(5 * MS), now);
        assert!(
            log.since(None, now).frames.is_empty(),
            "the first would never be asked for again"
        );
        log.shown_at(1, None, now);

        let given = log.since(None, now).frames;
        assert_eq!(
            given
                .iter()
                .map(|frame| (frame.index, frame.gpu, frame.shown))
                .collect::<Vec<_>>(),
            [
                (1, Some(3 * MS), None),
                // It began at 8 ms and was on the screen at 35 ms.
                (2, Some(3 * MS), Some(27 * MS)),
            ]
        );
    }

    #[test]
    fn a_frame_nobody_tells_of_is_not_waited_for_forever() {
        let (mut log, began) = rendering();
        log.tell(1, |kept| kept.awaited = false);
        assert_eq!(
            log.since(None, began + 40 * MS).frames.len(),
            1,
            "dropped frames are known at once"
        );
        assert_eq!(log.since(None, began + 9 * MS + PATIENCE).frames.len(), 2);
    }

    #[test]
    fn what_is_told_of_a_forgotten_frame_is_ignored() {
        let (mut log, began) = rendering();
        log.frames.pop_front();
        for index in [0, 1, 4] {
            log.shown_at(index, Some(MS), began);
        }
        assert!(log.frames.iter().all(|kept| !kept.screened));
    }

    #[test]
    fn a_recorded_frame_hands_its_number_on_once() {
        set_recording(true);
        assert_eq!(take_finished(), None);
        FrameClock::start().expect("recording").finish(1);
        let index = since(None).frames[0].index;
        assert_eq!((take_finished(), take_finished()), (Some(index), None));
        set_recording(false);
    }

    #[test]
    fn nothing_is_timed_until_asked_and_stopping_forgets() {
        assert!(FrameClock::start().is_none());

        set_recording(true);
        FrameClock::start().expect("recording").finish(1);
        assert_eq!(since(None).frames.len(), 1);
        let under_way = FrameClock::start().expect("recording");

        set_recording(false);
        under_way.finish(1);
        assert_eq!(since(None), Frames::default());
    }
}
