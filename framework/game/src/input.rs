use aimer_attribute::position::Vec2d;
use aimer_events::element::{KeyAction, ScrollDeltaKind};
use aimer_events::pointer::{PointerButton, PointerInfo, PointerSource};

use crate::Key;
#[cfg(feature = "gamepad")]
use aimer_gamepad::{GamepadButton, GamepadId};

/// How far a trackpad scrolls, in logical pixels, for what a wheel does in one notch.
const NOTCH: f32 = 60.0;

/// Something the player did. Places are in the view's logical pixels, from its top left.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum InputEvent {
    /// A key went down. A key that is held is reported once, not again for each repeat.
    KeyPressed(Key),
    /// A key came up.
    KeyReleased(Key),
    /// A button went down, or a finger touched the view.
    PointerPressed(PointerInfo),
    /// A pointer is somewhere else. Moves of one pointer in a row are one event, with the last place.
    PointerMoved(PointerInfo),
    /// A button came up, or a finger left the view.
    PointerReleased(PointerInfo),
    /// Everything that was held no longer is, and not because the player let go: the window lost the
    /// keyboard, say. A shot that is charged should be dropped, not fired.
    Cancelled,
    /// A button of a gamepad went down.
    #[cfg(feature = "gamepad")]
    GamepadPressed { gamepad: GamepadId, button: GamepadButton },
    /// A button of a gamepad came up.
    #[cfg(feature = "gamepad")]
    GamepadReleased { gamepad: GamepadId, button: GamepadButton },
    /// A gamepad was connected. The button that woke it is held, but was not pressed.
    #[cfg(feature = "gamepad")]
    GamepadFound(GamepadId),
    /// A gamepad was unplugged, or its battery is empty. What was held on it no longer is. It is a good moment
    /// to pause.
    #[cfg(feature = "gamepad")]
    GamepadLost(GamepadId),
}

/// A finger on the view.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Touch {
    /// Tells the finger from the others until it is lifted.
    pub id: u64,
    /// Where it is, in the view's logical pixels.
    pub position: Vec2d,
}

/// The state of the player's input for one tick.
///
/// Ask it for what is held now, such as [`held`](Self::held), for what began or ended since the last
/// tick, such as [`pressed`](Self::pressed), or go through [`events`](Self::events) where the order
/// matters. A key that went down and up between two ticks is not held, but it was pressed.
///
/// [`GameView`](crate::GameView) keeps one for its game. A test of a game makes its own:
///
/// ```
/// use aimer_game::{Input, InputEvent, Key};
///
/// let mut input = Input::new();
/// input.push(InputEvent::KeyPressed(Key::Char(' ')));
/// assert!(input.pressed(Key::Char(' ')) && input.held(Key::Char(' ')));
///
/// input.next_tick();
/// assert!(!input.pressed(Key::Char(' ')) && input.held(Key::Char(' ')));
/// ```
#[derive(Clone, Debug, Default)]
pub struct Input {
    keys: Vec<Key>,
    buttons: Vec<PointerButton>,
    touches: Vec<Touch>,
    pointer: Option<Vec2d>,
    scroll: Vec2d,
    focused: bool,
    pub(crate) events: Vec<InputEvent>,
    #[cfg(feature = "gamepad")]
    pub(crate) pads: crate::gamepads::Pads,
}

impl Input {
    /// Input of a player who does nothing.
    #[inline]
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether `key` is down.
    #[inline]
    pub fn held(&self, key: Key) -> bool {
        self.keys.contains(&key)
    }

    /// Whether `key` went down since the last tick.
    #[inline]
    pub fn pressed(&self, key: Key) -> bool {
        self.events.contains(&InputEvent::KeyPressed(key))
    }

    /// Whether the player let go of `key` since the last tick.
    #[inline]
    pub fn released(&self, key: Key) -> bool {
        self.events.contains(&InputEvent::KeyReleased(key))
    }

