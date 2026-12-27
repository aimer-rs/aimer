use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::future::Future;
use std::ops::Range;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use aimer_text_buffer::TextSnapshot;
use unicode_segmentation::UnicodeSegmentation;

use aimer_animation::AnimInstant;
use aimer_attribute::position::Vec2d;
use aimer_attribute::size::ResolvedSize;
use aimer_canvas::{Canvas, FrameCanvas, Mat3};
use aimer_ctxmenu::{ContextMenuShape, ModalHandle};
use aimer_cupid::draw_cmd::Rect;
use aimer_cupid::utilities::Color as V2Color;
use aimer_events::element::{ElementEvent, KeyAction, Modifiers, NamedKey};
use aimer_events::pointer::{PointerButton, PointerSource};
use aimer_events::text_editing::TextEditingDelta;
use aimer_events::window::get_window;
use aimer_style::{BorderStyle, BoxDecoration, LayoutSpacing, TextAlign, TextOverflow, TextStyle};
use aimer_text::{RawTextWidget, SelectionParticipant, TextSource};
use aimer_venus::ScopeId;
use aimer_widget::base::{BuildContext, Color, Colors};
use aimer_widget::{
    AnyElement, ChildBuilder, Drawable, Element, EventDispatchContext, EventElement, EventResult, EventTreeRole,
    FocusNode, LayoutCache, LayoutElement, PointerKey, Rebuildable, VisitorElement, Widget,
};

use crate::editable_text::{
    ControllerAttachment, DisplayText, EditableGeometry, EditableGeometryCache, EditableGeometryKey, EmbedBox,
    LineIndex, LineMetrics, VisualLine, adapt_native_delta, lay_out_lines, measure_lines, refine_from_layout,
    vertical_target, wrap_visual_lines,
};
use crate::input_field::caret::{CaretBlink, CaretBuilder, CaretContext, CaretGeometry, DefaultCaret};
use crate::input_field::caret_glide::{CaretGlide, CaretRect};
use crate::input_field::caret_marks::CaretMarks;
use crate::input_field::chrome::{Chrome, VisualFlags};
use crate::input_field::context_menu::{FieldAction, HoldOutcome, TouchHold};
use crate::input_field::embed::{EmbedHeight, TextEmbed, TextEmbedder, embedder_id};
use crate::input_field::gutter::{
    GutterMarkers, GutterRule, LineBar, LineBars, LineNumberAlign, LineNumbers, digits_of,
};
use crate::input_field::highlight::{
    HighlightCache, HighlightContext, RetainedDisplay, TextHighlighter, highlighter_id,
};
use crate::input_field::hover::TextHover;
use crate::input_field::inlay::{self, Inlay, Inlays, Placed};
use crate::input_field::underline::{self, Underlines};
use crate::{TextEditingController, TextEditingValue};

static NEXT_TEXT_EDITING_SESSION: AtomicU64 = AtomicU64::new(1);

/// Traces the native keyboard pipeline in mobile debug builds.
///
/// The delta stream between the hidden platform editor and a field is
/// invisible on a device; these lines are what `aimer run` shows when a
/// keyboard misbehaves. Release builds, and every platform whose input
/// method talks to the field directly, compile the calls away.
#[cfg(all(
    debug_assertions,
    any(target_os = "ios", target_os = "android"),
    feature = "ime_trace"
))]
macro_rules! ime_trace {
    ($($arg:tt)*) => { aimer_utils::debug!($($arg)*) };
}
#[cfg(not(all(
    debug_assertions,
    any(target_os = "ios", target_os = "android"),
    feature = "ime_trace"
)))]
macro_rules! ime_trace {
    ($($arg:tt)*) => {{}};
}

mod callback;
pub use callback::*;
mod field;
pub use field::*;
mod caret_host;
pub(crate) use caret_host::*;
mod embed_host;
use embed_host::*;
mod inlay_host;
use inlay_host::*;
mod composition;
mod edge_drag;
mod edit_helpers;
mod underline_paint;
use edit_helpers::*;
mod dimensions;
mod windowing;
#[cfg(test)]
use windowing::rich_window_layouts;
mod navigation;
use navigation::*;
mod gutter_paint;
mod rows_in_view;
mod steady_bars;
use gutter_paint::*;
use rows_in_view::RowInView;
use steady_bars::SteadyBars;
mod label_paint;
use label_paint::*;
mod caret_marks_paint;
mod selection_paint;
use caret_marks_paint::*;
mod hover_resolve;
mod keyboard_handoff;
mod platform;
use platform::*;

mod link;
mod locate;
mod menu;
mod semantics;
mod touch_handles;

mod event;
mod layout;
mod layout_memo;
use layout::*;
use layout_memo::{GeometryMemo, LayoutMemo};

#[cfg(test)]
mod area_selection_tests;
#[cfg(test)]
mod bench_tests;
#[cfg(test)]
mod caret_marks_tests;
#[cfg(test)]
mod embed_tests;
#[cfg(test)]
mod gutter_tests;
#[cfg(test)]
mod highlight_tests;
#[cfg(test)]
mod inlay_tests;
#[cfg(test)]
mod label_tests;
#[cfg(test)]
mod lookup_tests;
#[cfg(test)]
mod marker_tests;
#[cfg(test)]
mod navigation_tests;
#[cfg(test)]
mod no_wrap_tests;
#[cfg(test)]
mod scroll_memory_tests;
#[cfg(test)]
mod scrolled_paint_tests;
#[cfg(test)]
mod shared_paste_tests;
#[cfg(test)]
mod tab_tests;
#[cfg(test)]
mod text_hover_tests;
#[cfg(test)]
mod underline_tests;
#[cfg(test)]
mod windowing_tests;

/// Fixtures shared by the test modules living beside the logic they cover.
#[cfg(test)]
pub(crate) mod test_support;
