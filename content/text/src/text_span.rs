use std::ops::Range;
use std::rc::Rc;

use aimer_animation::AnimationController;
use aimer_rubick::ShareRef;
use aimer_style::{
    FontFamily, FontStyle, FontWeight, TextDecoration, TextShadow, TextStyle, TextTransform,
};
use aimer_widget::base::Color;
use unicode_linebreak::linebreaks;
use unicode_segmentation::UnicodeSegmentation;

use crate::TextSource;

/// A box a paragraph reserves in a line instead of drawing glyphs.
///
/// Put on the span of a source range through [`SpanStyle::inline_box`], it makes
/// the range one unbreakable atom `width` wide whose height raises the line it
/// stands on, the way a tall inline image would. The range's text is not drawn,
/// but it stays in the string: the caret can stand before or after the box and a
/// selection covers it. What to draw there is left to whoever owns the box, which
/// finds its rectangle in the paragraph's interaction layout, in the cluster
/// whose text range is the span's.
///
/// All lengths are logical pixels.
///
/// # Examples
///
/// ```
/// use aimer_text::InlineBox;
///
/// // A 20 x 24 box sitting on the baseline, and one centred on a 16 px line.
/// let on_baseline = InlineBox::new(20.0, 24.0);
/// let centred = InlineBox::new(20.0, 24.0).baseline(16.0);
/// assert_eq!(on_baseline.baseline, 24.0);
/// assert_eq!(centred.baseline, 16.0);
/// ```
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InlineBox {
    /// The width the box takes in the line.
    pub width: f32,
    /// The height of the box.
    pub height: f32,
    /// The distance from the top of the box down to the text baseline it sits
    /// on. The box rises this far above the baseline and hangs `height -
    /// baseline` below it. It is `height` for a box standing on the baseline.
    pub baseline: f32,
}

impl InlineBox {
    /// A box standing on the baseline.
    #[inline]
    pub const fn new(width: f32, height: f32) -> Self {
        Self {
            width,
            height,
            baseline: height,
        }
    }

    /// Sets how far the box's top is above the baseline.
    #[inline]
    #[must_use]
    pub const fn baseline(mut self, baseline: f32) -> Self {
        self.baseline = baseline;
        self
    }

    /// The box with unusable numbers repaired: lengths are finite and not
    /// negative, and the baseline lies within the height.
    pub(crate) fn sanitized(self) -> Self {
        let finite = |value: f32| if value.is_finite() { value.max(0.0) } else { 0.0 };
        let height = finite(self.height);
        Self {
            width: finite(self.width),
            height,
            baseline: finite(self.baseline).min(height),
        }
    }

    /// The box in device pixels at `scale`.
    pub(crate) fn scaled(self, scale: f32) -> Self {
        let this = self.sanitized();
        Self {
            width: this.width * scale,
            height: this.height * scale,
            baseline: this.baseline * scale,
        }
    }
}

/// Optional run-level overrides for a [`TextSpan`].
///
/// Values left as `None` inherit from the parent span or the [`TextStyle`]
/// supplied to [`TextSpan::flatten`]. This keeps transformation, spacing,
/// decoration, and glyph-shadow inheritance explicit without duplicating the
/// base style on every span.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct SpanStyle {
    /// Optional font-size override inherited from the parent span.
    pub font_size: Option<u32>,
    /// Optional font-family override inherited from the parent span.
    pub font_family: Option<FontFamily>,
    /// Optional font-style override inherited from the parent span.
    pub font_style: Option<FontStyle>,
    /// Optional font-weight override inherited from the parent span.
    pub font_weight: Option<FontWeight>,
    /// Optional foreground color override inherited from the parent span.
    pub color: Option<Color>,
    /// Optional inline background override inherited from the parent span.
    pub background_color: Option<Color>,
    /// Optional corner radius, in logical pixels, of the inline background, inherited from the parent
    /// span. Without one the background is a square. A negative or not-a-number radius is a square, and
    /// a radius larger than half the height of the background is drawn as half of it.
    pub background_radius: Option<f32>,
    /// Optional trim, in logical pixels, of the inline background at its top and at its bottom, inherited from the
    /// parent span. The background is as tall as the font's ascent and descent, which for most fonts is close to the
    /// whole line; an inset makes a chip of it that sits on the glyphs. It changes only the picture, never the layout.
    /// A negative or not-a-number inset trims nothing, and one larger than half the height of the background leaves a
    /// line at its middle.
    pub background_inset: Option<f32>,
    /// Optional reach, in logical pixels, of the inline background beyond its text at the left and at the right,
    /// inherited from the parent span. A chip is as wide as its glyphs and no more, which leaves them against its
    /// edge; an outset gives them room. It changes only the picture, never the layout, so it spreads over the
    /// spaces beside the text and not over the words. A negative or not-a-number outset adds nothing.
    pub background_outset: Option<f32>,
    /// Optional outline color for the inline background box, inherited from the parent span.
    /// Drawn when paired with a positive [`border_width`](Self::border_width), even without a
    /// [`background_color`](Self::background_color) fill.
    pub border_color: Option<Color>,
    /// Optional outline stroke width, in logical pixels, for the inline background box, inherited from
    /// the parent span. Non-positive or NaN widths draw no border.
    pub border_width: Option<f32>,
    /// Optional decoration override inherited from the parent span.
    pub text_decoration: Option<TextDecoration>,
    /// Optional Unicode transformation override inherited from the parent span.
    pub text_transform: Option<TextTransform>,
    /// Optional additional advance between adjacent rendered graphemes.
    pub letter_spacing: Option<f32>,
    /// Optional additional advance for whitespace word separators.
    pub word_spacing: Option<f32>,
    /// Optional glyph shadow override inherited from the parent span.
    pub text_shadow: Option<TextShadow>,
    /// Replaces the span's text with a reserved box; see [`InlineBox`]. The text
    /// stays in the string and out of the picture.
    pub inline_box: Option<InlineBox>,
}

impl SpanStyle {
    pub const fn new() -> Self {
        Self {
            font_size: None,
            font_family: None,
            font_style: None,
            font_weight: None,
            color: None,
            background_color: None,
            background_radius: None,
            background_inset: None,
            background_outset: None,
            border_color: None,
            border_width: None,
            text_decoration: None,
            text_transform: None,
            letter_spacing: None,
            word_spacing: None,
            text_shadow: None,
            inline_box: None,
        }
    }

    /// Replaces the text of the range with a reserved box; see [`InlineBox`].
    #[inline]
    #[must_use]
    pub const fn inline_box(mut self, inline_box: InlineBox) -> Self {
        self.inline_box = Some(inline_box);
        self
    }

    /// Collapses the text it styles to a sliver that paints nothing.
    ///
    /// The characters stay in the string, so editing, selection and copying see
    /// them, but each takes about half a pixel of width and draws no glyph and no
    /// background. A text field uses it to hide markup such as the `# ` of a
    /// markdown heading until the cursor reaches the line.
    ///
    /// The line it sits on keeps the height of its other text, and the caret can
    /// still stand inside the collapsed run, only it moves in sub-pixel steps.
    ///
    /// # Examples
    ///
    /// ```
    /// use aimer_text::SpanStyle;
    ///
    /// let hidden = SpanStyle::concealed();
    /// assert_eq!(hidden.font_size, Some(1));
    /// ```
    pub const fn concealed() -> Self {
        let mut style = Self::new();
        style.font_size = Some(1);
        style.color = Some(Color::Rgba(0, 0, 0, 0));
        style.background_color = Some(Color::Rgba(0, 0, 0, 0));
        style.letter_spacing = Some(0.0);
        style.word_spacing = Some(0.0);
        style
    }

    pub const fn font_size(mut self, font_size: u32) -> Self {
        self.font_size = Some(font_size);
        self
    }

    /// Sets the font family; see `TextStyle::font_family`.
    #[inline]
    pub fn font_family(mut self, font_family: impl Into<FontFamily>) -> Self {
        self.font_family = Some(font_family.into());
        self
    }

    pub const fn font_style(mut self, font_style: FontStyle) -> Self {
        self.font_style = Some(font_style);
        self
    }

