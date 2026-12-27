use std::ops::Range;

use aimer_attribute::Bounds;
use aimer_style::{TextDecoration, TextDecorationLine, TextDecorationStyle};
use aimer_widget::snap_to_device_pixel;

use crate::paragraph::{PreparedFragment, PreparedLayout};
use crate::selection::TextHitRegion;
use crate::text_span::ResolvedTextSpan;

/// A merged background rectangle covering one or more adjacent fragments that
/// share a line, a color and a vertical extent.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PreparedBackground {
    pub line: usize,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub color: aimer_widget::base::Color,
    /// The corner radius in logical pixels; zero is a square. Never negative or not a number.
    pub radius: f32,
    /// How far the rectangle is trimmed at its top and at its bottom, in logical pixels. Never negative or not a number.
    pub inset: f32,
    /// How far the rectangle reaches beyond its text at the left and at the right, in logical pixels. Never negative or not a number.
    pub outset: f32,
    /// Optional outline color; drawn when [`border_width`](Self::border_width) is positive.
    pub border_color: Option<aimer_widget::base::Color>,
    /// Outline stroke width in logical pixels; zero means no border. Never negative or NaN.
    pub border_width: f32,
}

/// One highlight rectangle of a selection, in element-local logical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PreparedSelection {
    pub line: usize,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// Paint-independent parameters for one text decoration style.
///
/// Position and width belong to the cached fragment geometry, while the
/// inherited color is resolved during painting so link hover can change it
/// without rebuilding the layout.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct DecorationPaint {
    pub lines: TextDecorationLine,
    pub style: TextDecorationStyle,
    pub dedicated_color: Option<aimer_widget::base::Color>,
    pub thickness: f32,
    pub offset: f32,
    pub band_height: f32,
    pub period: f32,
}

/// Resolves the style-dependent parameters shared by plain and
/// paragraph-backed text.
///
/// Returns `None` for decorations that only request synthetic italic, because
/// italic is a glyph paint flag rather than a decoration line.
#[inline]
pub(crate) fn prepare_decoration_paint(
    decoration: TextDecoration,
    font_size: f32,
    device_scale: f32,
) -> Option<DecorationPaint> {
    let lines = decoration.line;
    let has_stroke = lines.contains(TextDecorationLine::UNDERLINE)
        || lines.contains(TextDecorationLine::LINE_THROUGH)
        || lines.contains(TextDecorationLine::OVERLINE);
    if !has_stroke {
        return None;
    }

    // A line or a gap thinner than a device pixel would fade instead of showing.
    let hairline = 1.0 / device_scale;
    let thickness = decoration.thickness.unwrap_or((font_size * 0.06).max(hairline));
    let offset = decoration.offset;
    let (band_height, period) = match decoration.style {
        TextDecorationStyle::Double => (thickness * 3.0, hairline),
        TextDecorationStyle::Dotted => (thickness, (thickness * 2.0).max(2.0 * hairline)),
        TextDecorationStyle::Dashed => (thickness, (thickness * 4.0).max(2.0 * hairline)),
        TextDecorationStyle::Wavy => (thickness * 4.0, (thickness * 6.0).max(4.0 * hairline)),
        TextDecorationStyle::Solid => (thickness, hairline),
    };

    Some(DecorationPaint {
        lines,
        style: decoration.style,
        dedicated_color: decoration.color,
        thickness,
        offset,
        band_height,
        period,
    })
}

/// Reports whether a vertical band intersects the visible rectangle.
///
/// A missing rectangle means nothing is clipped, so every band is visible.
pub(crate) fn vertical_span_is_visible(y: f32, height: f32, visible_rect: Option<(f32, f32, f32, f32)>) -> bool {
    let Some((_, visible_y, _, visible_height)) = visible_rect else {
        return true;
    };
    y + height >= visible_y && y <= visible_y + visible_height
}

