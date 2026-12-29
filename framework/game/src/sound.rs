use std::time::Duration;

use aimer_attribute::position::Vec2d;
use aimer_audio::{AudioLoops, AudioPlayer, AudioSource, Sound};

/// How loud something is, and from which side it comes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Heard {
    /// From `0.0`, silent, to `1.0`.
    pub volume: f32,
    /// `-1.0` is only the left speaker, `0.0` both and `1.0` only the right one.
    pub pan: f32,
}

impl Heard {
    /// As loud as it is, from both speakers: a sound of the interface, or the player's own.
    pub const PLAIN: Self = Self { volume: 1.0, pan: 0.0 };

    /// Not at all.
    pub const SILENT: Self = Self { volume: 0.0, pan: 0.0 };

    /// The same, with `volume` times as much of it.
    #[inline]
    #[must_use]
    pub fn volume(self, volume: f32) -> Self {
        Self {
            volume: self.volume * volume,
            ..self
        }
    }
}

impl Default for Heard {
    #[inline]
    fn default() -> Self {
        Self::PLAIN
    }
}

/// Where the player listens from. It tells how a sound somewhere in the world is heard.
///
/// ```
/// use aimer_attribute::position::Vec2d;
/// use aimer_game::Ears;
///
/// // The player stands at 500, and what is 400 or more to one side plays only there.
/// let ears = Ears::new(Vec2d { x: 500.0, y: 0.0 }, 400.0);
/// assert_eq!(ears.hear(Vec2d { x: 1200.0, y: 0.0 }).pan, 1.0);
/// assert_eq!(ears.hear(Vec2d { x: 300.0, y: 0.0 }).pan, -0.5);
/// ```
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ears {
    position: Vec2d,
    side: f32,
    near: f32,
    far: f32,
}

impl Ears {
    /// Listens at `position`. A sound that is `side` or farther to the left or the right plays only in
    /// the speaker there, and a nearer one plays in both, more in the one it is closer to.
    ///
    /// Half the width of the view is a good `side` for a player in its middle. How far up or down the
    /// sound is does not matter for the speakers.
    #[inline]
    pub fn new(position: Vec2d, side: f32) -> Self {
        Self {
            position,
            side,
            near: f32::INFINITY,
            far: f32::INFINITY,
        }
    }

    /// Makes what is farther than `near` quieter, until it is silent at `far`.
    ///
    /// Without this everything is as loud as it is, however far.
    #[inline]
    #[must_use]
    pub fn fade(mut self, near: f32, far: f32) -> Self {
        (self.near, self.far) = (near, far);
        self
    }

    /// How a sound at `place` is heard.
    pub fn hear(&self, place: Vec2d) -> Heard {
        let (x, y) = (place.x - self.position.x, place.y - self.position.y);
        let pan = if self.side > 0.0 {
            (x / self.side).clamp(-1.0, 1.0)
        } else if x == 0.0 {
            0.0
        } else {
            x.signum()
        };
        let distance = x.hypot(y);
        let volume = if distance <= self.near {
            1.0
        } else if distance >= self.far {
            0.0
        } else {
            (self.far - distance) / (self.far - self.near)
        };
        Heard { volume, pan }
    }
}

/// A short sound of a game: a blow, a shot, a step.
///
/// It may have several recordings, which take turns so that no two in a row are the same, and a gap that
/// makes a crowd of them one sound.
///
/// ```no_run
/// use std::time::Duration;
/// use aimer_attribute::position::Vec2d;
/// use aimer_audio::AudioSource;
/// use aimer_game::{Ears, Effect, Heard};
///
/// let mut hit = Effect::new(["assets/hit-1.wav", "assets/hit-2.wav"].map(AudioSource::bundled))
///     .volume(0.6)
///     .gap(Duration::from_millis(50));
///
/// // In `Game::update`, where `now` is `frame.elapsed`:
/// # let now = Duration::ZERO;
/// let ears = Ears::new(Vec2d { x: 500.0, y: 0.0 }, 400.0);
/// hit.play(now, ears.hear(Vec2d { x: 900.0, y: 0.0 })); // an enemy at the right
/// hit.play(now, Heard::PLAIN); // too soon after it, so it is not played
/// ```
pub struct Effect {
    sounds: Vec<Sound>,
    turns: Turns,
}

impl Effect {
    /// Loads the recordings. Without any the effect is silent.
    pub fn new(recordings: impl IntoIterator<Item = AudioSource>) -> Self {
        Self {
            sounds: recordings.into_iter().map(Sound::from_source).collect(),
            turns: Turns::default(),
        }
    }