    pub const fn font_weight(mut self, font_weight: FontWeight) -> Self {
        self.font_weight = Some(font_weight);
        self
    }

    pub const fn color(mut self, color: Color) -> Self {
        self.color = Some(color);
        self
    }

    /// Overrides the inherited inline background without affecting layout.
    pub const fn background_color(mut self, background_color: Color) -> Self {
        self.background_color = Some(background_color);
        self
    }

    /// Rounds the corners of the inline background by `radius` logical pixels, so a run such as inline
    /// code reads as a chip. It changes only the picture, never the layout. See
    /// [`background_radius`](Self::background_radius).
    ///
    /// # Examples
    ///
    /// ```
    /// use aimer_text::SpanStyle;
    ///
    /// assert_eq!(SpanStyle::new().background_radius(4.0).background_radius, Some(4.0));
    /// ```
    pub const fn background_radius(mut self, radius: f32) -> Self {
        self.background_radius = Some(radius);
        self
    }

    /// Trims the inline background by `inset` logical pixels at its top and at its bottom, so it covers the glyphs and
    /// not the whole line. It changes only the picture, never the layout. See
    /// [`background_inset`](Self::background_inset).
    ///
    /// # Examples
    ///
    /// ```
    /// use aimer_text::SpanStyle;
    ///
    /// assert_eq!(SpanStyle::new().background_inset(2.0).background_inset, Some(2.0));
    /// ```
    pub const fn background_inset(mut self, inset: f32) -> Self {
        self.background_inset = Some(inset);
        self
    }

    /// Lets the inline background reach `outset` logical pixels beyond its text at the left and at the right, so the
    /// glyphs have room inside a chip. It changes only the picture, never the layout. See
    /// [`background_outset`](Self::background_outset).
    ///
    /// # Examples
    ///
    /// ```
    /// use aimer_text::SpanStyle;
    ///
    /// assert_eq!(SpanStyle::new().background_outset(3.0).background_outset, Some(3.0));
    /// ```
    pub const fn background_outset(mut self, outset: f32) -> Self {
        self.background_outset = Some(outset);
        self
    }

    /// Sets the outline color of the inline background box; see [`border_color`](Self::border_color).
    #[inline]
    pub const fn border_color(mut self, color: Color) -> Self {
        self.border_color = Some(color);
        self
    }

    /// Sets the outline stroke width of the inline background box in logical pixels; see
    /// [`border_width`](Self::border_width).
    #[inline]
    pub const fn border_width(mut self, width: f32) -> Self {
        self.border_width = Some(width);
        self
    }

    pub const fn text_decoration(mut self, text_decoration: TextDecoration) -> Self {
        self.text_decoration = Some(text_decoration);
        self
    }

    /// Overrides the inherited Unicode transformation for this span.
    #[inline]
    pub const fn text_transform(mut self, text_transform: TextTransform) -> Self {
        self.text_transform = Some(text_transform);
        self
    }

    /// Overrides the inherited additional advance between adjacent glyphs.
    #[inline]
    pub const fn letter_spacing(mut self, letter_spacing: f32) -> Self {
        self.letter_spacing = Some(letter_spacing);
        self
    }

    /// Overrides the inherited additional advance at word boundaries.
    #[inline]
    pub const fn word_spacing(mut self, word_spacing: f32) -> Self {
        self.word_spacing = Some(word_spacing);
        self
    }

    /// Adds a glyph shadow to this span, inheriting the base value otherwise.
    #[inline]
    pub const fn text_shadow(mut self, text_shadow: TextShadow) -> Self {
        self.text_shadow = Some(text_shadow);
        self
    }

    pub(crate) fn resolve(self, inherited: TextStyle) -> TextStyle {
        TextStyle {
            font_size: self.font_size.unwrap_or(inherited.font_size),
            font_family: self.font_family.unwrap_or(inherited.font_family),
            font_style: self.font_style.unwrap_or(inherited.font_style),
            font_weight: self.font_weight.unwrap_or(inherited.font_weight),
            color: self.color.unwrap_or(inherited.color),
            background_color: self.background_color.or(inherited.background_color),
            text_overflow: inherited.text_overflow,
            text_decoration: self.text_decoration.unwrap_or(inherited.text_decoration),
            text_transform: self.text_transform.unwrap_or(inherited.text_transform),
            letter_spacing: self.letter_spacing.unwrap_or(inherited.letter_spacing),
            word_spacing: self.word_spacing.unwrap_or(inherited.word_spacing),
            text_shadow: self.text_shadow.or(inherited.text_shadow),
        }
    }
}

/// A mark that draws the eye to a span: a solid fill of `color` with the words
/// on it, which appears `scale` times the size of the words, closes onto them
/// and fades.
///
/// `controller` is how far through the pulse the mark is, so give it a linear
/// curve; the mark does its own easing. It is drawn while the value is below
/// `1.0`, and [`Emphasis::DURATION`] is how long it is meant to take. The
/// emphasized words of a paragraph make one mark. A child span inherits the
/// emphasis of the span that contains it.
///
/// ```
/// use aimer_animation::{AnimationController, curves};
/// use aimer_text::{Emphasis, TextSpan};
/// use aimer_widget::base::Color;
///
/// let pulse = AnimationController::new(Emphasis::DURATION, curves::LINEAR);
/// let span = TextSpan::new("here").emphasis(Emphasis::new(Color::Rgb(230, 112, 120), pulse).scale(1.2));
/// ```
#[derive(Clone)]
pub struct Emphasis {
    pub color: Color,
    pub controller: AnimationController,
    /// How large the mark begins, as a multiple of its settled size.
    pub scale: f32,
}

impl Emphasis {
    /// How long one pulse of the mark takes.
    pub const DURATION: std::time::Duration = std::time::Duration::from_millis(650);
    /// How large a mark begins unless [`Emphasis::scale`] says otherwise.
    pub const SCALE: f32 = 1.4;

    /// A mark of `color`, on the pulse of `controller`.
    pub fn new(color: Color, controller: AnimationController) -> Self {
        Self { color, controller, scale: Self::SCALE }
    }

    /// Sets how large the mark begins: `1.0` does not grow. A value that is not
    /// a positive number is taken as `1.0`.
    pub fn scale(mut self, scale: f32) -> Self {
        self.scale = if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
        self
    }
}

impl std::fmt::Debug for Emphasis {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Emphasis").field("color", &self.color).finish_non_exhaustive()
    }
}

impl PartialEq for Emphasis {
    /// Compares how the marks look. A controller is a live handle to an
    /// animation, not part of the text it marks.
    fn eq(&self, other: &Self) -> bool {
        self.color == other.color && self.scale == other.scale
    }
}

#[derive(Clone)]
pub struct TextSpan {
    pub text: TextSource,
    pub style: SpanStyle,
    pub children: Vec<TextSpan>,
    pub link: Option<TextSource>,
    pub emphasis: Option<Emphasis>,
}

impl TextSpan {
    #[inline]
    pub fn new(text: impl Into<Rc<str>>) -> Self {
        Self::from_text_source(TextSource::from(text.into()))
    }

    /// Creates a span that retains a shared string without copying its text.
    #[inline]
    pub fn new_shared(text: ShareRef<str>) -> Self {
        Self::from_text_source(TextSource::from(text))
    }

    fn from_text_source(text: TextSource) -> Self {
        Self {
            text,
            style: SpanStyle::new(),
            children: Vec::new(),
            link: None,
            emphasis: None,
        }
    }

    #[inline]
    pub fn root(children: impl IntoIterator<Item = TextSpan>) -> Self {
        Self::new("").children(children)
    }

    #[inline]
    pub fn style(mut self, style: SpanStyle) -> Self {
        self.style = style;
        self
    }

    #[inline]
    pub fn children(mut self, children: impl IntoIterator<Item = TextSpan>) -> Self {
        self.children = children.into_iter().collect();
        self
    }

    #[inline]
    pub fn child(mut self, child: TextSpan) -> Self {
        self.children.push(child);
        self
    }