/// Appends `run`, extending the previous run instead when the two touch on the
/// same line so a selection paints as one uninterrupted band.
pub(crate) fn push_selection_run(runs: &mut Vec<PreparedSelection>, run: PreparedSelection) {
    const TOUCH_EPSILON: f32 = 0.01;

    if let Some(previous) = runs.last_mut()
        && previous.line == run.line
        && (previous.y - run.y).abs() <= TOUCH_EPSILON
        && (previous.height - run.height).abs() <= TOUCH_EPSILON
        && (previous.x + previous.width - run.x).abs() <= TOUCH_EPSILON
    {
        previous.width = run.x + run.width - previous.x;
    } else {
        runs.push(run);
    }
}

/// Rounds every run to whole pixels so vertically adjacent lines share an edge
/// instead of leaving a seam or overlapping.
pub(crate) fn snap_selection_lines_to_pixels(runs: &mut [PreparedSelection], device_scale: f32) {
    for run in runs {
        let bottom = snap_to_device_pixel(run.y + run.height, device_scale);
        run.y = snap_to_device_pixel(run.y, device_scale);
        run.height = (bottom - run.y).max(0.0);
    }
}

/// Collapses the fragments' inline backgrounds into as few rectangles as
/// possible, skipping fully transparent and degenerate ones.
pub(crate) fn prepare_background_runs(
    fragments: &[PreparedFragment],
    spans: &[ResolvedTextSpan],
) -> Vec<PreparedBackground> {
    const TOUCH_EPSILON: f32 = 0.01;

    let mut runs: Vec<PreparedBackground> = Vec::new();
    for fragment in fragments {
        let span = &spans[fragment.span_index];
        if span.inline_box.is_some() || fragment.width <= 0.0 || fragment.height <= 0.0 {
            continue;
        }
        let color = span
            .style
            .background_color
            .filter(|c| c.as_u32() >> 24 != 0)
            .unwrap_or(aimer_widget::base::Color::Transparent);
        let border_width = span.border_width.filter(|width| *width > 0.0).unwrap_or(0.0);
        let border_color = (border_width > 0.0)
            .then_some(span.border_color)
            .flatten()
            .filter(|c| c.as_u32() >> 24 != 0);
        let border_width = if border_color.is_some() { border_width } else { 0.0 };
        if color.as_u32() >> 24 == 0 && border_color.is_none() {
            continue;
        }

        let y = fragment.baseline - fragment.ascent;
        let radius = span.background_radius.filter(|radius| *radius > 0.0).unwrap_or(0.0);
        let inset = span.background_inset.filter(|inset| *inset > 0.0).unwrap_or(0.0);
        let outset = span.background_outset.filter(|outset| *outset > 0.0).unwrap_or(0.0);
        if let Some(previous) = runs.last_mut()
            && previous.line == fragment.line
            && previous.color == color
            && previous.radius == radius
            && previous.inset == inset
            && previous.outset == outset
            && previous.border_color == border_color
            && previous.border_width == border_width
            && (previous.y - y).abs() <= TOUCH_EPSILON
            && (previous.height - fragment.height).abs() <= TOUCH_EPSILON
            && (previous.x + previous.width - fragment.x).abs() <= TOUCH_EPSILON
        {
            previous.width = fragment.x + fragment.width - previous.x;
            continue;
        }

        runs.push(PreparedBackground {
            line: fragment.line,
            x: fragment.x,
            y,
            width: fragment.width,
            height: fragment.height,
            color,
            radius,
            inset,
            outset,
            border_color,
            border_width,
        });
    }
    runs
}