    /// Sets how loud the effect is at most, from `0.0` to `1.0`.
    #[must_use]
    pub fn volume(self, volume: f32) -> Self {
        for sound in &self.sounds {
            sound.set_volume(volume);
        }
        self
    }

    /// Leaves out what comes sooner than `gap` after the last one that was played.
    #[inline]
    #[must_use]
    pub fn gap(mut self, gap: Duration) -> Self {
        self.turns.gap = gap;
        self
    }

    /// Plays the effect as it is heard, and says whether it was not too soon for it.
    ///
    /// `now` is any time that goes on with the game, such as
    /// [`GameFrame::elapsed`](crate::GameFrame::elapsed). What is silent takes no turn.
    pub fn play(&mut self, now: Duration, heard: Heard) -> bool {
        if heard.volume <= 0.0 {
            return false;
        }
        let Some(turn) = self.turns.next(self.sounds.len(), now) else {
            return false;
        };
        self.sounds[turn].play_with(heard.volume, heard.pan);
        true
    }

    /// Cuts off all of it that still sounds.
    pub fn stop(&self) {
        for sound in &self.sounds {
            sound.stop();
        }
    }
}

/// Whose turn it is.
#[derive(Default)]
struct Turns {
    gap: Duration,
    /// The recording that was played last, and when.
    last: Option<(usize, Duration)>,
    count: u32,
}

impl Turns {
    fn next(&mut self, recordings: usize, now: Duration) -> Option<usize> {
        if recordings == 0 {
            return None;
        }
        let turn = match self.last {
            // A time before the last one is that of a new game.
            Some((_, at)) if now.checked_sub(at).is_some_and(|since| since < self.gap) => return None,
            Some((last, _)) if recordings > 1 => {
                // Any but the last one, in an order nobody hears.
                self.count = self.count.wrapping_add(1);
                let step = (self.count.wrapping_mul(2_654_435_761) >> 16) as usize % (recordings - 1);
                (last + 1 + step) % recordings
            }
            _ => 0,
        };
        self.last = Some((turn, now));
        Some(turn)
    }
}

/// A sound that goes on and on, as music or running water does, and fades in and out.
///
/// ```no_run
/// use std::time::Duration;
/// use aimer_audio::AudioSource;
/// use aimer_game::{Heard, SoundLoop};
///
/// let mut music = SoundLoop::new(AudioSource::bundled("assets/theme.mp3"))
///     .volume(0.8)
///     .fade(Duration::from_secs(1));
///
/// // In `Game::update`:
/// # let (in_menu, dt) = (true, 0.016);
/// music.update(if in_menu { Heard::PLAIN } else { Heard::SILENT }, dt);
/// ```
pub struct SoundLoop {
    player: AudioPlayer,
    volume: f32,
    keeps_place: bool,
    fade: Fade,
}

impl SoundLoop {
    /// Loads the sound. It is silent until [`update`](Self::update) wants to hear it.
    pub fn new(source: AudioSource) -> Self {
        let player = AudioPlayer::from_source(source);
        player.set_loops(AudioLoops::Infinite);
        player.set_volume(0.0);
        Self {
            player,
            volume: 1.0,
            keeps_place: false,
            fade: Fade::default(),
        }
    }

    /// Sets how loud the sound is at most, from `0.0` to `1.0`.
    #[inline]
    #[must_use]
    pub fn volume(mut self, volume: f32) -> Self {
        self.volume = volume;
        self
    }

    /// Sets how long it takes from silence to full volume and back. At first it takes no time.
    #[inline]
    #[must_use]
    pub fn fade(mut self, fade: Duration) -> Self {
        self.fade.seconds = fade.as_secs_f32();
        self
    }

    /// Goes on where the sound was when it became silent, and not at its beginning.
    #[inline]
    #[must_use]
    pub fn keep_place(mut self) -> Self {
        self.keeps_place = true;
        self
    }

    /// Moves toward the way it should be heard now, in a tick of `dt` seconds.
    pub fn update(&mut self, wanted: Heard, dt: f32) {
        let before = self.fade.now;
        self.fade.step(wanted, dt);
        let now = self.fade.now;
        if now.pan != before.pan {
            self.player.set_pan(now.pan);
        }
        if now.volume == before.volume {
            return;
        }
        self.player.set_volume(now.volume * self.volume);
        if before.volume == 0.0 {
            self.player.play();
        } else if now.volume == 0.0 {
            if self.keeps_place {
                self.player.pause();
            } else {
                self.player.stop();
            }
        }
    }
}

struct Fade {
    seconds: f32,
    now: Heard,
}

impl Default for Fade {
    fn default() -> Self {
        Self {
            seconds: 0.0,
            now: Heard::SILENT,
        }
    }
}

