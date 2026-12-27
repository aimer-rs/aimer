mod chunks;
pub(crate) mod geometry;
pub use chunks::{trigger_gc, with_chunking_min_bytes};

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

use aimer_alloc::{CollectTracked, LayoutVec, track};
use aimer_attribute::{ResolvedSize, Vec2d};
use aimer_canvas::Canvas;
use aimer_style::TextTransform;
use aimer_style::{FontStyle, LineHeight, TextAlign, TextDecorationLine, TextOverflow};
use aimer_widget::base::{BuildContext, Color};
use aimer_widget::{snap_to_device_pixel, text_layout_epoch};
use unicode_segmentation::UnicodeSegmentation;

use crate::emphasis::{Drawing, Mark, Run};
use crate::paragraph::geometry::{
    DecorationPaint, PreparedBackground, prepare_background_runs, prepare_decoration_paint, vertical_span_is_visible,
};
use crate::text_span::{
    ResolvedTextSpan, adjusted_grapheme_advance, adjusted_width, ellipsize_first_line,
    layout_resolved_spans_with_indent,
};

/// One painted run of text: a maximal slice of a single span that shares a
/// line, in element-local logical pixels.
pub(crate) struct PreparedFragment {
    pub span_index: usize,
    pub text: String,
    pub source_range: Option<Range<usize>>,
    pub rendered_source_ranges: LayoutVec<Range<usize>>,
    pub line: usize,
    pub x: f32,
    pub baseline: f32,
    pub width: f32,
    pub height: f32,
    pub ascent: f32,
    pub descent: f32,
    /// How far stacked letters are drawn above and below the baseline, which can be past the
    /// ascent and the descent. Zeros for text that is not stacked.
    pub ink: (f32, f32),
}

/// Cached line geometry for one decorated fragment.
///
/// The paint color is intentionally not stored here: a link can change its
/// inherited color while its layout remains valid. The physical stroke values
/// and line centers, however, depend only on the prepared fragment and scale.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PreparedDecoration {
    pub fragment_index: usize,
    pub paint: DecorationPaint,
    pub underline_center: f32,
    pub line_through_center: f32,
    pub overline_center: f32,
}

/// Cached geometry of one grapheme cluster, in element-local logical pixels.
///
/// Measuring graphemes is the expensive part of hit testing and of painting a
/// selection, so it happens once per layout instead of once per frame.
pub(crate) struct GraphemeBox {
    pub source_range: Range<usize>,
    pub fragment_index: usize,
    pub rendered_range: Range<usize>,
    pub x: f32,
    pub width: f32,
}

/// A rendered grapheme's source slice and prepared local x position.
///
/// The paragraph painter reuses this geometry for letter- and word-spaced
/// runs, so dynamic link paint does not segment and measure the same text on
/// every frame.
#[derive(Clone, Debug)]
pub(crate) struct PreparedTextRun {
    pub rendered_range: Range<usize>,
    pub x: f32,
}

/// A hard line break, which owns no glyphs but is still selectable and
/// hit-testable up to the end of its line.
pub(crate) struct PreparedLineBreak {
    pub source_range: Range<usize>,
    pub line: usize,
    pub x: f32,
    pub y: f32,
    pub hit_width: f32,
    pub selection_width: f32,
    pub height: f32,
}

/// A complete, immutable paragraph layout for one width and one device pixel
/// ratio.
pub(crate) struct PreparedLayout {
    pub fragments: LayoutVec<PreparedFragment>,
    pub decorations: LayoutVec<PreparedDecoration>,
    pub graphemes: LayoutVec<GraphemeBox>,
    pub paint_runs: LayoutVec<LayoutVec<PreparedTextRun>>,
    pub backgrounds: LayoutVec<PreparedBackground>,
    pub line_breaks: LayoutVec<PreparedLineBreak>,
    pub line_heights: LayoutVec<f32>,
    pub size: ResolvedSize,
    pub aimer_interaction: Option<Rc<aimer_cupid::text_layout::TextInteractionLayout>>,
}

