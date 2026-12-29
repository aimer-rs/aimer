//! What the Linux kernel tells about a gamepad, and what it means.
//!
//! The codes are those of `linux/input-event-codes.h`. Which of them a gamepad uses depends on its driver:
//! `Documentation/input/gamepad.rst` says how it should be, and here is also how it is.

use crate::{Gamepad, GamepadButton, GamepadId, Side};

/// `BTN_SOUTH`, which every gamepad has and nothing else.
pub(crate) const BTN_GAMEPAD: u16 = 0x130;
/// One more than the highest code of a key.
pub(crate) const KEY_COUNT: usize = 0x300;

pub(crate) mod axis {
    pub const X: u16 = 0;
    pub const Y: u16 = 1;
    pub const Z: u16 = 2;
    pub const RX: u16 = 3;
    pub const RY: u16 = 4;
    pub const RZ: u16 = 5;
    pub const GAS: u16 = 9;
    pub const BRAKE: u16 = 10;
    pub const HAT_X: u16 = 16;
    pub const HAT_Y: u16 = 17;
    /// One more than the highest that is used here.
    pub const COUNT: usize = 18;
}

const BUTTONS: [(u16, GamepadButton); 16] = [
    (0x130, GamepadButton::South),
    (0x131, GamepadButton::East),
    (0x133, GamepadButton::North),
    (0x134, GamepadButton::West),
    (0x136, GamepadButton::LeftShoulder),
    (0x137, GamepadButton::RightShoulder),
    (0x138, GamepadButton::LeftTrigger),
    (0x139, GamepadButton::RightTrigger),
    (0x13a, GamepadButton::Select),
    (0x13b, GamepadButton::Start),
    (0x13d, GamepadButton::LeftStick),
    (0x13e, GamepadButton::RightStick),
    (0x220, GamepadButton::Up),
    (0x221, GamepadButton::Down),
    (0x222, GamepadButton::Left),
    (0x223, GamepadButton::Right),
];

/// Where a gamepad has its second stick and its triggers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Layout {
    pub right_stick: [u16; 2],
    /// `None` when they are only buttons.
    pub triggers: Option<[u16; 2]>,
    /// The driver of Xbox pads calls the button at the left `BTN_X`, which is the code of the one at the top.
    pub xbox: bool,
}

impl Layout {
    /// `has` tells whether the gamepad has an axis.
    pub(crate) fn new(has: impl Fn(u16) -> bool, vendor: u16, name: &str) -> Self {
        let turned = has(axis::RX) && has(axis::RY);
        let name = name.to_ascii_lowercase();
        Self {
            right_stick: if turned { [axis::RX, axis::RY] } else { [axis::Z, axis::RZ] },
            triggers: if has(axis::GAS) && has(axis::BRAKE) {
                Some([axis::BRAKE, axis::GAS])
            } else if turned && has(axis::Z) && has(axis::RZ) {
                Some([axis::Z, axis::RZ])
            } else {
                None
            },
            xbox: vendor == 0x045e || name.contains("xbox") || name.contains("x-box"),
        }
    }

    /// Every axis that is read.
    pub(crate) fn axes(&self) -> impl Iterator<Item = u16> + use<> {
        [axis::X, axis::Y, axis::HAT_X, axis::HAT_Y]
            .into_iter()
            .chain(self.right_stick)
            .chain(self.triggers.into_iter().flatten())
    }

    /// `key` tells whether a button is down, and `axis` where an axis is between its ends, from `0.0` to `1.0`.
    pub(crate) fn read(&self, id: GamepadId, key: impl Fn(u16) -> bool, axis: impl Fn(u16) -> Option<f32>) -> Gamepad {
        let mut pad = Gamepad::new(id);
        for (code, button) in BUTTONS {
            let button = match button {
                GamepadButton::North if self.xbox => GamepadButton::West,
                GamepadButton::West if self.xbox => GamepadButton::North,
                button => button,
            };
            pad = pad.press_if(button, key(code));
        }
        let middle = |code| axis(code).map_or(0.0, |at| at * 2.0 - 1.0);
        let (across, along) = (middle(axis::HAT_X), middle(axis::HAT_Y));
        pad = pad
            .press_if(GamepadButton::Left, across < -0.5)
            .press_if(GamepadButton::Right, across > 0.5)
            .press_if(GamepadButton::Up, along < -0.5)
            .press_if(GamepadButton::Down, along > 0.5)
            .move_stick(Side::Left, middle(axis::X), middle(axis::Y))
            .move_stick(Side::Right, middle(self.right_stick[0]), middle(self.right_stick[1]));
        for (side, button) in [
            (Side::Left, GamepadButton::LeftTrigger),
            (Side::Right, GamepadButton::RightTrigger),
        ] {
            let pulled = match self.triggers {
                Some(triggers) => axis(triggers[side as usize]).unwrap_or(0.0),
                None => f32::from(pad.held(button)),
            };
            pad = pad.pull_trigger(side, pulled);
        }
        pad
    }
}