    /// -1 while `negative` is held, 1 while `positive` is, and 0 for neither or both.
    #[inline]
    pub fn axis(&self, negative: Key, positive: Key) -> f32 {
        f32::from(self.held(positive)) - f32::from(self.held(negative))
    }

    /// Whether `button` of the mouse is down. A finger on the view is [`PointerButton::Primary`].
    #[inline]
    pub fn button_held(&self, button: PointerButton) -> bool {
        self.buttons.contains(&button) || (button == PointerButton::Primary && !self.touches.is_empty())
    }

    /// Whether `button` went down since the last tick, or a finger for [`PointerButton::Primary`].
    #[inline]
    pub fn button_pressed(&self, button: PointerButton) -> bool {
        self.events
            .iter()
            .any(|event| matches!(event, InputEvent::PointerPressed(info) if info.button == button))
    }

    /// Whether the player let go of `button` since the last tick, or lifted a finger for
    /// [`PointerButton::Primary`].
    #[inline]
    pub fn button_released(&self, button: PointerButton) -> bool {
        self.events
            .iter()
            .any(|event| matches!(event, InputEvent::PointerReleased(info) if info.button == button))
    }

    /// Where the mouse or the last finger was seen, or `None` when the mouse is not over the view.
    #[inline]
    pub fn pointer(&self) -> Option<Vec2d> {
        self.pointer
    }

    /// The fingers on the view, in the order they touched it.
    #[inline]
    pub fn touches(&self) -> &[Touch] {
        &self.touches
    }

    /// How far was scrolled since the last tick, in notches of a wheel. A trackpad gives parts of one.
    #[inline]
    pub fn scroll(&self) -> Vec2d {
        self.scroll
    }

    /// Whether the view has the keyboard. A game may pause itself when it has not.
    #[inline]
    pub fn focused(&self) -> bool {
        self.focused
    }

    /// What happened since the last tick, in order.
    #[inline]
    pub fn events(&self) -> &[InputEvent] {
        &self.events
    }

    /// Takes in what the player did.
    ///
    /// What cannot follow from the state is left out: a second press of a key that is held, or the
    /// release of one that is not. Gamepads are taken in as a whole, with `update_gamepads`.
    pub fn push(&mut self, event: InputEvent) {
        match event {
            InputEvent::KeyPressed(key) => {
                if self.keys.contains(&key) {
                    return;
                }
                self.keys.push(key);
            }
            InputEvent::KeyReleased(key) => {
                if !remove(&mut self.keys, |held| *held == key) {
                    return;
                }
            }
            InputEvent::PointerPressed(info) => {
                if self.holds(&info) {
                    return;
                }
                match info.source {
                    PointerSource::Mouse => self.buttons.push(info.button),
                    PointerSource::Touch => self.touches.push(Touch {
                        id: info.id,
                        position: info.pos,
                    }),
                }
                self.pointer = Some(info.pos);
            }
            InputEvent::PointerMoved(info) => {
                if info.source == PointerSource::Touch {
                    let Some(touch) = self.touches.iter_mut().find(|touch| touch.id == info.id) else {
                        return;
                    };
                    touch.position = info.pos;
                }
                self.pointer = Some(info.pos);
                if let Some(InputEvent::PointerMoved(last)) = self.events.last_mut()
                    && (last.source, last.id) == (info.source, info.id)
                {
                    *last = info;
                    return;
                }
            }
            InputEvent::PointerReleased(info) => {
                let was_held = match info.source {
                    PointerSource::Mouse => remove(&mut self.buttons, |held| *held == info.button),
                    PointerSource::Touch => remove(&mut self.touches, |touch| touch.id == info.id),
                };
                if !was_held {
                    return;
                }
                self.pointer = Some(info.pos);
            }
            InputEvent::Cancelled => {
                #[cfg(feature = "gamepad")]
                let on_pads = self.pads.let_go();
                #[cfg(not(feature = "gamepad"))]
                let on_pads = false;
                if self.keys.is_empty() && self.buttons.is_empty() && self.touches.is_empty() && !on_pads {
                    return;
                }
                self.keys.clear();
                self.buttons.clear();
                self.touches.clear();
            }
            // They tell of a whole gamepad, which `update_gamepads` takes in.
            #[cfg(feature = "gamepad")]
            InputEvent::GamepadPressed { .. }
            | InputEvent::GamepadReleased { .. }
            | InputEvent::GamepadFound(_)
            | InputEvent::GamepadLost(_) => return,
        }
        self.events.push(event);
    }