    /// Draws this span with an [`Emphasis`], which its children inherit.
    #[inline]
    pub fn emphasis(mut self, emphasis: Emphasis) -> Self {
        self.emphasis = Some(emphasis);
        self
    }

    #[inline]
    pub fn link(mut self, target: impl Into<Rc<str>>) -> Self {
        self.link = Some(TextSource::from(target.into()));
        self
    }

    /// Sets a link target while retaining its shared string handle.
    #[inline]
    pub fn link_shared(mut self, target: ShareRef<str>) -> Self {
        self.link = Some(TextSource::from(target));
        self
    }

    #[inline]
    pub fn flatten(&self, base_style: &TextStyle) -> Vec<ResolvedTextSpan> {
        let mut result = Vec::with_capacity(self.resolved_span_count());
        self.flatten_into(*base_style, None, None, None, None, None, None, None, &mut result);
        result
    }

    fn resolved_span_count(&self) -> usize {
        usize::from(!self.text.is_empty())
            + self
                .children
                .iter()
                .map(Self::resolved_span_count)
                .sum::<usize>()
    }

    fn flatten_into(
        &self,
        inherited_style: TextStyle,
        inherited_link: Option<TextSource>,
        inherited_radius: Option<f32>,
        inherited_inset: Option<f32>,
        inherited_outset: Option<f32>,
        inherited_border_color: Option<Color>,
        inherited_border_width: Option<f32>,
        inherited_emphasis: Option<Emphasis>,
        result: &mut Vec<ResolvedTextSpan>,
    ) {
        let style = self.style.resolve(inherited_style);
        let link = self.link.clone().or(inherited_link);
        let emphasis = self.emphasis.clone().or(inherited_emphasis);
        let radius = self.style.background_radius.or(inherited_radius);
        let inset = self.style.background_inset.or(inherited_inset);
        let outset = self.style.background_outset.or(inherited_outset);
        let border_color = self.style.border_color.or(inherited_border_color);
        let border_width = self.style.border_width.or(inherited_border_width);
        if !self.text.is_empty() {
            result.push(ResolvedTextSpan {
                text: self.text.clone(),
                style,
                link: link.clone(),
                inline_box: self.style.inline_box,
                background_radius: radius,
                background_inset: inset,
                background_outset: outset,
                border_color,
                border_width,
                emphasis: emphasis.clone(),
            });
        }
        for child in &self.children {
            child.flatten_into(
                style,
                link.clone(),
                radius,
                inset,
                outset,
                border_color,
                border_width,
                emphasis.clone(),
                result,
            );
        }
    }
}

#[derive(Clone)]
pub struct ResolvedTextSpan {
    pub text: TextSource,
    pub style: TextStyle,
    pub link: Option<TextSource>,
    /// Set when the span's text is replaced by a reserved box.
    pub inline_box: Option<InlineBox>,
    /// The corner radius of the span's inline background; see [`SpanStyle::background_radius`].
    pub background_radius: Option<f32>,
    /// The trim at the top and at the bottom of the span's inline background; see [`SpanStyle::background_inset`].
    pub background_inset: Option<f32>,
    /// The reach of the span's inline background beyond its text at the left and at the right; see [`SpanStyle::background_outset`].
    pub background_outset: Option<f32>,
    /// The outline color of the span's inline background box; see [`SpanStyle::border_color`].
    pub border_color: Option<Color>,
    /// The outline stroke width of the span's inline background box; see [`SpanStyle::border_width`].
    pub border_width: Option<f32>,
    /// The emphasis the span is drawn with, if any; see [`Emphasis`].
    pub emphasis: Option<Emphasis>,
}

impl ResolvedTextSpan {
    #[inline]
    pub fn plain(text: Rc<str>, style: TextStyle) -> Self {
        Self::plain_source(TextSource::from(text), style)
    }

    /// Creates a plain resolved span that retains a shared string handle.
    #[inline]
    pub fn plain_shared(text: ShareRef<str>, style: TextStyle) -> Self {
        Self::plain_source(TextSource::from(text), style)
    }

    /// Creates a plain resolved span without changing its text source.
    #[inline]
    pub fn plain_source(text: TextSource, style: TextStyle) -> Self {
        Self {
            text,
            style,
            link: None,
            inline_box: None,
            background_radius: None,
            background_inset: None,
            background_outset: None,
            border_color: None,
            border_width: None,
            emphasis: None,
        }
    }
}

pub(crate) struct SpanLayout {
    pub fragments: Vec<SpanLayoutFragment>,
    pub line_breaks: Vec<SpanLayoutLineBreak>,
    pub line_count: usize,
}

pub(crate) struct SpanLayoutLineBreak {
    pub span_index: usize,
    pub source_range: Range<usize>,
    pub line: usize,
}

pub(crate) struct SpanLayoutFragment {
    pub span_index: usize,
    pub text: String,
    pub source_range: Option<Range<usize>>,
    pub rendered_source_ranges: Vec<Range<usize>>,
    pub line: usize,
    pub x: f32,
    pub width: f32,
}

fn transform_grapheme(
    grapheme: &str,
    transform: TextTransform,
    capitalize_next: &mut bool,
) -> String {
    match transform {
        TextTransform::None => grapheme.to_owned(),
        TextTransform::Uppercase => grapheme.chars().flat_map(char::to_uppercase).collect(),
        TextTransform::Lowercase => grapheme.chars().flat_map(char::to_lowercase).collect(),
        TextTransform::Capitalize => {
            let mut transformed = String::with_capacity(grapheme.len());
            for character in grapheme.chars() {
                if character.is_alphabetic() {
                    if *capitalize_next {
                        transformed.extend(character.to_uppercase());
                        *capitalize_next = false;
                    } else {
                        transformed.push(character);
                    }
                } else {
                    transformed.push(character);
                    if character.is_whitespace() || character.is_ascii_punctuation() {
                        *capitalize_next = true;
                    }
                }
            }
            transformed
        }
    }
}

fn rendered_source_ranges(text: &str, source_range: &Range<usize>) -> Vec<Range<usize>> {
    text.graphemes(true).map(|_| source_range.clone()).collect()
}

fn extend_source_range(source_range: &mut Option<Range<usize>>, appended_range: &Range<usize>) {
    if let Some(source_range) = source_range {
        source_range.end = appended_range.end;
    } else {
        *source_range = Some(appended_range.clone());
    }
}

fn source_range_from_rendered(rendered_source_ranges: &[Range<usize>]) -> Option<Range<usize>> {
    Some(rendered_source_ranges.first()?.start..rendered_source_ranges.last()?.end)
}

fn is_word_spacing_grapheme(grapheme: &str) -> bool {
    !grapheme.is_empty() && grapheme.chars().all(char::is_whitespace)
}

pub(crate) fn adjusted_grapheme_advance(
    grapheme: &str,
    style: &TextStyle,
    index: usize,
    count: usize,
    measure: &mut dyn FnMut(&str, &TextStyle) -> f32,
) -> f32 {
    let letter_spacing = if style.letter_spacing.is_finite() {
        style.letter_spacing
    } else {
        0.0
    };
    let word_spacing = if style.word_spacing.is_finite() {
        style.word_spacing
    } else {
        0.0
    };
    let spacing = if index + 1 < count || count == 1 {
        letter_spacing
    } else {
        0.0
    } + if is_word_spacing_grapheme(grapheme) {
        word_spacing
    } else {
        0.0
    };
    (measure(grapheme, style) + spacing).max(0.0)
}

pub(crate) fn adjusted_width(
    text: &str,
    style: &TextStyle,
    measure: &mut dyn FnMut(&str, &TextStyle) -> f32,
) -> f32 {
    let letter_spacing = if style.letter_spacing.is_finite() {
        style.letter_spacing
    } else {
        0.0
    };
    let word_spacing = if style.word_spacing.is_finite() {
        style.word_spacing
    } else {
        0.0
    };
    if letter_spacing == 0.0 && word_spacing == 0.0 {
        return measure(text, style);
    }

    let graphemes = text.graphemes(true).collect::<Vec<_>>();
    graphemes
        .iter()
        .enumerate()
        .map(|(index, grapheme)| {
            adjusted_grapheme_advance(grapheme, style, index, graphemes.len(), measure)
        })
        .sum::<f32>()
}



