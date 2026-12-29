#![doc = include_str!("../README.md")]

mod gamepad;
mod rumble;

#[cfg(any(target_os = "ios", target_os = "macos"))]
mod apple;
#[cfg(any(target_os = "ios", target_os = "macos"))]
mod apple_haptics;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_arch = "wasm32")]
mod web;
#[cfg(target_os = "windows")]
mod windows;

// What a system tells and what it means are kept apart, so that the meaning is tested everywhere.
#[cfg(any(target_os = "linux", test))]
mod evdev;
#[cfg(any(target_arch = "wasm32", test))]
mod standard;
#[cfg(any(target_os = "windows", test))]
mod xinput;

#[cfg(any(target_os = "ios", target_os = "macos"))]
use apple::Backend;
#[cfg(target_os = "linux")]
use linux::Backend;
#[cfg(target_arch = "wasm32")]
use web::Backend;
#[cfg(target_os = "windows")]
use windows::Backend;

use std::marker::PhantomData;

use aimer_time::Instant;

pub use gamepad::{Gamepad, GamepadButton, GamepadId, Side};
pub use rumble::Rumble;

/// The gamepads that are connected.
///
/// Make one and keep it: it remembers which gamepad is which. It stays on the thread it is made on, which has
/// to be that of the window.
///
/// See the [crate documentation](crate) for an example.
pub struct Gamepads {
    backend: Backend,
    now: Vec<Gamepad>,
    before: Vec<Gamepad>,
    rumbles: rumble::Rumbles,
    /// The systems want to be asked on one thread.
    thread: PhantomData<*const ()>,
}

impl Gamepads {
    /// Whether this platform can have gamepads. Where it cannot, [`poll`](Self::poll) finds none.
    #[inline]
    pub const fn is_supported() -> bool {
        cfg!(any(
            target_os = "ios",
            target_os = "macos",
            target_os = "linux",
            target_os = "windows",
            target_arch = "wasm32"
        ))
    }

    /// Begins to look for gamepads. Those connected already may take a moment to be found.
    #[inline]
    pub fn new() -> Self {
        Self {
            backend: Backend::new(),
            now: Vec::new(),
            before: Vec::new(),
            rumbles: rumble::Rumbles::default(),
            thread: PhantomData,
        }
    }

    /// Looks at all gamepads, in the order they were found.
    ///
    /// Call it once a frame: a button that is pressed and let go between two calls is not seen.
    pub fn poll(&mut self) -> &[Gamepad] {
        std::mem::swap(&mut self.now, &mut self.before);
        self.now.clear();
        self.backend.poll(&mut self.now);
        for pad in &mut self.now {
            if let Some(before) = self.before.iter().find(|before| before.id() == pad.id()) {
                pad.settle(before);
            }
        }
        let now = &self.now;
        self.rumbles.keep(|id| now.iter().any(|pad| pad.id() == id));
        self.rumbles.step(Instant::now(), &mut |id, strength, duration| {
            self.backend.rumble(id, strength, duration);
        });
        &self.now
    }

    /// Shakes a gamepad. One that cannot, or that is gone, ignores it.
    ///
    /// While rumbles overlap, each motor runs as the strongest of them wants. Some systems need
    /// [`poll`](Self::poll) to end a rumble in time, so call [`stop_rumble`](Self::stop_rumble) when you stop to
    /// poll for a while. All of them end when `Gamepads` is dropped.
    ///
    /// ```no_run
    /// use std::time::Duration;
    /// use aimer_gamepad::{Gamepads, Rumble};
    ///
    /// let mut gamepads = Gamepads::new();
    /// if let Some(id) = gamepads.poll().first().map(|pad| pad.id()) {
    ///     gamepads.rumble(id, Rumble::new(0.8, 0.3).lasting(Duration::from_millis(120)));
    /// }
    /// ```
    pub fn rumble(&mut self, id: GamepadId, rumble: Rumble) {
        if self.now.iter().any(|pad| pad.id() == id) {
            self.rumbles.add(id, rumble, Instant::now(), &mut |id, strength, duration| {
                self.backend.rumble(id, strength, duration);
            });
        }
    }

    /// Ends the rumble of all gamepads.
    pub fn stop_rumble(&mut self) {
        self.rumbles
            .stop(&mut |id, strength, duration| self.backend.rumble(id, strength, duration));
    }
}

impl Drop for Gamepads {
    fn drop(&mut self) {
        self.stop_rumble();
    }
}

impl Default for Gamepads {
    #[inline]
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(not(any(
    target_os = "ios",
    target_os = "macos",
    target_os = "linux",
    target_os = "windows",
    target_arch = "wasm32"
)))]
struct Backend;

#[cfg(not(any(
    target_os = "ios",
    target_os = "macos",
    target_os = "linux",
    target_os = "windows",
    target_arch = "wasm32"
)))]
impl Backend {
    fn new() -> Self {
        Self
    }

    fn poll(&mut self, _found: &mut Vec<Gamepad>) {}

    fn rumble(&mut self, _id: GamepadId, _strength: [f32; 2], _duration: std::time::Duration) {}
}