fn prepare_decorations(
    fragments: &[PreparedFragment],
    spans: &[ResolvedTextSpan],
    device_scale: f32,
) -> Vec<PreparedDecoration> {
    fragments
        .iter()
        .enumerate()
        .filter_map(|(fragment_index, fragment)| {
            let span = &spans[fragment.span_index];
            if span.inline_box.is_some() {
                // A box paints nothing of its own; whoever owns it draws there.
                return None;
            }
            let font_size = span.style.font_size.max(1) as f32;
            let paint = prepare_decoration_paint(span.style.text_decoration, font_size, device_scale)?;
            Some(PreparedDecoration {
                fragment_index,
                paint,
                underline_center: fragment.baseline + fragment.descent.max(1.0 / device_scale) * 0.5 + paint.offset,
                line_through_center: fragment.baseline - fragment.ascent * 0.35 + paint.offset,
                overline_center: fragment.baseline - fragment.ascent + paint.offset,
            })
        })
        .collect()
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct PreparedLayoutKey {
    width_bits: u32,
    scale_bits: u32,
    layout_generation: u64,
    include_graphemes: bool,
}

impl PreparedLayoutKey {
    /// Whether a layout made for `self` is the one `wanted` asks for.
    ///
    /// The per-grapheme boxes only add to what a layout carries, so a layout that
    /// has them also answers a request that does not need them. Laying a long text
    /// out again for the other kind of request costs as much as the first time.
    fn answers(&self, wanted: &Self) -> bool {
        self.width_bits == wanted.width_bits
            && self.scale_bits == wanted.scale_bits
            && self.layout_generation == wanted.layout_generation
            && (self.include_graphemes || !wanted.include_graphemes)
    }
}

/// Resolves the color a span is painted with, letting a hovered link override
/// its own color only.
pub(crate) fn display_color(
    span: &ResolvedTextSpan,
    hovered_link: Option<&crate::TextSource>,
    link_hover_color: Option<Color>,
) -> Color {
    if hovered_link.is_some() && span.link.as_ref() == hovered_link {
        link_hover_color.unwrap_or(span.style.color)
    } else {
        span.style.color
    }
}

/// Whether the decoration of `span`, an underline or a line through it, is drawn. It is always, unless `on_hover_only`: then
/// that of a link waits for the pointer to be on that link, and words that are no link keep theirs.
pub(crate) fn decoration_is_shown(
    span: &ResolvedTextSpan,
    hovered_link: Option<&crate::TextSource>,
    on_hover_only: bool,
) -> bool {
    !on_hover_only || span.link.is_none() || (hovered_link.is_some() && span.link.as_ref() == hovered_link)
}

/// A laid-out run of resolved spans with a one-entry layout cache.
///
/// The paragraph owns everything that does not depend on interaction: the
/// spans, their alignment, their overflow mode and the cached
/// [`PreparedLayout`]. Elements add selection, links and hover on top.
///
/// # Examples
///
/// ```ignore
/// let paragraph = Paragraph::new(spans, TextAlign::TopLeft, TextOverflow::Wrap);
/// let layout = paragraph.prepare(ctx);
/// let canvas = Canvas::of(ctx);
/// paragraph.record_retained_v2_backgrounds(&canvas, &layout, origin);
/// paragraph.record_retained_v2_foreground(&canvas, &layout, ctx.device_scale, origin, None, None, false);
/// ```
pub(crate) struct Paragraph {
    spans: Vec<ResolvedTextSpan>,
    text_align: TextAlign,
    overflow: TextOverflow,
    line_height: LineHeight,
    text_indent: f32,
    layout_cache: RefCell<Option<(PreparedLayoutKey, Rc<PreparedLayout>)>>,
    /// Whether the retained v2 recorder can paint this paragraph, which only its spans and its
    /// line box say and which are not changed once it is made: worked out the first time it is
    /// asked, which is on every frame of every text.
    retained_v2_support: std::cell::OnceCell<bool>,
    /// What [`Self::paint_facts`] last worked out, for the layout and scale it was worked out for.
    paint_facts: RefCell<Option<PaintFactsMemo>>,
}

/// What painting a prepared layout needs to know of it, which does not change while the layout and
/// the scale do.
#[derive(Clone, Copy)]
pub(crate) struct PaintFacts {
    /// Whether every measure of the layout is finite and in range, so that it can be painted.
    pub finite: bool,
    /// How far the text spills outside its box: left, top, right, bottom.
    pub outsets: [f32; 4],
}

struct PaintFactsMemo {
    /// The layout the facts are of, held, so that it cannot be another allocation at the same address
    /// that is answered for.
    layout: Rc<PreparedLayout>,
    facts: PaintFacts,
}

#[cfg(test)]
thread_local! {
    static PAINT_FACTS_COMPUTATIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How many times the facts of a layout were worked out and not found remembered, on this thread.
#[cfg(test)]
pub(crate) fn paint_facts_computations() -> usize {
    PAINT_FACTS_COMPUTATIONS.with(std::cell::Cell::get)
}

#[cfg(test)]
pub(crate) fn reset_paint_facts_computations() {
    PAINT_FACTS_COMPUTATIONS.with(|count| count.set(0));
}

fn centered_line_baseline(top: f32, ascent: f32, descent: f32, height: f32) -> f32 {
    top + ascent + (height - ascent - descent).max(0.0) * 0.5
}

impl Paragraph {
    /// Creates a paragraph over already resolved spans.
    #[inline]
    pub fn new(spans: Vec<ResolvedTextSpan>, text_align: TextAlign, overflow: TextOverflow) -> Self {
        Self::with_layout(spans, text_align, overflow, LineHeight::default(), 0.0)
    }

    /// Creates a paragraph with its paragraph-level line-height and first-line
    /// indentation settings.
    #[inline]
    pub fn with_layout(
        spans: Vec<ResolvedTextSpan>,
        text_align: TextAlign,
        overflow: TextOverflow,
        line_height: LineHeight,
        text_indent: f32,
    ) -> Self {
        Self {
            spans,
            text_align,
            overflow,
            line_height,
            text_indent,
            layout_cache: RefCell::new(None),
            retained_v2_support: std::cell::OnceCell::new(),
            paint_facts: RefCell::new(None),
        }
    }

    /// Reports whether the paragraph paints outside its own width and therefore
    /// needs a clip.
    #[inline]
    pub const fn needs_clip(&self) -> bool {
        matches!(self.overflow, TextOverflow::Clip | TextOverflow::Ellipsis)
    }

    /// The rectangle a text that [needs a clip](Self::needs_clip) is clipped to, in a box of
    /// `width` by `height` at `origin`.
    ///
    /// The clip is there for the lines that do not fit. Letters stacked past the first or the
    /// last line belong to a line that does, and are kept.
    pub(crate) fn clip_rect(
        &self,
        layout: &PreparedLayout,
        origin: Vec2d,
        width: f32,
        height: f32,
    ) -> aimer_cupid::utilities::Rect {
        // Boxes that hug a text are rounded.
        const ROUNDING: f32 = 0.5;
        let (mut top, mut bottom) = (0.0_f32, height);
        let fits = layout.size.height <= height + ROUNDING;
        for fragment in &layout.fragments {
            top = top.min(fragment.baseline - fragment.ink.0);
            if fits {
                bottom = bottom.max(fragment.baseline + fragment.ink.1);
            }
        }
        aimer_cupid::utilities::Rect::new(origin.x, origin.y + top, width, bottom - top)
    }

    pub(crate) fn supports_retained_v2_rich_text(&self) -> bool {
        *self
            .retained_v2_support
            .get_or_init(|| self.computes_retained_v2_support())
    }

    fn computes_retained_v2_support(&self) -> bool {
        self.text_indent.is_finite()
            && match self.line_height {
                LineHeight::Normal => true,
                LineHeight::Px(value) | LineHeight::Factor(value) => value.is_finite(),
            }
            && !self.spans.is_empty()
            && self.spans.iter().all(|span| {
                let style = span.style;
                style.letter_spacing.is_finite()
                    && style.word_spacing.is_finite()
                    && style.text_shadow.is_none_or(|shadow| {
                        shadow.offset_x.is_finite() && shadow.offset_y.is_finite() && shadow.blur.is_finite()
                    })
            })
    }

    /// Whether `layout` is finite and what it spills outside its box.
    ///
    /// Asked on every frame by every text the walk visits, and the same until the layout
    /// changes, so it is worked out once: each ask is a comparison of the layout's identity.
    pub(crate) fn paint_facts(&self, layout: &Rc<PreparedLayout>) -> PaintFacts {
        if let Some(memo) = self.paint_facts.borrow().as_ref()
            && Rc::ptr_eq(&memo.layout, layout)
        {
            return memo.facts;
        }
        #[cfg(test)]
        PAINT_FACTS_COMPUTATIONS.with(|count| count.set(count.get() + 1));
        let finite = layout.size.width.is_finite()
            && layout.size.height.is_finite()
            && layout.size.width >= 0.0
            && layout.size.height >= 0.0
            && layout.size.width <= 1_000_000.0
            && layout.size.height <= 1_000_000.0
            && layout.line_heights.iter().all(|height| height.is_finite())
            && layout.fragments.iter().all(|fragment| {
                fragment.x.is_finite()
                    && fragment.baseline.is_finite()
                    && fragment.width.is_finite()
                    && fragment.height.is_finite()
                    && fragment.width >= 0.0
                    && fragment.height >= 0.0
            });
        let facts = PaintFacts {
            finite,
            outsets: if finite { self.paint_outsets(layout) } else { [0.0; 4] },
        };
        *self.paint_facts.borrow_mut() = Some(PaintFactsMemo {
            layout: Rc::clone(layout),
            facts,
        });
        facts
    }

    pub(crate) fn paint_outsets(&self, layout: &PreparedLayout) -> [f32; 4] {
        let mut min_x = 0.0_f32;
        let mut min_y = 0.0_f32;
        let mut max_x = layout.size.width;
        let mut max_y = layout.size.height;

        for fragment in &layout.fragments {
            let style = self.spans[fragment.span_index].style;
            let mut left = fragment.x;
            let mut right = fragment.x + fragment.width;
            if style.font_style == FontStyle::Italic || style.text_decoration.line.contains(TextDecorationLine::ITALIC)
            {
                let overhang = style.font_size.max(1) as f32 * 0.5;
                left -= overhang;
                right += overhang;
            }
            let top = fragment.baseline - fragment.ascent.max(fragment.ink.0);
            let bottom = (fragment.baseline - fragment.ascent + fragment.height).max(fragment.baseline + fragment.ink.1);
            min_x = min_x.min(left);
            min_y = min_y.min(top);
            max_x = max_x.max(right);
            max_y = max_y.max(bottom);

            if let Some(shadow) = style.text_shadow
                && shadow.color.as_u32() >> 24 != 0
            {
                let offset_x = shadow.offset_x;
                let offset_y = shadow.offset_y;
                let blur = shadow.blur.max(0.0);
                min_x = min_x.min(fragment.x + offset_x - blur);
                max_x = max_x.max(fragment.x + fragment.width + offset_x + blur);
                min_y = min_y.min(top + offset_y - blur);
                max_y = max_y.max(bottom + offset_y + blur);
            }
        }

        for decoration in &layout.decorations {
            let fragment = &layout.fragments[decoration.fragment_index];
            let paint = decoration.paint;
            let centers = [
                (paint.lines.contains(TextDecorationLine::UNDERLINE)).then_some(decoration.underline_center),
                (paint.lines.contains(TextDecorationLine::LINE_THROUGH)).then_some(decoration.line_through_center),
                (paint.lines.contains(TextDecorationLine::OVERLINE)).then_some(decoration.overline_center),
            ];
            for center in centers.into_iter().flatten() {
                let top = center - paint.band_height * 0.5;
                min_x = min_x.min(fragment.x);
                max_x = max_x.max(fragment.x + fragment.width);
                min_y = min_y.min(top);
                max_y = max_y.max(top + paint.band_height);
            }
        }

        [
            (-min_x).max(0.0),
            (-min_y).max(0.0),
            (max_x - layout.size.width).max(0.0),
            (max_y - layout.size.height).max(0.0),
        ]
    }

    pub(crate) fn record_retained_v2_backgrounds(
        &self,
        canvas: &Canvas,
        layout: &PreparedLayout,
        origin_offset: Vec2d,
    ) {
        for background in &layout.backgrounds {
            let (red, green, blue, alpha) = background.color.to_rgba();
            let (x, y, width, height) = background.logical_bounds(origin_offset.x, origin_offset.y);
            let rect = aimer_cupid::utilities::Rect::new(x, y, width, height);
            let color = [red, green, blue, alpha];
            if background.radius > 0.0 || background.border_width > 0.0 {
                // A radius past half the height would overlap itself, so it stops at a pill.
                let radius = background.radius.min(rect.height * 0.5);
                let border_color = match background.border_color {
                    Some(c) if background.border_width > 0.0 => {
                        let (br, bg, bb, ba) = c.to_rgba();
                        aimer_cupid::utilities::Color::rgba8(br, bg, bb, ba)
                    }
                    _ => aimer_cupid::utilities::Color::transparent(),
                };
                let border_width = if background.border_color.is_some() {
                    background.border_width
                } else {
                    0.0
                };
                canvas.fill_rect_styled(
                    rect,
                    aimer_cupid::utilities::Color::rgba8(red, green, blue, alpha),
                    [radius; 4],
                    [border_width; 4],
                    border_color,
                    [0.0; 4],
                    aimer_cupid::utilities::Color::transparent(),
                );
            } else {
                canvas.fill_rect(rect, color);
            }
        }
    }

    /// The controllers of the emphases this paragraph draws, in span order.
    pub(crate) fn emphasis_controllers(&self) -> impl Iterator<Item = &aimer_animation::AnimationController> {
        self.spans
            .iter()
            .filter_map(|span| span.emphasis.as_ref().map(|emphasis| &emphasis.controller))
    }

    /// The marks over the emphasised words of this layout, once settled: one for
    /// each shape the words make, and none when nothing here is emphasised. The
    /// words are marked in the colour of the first of them.
    pub(crate) fn emphasis_drawings(&self, layout: &PreparedLayout) -> Vec<Drawing> {
        let Some(emphasis) = self.spans.iter().find_map(|span| span.emphasis.as_ref()) else {
            return Vec::new();
        };
        let marks = Mark::over(
            layout
                .fragments
                .iter()
                .filter(|fragment| self.spans[fragment.span_index].emphasis.is_some())
                .map(|fragment| {
                    let top = fragment.baseline - fragment.ascent;
                    [fragment.x, top, fragment.x + fragment.width, top + fragment.height]
                }),
        );
        let mut drawings: Vec<Drawing> = marks
            .into_iter()
            .map(|mark| Drawing {
                mark,
                runs: Vec::new(),
                color: emphasis.color.to_rgba(),
                peak: emphasis.scale,
                size: (layout.size.width, layout.size.height),
            })
            .collect();
        for (fragment_index, fragment) in layout.fragments.iter().enumerate() {
            let span = &self.spans[fragment.span_index];
            if fragment.text.is_empty() || span.emphasis.is_none() {
                continue;
            }
            // The shape whose lines this text is on.
            let baseline = fragment.baseline;
            let Some(drawing) = drawings.iter_mut().find(|drawing| baseline <= drawing.mark.bounds[3]) else {
                continue;
            };
            let style = span.style;
            let mut push = |text: &str, x: f32, width: Option<f32>| {
                drawing.runs.push(Run {
                    text: std::sync::Arc::from(text),
                    x,
                    width,
                    baseline,
                    font_size: style.font_size.max(1) as f32,
                    font_family: style.font_family,
                    font_style: style.font_style,
                    font_weight: style.font_weight.numeric(),
                    italic: style.font_style == FontStyle::Italic
                        || style.text_decoration.line.contains(TextDecorationLine::ITALIC),
                });
            };
            if style.letter_spacing != 0.0 || style.word_spacing != 0.0 {
                for run in &layout.paint_runs[fragment_index] {
                    push(&fragment.text[run.rendered_range.clone()], run.x, None);
                }
            } else {
                push(&fragment.text, fragment.x, Some(fragment.width));
            }
        }
        drawings
    }

    pub(crate) fn record_retained_v2_foreground(
        &self,
        canvas: &Canvas,
        layout: &PreparedLayout,
        device_scale: f32,
        origin_offset: Vec2d,
        hovered_link: Option<&crate::TextSource>,
        link_hover_color: Option<Color>,
        link_decoration_on_hover: bool,
    ) {
        use aimer_cupid::text_pipeline::TextOverflowMode;
        use aimer_cupid::text_pipeline::TextShadowRequest;
        use aimer_cupid::text_pipeline::text_layout::TextHorizontalAlign;

        for (fragment_index, fragment) in layout.fragments.iter().enumerate() {
            if fragment.text.is_empty() {
                continue;
            }
            let span = &self.spans[fragment.span_index];
            let style = span.style;
            let color = display_color(span, hovered_link, link_hover_color);
            let italic = style.font_style == FontStyle::Italic
                || style.text_decoration.line.contains(TextDecorationLine::ITALIC);
            let shadow = style.text_shadow.and_then(|shadow| {
                if shadow.color.as_u32() >> 24 == 0 {
                    return None;
                }
                let shadow_color: aimer_cupid::utilities::Color = shadow.color.into();
                Some(TextShadowRequest {
                    offset_x: shadow.offset_x,
                    offset_y: shadow.offset_y,
                    blur: shadow.blur.max(0.0),
                    color: shadow_color.to_rgba8(),
                })
            });
            let font_size = style.font_size.max(1) as f32;
            if italic {
                canvas.set_italic(true);
            }
            let mut draw_run = |text: &str, x: f32| {
                // Snap each fragment's local offset to whole device pixels before adding
                // `origin_offset`. The text pipeline snaps each DrawText run's final world
                // position to whole device pixels (`glyph_placement::span_origin`), so
                // rounding the local offset here ensures every fragment in the paragraph
                // rounds in lockstep when the paragraph moves by a fraction of a pixel
                // (e.g. during sidebar resize or smooth scrolling).
                canvas.draw_text_styled(
                    std::sync::Arc::<str>::from(text),
                    aimer_cupid::utilities::Vec2d::new(
                        snap_to_device_pixel(x, device_scale) + origin_offset.x,
                        snap_to_device_pixel(fragment.baseline, device_scale) + origin_offset.y,
                    ),
                    font_size,
                    color.into(),
                    None,
                    None,
                    TextOverflowMode::Clip,
                    TextHorizontalAlign::Left,
                    style.font_family,
                    style.font_style,
                    style.font_weight.numeric(),
                    shadow,
                    true,
                );
            };
            let has_spacing = style.letter_spacing != 0.0 || style.word_spacing != 0.0;
            if has_spacing {
                for run in &layout.paint_runs[fragment_index] {
                    draw_run(&fragment.text[run.rendered_range.clone()], run.x);
                }
            } else {
                draw_run(&fragment.text, fragment.x);
            }
            if italic {
                canvas.set_italic(false);
            }
        }

        for decoration in &layout.decorations {
            let fragment = &layout.fragments[decoration.fragment_index];
            let span = &self.spans[fragment.span_index];
            if !decoration_is_shown(span, hovered_link, link_decoration_on_hover) {
                continue;
            }
            let color = decoration
                .paint
                .dedicated_color
                .unwrap_or_else(|| display_color(span, hovered_link, link_hover_color));
            let paint = decoration.paint;
            // Exclude trailing letter spacing after the last glyph (e.g. an inlay hint gap
            // appended to the final character of an underlined identifier).
            let trailing_spacing = if span.style.letter_spacing.is_finite() && span.style.letter_spacing > 0.0 {
                span.style.letter_spacing
            } else {
                0.0
            };
            let decoration_width = (fragment.width - trailing_spacing).max(0.0);
            let draw_decoration = |center_y: f32| {
                canvas.draw_text_decoration(
                    aimer_cupid::utilities::Rect::new(
                        fragment.x + origin_offset.x,
                        (center_y - paint.band_height / 2.0) + origin_offset.y,
                        decoration_width,
                        paint.band_height,
                    ),
                    color.into(),
                    paint.style.id(),
                    paint.thickness,
                    paint.period,
                );
            };
            if paint.lines.contains(TextDecorationLine::UNDERLINE) {
                draw_decoration(decoration.underline_center);
            }
            if paint.lines.contains(TextDecorationLine::LINE_THROUGH) {
                draw_decoration(decoration.line_through_center);
            }
            if paint.lines.contains(TextDecorationLine::OVERLINE) {
                draw_decoration(decoration.overline_center);
            }
        }
    }

    pub(crate) fn visit_link_fragments(
        &self,
        layout: &PreparedLayout,
        visible_rect: Option<(f32, f32, f32, f32)>,
        mut visit: impl FnMut(&crate::TextSource, &PreparedFragment),
    ) {
        for fragment in &layout.fragments {
            if !vertical_span_is_visible(fragment.baseline - fragment.ascent, fragment.height, visible_rect) {
                continue;
            }
            if let Some(target) = self.spans[fragment.span_index].link.as_ref() {
                visit(target, fragment);
            }
        }
    }

    pub(crate) fn link_at_point(
        &self,
        layout: &PreparedLayout,
        point: Vec2d,
        origin: Vec2d,
    ) -> Option<crate::TextSource> {
        let x = point.x - origin.x;
        let y = point.y - origin.y;
        layout.fragments.iter().find_map(|fragment| {
            let target = self.spans[fragment.span_index].link.as_ref()?;
            let top = fragment.baseline - fragment.ascent;
            (fragment.x <= x && x <= fragment.x + fragment.width && top <= y && y <= top + fragment.height)
                .then(|| target.clone())
        })
    }

    /// The width lines are laid out against, preferring an explicit constraint
    /// over the parent's size.
    pub fn available_width(&self, ctx: &BuildContext) -> f32 {
        if ctx.box_constraint.max_width > 0.0 && ctx.box_constraint.max_width < f32::MAX {
            ctx.box_constraint.max_width
        } else {
            ctx.parent_size.width
        }
    }

    /// Drops the cached layout so the next [`Paragraph::prepare`] recomputes it.
    #[inline]
    pub fn invalidate(&self) {
        self.layout_cache.borrow_mut().take();
    }

    /// Returns the layout for the current width and scale, computing it only
    /// when the cached one no longer applies.
    pub fn prepare(&self, ctx: &BuildContext) -> Rc<PreparedLayout> {
        self.prepare_with_graphemes(ctx, true)
    }

    /// Returns the layout needed by a paint-only caller.
    ///
    /// A single untransformed run already carries source-aware interaction
    /// geometry from the shared shaper. In that case the per-grapheme fallback
    /// boxes used by older selection paths would only repeat every width
    /// measurement. Complex paragraphs only build those boxes when spacing
    /// changes each grapheme's painted position; ordinary rich spans use the
    /// clusters already produced by the shared shaper.
    pub(crate) fn prepare_for_paint(&self, ctx: &BuildContext) -> Rc<PreparedLayout> {
        self.prepare_with_graphemes(ctx, false)
    }

    /// Returns the layout a paint pass needs for `ctx`, laying the text out
    /// when the cache no longer applies.
    ///
    /// A cached layout for the same width, scale and layout generation is
    /// reused whether or not it carries per-grapheme boxes: those only add to
    /// what painting reads. Anything else is computed here. Declining to paint
    /// because the cache was retired (every rebuild advances the layout
    /// generation) would leave the element painting nothing for that frame, so
    /// text disappeared on each step of a window resize.
    pub(crate) fn layout_for_paint(&self, ctx: &BuildContext) -> Rc<PreparedLayout> {
        let width_bits = self.wrap_width(ctx).to_bits();
        let scale_bits = ctx.device_scale.to_bits();
        let layout_generation = text_layout_epoch();
        if let Some((cached, layout)) = self.layout_cache.borrow().as_ref()
            && cached.width_bits == width_bits
            && cached.scale_bits == scale_bits
            && cached.layout_generation == layout_generation
        {
            return Rc::clone(layout);
        }
        self.prepare_for_paint(ctx)
    }

    fn prepare_with_graphemes(&self, ctx: &BuildContext, include_graphemes: bool) -> Rc<PreparedLayout> {
        let width = self.wrap_width(ctx);
        let key = PreparedLayoutKey {
            width_bits: width.to_bits(),
            scale_bits: ctx.device_scale.to_bits(),
            layout_generation: text_layout_epoch(),
            include_graphemes,
        };
        if let Some((cached_key, layout)) = self.layout_cache.borrow().as_ref()
            && cached_key.answers(&key)
        {
            return Rc::clone(layout);
        }

        let layout = Rc::new(self.compute_layout(ctx, include_graphemes));
        *self.layout_cache.borrow_mut() = Some((key, Rc::clone(&layout)));
        layout
    }

    fn wrap_width(&self, ctx: &BuildContext) -> f32 {
        if matches!(self.overflow, TextOverflow::Wrap | TextOverflow::Ellipsis) {
            self.available_width(ctx)
        } else {
            0.0
        }
    }

    /// Returns the Aimer-owned source geometry for the simple selectable
    /// paragraph shape that can be represented by one shared font run.
    ///
    /// Rich spans, transformed text, custom line boxes, spacing, alignment,
    /// and ellipsis use the composed paragraph geometry below; this fast path
    /// preserves the single-run shaping result for the common case.
    pub(crate) fn aimer_interaction_layout(
        &self,
        ctx: &BuildContext,
    ) -> Option<Rc<aimer_cupid::text_layout::TextInteractionLayout>> {
        let [span] = self.spans.as_slice() else {
            return None;
        };
        let style = span.style;
        // The shaped run would shape the source of a box as text.
        if span.inline_box.is_some()
            || self.text_indent != 0.0
            || !matches!(self.line_height, LineHeight::Normal)
            || !matches!(self.text_align, TextAlign::TopLeft)
            || !matches!(self.overflow, TextOverflow::Clip | TextOverflow::Wrap)
            || style.text_transform != TextTransform::None
            || style.letter_spacing != 0.0
            || style.word_spacing != 0.0
        {
            return None;
        }

        Some(ctx.canvas.layout_text_styled_shared(
            &span.text,
            style.font_size.max(1) as f32,
            self.wrap_width(ctx),
            style.font_family,
            style.font_style,
            style.font_weight.numeric(),
        ))
    }

    /// Composes the paragraph's source-aware interaction view from the same
    /// fragments used for painting. This is the fallback for paragraph
    /// features that cannot be represented by one unmodified Aimer run.
    #[allow(clippy::too_many_arguments)]
    fn composed_aimer_interaction_layout(
        &self,
        ctx: &BuildContext,
        fragments: &[PreparedFragment],
        graphemes: &[GraphemeBox],
        line_breaks: &[PreparedLineBreak],
        line_heights: &[f32],
        line_top: &[f32],
        line_ascent: &[f32],
        line_descent: &[f32],
        line_width: &[f32],
        width: f32,
        height: f32,
    ) -> aimer_cupid::text_layout::TextInteractionLayout {
        use aimer_cupid::text_layout::{
            ParagraphMetrics, TextCluster, TextInteractionLayout, TextLine, TextWritingMode,
        };

        let text = self.spans.iter().map(|span| span.text.as_ref()).collect::<String>();
        let baseline_for_line = |line: usize| {
            centered_line_baseline(
                line_top[line],
                line_ascent[line],
                line_descent[line],
                line_heights[line],
            )
        };
        let mut clusters = Vec::with_capacity(graphemes.len() + line_breaks.len());
        let mut grapheme_cursor = 0;
        for (fragment_index, fragment) in fragments.iter().enumerate() {
            if self.spans[fragment.span_index].inline_box.is_some() {
                // One cluster for the whole source of the box: the caret can stand
                // before it or after it, and a click on it lands on the nearer end.
                if let Some(source_range) = fragment.source_range.clone() {
                    push_composed_cluster(
                        &mut clusters,
                        TextCluster {
                            text_range: source_range,
                            line_index: fragment.line,
                            level: unicode_bidi::Level::ltr(),
                            start_x: fragment.x,
                            end_x: fragment.x + fragment.width,
                            start_y: baseline_for_line(fragment.line),
                            end_y: baseline_for_line(fragment.line),
                            y: line_top[fragment.line],
                            height: line_heights[fragment.line],
                        },
                    );
                }
                continue;
            }
            if fragment.text.is_empty() {
                continue;
            }
            while grapheme_cursor < graphemes.len() && graphemes[grapheme_cursor].fragment_index < fragment_index {
                grapheme_cursor += 1;
            }
            let grapheme_start = grapheme_cursor;
            while grapheme_cursor < graphemes.len() && graphemes[grapheme_cursor].fragment_index == fragment_index {
                grapheme_cursor += 1;
            }
            let fragment_graphemes = &graphemes[grapheme_start..grapheme_cursor];
            let style = self.spans[fragment.span_index].style;
            let fragment_layout = ctx.canvas.layout_text_styled_shared(
                &fragment.text,
                style.font_size.max(1) as f32,
                0.0,
                style.font_family,
                style.font_style,
                style.font_weight.numeric(),
            );
            let fragment_scale = if fragment_layout.metrics.width > 0.0 {
                fragment.width / fragment_layout.metrics.width
            } else {
                1.0
            };
            let has_spacing = style.letter_spacing.is_finite()
                && style.word_spacing.is_finite()
                && (style.letter_spacing != 0.0 || style.word_spacing != 0.0);

            if has_spacing {
                for grapheme in fragment_graphemes {
                    let level = fragment_layout
                        .clusters
                        .iter()
                        .find(|cluster| {
                            cluster.text_range.start <= grapheme.rendered_range.start
                                && grapheme.rendered_range.end <= cluster.text_range.end
                        })
                        .map_or_else(unicode_bidi::Level::ltr, |cluster| cluster.level);
                    let (start_x, end_x) = if level.is_rtl() {
                        (grapheme.x + grapheme.width, grapheme.x)
                    } else {
                        (grapheme.x, grapheme.x + grapheme.width)
                    };
                    push_composed_cluster(
                        &mut clusters,
                        TextCluster {
                            text_range: grapheme.source_range.clone(),
                            line_index: fragment.line,
                            level,
                            start_x,
                            end_x,
                            start_y: baseline_for_line(fragment.line),
                            end_y: baseline_for_line(fragment.line),
                            y: line_top[fragment.line],
                            height: line_heights[fragment.line],
                        },
                    );
                }
                continue;
            }

            let mut mapped_cluster = false;
            for cluster in &fragment_layout.clusters {
                let Some(source_range) = source_range_for_rendered_range(fragment, &cluster.text_range) else {
                    continue;
                };
                if source_range.start == source_range.end {
                    continue;
                }
                mapped_cluster = true;
                push_composed_cluster(
                    &mut clusters,
                    TextCluster {
                        text_range: source_range,
                        line_index: fragment.line,
                        level: cluster.level,
                        start_x: fragment.x + cluster.start_x * fragment_scale,
                        end_x: fragment.x + cluster.end_x * fragment_scale,
                        start_y: baseline_for_line(fragment.line),
                        end_y: baseline_for_line(fragment.line),
                        y: line_top[fragment.line],
                        height: line_heights[fragment.line],
                    },
                );
            }

            // Keep interaction usable if a compatibility canvas cannot expose
            // clusters for a fragment even though it can measure and paint it.
            if !mapped_cluster {
                for grapheme in fragment_graphemes {
                    push_composed_cluster(
                        &mut clusters,
                        TextCluster {
                            text_range: grapheme.source_range.clone(),
                            line_index: fragment.line,
                            level: unicode_bidi::Level::ltr(),
                            start_x: grapheme.x,
                            end_x: grapheme.x + grapheme.width,
                            start_y: baseline_for_line(fragment.line),
                            end_y: baseline_for_line(fragment.line),
                            y: line_top[fragment.line],
                            height: line_heights[fragment.line],
                        },
                    );
                }
            }
        }

        // Where the text of each line ends: the end of the last cluster on it that has
        // any width. Searching the clusters backwards for it, line by line, walks past
        // every cluster of the lines after it, which for a long note is quadratic.
        let mut text_end = Vec::<Option<f32>>::new();
        for cluster in &clusters {
            record_text_end(&mut text_end, cluster);
        }
        for line_break in line_breaks {
            let x = text_end.get(line_break.line).copied().flatten().unwrap_or(line_break.x);
            let before = clusters.len();
            push_composed_cluster(
                &mut clusters,
                TextCluster {
                    text_range: line_break.source_range.clone(),
                    line_index: line_break.line,
                    level: unicode_bidi::Level::ltr(),
                    start_x: x,
                    end_x: x,
                    start_y: baseline_for_line(line_break.line),
                    end_y: baseline_for_line(line_break.line),
                    y: line_break.y,
                    height: line_break.height,
                },
            );
            // A break that merged into the cluster before it can have moved its end.
            if clusters.len() == before
                && let Some(merged) = clusters.last()
            {
                record_text_end(&mut text_end, merged);
            }
        }

        let line_count = line_heights.len().max(1);
        let mut line_ranges = vec![None; line_count];
        for cluster in &clusters {
            if cluster.text_range.start != cluster.text_range.end {
                merge_line_source_range(&mut line_ranges, cluster.line_index, &cluster.text_range);
            }
        }
        let mut hard_breaks = vec![false; line_count];
        for line_break in line_breaks {
            merge_line_source_range(&mut line_ranges, line_break.line, &line_break.source_range);
            if let Some(hard_break) = hard_breaks.get_mut(line_break.line) {
                *hard_break = true;
            }
        }

        let mut previous_end = 0;
        let lines = (0..line_count)
            .map(|line| {
                let text_range = line_ranges[line].take().unwrap_or(previous_end..previous_end);
                previous_end = text_range.end;
                let ascent_for_line = line_ascent.get(line).copied().unwrap_or(0.0);
                let descent_for_line = line_descent.get(line).copied().unwrap_or(0.0);
                let line_box_gap =
                    (line_heights.get(line).copied().unwrap_or(0.0) - ascent_for_line - descent_for_line).max(0.0);
                TextLine {
                    text_range,
                    glyph_range: 0..0,
                    baseline: centered_line_baseline(
                        line_top.get(line).copied().unwrap_or(0.0),
                        ascent_for_line,
                        descent_for_line,
                        line_heights.get(line).copied().unwrap_or(0.0),
                    ),
                    width: line_width.get(line).copied().unwrap_or(0.0),
                    ascent: ascent_for_line,
                    descent: -descent_for_line,
                    line_gap: line_box_gap,
                    hard_break: hard_breaks.get(line).copied().unwrap_or(false),
                }
            })
            .collect::<Vec<_>>();

        let ascent = line_ascent.iter().copied().fold(0.0, f32::max);
        let descent = -line_descent.iter().copied().fold(0.0, f32::max);
        let line_gap = (0..line_count)
            .map(|line| {
                (line_heights.get(line).copied().unwrap_or(0.0)
                    - line_ascent.get(line).copied().unwrap_or(0.0)
                    - line_descent.get(line).copied().unwrap_or(0.0))
                .max(0.0)
            })
            .fold(0.0, f32::max);
        let line_height = line_heights.iter().copied().fold(0.0, f32::max);
        TextInteractionLayout {
            text,
            lines: track(lines),
            clusters: track(clusters),
            metrics: ParagraphMetrics {
                width,
                height,
                ascent,
                descent,
                line_gap,
                line_height,
                line_count,
            },
            origin_x: 0.0,
            origin_y: 0.0,
            writing_mode: TextWritingMode::HorizontalTb,
        }
    }

    fn compute_layout(&self, ctx: &BuildContext, include_graphemes: bool) -> PreparedLayout {
        // A long paragraph is laid out in chunks of hard lines, most of which an edit
        // leaves as they were: see [`chunks`].
        if let Some(layout) = self.compute_chunked(ctx, include_graphemes) {
            return layout;
        }
        self.compute_layout_whole(ctx, include_graphemes, false)
    }

    /// Lays the whole paragraph out in one pass.
    ///
    /// `force_composed` builds the interaction geometry from the paragraph's own
    /// fragments even when a single span could use the shared shaper's: a chunk of a
    /// many-span paragraph is laid out as the paragraph would lay it out, whatever
    /// share of the spans it holds.
    fn compute_layout_whole(
        &self,
        ctx: &BuildContext,
        include_graphemes: bool,
        force_composed: bool,
    ) -> PreparedLayout {
        let wrap_width = self.wrap_width(ctx);
        let first_line_indent = (if self.text_indent.is_finite() {
            self.text_indent
        } else {
            0.0
        });
        // Boxes come from the app, so unusable numbers are repaired first.
        let sanitized_spans;
        let spans: &[ResolvedTextSpan] = if self.spans.iter().any(|span| span.inline_box.is_some()) {
            sanitized_spans = self
                .spans
                .iter()
                .map(|span| {
                    let mut span = span.clone();
                    span.inline_box = span.inline_box.map(crate::InlineBox::sanitized);
                    span
                })
                .collect::<Vec<_>>();
            &sanitized_spans
        } else {
            &self.spans
        };
        let mut layout = layout_resolved_spans_with_indent(spans, wrap_width, first_line_indent, |text, style| {
            let font_size = style.font_size.max(1) as f32;
            ctx.canvas.measure_text_styled(
                text,
                font_size,
                style.font_family,
                style.font_style,
                style.font_weight.numeric(),
            )
        });
        if matches!(self.overflow, TextOverflow::Ellipsis) {
            ellipsize_first_line(&mut layout, spans, wrap_width, |text, style| {
                adjusted_width(text, style, &mut |text, style| {
                    ctx.canvas.measure_text_styled(
                        text,
                        style.font_size.max(1) as f32,
                        style.font_family,
                        style.font_style,
                        style.font_weight.numeric(),
                    )
                })
            });
        }

        let mut line_ascent = vec![0.0_f32; layout.line_count];
        let mut line_descent = vec![0.0_f32; layout.line_count];
        let mut line_gap = vec![0.0_f32; layout.line_count];
        let mut line_font_size = vec![0.0_f32; layout.line_count];
        let mut line_width = vec![0.0_f32; layout.line_count];
        for fragment in &layout.fragments {
            if let Some(inline_box) = spans[fragment.span_index].inline_box {
                // A box sits `baseline` above the text baseline and hangs the
                // rest of its height below it, so it raises the line instead of
                // being measured as text.
                line_ascent[fragment.line] = line_ascent[fragment.line].max(inline_box.baseline);
                line_descent[fragment.line] = line_descent[fragment.line].max(inline_box.height - inline_box.baseline);
                line_width[fragment.line] = line_width[fragment.line].max(fragment.x + fragment.width);
                continue;
            }
            let style = self.spans[fragment.span_index].style;
            let metrics = ctx.canvas.measure_text_metrics_styled(
                &fragment.text,
                style.font_size.max(1) as f32,
                0.0,
                style.font_family,
                style.font_style,
                style.font_weight.numeric(),
            );
            line_ascent[fragment.line] = line_ascent[fragment.line].max(metrics.ascent);
            line_descent[fragment.line] = line_descent[fragment.line].max(-metrics.descent);
            line_gap[fragment.line] = line_gap[fragment.line].max(metrics.line_gap);
            line_font_size[fragment.line] = line_font_size[fragment.line].max(style.font_size.max(1) as f32);
            line_width[fragment.line] = line_width[fragment.line].max(fragment.x + fragment.width);
        }
        for line_break in &layout.line_breaks {
            let style = self.spans[line_break.span_index].style;
            let metrics = ctx.canvas.measure_text_metrics_styled(
                " ",
                style.font_size.max(1) as f32,
                0.0,
                style.font_family,
                style.font_style,
                style.font_weight.numeric(),
            );
            for line in line_break.line..=(line_break.line + 1).min(layout.line_count - 1) {
                line_ascent[line] = line_ascent[line].max(metrics.ascent);
                line_descent[line] = line_descent[line].max(-metrics.descent);
                line_gap[line] = line_gap[line].max(metrics.line_gap);
            }
        }

        let natural_line_heights = (0..layout.line_count)
            .map(|line| line_ascent[line] + line_descent[line] + line_gap[line])
            .collect::<Vec<_>>();
        let line_heights = natural_line_heights
            .iter()
            .enumerate()
            .map(|(line, natural)| self.resolved_line_height(*natural, line_font_size[line]))
            .collect::<Vec<_>>();
        let mut line_top = vec![0.0; layout.line_count];
        for line in 1..layout.line_count {
            line_top[line] = line_top[line - 1] + line_heights[line - 1];
        }
        let height = layout
            .line_count
            .checked_sub(1)
            .map(|last| line_top[last] + line_heights[last])
            .unwrap_or(0.0);
        let natural_width = line_width.iter().copied().fold(0.0, f32::max);
        let width = if matches!(self.overflow, TextOverflow::Wrap) {
            wrap_width
        } else {
            natural_width
        };

        let fragments = layout
            .fragments
            .into_iter()
            .map(|fragment| {
                let line_offset = self.line_offset(width, line_width[fragment.line]);
                let style = self.spans[fragment.span_index].style;
                let ink = ctx.canvas.stacked_ink_extent_styled(
                    &fragment.text,
                    style.font_size.max(1) as f32,
                    style.font_family,
                    style.font_style,
                    style.font_weight.numeric(),
                );
                PreparedFragment {
                    ink,
                    span_index: fragment.span_index,
                    text: fragment.text,
                    source_range: fragment.source_range,
                    rendered_source_ranges: track(fragment.rendered_source_ranges),
                    line: fragment.line,
                    x: fragment.x + line_offset,
                    baseline: centered_line_baseline(
                        line_top[fragment.line],
                        line_ascent[fragment.line],
                        line_descent[fragment.line],
                        line_heights[fragment.line],
                    ),
                    width: fragment.width,
                    height: line_ascent[fragment.line] + line_descent[fragment.line],
                    ascent: line_ascent[fragment.line],
                    descent: line_descent[fragment.line],
                }
            })
            .collect::<Vec<_>>();
        let decorations = prepare_decorations(&fragments, &self.spans, ctx.device_scale);
        let aimer_interaction = if force_composed {
            None
        } else {
            self.aimer_interaction_layout(ctx)
        };
        let needs_graphemes = include_graphemes
            || fragments.iter().any(|fragment| {
                let style = self.spans[fragment.span_index].style;
                style.letter_spacing.is_finite()
                    && style.word_spacing.is_finite()
                    && (style.letter_spacing != 0.0 || style.word_spacing != 0.0)
            });
        let (graphemes, paint_runs) = if needs_graphemes {
            self.measure_graphemes(ctx, &fragments)
        } else {
            (Vec::new(), vec![Vec::new(); fragments.len()])
        };
        let backgrounds = prepare_background_runs(&fragments, &self.spans);
        let line_breaks = layout
            .line_breaks
            .into_iter()
            .map(|line_break| {
                let line_offset = self.line_offset(width, line_width[line_break.line]);
                let x = line_width[line_break.line] + line_offset;
                PreparedLineBreak {
                    source_range: line_break.source_range,
                    line: line_break.line,
                    x,
                    y: line_top[line_break.line],
                    hit_width: (width - x).max(1.0),
                    selection_width: 1.0,
                    height: line_heights[line_break.line],
                }
            })
            .collect::<Vec<_>>();

        let aimer_interaction = aimer_interaction.or_else(|| {
            Some(Rc::new(self.composed_aimer_interaction_layout(
                ctx,
                &fragments,
                &graphemes,
                &line_breaks,
                &line_heights,
                &line_top,
                &line_ascent,
                &line_descent,
                &line_width,
                width,
                height,
            )))
        });

        PreparedLayout {
            fragments: track(fragments),
            decorations: track(decorations),
            graphemes: track(graphemes),
            paint_runs: paint_runs.into_iter().map(track).collect_tracked(),
            backgrounds: track(backgrounds),
            line_breaks: track(line_breaks),
            line_heights: track(line_heights),
            size: ResolvedSize { width, height },
            aimer_interaction,
        }
    }

    fn resolved_line_height(&self, natural: f32, font_size: f32) -> f32 {
        let requested = match self.line_height {
            LineHeight::Normal => natural,
            LineHeight::Px(value) if value.is_finite() => value,
            LineHeight::Factor(value) if value.is_finite() => value * font_size,
            LineHeight::Px(_) | LineHeight::Factor(_) => natural,
        };
        requested.max(natural).max(0.0)
    }

    fn line_offset(&self, width: f32, line_width: f32) -> f32 {
        match self.text_align {
            TextAlign::TopCenter | TextAlign::MidCenter | TextAlign::BotCenter => (width - line_width) / 2.0,
            TextAlign::TopRight | TextAlign::MidRight | TextAlign::BotRight => width - line_width,
            _ => 0.0,
        }
    }

    /// Whether a line is placed by the width of the paragraph, as one that is centred or set to the
    /// right is. The others start where the paragraph does, whatever its width.
    fn aligns_within_width(&self) -> bool {
        !matches!(
            self.text_align,
            TextAlign::TopLeft | TextAlign::MidLeft | TextAlign::BotLeft
        )
    }

    fn measure_graphemes(
        &self,
        ctx: &BuildContext,
        fragments: &[PreparedFragment],
    ) -> (Vec<GraphemeBox>, Vec<Vec<PreparedTextRun>>) {
        let mut graphemes = Vec::new();
        let mut paint_runs = vec![Vec::new(); fragments.len()];
        for (fragment_index, fragment) in fragments.iter().enumerate() {
            let style = self.spans[fragment.span_index].style;
            let font_size = style.font_size.max(1) as f32;
            let mut x = fragment.x;
            let rendered_graphemes = fragment.text.graphemes(true).collect::<Vec<_>>();
            for (index, (offset, grapheme)) in fragment.text.grapheme_indices(true).enumerate() {
                let width =
                    adjusted_grapheme_advance(grapheme, &style, index, rendered_graphemes.len(), &mut |text, style| {
                        ctx.canvas.measure_text_styled(
                            text,
                            font_size,
                            style.font_family,
                            style.font_style,
                            style.font_weight.numeric(),
                        )
                    });
                paint_runs[fragment_index].push(PreparedTextRun {
                    rendered_range: offset..offset + grapheme.len(),
                    x,
                });
                let source_range = if fragment.rendered_source_ranges.is_empty() {
                    fragment
                        .source_range
                        .as_ref()
                        .map(|range| range.start + offset..range.start + offset + grapheme.len())
                } else {
                    fragment.rendered_source_ranges.get(index).cloned()
                };
                let Some(source_range) = source_range else {
                    x += width;
                    continue;
                };
                graphemes.push(GraphemeBox {
                    source_range,
                    fragment_index,
                    rendered_range: offset..offset + grapheme.len(),
                    x,
                    width,
                });
                x += width;
            }
        }
        (graphemes, paint_runs)
    }
}

fn source_range_for_rendered_range(fragment: &PreparedFragment, rendered_range: &Range<usize>) -> Option<Range<usize>> {
    if rendered_range.start >= rendered_range.end {
        return None;
    }

    if fragment.rendered_source_ranges.is_empty() {
        let source_range = fragment.source_range.as_ref()?;
        let start = source_range.start.checked_add(rendered_range.start)?;
        let end = source_range.start.checked_add(rendered_range.end)?;
        return (end <= source_range.end).then_some(start..end);
    }

    let mut source_start = usize::MAX;
    let mut source_end = 0;
    for (index, (offset, grapheme)) in fragment.text.grapheme_indices(true).enumerate() {
        let grapheme_end = offset + grapheme.len();
        if offset >= rendered_range.end || grapheme_end <= rendered_range.start {
            continue;
        }
        let Some(source_range) = fragment.rendered_source_ranges.get(index) else {
            continue;
        };
        source_start = source_start.min(source_range.start);
        source_end = source_end.max(source_range.end);
    }
    (source_start != usize::MAX).then_some(source_start..source_end)
}

/// Notes where `cluster` ends its line, if it has any width, so that the last such
/// cluster of a line is the one remembered. See where the line breaks are placed.
fn record_text_end(text_end: &mut Vec<Option<f32>>, cluster: &aimer_cupid::text_layout::TextCluster) {
    if cluster.start_x == cluster.end_x {
        return;
    }
    if text_end.len() <= cluster.line_index {
        text_end.resize(cluster.line_index + 1, None);
    }
    text_end[cluster.line_index] = Some(cluster.end_x);
}

fn push_composed_cluster(
    clusters: &mut Vec<aimer_cupid::text_layout::TextCluster>,
    cluster: aimer_cupid::text_layout::TextCluster,
) {
    if let Some(previous) = clusters.last_mut()
        && previous.line_index == cluster.line_index
        && previous.text_range == cluster.text_range
        && previous.level == cluster.level
    {
        if previous.level.is_rtl() {
            previous.start_x = previous.start_x.max(cluster.start_x);
            previous.end_x = previous.end_x.min(cluster.end_x);
        } else {
            previous.start_x = previous.start_x.min(cluster.start_x);
            previous.end_x = previous.end_x.max(cluster.end_x);
        }
        previous.y = previous.y.min(cluster.y);
        previous.height = previous.height.max(cluster.height);
    } else {
        clusters.push(cluster);
    }
}

fn merge_line_source_range(line_ranges: &mut [Option<Range<usize>>], line: usize, source_range: &Range<usize>) {
    let Some(line_range) = line_ranges.get_mut(line) else {
        return;
    };
    if let Some(line_range) = line_range {
        line_range.start = line_range.start.min(source_range.start);
        line_range.end = line_range.end.max(source_range.end);
    } else {
        *line_range = Some(source_range.clone());
    }
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use aimer_style::{LineHeight, TextDecoration, TextDecorationLine, TextDecorationStyle, TextStyle};
    use aimer_widget::base::{BuildContext, Color};

    use super::{Paragraph, PreparedLayoutKey, decoration_is_shown, display_color};
    use crate::text_span::ResolvedTextSpan;

    #[test]
    fn a_layout_with_grapheme_boxes_answers_a_request_that_does_not_need_them() {
        let key = |include_graphemes| PreparedLayoutKey {
            width_bits: 100f32.to_bits(),
            scale_bits: 1f32.to_bits(),
            layout_generation: 7,
            include_graphemes,
        };

        assert!(key(true).answers(&key(true)));
        assert!(key(true).answers(&key(false)), "the boxes only add to the layout");
        assert!(key(false).answers(&key(false)));
        assert!(!key(false).answers(&key(true)), "the boxes are missing");
        assert!(!key(true).answers(&PreparedLayoutKey {
            width_bits: 90f32.to_bits(),
            ..key(true)
        }));
        assert!(!key(true).answers(&PreparedLayoutKey {
            layout_generation: 8,
            ..key(true)
        }));
    }

    #[test]
    fn a_decoration_of_a_link_that_is_shown_only_on_hover_is_drawn_while_the_pointer_is_on_that_link() {
        let hovered = crate::TextSource::from("https://aimer.dev");
        let other = crate::TextSource::from("https://aimer.dev/other");
        let span = |link: Option<&crate::TextSource>| ResolvedTextSpan {
            link: link.cloned(),
            ..ResolvedTextSpan::plain(Rc::from("text"), TextStyle::default())
        };
        let (linked, elsewhere, plain) = (span(Some(&hovered)), span(Some(&other)), span(None));

        // Without the option every decoration is drawn, as it always was.
        for span in [&linked, &elsewhere, &plain] {
            assert!(decoration_is_shown(span, None, false));
            assert!(decoration_is_shown(span, Some(&hovered), false));
        }
        // With it, the decoration of a link waits for the pointer, and only for that link: another link, and what is not a link, keep theirs.
        assert!(
            !decoration_is_shown(&linked, None, true),
            "the pointer is not on a link"
        );
        assert!(decoration_is_shown(&linked, Some(&hovered), true), "it is on this one");
        assert!(!decoration_is_shown(&elsewhere, Some(&hovered), true), "and on another");
        assert!(
            decoration_is_shown(&plain, None, true),
            "an underline of words that are no link is theirs"
        );
        assert!(decoration_is_shown(&plain, Some(&hovered), true));
    }

    #[test]
    fn hovered_link_uses_the_configured_color_only_for_its_spans() {
        let hovered = crate::TextSource::from("https://aimer.dev");
        let hover_color = Color::Hex(0x388BFD);
        let linked = ResolvedTextSpan {
            emphasis: None,
            text: crate::TextSource::from("Aimer"),
            style: TextStyle::new().color(Color::Hex(0x0969DA)),
            link: Some(hovered.clone()),
            inline_box: None,
            background_radius: None,
            background_inset: None,
            background_outset: None,
            border_color: None,
            border_width: None,
        };
        let plain = ResolvedTextSpan::plain(Rc::from(" docs"), TextStyle::default());

        assert_eq!(display_color(&linked, Some(&hovered), Some(hover_color)), hover_color);
        assert_eq!(
            display_color(&plain, Some(&hovered), Some(hover_color)),
            plain.style.color
        );
        assert_eq!(display_color(&plain, None, Some(hover_color)), plain.style.color);
    }

    #[test]
    fn line_height_resolves_natural_absolute_and_factor_forms() {
        let paragraph = super::Paragraph::with_layout(
            Vec::new(),
            aimer_style::TextAlign::TopLeft,
            aimer_style::TextOverflow::Clip,
            aimer_style::LineHeight::Px(40.0),
            0.0,
        );
        assert_eq!(paragraph.resolved_line_height(20.0, 16.0), 40.0);

        let factor = super::Paragraph::with_layout(
            Vec::new(),
            aimer_style::TextAlign::TopLeft,
            aimer_style::TextOverflow::Clip,
            aimer_style::LineHeight::Factor(1.5),
            0.0,
        );
        assert_eq!(factor.resolved_line_height(20.0, 16.0), 24.0);

        let normal = super::Paragraph::new(
            Vec::new(),
            aimer_style::TextAlign::TopLeft,
            aimer_style::TextOverflow::Clip,
        );
        assert_eq!(normal.resolved_line_height(20.0, 16.0), 20.0);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn prepared_layout_caches_decoration_geometry_per_fragment() {
        use aimer_attribute::{ResolvedSize, Vec2d};
        use aimer_canvas::{FrameCanvas, InnerCanvas};
        use aimer_style::{TextAlign, TextOverflow};
        use aimer_widget::base::{BuildContext, WindowHandle};

        let inner = InnerCanvas::new();
        let canvas = FrameCanvas::new(&inner);
        let runtime = tokio::runtime::Builder::new_current_thread().build().unwrap();
        let context = BuildContext::new(
            canvas,
            ResolvedSize {
                width: 200.0,
                height: 100.0,
            },
            1.0,
            Vec2d::default(),
            Vec2d::default(),
            WindowHandle::headless(winit::dpi::PhysicalSize::new(200, 100), 1.0),
            runtime.handle().clone(),
        );
        let paragraph = Paragraph::with_layout(
            vec![ResolvedTextSpan::plain(
                Rc::from("first\nsecond"),
                TextStyle::new().font_size(16).text_decoration(
                    TextDecoration::new()
                        .line(TextDecorationLine::UNDERLINE | TextDecorationLine::OVERLINE)
                        .style(TextDecorationStyle::Dashed)
                        .thickness(2.0)
                        .offset(1.0),
                ),
            )],
            TextAlign::TopLeft,
            TextOverflow::Clip,
            LineHeight::Px(40.0),
            0.0,
        );

        let first = paragraph.prepare(&context);
        let second = paragraph.prepare(&context);

        assert!(Rc::ptr_eq(&first, &second));
        assert_eq!(first.decorations.len(), 2);
        assert_eq!(first.decorations[0].fragment_index, 0);
        assert_eq!(first.decorations[1].fragment_index, 1);
        assert_eq!(first.decorations[0].paint.style, TextDecorationStyle::Dashed);
        assert_eq!(first.decorations[0].paint.thickness, 2.0);
        assert_eq!(first.decorations[0].paint.offset, 1.0);
        assert!((first.decorations[1].underline_center - first.decorations[0].underline_center - 40.0).abs() < 0.001);
    }

    /// A windowed list corrects the extent it reported every time a row it had
    /// only guessed at is painted, and tells the containers above it through
    /// `notify_extent_changed`. A paragraph's layout depends on its width, scale
    /// and fonts and on no container's extent, so every visible row laid its text
    /// out again for each row that scrolled in. Anything that can change the text
    /// itself still retires it.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_prepared_layout_survives_an_extent_correction_but_not_a_layout_invalidation() {
        use aimer_attribute::{ResolvedSize, Vec2d};
        use aimer_canvas::{FrameCanvas, InnerCanvas};
        use aimer_style::{TextAlign, TextOverflow};
        use aimer_widget::base::{BuildContext, WindowHandle};

        let inner = InnerCanvas::new();
        let canvas = FrameCanvas::new(&inner);
        let runtime = tokio::runtime::Builder::new_current_thread().build().unwrap();
        let context = BuildContext::new(
            canvas,
            ResolvedSize {
                width: 200.0,
                height: 100.0,
            },
            1.0,
            Vec2d::default(),
            Vec2d::default(),
            WindowHandle::headless(winit::dpi::PhysicalSize::new(200, 100), 1.0),
            runtime.handle().clone(),
        );
        let paragraph = Paragraph::new(
            vec![ResolvedTextSpan::plain(
                Rc::from("some words to lay out"),
                TextStyle::new().font_size(16),
            )],
            TextAlign::TopLeft,
            TextOverflow::Wrap,
        );

        let first = paragraph.prepare(&context);
        aimer_widget::notify_extent_changed();
        let after_correction = paragraph.prepare(&context);
        assert!(
            Rc::ptr_eq(&first, &after_correction),
            "an extent correction laid the text out again"
        );

        aimer_widget::notify_layout_changed();
        let after_invalidation = paragraph.prepare(&context);
        assert!(
            !Rc::ptr_eq(&first, &after_invalidation),
            "a layout invalidation kept a layout made before it"
        );
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn decorations_resolve_the_hover_color_when_recorded() {
        use aimer_attribute::{ResolvedSize, Vec2d};
        use aimer_canvas::{Canvas, FrameCanvas, InnerCanvas};
        use aimer_cupid::draw_cmd::{DrawCommand, Rect, RenderTree};
        use aimer_style::{TextAlign, TextDecoration, TextDecorationLine, TextOverflow};
        use aimer_widget::base::WindowHandle;

        let inner = InnerCanvas::new();
        let canvas = FrameCanvas::new(&inner);
        let runtime = tokio::runtime::Builder::new_current_thread().build().unwrap();
        let context = BuildContext::new(
            canvas,
            ResolvedSize {
                width: 200.0,
                height: 100.0,
            },
            1.0,
            Vec2d::default(),
            Vec2d::default(),
            WindowHandle::headless(winit::dpi::PhysicalSize::new(200, 100), 1.0),
            runtime.handle().clone(),
        );
        let target = crate::TextSource::from("target");
        let paragraph = Paragraph::with_layout(
            vec![ResolvedTextSpan {
                emphasis: None,
                text: crate::TextSource::from("link"),
                style: TextStyle::new().text_decoration(TextDecoration::new().line(TextDecorationLine::UNDERLINE)),
                link: Some(target.clone()),
                inline_box: None,
                background_radius: None,
                background_inset: None,
                background_outset: None,
                border_color: None,
                border_width: None,
            }],
            TextAlign::TopLeft,
            TextOverflow::Wrap,
            LineHeight::Normal,
            0.0,
        );
        let layout = paragraph.prepare(&context);

        let decoration_color = |hover: Color| {
            let tree = RenderTree::new();
            let root = tree.add_root(Rect::new(0.0, 0.0, 200.0, 100.0)).unwrap();
            let retained = tree.context(root).unwrap();
            context.with_local_v2_paint_context(retained, |context| {
                let canvas = Canvas::of(context);
                paragraph.record_retained_v2_foreground(
                    &canvas,
                    &layout,
                    1.0,
                    Vec2d::default(),
                    Some(&target),
                    Some(hover),
                    false,
                );
            });
            tree.draw_list_snapshot(root)
                .unwrap()
                .commands
                .iter()
                .find_map(|command| match command {
                    DrawCommand::DrawTextDecoration { color, .. } => Some(*color),
                    _ => None,
                })
                .expect("the decorated paragraph should emit a decoration")
        };

        let red = Color::Rgba(255, 0, 0, 255);
        let blue = Color::Rgba(0, 0, 255, 255);
        let expected_red: aimer_cupid::utilities::Color = red.into();
        let expected_blue: aimer_cupid::utilities::Color = blue.into();
        assert_eq!(decoration_color(red).to_array(), expected_red.to_array());
        assert_eq!(decoration_color(blue).to_array(), expected_blue.to_array());

        // The underline that waits for the pointer is not in what is drawn until the pointer is on the link.
        let decorations_drawn = |hovered: Option<&crate::TextSource>, on_hover_only: bool| {
            let tree = RenderTree::new();
            let root = tree.add_root(Rect::new(0.0, 0.0, 200.0, 100.0)).unwrap();
            let retained = tree.context(root).unwrap();
            context.with_local_v2_paint_context(retained, |context| {
                let canvas = Canvas::of(context);
                paragraph.record_retained_v2_foreground(
                    &canvas,
                    &layout,
                    1.0,
                    Vec2d::default(),
                    hovered,
                    None,
                    on_hover_only,
                );
            });
            tree.draw_list_snapshot(root)
                .unwrap()
                .commands
                .iter()
                .filter(|command| matches!(command, DrawCommand::DrawTextDecoration { .. }))
                .count()
        };
        assert_eq!(decorations_drawn(None, false), 1, "as it always was");
        assert_eq!(decorations_drawn(None, true), 0, "the pointer is not on the link");
        assert_eq!(decorations_drawn(Some(&target), true), 1, "and now it is");
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn explicit_line_height_controls_every_line_box_and_final_height() {
        use aimer_attribute::{ResolvedSize, Vec2d};
        use aimer_canvas::{FrameCanvas, InnerCanvas};
        use aimer_style::{TextAlign, TextOverflow};
        use aimer_widget::base::{BuildContext, WindowHandle};

        let inner = InnerCanvas::new();
        let canvas = FrameCanvas::new(&inner);
        let runtime = tokio::runtime::Builder::new_current_thread().build().unwrap();
        let context = BuildContext::new(
            canvas,
            ResolvedSize {
                width: 200.0,
                height: 100.0,
            },
            1.0,
            Vec2d::default(),
            Vec2d::default(),
            WindowHandle::headless(winit::dpi::PhysicalSize::new(200, 100), 1.0),
            runtime.handle().clone(),
        );
        let paragraph = Paragraph::with_layout(
            vec![ResolvedTextSpan::plain(
                Rc::from("first\nsecond"),
                TextStyle::new().font_size(16),
            )],
            TextAlign::TopLeft,
            TextOverflow::Clip,
            LineHeight::Px(40.0),
            0.0,
        );

        let layout = paragraph.prepare(&context);

        assert_eq!(layout.line_heights, vec![40.0, 40.0]);
        assert_eq!(layout.size.height, 80.0);
        let baseline_step = layout.fragments[1].baseline - layout.fragments[0].baseline;
        assert!(
            (baseline_step - 40.0).abs() < 1e-3,
            "baselines are {baseline_step} apart, expected 40"
        );
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn aimer_interaction_composes_rich_spacing_transform_and_line_box_geometry() {
        use aimer_attribute::{ResolvedSize, Vec2d};
        use aimer_canvas::{FrameCanvas, InnerCanvas};
        use aimer_cupid::text_layout::TextWritingMode;
        use aimer_style::{TextAlign, TextOverflow, TextTransform};
        use aimer_widget::base::{BuildContext, WindowHandle};

        let inner = InnerCanvas::new();
        let canvas = FrameCanvas::new(&inner);
        let runtime = tokio::runtime::Builder::new_current_thread().build().unwrap();
        let context = BuildContext::new(
            canvas,
            ResolvedSize {
                width: 200.0,
                height: 100.0,
            },
            1.0,
            Vec2d::default(),
            Vec2d::default(),
            WindowHandle::headless(winit::dpi::PhysicalSize::new(200, 100), 1.0),
            runtime.handle().clone(),
        );
        let paragraph = Paragraph::with_layout(
            vec![
                ResolvedTextSpan::plain(Rc::from("ab "), TextStyle::new().font_size(16).letter_spacing(1.0)),
                ResolvedTextSpan::plain(
                    Rc::from("ß"),
                    TextStyle::new().font_size(16).text_transform(TextTransform::Uppercase),
                ),
            ],
            TextAlign::TopCenter,
            TextOverflow::Wrap,
            LineHeight::Px(40.0),
            4.0,
        );

        let layout = paragraph.prepare(&context);
        let interaction = layout
            .aimer_interaction
            .as_ref()
            .expect("complex paragraphs must use the shared interaction layout");

        assert_eq!(interaction.text, "ab ß");
        assert_eq!(interaction.writing_mode, TextWritingMode::HorizontalTb);
        assert_eq!(interaction.lines.len(), 1);
        assert_eq!(interaction.metrics.line_count, 1);
        assert!((interaction.metrics.height - layout.size.height).abs() < 0.001);
        assert!(interaction.clusters.iter().all(|cluster| {
            cluster.start_y == cluster.end_y
                && interaction
                    .lines
                    .get(cluster.line_index)
                    .is_some_and(|line| cluster.start_y == line.baseline)
        }));
        assert!(
            interaction
                .clusters
                .iter()
                .any(|cluster| { cluster.text_range == (0..1) && cluster.height == layout.line_heights[0] })
        );
        assert!(interaction.clusters.iter().any(|cluster| cluster.text_range == (3..5)));
        assert!(
            interaction
                .clusters
                .iter()
                .filter(|cluster| cluster.text_range == (3..5))
                .count()
                == 1
        );
        assert!(
            interaction
                .clusters
                .first()
                .is_some_and(|cluster| cluster.start_x > 0.0)
        );
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn aimer_interaction_ellipsis_stops_at_the_visible_source_boundary() {
        use aimer_attribute::{ResolvedSize, Vec2d};
        use aimer_canvas::{FrameCanvas, InnerCanvas};
        use aimer_style::{TextAlign, TextOverflow};
        use aimer_widget::base::{BuildContext, WindowHandle};

        let inner = InnerCanvas::new();
        let canvas = FrameCanvas::new(&inner);
        let runtime = tokio::runtime::Builder::new_current_thread().build().unwrap();
        let context = BuildContext::new(
            canvas,
            ResolvedSize {
                width: 80.0,
                height: 100.0,
            },
            1.0,
            Vec2d::default(),
            Vec2d::default(),
            WindowHandle::headless(winit::dpi::PhysicalSize::new(80, 100), 1.0),
            runtime.handle().clone(),
        );
        let paragraph = Paragraph::with_layout(
            vec![ResolvedTextSpan::plain(
                Rc::from("hello world this is a long paragraph"),
                TextStyle::new().font_size(16),
            )],
            TextAlign::TopLeft,
            TextOverflow::Ellipsis,
            LineHeight::Normal,
            0.0,
        );

        let layout = paragraph.prepare(&context);
        let interaction = layout
            .aimer_interaction
            .as_ref()
            .expect("ellipsis must use the shared interaction layout");

        assert_eq!(interaction.lines.len(), 1);
        assert!(interaction.lines[0].text_range.end < interaction.text.len());
        assert!(
            interaction
                .caret_geometry(interaction.lines[0].text_range.end)
                .is_some()
        );
        assert!(
            interaction
                .clusters
                .iter()
                .all(|cluster| cluster.text_range.end <= interaction.lines[0].text_range.end)
        );
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn aimer_interaction_composes_hard_breaks_across_spans() {
        use aimer_attribute::{ResolvedSize, Vec2d};
        use aimer_canvas::{FrameCanvas, InnerCanvas};
        use aimer_style::{TextAlign, TextOverflow};
        use aimer_widget::base::{BuildContext, WindowHandle};

        let inner = InnerCanvas::new();
        let canvas = FrameCanvas::new(&inner);
        let runtime = tokio::runtime::Builder::new_current_thread().build().unwrap();
        let context = BuildContext::new(
            canvas,
            ResolvedSize {
                width: 200.0,
                height: 100.0,
            },
            1.0,
            Vec2d::default(),
            Vec2d::default(),
            WindowHandle::headless(winit::dpi::PhysicalSize::new(200, 100), 1.0),
            runtime.handle().clone(),
        );
        let paragraph = Paragraph::with_layout(
            vec![
                ResolvedTextSpan::plain(Rc::from("first\n"), TextStyle::new().font_size(16)),
                ResolvedTextSpan::plain(Rc::from("second"), TextStyle::new().font_size(20)),
            ],
            TextAlign::TopLeft,
            TextOverflow::Clip,
            LineHeight::Px(40.0),
            0.0,
        );

        let layout = paragraph.prepare(&context);
        let interaction = layout
            .aimer_interaction
            .as_ref()
            .expect("hard-break paragraphs must use the shared interaction layout");

        assert_eq!(interaction.lines.len(), 2);
        assert!(
            interaction
                .clusters
                .iter()
                .any(|cluster| cluster.text_range == (5..6) && cluster.start_x == cluster.end_x)
        );
        assert_eq!(interaction.lines[0].text_range, 0..6);
        assert_eq!(interaction.lines[1].text_range, 6..12);
        assert!(interaction.lines[0].hard_break);
        assert!(!interaction.lines[1].hard_break);
        let first_y = interaction
            .clusters
            .iter()
            .find(|cluster| cluster.line_index == 0 && cluster.start_x != cluster.end_x)
            .map(|cluster| cluster.y)
            .unwrap();
        let second_y = interaction
            .clusters
            .iter()
            .find(|cluster| cluster.line_index == 1 && cluster.start_x != cluster.end_x)
            .map(|cluster| cluster.y)
            .unwrap();
        assert_eq!(second_y - first_y, 40.0);
        assert_eq!(interaction.line_index_at_y(first_y + 39.0), Some(0));
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn paint_layout_keeps_shared_interaction_without_grapheme_boxes() {
        use aimer_attribute::{ResolvedSize, Vec2d};
        use aimer_canvas::{FrameCanvas, InnerCanvas};
        use aimer_style::{TextAlign, TextOverflow};
        use aimer_widget::base::WindowHandle;

        let inner = InnerCanvas::new();
        let canvas = FrameCanvas::new(&inner);
        let runtime = tokio::runtime::Builder::new_current_thread().build().unwrap();
        let context = BuildContext::new(
            canvas,
            ResolvedSize {
                width: 200.0,
                height: 100.0,
            },
            1.0,
            Vec2d::default(),
            Vec2d::default(),
            WindowHandle::headless(winit::dpi::PhysicalSize::new(200, 100), 1.0),
            runtime.handle().clone(),
        );
        let paragraph = Paragraph::new(
            vec![ResolvedTextSpan::plain(
                Rc::from("paint-only paragraph"),
                TextStyle::new().font_size(16),
            )],
            TextAlign::TopLeft,
            TextOverflow::Wrap,
        );

        let paint_layout = paragraph.prepare_for_paint(&context);

        assert!(paint_layout.aimer_interaction.is_some());
        assert!(paint_layout.graphemes.is_empty());
        assert_eq!(paint_layout.paint_runs.len(), paint_layout.fragments.len());
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn paint_layout_skips_graphemes_for_unspaced_rich_spans() {
        use aimer_attribute::{ResolvedSize, Vec2d};
        use aimer_canvas::{FrameCanvas, InnerCanvas};
        use aimer_style::{FontStyle, FontWeight, TextAlign, TextOverflow};
        use aimer_widget::base::WindowHandle;

        let inner = InnerCanvas::new();
        let canvas = FrameCanvas::new(&inner);
        let runtime = tokio::runtime::Builder::new_current_thread().build().unwrap();
        let context = BuildContext::new(
            canvas,
            ResolvedSize {
                width: 200.0,
                height: 100.0,
            },
            1.0,
            Vec2d::default(),
            Vec2d::default(),
            WindowHandle::headless(winit::dpi::PhysicalSize::new(200, 100), 1.0),
            runtime.handle().clone(),
        );
        let paragraph = Paragraph::new(
            vec![
                ResolvedTextSpan::plain(Rc::from("plain rich span"), TextStyle::new().font_size(16)),
                ResolvedTextSpan::plain(
                    Rc::from(" with emphasis"),
                    TextStyle::new()
                        .font_size(16)
                        .font_style(FontStyle::Italic)
                        .font_weight(FontWeight::Bold),
                ),
            ],
            TextAlign::TopLeft,
            TextOverflow::Wrap,
        );

        let paint_layout = paragraph.prepare_for_paint(&context);
        let interaction = paint_layout
            .aimer_interaction
            .as_ref()
            .expect("rich spans must retain interaction geometry");

        assert!(paint_layout.graphemes.is_empty());
        assert!(paint_layout.paint_runs.iter().all(Vec::is_empty));
        assert_eq!(interaction.text, "plain rich span with emphasis");
        assert!(!interaction.clusters.is_empty());
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn cached_grapheme_boxes_reproduce_the_measured_widths() {
        use aimer_attribute::{ResolvedSize, Vec2d};
        use aimer_canvas::{FrameCanvas, InnerCanvas};
        use aimer_style::{TextAlign, TextOverflow};
        use aimer_widget::base::{BuildContext, WindowHandle};

        use super::Paragraph;

        let inner = InnerCanvas::new();
        let canvas = FrameCanvas::new(&inner);
        let runtime = tokio::runtime::Builder::new_current_thread().build().unwrap();
        let context = BuildContext::new(
            canvas,
            ResolvedSize {
                width: 200.0,
                height: 100.0,
            },
            1.0,
            Vec2d::default(),
            Vec2d::default(),
            WindowHandle::headless(winit::dpi::PhysicalSize::new(200, 100), 1.0),
            runtime.handle().clone(),
        );
        let paragraph = Paragraph::new(
            vec![ResolvedTextSpan::plain(
                Rc::from("héllo"),
                TextStyle::new().font_size(20),
            )],
            TextAlign::TopLeft,
            TextOverflow::Clip,
        );

        let layout = paragraph.prepare(&context);

        let fragment = &layout.fragments[0];
        assert_eq!(layout.graphemes.len(), 5);
        assert_eq!(layout.graphemes[0].source_range, 0..1);
        assert_eq!(layout.graphemes[1].source_range, 1..3);
        assert_eq!(layout.graphemes[0].x, fragment.x);
        for boxes in layout.graphemes.windows(2) {
            assert!((boxes[0].x + boxes[0].width - boxes[1].x).abs() < 0.01);
        }
        let measured = layout.graphemes.iter().map(|grapheme| grapheme.width).sum::<f32>();
        assert!((measured - fragment.width).abs() < 1.0);
    }

    #[cfg(not(target_arch = "wasm32"))]
    mod stacked_letters {
        //! Khmer writes consonants under each other, and a syllable is one piece.

        use std::rc::Rc;

        use aimer_attribute::{ResolvedSize, Vec2d};
        use aimer_canvas::{FrameCanvas, InnerCanvas};
        use aimer_style::{TextAlign, TextOverflow, TextStyle};
        use aimer_widget::base::{BuildContext, WindowHandle};

        use super::super::{Paragraph, PreparedLayout, geometry};
        use crate::text_span::ResolvedTextSpan;

        /// "basket", three syllables: the middle one has two legs.
        const BASKET: &str = "ក\u{1793}\u{17d2}\u{178f}\u{17d2}\u{179a}ក";

        fn prepared(text: &str, width: f32, style: TextStyle) -> Rc<PreparedLayout> {
            let inner = InnerCanvas::new();
            let runtime = tokio::runtime::Builder::new_current_thread()
                .build()
                .expect("a runtime starts");
            let context = BuildContext::new(
                FrameCanvas::new(&inner),
                ResolvedSize { width, height: 100.0 },
                1.0,
                Vec2d::default(),
                Vec2d::default(),
                WindowHandle::headless(winit::dpi::PhysicalSize::new(200, 100), 1.0),
                runtime.handle().clone(),
            );
            Paragraph::new(
                vec![ResolvedTextSpan::plain(Rc::from(text), style)],
                TextAlign::TopLeft,
                TextOverflow::Wrap,
            )
            .prepare(&context)
        }

        #[test]
        fn letter_spacing_goes_between_syllables() {
            let plain = prepared(BASKET, 400.0, TextStyle::new().font_size(20));
            let spaced = prepared(BASKET, 400.0, TextStyle::new().font_size(20).letter_spacing(5.0));

            let painted: Vec<&str> = spaced.paint_runs[0]
                .iter()
                .map(|run| &BASKET[run.rendered_range.clone()])
                .collect();
            assert_eq!(painted, ["ក", "\u{1793}\u{17d2}\u{178f}\u{17d2}\u{179a}", "ក"]);
            // The width of the glyphs that are drawn, and not the one that was measured.
            let drawn = plain.aimer_interaction.as_ref().expect("the text is shaped").metrics.width;
            let added = spaced.fragments[0].width - drawn;
            assert!((added - 10.0).abs() < 0.1, "two gaps of 5, not {added}");
        }

        #[test]
        fn a_selection_covers_the_syllables_it_touches() {
            for spacing in [0.0, 5.0] {
                let layout = prepared(BASKET, 400.0, TextStyle::new().font_size(20).letter_spacing(spacing));
                let boxes = &layout.graphemes;
                assert_eq!(boxes.len(), 3, "one box a syllable at spacing {spacing}");
                if spacing == 0.0 {
                    let drawn = layout.aimer_interaction.as_ref().expect("the text is shaped");
                    assert_eq!(drawn.clusters.len(), 3);
                    for (shown, cluster) in boxes.iter().zip(&drawn.clusters) {
                        assert_eq!(shown.source_range, cluster.text_range);
                        assert!((shown.x - cluster.start_x).abs() < 0.1, "{} is drawn at {}", shown.x, cluster.start_x);
                        assert!((shown.x + shown.width - cluster.end_x).abs() < 0.1);
                    }
                }
                let end = boxes[2].x + boxes[2].width;
                assert!(
                    (end - layout.fragments[0].width).abs() < 0.1,
                    "the boxes end at {end}, the text at {}",
                    layout.fragments[0].width
                );

                // From the middle of the second syllable to its end.
                let runs = geometry::selection_runs(&layout, 9..18, None, 1.0);
                assert_eq!(runs.len(), 1);
                assert!((runs[0].x - boxes[1].x).abs() <= 1.0);
                assert!((runs[0].width - boxes[1].width).abs() <= 2.0);
            }
        }

        #[test]
        fn legs_below_the_line_are_not_clipped() {
            let style = TextStyle::new().font_size(36).letter_spacing(5.0);
            let clip = |text: &str, fitting: bool| {
                let layout = prepared(text, 400.0, style);
                let height = layout.size.height * if fitting { 1.0 } else { 0.5 };
                let paragraph = Paragraph::new(Vec::new(), TextAlign::TopLeft, TextOverflow::Clip);
                let rect = paragraph.clip_rect(&layout, Vec2d::default(), 400.0, height);
                (rect.y + rect.height - height, layout)
            };

            let (spill, layout) = clip(BASKET, true);
            let fragment = &layout.fragments[0];
            assert!(fragment.ink.1 > fragment.descent, "the second leg is below the descent");
            assert!((spill - (fragment.baseline + fragment.ink.1 - layout.size.height)).abs() < 0.01);
            assert!(spill > 0.0);
            let paragraph = Paragraph::new(
                vec![ResolvedTextSpan::plain(Rc::from(BASKET), style)],
                TextAlign::TopLeft,
                TextOverflow::Clip,
            );
            assert!((paragraph.paint_outsets(&layout)[3] - spill).abs() < 0.01, "what is painted is repainted");

            assert_eq!(clip(BASKET, false).0, 0.0, "a box too low for the text still cuts it");
            assert_eq!(clip("gypsy", true).0, 0.0, "other text stays in its line");
        }

        #[test]
        fn a_line_does_not_break_inside_a_syllable() {
            let text = BASKET.repeat(6);
            for width in 20..90 {
                let layout = prepared(&text, width as f32, TextStyle::new().font_size(20));
                assert!(layout.fragments.len() > 1, "wrapped at {width}");
                for fragment in &layout.fragments {
                    assert!(
                        !fragment.text.ends_with('\u{17d2}'),
                        "a line at {width} ends inside a syllable: {:?}",
                        fragment.text
                    );
                }
            }
        }
    }

    mod inline_boxes {
        //! A box reserved in a line: the paragraph resolves its height.

        use std::rc::Rc;

        use aimer_attribute::{ResolvedSize, Vec2d};
        use aimer_canvas::{FrameCanvas, InnerCanvas};
        use aimer_style::{TextAlign, TextOverflow, TextStyle};
        use aimer_widget::base::{BuildContext, WindowHandle};

        use super::super::Paragraph;
        use crate::text_span::{InlineBox, ResolvedTextSpan};

        /// Runs `check` with a headless context at device scale `scale`.
        fn with_context<R>(scale: f32, check: impl FnOnce(&BuildContext) -> R) -> R {
            let inner = InnerCanvas::new();
            let canvas = FrameCanvas::new(&inner);
            let runtime = tokio::runtime::Builder::new_current_thread().build().unwrap();
            let context = BuildContext::new(
                canvas,
                ResolvedSize {
                    width: 400.0,
                    height: 200.0,
                },
                scale,
                Vec2d::default(),
                Vec2d::default(),
                WindowHandle::headless(winit::dpi::PhysicalSize::new(400, 200), 1.0),
                runtime.handle().clone(),
            );
            check(&context)
        }

        fn text(source: &str) -> ResolvedTextSpan {
            ResolvedTextSpan::plain(Rc::from(source), TextStyle::new().font_size(16))
        }

        fn boxed(source: &str, inline_box: InlineBox) -> ResolvedTextSpan {
            let mut span = text(source);
            span.inline_box = Some(inline_box);
            span
        }

        fn paragraph(spans: Vec<ResolvedTextSpan>) -> Paragraph {
            Paragraph::new(spans, TextAlign::TopLeft, TextOverflow::Wrap)
        }

        #[test]
        fn a_box_taller_than_the_text_raises_its_line_and_the_paragraph() {
            with_context(1.0, |context| {
                let natural = paragraph(vec![text("abcd")]).prepare(context).line_heights[0];

                let layout =
                    paragraph(vec![text("ab"), boxed("XYZ", InlineBox::new(20.0, 40.0)), text("cd")]).prepare(context);

                assert_eq!(layout.line_heights.len(), 1);
                assert!(
                    layout.line_heights[0] >= 40.0,
                    "the line is as tall as the box: {}",
                    layout.line_heights[0]
                );
                assert!(layout.line_heights[0] > natural + 10.0);
                assert_eq!(layout.size.height, layout.line_heights[0]);
            });
        }

        #[test]
        fn the_box_takes_its_width_in_the_line_and_draws_no_text() {
            with_context(1.0, |context| {
                let layout =
                    paragraph(vec![text("ab"), boxed("XYZ", InlineBox::new(20.0, 40.0)), text("cd")]).prepare(context);

                let (before, boxed, after) = (&layout.fragments[0], &layout.fragments[1], &layout.fragments[2]);
                assert!(boxed.text.is_empty(), "the source of a box is not painted");
                assert_eq!(boxed.width, 20.0);
                assert!((boxed.x - before.width).abs() < 0.01);
                assert!((after.x - (boxed.x + 20.0)).abs() < 0.01);
            });
        }

        #[test]
        fn a_box_on_the_baseline_rises_above_it_and_text_sits_on_it() {
            with_context(1.0, |context| {
                let layout = paragraph(vec![text("ab"), boxed("XYZ", InlineBox::new(20.0, 40.0))]).prepare(context);

                assert!(
                    layout.fragments[0].baseline >= 40.0 - 0.01,
                    "the text baseline is below the box top: {}",
                    layout.fragments[0].baseline
                );
            });
        }

        #[test]
        fn a_baseline_offset_lets_the_box_hang_below_the_text() {
            with_context(1.0, |context| {
                // 40 tall, 30 above the baseline and 10 below it.
                let layout = paragraph(vec![
                    text("ab"),
                    boxed("XYZ", InlineBox::new(20.0, 40.0).baseline(30.0)),
                ])
                .prepare(context);

                let baseline = layout.fragments[0].baseline;
                assert!((baseline - 30.0).abs() < 0.5 || baseline > 30.0, "{baseline}");
                assert!(
                    layout.line_heights[0] >= 40.0 - 0.01,
                    "30 above and 10 below the baseline is at least 40"
                );
                assert!(
                    layout.line_heights[0] < 40.0 + 12.0,
                    "and no taller than the text's own descent allows"
                );
            });
        }

        #[test]
        fn a_line_height_in_pixels_is_as_tall_on_every_device() {
            for scale in [1.0, 1.5, 2.0, 3.0] {
                with_context(scale, |context| {
                    let layout = Paragraph::with_layout(
                        vec![text("first\nsecond")],
                        TextAlign::TopLeft,
                        TextOverflow::Wrap,
                        aimer_style::LineHeight::Px(40.0),
                        0.0,
                    )
                    .prepare(context);
                    assert_eq!(layout.line_heights, vec![40.0, 40.0], "at {scale}");
                });
            }
        }

        #[test]
        fn a_box_is_as_large_on_every_device() {
            with_context(2.0, |context| {
                let layout = paragraph(vec![text("ab"), boxed("XYZ", InlineBox::new(20.0, 40.0))]).prepare(context);

                assert_eq!(layout.fragments[1].width, 20.0);
                assert!((40.0 - 0.01..80.0).contains(&layout.line_heights[0]));
            });
        }

        #[test]
        fn a_box_the_line_cannot_hold_moves_to_the_next_line_whole() {
            with_context(1.0, |context| {
                let mut spans = vec![
                    text("some words to fill the line "),
                    boxed("XYZ", InlineBox::new(390.0, 30.0)),
                ];
                spans.push(text("end"));
                let layout = paragraph(spans).prepare(context);

                let boxed = &layout.fragments[1];
                assert_eq!(boxed.line, 1);
                assert_eq!(boxed.x, 0.0);
                assert_eq!(layout.line_heights.len(), 3, "the box has a line of its own");
            });
        }

        #[test]
        fn the_interaction_layout_covers_a_box_with_one_cluster() {
            with_context(1.0, |context| {
                let layout =
                    paragraph(vec![text("ab"), boxed("XYZ", InlineBox::new(20.0, 40.0)), text("cd")]).prepare(context);
                let interaction = layout.aimer_interaction.as_ref().expect("the paragraph is interactive");
                let boxed = &layout.fragments[1];

                let cluster = interaction
                    .clusters
                    .iter()
                    .find(|cluster| cluster.text_range == (2..5))
                    .expect("one cluster for the whole box");
                assert!((cluster.start_x - boxed.x).abs() < 0.01 && (cluster.end_x - (boxed.x + 20.0)).abs() < 0.01);
                assert_eq!(interaction.text, "abXYZcd");

                let start = interaction
                    .caret_geometry(2)
                    .expect("the caret can stand before the box");
                let end = interaction.caret_geometry(5).expect("and after it");
                assert!((start.x - boxed.x).abs() < 0.01);
                assert!((end.x - (boxed.x + 20.0)).abs() < 0.01);
                assert_eq!(
                    interaction.caret_geometry(3).map(|caret| caret.offset),
                    None,
                    "but not inside it"
                );
            });
        }

        #[test]
        fn a_click_on_a_box_lands_on_the_nearer_end() {
            with_context(1.0, |context| {
                let layout =
                    paragraph(vec![text("ab"), boxed("XYZ", InlineBox::new(20.0, 40.0)), text("cd")]).prepare(context);
                let interaction = layout.aimer_interaction.as_ref().unwrap();
                let boxed = &layout.fragments[1];
                let y = interaction.lines[0].baseline - 4.0;

                assert_eq!(interaction.hit_test(boxed.x + 3.0, y), Some(2));
                assert_eq!(interaction.hit_test(boxed.x + 17.0, y), Some(5));
            });
        }

        #[test]
        fn a_paragraph_that_is_only_a_box_is_still_laid_out_as_one() {
            with_context(1.0, |context| {
                let layout = paragraph(vec![boxed("XYZ", InlineBox::new(20.0, 40.0))]).prepare(context);

                assert_eq!(layout.fragments.len(), 1);
                assert_eq!(layout.fragments[0].width, 20.0);
                assert!(layout.size.height >= 40.0);
                let interaction = layout.aimer_interaction.as_ref().unwrap();
                assert!(interaction.clusters.iter().any(|cluster| cluster.text_range == (0..3)));
            });
        }

        #[test]
        fn unusable_numbers_are_repaired() {
            with_context(1.0, |context| {
                let layout =
                    paragraph(vec![text("a"), boxed("X", InlineBox::new(f32::NAN, -5.0)), text("b")]).prepare(context);

                assert_eq!(layout.fragments[1].width, 0.0);
                assert!(layout.size.height.is_finite() && layout.size.height > 0.0);
            });
        }

        // The defect this guards: syntax-highlighted lines emit one DrawText per token.
        // If each fragment's fractional local x is added to the paragraph's origin before
        // the text pipeline rounds to whole device pixels, moving the paragraph by a
        // fraction of a pixel (e.g. resizing a sidebar) makes tokens cross the 0.5 boundary
        // at different times and jitter against each other by 1-2 px.
        #[test]
        fn multi_fragment_spacing_stays_stable_across_fractional_origin_shifts() {
            use aimer_cupid::draw_cmd::DrawCommand;

            with_context(2.0, |context| {
                // Fractional inline-box widths guarantee distinct fractional fragment.x values.
                let para = paragraph(vec![
                    boxed("A", InlineBox::new(10.15, 16.0)),
                    text("pub "),
                    boxed("B", InlineBox::new(10.35, 16.0)),
                    text("enum "),
                    boxed("C", InlineBox::new(10.2, 16.0)),
                    text("Error"),
                ]);
                let layout = para.prepare(context);
                let scale = context.device_scale;

                let painted_xs = |origin_x: f32| -> Vec<f32> {
                    use aimer_cupid::draw_cmd::RenderTree;
                    use aimer_cupid::utilities::Rect;

                    let tree = RenderTree::new();
                    let root = tree.add_root(Rect::new(0.0, 0.0, 400.0, 100.0)).expect("root node");
                    let retained = tree.context(root).expect("root context");
                    context.with_local_v2_paint_context(retained, |ctx| {
                        let canvas = super::super::Canvas::of(ctx);
                        para.record_retained_v2_foreground(
                            &canvas,
                            &layout,
                            1.0,
                            Vec2d { x: origin_x, y: 0.0 },
                            None,
                            None,
                            false,
                        );
                    });
                    tree.draw_list_snapshot(root)
                        .expect("draw list")
                        .commands
                        .iter()
                        .filter_map(|cmd| match cmd {
                            DrawCommand::DrawText { position, .. } => Some(position.x.round()),
                            _ => None,
                        })
                        .collect()
                };

                let base = painted_xs(0.0);
                assert!(base.len() >= 3, "expected multiple DrawText fragments, got {base:?}");
                let base_deltas: Vec<f32> = base.iter().map(|&x| x - base[0]).collect();

                for step in 1..=20 {
                    let origin_x = step as f32 * 0.07;
                    let xs = painted_xs(origin_x);
                    let deltas: Vec<f32> = xs.iter().map(|&x| x - xs[0]).collect();
                    assert_eq!(
                        deltas, base_deltas,
                        "fragment spacing drifted at origin_x={origin_x}: {xs:?} vs base {base:?}"
                    );
                }
            });
        }
    }
}
