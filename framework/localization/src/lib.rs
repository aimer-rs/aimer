#![deny(missing_docs)]
#![doc = include_str!("../README.md")]

mod controller;
mod localized;
mod system;
mod translation;

pub use controller::LocaleController;
pub use localized::{Localized, LocalizedState};
pub use system::system_locales;
pub use translation::{L10n, Translation, watch_locale};
