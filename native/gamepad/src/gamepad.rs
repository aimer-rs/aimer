use aimer_attribute::position::Vec2d;

/// How far a stick moves before it counts, as a part of its way. Hardly one rests in its exact middle.
const REST: f32 = 0.15;
/// From where on a stick counts as all the way out, which worn ones do not reach.
const FULL: f32 = 0.95;
/// From where on a trigger counts as a pressed button, and from where on, going back, as let go. One value for
/// both would make a finger that trembles there press again and again.
const PULLED: f32 = 0.5;
const LET_GO: f32 = 0.35;

/// Tells a gamepad from the others for as long as it is connected.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct GamepadId(pub u32);

/// Which of the two sticks or triggers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Side {
    Left,
    Right,
}

/// A button of a gamepad, by its place and not by what is printed on it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum GamepadButton {
    /// The lowest of the four at the right: A on an Xbox pad, the cross on a PlayStation one.
    South,
    /// B, or the circle.
    East,
    /// X, or the square.
    West,
    /// Y, or the triangle.
    North,
    /// The upper one at the front.
    LeftShoulder,
    RightShoulder,
    /// The lower one at the front, once it is pulled halfway. [`Gamepad::trigger`] tells how far.
    LeftTrigger,
    RightTrigger,
    /// A press on the stick itself.
    LeftStick,
    RightStick,
    /// The small one at the left of the middle: View, Share or minus.
    Select,
    /// The small one at the right of the middle: Menu, Options or plus.
    Start,
    /// The cross of four directions.
    Up,
    Down,
    Left,
    Right,
}

impl GamepadButton {
    /// Every button.
    pub const ALL: [Self; 16] = [
        Self::South,
        Self::East,
        Self::West,
        Self::North,
        Self::LeftShoulder,
        Self::RightShoulder,
        Self::LeftTrigger,
        Self::RightTrigger,
        Self::LeftStick,
        Self::RightStick,
        Self::Select,
        Self::Start,
        Self::Up,
        Self::Down,
        Self::Left,
        Self::Right,
    ];

    #[inline]
    const fn bit(self) -> u32 {
        1 << self as u32
    }
}

/// What is held on a gamepad at one moment.
///
/// [`Gamepads::poll`](crate::Gamepads::poll) makes them. A test of a game makes its own:
///
/// ```
/// use aimer_gamepad::{Gamepad, GamepadButton, GamepadId, Side};
///
/// let pad = Gamepad::new(GamepadId(1))
///     .press(GamepadButton::South)
///     .move_stick(Side::Left, 1.0, 0.0);
/// assert!(pad.held(GamepadButton::South));
/// assert_eq!(pad.stick(Side::Left).x, 1.0);
/// ```
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gamepad {
    id: GamepadId,
    buttons: u32,
    sticks: [Vec2d; 2],
    triggers: [f32; 2],
}

impl Gamepad {
    /// A gamepad that nobody touches.
    #[inline]
    pub fn new(id: GamepadId) -> Self {
        Self {
            id,
            buttons: 0,
            sticks: [Vec2d::default(); 2],
            triggers: [0.0; 2],
        }
    }

    /// Which gamepad it is.
    #[inline]
    pub fn id(&self) -> GamepadId {
        self.id
    }

    /// Whether `button` is down.
    #[inline]
    pub fn held(&self, button: GamepadButton) -> bool {
        self.buttons & button.bit() != 0
    }

    /// Where a stick is: from `-1.0`, left and up, to `1.0`, right and down. It is never farther than `1.0` from
    /// the middle, and exactly zero when nobody touches it.
    #[inline]
    pub fn stick(&self, side: Side) -> Vec2d {
        self.sticks[side as usize]
    }

    /// How far a trigger is pulled, from `0.0` to `1.0`.
    #[inline]
    pub fn trigger(&self, side: Side) -> f32 {
        self.triggers[side as usize]
    }

    /// Whether anything on it is held, moved or pulled.
    #[inline]
    pub fn is_touched(&self) -> bool {
        self.buttons != 0 || self.sticks != [Vec2d::default(); 2]
    }

    /// The same with `button` down.
    #[inline]
    #[must_use]
    pub fn press(mut self, button: GamepadButton) -> Self {
        self.buttons |= button.bit();
        self
    }

