//! What XInput tells about a gamepad, and what it means.

use crate::{Gamepad, GamepadButton, GamepadId, Side};

/// The fields of an `XINPUT_GAMEPAD`. Up is positive.
#[derive(Clone, Copy, Default)]
pub(crate) struct Report {
    pub buttons: u16,
    pub triggers: [u8; 2],
    pub sticks: [[i16; 2]; 2],
}

const BUTTONS: [(u16, GamepadButton); 14] = [
    (0x0001, GamepadButton::Up),
    (0x0002, GamepadButton::Down),
    (0x0004, GamepadButton::Left),
    (0x0008, GamepadButton::Right),
    (0x0010, GamepadButton::Start),
    (0x0020, GamepadButton::Select),
    (0x0040, GamepadButton::LeftStick),
    (0x0080, GamepadButton::RightStick),
    (0x0100, GamepadButton::LeftShoulder),
    (0x0200, GamepadButton::RightShoulder),
    (0x1000, GamepadButton::South),
    (0x2000, GamepadButton::East),
    (0x4000, GamepadButton::West),
    (0x8000, GamepadButton::North),
];

pub(crate) fn read(id: GamepadId, report: &Report) -> Gamepad {
    let mut pad = Gamepad::new(id);
    for (bit, button) in BUTTONS {
        pad = pad.press_if(button, report.buttons & bit != 0);
    }
    for side in [Side::Left, Side::Right] {
        let [x, y] = report.sticks[side as usize].map(|value| f32::from(value) / 32767.0);
        pad = pad
            .move_stick(side, x, -y)
            .pull_trigger(side, f32::from(report.triggers[side as usize]) / 255.0);
    }
    pad
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_report_is_understood() {
        let pad = read(
            GamepadId(3),
            &Report {
                buttons: 0x1000 | 0x0001,
                triggers: [0, 255],
                sticks: [[0, 32767], [i16::MIN, 0]],
            },
        );
        let expected = Gamepad::new(GamepadId(3))
            .press(GamepadButton::South)
            .press(GamepadButton::Up)
            .pull_trigger(Side::Right, 1.0)
            .move_stick(Side::Left, 0.0, -1.0)
            .move_stick(Side::Right, -1.0, 0.0);
        assert_eq!(pad, expected);
    }

    #[test]
    fn every_bit_is_another_button() {
        let mut held: Vec<_> = BUTTONS.iter().map(|(_, button)| *button as u32).collect();
        held.sort_unstable();
        held.dedup();
        assert_eq!(held.len(), BUTTONS.len());
    }
}
