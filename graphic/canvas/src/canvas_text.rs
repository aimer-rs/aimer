use std::sync::Arc;

use crate::canvas::{Canvas, FontFamily, FontStyle, RenderColor, TextHorizontalAlign, TextOverflowMode};

/// One run of text for a [`Canvas`], with the settings that differ from plain text.
///
/// The defaults are those of [`Canvas::draw_text`]: the sans serif family at weight 400, aligned
/// left, not wrapped and not bounded. Lengths are in the canvas's logical pixels.
///
/// # Examples
///
/// ```
/// use aimer_canvas::{Canvas, CanvasText, RenderColor, TextHorizontalAlign};
///
/// fn score(canvas: &Canvas, points: u32) {
///     canvas.draw_canvas_text(
///         CanvasText::new(points.to_string(), [0.0, 24.0], 18.0, RenderColor::white())
///             .width(120.0)
///             .align(TextHorizontalAlign::Right)
///             .weight(600),
///     );
/// }
/// ```
#[derive(Clone)]
#[must_use = "text is only drawn by `Canvas::draw_canvas_text`"]
pub struct CanvasText {
    text: Arc<str>,
    origin: [f32; 2],
    font_size: f32,
    color: RenderColor,
    width: Option<f32>,
    height: Option<f32>,
    overflow: TextOverflowMode,
    align: TextHorizontalAlign,
    family: FontFamily,
    style: FontStyle,
    weight: u16,
}

impl CanvasText {
    /// Text whose first baseline starts at `origin`.
    #[inline]
    pub fn new(text: impl Into<Arc<str>>, origin: [f32; 2], font_size: f32, color: RenderColor) -> Self {
        Self {
            text: text.into(),
            origin,
            font_size,
            color,
            width: None,
            height: None,
            overflow: TextOverflowMode::Clip,
            align: TextHorizontalAlign::Left,
            family: FontFamily::SANS_SERIF,
            style: FontStyle::Normal,
            weight: 400,
        }
    }

    /// The width to align, wrap or cut the text in. Without one it reaches to the edge of the window.
    #[inline]
    pub fn width(mut self, width: f32) -> Self {
        self.width = Some(width);
        self
    }

    /// The height the text is laid out in. Without one it is not limited by the caller.
    #[inline]
    pub fn height(mut self, height: f32) -> Self {
        self.height = Some(height);
        self
    }

    /// What happens to text that does not fit the width.
    #[inline]
    pub fn overflow(mut self, overflow: TextOverflowMode) -> Self {
        self.overflow = overflow;
        self
    }

    /// Where a line sits in the width.
    #[inline]
    pub fn align(mut self, align: TextHorizontalAlign) -> Self {
        self.align = align;
        self
    }

    /// The font family.
    #[inline]
    pub fn family(mut self, family: FontFamily) -> Self {
        self.family = family;
        self
    }

    /// Upright, italic or oblique.
    #[inline]
    pub fn style(mut self, style: FontStyle) -> Self {
        self.style = style;
        self
    }

    /// The weight, from 100 to 900; 400 is regular and 700 is bold.
    #[inline]
    pub fn weight(mut self, weight: u16) -> Self {
        self.weight = weight;
        self
    }
}

impl Canvas {
    /// Adds one text run with the settings of `text`.
    pub fn draw_canvas_text(&self, text: CanvasText) {
        self.draw_text_styled(
            text.text,
            aimer_cupid::utilities::Vec2d::new(text.origin[0], text.origin[1]),
            text.font_size,
            text.color,
            text.width,
            text.height,
            text.overflow,
            text.align,
            text.family,
            text.style,
            text.weight,
            None,
            true,
        );
    }
}