impl PreparedBackground {
    /// The rectangle to draw, `(x, y, width, height)` in logical pixels from the origin `(origin_x, origin_y)`: the
    /// run, trimmed by its inset at the top and at the bottom, and
    /// reaching its outset beyond the text at the left and at the right. The inset stops at the middle, so the height
    /// is never negative.
    pub(crate) fn logical_bounds(&self, origin_x: f32, origin_y: f32) -> (f32, f32, f32, f32) {
        let height = self.height;
        let inset = self.inset.min(height * 0.5);
        (
            self.x + origin_x - self.outset,
            self.y + origin_y + inset,
            self.width + 2.0 * self.outset,
            height - 2.0 * inset,
        )
    }
}

/// Appends one hit region per cached grapheme, plus one per line break, in
/// absolute logical coordinates.
///
/// `abs_x` and `abs_y` are the element's absolute translation, so the emitted [`Bounds`] can be compared
/// against pointer positions directly.
pub(crate) fn hit_regions(
    layout: &PreparedLayout,
    abs_x: f32,
    abs_y: f32,
    visible_rect: Option<(f32, f32, f32, f32)>,
    regions: &mut Vec<TextHitRegion>,
) {
    for grapheme in &layout.graphemes {
        let fragment = &layout.fragments[grapheme.fragment_index];
        let top = fragment.baseline - fragment.ascent;
        if !vertical_span_is_visible(top, fragment.height, visible_rect) {
            continue;
        }
        regions.push(TextHitRegion::new(
            grapheme.source_range.clone(),
            Bounds::new(abs_x + grapheme.x, abs_y + top, grapheme.width, fragment.height),
        ));
    }
    for line_break in &layout.line_breaks {
        if !vertical_span_is_visible(line_break.y, line_break.height, visible_rect) {
            continue;
        }
        regions.push(TextHitRegion::new(
            line_break.source_range.start..line_break.source_range.start,
            Bounds::new(
                abs_x + line_break.x,
                abs_y + line_break.y,
                line_break.hit_width,
                line_break.height,
            ),
        ));
    }
}

/// Builds the merged, pixel-snapped highlight rectangles covering `selection`.
///
/// The rectangles come from the layout's cached grapheme geometry, so no text
/// is measured here.
pub(crate) fn selection_runs(
    layout: &PreparedLayout,
    selection: Range<usize>,
    visible_rect: Option<(f32, f32, f32, f32)>,
    device_scale: f32,
) -> Vec<PreparedSelection> {
    let mut runs: Vec<PreparedSelection> = Vec::new();
    let mut fragment_index = usize::MAX;
    let mut start: Option<f32> = None;
    let mut end = 0.0_f32;

    for grapheme in &layout.graphemes {
        if grapheme.fragment_index != fragment_index {
            flush_fragment_run(layout, &mut runs, fragment_index, start.take(), end);
            fragment_index = grapheme.fragment_index;
            end = 0.0;
        }
        let fragment = &layout.fragments[fragment_index];
        if !vertical_span_is_visible(
            line_box_top(layout, fragment),
            layout.line_heights[fragment.line],
            visible_rect,
        ) {
            continue;
        }
        if grapheme.source_range.start < selection.end && selection.start < grapheme.source_range.end {
            start.get_or_insert(grapheme.x);
            end = grapheme.x + grapheme.width;
        }
    }
    flush_fragment_run(layout, &mut runs, fragment_index, start, end);

    for line_break in &layout.line_breaks {
        if !vertical_span_is_visible(line_break.y, line_break.height, visible_rect) {
            continue;
        }
        if line_break.source_range.start < selection.end && selection.start < line_break.source_range.end {
            runs.push(PreparedSelection {
                line: line_break.line,
                x: line_break.x,
                y: line_break.y,
                width: line_break.selection_width,
                height: line_break.height,
            });
        }
    }

    runs.sort_by(|left, right| left.line.cmp(&right.line).then_with(|| left.x.total_cmp(&right.x)));
    let mut merged = Vec::with_capacity(runs.len());
    for run in runs {
        push_selection_run(&mut merged, run);
    }
    snap_selection_lines_to_pixels(&mut merged, device_scale);
    merged
}

