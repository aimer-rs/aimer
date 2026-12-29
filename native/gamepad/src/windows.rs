//! Windows: XInput, for four gamepads at most.

use std::time::{Duration, Instant};

use windows::Win32::UI::Input::XboxController::{XINPUT_STATE, XINPUT_VIBRATION, XInputGetState, XInputSetState};

use crate::xinput::{Report, read};
use crate::{Gamepad, GamepadId};

/// Asking for a gamepad that is not there takes the system far longer than for one that is.
const SEARCH: Duration = Duration::from_secs(1);

pub(crate) struct Backend {
    /// The number of the gamepad in each place.
    places: [Option<GamepadId>; 4],
    next: u32,
    searched: Option<Instant>,
}

impl Backend {
    pub(crate) fn new() -> Self {
        Self {
            places: [None; 4],
            next: 1,
            searched: None,
        }
    }

    pub(crate) fn poll(&mut self, found: &mut Vec<Gamepad>) {
        let search = self.searched.is_none_or(|at| at.elapsed() >= SEARCH);
        if search {
            self.searched = Some(Instant::now());
        }
        for (index, place) in self.places.iter_mut().enumerate() {
            if place.is_none() && !search {
                continue;
            }
            let mut state = XINPUT_STATE::default();
            // SAFETY: the index is below four, and `state` lives through the call.
            if unsafe { XInputGetState(index as u32, &mut state) } != 0 {
                *place = None;
                continue;
            }
            let id = *place.get_or_insert_with(|| {
                self.next += 1;
                GamepadId(self.next - 1)
            });
            let pad = state.Gamepad;
            found.push(read(
                id,
                &Report {
                    buttons: pad.wButtons.0,
                    triggers: [pad.bLeftTrigger, pad.bRightTrigger],
                    sticks: [[pad.sThumbLX, pad.sThumbLY], [pad.sThumbRX, pad.sThumbRY]],
                },
            ));
        }
        found.sort_unstable_by_key(|pad| pad.id().0);
    }

    /// XInput knows no end, so the one who counts the time has to come back with a strength of zero.
    pub(crate) fn rumble(&mut self, id: GamepadId, strength: [f32; 2], _duration: Duration) {
        let Some(index) = self.places.iter().position(|place| *place == Some(id)) else {
            return;
        };
        let [strong, weak] = strength.map(|part| (part * f32::from(u16::MAX)) as u16);
        let motors = XINPUT_VIBRATION {
            wLeftMotorSpeed: strong,
            wRightMotorSpeed: weak,
        };
        // SAFETY: the index is below four, and `motors` lives through the call. It fails when the gamepad was
        // unplugged, which the next look finds out.
        unsafe { XInputSetState(index as u32, &motors) };
    }
}