impl Fade {
    fn step(&mut self, wanted: Heard, dt: f32) {
        let step = if self.seconds > 0.0 { dt / self.seconds } else { f32::INFINITY };
        let toward = |from: f32, to: f32, step: f32| {
            if (to - from).abs() <= step {
                to
            } else {
                from + step.copysign(to - from)
            }
        };
        let silent = self.now.volume == 0.0;
        self.now.volume = toward(self.now.volume, wanted.volume.clamp(0.0, 1.0), step);
        let pan = wanted.pan.clamp(-1.0, 1.0);
        // Nobody hears it jump before it begins. Once it is on its way out it stays on its side.
        if silent {
            self.now.pan = pan;
        } else if wanted.volume > 0.0 {
            self.now.pan = toward(self.now.pan, pan, step * 2.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: f32, y: f32) -> Vec2d {
        Vec2d { x, y }
    }

    #[test]
    fn what_is_at_the_right_plays_only_there() {
        let ears = Ears::new(at(100.0, 0.0), 50.0);
        let pan = |x| ears.hear(at(x, 300.0)).pan;
        assert_eq!([pan(150.0), pan(900.0)], [1.0, 1.0]);
        assert_eq!([pan(50.0), pan(-900.0)], [-1.0, -1.0]);
        assert_eq!([pan(100.0), pan(125.0), pan(90.0)], [0.0, 0.5, -0.2]);
        assert_eq!(ears.hear(at(9999.0, 0.0)).volume, 1.0, "it does not fade unasked");
    }

    #[test]
    fn a_far_sound_is_quiet_and_then_silent() {
        let ears = Ears::new(at(0.0, 0.0), 10.0).fade(100.0, 200.0);
        let volume = |x, y| ears.hear(at(x, y)).volume;
        assert_eq!([volume(100.0, 0.0), volume(0.0, 150.0), volume(200.0, 0.0)], [1.0, 0.5, 0.0]);
        // One distance for both is an edge.
        let edge = Ears::new(at(0.0, 0.0), 10.0).fade(100.0, 100.0);
        assert_eq!([edge.hear(at(100.0, 0.0)).volume, edge.hear(at(101.0, 0.0)).volume], [1.0, 0.0]);
    }

    #[test]
    fn ears_without_a_width_still_know_the_side() {
        let ears = Ears::new(at(0.0, 0.0), 0.0);
        let pans = [-1.0, 0.0, 1.0].map(|x| ears.hear(at(x, 0.0)).pan);
        assert_eq!(pans, [-1.0, 0.0, 1.0]);
    }

    #[test]
    fn no_recording_is_played_twice_in_a_row_and_all_have_their_turn() {
        for recordings in 2..6 {
            let (mut turns, mut last, mut heard) = (Turns::default(), usize::MAX, vec![0; recordings]);
            for step in 0..600 {
                let turn = turns.next(recordings, Duration::from_millis(step)).expect("there is no gap");
                assert_ne!(turn, last, "{recordings} recordings, step {step}");
                heard[turn] += 1;
                last = turn;
            }
            assert!(heard.iter().all(|count| *count > 300 / recordings), "{heard:?}");
        }
    }

    #[test]
    fn a_gap_leaves_out_what_comes_too_soon() {
        let mut turns = Turns {
            gap: Duration::from_millis(50),
            ..Turns::default()
        };
        let mut played = |ms| turns.next(1, Duration::from_millis(ms)).is_some();
        assert_eq!([100, 120, 149, 150, 199].map(&mut played), [true, false, false, true, false]);
        assert!(played(10), "a new game begins its time again");
        assert_eq!(turns.next(0, Duration::from_secs(9)), None);
    }

    #[test]
    fn a_loop_fades_evenly_and_changes_its_side_only_while_heard() {
        let mut fade = Fade {
            seconds: 1.0,
            ..Fade::default()
        };
        let right = Heard { volume: 1.0, pan: 1.0 };
        fade.step(right, 0.25);
        assert_eq!(fade.now, Heard { volume: 0.25, pan: 1.0 });
        fade.step(right, 9.0);
        assert_eq!(fade.now, right);

        fade.step(Heard { volume: 1.0, pan: -1.0 }, 0.25);
        assert_eq!(fade.now, Heard { volume: 1.0, pan: 0.5 });
        fade.step(Heard::SILENT, 0.5);
        assert_eq!(fade.now, Heard { volume: 0.5, pan: 0.5 });
        fade.step(Heard::SILENT, 0.5);
        assert_eq!(fade.now.volume, 0.0);
    }

    #[test]
    fn a_loop_without_a_fade_is_there_at_once() {
        let mut fade = Fade::default();
        fade.step(Heard::PLAIN, 0.0);
        assert_eq!(fade.now, Heard::PLAIN);
    }
}
