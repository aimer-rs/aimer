use std::cell::RefCell;

use aimer_attribute::position::Vec2d;
use aimer_gamepad::{Gamepad, GamepadButton, GamepadId, Rumble, Side};

use crate::{Input, InputEvent};

/// The gamepads as the game knows them.
#[derive(Clone, Debug, Default)]
pub(crate) struct Pads {
    list: Vec<Gamepad>,
    /// The one touched last.
    active: Option<GamepadId>,
    /// What is down when they are looked at next was not pressed just now.
    resuming: bool,
    /// The game only reads its input, so this is written through a cell.
    asked: RefCell<Asked>,
}

/// What the game wants the motors of the gamepads to do.
#[derive(Clone, Debug, Default)]
pub(crate) struct Asked {
    /// Before the rumbles.
    pub(crate) stop: bool,
    pub(crate) rumbles: Vec<(GamepadId, Rumble)>,
}

impl Pads {
    /// What was asked for since the last time, for the motors.
    pub(crate) fn take_asked(&mut self) -> Asked {
        std::mem::take(self.asked.get_mut())
    }

    /// Lets go of everything and says whether something was held.
    pub(crate) fn let_go(&mut self) -> bool {
        let held = self.list.iter().any(Gamepad::is_touched);
        for pad in &mut self.list {
            *pad = Gamepad::new(pad.id());
        }
        self.resuming = true;
        held
    }

    /// Nobody has looked at them for a while.
    pub(crate) fn resume(&mut self) {
        self.resuming = true;
    }

    fn update(&mut self, now: &[Gamepad], events: &mut Vec<InputEvent>) {
        for pad in &self.list {
            if !now.iter().any(|other| other.id() == pad.id()) {
                events.push(InputEvent::GamepadLost(pad.id()));
            }
        }
        for pad in now {
            let before = self.list.iter().find(|other| other.id() == pad.id());
            if before.is_none() {
                events.push(InputEvent::GamepadFound(pad.id()));
            }
            // A new one was often found by the press that woke it.
            let quiet = self.resuming || before.is_none();
            let before = before.copied().unwrap_or_else(|| Gamepad::new(pad.id()));
            for button in GamepadButton::ALL {
                let gamepad = pad.id();
                match (before.held(button), pad.held(button)) {
                    (false, true) if !quiet => events.push(InputEvent::GamepadPressed { gamepad, button }),
                    (true, false) => events.push(InputEvent::GamepadReleased { gamepad, button }),
                    _ => {}
                }
            }
            if pad.is_touched() && (*pad != before || self.active.is_none()) {
                self.active = Some(pad.id());
            }
        }
        self.list.clear();
        self.list.extend_from_slice(now);
        self.active = self.active.filter(|id| now.iter().any(|pad| pad.id() == *id));
        self.resuming = false;
    }
}

/// Gamepads, with the feature `gamepad`.
impl Input {
    /// The gamepads that are connected, in the order they were found. Go through them when each player has
    /// one of their own.
    #[inline]
    pub fn gamepads(&self) -> &[Gamepad] {
        &self.pads.list
    }

    /// The gamepad that was touched last, or the first one when none was yet.
    #[inline]
    pub fn gamepad(&self) -> Option<&Gamepad> {
        let pads = &self.pads;
        pads.list
            .iter()
            .find(|pad| Some(pad.id()) == pads.active)
            .or(pads.list.first())
    }

    /// Whether `button` is down on any gamepad.
    #[inline]
    pub fn gamepad_held(&self, button: GamepadButton) -> bool {
        self.pads.list.iter().any(|pad| pad.held(button))
    }

    /// Whether `button` went down on any gamepad since the last tick.
    #[inline]
    pub fn gamepad_pressed(&self, button: GamepadButton) -> bool {
        self.events()
            .iter()
            .any(|event| matches!(event, InputEvent::GamepadPressed { button: pressed, .. } if *pressed == button))
    }

    /// Whether the player let go of `button` on any gamepad since the last tick.
    #[inline]
    pub fn gamepad_released(&self, button: GamepadButton) -> bool {
        self.events()
            .iter()
            .any(|event| matches!(event, InputEvent::GamepadReleased { button: released, .. } if *released == button))
    }

    /// Where a stick of the [gamepad in use](Self::gamepad) is, right and down being positive. It is zero when
    /// nobody touches it, or when there is no gamepad.
    #[inline]
    pub fn stick(&self, side: Side) -> Vec2d {
        self.gamepad().map_or_else(Vec2d::default, |pad| pad.stick(side))
    }

