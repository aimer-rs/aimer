#![doc = include_str!("../README.md")]
// Where the interpreter does not run, neither does this.
#![cfg(any(all(target_arch = "aarch64", any(target_vendor = "apple", target_os = "android")), all(target_os = "linux", any(target_arch = "aarch64", target_arch = "x86_64")), all(target_os = "windows", any(target_arch = "aarch64", target_arch = "x86_64"))))]

mod app;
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