    /// Adds to how far was scrolled in this tick, in notches of a wheel.
    #[inline]
    pub fn scroll_by(&mut self, notches: Vec2d) {
        self.scroll.x += notches.x;
        self.scroll.y += notches.y;
    }

    /// Says whether the view has the keyboard. What is held stays held; push
    /// [`InputEvent::Cancelled`] to let go of it.
    #[inline]
    pub fn set_focused(&mut self, focused: bool) {
        self.focused = focused;
    }

    /// Begins the next tick: what was pressed, let go and scrolled is over, and what is held stays.
    #[inline]
    pub fn next_tick(&mut self) {
        self.events.clear();
        self.scroll = Vec2d::default();
        #[cfg(feature = "gamepad")]
        self.pads.take_asked();
    }

    /// Whether the button or finger of `info` is down on the view.
    pub(crate) fn holds(&self, info: &PointerInfo) -> bool {
        match info.source {
            PointerSource::Mouse => self.buttons.contains(&info.button),
            PointerSource::Touch => self.touches.iter().any(|touch| touch.id == info.id),
        }
    }

    /// Whether anything of the pointer is down on the view, whichever button it is.
    pub(crate) fn holds_pointer(&self, source: PointerSource, id: u64) -> bool {
        match source {
            PointerSource::Mouse => !self.buttons.is_empty(),
            PointerSource::Touch => self.touches.iter().any(|touch| touch.id == id),
        }
    }

    /// Takes in a key as the window reports it.
    pub(crate) fn key(&mut self, key: Key, action: &KeyAction) {
        match action {
            KeyAction::Pressed => self.push(InputEvent::KeyPressed(key)),
            // Held since before the view had the keyboard, or since before a cancel: it is down, but
            // it was not pressed now.
            KeyAction::Repeat => {
                if !self.keys.contains(&key) {
                    self.keys.push(key);
                }
            }
            KeyAction::Released => {
                if !self.keys.contains(&key)
                    && let Key::Char(typed) = key
                {
                    // Shift was pressed or let go in between, so the key that typed `1` comes up as `!`.
                    // Which one it was is not said. A letter stays a letter, so walking goes on.
                    self.release_characters(|held| held.is_alphabetic() == typed.is_alphabetic());
                }
                self.push(InputEvent::KeyReleased(key));
                if key == Key::Super {
                    // macOS does not report the keys that come up while Command is held.
                    self.release_characters(|_| true);
                }
            }
        }
    }

    fn release_characters(&mut self, which: impl Fn(char) -> bool) {
        let mut index = 0;
        while let Some(&key) = self.keys.get(index) {
            if matches!(key, Key::Char(character) if which(character)) {
                self.push(InputEvent::KeyReleased(key));
            } else {
                index += 1;
            }
        }
    }

    pub(crate) fn scrolled(&mut self, delta: Vec2d, kind: ScrollDeltaKind) {
        let notch = match kind {
            ScrollDeltaKind::Line => 1.0,
            ScrollDeltaKind::Pixel => NOTCH,
        };
        self.scroll_by(Vec2d {
            x: delta.x / notch,
            y: delta.y / notch,
        });
    }

    pub(crate) fn pointer_left(&mut self) {
        self.pointer = None;
    }

}

