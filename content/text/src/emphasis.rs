//! The mark an emphasised run of text gets: a solid pill with the words on it, which appears larger than the words and
//! closes onto them, then fades. It is the same pop a text field gives a range it was asked to locate.
//!
//! A run that wraps is one shape around its lines, drawn as an editor draws a selection, and it scales as one piece, so it
//! reads as something lifted off the page. A run that ends one line and starts the next, with no width in common, is two
//! shapes, and each scales about itself: one pivot between them would send both away from their words.
//!
//! The mark is a child of its paragraph with a layer of its own, scaled the way `Scalable` scales its child: it is
//! painted once at its settled size, and each frame only the layer's scale and opacity change. The layer escapes every
//! ancestor clip, so the mark is whole however close it is to the edge of what holds the text.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use aimer_attribute::ResolvedSize;
use aimer_style::{FontFamily, FontStyle};
use aimer_widget::base::BuildContext;
use aimer_widget::{Drawable, Element, EventElement, EventTreeRole, LayoutElement, Rebuildable, VisitorElement};

use crate::selection_shape;

/// The most separate shapes the words of a paragraph are marked with, each in a layer of its own. A run of words is one
/// shape or two.
pub(crate) const LAYERS: usize = 2;
/// How far the pill is from the words once it has closed, in logical pixels.
const SETTLED: f32 = 2.0;
/// How far through the pulse the mark begins to fade.
const FADE_FROM: f32 = 0.6;
/// How round the corners of the mark are, in logical pixels: the ones that point out and the ones that point in.
const RADIUS: f32 = 4.0;
/// The lightest the words on the mark are drawn, so they stand out on the fill.
const INK_WEIGHT: u16 = 600;
/// The dark ink of a mark.
const DARK_INK: (u8, u8, u8) = (18, 18, 22);

/// A rectangle as `[left, top, right, bottom]`, in logical pixels.
pub(crate) type Edges = [f32; 4];

/// Where the pills of a mark are once settled.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Mark {
    pub lines: Vec<Edges>,
    pub bounds: Edges,
}

impl Mark {
    /// The marks over the boxes of the emphasised pieces of text, given in reading order: one for each shape the boxes
    /// make, and no more than [`LAYERS`].
    pub fn over(pieces: impl IntoIterator<Item = Edges>) -> Vec<Self> {
        let mut lines: Vec<Edges> = Vec::new();
        for piece in pieces {
            let middle = (piece[1] + piece[3]) * 0.5;
            match lines.last_mut() {
                Some(line) if middle >= line[1] && middle <= line[3] => *line = union(*line, piece),
                _ => lines.push(piece),
            }
        }
        for line in &mut lines {
            *line = [
                line[0] - SETTLED,
                line[1] - SETTLED,
                line[2] + SETTLED,
                line[3] + SETTLED,
            ];
        }
        // Where each shape after the first begins.
        let mut breaks = Vec::new();
        for index in 1..lines.len() {
            let (above, mut below) = (lines[index - 1], lines[index]);
            let next_line = below[1] - above[3] < below[3] - below[1];
            // Lines join where one is under the other. A run that ends one line and starts the next may share no width
            // with itself, and one outline round both would cross over itself.
            let under = below[0] < above[2] && below[2] > above[0];
            if next_line && under {
                let seam = (above[3] + below[1]) * 0.5;
                lines[index - 1][3] = seam;
                below[1] = seam;
                // Ends that nearly line up would make a step too small to round.
                for (edge, outer) in [(0, f32::min as fn(f32, f32) -> f32), (2, f32::max)] {
                    if (lines[index - 1][edge] - below[edge]).abs() < 2.0 * RADIUS {
                        below[edge] = outer(lines[index - 1][edge], below[edge]);
                        lines[index - 1][edge] = below[edge];
                    }
                }
            } else {
                below[1] = below[1].max(above[3] + 1.0);
                if breaks.len() + 1 < LAYERS {
                    breaks.push(index);
                }
            }
            lines[index] = below;
        }
        let mut marks = Vec::new();
        for start in breaks.into_iter().rev().chain([0]) {
            let lines = lines.split_off(start);
            if let Some(bounds) = lines.iter().copied().reduce(union) {
                marks.push(Self { lines, bounds });
            }
        }
        marks.reverse();
        marks
    }