/// Where `value` is between the ends of an axis.
pub(crate) fn between(value: i32, minimum: i32, maximum: i32) -> Option<f32> {
    let (value, minimum, maximum) = (f64::from(value), f64::from(minimum), f64::from(maximum));
    (maximum > minimum).then(|| ((value - minimum) / (maximum - minimum)).clamp(0.0, 1.0) as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout(axes: &[u16], vendor: u16, name: &str) -> Layout {
        Layout::new(|code| axes.contains(&code), vendor, name)
    }

    /// Everything in the middle but the triggers, and what is given.
    fn read(layout: Layout, keys: &[u16], axes: &[(u16, f32)]) -> Gamepad {
        let at = |code| {
            let given = axes.iter().find(|(axis, _)| *axis == code);
            let rests = layout.triggers.is_some_and(|triggers| triggers.contains(&code));
            Some(given.map_or(if rests { 0.0 } else { 0.5 }, |(_, at)| *at))
        };
        layout.read(GamepadId(1), |code| keys.contains(&code), at)
    }

    fn pad() -> Gamepad {
        Gamepad::new(GamepadId(1))
    }

    #[test]
    fn an_xbox_pad_on_a_cable() {
        let xbox = layout(&[0, 1, 2, 3, 4, 5, 16, 17], 0x045e, "Microsoft X-Box One pad");
        assert_eq!(xbox.triggers, Some([axis::Z, axis::RZ]));
        assert_eq!(read(xbox, &[], &[]), pad());
        // `BTN_X` is at the left on it.
        assert_eq!(read(xbox, &[0x133], &[]), pad().press(GamepadButton::West));
        let used = read(xbox, &[], &[(axis::RZ, 1.0), (axis::RX, 1.0), (axis::HAT_Y, 0.0)]);
        let expected = pad()
            .pull_trigger(Side::Right, 1.0)
            .move_stick(Side::Right, 1.0, 0.0)
            .press(GamepadButton::Up);
        assert_eq!(used, expected);
    }

    #[test]
    fn an_xbox_pad_on_bluetooth() {
        let xbox = layout(&[0, 1, 2, 5, 9, 10, 16, 17], 0x045e, "Xbox Wireless Controller");
        assert_eq!(xbox.right_stick, [axis::Z, axis::RZ]);
        let used = read(xbox, &[], &[(axis::BRAKE, 1.0), (axis::RZ, 1.0)]);
        assert_eq!(used, pad().pull_trigger(Side::Left, 1.0).move_stick(Side::Right, 0.0, 1.0));
    }

    #[test]
    fn a_playstation_pad_says_where_its_buttons_are() {
        let sony = layout(&[0, 1, 2, 3, 4, 5, 16, 17], 0x054c, "DualSense Wireless Controller");
        assert_eq!(read(sony, &[0x133], &[]), pad().press(GamepadButton::North));
        // The trigger is a button as well, and that is no second one.
        let pulled = read(sony, &[0x139], &[(axis::RZ, 1.0)]);
        assert_eq!(pulled, pad().pull_trigger(Side::Right, 1.0));
    }

    #[test]
    fn a_pad_whose_triggers_are_only_buttons() {
        let nintendo = layout(&[0, 1, 3, 4, 16, 17], 0x057e, "Nintendo Switch Pro Controller");
        assert_eq!(nintendo.triggers, None);
        assert_eq!(read(nintendo, &[0x138], &[]), pad().pull_trigger(Side::Left, 1.0));
    }

    #[test]
    fn an_axis_without_a_way_is_none() {
        assert_eq!(between(0, -32768, 32767).map(|at| (at * 100.0).round()), Some(50.0));
        assert_eq!(between(999, 0, 255), Some(1.0));
        assert_eq!(between(3, 7, 7), None);
        assert_eq!(between(i32::MAX, i32::MIN, i32::MAX), Some(1.0));
    }
}
