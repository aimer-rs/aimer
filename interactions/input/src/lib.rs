mod editable_text;
/// Gesture recognition lives in `aimer_gesture`, below `aimer_text`, so text
/// selection can share the detector. It is re-exported here so existing
/// `aimer_input::gesture::*` paths keep working.
pub use aimer_gesture as gesture;
mod input_field;
pub mod mouse_region;
mod text_area;
pub use aimer_text::TextSelection;
/// The generic callback machinery now lives in `aimer_utils` so lower-level
/// crates (e.g. `aimer_container`) can use it without a dependency cycle. It is
/// re-exported here so existing `aimer_input::callback::*` paths keep working.
pub use aimer_utils::callback;
pub use editable_text::{ControllerListener, TextEditingController, TextEditingValue, TextRange};
pub use text_area::TextArea;
pub mod button;

pub use aimer_text::TextButton;

pub mod input {
    pub use crate::input_field::caret::*;
    pub use crate::input_field::caret_marks::{CaretMark, CaretMarks};
    pub use crate::input_field::chrome::TextFieldVisualState;
    pub use crate::input_field::context_menu::{ContextMenuExtras, ContextMenuRequest};
    pub use crate::input_field::embed::{EmbedHeight, TextEmbed, TextEmbedder};
    pub use crate::input_field::gutter::{
        GutterMarker, GutterMarkers, GutterRule, GutterSwatch, LineBar, LineBars, LineNumberAlign, LineNumbers,
    };
    pub use crate::input_field::highlight::{HighlightContext, TextHighlighter};
    pub use crate::input_field::hover::{HoverSpot, TextHover};
    pub use crate::input_field::inlay::{Inlay, Inlays};
    pub use crate::input_field::line_labels::{FieldSpot, LineLabel, LineLabels};
    pub use crate::input_field::raw_fields::*;
    pub use crate::input_field::underline::{Underline, Underlines};
    pub use crate::input_field::{TextField, TextFieldState};
    pub use crate::{TextArea, TextEditingController, TextEditingValue, TextRange, TextSelection};
    pub use aimer_text::{InlineBox, SpanStyle, StyledRange};
    pub use aimer_text_buffer::TextSnapshot;
}
