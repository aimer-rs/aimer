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
        let glyphs = [[0.0, 0.0], [31.332, 0.25], [48.849, 0.5], [54.206, 0.75], [158.942, 0.4]];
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
            placed.iter().map(|at| [at[0] - placed[0][0], at[1] - placed[0][1]]).collect()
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

                assert_eq!(spacing(&placed), still, "run {run:?}, pen {pen:?}, offset {line_offset}");
                for (at, glyph) in placed.iter().zip(&glyphs) {
                    assert_eq!(*at, snap_to_pixel_grid(*at), "a glyph left the pixel grid");
                    let exact = run[0] + pen[0] + line_offset + glyph[0];
                    assert!((at[0] - exact).abs() <= 1.5, "{at:?} strayed from {exact}");
                }
            }
        }
    }
}
