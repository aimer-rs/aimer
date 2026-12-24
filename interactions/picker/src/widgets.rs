//! Retained widget adapters for the platform-neutral picker models.

use std::rc::Rc;

use aimer_attribute::position::Vec2d;
use aimer_widget::AnyElement;
use aimer_widget::base::BuildContext;

use super::{ColorPicker, ColorPickerSemantics, Hsva, PickerOutcome};
use super::{paint, theme};

mod calendar_view;
mod color;
mod color_panel;
mod color_panel_paint;
mod drum;
mod field;
mod moment_layout;
mod moment_paint;
mod moment_panel;
mod panels;
mod time_wheel;
mod views;
mod widget_helpers;
pub use calendar_view::{CalendarSelectionCallback, CalendarView, CalendarViewState};
pub use color::{ColorPickerView, ColorPickerViewState};
pub use color_panel::{ColorChangeCallback, ColorPanel, ColorPanelState};
pub use panels::{DatePanel, DateTimePanel, TimePanel, TimeWheel};
pub use views::{
    DatePickerView, DatePickerViewState, DateSelectionCallback, DateTimePickerView, DateTimePickerViewState,
    DateTimeSelectionCallback, TimePickerView, TimePickerViewState, TimeSelectionCallback,
};

/// A callback invoked after a color picker confirms a color.
pub type ColorSelectionCallback = Rc<dyn Fn(Hsva)>;

fn layout_child(child: &AnyElement, ctx: &BuildContext, offset: Vec2d) {
    ctx.canvas.save();
    ctx.canvas.translate(offset);
    child.layout(ctx);
    ctx.canvas.restore();
}

fn draw_child(child: &AnyElement, ctx: &BuildContext, offset: Vec2d) {
    ctx.canvas.save();
    ctx.canvas.translate(offset);
    child.update(ctx);
    ctx.canvas.restore();
}