/// The width of `text` set in span `span_index`: the box's own width when the
/// span is a reserved box, whose text is not drawn, and the measured width of the
/// text otherwise.
pub(crate) fn span_width(
    spans: &[ResolvedTextSpan],
    span_index: usize,
    text: &str,
    measure: &mut dyn FnMut(&str, &TextStyle) -> f32,
) -> f32 {
    match spans[span_index].inline_box {
        Some(inline_box) => inline_box.width,
        None => adjusted_width(text, &spans[span_index].style, measure),
    }
}

#[allow(unused)]
pub(crate) fn layout_resolved_spans(
    spans: &[ResolvedTextSpan],
    max_width: f32,
    measure: impl FnMut(&str, &TextStyle) -> f32,
) -> SpanLayout {
    layout_resolved_spans_with_indent(spans, max_width, 0.0, measure)
}

pub(crate) fn layout_resolved_spans_with_indent(
    spans: &[ResolvedTextSpan],
    max_width: f32,
    first_line_indent: f32,
    mut measure: impl FnMut(&str, &TextStyle) -> f32,
) -> SpanLayout {
    struct PendingGrapheme {
        span_index: usize,
        text: String,
        source_range: Range<usize>,
        rendered_source_ranges: Vec<Range<usize>>,
    }

    let plain_text = spans
        .iter()
        .map(|span| span.text.as_ref())
        .collect::<String>();
    let break_offsets = linebreaks(&plain_text)
        .map(|(offset, _)| offset)
        .collect::<Vec<_>>();
    let mut fragments = Vec::new();
    let mut line_breaks = Vec::new();
    let mut line = 0;
    let mut x = first_line_indent;
    let mut span_start = 0;
    let mut unit = Vec::new();
    let mut capitalize_next = true;
    let mut line_has_content = false;

    let place_unit = |unit: &mut Vec<PendingGrapheme>,
                      fragments: &mut Vec<SpanLayoutFragment>,
                      line: &mut usize,
                      x: &mut f32,
                      line_has_content: &mut bool,
                      measure: &mut dyn FnMut(&str, &TextStyle) -> f32| {
        if unit.is_empty() {
            return;
        }

        let mut runs: Vec<SpanLayoutFragment> = Vec::new();
        for grapheme in unit.iter() {
            if let Some(last) = runs.last_mut()
                && last.span_index == grapheme.span_index
            {
                last.text.push_str(&grapheme.text);
                last.rendered_source_ranges
                    .extend(grapheme.rendered_source_ranges.iter().cloned());
                extend_source_range(&mut last.source_range, &grapheme.source_range);
            } else {
                runs.push(SpanLayoutFragment {
                    span_index: grapheme.span_index,
                    text: grapheme.text.clone(),
                    source_range: Some(grapheme.source_range.clone()),
                    rendered_source_ranges: grapheme.rendered_source_ranges.clone(),
                    line: *line,
                    x: 0.0,
                    width: 0.0,
                });
            }
        }
        let unit_width = runs
            .iter_mut()
            .map(|run| {
                run.width = span_width(spans, run.span_index, &run.text, measure);
                run.width
            })
            .sum::<f32>();

        // Measuring separate words is fast, but shaping the complete painted run can
        // produce a slightly different width. Verify the complete line only
        // near its edge so wrapping and painting agree without reshaping the
        // growing line after every word.
        let mut verified_width = None;
        if max_width > 0.0
            && *line_has_content
            && *x + unit_width <= max_width
            && max_width - (*x + unit_width) <= unit_width
        {
            let mut line_runs: Vec<(usize, String)> = Vec::new();
            for fragment in fragments
                .iter()
                .filter(|fragment| fragment.line == *line)
                .chain(runs.iter())
            {
                if let Some((span_index, text)) = line_runs.last_mut()
                    && *span_index == fragment.span_index
                {
                    text.push_str(&fragment.text);
                } else {
                    line_runs.push((fragment.span_index, fragment.text.clone()));
                }
            }
            verified_width = Some(
                line_runs
                    .iter()
                    .map(|(span_index, text)| {
                        span_width(spans, *span_index, text, measure)
                    })
                    .sum::<f32>(),
            );
        }

        if max_width > 0.0
            && *line_has_content
            && (*x + unit_width > max_width
                || verified_width.is_some_and(|width| width > max_width))
        {
            *line += 1;
            *x = 0.0;
            *line_has_content = false;
            verified_width = None;
        }

        if max_width <= 0.0 || unit_width <= max_width {
            for mut run in runs {
                run.line = *line;
                run.x = *x;
                *x += run.width;
                *line_has_content = true;
                fragments.push(run);
            }
            if let Some(width) = verified_width {
                *x = width;
            }
            unit.clear();
            return;
        }

        // A single word can be wider than the line. Grow exact shaped chunks until the
        // next grapheme would overflow, then continue that word on the
        // following line.
        let mut chunk: Option<SpanLayoutFragment> = None;
        for grapheme in unit.drain(..) {
            let same_span = chunk
                .as_ref()
                .is_some_and(|fragment| fragment.span_index == grapheme.span_index);
            let mut candidate = if same_span {
                let mut candidate = chunk.take().unwrap();
                candidate.text.push_str(&grapheme.text);
                candidate
                    .rendered_source_ranges
                    .extend(grapheme.rendered_source_ranges.iter().cloned());
                extend_source_range(&mut candidate.source_range, &grapheme.source_range);
                candidate
            } else {
                if let Some(fragment) = chunk.take() {
                    *x += fragment.width;
                    *line_has_content = true;
                    fragments.push(fragment);
                }
                SpanLayoutFragment {
                    span_index: grapheme.span_index,
                    text: grapheme.text.clone(),
                    source_range: Some(grapheme.source_range.clone()),
                    rendered_source_ranges: grapheme.rendered_source_ranges.clone(),
                    line: *line,
                    x: *x,
                    width: 0.0,
                }
            };
            candidate.width = span_width(spans, candidate.span_index, &candidate.text, measure);

            if !same_span
                && max_width > 0.0
                && *line_has_content
                && *x + candidate.width > max_width
            {
                *line += 1;
                *x = 0.0;
                *line_has_content = false;
                candidate.line = *line;
                candidate.x = 0.0;
            }

            if max_width > 0.0
                && candidate.text != grapheme.text
                && *x + candidate.width > max_width
            {
                let split_at = candidate.text.len() - grapheme.text.len();
                candidate.text.truncate(split_at);
                candidate.rendered_source_ranges.truncate(
                    candidate.rendered_source_ranges.len() - grapheme.rendered_source_ranges.len(),
                );
                candidate.source_range =
                    source_range_from_rendered(&candidate.rendered_source_ranges);
                candidate.width = span_width(spans, candidate.span_index, &candidate.text, measure);
                fragments.push(candidate);
                *line += 1;
                *x = 0.0;
                *line_has_content = false;
                chunk = Some(SpanLayoutFragment {
                    span_index: grapheme.span_index,
                    text: grapheme.text.clone(),
                    source_range: Some(grapheme.source_range),
                    rendered_source_ranges: grapheme.rendered_source_ranges.clone(),
                    line: *line,
                    x: 0.0,
                    width: span_width(spans, grapheme.span_index, &grapheme.text, measure),
                });
            } else {
                candidate.line = *line;
                candidate.x = *x;
                chunk = Some(candidate);
            }
        }
        if let Some(fragment) = chunk {
            *x += fragment.width;
            *line_has_content = true;
            fragments.push(fragment);
        }
    };

    for (span_index, span) in spans.iter().enumerate() {
        if span.inline_box.is_some() && !span.text.is_empty() {
            // A reserved box is one atom, however much source it stands for: the
            // text before it and the text after it may wrap away from it, and it
            // is never cut.
            let flush = |unit: &mut Vec<PendingGrapheme>,
                         fragments: &mut Vec<SpanLayoutFragment>,
                         line: &mut usize,
                         x: &mut f32,
                         line_has_content: &mut bool,
                         measure: &mut dyn FnMut(&str, &TextStyle) -> f32| {
                place_unit(unit, fragments, line, x, line_has_content, measure);
            };
            flush(&mut unit, &mut fragments, &mut line, &mut x, &mut line_has_content, &mut measure);
            unit.push(PendingGrapheme {
                span_index,
                rendered_source_ranges: Vec::new(),
                text: String::new(),
                source_range: span_start..span_start + span.text.len(),
            });
            flush(&mut unit, &mut fragments, &mut line, &mut x, &mut line_has_content, &mut measure);
            span_start += span.text.len();
            continue;
        }
        for (grapheme_start, grapheme) in span.text.grapheme_indices(true) {
            let source_range =
                span_start + grapheme_start..span_start + grapheme_start + grapheme.len();
            if grapheme == "\n" || grapheme == "\r\n" {
                place_unit(
                    &mut unit,
                    &mut fragments,
                    &mut line,
                    &mut x,
                    &mut line_has_content,
                    &mut measure,
                );
                line_breaks.push(SpanLayoutLineBreak {
                    span_index,
                    source_range,
                    line,
                });
                line += 1;
                x = 0.0;
                line_has_content = false;
                continue;
            }

            let is_break = break_offsets.binary_search(&source_range.end).is_ok();
            let transformed =
                transform_grapheme(grapheme, span.style.text_transform, &mut capitalize_next);
            let rendered_source_ranges = if span.style.text_transform == TextTransform::None {
                Vec::new()
            } else {
                rendered_source_ranges(&transformed, &source_range)
            };
            unit.push(PendingGrapheme {
                span_index,
                rendered_source_ranges,
                text: transformed,
                source_range,
            });
            if is_break {
                place_unit(
                    &mut unit,
                    &mut fragments,
                    &mut line,
                    &mut x,
                    &mut line_has_content,
                    &mut measure,
                );
            }
        }
        span_start += span.text.len();
    }
    place_unit(
        &mut unit,
        &mut fragments,
        &mut line,
        &mut x,
        &mut line_has_content,
        &mut measure,
    );

    let mut merged: Vec<SpanLayoutFragment> = Vec::new();
    for fragment in fragments {
        if let Some(previous) = merged.last_mut()
            && previous.span_index == fragment.span_index
            && previous.line == fragment.line
        {
            previous.text.push_str(&fragment.text);
            previous
                .rendered_source_ranges
                .extend(fragment.rendered_source_ranges);
            if let Some(source_range) = fragment.source_range.as_ref() {
                extend_source_range(&mut previous.source_range, source_range);
            }
        } else {
            merged.push(fragment);
        }
    }

    let mut measured_line = usize::MAX;
    let mut measured_x = first_line_indent;
    for fragment in &mut merged {
        if fragment.line != measured_line {
            measured_line = fragment.line;
            measured_x = if measured_line == 0 {
                first_line_indent
            } else {
                0.0
            };
        }
        fragment.x = measured_x;
        fragment.width = span_width(spans, fragment.span_index, &fragment.text, &mut measure);
        measured_x += fragment.width;
    }

    SpanLayout {
        fragments: merged,
        line_breaks,
        line_count: line + 1,
    }
}

