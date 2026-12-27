use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use aimer_attribute::Vec2d;
use aimer_attribute::size::ResolvedSize;
use aimer_cupid::text_pipeline::text_layout::TextHorizontalAlign;
use aimer_macro::Rebuildable;
use aimer_style::*;
use aimer_utils::debug;
use aimer_widget::base::BuildContext;
use aimer_widget::{TextOverflowMode, *};

use super::{ellipsis, plain_chunks};
use crate::TextSource;
use crate::paragraph::Paragraph;
use crate::paragraph::geometry::{DecorationPaint, prepare_decoration_paint};
use crate::styled_range::{StyledRange, resolve_ranges};
use crate::text_span::ResolvedTextSpan;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PlainDecorationCacheKey {
    width_bits: u32,
    height_bits: u32,
    scale_bits: u32,
    font_size_bits: u32,
    layout_generation: u64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct PlainDecorationLine {
    x: f32,
    width: f32,
    underline_center: f32,
    line_through_center: f32,
    overline_center: f32,
}

struct PlainDecorationCache {
    key: PlainDecorationCacheKey,
    paint: DecorationPaint,
    lines: Vec<PlainDecorationLine>,
}

#[derive(Default)]
struct RawTextAuxCache {
    paragraph: Option<Paragraph>,
    plain_decorations: Option<PlainDecorationCache>,
    /// The parent size, as `[width, height]` bits, the text was last recorded
    /// against. See [`RawTextWidget::paint_needs_recording`].
    recorded_parent_size: Option<[u32; 2]>,
    /// How far from the node's origin the last recording put the text, in
    /// logical pixels. See [`Drawable::painted_offset`]. Only a debug build can
    /// be inspected, so only it records this.
    #[cfg(debug_assertions)]
    painted_offset: (f32, f32),
    /// What [`RawTextWidget::local_v2_paragraph_paint_data`] last worked out, and what it was
    /// worked out from.
    paragraph_paint: Option<ParagraphPaintMemo>,
    shortened: Option<ShortenedMemo>,
}

/// What [`RawTextWidget::shortened`] last worked out: nothing, for a text that fits.
struct ShortenedMemo {
    /// The width the text was given, as bits, and the generation of the fonts it was measured with.
    key: (u32, u64),
    shown: Option<Arc<str>>,
}

/// The paint data of a paragraph, kept for the layout, scale and box it was derived for. The layout
/// it holds is the one asked for again by identity, so it cannot be another one that is
/// answered for: a layout that is dropped is not given to another allocation while this holds it.
struct ParagraphPaintMemo {
    /// The scale, the width laid out against and the height placed in, as bits.
    key: [u32; 3],
    paint: Rc<LocalV2ParagraphPaint>,
}

#[cfg(test)]
thread_local! {
    static PARAGRAPH_PAINT_COMPUTATIONS: Cell<usize> = const { Cell::new(0) };
}

/// How many times a paragraph's paint data was derived and not found remembered, on this thread.
#[cfg(test)]
fn paragraph_paint_computations() -> usize {
    PARAGRAPH_PAINT_COMPUTATIONS.with(Cell::get)
}

#[cfg(test)]
fn reset_paragraph_paint_computations() {
    PARAGRAPH_PAINT_COMPUTATIONS.with(|count| count.set(0));
}

/// Low-level element that lays out and paints one run of text.
///
/// [`crate::Text`] is the usual constructor. Direct construction requires
/// callers to provide a fresh [`LayoutCache`] and typeface slot in addition to
/// the text, style, and alignment.
#[derive(Rebuildable)]
pub struct RawTextWidget {
    pub text: TextSource,
    pub text_style: TextStyle,
    pub text_align: TextAlign,
    pub line_height: LineHeight,
    pub text_indent: f32,
    /// Optional per-range overrides of `text_style`, as byte ranges into
    /// `text`.
    ///
    /// Ranges restyle the text without changing which characters are shaped, so
    /// a colour, background or decoration leaves the glyph positions alone. The
    /// list is repaired rather than validated: see [`StyledRange`]. `None` and an
    /// empty list are the plain single-run text.
    pub ranges: Option<Rc<[StyledRange]>>,
    pub cache: LayoutCache,
    pub _typeface: Cell<Option<()>>,
}

struct LocalV2TextPaint {
    width: f32,
    height: f32,
    font_size: f32,
    baseline: f32,
    overflow: TextOverflowMode,
    horizontal_align: TextHorizontalAlign,
    origin_offset: Vec2d,
    /// Where alignment puts the glyphs in the box, in logical pixels.
    aligned: (f32, f32),
    /// What is drawn when the text does not fit and ends in an ellipsis.
    shortened: Option<Arc<str>>,
}

struct LocalV2ParagraphPaint {
    layout: Rc<crate::paragraph::PreparedLayout>,
    width: f32,
    height: f32,
    /// What is painted outside the text's own box, where alignment puts it included.
    node_outsets: [f32; 4],
    outsets: [f32; 4],
    vertical_offset: f32,
    /// See [`LocalV2TextPaint::aligned`]. The paragraph recorder leaves an unwrapped text at the
    /// left whatever its alignment, so across this is where it should be, not where it is.
    aligned: (f32, f32),
}

/// `outsets` with room for a text that alignment moves by `aligned` from its own box, which stays
/// at the start of its parent's. Only the far sides grow, so the node's origin stays where it is.
fn outsets_around_aligned([left, top, right, bottom]: [f32; 4], aligned: (f32, f32)) -> [f32; 4] {
    [left, top, right + aligned.0, bottom + aligned.1]
}

impl RawTextWidget {
    pub(crate) fn font_size(&self) -> f32 {
        let base = if self.text_style.font_size == 0 {
            14.0
        } else {
            self.text_style.font_size as f32
        };
        base
    }

    /// Whether the plain glyph recorder covers this text. Paragraph layout and
    /// decorations use the prepared-fragment recorder instead, whose outsets
    /// are part of the retained node bounds.
    fn uses_plain_glyph_paint(&self) -> bool {
        !self.uses_paragraph_layout() && self.text_style.text_decoration.line.is_none()
    }

    /// The text to show instead of this one because it is wider than its box and ends in an ellipsis.
    ///
    /// Asked by the layout and on every frame, so the answer is kept for as long as the width and the fonts stay.
    fn shortened(&self, ctx: &BuildContext) -> Option<Arc<str>> {
        if self.text_style.text_overflow != TextOverflow::Ellipsis {
            return None;
        }
        let constraint = ctx.box_constraint.max_width;
        let width = if constraint > 0.0 && constraint < f32::MAX {
            constraint
        } else {
            ctx.parent_size.width
        };
        let key = (width.to_bits(), text_layout_epoch());
        let remembered = self.cache.with_extra(|slot: &mut Option<RawTextAuxCache>| {
            let memo = slot.as_ref()?.shortened.as_ref()?;
            (memo.key == key).then(|| memo.shown.clone())
        });
        if let Some(shown) = remembered {
            return shown;
        }
        let shown = ellipsis::shorten(self.text.as_str(), width, |text| {
            ctx.canvas.measure_text_styled(
                text,
                self.font_size(),
                self.text_style.font_family,
                self.text_style.font_style,
                self.text_style.font_weight.numeric(),
            )
        })
        .map(Arc::from);
        self.cache.with_extra(|slot: &mut Option<RawTextAuxCache>| {
            slot.get_or_insert_with(RawTextAuxCache::default).shortened = Some(ShortenedMemo {
                key,
                shown: shown.clone(),
            });
        });
        shown
    }

    fn local_v2_paint_data(&self, ctx: &BuildContext) -> Option<LocalV2TextPaint> {
        if !self.uses_plain_glyph_paint() {
            return None;
        }

        if !ctx.device_scale.is_finite() || ctx.device_scale <= 0.0 {
            return None;
        }
        let overflow = match self.text_style.text_overflow {
            TextOverflow::Clip => TextOverflowMode::Clip,
            TextOverflow::Ellipsis => TextOverflowMode::Ellipsis,
            TextOverflow::Wrap => TextOverflowMode::Wrap,
            TextOverflow::Value(_) => TextOverflowMode::Clip,
        };

        let size = self.computed_size(ctx);
        let width = ctx.parent_size.width;
        let height = ctx.parent_size.height;
        if !width.is_finite()
            || !height.is_finite()
            || !size.width.is_finite()
            || !size.height.is_finite()
            || width < 0.0
            || height < 0.0
            || size.width < 0.0
            || size.height < 0.0
            || (overflow == TextOverflowMode::Wrap && width != size.width)
        {
            return None;
        }

        let font_size = self.font_size();
        if !font_size.is_finite() {
            return None;
        }
        let max_width = if overflow == TextOverflowMode::Wrap { width } else { 0.0 };
        let shortened = self.shortened(ctx);
        let metrics = ctx.canvas.measure_text_metrics_styled(
            shortened.as_deref().unwrap_or(self.text.as_str()),
            font_size,
            max_width,
            self.text_style.font_family,
            self.text_style.font_style,
            self.text_style.font_weight.numeric(),
        );
        let baseline_offset = metrics.ascent + metrics.line_gap * 0.5;
        let baseline = vertical_alignment_baseline(self.text_align, height, metrics.height, baseline_offset);
        if !baseline.is_finite() || !metrics.height.is_finite() {
            return None;
        }
        let horizontal_align = match self.text_align {
            TextAlign::TopLeft | TextAlign::MidLeft | TextAlign::BotLeft => TextHorizontalAlign::Left,
            TextAlign::TopCenter | TextAlign::MidCenter | TextAlign::BotCenter => TextHorizontalAlign::Center,
            TextAlign::TopRight | TextAlign::MidRight | TextAlign::BotRight => TextHorizontalAlign::Right,
        };
        let italic_outset = if self.text_style.font_style == FontStyle::Italic {
            font_size * 0.5
        } else {
            0.0
        };

        let aligned = (
            horizontal_alignment_offset(self.text_align, width, size.width),
            baseline - baseline_offset,
        );

        Some(LocalV2TextPaint {
            aligned,
            shortened,
            width,
            height,
            font_size,
            baseline,
            overflow,
            horizontal_align,
            origin_offset: Vec2d {
                x: italic_outset,
                y: 0.0,
            },
        })
    }

    /// What the paragraph paints from, for the box `ctx` gives it: its layout, where it goes and what
    /// it spills outside.
    ///
    /// Asked on every frame by every text the walk visits (can it paint, what are its outsets), and
    /// the same until the layout, the scale or the box change, so it is derived once for them: what
    /// is asked each time is whether they did.
    fn local_v2_paragraph_paint_data(&self, ctx: &BuildContext) -> Option<Rc<LocalV2ParagraphPaint>> {
        if !self.uses_paragraph_layout() {
            return None;
        }
        let (width, height) = self.with_paragraph(|paragraph| (paragraph.available_width(ctx), ctx.parent_size.height));
        if !ctx.device_scale.is_finite()
            || ctx.device_scale <= 0.0
            || !width.is_finite()
            || !height.is_finite()
            || width < 0.0
            || height < 0.0
            || width > 1_000_000.0
            || height > 1_000_000.0
        {
            return None;
        }
        let layout = self.with_paragraph(|paragraph| {
            paragraph
                .supports_retained_v2_rich_text()
                .then(|| paragraph.layout_for_paint(ctx))
        })?;
        let key = [ctx.device_scale.to_bits(), width.to_bits(), height.to_bits()];
        let remembered = self.cache.with_extra(|slot: &mut Option<RawTextAuxCache>| {
            slot.as_ref()
                .and_then(|aux| aux.paragraph_paint.as_ref())
                .filter(|memo| memo.key == key && Rc::ptr_eq(&memo.paint.layout, &layout))
                .map(|memo| Rc::clone(&memo.paint))
        });
        if remembered.is_some() {
            return remembered;
        }
        #[cfg(test)]
        PARAGRAPH_PAINT_COMPUTATIONS.with(|count| count.set(count.get() + 1));
        if !layout.size.width.is_finite()
            || !layout.size.height.is_finite()
            || layout.size.width < 0.0
            || layout.size.height < 0.0
            || layout.size.width > 1_000_000.0
            || layout.size.height > 1_000_000.0
            || layout.fragments.iter().any(|fragment| {
                !fragment.x.is_finite()
                    || !fragment.baseline.is_finite()
                    || !fragment.width.is_finite()
                    || !fragment.height.is_finite()
                    || fragment.width < 0.0
                    || fragment.height < 0.0
            })
        {
            return None;
        }
        let paint_outsets = self.with_paragraph(|paragraph| paragraph.paint_outsets(&layout));
        let vertical_offset = match self.text_align {
            TextAlign::TopLeft | TextAlign::TopCenter | TextAlign::TopRight => 0.0,
            TextAlign::MidLeft | TextAlign::MidCenter | TextAlign::MidRight => {
                (height - layout.size.height).max(0.0) / 2.0
            }
            TextAlign::BotLeft | TextAlign::BotCenter | TextAlign::BotRight => (height - layout.size.height).max(0.0),
        };
        let aligned = (
            horizontal_alignment_offset(self.text_align, width, layout.size.width),
            vertical_offset,
        );
        let paint = Rc::new(LocalV2ParagraphPaint {
            node_outsets: outsets_around_aligned(paint_outsets, aligned),
            aligned,
            layout,
            width,
            height,
            outsets: paint_outsets,
            vertical_offset,
        });
        self.cache.with_extra(|slot: &mut Option<RawTextAuxCache>| {
            slot.get_or_insert_with(RawTextAuxCache::default).paragraph_paint = Some(ParagraphPaintMemo {
                key,
                paint: Rc::clone(&paint),
            });
        });
        Some(paint)
    }

    /// Records this widget's text into an existing local v2 canvas.
    ///
    /// `origin_offset` is in logical pixels within the caller's element list.
    /// The callback runs after span backgrounds and before glyphs, which lets
    /// editing fields insert selection fills in the same paint order. Passing
    /// `include_paint_outsets = false` keeps the text within an enclosing
    /// viewport that supplies its own clip.
    #[doc(hidden)]
    pub fn record_local_v2_into(
        &self,
        canvas: &aimer_canvas::Canvas,
        ctx: &BuildContext,
        origin_offset: Vec2d,
        include_paint_outsets: bool,
        before_foreground: impl FnOnce(&aimer_canvas::Canvas),
    ) -> bool {
        self.note_recorded_parent_size(ctx);
        let mut before_foreground = Some(before_foreground);
        if let Some(data) = self.local_v2_paragraph_paint_data(ctx) {
            let outset_left = if include_paint_outsets { data.outsets[0] } else { 0.0 };
            let outset_top = if include_paint_outsets { data.outsets[1] } else { 0.0 };
            let draw_origin = Vec2d {
                x: origin_offset.x + outset_left,
                y: origin_offset.y + outset_top + data.vertical_offset,
            };
            #[cfg(debug_assertions)]
            self.note_painted_offset(data.aligned);
            let clip = self.with_paragraph(|paragraph| {
                paragraph
                    .needs_clip()
                    .then(|| paragraph.clip_rect(&data.layout, draw_origin, data.width, data.height))
            });
            if let Some(clip) = clip {
                canvas.push_clip(clip, [0.0; 4]);
            }
            self.with_paragraph(|paragraph| {
                paragraph.record_retained_v2_backgrounds(canvas, &data.layout, draw_origin);
            });
            before_foreground.take().expect("foreground callback is used once")(canvas);
            self.with_paragraph(|paragraph| {
                paragraph.record_retained_v2_foreground(
                    canvas,
                    &data.layout,
                    ctx.device_scale,
                    draw_origin,
                    None,
                    None,
                    false,
                );
            });
            if clip.is_some() {
                canvas.pop_clip();
            }
            return true;
        }

        let Some(data) = self.local_v2_paint_data(ctx) else {
            return false;
        };
        #[cfg(debug_assertions)]
        self.note_painted_offset(data.aligned);
        let draw_origin = Vec2d {
            x: origin_offset.x
                + if include_paint_outsets {
                    data.origin_offset.x
                } else {
                    0.0
                },
            y: origin_offset.y,
        };
        before_foreground.take().expect("foreground callback is used once")(canvas);
        // A long wrapped text is drawn as requests of a few hard lines each, so that the renderer
        // sets aside the ones that are off screen; see `plain_chunks`. Only text aligned to the
        // top, whose lines stack from the top of the box.
        let chunks = (data.overflow == TextOverflowMode::Wrap
            && matches!(
                self.text_align,
                TextAlign::TopLeft | TextAlign::TopCenter | TextAlign::TopRight
            ))
        .then(|| plain_chunks::plan(self.text.as_str()))
        .flatten();
        let Some(chunks) = chunks else {
            canvas.draw_text_styled(
                data.shortened.unwrap_or_else(|| Arc::from(self.text.as_str())),
                aimer_cupid::utilities::Vec2d::new(draw_origin.x, draw_origin.y + data.baseline),
                data.font_size,
                self.text_style.color.into(),
                Some(data.width),
                Some(data.height),
                data.overflow,
                data.horizontal_align,
                self.text_style.font_family,
                self.text_style.font_style,
                self.text_style.font_weight.numeric(),
                None,
                true,
            );
            return true;
        };
        let text = self.text.as_str();
        // Where the chunk's first line begins, in the layout's own pixels.
        let mut top = 0.0_f32;
        for chunk in chunks {
            let part = &text[chunk.text];
            let metrics = ctx.canvas.measure_text_metrics_styled(
                part,
                data.font_size,
                data.width,
                self.text_style.font_family,
                self.text_style.font_style,
                self.text_style.font_weight.numeric(),
            );
            // Text with nothing in it is still a line.
            let height = if part.is_empty() {
                metrics.line_height
            } else {
                metrics.height
            };
            canvas.draw_text_styled(
                std::sync::Arc::<str>::from(part),
                aimer_cupid::utilities::Vec2d::new(draw_origin.x, draw_origin.y + (top + data.baseline)),
                data.font_size,
                self.text_style.color.into(),
                Some(data.width),
                Some(height),
                data.overflow,
                data.horizontal_align,
                self.text_style.font_family,
                self.text_style.font_style,
                self.text_style.font_weight.numeric(),
                None,
                true,
            );
            top += height;
        }
        true
    }

    /// Returns the source-aware interaction layout used by this text widget.
    ///
    /// The returned geometry is produced by the same styled shaper and
    /// paragraph layout that paints the widget. Callers that place carets or
    /// resolve pointer offsets can therefore retain cluster boundaries,
    /// fallback-font advances, wrapping, and paragraph style adjustments
    /// without measuring a second approximation of the text.
    pub fn interaction_layout(&self, ctx: &BuildContext) -> Rc<aimer_cupid::text_layout::TextInteractionLayout> {
        if self.uses_paragraph_layout() {
            return self.with_paragraph(|paragraph| {
                paragraph
                    .prepare(ctx)
                    .aimer_interaction
                    .clone()
                    .expect("a prepared paragraph always has interaction geometry")
            });
        }

        let max_width = matches!(
            self.text_style.text_overflow,
            TextOverflow::Wrap | TextOverflow::Ellipsis
        )
        .then_some(ctx.parent_size.width)
        .unwrap_or(0.0);
        Rc::new(ctx.canvas.layout_text_styled(
            &self.text,
            self.font_size(),
            max_width,
            self.text_style.font_family,
            self.text_style.font_style,
            self.text_style.font_weight.numeric(),
        ))
    }

    fn parent_size_bits(ctx: &BuildContext) -> [u32; 2] {
        [ctx.parent_size.width.to_bits(), ctx.parent_size.height.to_bits()]
    }

    /// Remembers the parent size this text is being recorded against.
    fn note_recorded_parent_size(&self, ctx: &BuildContext) {
        let bits = Self::parent_size_bits(ctx);
        self.cache.with_extra(|slot: &mut Option<RawTextAuxCache>| {
            slot.get_or_insert_with(RawTextAuxCache::default).recorded_parent_size = Some(bits);
        });
    }

    #[cfg(debug_assertions)]
    fn note_painted_offset(&self, offset: (f32, f32)) {
        self.cache.with_extra(|slot: &mut Option<RawTextAuxCache>| {
            slot.get_or_insert_with(RawTextAuxCache::default).painted_offset = offset;
        });
    }

    fn uses_paragraph_layout(&self) -> bool {
        self.ranges.as_ref().is_some_and(|ranges| !ranges.is_empty())
            || self.line_height != LineHeight::Normal
            || self.text_indent != 0.0
            || self.text_style.text_transform != TextTransform::None
            || self.text_style.letter_spacing != 0.0
            || self.text_style.word_spacing != 0.0
            || self.text_style.text_shadow.is_some()
            || self.text_style.background_color.is_some()
            || !self.text_style.text_decoration.line.is_none()
    }

    fn with_paragraph<R>(&self, callback: impl FnOnce(&Paragraph) -> R) -> R {
        self.cache.with_extra(|slot: &mut Option<RawTextAuxCache>| {
            let auxiliary = slot.get_or_insert_with(RawTextAuxCache::default);
            let paragraph = auxiliary.paragraph.get_or_insert_with(|| {
                Paragraph::with_layout(
                    match self.ranges.as_deref() {
                        Some(ranges) if !ranges.is_empty() => resolve_ranges(&self.text, self.text_style, ranges),
                        _ => vec![ResolvedTextSpan::plain_source(self.text.clone(), self.text_style)],
                    },
                    self.text_align,
                    self.text_style.text_overflow,
                    self.line_height,
                    self.text_indent,
                )
            });
            callback(paragraph)
        })
    }
}

impl Drawable for RawTextWidget {
    // Text has no update of its own: what it records depends on its string, its
    // style and the box it is given.
    #[inline]
    fn reusable_walk(&self) -> bool {
        true
    }

    #[cfg(debug_assertions)]
    fn painted_offset(&self) -> (f32, f32) {
        self.cache
            .with_extra(|slot: &mut Option<RawTextAuxCache>| slot.as_ref().map_or((0.0, 0.0), |aux| aux.painted_offset))
    }

    fn can_paint(&self, ctx: &BuildContext) -> bool {
        self.local_v2_paint_data(ctx).is_some() || self.local_v2_paragraph_paint_data(ctx).is_some()
    }

    fn paint(&self, ctx: &BuildContext) {
        let canvas = aimer_canvas::Canvas::of(ctx);
        assert!(self.record_local_v2_into(&canvas, ctx, Vec2d { x: 0.0, y: 0.0 }, true, |_| {},));
        canvas.finish();
    }

    /// The recorded text aligns, wraps and clips inside its parent's box, not
    /// its own, so it goes stale when the parent changes size while the text
    /// does not: centered text in a window that was resized is still where the
    /// old window's middle was. The node's own bounds say nothing about this.
    ///
    /// Runs for every text node each frame, so it is one borrow and two integer
    /// compares. A text that was never recorded has nothing to refresh; its
    /// first recording is requested by the render node itself.
    fn paint_needs_recording(&self, ctx: &BuildContext) -> bool {
        let now = Self::parent_size_bits(ctx);
        self.cache.with_extra(|slot: &mut Option<RawTextAuxCache>| {
            slot.as_ref()
                .and_then(|aux| aux.recorded_parent_size)
                .is_some_and(|recorded| recorded != now)
        })
    }

    /// A text aligns in its parent's box and paints there, away from its own. What it paints is what
    /// has to be repainted when it changes, so the node reaches that far.
    fn paint_outsets(&self, ctx: &BuildContext) -> Option<[f32; 4]> {
        let outsets = if let Some(data) = self.local_v2_paragraph_paint_data(ctx) {
            data.node_outsets
        } else {
            let data = self.local_v2_paint_data(ctx)?;
            let slant = data.origin_offset.x;
            outsets_around_aligned([slant, 0.0, slant, 0.0], data.aligned)
        };
        outsets.iter().any(|outset| *outset > 0.0).then_some(outsets)
    }
}

impl EventElement for RawTextWidget {
    fn semantics(&self, id: aimer_accessibility::NodeId) -> Option<aimer_accessibility::SemanticNode> {
        let text = self.text.as_str();
        (!text.is_empty())
            .then(|| aimer_accessibility::SemanticNode::new(id, aimer_accessibility::Role::Text).with_name(text))
    }
}

impl VisitorElement for RawTextWidget {}

impl Element for RawTextWidget {
    fn name(&self) -> &'static str {
        "RawTextWidget"
    }

    #[cfg(debug_assertions)]
    fn inspect(&self, properties: &mut aimer_widget::InspectProperties) {
        let style = &self.text_style;
        properties
            .add("font_size", style.font_size)
            .add("font_weight", style.font_weight.numeric())
            .color("color", style.color);
        if let Some(color) = style.background_color {
            properties.color("background", color);
        }
        if style.font_style != Default::default() {
            properties.add("font_style", format_args!("{:?}", style.font_style));
        }
        if style.letter_spacing != 0.0 {
            properties.add("letter_spacing", style.letter_spacing);
        }
        if style.text_overflow != TextStyle::default().text_overflow {
            properties.add("overflow", format_args!("{:?}", style.text_overflow));
        }
        properties.add("align", format_args!("{:?}", self.text_align));
    }
}
fn horizontal_alignment_offset(alignment: TextAlign, width: f32, text_width: f32) -> f32 {
    let remaining_width = (width - text_width).max(0.0);
    match alignment {
        TextAlign::TopLeft | TextAlign::MidLeft | TextAlign::BotLeft => 0.0,
        TextAlign::TopCenter | TextAlign::MidCenter | TextAlign::BotCenter => remaining_width / 2.0,
        TextAlign::TopRight | TextAlign::MidRight | TextAlign::BotRight => remaining_width,
    }
}

