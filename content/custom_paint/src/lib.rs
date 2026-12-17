#![doc = include_str!("../README.md")]

mod controller;
mod custom_paint;

pub use controller::PaintController;
pub use custom_paint::{CanvasPainter, CustomPaint, RequiredPainter};
