//! Where a glyph's quad goes on screen: the origin of its span plus its place within it.
//!
//! The two are whole pixels each. Rounding their sum instead would round every letter
//! differently as the span moves by a fraction of a pixel, so the letters of a scrolling
//! or animating label would shuffle against each other.

/// Snaps a position onto the device pixel grid.
///
/// Glyphs are rasterized at a single phase — [`GlyphKey`](crate::glyph_rasterizer::GlyphKey)'s `subpixel_x` and
/// `subpixel_y` are always `0` — so the bitmap in the atlas is drawn as if its
/// origin were a whole pixel. The quad's size already equals the bitmap's, so
/// placing that quad on a whole pixel makes every texel land on exactly one
/// pixel; placing it anywhere else makes the linear atlas sampler blend each
/// texel across two, which costs contrast and stroke weight.
///
/// Layout positions are fractional (advances, glyph bearings and a centred
/// line's alignment offset all are), so without this a piece of text renders
/// differently depending on where it happens to sit — most visibly for a label
/// centred in a box too narrow for it, which lands on a half pixel.
#[inline]
fn snap_to_pixel_grid(position: [f32; 2]) -> [f32; 2] {
    [position[0].round(), position[1].round()]
}

/// A glyph's place within its span, from where layout put it and the alignment shift of its
/// line. Worked out once for a paint template, so a moving span rounds nothing per glyph.
#[inline]
pub(crate) fn glyph_place(glyph: [f32; 2], line_offset: f32) -> [f32; 2] {
    let [x, y] = snap_to_pixel_grid(glyph);
    [x + line_offset.round(), y]
}

/// Where a span starts: the origin of its text run plus how far the spans before it reach.
#[inline]
pub(crate) fn span_origin(run: [f32; 2], pen: [f32; 2]) -> [f32; 2] {
    let run = snap_to_pixel_grid(run);
    let pen = snap_to_pixel_grid(pen);
    [run[0] + pen[0], run[1] + pen[1]]
}

/// Columns of one width that glyphs of a monospaced run are placed in.
///
/// A run's own advances are rarely whole pixels, so where they are rounded, a letter's pixel
/// depends on how far into its run it is, and it moves when the run begins somewhere else (a
/// terminal changing the color of the letters before it). Here a glyph is placed from its
/// column instead. With a cell of whole device pixels, and runs that start on a multiple of
/// it, a column is the same pixel in every run.
#[derive(Clone, Copy, Debug)]
pub(crate) struct CellGrid {
    width: f32,
}

impl CellGrid {
    /// A grid of cells `width` device pixels wide; `None` for no width or an unusable one.
    #[inline]
    pub(crate) fn new(width: Option<f32>) -> Option<Self> {
        width
            .filter(|width| width.is_finite() && *width > 0.0)
            .map(|width| Self { width })
    }