fn vertical_alignment_baseline(alignment: TextAlign, height: f32, text_height: f32, ascent: f32) -> f32 {
    match alignment {
        TextAlign::TopLeft | TextAlign::TopCenter | TextAlign::TopRight => ascent,
        TextAlign::MidLeft | TextAlign::MidCenter | TextAlign::MidRight => {
            (height - text_height).max(0.0) / 2.0 + ascent
        }
        TextAlign::BotLeft | TextAlign::BotCenter | TextAlign::BotRight => (height - text_height).max(0.0) + ascent,
    }
}

impl LayoutElement for RawTextWidget {
    fn computed_size(&self, ctx: &BuildContext) -> ResolvedSize {
        if self.uses_paragraph_layout() {
            return self.with_paragraph(|paragraph| paragraph.prepare_for_paint(ctx).size);
        }
        let scale_bits = ctx.device_scale.to_bits();
        if let Some(cached) = self.cache.get_computed(ctx.box_constraint, scale_bits) {
            return cached;
        }

        let font_size = self.font_size();

        let result = match self.text_style.text_overflow {
            TextOverflow::Wrap => {
                let width = if ctx.box_constraint.max_width > 0.0 {
                    ctx.box_constraint.max_width
                } else {
                    ctx.parent_size.width
                };
                let metrics = ctx.canvas.measure_text_metrics_styled(
                    &self.text,
                    font_size,
                    width,
                    self.text_style.font_family,
                    self.text_style.font_style,
                    self.text_style.font_weight.numeric(),
                );

                ResolvedSize {
                    width,
                    height: aimer_widget::ceil_to_device_pixel(metrics.height, ctx.device_scale),
                }
            }
            _ => {
                let shortened = self.shortened(ctx);
                let metrics = ctx.canvas.measure_text_metrics_styled(
                    shortened.as_deref().unwrap_or(self.text.as_str()),
                    font_size,
                    0.0,
                    self.text_style.font_family,
                    self.text_style.font_style,
                    self.text_style.font_weight.numeric(),
                );
                ResolvedSize {
                    width: aimer_widget::ceil_to_device_pixel(metrics.width, ctx.device_scale),
                    height: aimer_widget::ceil_to_device_pixel(metrics.height, ctx.device_scale),
                }
            }
        };

        self.cache.set_computed(ctx.box_constraint, scale_bits, result);
        result
    }

