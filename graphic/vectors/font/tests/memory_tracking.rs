//! The vectors of shaped and laid out text are counted. One test in a binary of its own, as the
//! counts are of the whole process.

use aimer_alloc::{ShapingMemory, TextLayoutMemory, usage};
use aimer_cupid_font::glyph_rasterizer::GlyphRasterizer;
use aimer_cupid_font::text_layout::{layout_shaped_text_with_interaction, shape_text};

#[test]
fn shaped_and_laid_out_text_is_counted_until_it_is_dropped() {
    let mut rasterizer = GlyphRasterizer::new();
    let text = "let value = compute(input, 42);\n".repeat(40);
    // What the rasterizer itself keeps of a first shaping is not counted against the second.
    drop(shape_text(&mut rasterizer, &text, 14.0));
    let (shaping, layout) = (usage::<ShapingMemory>(), usage::<TextLayoutMemory>());

    let shaped = shape_text(&mut rasterizer, &text, 14.0);
    let clusters = shaped.clusters.capacity() * size_of_val(&shaped.clusters[0]);
    assert!(
        usage::<ShapingMemory>().bytes >= shaping.bytes + clusters,
        "the clusters and their glyphs"
    );

    let laid_out = layout_shaped_text_with_interaction(&shaped, 0.0, 0.0, 400.0);
    let clusters = laid_out.clusters.capacity() * size_of_val(&laid_out.clusters[0]);
    let lines = laid_out.lines.capacity() * size_of_val(&laid_out.lines[0]);
    assert!(usage::<TextLayoutMemory>().bytes >= layout.bytes + clusters + lines);

    drop((shaped, laid_out));
    assert_eq!(usage::<ShapingMemory>().bytes, shaping.bytes);
    assert_eq!(usage::<TextLayoutMemory>().bytes, layout.bytes);
}