    /// The same with a stick where the hardware says it is, from `-1.0` to `1.0` to the right and down.
    ///
    /// The first part of the way is taken as rest, and the rest of it stretched, so that a stick can still be
    /// anywhere between.
    #[must_use]
    pub fn move_stick(mut self, side: Side, x: f32, y: f32) -> Self {
        let length = x.hypot(y);
        // Not a number is neither, and stays at rest.
        self.sticks[side as usize] = if length > REST {
            let far = ((length - REST) / (FULL - REST)).min(1.0) / length;
            Vec2d { x: x * far, y: y * far }
        } else {
            Vec2d::default()
        };
        self
    }

    /// The same with a trigger pulled, from `0.0` to `1.0`. From the middle on it is a button that is down.
    #[must_use]
    pub fn pull_trigger(mut self, side: Side, pulled: f32) -> Self {
        let pulled = if pulled.is_nan() { 0.0 } else { pulled.clamp(0.0, 1.0) };
        self.triggers[side as usize] = pulled;
        if pulled >= PULLED { self.press(Self::button(side)) } else { self }
    }

    fn button(side: Side) -> GamepadButton {
        match side {
            Side::Left => GamepadButton::LeftTrigger,
            Side::Right => GamepadButton::RightTrigger,
        }
    }

    /// Presses `button` if it is `held`, which is how a system tells it.
    #[cfg_attr(target_os = "android", allow(dead_code))]
    #[inline]
    pub(crate) fn press_if(self, button: GamepadButton, held: bool) -> Self {
        if held { self.press(button) } else { self }
    }

    /// Keeps a trigger down that has not gone back far enough since `before`.
    pub(crate) fn settle(&mut self, before: &Self) {
        for side in [Side::Left, Side::Right] {
            if before.held(Self::button(side)) && self.trigger(side) > LET_GO {
                *self = self.press(Self::button(side));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pad() -> Gamepad {
        Gamepad::new(GamepadId(1))
    }

    #[test]
    fn every_button_is_its_own() {
        for button in GamepadButton::ALL {
            let pad = pad().press(button);
            let held: Vec<_> = GamepadButton::ALL.into_iter().filter(|other| pad.held(*other)).collect();
            assert_eq!(held, [button]);
        }
    }

    #[test]
    fn a_stick_at_rest_is_zero_and_one_all_the_way_out_is_one() {
        let at = |x, y| pad().move_stick(Side::Left, x, y).stick(Side::Left);
        assert_eq!(at(0.1, -0.1), Vec2d::default());
        assert_eq!(at(f32::NAN, 1.0), Vec2d::default());
        assert_eq!(at(0.96, 0.0), Vec2d { x: 1.0, y: 0.0 });
        assert!((at(0.0, -0.55).y + 0.5).abs() < 1e-5, "the way between is even");
        // A square hole lets a stick go farther into its corners.
        let corner = at(1.0, 1.0);
        assert!((corner.x.hypot(corner.y) - 1.0).abs() < 1e-5);
        assert_eq!(corner.x, corner.y);
    }

    #[test]
    fn a_stick_moves_only_itself() {
        let pad = pad().move_stick(Side::Right, 1.0, 0.0);
        assert_eq!(pad.stick(Side::Left), Vec2d::default());
        assert!(pad.is_touched() && !super::tests::pad().is_touched());
    }

    #[test]
    fn a_trembling_trigger_is_pressed_once() {
        let mut before = pad();
        let mut presses = 0;
        for pulled in [0.2, 0.49, 0.51, 0.49, 0.52, 0.4, 0.6, 0.3, 0.45, 0.5] {
            let mut now = pad().pull_trigger(Side::Right, pulled);
            now.settle(&before);
            let button = GamepadButton::RightTrigger;
            presses += usize::from(now.held(button) && !before.held(button));
            assert!(!now.held(GamepadButton::LeftTrigger));
            before = now;
        }
        assert_eq!(presses, 2, "it was let go once, at 0.3");
    }

    #[test]
    fn a_trigger_stays_within_its_way() {
        let pulled = |value| pad().pull_trigger(Side::Left, value).trigger(Side::Left);
        assert_eq!([pulled(-1.0), pulled(7.0), pulled(f32::NAN)], [0.0, 1.0, 0.0]);
    }
}
