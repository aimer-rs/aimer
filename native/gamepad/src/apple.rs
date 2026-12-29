//! macOS and iOS: the Game Controller framework.
//!
//! The framework is called by name, because its bindings would be one more dependency for a handful of
//! properties. The elements of a controller are the same objects for as long as it is connected and change
//! their values, so they are looked up once.

use std::ffi::{CStr, c_char, c_int, c_void};
use std::time::Duration;

use objc2::rc::Retained;
use objc2::msg_send;
use objc2::runtime::{AnyClass, AnyObject};
use objc2_foundation::NSArray;

use crate::apple_haptics::Motors;
use crate::{Gamepad, GamepadButton, GamepadId, Side};

pub(crate) type Object = Retained<AnyObject>;

unsafe extern "C" {
    /// Of the system library, which every program has.
    fn dlopen(path: *const c_char, mode: c_int) -> *mut c_void;
}

/// The class of the controllers, or `None` on a system without the framework.
///
/// The framework is loaded here and not linked. An app is a static library that Xcode links, and a framework that
/// nothing but `#[link]` asks for is lost on the way when the project does not name it.
fn controllers() -> Option<&'static AnyClass> {
    const NAME: &CStr = c"GCController";
    AnyClass::get(NAME).or_else(|| {
        load(c"/System/Library/Frameworks/GameController.framework/GameController");
        AnyClass::get(NAME)
    })
}

/// Loads a framework of the system and returns a handle to it, or null.
pub(crate) fn load(path: &CStr) -> *mut c_void {
    const LAZY: c_int = 1;
    // SAFETY: the path ends in a zero, and a framework of the system does nothing unsound when it is loaded.
    unsafe { dlopen(path.as_ptr(), LAZY) }
}

pub(crate) struct Backend {
    controllers: Option<&'static AnyClass>,
    known: Vec<Controller>,
    next: u32,
}

struct Controller {
    id: GamepadId,
    object: Object,
    buttons: Vec<(GamepadButton, Object)>,
    triggers: [Object; 2],
    /// Right and up are positive.
    sticks: [[Object; 2]; 2],
    /// Made for the first rumble, because they keep a wireless gamepad awake. `Some(None)` when it has none.
    motors: Option<Option<Motors>>,
}

// SAFETY (all `unsafe` blocks below): the properties are those of `GCController`, `GCExtendedGamepad` and its
// elements, with the types that the headers of the framework give them. They are read on the one thread that
// `Gamepads` stays on.
impl Backend {
    pub(crate) fn new() -> Self {
        Self {
            controllers: controllers(),
            known: Vec::new(),
            next: 1,
        }
    }

    pub(crate) fn poll(&mut self, found: &mut Vec<Gamepad>) {
        let Some(controllers) = self.controllers else { return };
        let connected: Retained<NSArray<AnyObject>> = unsafe { msg_send![controllers, controllers] };
        self.meet(&connected);
        found.extend(self.known.iter().map(Controller::read));
    }

    pub(crate) fn rumble(&mut self, id: GamepadId, strength: [f32; 2], duration: Duration) {
        let Some(controller) = self.known.iter_mut().find(|known| known.id == id) else {
            return;
        };
        let object = &controller.object;
        if let Some(motors) = controller.motors.get_or_insert_with(|| Motors::of(object)) {
            motors.rumble(strength, duration);
        }
    }

    /// Forgets who left and takes in who came.
    fn meet(&mut self, connected: &NSArray<AnyObject>) {
        let same = |known: &Controller, object: &AnyObject| std::ptr::eq(&*known.object, object);
        self.known
            .retain(|known| (0..connected.count()).any(|index| same(known, &connected.objectAtIndex(index))));
        for index in 0..connected.count() {
            let object = connected.objectAtIndex(index);
            if self.known.iter().any(|known| same(known, &object)) {
                continue;
            }
            // A remote control is a controller too, but no gamepad.
            if let Some(controller) = Controller::new(GamepadId(self.next), object) {
                self.known.push(controller);
                self.next += 1;
            }
        }
    }
}

