//! How a column of a [`TimeWheel`](super::TimeWheel) turns: held by a finger, thrown, and brought to rest on a row.

use std::time::Duration;

use aimer_utils::AnimInstant;

/// How long a thrown drum takes to lose all but a third of its speed. It goes this much times its speed.
const COAST: f32 = 0.3;
/// The same for one that is brought to a row by a key, or is let go of beside one.
const SETTLE: f32 = 0.09;
/// How near to its row a drum has arrived, in rows. That is less than a pixel.
const ARRIVED: f32 = 0.004;
/// The rows in a second a drum is thrown with at most.
const FASTEST: f32 = 90.0;
/// How long there has to be no scroll for one to have ended.
const QUIET: Duration = Duration::from_millis(120);
/// How much of the way past its end a drum without one row after another goes along.
const GIVE: f32 = 0.35;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Motion {
    Still,
    /// Under a finger.
    Held,
    /// Under a wheel, which does not say when it ends. The time is that of the first frame since it last moved.
    Scrolled(Option<AnimInstant>),
    /// On its way to the row `to`, as of `last`, which is none before the first frame.
    Glide {
        to: f32,
        slowness: f32,
        last: Option<AnimInstant>,
    },
}

/// A column of rows on the outside of a drum, of which one is in front.
#[derive(Clone, Copy, Debug)]
pub(super) struct Drum {
    /// The row in front, with what is between two of them. One that has no end counts on past it, for the way it turns.
    at: f32,
    count: u8,
    /// Whether the first row comes after the last.
    is_endless: bool,
    motion: Motion,
    /// The row that was in front when [`passed`](Self::passed) was asked last.
    felt: f32,
}

impl Drum {
    pub(super) fn new(count: u8, is_endless: bool, row: u8) -> Self {
        Self {
            at: f32::from(row),
            count,
            is_endless,
            motion: Motion::Still,
            felt: f32::from(row),
        }
    }

    pub(super) fn at(&self) -> f32 {
        self.at
    }

    pub(super) fn is_moving(&self) -> bool {
        matches!(self.motion, Motion::Scrolled(_) | Motion::Glide { .. })
    }

    pub(super) fn is_held(&self) -> bool {
        self.motion == Motion::Held
    }

    /// Which of its rows the drum shows at `row`, where it shows any.
    pub(super) fn wrapped(&self, row: f32) -> Option<u8> {
        let count = f32::from(self.count);
        let row = if self.is_endless { row.rem_euclid(count) } else { row };
        (row >= 0.0 && row < count).then_some(row as u8)
    }

    /// The row the drum comes to rest on, which is the one in front if it is not on its way.
    pub(super) fn row(&self) -> u8 {
        self.wrapped(self.inside(self.goal()))
            .expect("a row that is inside is one")
    }

    fn goal(&self) -> f32 {
        match self.motion {
            Motion::Glide { to, .. } => to,
            Motion::Still | Motion::Held | Motion::Scrolled(_) => self.at.round(),
        }
    }

    fn inside(&self, row: f32) -> f32 {
        if self.is_endless {
            row
        } else {
            row.clamp(0.0, f32::from(self.count - 1))
        }
    }

    /// Stops the drum where it is, under a finger.
    pub(super) fn hold(&mut self) {
        self.motion = Motion::Held;
    }

    /// Brings a drum that is held to `at`. Past an end it goes along only a part of the way.
    pub(super) fn drag_to(&mut self, at: f32) {
        let end = self.inside(at);
        self.at = end + (at - end) * GIVE;
    }

    /// Lets go of the drum at `speed` rows a second.
    pub(super) fn release(&mut self, speed: f32) {
        let way = speed.clamp(-FASTEST, FASTEST) * COAST;
        // It begins as fast as the finger was, and ends on a row: the way is only made longer or shorter by less than one.
        let slowness = if way.abs() < 1.0 { SETTLE } else { COAST };
        self.glide(self.at + way, slowness);
    }

    /// Turns the drum by `rows`, as a trackpad does.
    pub(super) fn scroll(&mut self, rows: f32) {
        self.at = self.inside(self.at + rows);
        self.motion = Motion::Scrolled(None);
    }

    /// Brings the drum `by` rows further than it is going.
    pub(super) fn step(&mut self, by: i32) {
        self.glide(self.goal() + by as f32, SETTLE);
    }

    /// Brings the drum to `row` on the shorter way.
    pub(super) fn go_to(&mut self, row: u8) {
        if self.row() == row && !self.is_held() {
            return;
        }
        let row = f32::from(row);
        let to = if self.is_endless {
            let count = f32::from(self.count);
            row + ((self.at - row) / count).round() * count
        } else {
            row
        };
        self.glide(to, SETTLE);
    }