    /// Shakes the [gamepad in use](Self::gamepad), if there is one and it can.
    ///
    /// The rumble ends by itself, and also when the game is paused by its controller or the view loses the
    /// keyboard. While rumbles overlap, each motor runs as the strongest of them wants.
    ///
    /// ```
    /// use std::time::Duration;
    /// use aimer_game::{Gamepad, GamepadId, Input, Rumble};
    ///
    /// let mut input = Input::new();
    /// input.update_gamepads(&[Gamepad::new(GamepadId(1))]);
    ///
    /// let blow = Rumble::new(0.8, 0.3).lasting(Duration::from_millis(120));
    /// input.rumble(blow);
    /// assert_eq!(input.rumbles(), [(GamepadId(1), blow)]);
    /// ```
    pub fn rumble(&self, rumble: Rumble) {
        if let Some(pad) = self.gamepad() {
            self.rumble_on(pad.id(), rumble);
        }
    }

    /// Shakes one gamepad, where each player has one of their own.
    #[inline]
    pub fn rumble_on(&self, gamepad: GamepadId, rumble: Rumble) {
        self.pads.asked.borrow_mut().rumbles.push((gamepad, rumble));
    }

    /// Ends the rumble of all gamepads, for a menu that comes up, say.
    pub fn stop_rumble(&self) {
        *self.pads.asked.borrow_mut() = Asked {
            stop: true,
            rumbles: Vec::new(),
        };
    }

    /// The rumbles the game asked for in this tick, for its tests.
    pub fn rumbles(&self) -> Vec<(GamepadId, Rumble)> {
        self.pads.asked.borrow().rumbles.clone()
    }

