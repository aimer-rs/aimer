# aimer_game

Runs a game inside an Aimer window. `GameView` is a widget like any other, so menus, dialogs and
settings are ordinary widgets on top of it.

- `Game` is what an application implements: `update` for one tick and `draw` for one picture.
- `GameView` calls both once a frame, gives the game the keyboard, and turns the events of the
  window into an `Input`.
- `Input` answers what is held now, what was pressed or let go since the last tick, and lists what
  happened in order.

```rust
use aimer_attribute::size::ResolvedSize;
use aimer_canvas::{Canvas, Rect};
use aimer_game::{Game, GameFrame, GameView, Input, Key};

struct Runner {
    x: f32,
}

impl Game for Runner {
    fn update(&mut self, input: &Input, frame: GameFrame) {
        let direction = input.axis(Key::Left, Key::Right);
        self.x = (self.x + direction * 200.0 * frame.dt).clamp(0.0, frame.size.width);
    }

    fn draw(&mut self, canvas: &Canvas, size: ResolvedSize) {
        canvas.fill_rect(Rect::new(self.x, size.height - 20.0, 20.0, 20.0), [255, 200, 80, 255]);
    }
}

let view = GameView::new().game(|| Runner { x: 0.0 });
```

## Gamepads

With the feature `gamepad` of `aimer`, the `Input` has the gamepads as well: `stick(Side::Left)`,
`gamepad_pressed(GamepadButton::South)` and the events `GamepadPressed`, `GamepadReleased`, `GamepadFound` and
`GamepadLost`. `gamepads()` has each of them, for several players. They are the game's while it has the keyboard.
`input.rumble(Rumble::new(0.8, 0.3))` shakes the one in use, until it is over, the game is paused or the keyboard is
lost. See `aimer_gamepad` for what works on which platform.

## Sounds from a place

With the feature `audio`, which `aimer` turns on together with its own:

- `Ears` stand where the player is. They tell how something in the world is `Heard`: how loud, and in which
  speaker. An enemy far enough to the right plays only on the right.
- `Effect` is a short sound with one or more recordings and a gap that keeps a crowd from being noise.
- `SoundLoop` is music or running water, which fades in and out.

```rust,no_run
use std::time::Duration;
use aimer_attribute::position::Vec2d;
# #[cfg(feature = "audio")] {
use aimer_audio::AudioSource;
use aimer_game::{Ears, Effect};

let mut growl = Effect::new([AudioSource::bundled("assets/growl.wav")]);
let (player, view_width) = (Vec2d { x: 500.0, y: 300.0 }, 800.0);

let ears = Ears::new(player, view_width * 0.5).fade(400.0, 1200.0);
let enemy = Vec2d { x: 950.0, y: 300.0 };
growl.play(Duration::ZERO, ears.hear(enemy));
# }
```

## Pictures in one sheet

With the feature `atlas`, which `aimer` turns on with `effects`, a `Picture` is read, cut into frames and
painted over, and an `AtlasBuilder` packs all of them into one `SpriteSheet`. A whole layer of the game is
then one draw call.

## Time

A tick covers the time since the one before, so `dt` varies with the display. A frame that took long,
because the window was moved or the computer slept, counts as 100 ms at most. A `TickerController`
changes that limit, pauses the game, and slows it down or speeds it up. A game that needs steps of one
length collects `dt` and takes as many as fit.

## Keys

A key is known by the character it types, in lower case, because that is what the window reports. WASD
is therefore where the reader's keyboard layout has those letters, and a layout without Latin letters
has none: offer the arrows too.