    /// Whether another row came to the front since this was asked last.
    pub(super) fn passed(&mut self) -> bool {
        let front = self.at.round();
        // One without an end turns past it, but one with ends only gives way there.
        let front = self.inside(front);
        std::mem::replace(&mut self.felt, front) != front
    }

    /// Renames the rows, so that the drum is `by` further without having turned.
    pub(super) fn shift(&mut self, by: f32) {
        self.at += by;
        self.felt += by;
        if let Motion::Glide { to, .. } = &mut self.motion {
            *to += by;
        }
    }

    fn glide(&mut self, to: f32, slowness: f32) {
        let last = match self.motion {
            Motion::Glide { last, .. } => last,
            _ => None,
        };
        self.motion = Motion::Glide {
            to: self.inside(to.round()),
            slowness,
            last,
        };
    }

    /// Moves the drum on to `now`, or all the way if it `is_instant`.
    ///
    /// How far it gets does not depend on how many frames there were until then.
    pub(super) fn tick(&mut self, now: AnimInstant, is_instant: bool) {
        if let Motion::Scrolled(since) = self.motion {
            match since {
                None => self.motion = Motion::Scrolled(Some(now)),
                Some(since) if now.duration_since(since) >= QUIET => self.glide(self.at, SETTLE),
                Some(_) => {}
            }
        }
        let Motion::Glide { to, slowness, last } = &mut self.motion else {
            return;
        };
        let passed = last
            .replace(now)
            .map_or(0.0, |last| now.duration_since(last).as_secs_f32());
        self.at = *to + (self.at - *to) * (-passed / *slowness).exp();
        if is_instant || (self.at - *to).abs() < ARRIVED {
            // Counted from the first row again, so that the count does not lose its fractions one day.
            let row = f32::from(self.row());
            self.felt += row - self.goal();
            self.at = row;
            self.motion = Motion::Still;
        }
    }
}

/// Where a finger has been lately, for how fast it is when it lets go.
#[derive(Clone, Copy, Debug)]
pub(super) struct Trail {
    places: [Option<(AnimInstant, f32)>; Self::LENGTH],
    next: usize,
}

impl Trail {
    const LENGTH: usize = 12;
    /// What is longer ago does not count.
    const RECENT: Duration = Duration::from_millis(100);
    /// A finger that rested this long has stopped.
    const RESTED: Duration = Duration::from_millis(50);

    pub(super) fn new() -> Self {
        Self {
            places: [None; Self::LENGTH],
            next: 0,
        }
    }

    pub(super) fn add(&mut self, now: AnimInstant, at: f32) {
        self.places[self.next] = Some((now, at));
        self.next = (self.next + 1) % Self::LENGTH;
    }

