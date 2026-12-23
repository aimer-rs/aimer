#![doc = include_str!("../README.md")]

// What both sides share: the commands, their wire format, and where an app listens.
pub mod actions;
mod command;
mod hello;
#[cfg(all(not(target_arch = "wasm32"), feature = "host"))]
mod motion;
#[cfg(all(not(target_arch = "wasm32"), feature = "host"))]
mod trackpad;
#[cfg(all(not(target_arch = "wasm32"), feature = "host"))]
mod typing;
pub mod env;
mod model;
#[cfg(all(not(target_arch = "wasm32"), any(feature = "client", feature = "host")))]
mod endpoint;
mod wire;

#[cfg(all(not(target_arch = "wasm32"), feature = "client"))]
mod client;
#[cfg(all(not(target_arch = "wasm32"), feature = "client"))]
mod inspector;
#[cfg(all(not(target_arch = "wasm32"), feature = "client"))]
mod watch;
#[cfg(all(not(target_arch = "wasm32"), feature = "host"))]
mod inspect_requests;
#[cfg(all(not(target_arch = "wasm32"), feature = "host"))]
mod platform;
#[cfg(all(not(target_arch = "wasm32"), feature = "host"))]
mod server;

#[cfg(all(not(target_arch = "wasm32"), feature = "client"))]
pub use client::{Client, Screenshot};
#[cfg(all(not(target_arch = "wasm32"), feature = "client"))]
pub use inspector::InspectorLink;
#[cfg(all(not(target_arch = "wasm32"), feature = "client"))]
pub use watch::{InspectorEvent, InspectorListener, InspectorRequest, InspectorWatch, Locate};
/// The widget tree [`Client::tree`] returns.
#[cfg(all(not(target_arch = "wasm32"), feature = "client"))]
pub use aimer_inspect::{Bounds, Browser, Crumb, Frame, Frames, Guide, Node, Outline, Row, RowItem, Status, Tree, Vitals};
pub use command::{BackStep, Command, EditShortcut};

/// The version of what an app and an inspector say to each other.
///
/// Raise it only when one side could no longer read the other: an addition an
/// older reader ignores, like a new field on a tree line, does not count.
pub const PROTOCOL_VERSION: u32 = 1;
pub use hello::Role;
pub use model::{KeyAction, Modifiers, NamedKey, PointerButton, ScrollDeltaKind, TouchPhase, WindowAction, WindowEdge};
#[cfg(all(not(target_arch = "wasm32"), any(feature = "client", feature = "host")))]
pub use endpoint::{Endpoint, InvalidEndpoint};
#[cfg(all(not(target_arch = "wasm32"), feature = "host"))]
pub use server::{Attached, Config, Server};
pub use wire::ParseError;