    #[inline]
    fn is_layout_stable(&self) -> bool {
        true
    }

    #[inline]
    fn invalidate_own_layout(&self) {
        // A paragraph has no element below it, so nothing is ever replaced
        // there; the cache is scoped and this is what that contract asks.
        self.cache.invalidate();
    }
    fn invalidate_layout(&self) {
        self.cache.invalidate();
        self.cache.with_extra(|slot: &mut Option<RawTextAuxCache>| {
            if let Some(auxiliary) = slot.as_mut() {
                if let Some(paragraph) = auxiliary.paragraph.as_ref() {
                    paragraph.invalidate();
                }
                auxiliary.plain_decorations = None;
                auxiliary.shortened = None;
            }
        });
    }
}

#[cfg(test)]
mod ellipsis_tests;
#[cfg(test)]
mod paint_data_tests;
#[cfg(test)]
mod ranged_tests;

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use aimer_style::{LineHeight, TextAlign, TextShadow, TextStyle};
    use aimer_widget::{Drawable, LayoutCache, LayoutElement};

    use crate::TextSource;

    use super::{RawTextWidget, horizontal_alignment_offset, vertical_alignment_baseline};

    #[test]
    fn plain_text_is_published_as_a_named_text_node() {
        use aimer_accessibility::{NodeId, Role};
        use aimer_widget::EventElement;

        let widget = RawTextWidget {
            text: TextSource::Static("Hello"),
            text_style: TextStyle::default(),
            text_align: TextAlign::TopLeft,
            line_height: LineHeight::Px(24.0),
            text_indent: 0.0,
            ranges: None,
            cache: LayoutCache::scoped(),
            _typeface: Cell::new(None),
        };

        let node = widget.semantics(NodeId::new(3)).expect("text describes itself");

        assert_eq!(node.role(), Role::Text);
        assert_eq!(node.name(), Some("Hello"));
        assert!(node.actions().is_empty());
    }

    #[test]
    fn empty_text_is_not_published() {
        use aimer_accessibility::NodeId;
        use aimer_widget::EventElement;

        let widget = RawTextWidget {
            text: TextSource::Static(""),
            text_style: TextStyle::default(),
            text_align: TextAlign::TopLeft,
            line_height: LineHeight::Px(24.0),
            text_indent: 0.0,
            ranges: None,
            cache: LayoutCache::scoped(),
            _typeface: Cell::new(None),
        };

        assert!(widget.semantics(NodeId::new(3)).is_none());
    }

    #[test]
    fn advanced_text_reuses_its_paragraph_storage() {
        let widget = RawTextWidget {
            text: TextSource::Static("A long transformed paragraph"),
            text_style: TextStyle::default(),
            text_align: TextAlign::TopLeft,
            line_height: LineHeight::Px(24.0),
            text_indent: 8.0,
            ranges: None,
            cache: LayoutCache::scoped(),
            _typeface: Cell::new(None),
        };

        let first_ptr = widget.with_paragraph(std::ptr::from_ref);
        let second_ptr = widget.with_paragraph(std::ptr::from_ref);

        assert_eq!(first_ptr, second_ptr);
        widget.invalidate_layout();
        assert_eq!(second_ptr, widget.with_paragraph(std::ptr::from_ref));
        assert!(widget.uses_paragraph_layout());
    }

    /// Anything that rebuilds the tree advances the layout generation, which
    /// retires the paragraph's cached layout. Painting has to lay the text out
    /// again rather than decline: a declining element paints nothing, so an
    /// underlined heading used to vanish on every step of a window resize and
    /// come back when the drag stopped.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn an_underlined_heading_still_paints_after_the_layout_generation_advances() {
        use aimer_attribute::{ResolvedSize, Vec2d};
        use aimer_canvas::{FrameCanvas, InnerCanvas};
        use aimer_style::{TextDecoration, TextDecorationLine};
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
        let widget = RawTextWidget {
            text: TextSource::Static("Consistence Looking"),
            text_style: TextStyle::default().text_decoration(TextDecoration::new().line(TextDecorationLine::UNDERLINE)),
            text_align: TextAlign::TopLeft,
            line_height: LineHeight::Normal,
            text_indent: 0.0,
            ranges: None,
            cache: LayoutCache::scoped(),
            _typeface: Cell::new(None),
        };

        let _ = widget.computed_size(&context);
        assert!(widget.can_paint(&context), "laid out, so it can paint");

        aimer_widget::notify_element_tree_changed();
        assert!(
            widget.can_paint(&context),
            "a text whose cached layout was retired must lay out again, not decline"
        );
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn decorated_text_reuses_its_prepared_layout_and_lines() {
        use aimer_attribute::{ResolvedSize, Vec2d};
        use aimer_canvas::{FrameCanvas, InnerCanvas};
        use aimer_style::{TextDecoration, TextDecorationLine};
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
        let widget = RawTextWidget {
            text: TextSource::Static("first\nsecond"),
            text_style: TextStyle::default().text_decoration(TextDecoration::new().line(TextDecorationLine::UNDERLINE)),
            text_align: TextAlign::TopLeft,
            line_height: LineHeight::Normal,
            text_indent: 0.0,
            ranges: None,
            cache: LayoutCache::scoped(),
            _typeface: Cell::new(None),
        };

        let first = std::rc::Rc::clone(&widget.local_v2_paragraph_paint_data(&context).unwrap().layout);
        #[cfg(debug_assertions)]
        let first_stats = inner.text_cache_stats();

        let second = std::rc::Rc::clone(&widget.local_v2_paragraph_paint_data(&context).unwrap().layout);
        #[cfg(debug_assertions)]
        let second_stats = inner.text_cache_stats();

        assert_eq!(first.line_heights.len(), 2);
        assert_eq!(first.decorations.len(), 2);
        assert!(std::rc::Rc::ptr_eq(&first, &second));
        #[cfg(debug_assertions)]
        {
            assert_eq!(second_stats, first_stats, "reusing prepared geometry measures nothing");
        }
    }

    #[test]
    fn top_center_does_not_place_oversized_text_before_the_left_edge() {
        assert_eq!(horizontal_alignment_offset(TextAlign::TopCenter, 200.0, 260.0), 0.0);
    }

    #[test]
    fn mid_center_centers_the_entire_multiline_block() {
        assert_eq!(
            vertical_alignment_baseline(TextAlign::MidCenter, 200.0, 60.0, 16.0),
            86.0
        );
    }

    #[test]
    fn bottom_alignment_places_the_entire_multiline_block_at_the_bottom() {
        assert_eq!(
            vertical_alignment_baseline(TextAlign::BotCenter, 200.0, 60.0, 16.0),
            156.0
        );
    }
}
