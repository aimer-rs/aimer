//! macOS and iOS: the motors of a gamepad, which Core Haptics drives.
//!
//! Like Game Controller it is loaded and called by name.

use std::ffi::{CStr, c_char, c_void};
use std::time::Duration;

use objc2::rc::{Allocated, Retained};
use objc2::runtime::{AnyClass, AnyObject, Bool};
use objc2::{msg_send, sel};
use objc2_foundation::{NSArray, NSError};

use crate::apple::{Object, load};

unsafe extern "C" {
    /// Of the system library, which every program has.
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
}

const CORE_HAPTICS: &CStr = c"/System/Library/Frameworks/CoreHaptics.framework/CoreHaptics";
const GAME_CONTROLLER: &CStr = c"/System/Library/Frameworks/GameController.framework/GameController";

/// A motor that fails this often in a row is left alone. Each attempt waits for the system.
const PATIENCE: u8 = 3;

/// From a dull thud to a crisp buzz.
const DULL: f32 = 0.1;
const CRISP: f32 = 0.9;

/// The value of a constant of a framework that is a string, or `None` on a system without it.
fn constant(framework: &CStr, name: &CStr) -> Option<Object> {
    let handle = load(framework);
    if handle.is_null() {
        return None;
    }
    // SAFETY: the handle is one of `dlopen` that is never closed, and the name ends in a zero.
    let place = unsafe { dlsym(handle, name.as_ptr()) }.cast::<*mut AnyObject>();
    if place.is_null() {
        return None;
    }
    // SAFETY: the constants asked for below are all of the type `NSString *const`, and live as long as the program.
    unsafe { Retained::retain(*place) }
}

/// What a motor plays, by the names of Core Haptics.
struct Words {
    pattern: &'static AnyClass,
    event: &'static AnyClass,
    parameter: &'static AnyClass,
    continuous: Object,
    intensity: Object,
    sharpness: Object,
}

// SAFETY (all `unsafe` blocks below): the messages are those of `CHHapticEngine`, `CHHapticPattern`, `CHHapticEvent`,
// `CHHapticEventParameter`, `CHHapticPatternPlayer` and `GCDeviceHaptics`, with the types that the headers of the
// frameworks give them. They are sent on the one thread that `Gamepads` stays on.
impl Words {
    fn new() -> Option<Self> {
        let constant = |name| constant(CORE_HAPTICS, name);
        Some(Self {
            // First, because it loads the framework.
            continuous: constant(c"CHHapticEventTypeHapticContinuous")?,
            intensity: constant(c"CHHapticEventParameterIDHapticIntensity")?,
            sharpness: constant(c"CHHapticEventParameterIDHapticSharpness")?,
            pattern: AnyClass::get(c"CHHapticPattern")?,
            event: AnyClass::get(c"CHHapticEvent")?,
            parameter: AnyClass::get(c"CHHapticEventParameter")?,
        })
    }

    fn parameter(&self, id: &Object, value: f32) -> Object {
        let new: Allocated<AnyObject> = unsafe { msg_send![self.parameter, alloc] };
        unsafe { msg_send![new, initWithParameterID: &**id, value: value] }
    }

    /// Shakes of some strength and sharpness, all at once and for `duration`.
    fn pattern(&self, shakes: &[(f32, f32)], duration: Duration) -> Option<Object> {
        let events: Vec<Object> = shakes
            .iter()
            .filter(|(strength, _)| *strength > 0.0)
            .map(|(strength, sharpness)| {
                let how = NSArray::from_retained_slice(&[
                    self.parameter(&self.intensity, *strength),
                    self.parameter(&self.sharpness, *sharpness),
                ]);
                let new: Allocated<AnyObject> = unsafe { msg_send![self.event, alloc] };
                unsafe {
                    msg_send![
                        new,
                        initWithEventType: &*self.continuous,
                        parameters: &*how,
                        relativeTime: 0.0_f64,
                        duration: duration.as_secs_f64(),
                    ]
                }
            })
            .collect();
        if events.is_empty() {
            return None;
        }
        let events = NSArray::from_retained_slice(&events);
        let nothing = NSArray::<AnyObject>::new();
        let new: Allocated<AnyObject> = unsafe { msg_send![self.pattern, alloc] };
        let pattern: Result<Object, Retained<NSError>> =
            unsafe { msg_send![new, initWithEvents: &*events, parameters: &*nothing, error: _] };
        pattern.ok()
    }
}

/// Which of the two strengths of a rumble an engine plays.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Plays {
    Strong,
    Weak,
    /// A gamepad that does not tell its sides apart.
    Both,
}

impl Plays {
    fn shakes(self, [strong, weak]: [f32; 2]) -> [(f32, f32); 2] {
        match self {
            Plays::Strong => [(strong, DULL), (0.0, CRISP)],
            Plays::Weak => [(0.0, DULL), (weak, CRISP)],
            Plays::Both => [(strong, DULL), (weak, CRISP)],
        }
    }
}

struct Motor {
    engine: Object,
    plays: Plays,
    player: Option<Object>,
    failures: u8,
}

/// The motors of one gamepad.
pub(crate) struct Motors {
    words: Words,
    motors: Vec<Motor>,
}

