//! Saltty's own source files as an interpreted crate. Mirrors `Saltty/src/main.rs`.
#[path = "@SALTTY@/src/fonts.rs"] pub mod fonts;
#[path = "@SALTTY@/src/pty/mod.rs"] pub mod pty;
#[path = "@SALTTY@/src/settings.rs"] pub mod settings;
#[path = "@SALTTY@/src/settings_store.rs"] mod settings_store;
#[path = "@SALTTY@/src/terminal/mod.rs"] pub mod terminal;
#[path = "@SALTTY@/src/widget/mod.rs"] pub mod widget;
use aimer::*;

pub fn setup() { fonts::register(); widget::app_shell::install_menu(&["~"]); }
pub fn root() -> AnyWidget { widget::SalttyShell::new(25, 100).boxed() }