    /// How far the finger goes in a second.
    pub(super) fn speed(&self, now: AnimInstant) -> f32 {
        // The older half of the ring begins at the next place, and time does not go back in it.
        let ordered = |index: usize| self.places[(self.next + index) % Self::LENGTH];
        let first = (0..Self::LENGTH)
            .filter_map(ordered)
            .find(|(time, _)| now.duration_since(*time) <= Self::RECENT);
        let last = ordered(Self::LENGTH - 1);
        let (Some(first), Some(last)) = (first, last) else {
            return 0.0;
        };
        let taken = last.0.duration_since(first.0).as_secs_f32();
        if taken < 0.001 || now.duration_since(last.0) > Self::RESTED {
            return 0.0;
        }
        (last.1 - first.1) / taken
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: Duration = Duration::from_micros(16_667);

    /// Ticks until the drum rests, and says how long it took.
    fn rest(drum: &mut Drum, now: &mut AnimInstant) -> Duration {
        let began = *now;
        while drum.is_moving() {
            drum.tick(*now, false);
            *now += FRAME;
            assert!(
                now.duration_since(began) < Duration::from_secs(5),
                "{drum:?} never rests"
            );
        }
        now.duration_since(began)
    }

    #[test]
    fn a_thrown_drum_begins_as_fast_as_the_finger_and_rests_on_a_row() {
        let mut now = AnimInstant::now();
        let mut drum = Drum::new(60, true, 0);
        drum.hold();
        drum.release(40.0);
        // 40 rows a second for 0.3 seconds.
        assert_eq!(drum.row(), 12);
        drum.tick(now, false);
        now += Duration::from_millis(5);
        drum.tick(now, false);
        assert!((drum.at() / 0.005 - 40.0).abs() < 1.0, "{}", drum.at());
        rest(&mut drum, &mut now);
        assert_eq!(drum.at(), 12.0);
    }

    #[test]
    fn a_drum_gets_as_far_in_many_frames_as_in_few() {
        let began = AnimInstant::now();
        let after = |frames: u32| {
            let mut drum = Drum::new(60, true, 0);
            drum.release(50.0);
            for frame in 0..=frames {
                drum.tick(began + Duration::from_millis(300) * frame / frames, false);
            }
            drum.at()
        };
        assert!((after(3) - after(36)).abs() < 1e-3, "{} and {}", after(3), after(36));
    }

    #[test]
    fn an_endless_drum_goes_the_shorter_way_and_one_with_ends_stays_between_them() {
        let mut now = AnimInstant::now();
        let mut minutes = Drum::new(60, true, 58);
        minutes.go_to(2);
        minutes.tick(now, false);
        now += FRAME;
        minutes.tick(now, false);
        assert!(
            minutes.at() > 58.0,
            "over the end, and not all the way back: {}",
            minutes.at()
        );
        rest(&mut minutes, &mut now);
        assert_eq!((minutes.at(), minutes.row()), (2.0, 2));

        let mut period = Drum::new(2, false, 0);
        period.hold();
        period.drag_to(-2.0);
        assert!(
            period.at() < 0.0 && period.at() > -1.0,
            "it gives way a little: {}",
            period.at()
        );
        assert_eq!(period.row(), 0);
        period.release(-50.0);
        rest(&mut period, &mut now);
        assert_eq!(period.at(), 0.0);
        period.step(5);
        assert_eq!(period.row(), 1);
    }

    #[test]
    fn a_scroll_ends_on_a_row_once_it_is_quiet() {
        let mut now = AnimInstant::now();
        let mut drum = Drum::new(24, true, 0);
        for _ in 0..4 {
            drum.scroll(-0.35);
            drum.tick(now, false);
            now += Duration::from_millis(60);
            drum.tick(now, false);
            assert!(
                matches!(drum.motion, Motion::Scrolled(_)),
                "a pause between two is no end"
            );
        }
        assert_eq!(drum.row(), 23);
        rest(&mut drum, &mut now);
        assert_eq!(drum.at(), 23.0);
    }

    #[test]
    fn a_drum_without_motion_is_there_at_once() {
        let mut drum = Drum::new(60, true, 0);
        drum.release(40.0);
        drum.tick(AnimInstant::now(), true);
        assert!(!drum.is_moving());
        assert_eq!(drum.at(), 12.0);
    }

    #[test]
    fn a_trail_has_the_speed_of_its_end() {
        let began = AnimInstant::now();
        let at = |millis| began + Duration::from_millis(millis);
        let mut trail = Trail::new();
        assert_eq!(trail.speed(began), 0.0);
        trail.add(at(0), 0.0);
        assert_eq!(trail.speed(at(1)), 0.0, "one place is no way");
        // Slow at first, for longer than the trail is, and then ten rows a second.
        for step in 1..=20 {
            trail.add(at(step * 10), 0.0);
        }
        for step in 1..=12 {
            trail.add(at(200 + step * 10), step as f32 * 0.1);
        }
        assert!((trail.speed(at(320)) - 10.0).abs() < 0.01, "{}", trail.speed(at(320)));
        assert_eq!(trail.speed(at(400)), 0.0, "it rested before it let go");
        // Two at the same time have no speed that can be told.
        let mut trail = Trail::new();
        trail.add(began, 0.0);
        trail.add(began, 5.0);
        assert_eq!(trail.speed(began), 0.0);
    }

    /// Whatever is done to a drum in whatever order, it rests on a row it has, the one it said it would.
    #[test]
    fn any_order_of_turns_ends_on_the_row_that_was_said() {
        for seed in 0..40_u64 {
            let mut state = seed;
            let mut random = |count: u64| {
                state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
                let mixed = (state ^ (state >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
                (mixed ^ (mixed >> 27)) % count
            };
            let mut now = AnimInstant::now();
            let (count, is_endless) = [(24, true), (60, true), (2, false)][seed as usize % 3];
            let mut drum = Drum::new(count, is_endless, 0);
            for step in 0..300 {
                let by = random(200) as f32 / 10.0 - 10.0;
                match random(8) {
                    0 => drum.hold(),
                    1 if drum.is_held() => drum.drag_to(drum.at() + by),
                    2 => drum.release(by * 20.0),
                    3 => drum.step(by as i32),
                    4 => drum.go_to(random(u64::from(count)) as u8),
                    5 => drum.scroll(by),
                    _ => {
                        now += Duration::from_millis(random(400));
                        drum.tick(now, false);
                    }
                }
                let place = format!("seed {seed}, step {step}: {drum:?}");
                assert!(drum.at().is_finite() && drum.row() < count, "{place}");
                assert!(is_endless || (drum.at() > -4.0 && drum.at() < 5.0), "{place}");
                if !drum.is_held() && random(10) == 0 {
                    let said = drum.row();
                    rest(&mut drum, &mut now);
                    assert_eq!(drum.at(), f32::from(said), "{place}");
                }
            }
        }
    }
}
