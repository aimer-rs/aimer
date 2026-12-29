use std::time::Duration;

use aimer_time::Instant;

use crate::GamepadId;

/// How long a rumble may be. Browsers refuse a longer one.
const LONGEST: Duration = Duration::from_secs(5);
const USUAL: Duration = Duration::from_millis(200);

/// How a gamepad shakes, and for how long.
///
/// Most gamepads have two motors: a strong one that is felt as a slow, heavy shake, and a weak one that is felt as
/// a fine, fast buzz.
///
/// ```
/// use std::time::Duration;
/// use aimer_gamepad::Rumble;
///
/// let blow = Rumble::new(0.8, 0.3).lasting(Duration::from_millis(120));
/// assert_eq!((blow.strong(), blow.weak()), (0.8, 0.3));
/// ```
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rumble {
    strength: [f32; 2],
    duration: Duration,
}

impl Rumble {
    /// A rumble of the strong and the weak motor, each from `0.0` for still to `1.0` for all it has, and 200 ms
    /// long. What is beyond counts as the nearest of the two.
    #[inline]
    pub fn new(strong: f32, weak: f32) -> Self {
        Self {
            // In this order, for the larger of zero and what is no number is zero.
            strength: [strong, weak].map(|part| part.max(0.0).min(1.0)),
            duration: USUAL,
        }
    }

    /// How long it shakes, which is five seconds at most.
    #[inline]
    pub fn lasting(mut self, duration: Duration) -> Self {
        self.duration = duration.min(LONGEST);
        self
    }

    /// How much of its strength the strong motor gives.
    #[inline]
    pub fn strong(&self) -> f32 {
        self.strength[0]
    }

    /// How much of its strength the weak motor gives.
    #[inline]
    pub fn weak(&self) -> f32 {
        self.strength[1]
    }

    /// How long it shakes.
    #[inline]
    pub fn duration(&self) -> Duration {
        self.duration
    }
}

const STILL: [f32; 2] = [0.0, 0.0];

/// How a gamepad shakes until some moment.
#[derive(Clone, Copy)]
struct Shake {
    id: GamepadId,
    strength: [f32; 2],
    until: Instant,
}

/// Which gamepads shake, and what the system was told about it.
///
/// While rumbles overlap, each motor runs as the strongest of them wants. The last argument of `tell` is when the
/// system has to stop by itself, for nobody may look again in time. Some systems cannot do that, so they are told
/// to stop as well.
#[derive(Default)]
pub(crate) struct Rumbles {
    running: Vec<Shake>,
    told: Vec<Shake>,
}

impl Rumbles {
    pub(crate) fn add(
        &mut self,
        id: GamepadId,
        rumble: Rumble,
        now: Instant,
        tell: &mut impl FnMut(GamepadId, [f32; 2], Duration),
    ) {
        let new = Shake {
            id,
            strength: rumble.strength,
            until: now + rumble.duration,
        };
        // One that is weaker and over sooner is not felt any more. A game that asks again every tick has only one.
        self.running.retain(|old| {
            old.id != id
                || old.until > new.until
                || old.strength[0] > new.strength[0]
                || old.strength[1] > new.strength[1]
        });
        self.running.push(new);
        self.settle(id, now, tell);
    }

    /// Ends what is over by `now`.
    pub(crate) fn step(&mut self, now: Instant, tell: &mut impl FnMut(GamepadId, [f32; 2], Duration)) {
        let mut index = self.told.len();
        while index > 0 {
            index -= 1;
            self.settle(self.told[index].id, now, tell);
        }
    }

    /// Ends everything at once.
    pub(crate) fn stop(&mut self, tell: &mut impl FnMut(GamepadId, [f32; 2], Duration)) {
        self.running.clear();
        for told in self.told.drain(..) {
            tell(told.id, STILL, Duration::ZERO);
        }
    }

    /// Forgets the gamepads that are gone.
    pub(crate) fn keep(&mut self, is_connected: impl Fn(GamepadId) -> bool) {
        self.running.retain(|shake| is_connected(shake.id));
        self.told.retain(|shake| is_connected(shake.id));
    }