impl Controller {
    fn new(id: GamepadId, object: Object) -> Option<Self> {
        let pad: Option<Object> = unsafe { msg_send![&*object, extendedGamepad] };
        let pad = pad?;
        macro_rules! element {
            ($of:expr, $name:ident) => {{
                let element: Option<Object> = unsafe { msg_send![&*$of, $name] };
                element
            }};
        }
        let cross = element!(pad, dpad)?;
        // Some gamepads have no buttons in their sticks, or no second one in the middle.
        let buttons = [
            (GamepadButton::South, element!(pad, buttonA)),
            (GamepadButton::East, element!(pad, buttonB)),
            (GamepadButton::West, element!(pad, buttonX)),
            (GamepadButton::North, element!(pad, buttonY)),
            (GamepadButton::LeftShoulder, element!(pad, leftShoulder)),
            (GamepadButton::RightShoulder, element!(pad, rightShoulder)),
            (GamepadButton::LeftStick, element!(pad, leftThumbstickButton)),
            (GamepadButton::RightStick, element!(pad, rightThumbstickButton)),
            (GamepadButton::Select, element!(pad, buttonOptions)),
            (GamepadButton::Start, element!(pad, buttonMenu)),
            (GamepadButton::Up, element!(cross, up)),
            (GamepadButton::Down, element!(cross, down)),
            (GamepadButton::Left, element!(cross, left)),
            (GamepadButton::Right, element!(cross, right)),
        ];
        let (left, right) = (element!(pad, leftThumbstick)?, element!(pad, rightThumbstick)?);
        Some(Self {
            id,
            buttons: buttons
                .into_iter()
                .filter_map(|(button, element)| Some((button, element?)))
                .collect(),
            triggers: [element!(pad, leftTrigger)?, element!(pad, rightTrigger)?],
            sticks: [
                [element!(left, xAxis)?, element!(left, yAxis)?],
                [element!(right, xAxis)?, element!(right, yAxis)?],
            ],
            object,
            motors: None,
        })
    }

    fn read(&self) -> Gamepad {
        let value = |element: &Object| -> f32 { unsafe { msg_send![&**element, value] } };
        let mut pad = Gamepad::new(self.id);
        for (button, element) in &self.buttons {
            pad = pad.press_if(*button, unsafe { msg_send![&**element, isPressed] });
        }
        for side in [Side::Left, Side::Right] {
            let [x, y] = &self.sticks[side as usize];
            pad = pad
                .move_stick(side, value(x), -value(y))
                .pull_trigger(side, value(&self.triggers[side as usize]));
        }
        pad
    }
}

#[cfg(test)]
mod tests {
    use objc2::sel;

    use super::*;

    /// A controller the framework makes in software. Its elements can be set.
    fn controller() -> Object {
        let class = controllers().expect("the framework is part of the system");
        unsafe { msg_send![class, controllerWithExtendedGamepad] }
    }

    fn element(controller: &Object, path: &[&CStr]) -> Object {
        let mut at: Object = unsafe { msg_send![&**controller, extendedGamepad] };
        for name in path {
            at = unsafe { msg_send![&*at, performSelector: objc2::runtime::Sel::register(name)] };
        }
        at
    }

    fn set(element: &Object, value: f32) {
        let settable: bool = unsafe { msg_send![&**element, respondsToSelector: sel!(setValue:)] };
        assert!(settable, "an element made in software can be set");
        let _: () = unsafe { msg_send![&**element, setValue: value] };
    }

    #[test]
    fn a_gamepad_without_motors_ignores_a_rumble() {
        let mut backend = Backend::new();
        backend.meet(&NSArray::from_retained_slice(&[controller()]));
        backend.rumble(GamepadId(1), [1.0, 1.0], Duration::from_millis(10));
        backend.rumble(GamepadId(1), [0.0, 0.0], Duration::ZERO);
        assert!(matches!(backend.known[0].motors, Some(None)));
    }

