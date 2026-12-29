#![doc = include_str!("../README.md")]
// Where the interpreter does not run, neither does this.
#![cfg(any(
    all(target_arch = "aarch64", target_vendor = "apple"),
    all(
        any(target_os = "android", target_os = "linux", target_os = "windows"),
        any(target_arch = "aarch64", target_arch = "x86_64")
    )
))]

mod app;
mod assets;
mod host;
mod pass;
mod reload;
mod root;
mod source;
/// The compiled functions the app may call, for [`Host::new`].
pub use aimer_vm::{Symbols, symbols};
pub use host::Host;
pub use reload::{Outcome, call, is_waiting, load, restart, submit, update};
pub use root::Root;
pub use source::Source;
