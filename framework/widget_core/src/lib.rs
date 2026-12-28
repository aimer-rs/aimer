#![doc = include_str!("../README.md")]
extern crate self as aimer_widget;

pub use aimer_element::*;

pub mod diagnostics;
pub mod reconcile;
pub mod repaint_boundary;
mod semantic_annotation;
mod condition_widget;
// #[doc(hidden)]
pub mod widget;

/// An Empty Widget that using as placeholder
///
/// ## Example
///
/// ```rust ignore
/// pub struct MyWidget<W = EmptyWidget> {
///     child: W,
///     // any fields here
/// }
/// ```
pub struct RequiredChild;

pub use crate::condition_widget::Conditional;
pub use crate::diagnostics::{ErrorElement, ErrorWidget, OverflowEdges, OverflowIndicator, detect_overflow};
pub use crate::repaint_boundary::RepaintBoundary;
pub use crate::semantic_annotation::Semantics;
pub use crate::widget::child_builder::ChildBuilder;
#[doc(hidden)]
pub use crate::widget::failure::retry_panicked_widgets;
pub use crate::widget::retain::BuildContextRetain;
#[doc(hidden)]
pub use crate::widget::stateful::{
    BuildElement, CreateState, KeyedStateScope, State, StateReadGuard, StateUpdater, StateView, StatefulElement,
};
pub use crate::widget::stateless::{NamedWidget, StatelessElement, StatelessWidget};
pub use crate::widget::{AnyWidget, DynWidget, Widget};
pub use aimer_macro::{main, widget};