    /// The point the mark scales about: its middle, moved sideways to where every line has words. A shape grown about
    /// such a point still covers what it covered, so no word shows from under it.
    pub fn pivot(&self) -> (f32, f32) {
        let (x, y) = (
            (self.bounds[0] + self.bounds[2]) * 0.5,
            (self.bounds[1] + self.bounds[3]) * 0.5,
        );
        let (from, to) = self
            .lines
            .iter()
            .fold((f32::NEG_INFINITY, f32::INFINITY), |(from, to), line| {
                (from.max(line[0]), to.min(line[2]))
            });
        if from <= to { (x.clamp(from, to), y) } else { (x, y) }
    }

    /// The outline of the mark, from the corner of its bounds.
    fn outline(&self) -> Vec<aimer_cupid::svg::SvgPathCommand> {
        let [left, top, _, _] = self.bounds;
        let rows: Vec<selection_shape::Row> = self
            .lines
            .iter()
            .map(|line| selection_shape::Row {
                left: line[0] - left,
                top: line[1] - top,
                right: line[2] - left,
                bottom: line[3] - top,
            })
            .collect();
        selection_shape::outline(&rows, RADIUS)
    }
}

/// How large the mark is, `phase` of the way through the pulse: closing quickly at first and settling slowly.
pub(crate) fn scale_at(phase: f32, peak: f32) -> f32 {
    1.0 + (peak - 1.0) * (1.0 - phase.clamp(0.0, 1.0)).powi(3)
}

/// How opaque the mark is, `phase` of the way through the pulse: solid, then fading to nothing.
pub(crate) fn opacity_at(phase: f32) -> f32 {
    (1.0 - (phase - FADE_FROM) / (1.0 - FADE_FROM)).clamp(0.0, 1.0)
}

/// The ink that reads on a fill of this colour: dark or white, whichever contrasts more with it.
fn ink_on(red: u8, green: u8, blue: u8) -> (u8, u8, u8) {
    // The relative luminance and contrast ratio of WCAG.
    let luminance = |red: u8, green: u8, blue: u8| {
        let linear = |value: u8| {
            let value = f32::from(value) / 255.0;
            if value <= 0.04045 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(red) + 0.7152 * linear(green) + 0.0722 * linear(blue)
    };
    let fill = luminance(red, green, blue) + 0.05;
    let dark = fill / (luminance(DARK_INK.0, DARK_INK.1, DARK_INK.2) + 0.05);
    if dark >= 1.05 / fill { DARK_INK } else { (255, 255, 255) }
}

/// One piece of text on the mark, where it sits in its paragraph.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Run {
    pub text: Arc<str>,
    pub x: f32,
    /// The width the text takes in the paragraph, when it is known.
    pub width: Option<f32>,
    pub baseline: f32,
    pub font_size: f32,
    pub font_family: FontFamily,
    pub font_style: FontStyle,
    pub font_weight: u16,
    pub italic: bool,
}

/// What a paragraph's mark looks like once settled, in logical pixels from the paragraph's origin.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Drawing {
    pub mark: Mark,
    pub runs: Vec<Run>,
    pub color: (u8, u8, u8, u8),
    /// How large the mark begins.
    pub peak: f32,
    /// The size of the paragraph the mark belongs to.
    pub size: (f32, f32),
}

impl Drawing {
    /// How far the settled mark reaches past its paragraph, as `[left, top, right, bottom]`.
    pub fn outsets(&self) -> [f32; 4] {
        let [left, top, right, bottom] = self.mark.bounds;
        [
            (-left).max(0.0),
            (-top).max(0.0),
            (right - self.size.0).max(0.0),
            (bottom - self.size.1).max(0.0),
        ]
    }

    /// The transform of the mark's layer that scales it by `scale` about its pivot.
    pub fn transform(&self, scale: f32) -> aimer_cupid::utilities::Mat3 {
        let [left, top, _, _] = self.outsets();
        let (x, y) = self.mark.pivot();
        // The layer's origin is the corner its outsets moved it to.
        let mut transform = aimer_cupid::utilities::Mat3::scale(scale, scale);
        transform.cols[2][0] = (x + left) * (1.0 - scale);
        transform.cols[2][1] = (y + top) * (1.0 - scale);
        transform
    }
}