impl Motors {
    /// `None` when `controller` has none, or when the system is older than they are.
    pub(crate) fn of(controller: &Object) -> Option<Self> {
        let known: bool = unsafe { msg_send![&**controller, respondsToSelector: sel!(haptics)] };
        if !known {
            return None;
        }
        let haptics: Option<Object> = unsafe { msg_send![&**controller, haptics] };
        let haptics = haptics?;
        // Before the engines, which are of the framework this loads.
        let words = Words::new()?;
        let places: Object = unsafe { msg_send![&*haptics, supportedLocalities] };
        let place = |name| constant(GAME_CONTROLLER, name);
        let has = |place: &Object| -> bool { unsafe { msg_send![&*places, containsObject: &**place] } };
        let engine = |place: &Object, plays| {
            let engine: Option<Object> = unsafe { msg_send![&*haptics, createEngineWithLocality: &**place] };
            let engine = engine?;
            // It sleeps while nothing shakes, and has no part in the sound of the app.
            let _: () = unsafe { msg_send![&*engine, setPlaysHapticsOnly: Bool::YES] };
            let _: () = unsafe { msg_send![&*engine, setAutoShutdownEnabled: Bool::YES] };
            Some(Motor {
                engine,
                plays,
                player: None,
                failures: 0,
            })
        };
        // In every gamepad with two, the heavy one is on the left.
        let sides = (place(c"GCHapticsLocalityLeftHandle"), place(c"GCHapticsLocalityRightHandle"));
        let motors: Vec<Motor> = match sides {
            (Some(left), Some(right)) if has(&left) && has(&right) => {
                [engine(&left, Plays::Strong), engine(&right, Plays::Weak)]
                    .into_iter()
                    .flatten()
                    .collect()
            }
            _ => engine(&place(c"GCHapticsLocalityDefault")?, Plays::Both).into_iter().collect(),
        };
        (!motors.is_empty()).then_some(Self { words, motors })
    }

    /// Shakes for `duration`, in place of what it did before.
    pub(crate) fn rumble(&mut self, strength: [f32; 2], duration: Duration) {
        for motor in &mut self.motors {
            motor.stop();
            if motor.failures < PATIENCE
                && !duration.is_zero()
                && let Some(pattern) = self.words.pattern(&motor.plays.shakes(strength), duration)
            {
                motor.play(&pattern);
            }
        }
    }
}

impl Motor {
    fn play(&mut self, pattern: &Object) {
        self.player = self.start(pattern).or_else(|| {
            // It does not run yet, or the system stopped it while the app was in the background.
            let started: Result<(), Retained<NSError>> =
                unsafe { msg_send![&*self.engine, startAndReturnError: _] };
            started.ok().and_then(|()| self.start(pattern))
        });
        self.failures = if self.player.is_some() { 0 } else { self.failures + 1 };
    }

    fn start(&self, pattern: &Object) -> Option<Object> {
        let player: Result<Object, Retained<NSError>> =
            unsafe { msg_send![&*self.engine, createPlayerWithPattern: &**pattern, error: _] };
        let player = player.ok()?;
        let started: Result<(), Retained<NSError>> =
            unsafe { msg_send![&*player, startAtTime: 0.0_f64, error: _] };
        started.ok().map(|()| player)
    }

    fn stop(&mut self) {
        if let Some(player) = self.player.take() {
            // It fails when the engine stopped before, which is as good.
            let _: Result<(), Retained<NSError>> = unsafe { msg_send![&*player, stopAtTime: 0.0_f64, error: _] };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn long(pattern: &Object) -> f64 {
        unsafe { msg_send![&**pattern, duration] }
    }

    #[test]
    fn the_system_takes_the_patterns() {
        let words = Words::new().expect("the framework is part of the system");
        for plays in [Plays::Strong, Plays::Weak, Plays::Both] {
            let shakes = plays.shakes([0.8, 0.3]);
            let pattern = words.pattern(&shakes, Duration::from_millis(250));
            assert_eq!(pattern.as_ref().map(long), Some(0.25), "{plays:?}");
        }
        let nothing = Plays::Weak.shakes([1.0, 0.0]);
        assert!(words.pattern(&nothing, Duration::from_millis(250)).is_none(), "a motor that is not meant is still");
    }

    #[test]
    fn the_places_of_the_motors_have_names() {
        for name in [
            c"GCHapticsLocalityDefault",
            c"GCHapticsLocalityLeftHandle",
            c"GCHapticsLocalityRightHandle",
        ] {
            assert!(constant(GAME_CONTROLLER, name).is_some(), "{name:?}");
        }
    }

    #[test]
    fn the_names_that_are_sent_exist() {
        // The compiler cannot tell, and no test has the gamepad that would.
        Words::new().expect("the framework is part of the system");
        let engine = AnyClass::get(c"CHHapticEngine").expect("a class of the framework");
        for selector in [
            sel!(createPlayerWithPattern:error:),
            sel!(startAndReturnError:),
            sel!(setPlaysHapticsOnly:),
            sel!(setAutoShutdownEnabled:),
        ] {
            assert!(engine.responds_to(selector), "{selector:?}");
        }
        load(GAME_CONTROLLER);
        let haptics = AnyClass::get(c"GCDeviceHaptics").expect("a class of the framework");
        for selector in [sel!(supportedLocalities), sel!(createEngineWithLocality:)] {
            assert!(haptics.responds_to(selector), "{selector:?}");
        }
    }
}