    /// Tells the system about a gamepad if what it knows is out of date.
    fn settle(&mut self, id: GamepadId, now: Instant, tell: &mut impl FnMut(GamepadId, [f32; 2], Duration)) {
        self.running.retain(|shake| shake.until > now);
        let mut wanted: Option<Shake> = None;
        for shake in self.running.iter().filter(|shake| shake.id == id && shake.strength != STILL) {
            let sum = wanted.get_or_insert(*shake);
            sum.strength = [0, 1].map(|motor| sum.strength[motor].max(shake.strength[motor]));
            sum.until = sum.until.max(shake.until);
        }
        let told = self.told.iter().position(|told| told.id == id);
        match (wanted, told) {
            (None, None) => {}
            (None, Some(index)) => {
                self.told.swap_remove(index);
                tell(id, STILL, Duration::ZERO);
            }
            (Some(wanted), told) => {
                if let Some(index) = told {
                    let told = self.told[index];
                    if told.strength == wanted.strength && told.until >= wanted.until {
                        return;
                    }
                    self.told[index] = wanted;
                } else {
                    self.told.push(wanted);
                }
                tell(id, wanted.strength, wanted.until.duration_since(now));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use aimer_time::{Clock, ManualClock};

    use super::*;

    const ONE: GamepadId = GamepadId(1);

    fn ms(millis: u64) -> Duration {
        Duration::from_millis(millis)
    }

    type Told = (u32, [f32; 2], u128);

    /// Runs `with` and returns what the system was told.
    fn told(with: impl FnOnce(&mut dyn FnMut(GamepadId, [f32; 2], Duration))) -> Vec<Told> {
        let mut all = Vec::new();
        with(&mut |id, strength, duration| all.push((id.0, strength, duration.as_millis())));
        all
    }

    #[test]
    fn a_rumble_is_never_more_than_a_motor_can_give() {
        let rumble = Rumble::new(7.0, -1.0).lasting(Duration::from_secs(60));
        assert_eq!((rumble.strong(), rumble.weak(), rumble.duration()), (1.0, 0.0, LONGEST));
        assert_eq!(Rumble::new(f32::NAN, f32::INFINITY).strength, [0.0, 1.0]);
    }

    #[test]
    fn a_rumble_ends_and_is_told_once() {
        let (clock, mut rumbles) = (ManualClock::new(), Rumbles::default());
        let rumble = Rumble::new(0.5, 0.25).lasting(ms(100));
        assert_eq!(told(|mut tell| rumbles.add(ONE, rumble, clock.now(), &mut tell)), [(1, [0.5, 0.25], 100)]);
        clock.advance(ms(99));
        assert_eq!(told(|mut tell| rumbles.step(clock.now(), &mut tell)), []);
        clock.advance(ms(1));
        assert_eq!(told(|mut tell| rumbles.step(clock.now(), &mut tell)), [(1, STILL, 0)]);
        assert_eq!(told(|mut tell| rumbles.step(clock.now(), &mut tell)), []);
    }

    #[test]
    fn a_short_blow_goes_over_a_long_shake_and_leaves_it() {
        let (clock, mut rumbles) = (ManualClock::new(), Rumbles::default());
        let long = Rumble::new(0.2, 0.6).lasting(ms(500));
        let blow = Rumble::new(0.9, 0.1).lasting(ms(100));
        told(|mut tell| rumbles.add(ONE, long, clock.now(), &mut tell));
        assert_eq!(told(|mut tell| rumbles.add(ONE, blow, clock.now(), &mut tell)), [(1, [0.9, 0.6], 500)]);
        clock.advance(ms(100));
        assert_eq!(told(|mut tell| rumbles.step(clock.now(), &mut tell)), [(1, [0.2, 0.6], 400)]);
    }

    #[test]
    fn asking_again_every_tick_goes_on_without_piling_up() {
        let (clock, mut rumbles) = (ManualClock::new(), Rumbles::default());
        for _ in 0..200 {
            told(|mut tell| rumbles.add(ONE, Rumble::new(0.3, 0.3), clock.now(), &mut tell));
            clock.advance(ms(16));
        }
        assert_eq!(rumbles.running.len(), 1);
    }

    /// Any rumbles on any gamepads, with stops, long waits and gamepads that leave: the motors always run as the
    /// strongest rumble that is not over wants, and would stop by themselves with the last one.
    #[test]
    fn the_motors_do_what_the_running_rumbles_ask() {
        for seed in 1..=12_u64 {
            let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
            let mut below = |limit: u64| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                state % limit
            };
            let (clock, mut rumbles) = (ManualClock::new(), Rumbles::default());
            // Everything asked for that nothing stopped, and what the motors were told last.
            let mut asked: Vec<(GamepadId, Rumble, Instant)> = Vec::new();
            let mut motors = [(STILL, clock.now()); 3];
            for step in 0..600 {
                let now = clock.now();
                let mut tell = |id: GamepadId, strength, duration| {
                    motors[id.0 as usize] = (strength, now + duration);
                };
                let id = GamepadId(below(3) as u32);
                match below(16) {
                    0 => {
                        rumbles.stop(&mut tell);
                        asked.clear();
                    }
                    1 => {
                        rumbles.keep(|other| other != id);
                        asked.retain(|(other, ..)| *other != id);
                        motors[id.0 as usize] = (STILL, now);
                    }
                    2..=8 => {
                        let mut part = || below(5) as f32 / 4.0;
                        let rumble = Rumble::new(part(), part()).lasting(ms(below(400)));
                        rumbles.add(id, rumble, now, &mut tell);
                        asked.push((id, rumble, now + rumble.duration()));
                    }
                    _ => {
                        clock.advance(ms(below(90)));
                        let now = clock.now();
                        rumbles.step(now, &mut |id, strength, duration| {
                            motors[id.0 as usize] = (strength, now + duration);
                        });
                    }
                }
                let now = clock.now();
                for id in 0..3_u32 {
                    let at = format!("seed {seed}, step {step}, gamepad {id}");
                    let live = asked
                        .iter()
                        .filter(|(other, rumble, until)| other.0 == id && *until > now && rumble.strength != STILL);
                    let wanted = live.clone().fold(STILL, |sum, (_, rumble, _)| {
                        [sum[0].max(rumble.strong()), sum[1].max(rumble.weak())]
                    });
                    let (strength, until) = motors[id as usize];
                    assert_eq!(strength, wanted, "{at}");
                    if let Some(end) = live.map(|(.., until)| *until).max() {
                        assert_eq!(until, end, "{at}");
                    }
                }
            }
        }
    }
}