    /// Takes in how all the gamepads are now, and notes what was pressed and let go since the last time.
    ///
    /// ```
    /// use aimer_game::{Gamepad, GamepadButton, GamepadId, Input};
    ///
    /// let (mut input, pad) = (Input::new(), Gamepad::new(GamepadId(1)));
    /// input.update_gamepads(&[pad]);
    /// input.update_gamepads(&[pad.press(GamepadButton::South)]);
    /// assert!(input.gamepad_pressed(GamepadButton::South));
    /// ```
    pub fn update_gamepads(&mut self, now: &[Gamepad]) {
        self.pads.update(now, &mut self.events);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ONE: GamepadId = GamepadId(1);
    const TWO: GamepadId = GamepadId(2);

    fn pressed(gamepad: GamepadId, button: GamepadButton) -> InputEvent {
        InputEvent::GamepadPressed { gamepad, button }
    }

    #[test]
    fn a_button_is_pressed_once_and_then_held() {
        let (mut input, pad) = (Input::new(), Gamepad::new(ONE));
        input.update_gamepads(&[pad]);
        assert_eq!(input.events(), [InputEvent::GamepadFound(ONE)]);
        input.next_tick();

        let down = pad.press(GamepadButton::South);
        input.update_gamepads(&[down]);
        assert!(input.gamepad_pressed(GamepadButton::South) && input.gamepad_held(GamepadButton::South));
        input.next_tick();
        input.update_gamepads(&[down]);
        assert!(!input.gamepad_pressed(GamepadButton::South) && input.gamepad_held(GamepadButton::South));
        input.update_gamepads(&[pad]);
        assert!(input.gamepad_released(GamepadButton::South) && !input.gamepad_held(GamepadButton::South));
    }

    #[test]
    fn the_press_that_wakes_a_gamepad_does_nothing() {
        let mut input = Input::new();
        input.update_gamepads(&[Gamepad::new(ONE).press(GamepadButton::Start)]);
        assert!(!input.gamepad_pressed(GamepadButton::Start) && input.gamepad_held(GamepadButton::Start));
    }

    #[test]
    fn a_cancel_lets_go_and_what_is_still_held_is_no_press() {
        let (mut input, down) = (Input::new(), Gamepad::new(ONE).press(GamepadButton::East));
        input.update_gamepads(&[Gamepad::new(ONE)]);
        input.update_gamepads(&[down]);
        input.next_tick();
        input.push(InputEvent::Cancelled);
        assert!(!input.gamepad_held(GamepadButton::East));
        assert_eq!(input.events(), [InputEvent::Cancelled]);
        input.next_tick();

        input.update_gamepads(&[down]);
        assert!(input.events().is_empty() && input.gamepad_held(GamepadButton::East));
    }

    #[test]
    fn a_lost_gamepad_is_told_and_holds_nothing() {
        let mut input = Input::new();
        input.update_gamepads(&[Gamepad::new(ONE).move_stick(Side::Left, 1.0, 0.0)]);
        input.next_tick();
        input.update_gamepads(&[]);
        assert_eq!(input.events(), [InputEvent::GamepadLost(ONE)]);
        assert_eq!(input.stick(Side::Left), Vec2d::default());
        assert!(input.gamepad().is_none());
    }

    #[test]
    fn a_rumble_goes_to_the_gamepad_in_use_and_is_asked_for_once() {
        let (mut input, blow) = (Input::new(), Rumble::new(1.0, 0.0));
        input.rumble(blow);
        assert!(input.rumbles().is_empty(), "there is no gamepad");
        input.update_gamepads(&[Gamepad::new(ONE), Gamepad::new(TWO).press(GamepadButton::South)]);
        input.rumble(blow);
        input.rumble_on(ONE, blow);
        assert_eq!(input.rumbles(), [(TWO, blow), (ONE, blow)]);
        // A stop comes before what is asked for after it.
        input.stop_rumble();
        input.rumble(blow);
        let asked = input.pads.take_asked();
        assert!(asked.stop && asked.rumbles == [(TWO, blow)]);
        input.rumble(blow);
        input.next_tick();
        assert!(input.rumbles().is_empty());
    }

    #[test]
    fn the_gamepad_touched_last_is_in_use() {
        let mut input = Input::new();
        let (one, two) = (Gamepad::new(ONE), Gamepad::new(TWO));
        input.update_gamepads(&[one, two]);
        assert_eq!(input.gamepad().map(Gamepad::id), Some(ONE));
        input.update_gamepads(&[one, two.move_stick(Side::Right, 0.0, 1.0)]);
        assert_eq!(input.stick(Side::Right).y, 1.0);
        input.next_tick();
        // Two players at once are told apart.
        input.update_gamepads(&[one.press(GamepadButton::West), two.press(GamepadButton::West)]);
        assert_eq!(
            input.events(),
            [pressed(ONE, GamepadButton::West), pressed(TWO, GamepadButton::West)]
        );
        // The one in use leaves, and the other takes its place.
        input.update_gamepads(&[one]);
        assert_eq!(input.gamepad().map(Gamepad::id), Some(ONE));
    }

    /// Gamepads that come, go and are touched in any order, with cancels between: the events alone tell what
    /// is held, but for what was held when nobody looked.
    #[test]
    fn what_is_held_always_follows_from_the_gamepads() {
        for seed in 1..=48_u64 {
            let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
            let mut below = |limit: u64| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                state % limit
            };
            let (mut input, mut pads) = (Input::new(), Vec::<Gamepad>::new());
            let mut quiet = false;
            for step in 0..300 {
                let at = format!("seed {seed}, step {step}");
                let before = input.gamepads().to_vec();
                match below(8) {
                    0 if pads.len() < 3 => pads.push(Gamepad::new(GamepadId(step))),
                    1 if !pads.is_empty() => drop(pads.remove(below(pads.len() as u64) as usize)),
                    2 => {
                        input.push(InputEvent::Cancelled);
                        assert!(!input.gamepads().iter().any(Gamepad::is_touched), "{at}");
                        input.next_tick();
                        quiet = true;
                        continue;
                    }
                    _ => {
                        for pad in &mut pads {
                            *pad = Gamepad::new(pad.id());
                            for button in GamepadButton::ALL {
                                *pad = if below(4) == 0 { pad.press(button) } else { *pad };
                            }
                        }
                    }
                }
                input.update_gamepads(&pads);
                assert_eq!(input.gamepads(), pads, "{at}");
                assert_eq!(input.gamepad().is_none(), pads.is_empty(), "{at}");
                for pad in &pads {
                    let old = before.iter().find(|old| old.id() == pad.id());
                    for button in GamepadButton::ALL {
                        let was = old.is_some_and(|old| old.held(button));
                        let count = input.events().iter().filter(|event| **event == pressed(pad.id(), button)).count();
                        let expected = pad.held(button) && !was && old.is_some() && !quiet;
                        assert_eq!(count, usize::from(expected), "{at}: {button:?}");
                    }
                }
                quiet = false;
                input.next_tick();
            }
        }
    }
}