    /// The place within its span of a `glyph` that layout put at `pen`, `advance` wide.
    ///
    /// The column is read from the pen and not counted, because layout leaves blank glyphs
    /// out. The font's own cell is the advance over the cells it covers; a glyph without an
    /// advance (a mark) says nothing of it, and is taken to be of a font that fits the grid.
    #[inline]
    pub(crate) fn place(self, glyph: [f32; 2], pen: f32, advance: f32) -> [f32; 2] {
        let font_cell = if advance > 0.0 {
            advance / (advance / self.width).round().max(1.0)
        } else {
            self.width
        };
        let column = (pen / font_cell).round();
        let [bearing, y] = snap_to_pixel_grid([glyph[0] - pen, glyph[1]]);
        [(column * self.width).round() + bearing, y]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_glyph_quad_is_placed_on_a_whole_pixel() {
        assert_eq!(snap_to_pixel_grid([10.4, 20.6]), [10.0, 21.0]);
        assert_eq!(snap_to_pixel_grid([-3.4, -0.2]), [-3.0, -0.0]);
        assert_eq!(snap_to_pixel_grid([7.0, 9.0]), [7.0, 9.0]);
    }

    // The defect this guards: letters rounded from the sum of where the run starts
    // and where they sit within it cross a pixel boundary one at a time, so a label
    // that moves by a fraction of a pixel (scrolling, an animating tab, a centred
    // line in a resizing box) has its letters shuffle against each other.
    #[test]
    fn a_run_keeps_its_letter_spacing_wherever_it_starts() {
        let glyphs = [
            [0.0, 0.0],
            [31.332, 0.25],
            [48.849, 0.5],
            [54.206, 0.75],
            [158.942, 0.4],
        ];
        let place = |run: [f32; 2], pen: [f32; 2], line_offset: f32| -> Vec<[f32; 2]> {
            glyphs
                .iter()
                .map(|&glyph| {
                    let origin = span_origin(run, pen);
                    let place = glyph_place(glyph, line_offset);
                    [origin[0] + place[0], origin[1] + place[1]]
                })
                .collect()
        };
        let spacing = |placed: &[[f32; 2]]| -> Vec<[f32; 2]> {
            placed
                .iter()
                .map(|at| [at[0] - placed[0][0], at[1] - placed[0][1]])
                .collect()
        };
        let still = spacing(&place([0.0, 0.0], [0.0, 0.0], 0.0));

        for step in -100..=100 {
            let shift = step as f32 * 0.07;
            for (run, pen, line_offset) in [
                ([40.0 + shift, 12.0 + shift], [0.0, 0.0], 0.0),
                ([40.0, 12.0], [shift, shift], 0.0),
                ([40.0, 12.0], [0.0, 0.0], shift),
            ] {
                let placed = place(run, pen, line_offset);

                assert_eq!(
                    spacing(&placed),
                    still,
                    "run {run:?}, pen {pen:?}, offset {line_offset}"
                );
                for (at, glyph) in placed.iter().zip(&glyphs) {
                    assert_eq!(*at, snap_to_pixel_grid(*at), "a glyph left the pixel grid");
                    let exact = run[0] + pen[0] + line_offset + glyph[0];
                    assert!((at[0] - exact).abs() <= 1.5, "{at:?} strayed from {exact}");
                }
            }
        }
    }

    /// Where a row of `columns` glyphs lands when it is drawn as one run up to `split` and a
    /// second run from there on, the way a terminal draws a change of color.
    fn split_row(columns: usize, split: usize, advance: f32, cell: f32) -> Vec<f32> {
        let cells = CellGrid::new(Some(cell)).expect("a usable cell width");
        (0..columns)
            .map(|column| {
                let start = if column < split { 0 } else { split };
                let pen = (column - start) as f32 * advance;
                let origin = span_origin([24.0 + start as f32 * cell, 0.0], [0.0, 0.0]);
                origin[0] + cells.place([pen + 1.3, 4.0], pen, advance)[0]
            })
            .collect()
    }

    // The defect this guards: a terminal letter moved by a pixel whenever the color run it is
    // in began at another column, though its own column had not changed.
    #[test]
    fn a_cell_glyph_stays_put_wherever_its_run_starts() {
        // FiraCode at 28 device pixels, in cells of 17; and a cell wider than the advance.
        for (advance, cell) in [(17.230_77, 17.0), (16.6, 17.0), (9.0, 9.0)] {
            let whole = split_row(300, 0, advance, cell);
            for split in 1..300 {
                assert_eq!(
                    split_row(300, split, advance, cell),
                    whole,
                    "split at {split}, advance {advance}"
                );
            }
            for (column, x) in whole.iter().enumerate() {
                assert_eq!(*x, 25.0 + column as f32 * cell, "column {column}");
            }
        }
    }

    #[test]
    fn a_cell_glyph_that_spans_or_follows_wide_ones_keeps_its_column() {
        let cells = CellGrid::new(Some(17.0)).expect("a usable cell width");
        // A glyph two cells wide at column 40, and the one after it.
        assert_eq!(cells.place([40.0 * 17.23, 0.0], 40.0 * 17.23, 34.46), [680.0, 0.0]);
        assert_eq!(cells.place([42.0 * 17.23, 0.0], 42.0 * 17.23, 17.23), [714.0, 0.0]);
        // A ligature drawn from its last cell reaches back over the ones before it.
        assert_eq!(cells.place([17.23 - 16.0, 0.0], 17.23, 17.23), [1.0, 0.0]);
        // A mark with no advance is placed from the pen, not divided by it.
        assert_eq!(cells.place([17.23 - 10.0, 0.0], 17.23, 0.0), [7.0, 0.0]);
    }

    #[test]
    fn an_unusable_cell_width_is_no_grid() {
        for width in [None, Some(0.0), Some(-3.0), Some(f32::NAN), Some(f32::INFINITY)] {
            assert!(CellGrid::new(width).is_none(), "{width:?}");
        }
    }
}
