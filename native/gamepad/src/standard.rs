//! The standard layout of the web's Gamepad API: which button has which number.

use crate::{Gamepad, GamepadButton, GamepadId, Side};

/// By number. The two that are `None` are the triggers, which tell how far they are pulled.
const BUTTONS: [Option<GamepadButton>; 16] = [
    Some(GamepadButton::South),
    Some(GamepadButton::East),
    Some(GamepadButton::West),
    Some(GamepadButton::North),
    Some(GamepadButton::LeftShoulder),
    Some(GamepadButton::RightShoulder),
    None,
    None,
    Some(GamepadButton::Select),
    Some(GamepadButton::Start),
    Some(GamepadButton::LeftStick),
    Some(GamepadButton::RightStick),
    Some(GamepadButton::Up),
    Some(GamepadButton::Down),
    Some(GamepadButton::Left),
    Some(GamepadButton::Right),
];

/// `value` tells how far a button is pressed, and `axis` where an axis is, down being positive. Both give zero
/// for a number the gamepad does not have.
pub(crate) fn read(id: GamepadId, value: impl Fn(u32) -> f32, axis: impl Fn(u32) -> f32) -> Gamepad {
    let mut pad = Gamepad::new(id);
    for (index, button) in (0..).zip(BUTTONS) {
        if let Some(button) = button {
            pad = pad.press_if(button, value(index) > 0.5);
        }
    }
    pad.pull_trigger(Side::Left, value(6))
        .pull_trigger(Side::Right, value(7))
        .move_stick(Side::Left, axis(0), axis(1))
        .move_stick(Side::Right, axis(2), axis(3))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_standard_gamepad_is_understood() {
        let pad = read(
            GamepadId(1),
            |button| match button {
                0 | 15 => 1.0,
                7 => 0.4,
                _ => 0.0,
            },
            |axis| if axis == 3 { 1.0 } else { 0.0 },
        );
        let expected = Gamepad::new(GamepadId(1))
            .press(GamepadButton::South)
            .press(GamepadButton::Right)
            .pull_trigger(Side::Right, 0.4)
            .move_stick(Side::Right, 0.0, 1.0);
        assert_eq!(pad, expected);
    }
}