fn flush_fragment_run(
    layout: &PreparedLayout,
    runs: &mut Vec<PreparedSelection>,
    fragment_index: usize,
    start: Option<f32>,
    end: f32,
) {
    let Some(start) = start else {
        return;
    };
    let fragment = &layout.fragments[fragment_index];
    push_selection_run(
        runs,
        PreparedSelection {
            line: fragment.line,
            x: start,
            y: line_box_top(layout, fragment),
            width: end - start,
            height: layout.line_heights[fragment.line],
        },
    );
}

fn line_box_top(layout: &PreparedLayout, fragment: &PreparedFragment) -> f32 {
    let leading = (layout.line_heights[fragment.line] - fragment.height).max(0.0);
    fragment.baseline - fragment.ascent - leading * 0.5
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use aimer_style::{TextDecoration, TextDecorationLine, TextDecorationStyle, TextStyle};

    use super::{
        PreparedBackground, PreparedSelection, prepare_background_runs, prepare_decoration_paint,
        snap_selection_lines_to_pixels, vertical_span_is_visible,
    };
    use crate::paragraph::PreparedFragment;
    use crate::text_span::ResolvedTextSpan;

    #[test]
    fn decoration_paint_resolves_stroke_geometry_in_logical_pixels() {
        let paint = prepare_decoration_paint(
            TextDecoration::new()
                .line(TextDecorationLine::UNDERLINE | TextDecorationLine::LINE_THROUGH | TextDecorationLine::OVERLINE)
                .style(TextDecorationStyle::Wavy)
                .thickness(2.0)
                .offset(3.0),
            16.0,
            2.0,
        )
        .expect("real decoration lines should produce paint geometry");

        assert_eq!(paint.lines.bits(), 0b0111);
        assert_eq!(paint.style, TextDecorationStyle::Wavy);
        assert_eq!(paint.thickness, 2.0);
        assert_eq!(paint.offset, 3.0);
        assert_eq!(paint.band_height, 8.0);
        assert_eq!(paint.period, 12.0);
    }

    #[test]
    fn a_thin_line_is_never_thinner_than_a_device_pixel() {
        for device_scale in [1.0, 1.5, 2.0, 3.0] {
            let paint = prepare_decoration_paint(
                TextDecoration::new()
                    .line(TextDecorationLine::UNDERLINE)
                    .style(TextDecorationStyle::Dotted),
                1.0,
                device_scale,
            )
            .expect("an underline is painted");
            assert!(
                (paint.thickness * device_scale - 1.0).abs() < 1e-4,
                "at {device_scale}: {}",
                paint.thickness
            );
            assert!(
                (paint.period * device_scale - 2.0).abs() < 1e-4,
                "at {device_scale}: {}",
                paint.period
            );
        }
    }

    #[test]
    fn italic_only_decoration_has_no_stroke_geometry() {
        assert!(prepare_decoration_paint(TextDecoration::new().line(TextDecorationLine::ITALIC), 16.0, 1.0,).is_none());
    }

    #[test]
    fn rich_text_visibility_keeps_partial_lines_and_rejects_hidden_lines() {
        let viewport = Some((0.0, 40.0, 200.0, 20.0));

        assert!(vertical_span_is_visible(35.0, 10.0, viewport));
        assert!(vertical_span_is_visible(55.0, 10.0, viewport));
        assert!(!vertical_span_is_visible(10.0, 20.0, viewport));
        assert!(!vertical_span_is_visible(61.0, 10.0, viewport));
        assert!(vertical_span_is_visible(500.0, 10.0, None));
    }

    #[test]
    fn selection_line_overlap_does_not_overflow_past_a_shorter_next_line() {
        let mut highlights = vec![
            PreparedSelection {
                line: 0,
                x: 10.0,
                y: 20.25,
                width: 100.0,
                height: 10.48,
            },
            PreparedSelection {
                line: 1,
                x: 10.0,
                y: 30.73,
                width: 20.0,
                height: 10.48,
            },
        ];

        snap_selection_lines_to_pixels(&mut highlights, 1.0);

        assert_eq!(highlights.len(), 2);
        assert_eq!(highlights[0].x, 10.0);
        assert_eq!(highlights[0].width, 100.0);
        assert_eq!(highlights[0].y, 20.0);
        assert_eq!(highlights[0].height, 11.0);
        assert_eq!(highlights[1].x, 10.0);
        assert_eq!(highlights[1].width, 20.0);
        assert_eq!(highlights[1].y, 31.0);
        assert_eq!(highlights[1].height, 10.0);
        assert_eq!(highlights[0].y + highlights[0].height, highlights[1].y);
    }

    #[test]
    fn backgrounds_merge_on_one_line_but_not_across_lines_or_colors() {
        let spans = vec![
            ResolvedTextSpan::plain(
                Rc::from("ab"),
                TextStyle::new().background_color(aimer_widget::base::Color::RED),
            ),
            ResolvedTextSpan::plain(
                Rc::from("c"),
                TextStyle::new().background_color(aimer_widget::base::Color::RED),
            ),
            ResolvedTextSpan::plain(
                Rc::from("d"),
                TextStyle::new().background_color(aimer_widget::base::Color::BLUE),
            ),
        ];
        let fragments = vec![
            PreparedFragment {
                span_index: 0,
                text: "ab".into(),
                source_range: None,
                rendered_source_ranges: aimer_alloc::track(Vec::new()),
                line: 0,
                x: 10.0,
                baseline: 18.0,
                width: 20.0,
                height: 12.0,
                ascent: 8.0,
                descent: 4.0,
                ink: (0.0, 0.0),
            },
            PreparedFragment {
                span_index: 1,
                text: "c".into(),
                source_range: None,
                rendered_source_ranges: aimer_alloc::track(Vec::new()),
                line: 0,
                x: 30.0,
                baseline: 18.0,
                width: 10.0,
                height: 12.0,
                ascent: 8.0,
                descent: 4.0,
                ink: (0.0, 0.0),
            },
            PreparedFragment {
                span_index: 2,
                text: "d".into(),
                source_range: None,
                rendered_source_ranges: aimer_alloc::track(Vec::new()),
                line: 0,
                x: 40.0,
                baseline: 18.0,
                width: 10.0,
                height: 12.0,
                ascent: 8.0,
                descent: 4.0,
                ink: (0.0, 0.0),
            },
            PreparedFragment {
                span_index: 0,
                text: "a".into(),
                source_range: None,
                rendered_source_ranges: aimer_alloc::track(Vec::new()),
                line: 1,
                x: 0.0,
                baseline: 34.0,
                width: 10.0,
                height: 16.0,
                ascent: 12.0,
                descent: 4.0,
                ink: (0.0, 0.0),
            },
        ];

        let runs = prepare_background_runs(&fragments, &spans);

        assert_eq!(runs.len(), 3);
        assert_eq!(
            (runs[0].x, runs[0].y, runs[0].width, runs[0].height),
            (10.0, 10.0, 30.0, 12.0)
        );
        assert_eq!(runs[0].color, aimer_widget::base::Color::RED);
        assert_eq!((runs[1].x, runs[1].width), (40.0, 10.0));
        assert_eq!(runs[1].color, aimer_widget::base::Color::BLUE);
        assert_eq!((runs[2].x, runs[2].y, runs[2].height), (0.0, 22.0, 16.0));
    }

    #[test]
    fn a_background_keeps_the_radius_of_its_span_and_only_merges_with_the_same_one() {
        let red = aimer_widget::base::Color::RED;
        let rounded = |text: &str, radius: Option<f32>| {
            let mut span = ResolvedTextSpan::plain(Rc::from(text), TextStyle::new().background_color(red));
            span.background_radius = radius;
            span
        };
        let spans = vec![
            rounded("a", Some(3.0)),
            rounded("b", Some(3.0)),
            rounded("c", None),
            rounded("d", Some(-2.0)),
        ];
        let fragment = |span_index: usize, x: f32| PreparedFragment {
            span_index,
            text: "x".into(),
            source_range: None,
            rendered_source_ranges: aimer_alloc::track(Vec::new()),
            line: 0,
            x,
            baseline: 18.0,
            width: 10.0,
            height: 12.0,
            ascent: 8.0,
            descent: 4.0,
            ink: (0.0, 0.0),
        };
        let fragments = vec![
            fragment(0, 0.0),
            fragment(1, 10.0),
            fragment(2, 20.0),
            fragment(3, 30.0),
        ];

        let runs = prepare_background_runs(&fragments, &spans);

        assert_eq!(
            runs.len(),
            2,
            "the two rounded spans merge, and the square and negative ones merge as both are square"
        );
        assert_eq!((runs[0].x, runs[0].width, runs[0].radius), (0.0, 20.0, 3.0));
        assert_eq!(
            (runs[1].x, runs[1].width, runs[1].radius),
            (20.0, 20.0, 0.0),
            "a negative radius is square"
        );
    }

    #[test]
    fn transparent_backgrounds_do_not_create_runs() {
        let spans = vec![ResolvedTextSpan::plain(
            Rc::from("hidden"),
            TextStyle::new().background_color(aimer_widget::base::Color::Transparent),
        )];
        let fragments = vec![PreparedFragment {
            span_index: 0,
            text: "hidden".into(),
            source_range: None,
            rendered_source_ranges: aimer_alloc::track(Vec::new()),
            line: 0,
            x: 0.0,
            baseline: 10.0,
            width: 30.0,
            height: 10.0,
            ascent: 8.0,
            descent: 2.0,
            ink: (0.0, 0.0),
        }];

        assert!(prepare_background_runs(&fragments, &spans).is_empty());
    }

    #[test]
    fn border_only_spans_create_merged_outline_runs() {
        let pink = aimer_widget::base::Color::Rgb(255, 92, 150);
        let outlined = |text: &str| {
            let mut span = ResolvedTextSpan::plain(Rc::from(text), TextStyle::default());
            span.border_color = Some(pink);
            span.border_width = Some(1.0);
            span.background_radius = Some(3.0);
            span
        };
        let spans = vec![outlined("a"), outlined("b")];
        let fragment = |span_index: usize, x: f32| PreparedFragment {
            span_index,
            text: "x".into(),
            source_range: None,
            rendered_source_ranges: aimer_alloc::track(Vec::new()),
            line: 0,
            x,
            baseline: 18.0,
            width: 10.0,
            height: 12.0,
            ascent: 8.0,
            descent: 4.0,
            ink: (0.0, 0.0),
        };
        let runs = prepare_background_runs(&[fragment(0, 0.0), fragment(1, 10.0)], &spans);
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].color, aimer_widget::base::Color::Transparent);
        assert_eq!(runs[0].border_color, Some(pink));
        assert_eq!(runs[0].border_width, 1.0);
        assert_eq!(runs[0].radius, 3.0);
        assert_eq!(runs[0].width, 20.0);
    }

    fn fragment_at(span_index: usize, x: f32) -> PreparedFragment {
        PreparedFragment {
            span_index,
            text: "x".into(),
            source_range: None,
            rendered_source_ranges: aimer_alloc::track(Vec::new()),
            line: 0,
            x,
            baseline: 18.0,
            width: 10.0,
            height: 12.0,
            ascent: 8.0,
            descent: 4.0,
            ink: (0.0, 0.0),
        }
    }

    #[test]
    fn a_background_keeps_the_inset_of_its_span_and_only_merges_with_the_same_one() {
        let red = aimer_widget::base::Color::RED;
        let trimmed = |text: &str, inset: Option<f32>| {
            let mut span = ResolvedTextSpan::plain(Rc::from(text), TextStyle::new().background_color(red));
            span.background_inset = inset;
            span
        };
        let spans = vec![
            trimmed("a", Some(2.0)),
            trimmed("b", Some(2.0)),
            trimmed("c", None),
            trimmed("d", Some(-1.0)),
            trimmed("e", Some(f32::NAN)),
        ];
        let fragments: Vec<_> = (0..5).map(|index| fragment_at(index, index as f32 * 10.0)).collect();

        let runs = prepare_background_runs(&fragments, &spans);

        assert_eq!(
            runs.len(),
            2,
            "the two trimmed spans merge, and the untrimmed, negative and NaN ones merge as all are untrimmed"
        );
        assert_eq!((runs[0].x, runs[0].width, runs[0].inset), (0.0, 20.0, 2.0));
        assert_eq!((runs[1].x, runs[1].width, runs[1].inset), (20.0, 30.0, 0.0));
    }

    #[test]
    fn a_background_is_trimmed_by_its_inset_top_and_bottom_in_logical_pixels() {
        let background = |inset: f32| PreparedBackground {
            line: 0,
            x: 10.0,
            y: 20.0,
            width: 30.0,
            height: 24.0,
            color: aimer_widget::base::Color::RED,
            radius: 0.0,
            inset,
            outset: 0.0,
            border_color: None,
            border_width: 0.0,
        };
        // Drawn from an origin of (5, 7).
        assert_eq!(background(0.0).logical_bounds(5.0, 7.0), (15.0, 27.0, 30.0, 24.0));
        assert_eq!(background(3.0).logical_bounds(5.0, 7.0), (15.0, 30.0, 30.0, 18.0));
        // An inset past half the height leaves a line at the middle and never a negative height.
        assert_eq!(background(40.0).logical_bounds(5.0, 7.0), (15.0, 39.0, 30.0, 0.0));
    }

    #[test]
    fn a_background_keeps_the_outset_of_its_span_and_only_merges_with_the_same_one() {
        let red = aimer_widget::base::Color::RED;
        let wide = |text: &str, outset: Option<f32>| {
            let mut span = ResolvedTextSpan::plain(Rc::from(text), TextStyle::new().background_color(red));
            span.background_outset = outset;
            span
        };
        let spans = vec![
            wide("a", Some(3.0)),
            wide("b", Some(3.0)),
            wide("c", None),
            wide("d", Some(-1.0)),
            wide("e", Some(f32::NAN)),
        ];
        let fragments: Vec<_> = (0..5).map(|index| fragment_at(index, index as f32 * 10.0)).collect();

        let runs = prepare_background_runs(&fragments, &spans);

        assert_eq!(
            runs.len(),
            2,
            "the two wide spans merge, and the plain, negative and NaN ones merge as all are plain"
        );
        assert_eq!((runs[0].x, runs[0].width, runs[0].outset), (0.0, 20.0, 3.0));
        assert_eq!((runs[1].x, runs[1].width, runs[1].outset), (20.0, 30.0, 0.0));
    }

    #[test]
    fn a_background_reaches_beyond_its_text_by_its_outset_at_the_left_and_at_the_right_in_logical_pixels() {
        let background = |outset: f32| PreparedBackground {
            line: 0,
            x: 10.0,
            y: 20.0,
            width: 30.0,
            height: 24.0,
            color: aimer_widget::base::Color::RED,
            radius: 0.0,
            inset: 0.0,
            outset,
            border_color: None,
            border_width: 0.0,
        };
        // Drawn from an origin of (5, 7).
        assert_eq!(background(0.0).logical_bounds(5.0, 7.0), (15.0, 27.0, 30.0, 24.0));
        assert_eq!(background(3.0).logical_bounds(5.0, 7.0), (12.0, 27.0, 36.0, 24.0));
    }
}