    #[test]
    fn asking_for_the_connected_ones_does_no_harm() {
        let mut found = Vec::new();
        Backend::new().poll(&mut found);
    }

    #[test]
    fn every_button_is_read_from_its_element() {
        let paths: [(GamepadButton, &[&CStr]); 16] = [
            (GamepadButton::South, &[c"buttonA"]),
            (GamepadButton::East, &[c"buttonB"]),
            (GamepadButton::West, &[c"buttonX"]),
            (GamepadButton::North, &[c"buttonY"]),
            (GamepadButton::LeftShoulder, &[c"leftShoulder"]),
            (GamepadButton::RightShoulder, &[c"rightShoulder"]),
            (GamepadButton::LeftTrigger, &[c"leftTrigger"]),
            (GamepadButton::RightTrigger, &[c"rightTrigger"]),
            (GamepadButton::LeftStick, &[c"leftThumbstickButton"]),
            (GamepadButton::RightStick, &[c"rightThumbstickButton"]),
            (GamepadButton::Select, &[c"buttonOptions"]),
            (GamepadButton::Start, &[c"buttonMenu"]),
            (GamepadButton::Up, &[c"dpad", c"up"]),
            (GamepadButton::Down, &[c"dpad", c"down"]),
            (GamepadButton::Left, &[c"dpad", c"left"]),
            (GamepadButton::Right, &[c"dpad", c"right"]),
        ];
        let object = controller();
        let read = Controller::new(GamepadId(1), object.clone()).expect("it is a gamepad");
        assert_eq!(read.read(), Gamepad::new(GamepadId(1)));
        let cross = element(&object, &[c"dpad"]);
        let push = |button, far: f32| match button {
            // The cross is moved as a whole.
            GamepadButton::Up => Some((0.0, far)),
            GamepadButton::Down => Some((0.0, -far)),
            GamepadButton::Left => Some((-far, 0.0)),
            GamepadButton::Right => Some((far, 0.0)),
            _ => None,
        };
        let press = |button, path: &[&CStr], far| match push(button, far) {
            Some((x, y)) => {
                let _: () = unsafe { msg_send![&*cross, setValueForXAxis: x, yAxis: y] };
            }
            None => set(&element(&object, path), far),
        };
        for (button, path) in paths {
            press(button, path, 1.0);
            let pad = read.read();
            let held: Vec<_> = GamepadButton::ALL.into_iter().filter(|other| pad.held(*other)).collect();
            assert_eq!(held, [button]);
            press(button, path, 0.0);
        }
    }

    #[test]
    fn a_stick_pushed_up_goes_up_the_screen() {
        let object = controller();
        let read = Controller::new(GamepadId(1), object.clone()).expect("it is a gamepad");
        for (side, name) in [(Side::Left, c"leftThumbstick"), (Side::Right, c"rightThumbstick")] {
            let stick = element(&object, &[name]);
            let _: () = unsafe { msg_send![&*stick, setValueForXAxis: 0.0_f32, yAxis: 1.0_f32] };
            let at = read.read().stick(side);
            assert_eq!((at.x, at.y), (0.0, -1.0), "{side:?}");
        }
    }

    #[test]
    fn a_gamepad_keeps_its_number_until_it_leaves() {
        let (first, second) = (controller(), controller());
        let mut backend = Backend::new();
        let mut meet = |objects: &[&Object]| {
            let list = NSArray::from_retained_slice(&objects.iter().map(|object| (*object).clone()).collect::<Vec<_>>());
            backend.meet(&list);
            backend.known.iter().map(|known| known.id.0).collect::<Vec<_>>()
        };
        assert_eq!(meet(&[&first]), [1]);
        assert_eq!(meet(&[&second, &first]), [1, 2]);
        assert_eq!(meet(&[&second]), [2]);
        assert_eq!(meet(&[&first, &second]), [2, 3], "who comes back is new");
    }
}