/// Takes the first match out, in order, and says whether there was one.
fn remove<T>(list: &mut Vec<T>, matches: impl FnMut(&T) -> bool) -> bool {
    let found = list.iter().position(matches);
    if let Some(index) = found {
        list.remove(index);
    }
    found.is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mouse(x: f32, button: PointerButton) -> PointerInfo {
        PointerInfo::mouse(Vec2d { x, y: 0.0 }, button)
    }

    fn touch(x: f32, id: u64) -> PointerInfo {
        PointerInfo::touch(Vec2d { x, y: 0.0 }, id)
    }

    #[test]
    fn a_tap_between_two_ticks_was_pressed_but_is_not_held() {
        let mut input = Input::new();
        input.key(Key::Enter, &KeyAction::Pressed);
        input.key(Key::Enter, &KeyAction::Released);
        assert!(input.pressed(Key::Enter) && input.released(Key::Enter) && !input.held(Key::Enter));

        input.next_tick();
        assert!(!input.pressed(Key::Enter) && !input.released(Key::Enter));
    }

    #[test]
    fn a_repeat_holds_a_key_without_pressing_it() {
        let mut input = Input::new();
        input.key(Key::Right, &KeyAction::Repeat);
        assert!(input.held(Key::Right) && !input.pressed(Key::Right));
        assert_eq!(input.axis(Key::Left, Key::Right), 1.0);
        input.key(Key::Left, &KeyAction::Pressed);
        assert_eq!(input.axis(Key::Left, Key::Right), 0.0);
    }

    #[test]
    fn a_digit_let_go_with_shift_does_not_stay_down() {
        let mut input = Input::new();
        input.key(Key::Char('a'), &KeyAction::Pressed);
        input.key(Key::Char('1'), &KeyAction::Pressed);
        input.key(Key::Shift, &KeyAction::Pressed);
        input.key(Key::Char('!'), &KeyAction::Released);
        assert!(!input.held(Key::Char('1')) && input.released(Key::Char('1')));
        assert!(input.held(Key::Char('a')) && input.held(Key::Shift));
    }

    #[test]
    fn keys_whose_release_command_swallowed_do_not_stay_down() {
        let mut input = Input::new();
        input.key(Key::Char('a'), &KeyAction::Pressed);
        input.key(Key::Left, &KeyAction::Pressed);
        input.key(Key::Super, &KeyAction::Pressed);
        input.key(Key::Super, &KeyAction::Released);
        assert!(!input.held(Key::Char('a')) && !input.held(Key::Super));
        assert!(input.held(Key::Left));
    }

    #[test]
    fn a_cancel_drops_all_without_a_release() {
        let mut input = Input::new();
        input.push(InputEvent::Cancelled);
        assert!(input.events().is_empty(), "nothing was held");

        input.push(InputEvent::KeyPressed(Key::Shift));
        input.push(InputEvent::PointerPressed(mouse(1.0, PointerButton::Primary)));
        input.push(InputEvent::PointerPressed(touch(2.0, 7)));
        input.next_tick();
        input.push(InputEvent::Cancelled);
        assert!(!input.held(Key::Shift) && !input.button_held(PointerButton::Primary));
        assert!(!input.released(Key::Shift) && !input.button_released(PointerButton::Primary));
        assert_eq!(input.events(), [InputEvent::Cancelled]);
    }

    #[test]
    fn moves_in_a_row_are_one_event() {
        let mut input = Input::new();
        let moved = |x| InputEvent::PointerMoved(mouse(x, PointerButton::Primary));
        let pressed = InputEvent::PointerPressed(mouse(2.0, PointerButton::Primary));
        for event in [moved(1.0), moved(2.0), pressed, moved(3.0), moved(4.0)] {
            input.push(event);
        }
        assert_eq!(input.events(), [moved(2.0), pressed, moved(4.0)]);
        assert_eq!(input.pointer().map(|at| at.x), Some(4.0));
    }

    #[test]
    fn fingers_are_told_apart_and_hold_the_primary_button() {
        let mut input = Input::new();
        input.push(InputEvent::PointerPressed(touch(1.0, 3)));
        input.push(InputEvent::PointerPressed(touch(2.0, 5)));
        input.push(InputEvent::PointerMoved(touch(9.0, 5)));
        input.push(InputEvent::PointerMoved(touch(9.0, 8)));
        input.push(InputEvent::PointerReleased(touch(1.0, 3)));
        assert_eq!(
            input.touches(),
            [Touch {
                id: 5,
                position: Vec2d { x: 9.0, y: 0.0 }
            }]
        );
        assert!(input.button_held(PointerButton::Primary) && !input.button_held(PointerButton::Secondary));
    }

    #[test]
    fn a_trackpad_scrolls_parts_of_a_notch() {
        let mut input = Input::new();
        input.scrolled(Vec2d { x: 0.0, y: -30.0 }, ScrollDeltaKind::Pixel);
        input.scrolled(Vec2d { x: 0.0, y: 2.0 }, ScrollDeltaKind::Line);
        assert_eq!(input.scroll().y, 1.5);
        input.next_tick();
        assert_eq!(input.scroll().y, 0.0);
    }

    /// Any order of events, sensible or not, leaves a state that follows from the events it let through.
    #[test]
    fn what_is_held_always_follows_from_the_events() {
        const KEYS: [Key; 6] = [
            Key::Char('a'),
            Key::Char('1'),
            Key::Char('!'),
            Key::Left,
            Key::Shift,
            Key::Super,
        ];
        const BUTTONS: [PointerButton; 2] = [PointerButton::Primary, PointerButton::Secondary];
        for seed in 1..=64_u64 {
            let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
            let mut below = |limit: usize| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                (state % limit as u64) as usize
            };
            let mut input = Input::new();
            // What a game that only reads the events believes.
            let (mut keys, mut buttons, mut fingers) = (Vec::new(), Vec::new(), Vec::new());
            for step in 0..400 {
                let place = below(100) as f32;
                let info = if below(2) == 0 {
                    mouse(place, BUTTONS[below(2)])
                } else {
                    touch(place, below(3) as u64)
                };
                match below(9) {
                    0 | 1 => input.key(KEYS[below(KEYS.len())], &KeyAction::Pressed),
                    2 | 3 => input.key(KEYS[below(KEYS.len())], &KeyAction::Released),
                    4 => input.push(InputEvent::PointerPressed(info)),
                    5 => input.push(InputEvent::PointerMoved(info)),
                    6 => input.push(InputEvent::PointerReleased(info)),
                    7 if below(4) == 0 => input.push(InputEvent::Cancelled),
                    _ => {
                        for event in input.events() {
                            match *event {
                                InputEvent::KeyPressed(key) => {
                                    assert!(!keys.contains(&key), "seed {seed}, step {step}: {key:?} twice");
                                    keys.push(key);
                                }
                                InputEvent::KeyReleased(key) => {
                                    assert!(remove(&mut keys, |held| *held == key), "seed {seed}, step {step}");
                                }
                                InputEvent::PointerPressed(info) => match info.source {
                                    PointerSource::Mouse => buttons.push(info.button),
                                    PointerSource::Touch => fingers.push(info.id),
                                },
                                InputEvent::PointerReleased(info) => {
                                    let known = match info.source {
                                        PointerSource::Mouse => remove(&mut buttons, |held| *held == info.button),
                                        PointerSource::Touch => remove(&mut fingers, |id| *id == info.id),
                                    };
                                    assert!(known, "seed {seed}, step {step}: {info:?} was not down");
                                }
                                InputEvent::PointerMoved(_) => {}
                                InputEvent::Cancelled => {
                                    keys.clear();
                                    buttons.clear();
                                    fingers.clear();
                                }
                                #[cfg(feature = "gamepad")]
                                _ => {}
                            }
                        }
                        input.next_tick();
                        assert_eq!(input.keys, keys, "seed {seed}, step {step}");
                        assert_eq!(input.buttons, buttons, "seed {seed}, step {step}");
                        let touches: Vec<u64> = input.touches.iter().map(|touch| touch.id).collect();
                        assert_eq!(touches, fingers, "seed {seed}, step {step}");
                    }
                }
            }
        }
    }
}