/// The drawing a paragraph hands to its mark.
pub(crate) type SharedDrawing = Rc<RefCell<Option<Drawing>>>;

/// The layer a mark is painted in. The paragraph that owns it sets the layer's scale and opacity.
pub(crate) struct RawEmphasisMark {
    drawing: SharedDrawing,
    recorded: RefCell<Option<Drawing>>,
}

impl RawEmphasisMark {
    pub fn new(drawing: SharedDrawing) -> Self {
        Self {
            drawing,
            recorded: RefCell::new(None),
        }
    }
}

impl VisitorElement for RawEmphasisMark {}

impl Element for RawEmphasisMark {
    fn name(&self) -> &'static str {
        "EmphasisMark"
    }
}

impl EventElement for RawEmphasisMark {
    fn event_tree_role(&self) -> EventTreeRole {
        EventTreeRole::Transparent
    }
}

impl Rebuildable for RawEmphasisMark {}

impl LayoutElement for RawEmphasisMark {
    fn computed_size(&self, ctx: &BuildContext) -> ResolvedSize {
        let (width, height) = self
            .drawing
            .borrow()
            .as_ref()
            .map_or((0.0, 0.0), |drawing| drawing.size);
        ResolvedSize { width, height }
    }
}

impl Drawable for RawEmphasisMark {
    fn can_paint(&self, ctx: &BuildContext) -> bool {
        ctx.device_scale.is_finite() && ctx.device_scale > 0.0
    }

    fn sync_paint_state(&self, ctx: &BuildContext) -> bool {
        ctx.set_local_v2_clip_escape(true)
    }

    fn paint_outsets(&self, _ctx: &BuildContext) -> Option<[f32; 4]> {
        self.drawing.borrow().as_ref().map(Drawing::outsets)
    }

    fn paint_needs_recording(&self, _ctx: &BuildContext) -> bool {
        *self.drawing.borrow() != *self.recorded.borrow()
    }

    fn paint(&self, ctx: &BuildContext) {
        use aimer_cupid::text_pipeline::TextOverflowMode;
        use aimer_cupid::text_pipeline::text_layout::TextHorizontalAlign;
        use aimer_cupid::utilities::{Color, Rect, Vec2d};

        let drawing = self.drawing.borrow().clone();
        let canvas = aimer_canvas::Canvas::of(ctx);
        if let Some(drawing) = &drawing {
            let [origin_x, origin_y, _, _] = drawing.outsets();
            let (red, green, blue, alpha) = drawing.color;
            let [left, top, right, bottom] = drawing.mark.bounds;
            let scene = selection_shape::scene(
                drawing.mark.outline(),
                right - left,
                bottom - top,
                aimer_cupid::svg::SvgColor::rgba8(red, green, blue, alpha),
            );
            canvas.draw_svg(
                Arc::new(scene),
                Rect::new(left + origin_x, top + origin_y, right - left, bottom - top),
                Arc::from([]),
            );

            // The heavier words are wider than the ones the paragraph placed, so all of them are drawn that much smaller
            // and none runs into the next.
            let fit = drawing.runs.iter().fold(1.0_f32, |fit, run| {
                let Some(width) = run.width else { return fit };
                let heavy = ctx.canvas.measure_text_metrics_styled(
                    &run.text,
                    run.font_size,
                    0.0,
                    run.font_family,
                    run.font_style,
                    run.font_weight.max(INK_WEIGHT),
                );
                let heavy = heavy.width;
                if heavy > width && width > 0.0 {
                    fit.min(width / heavy)
                } else {
                    fit
                }
            });
            let ink = ink_on(red, green, blue);
            let ink = Color::rgba8(ink.0, ink.1, ink.2, alpha);
            for run in &drawing.runs {
                if run.italic {
                    canvas.set_italic(true);
                }
                canvas.draw_text_styled(
                    Arc::clone(&run.text),
                    Vec2d::new(run.x + origin_x, run.baseline + origin_y),
                    run.font_size * fit,
                    ink,
                    None,
                    None,
                    TextOverflowMode::Clip,
                    TextHorizontalAlign::Left,
                    run.font_family,
                    run.font_style,
                    run.font_weight.max(INK_WEIGHT),
                    None,
                    true,
                );
                if run.italic {
                    canvas.set_italic(false);
                }
            }
        }
        canvas.finish();
        *self.recorded.borrow_mut() = drawing;
    }
}

