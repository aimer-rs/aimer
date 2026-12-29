# aimer_gamepad

Which gamepads are connected, what is held on them, and their rumble.

`Gamepads::poll` looks at all of them, once a frame, and gives a `Gamepad` for each: its buttons, two sticks and
two triggers. A game that runs in a `GameView` of `aimer_game` need not call it: its `Input` has the gamepads too,
and tells what was pressed since the last tick.

```rust,no_run
use aimer_gamepad::{GamepadButton, Gamepads, Side};

let mut gamepads = Gamepads::new();
// Once a frame, on the thread of the window:
for pad in gamepads.poll() {
    let walk = pad.stick(Side::Left).x;
    let jumps = pad.held(GamepadButton::South);
}
```

## Buttons and sticks

- The four buttons at the right are known by where they are, since every maker prints something else on them:
  `South` is A on an Xbox pad and the cross on a PlayStation one.
- A stick goes from `-1.0` to `1.0`, right and **down**, as everything else on the screen does. A stick that nobody
  touches is exactly zero: the first 15 % of its way count as rest.
- A trigger goes from `0.0` to `1.0`, and is also a button that is held from its middle on.

## Rumble

`Gamepads::rumble(id, Rumble::new(0.8, 0.3).lasting(Duration::from_millis(120)))` shakes a gamepad: the first number
is for the strong motor, a slow and heavy shake, and the second for the weak one, a fine buzz. A game in a
`GameView` calls `Input::rumble`, which finds the gamepad in use and stops when the game is paused or loses the
keyboard.

- While rumbles overlap, each motor runs as the strongest of them wants.
- A gamepad or a system that cannot shake ignores it.

| Platform | What it uses | What cannot shake |
|----------|--------------|-------------------|
| macOS, iOS | Core Haptics | gamepads the system knows no haptics of |
| Windows  | XInput | |
| Linux    | force feedback of the event device | a device the user may only read |
| Web      | `vibrationActuator` of the Gamepad API | browsers without it |

It has not been felt on a real gamepad yet. When a rumble ends, and which motor runs how strongly, is tested.
The first rumble on macOS and iOS waits for the haptic engine to start.

## Platforms

| Platform | What it uses | Which gamepads |
|----------|--------------|----------------|
| macOS, iOS | Game Controller framework | Xbox, PlayStation, Switch and MFi pads |
| Windows  | XInput | Xbox pads and those that act as one, four at most |
| Linux    | `/dev/input/event*` | what the kernel knows as a gamepad |
| Web      | Gamepad API | those the browser maps to the standard layout |
| Android  | none | `Gamepads::is_supported()` is `false` |

- Only the Apple backend has been run, and against controllers made in software. The others compile, and the part
  that makes sense of what the system tells is tested on every platform.
- A PlayStation or Switch pad on Windows needs a tool that makes an Xbox pad of it, such as Steam.
- A browser shows a gamepad only once a button of it was pressed on the page.
- Android gives the sticks only to the activity. The one of Aimer is a `NativeActivity`, which does not pass them on.