pub(crate) fn ellipsize_first_line(
    layout: &mut SpanLayout,
    spans: &[ResolvedTextSpan],
    max_width: f32,
    mut measure: impl FnMut(&str, &TextStyle) -> f32,
) {
    if layout.line_count <= 1 || spans.is_empty() {
        return;
    }

    layout.fragments.retain(|fragment| fragment.line == 0);
    layout.line_breaks.clear();
    let span_index = layout
        .fragments
        .last()
        .map(|fragment| fragment.span_index)
        .unwrap_or(0);
    // The ellipsis is appended to the text of the last fragment, and a box has no
    // text to take it: a box that ends the line is dropped.
    while layout
        .fragments
        .last()
        .is_some_and(|fragment| spans[fragment.span_index].inline_box.is_some())
    {
        layout.fragments.pop();
    }
    loop {
        let too_wide = layout.fragments.last().is_some_and(|fragment| {
            let mut text = fragment.text.clone();
            text.push('…');
            fragment.x + adjusted_width(&text, &spans[fragment.span_index].style, &mut measure)
                > max_width
        });
        if !too_wide {
            break;
        }
        let last = layout.fragments.last_mut().expect("a fragment exists");
        if let Some(start) = last
            .text
            .grapheme_indices(true)
            .next_back()
            .map(|(start, _)| start)
        {
            last.text.truncate(start);
            if last.rendered_source_ranges.is_empty() {
                if let Some(source_range) = last.source_range.as_mut() {
                    source_range.end = source_range.start + last.text.len();
                }
            } else {
                last.rendered_source_ranges.pop();
                last.source_range = source_range_from_rendered(&last.rendered_source_ranges);
            }
            last.width = adjusted_width(&last.text, &spans[last.span_index].style, &mut measure);
        }
        if last.text.is_empty() {
            layout.fragments.pop();
        }
    }

    if let Some(last) = layout.fragments.last_mut() {
        last.text.push('…');
        let mut rendered_text = last.text.clone();
        rendered_text.pop();
        rendered_text.push('…');
        last.width = adjusted_width(&rendered_text, &spans[last.span_index].style, &mut measure);
    } else {
        let ellipsis_width = adjusted_width("…", &spans[span_index].style, &mut measure);
        layout.fragments.push(SpanLayoutFragment {
            span_index,
            text: "…".to_owned(),
            source_range: None,
            rendered_source_ranges: Vec::new(),
            line: 0,
            x: 0.0,
            width: ellipsis_width,
        });
    }
    layout.line_count = 1;
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_child_span_inherits_the_emphasis_of_the_span_that_contains_it() {
        let controller = AnimationController::new(
            std::time::Duration::from_millis(900),
            aimer_animation::curves::LINEAR,
        );
        let emphasis = Emphasis::new(Color::Hex(0x3366FF), controller);
        let span = TextSpan::root([TextSpan::new("outer ").emphasis(emphasis.clone()).children([
            TextSpan::new("inner"),
        ])])
        .emphasis(emphasis);

        let resolved = span.flatten(&TextStyle::new());
        assert_eq!(resolved.len(), 2);
        assert!(resolved.iter().all(|span| span.emphasis.is_some()));

        let plain = TextSpan::root([TextSpan::new("plain")]).flatten(&TextStyle::new());
        assert!(plain[0].emphasis.is_none());
    }

    use aimer_rubick::ShareRef;
    use aimer_style::{FontFamily, FontWeight, TextShadow, TextStyle, TextTransform};
    use aimer_widget::base::Color;

    use super::*;
    use crate::TextSource;

    #[test]
    fn plain_source_keeps_share_ref_backing() {
        let source = ShareRef::from_static("shared plain span text");
        let span =
            ResolvedTextSpan::plain_source(TextSource::from(source.clone()), TextStyle::default());
        let TextSource::ShareRef(span_source) = span.text else {
            panic!("plain resolved span should retain its shared source")
        };

        assert!(ShareRef::ptr_eq(&source, &span_source));
    }

    #[test]
    fn flatten_preserves_shared_text_and_link_storage() {
        let text = ShareRef::from_static("shared span text");
        let link = ShareRef::from_static("https://aimer.dev");
        let span = TextSpan::new_shared(text.clone()).link_shared(link.clone());

        let TextSource::ShareRef(span_text) = &span.text else {
            panic!("ShareRef input should remain shared in the span")
        };
        assert!(ShareRef::ptr_eq(&text, span_text));

        let flattened = span.flatten(&TextStyle::default());
        assert_eq!(flattened.len(), 1);
        let TextSource::ShareRef(flattened_text) = &flattened[0].text else {
            panic!("flattening should preserve the shared text source")
        };
        let Some(TextSource::ShareRef(flattened_link)) = &flattened[0].link else {
            panic!("flattening should preserve the shared link source")
        };
        assert!(ShareRef::ptr_eq(&text, flattened_text));
        assert!(ShareRef::ptr_eq(&link, flattened_link));
    }

    #[test]
    fn nested_spans_inherit_and_override_parent_style() {
        let root = TextSpan::new("prefix ")
            .style(
                SpanStyle::new()
                    .font_weight(FontWeight::Bold)
                    .color(Color::RED),
            )
            .children([
                TextSpan::new("inherited"),
                TextSpan::new(" overridden").style(SpanStyle::new().color(Color::BLUE)),
            ]);

        let flattened = root.flatten(&TextStyle::new().font_size(18));

        assert_eq!(flattened.len(), 3);
        assert_eq!(&*flattened[1].text, "inherited");
        assert_eq!(flattened[1].style.font_size, 18);
        assert_eq!(
            flattened[1].style.font_weight.numeric(),
            FontWeight::Bold.numeric()
        );
        assert_eq!(flattened[1].style.color, Color::RED);
        assert_eq!(flattened[2].style.color, Color::BLUE);
    }

    #[test]
    fn nested_spans_inherit_and_override_font_family() {
        let custom = FontFamily::MONOSPACE;
        let flattened = TextSpan::new("parent")
            .style(SpanStyle::new().font_family(custom))
            .children([
                TextSpan::new(" inherited"),
                TextSpan::new(" sans").style(SpanStyle::new().font_family(FontFamily::SANS_SERIF)),
            ])
            .flatten(&TextStyle::default());

        assert_eq!(flattened[0].style.font_family, custom);
        assert_eq!(flattened[1].style.font_family, custom);
        assert_eq!(flattened[2].style.font_family, FontFamily::SANS_SERIF);
    }

    #[test]
    fn nested_spans_inherit_and_override_background_color() {
        let flattened = TextSpan::new("parent")
            .style(SpanStyle::new().background_color(Color::RED))
            .children([
                TextSpan::new(" inherited"),
                TextSpan::new(" blue").style(SpanStyle::new().background_color(Color::BLUE)),
            ])
            .flatten(&TextStyle::default());

        assert_eq!(flattened[0].style.background_color, Some(Color::RED));
        assert_eq!(flattened[1].style.background_color, Some(Color::RED));
        assert_eq!(flattened[2].style.background_color, Some(Color::BLUE));
        assert_eq!(TextStyle::default().background_color, None);
    }

    #[test]
    fn span_style_inherits_and_overrides_text_run_properties() {
        let shadow = TextShadow::new().offset_x(2.0);
        let root = TextSpan::new("child").style(
            SpanStyle::new()
                .text_transform(TextTransform::Uppercase)
                .letter_spacing(0.5)
                .word_spacing(1.0)
                .text_shadow(shadow),
        );

        let flattened = root.flatten(
            &TextStyle::new()
                .text_transform(TextTransform::Lowercase)
                .letter_spacing(-0.25)
                .word_spacing(-0.5),
        );

        assert_eq!(flattened[0].style.text_transform, TextTransform::Uppercase);
        assert_eq!(flattened[0].style.letter_spacing, 0.5);
        assert_eq!(flattened[0].style.word_spacing, 1.0);
        assert_eq!(flattened[0].style.text_shadow, Some(shadow));
    }

    #[test]
    fn uppercase_expansion_keeps_each_rendered_cluster_on_its_source_range() {
        let spans = vec![ResolvedTextSpan::plain(
            Rc::from("ß"),
            TextStyle::new().text_transform(TextTransform::Uppercase),
        )];

        let layout =
            layout_resolved_spans(&spans, 0.0, |text, _| text.graphemes(true).count() as f32);

        assert_eq!(layout.fragments[0].text, "SS");
        assert_eq!(layout.fragments[0].rendered_source_ranges, vec![0..2, 0..2]);
    }

    #[test]
    fn untransformed_spans_use_direct_source_offsets() {
        let layout = layout_resolved_spans(
            &[ResolvedTextSpan::plain(
                Rc::from("ordinary rich text"),
                TextStyle::new(),
            )],
            0.0,
            |text, _| text.len() as f32,
        );

        assert!(layout.fragments[0].rendered_source_ranges.is_empty());
    }

    #[test]
    fn lowercase_and_capitalize_transform_unicode_without_losing_graphemes() {
        let lowercase = layout_resolved_spans(
            &[ResolvedTextSpan::plain(
                Rc::from("ÄBC e\u{301}"),
                TextStyle::new().text_transform(TextTransform::Lowercase),
            )],
            0.0,
            |text, _| text.graphemes(true).count() as f32,
        );
        assert_eq!(lowercase.fragments[0].text, "äbc e\u{301}");

        let capitalized = layout_resolved_spans(
            &[ResolvedTextSpan::plain(
                Rc::from("hello, world! nächste"),
                TextStyle::new().text_transform(TextTransform::Capitalize),
            )],
            0.0,
            |text, _| text.graphemes(true).count() as f32,
        );
        assert_eq!(capitalized.fragments[0].text, "Hello, World! Nächste");
        assert_eq!(
            capitalized.fragments[0].rendered_source_ranges.len(),
            capitalized.fragments[0].text.graphemes(true).count()
        );
    }

    #[test]
    fn spacing_handles_empty_text_whitespace_combining_marks_and_mixed_spans() {
        let empty = layout_resolved_spans(
            &[ResolvedTextSpan::plain(
                Rc::from(""),
                TextStyle::new().letter_spacing(4.0).word_spacing(6.0),
            )],
            0.0,
            |text, _| text.len() as f32,
        );
        assert!(empty.fragments.is_empty());

        let whitespace = layout_resolved_spans(
            &[ResolvedTextSpan::plain(
                Rc::from("  "),
                TextStyle::new().word_spacing(2.0),
            )],
            0.0,
            |text, _| text.graphemes(true).count() as f32,
        );
        assert_eq!(whitespace.fragments[0].width, 6.0);

        let combining = layout_resolved_spans(
            &[ResolvedTextSpan::plain(
                Rc::from("e\u{301}x"),
                TextStyle::new().letter_spacing(1.0),
            )],
            0.0,
            |text, _| text.graphemes(true).count() as f32,
        );
        assert_eq!(combining.fragments[0].width, 3.0);

        let mixed = layout_resolved_spans(
            &[
                ResolvedTextSpan::plain(
                    Rc::from("AB"),
                    TextStyle::new()
                        .text_transform(TextTransform::Lowercase)
                        .letter_spacing(1.0),
                ),
                ResolvedTextSpan::plain(Rc::from(" cd"), TextStyle::new().word_spacing(2.0)),
            ],
            0.0,
            |text, _| text.graphemes(true).count() as f32,
        );
        assert_eq!(mixed.fragments[0].text, "ab");
        assert_eq!(mixed.fragments[0].width, 3.0);
        assert_eq!(mixed.fragments[1].text, " cd");
        assert_eq!(mixed.fragments[1].width, 5.0);
    }

    #[test]
    fn spacing_participates_in_wrapping_instead_of_paint_only_offsets() {
        let spans = vec![ResolvedTextSpan::plain(
            Rc::from("ab cd"),
            TextStyle::new().letter_spacing(1.0),
        )];

        let layout =
            layout_resolved_spans(&spans, 5.0, |text, _| text.graphemes(true).count() as f32);

        assert_eq!(layout.line_count, 2);
        assert_eq!(layout.fragments[0].text, "ab ");
        assert_eq!(layout.fragments[0].width, 5.0);
        assert_eq!(layout.fragments[1].text, "cd");
    }

    #[test]
    fn spacing_is_part_of_the_measured_run_width() {
        let spans = vec![ResolvedTextSpan::plain(
            Rc::from("a b"),
            TextStyle::new().letter_spacing(1.0).word_spacing(2.0),
        )];

        let layout =
            layout_resolved_spans(&spans, 0.0, |text, _| text.graphemes(true).count() as f32);

        assert_eq!(layout.fragments[0].width, 7.0);
    }

    #[test]
    fn first_line_indent_changes_only_the_first_line_origin() {
        let spans = vec![ResolvedTextSpan::plain(
            Rc::from("one two"),
            TextStyle::default(),
        )];

        let layout = layout_resolved_spans_with_indent(&spans, 5.0, 2.0, |text, _| {
            text.graphemes(true).count() as f32
        });

        assert_eq!(layout.fragments[0].x, 2.0);
        assert!(layout.fragments.iter().any(|fragment| fragment.line > 0));
        assert!(
            layout
                .fragments
                .iter()
                .filter(|fragment| fragment.line > 0)
                .all(|fragment| fragment.x == 0.0)
        );
    }

    #[test]
    fn negative_first_line_indent_is_a_hanging_indent() {
        let spans = vec![ResolvedTextSpan::plain(
            Rc::from("one two three"),
            TextStyle::default(),
        )];

        let layout = layout_resolved_spans_with_indent(&spans, 5.0, -2.0, |text, _| {
            text.graphemes(true).count() as f32
        });

        assert_eq!(layout.fragments[0].x, -2.0);
        assert!(layout.fragments.iter().any(|fragment| fragment.line > 0));
        assert!(
            layout
                .fragments
                .iter()
                .filter(|fragment| fragment.line > 0)
                .all(|fragment| fragment.x == 0.0)
        );
    }

    #[test]
    fn link_target_is_inherited_by_nested_text() {
        let root = TextSpan::root([TextSpan::new("").link("https://aimer.dev").children([
            TextSpan::new("Aimer "),
            TextSpan::new("docs").style(SpanStyle::new().font_weight(FontWeight::Bold)),
        ])]);

        let flattened = root.flatten(&TextStyle::default());

        assert_eq!(flattened.len(), 2);
        assert!(
            flattened
                .iter()
                .all(|span| span.link.as_deref() == Some("https://aimer.dev"))
        );
    }

    #[test]
    fn flatten_reserves_exactly_the_number_of_resolved_spans() {
        let root = TextSpan::root([
            TextSpan::new("").children([
                TextSpan::new("one"),
                TextSpan::new("two"),
                TextSpan::new("three"),
            ]),
            TextSpan::new("four"),
            TextSpan::new("five"),
        ]);

        let flattened = root.flatten(&TextStyle::default());

        assert_eq!(flattened.len(), 5);
        assert_eq!(flattened.capacity(), flattened.len());
    }

    #[test]
    fn layout_fragments_retain_global_unicode_source_ranges_across_spans() {
        let spans = vec![
            ResolvedTextSpan::plain(Rc::from("aé"), TextStyle::default()),
            ResolvedTextSpan::plain(Rc::from("👩‍💻b"), TextStyle::default()),
        ];

        let layout =
            layout_resolved_spans(&spans, 2.0, |text, _| text.graphemes(true).count() as f32);

        assert_eq!(layout.fragments.len(), 2);
        assert_eq!(layout.fragments[0].text, "aé");
        assert_eq!(layout.fragments[0].source_range, Some(0..3));
        assert_eq!(layout.fragments[1].text, "👩‍💻b");
        assert_eq!(layout.fragments[1].source_range, Some(3..15));
    }

    #[test]
    fn source_ranges_include_explicit_newlines_between_visible_fragments() {
        let spans = vec![ResolvedTextSpan::plain(
            Rc::from("first\nsecond"),
            TextStyle::default(),
        )];

        let layout = layout_resolved_spans(&spans, 0.0, |text, _| text.len() as f32);

        assert_eq!(layout.fragments.len(), 2);
        assert_eq!(layout.fragments[0].source_range, Some(0..5));
        assert_eq!(layout.fragments[1].source_range, Some(6..12));
    }

    #[test]
    fn explicit_line_breaks_retain_their_source_ranges_and_styles() {
        let spans = vec![
            ResolvedTextSpan::plain(Rc::from("first\n"), TextStyle::new().font_size(14)),
            ResolvedTextSpan::plain(Rc::from("\nsecond"), TextStyle::new().font_size(20)),
        ];

        let layout = layout_resolved_spans(&spans, 0.0, |text, _| text.len() as f32);

        assert_eq!(layout.line_count, 3);
        assert_eq!(layout.line_breaks.len(), 2);
        assert_eq!(layout.line_breaks[0].span_index, 0);
        assert_eq!(layout.line_breaks[0].source_range, 5..6);
        assert_eq!(layout.line_breaks[0].line, 0);
        assert_eq!(layout.line_breaks[1].span_index, 1);
        assert_eq!(layout.line_breaks[1].source_range, 6..7);
        assert_eq!(layout.line_breaks[1].line, 1);
    }

    #[test]
    fn wrapping_prefers_word_boundaries() {
        let spans = vec![ResolvedTextSpan::plain(
            Rc::from("hello world"),
            TextStyle::default(),
        )];

        let layout = layout_resolved_spans(&spans, 8.0, |text, _| text.chars().count() as f32);

        assert_eq!(layout.line_count, 2);
        assert_eq!(layout.fragments[0].text, "hello ");
        assert_eq!(layout.fragments[0].line, 0);
        assert_eq!(layout.fragments[1].text, "world");
        assert_eq!(layout.fragments[1].line, 1);
    }

    #[test]
    fn an_overlong_word_falls_back_to_grapheme_wrapping() {
        let spans = vec![ResolvedTextSpan::plain(
            Rc::from("abcdefgh"),
            TextStyle::default(),
        )];

        let layout = layout_resolved_spans(&spans, 3.0, |text, _| text.chars().count() as f32);

        assert_eq!(layout.line_count, 3);
        assert_eq!(layout.fragments[0].text, "abc");
        assert_eq!(layout.fragments[1].text, "def");
        assert_eq!(layout.fragments[2].text, "gh");
    }

    #[test]
    fn overlong_word_wraps_when_its_style_changes_at_the_line_edge() {
        let spans = vec![
            ResolvedTextSpan::plain(Rc::from("abc"), TextStyle::default()),
            ResolvedTextSpan::plain(Rc::from("d"), TextStyle::new().font_size(18)),
        ];

        let layout = layout_resolved_spans(&spans, 3.0, |text, _| text.len() as f32);

        assert_eq!(layout.line_count, 2);
        assert_eq!(layout.fragments[0].text, "abc");
        assert_eq!(layout.fragments[0].line, 0);
        assert_eq!(layout.fragments[1].text, "d");
        assert_eq!(layout.fragments[1].line, 1);
    }

    #[test]
    fn word_wrapping_continues_across_style_span_boundaries() {
        let spans = vec![
            ResolvedTextSpan::plain(Rc::from("hel"), TextStyle::default()),
            ResolvedTextSpan::plain(Rc::from("lo world"), TextStyle::new().font_size(18)),
        ];

        let layout = layout_resolved_spans(&spans, 7.0, |text, _| text.chars().count() as f32);
        let first_line = layout
            .fragments
            .iter()
            .filter(|fragment| fragment.line == 0)
            .map(|fragment| fragment.text.as_str())
            .collect::<String>();
        let second_line = layout
            .fragments
            .iter()
            .filter(|fragment| fragment.line == 1)
            .map(|fragment| fragment.text.as_str())
            .collect::<String>();

        assert_eq!(layout.line_count, 2);
        assert_eq!(first_line, "hello ");
        assert_eq!(second_line, "world");
    }

    #[test]
    fn wrapping_uses_the_shaped_width_of_complete_runs() {
        let spans = vec![ResolvedTextSpan::plain(
            Rc::from("AV"),
            TextStyle::default(),
        )];

        let layout = layout_resolved_spans(&spans, 10.0, |text, _| match text {
            "AV" => 10.0,
            "A" | "V" => 6.0,
            _ => unreachable!("unexpected measurement: {text}"),
        });

        assert_eq!(layout.line_count, 1);
        assert_eq!(layout.fragments[0].text, "AV");
        assert_eq!(layout.fragments[0].width, 10.0);
    }

    #[test]
    fn wrapping_accounts_for_reshaping_adjacent_words() {
        let spans = vec![ResolvedTextSpan::plain(
            Rc::from("one two"),
            TextStyle::default(),
        )];

        let layout = layout_resolved_spans(&spans, 7.0, |text, _| match text {
            "one " => 4.0,
            "two" => 3.0,
            "one two" => 8.0,
            _ => text.len() as f32,
        });

        assert_eq!(layout.line_count, 2);
        assert_eq!(layout.fragments[0].text, "one ");
        assert_eq!(layout.fragments[1].text, "two");
        assert!(
            layout
                .fragments
                .iter()
                .all(|fragment| fragment.x + fragment.width <= 7.0)
        );
    }

    #[test]
    fn unwrapped_words_are_measured_as_runs_instead_of_every_grapheme() {
        let spans = vec![ResolvedTextSpan::plain(
            Rc::from("Rich text resizing should stay responsive"),
            TextStyle::default(),
        )];
        let mut measurements = 0;

        let layout = layout_resolved_spans(&spans, 1_000.0, |text, _| {
            measurements += 1;
            text.len() as f32
        });

        assert_eq!(layout.line_count, 1);
        assert!(
            measurements <= 7,
            "layout performed {measurements} shaping measurements"
        );
    }

    #[test]
    fn ellipsis_keeps_one_line_and_fits_the_available_width() {
        let style = TextStyle::new().font_size(10);
        let spans = vec![ResolvedTextSpan::plain(Rc::from("abcdef"), style)];
        let mut layout =
            layout_resolved_spans(&spans, 20.0, |text, _| text.chars().count() as f32 * 5.0);

        ellipsize_first_line(&mut layout, &spans, 20.0, |text, _| {
            text.chars().count() as f32 * 5.0
        });

        assert_eq!(layout.line_count, 1);
        assert_eq!(
            layout
                .fragments
                .iter()
                .map(|fragment| fragment.text.as_str())
                .collect::<String>(),
            "abc…"
        );
        assert!(
            layout
                .fragments
                .iter()
                .map(|fragment| fragment.width)
                .sum::<f32>()
                <= 20.0
        );
    }

    fn boxed(text: &str, width: f32, height: f32) -> ResolvedTextSpan {
        let mut span = ResolvedTextSpan::plain(Rc::from(text), TextStyle::default());
        span.inline_box = Some(InlineBox::new(width, height));
        span
    }

    fn word(text: &str) -> ResolvedTextSpan {
        ResolvedTextSpan::plain(Rc::from(text), TextStyle::default())
    }

    #[test]
    fn a_box_takes_its_own_width_and_draws_no_text() {
        let spans = [word("ab"), boxed("XYZ", 5.0, 9.0), word("cd")];

        let layout = layout_resolved_spans(&spans, 0.0, |text, _| text.graphemes(true).count() as f32);

        let placed: Vec<_> = layout
            .fragments
            .iter()
            .map(|fragment| (fragment.text.as_str(), fragment.x, fragment.width))
            .collect();
        assert_eq!(placed, [("ab", 0.0, 2.0), ("", 2.0, 5.0), ("cd", 7.0, 2.0)]);
        assert_eq!(layout.fragments[1].source_range, Some(2..5), "the box keeps its source range");
        assert_eq!(layout.fragments[2].source_range, Some(5..7));
    }

    #[test]
    fn a_box_wraps_whole_to_the_next_line() {
        let spans = [word("ab"), boxed("XYZ", 5.0, 9.0), word("cd")];

        let layout = layout_resolved_spans(&spans, 6.0, |text, _| text.graphemes(true).count() as f32);

        let lines: Vec<_> = layout.fragments.iter().map(|fragment| (fragment.line, fragment.x)).collect();
        assert_eq!(lines, [(0, 0.0), (1, 0.0), (2, 0.0)], "2 + 5 > 6, then 5 + 2 > 6");
        assert_eq!(layout.fragments[1].width, 5.0, "the box was not cut");
    }

    #[test]
    fn a_box_wider_than_the_line_stays_whole_on_a_line_of_its_own() {
        let spans = [word("ab"), boxed("XYZ", 5.0, 9.0), word("cd")];

        let layout = layout_resolved_spans(&spans, 3.0, |text, _| text.graphemes(true).count() as f32);

        assert_eq!(layout.fragments.len(), 3);
        assert_eq!((layout.fragments[1].line, layout.fragments[1].x, layout.fragments[1].width), (1, 0.0, 5.0));
        assert_eq!(layout.fragments[2].line, 2);
    }

    #[test]
    fn a_box_sits_in_the_flow_between_words_on_one_line() {
        let spans = [word("go "), boxed("[ ]", 3.0, 9.0), word(" on")];

        let layout = layout_resolved_spans(&spans, 20.0, |text, _| text.graphemes(true).count() as f32);

        assert_eq!(layout.line_count, 1);
        let xs: Vec<_> = layout.fragments.iter().map(|fragment| fragment.x).collect();
        assert_eq!(xs, [0.0, 3.0, 6.0]);
    }

    #[test]
    fn a_hard_break_beside_a_box_still_breaks() {
        let spans = [word("a\n"), boxed("XYZ", 5.0, 9.0), word("\nb")];

        let layout = layout_resolved_spans(&spans, 0.0, |text, _| text.graphemes(true).count() as f32);

        assert_eq!(layout.line_count, 3);
        assert_eq!(layout.fragments[1].line, 1);
        assert_eq!(layout.fragments.last().unwrap().line, 2);
    }

    #[test]
    fn the_source_ranges_of_a_paragraph_with_boxes_stay_contiguous() {
        let spans = [word("ab "), boxed("XYZ", 5.0, 9.0), word("cd"), boxed("Q", 2.0, 9.0)];

        let layout = layout_resolved_spans(&spans, 7.0, |text, _| text.graphemes(true).count() as f32);

        let mut end = 0;
        for fragment in &layout.fragments {
            let range = fragment.source_range.clone().expect("every fragment has a source");
            assert_eq!(range.start, end, "no gap or overlap before {range:?}");
            end = range.end;
        }
        assert_eq!(end, 3 + 3 + 2 + 1);
    }

    #[test]
    fn a_box_at_the_end_of_an_ellipsized_line_is_dropped_and_never_gets_the_ellipsis() {
        let spans = [word("abcd"), boxed("XYZ", 3.0, 9.0), word("efgh")];
        let mut layout = layout_resolved_spans(&spans, 8.0, |text, _| text.graphemes(true).count() as f32);
        assert_eq!(layout.line_count, 2, "the second word wraps away");

        ellipsize_first_line(&mut layout, &spans, 8.0, |text, _| text.graphemes(true).count() as f32);

        assert_eq!(layout.line_count, 1);
        assert!(layout.fragments.iter().all(|fragment| fragment.span_index != 1), "the box is gone");
        assert_eq!(layout.fragments.last().unwrap().text, "abcd…");
    }

    #[test]
    fn a_background_inset_is_set_by_the_style_and_inherited_by_the_children_that_set_none() {
        assert_eq!(SpanStyle::new().background_inset, None);
        assert_eq!(SpanStyle::new().background_inset(2.5).background_inset, Some(2.5));

        let tree = TextSpan::new("outer ")
            .style(SpanStyle::new().background_inset(2.0))
            .child(TextSpan::new("inherits"))
            .child(TextSpan::new("own").style(SpanStyle::new().background_inset(1.0)));
        let insets: Vec<_> = tree
            .flatten(&TextStyle::new())
            .iter()
            .map(|span| span.background_inset)
            .collect();
        assert_eq!(insets, [Some(2.0), Some(2.0), Some(1.0)]);
    }

    #[test]
    fn a_background_outset_is_set_by_the_style_and_inherited_by_the_children_that_set_none() {
        assert_eq!(SpanStyle::new().background_outset, None);
        assert_eq!(SpanStyle::new().background_outset(3.0).background_outset, Some(3.0));

        let tree = TextSpan::new("outer ")
            .style(SpanStyle::new().background_outset(3.0))
            .child(TextSpan::new("inherits"))
            .child(TextSpan::new("own").style(SpanStyle::new().background_outset(1.0)));
        let outsets: Vec<_> = tree
            .flatten(&TextStyle::new())
            .iter()
            .map(|span| span.background_outset)
            .collect();
        assert_eq!(outsets, [Some(3.0), Some(3.0), Some(1.0)]);
    }
}