fn union(a: Edges, b: Edges) -> Edges {
    [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mark_begins_at_the_peak_and_closes_onto_the_words() {
        assert_eq!(scale_at(0.0, 1.4), 1.4);
        assert_eq!(scale_at(1.0, 1.4), 1.0);
        assert_eq!(scale_at(0.0, 1.0), 1.0, "a mark asked not to grow does not");
        assert!(scale_at(0.5, 1.4) - 1.0 < 0.2, "it closes fast at first");
    }

    #[test]
    fn the_mark_scales_about_its_middle_even_where_it_reaches_past_the_paragraph() {
        let mark = Mark::over([[0.0, 0.0, 60.0, 16.0]]).remove(0);
        let drawing = Drawing {
            mark,
            runs: Vec::new(),
            color: (0, 0, 0, 255),
            peak: 1.4,
            size: (600.0, 16.0),
        };
        assert_eq!(drawing.outsets(), [SETTLED, SETTLED, 0.0, SETTLED]);
        let transform = drawing.transform(1.4);
        // The middle of the mark, from the layer's grown corner, does not move.
        let (x, y) = (30.0 + SETTLED, 8.0 + SETTLED);
        assert!((x * 1.4 + transform.cols[2][0] - x).abs() < 0.001);
        assert!((y * 1.4 + transform.cols[2][1] - y).abs() < 0.001);
    }

    #[test]
    fn pieces_on_one_line_share_a_row_and_wrapped_lines_meet_even_with_space_between_them() {
        let mark = Mark::over([
            [100.0, 0.0, 200.0, 17.0],
            [200.0, 2.0, 260.0, 16.0],
            [0.0, 25.0, 180.0, 42.0],
        ])
        .remove(0);
        assert_eq!(mark.lines.len(), 2);
        assert_eq!(mark.lines[0][2], 260.0 + SETTLED);
        assert_eq!(mark.lines[0][3], mark.lines[1][1]);
    }

    #[test]
    fn lines_that_nearly_end_together_end_together() {
        let mark = Mark::over([[0.0, 0.0, 300.0, 17.0], [0.0, 20.0, 295.0, 37.0]]).remove(0);
        assert_eq!(mark.lines[1][2], mark.lines[0][2]);
    }

    #[test]
    fn a_run_that_shares_no_width_with_itself_is_two_shapes_that_scale_about_themselves() {
        let marks = Mark::over([[500.0, 0.0, 600.0, 17.0], [0.0, 20.0, 200.0, 37.0]]);
        let pivots: Vec<f32> = marks.iter().map(|mark| mark.pivot().0).collect();
        assert_eq!(pivots, [550.0, 100.0]);
    }

    #[test]
    fn the_pivot_is_where_every_line_has_words() {
        let mark = Mark::over([[0.0, 0.0, 900.0, 17.0], [0.0, 20.0, 300.0, 37.0]]).remove(0);
        assert_eq!(mark.pivot().0, 300.0 + SETTLED);
    }

    #[test]
    fn the_ink_is_the_one_that_contrasts_more() {
        assert_eq!(ink_on(89, 180, 222), DARK_INK);
        assert_eq!(ink_on(230, 112, 120), DARK_INK);
        assert_eq!(ink_on(20, 40, 120), (255, 255, 255));
    }

    #[test]
    fn the_mark_is_solid_and_then_fades_away() {
        assert_eq!(opacity_at(0.0), 1.0);
        assert_eq!(opacity_at(FADE_FROM), 1.0);
        assert!(opacity_at(0.8) > 0.0 && opacity_at(0.8) < 1.0);
        assert_eq!(opacity_at(1.0), 0.0);
        assert!(Mark::over([]).is_empty());
    }
}
