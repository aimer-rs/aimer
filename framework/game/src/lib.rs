#![doc = include_str!("../README.md")]

#[cfg(feature = "atlas")]
mod atlas;
mod game_view;
#[cfg(feature = "gamepad")]
mod gamepads;
mod input;
mod key;
#[cfg(feature = "audio")]
mod sound;

pub use aimer_animation::TickerController;
#[cfg(feature = "gamepad")]
pub use aimer_gamepad::{Gamepad, GamepadButton, GamepadId, Gamepads, Rumble, Side};
pub use aimer_events::pointer::{PointerButton, PointerInfo, PointerSource};
#[cfg(feature = "atlas")]
pub use atlas::{AtlasBuilder, Picture, PictureError, Region};
pub use game_view::{Game, GameFrame, GameView, RequiredGame};
pub use input::{Input, InputEvent, Touch};
pub use key::Key;
#[cfg(feature = "audio")]
pub use sound::{Ears, Effect, Heard, SoundLoop};
