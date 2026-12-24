//! Loading the system's emoji font must not pull it into memory: it is a file of about 190 MB that is
//! mapped, and only what is read of it takes memory. One test in a binary of its own, as what is
//! measured is the memory of the whole process.
#![cfg(all(target_os = "macos", feature = "apple-core-text"))]

use aimer_cupid_font::glyph_rasterizer::GlyphRasterizer;
use aimer_cupid_font::text_layout::shape_text;

fn resident_bytes() -> usize {
    let process = std::process::id().to_string();
    let out = std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &process])
        .output()
        .expect("ps runs");
    let kilobytes: usize = String::from_utf8_lossy(&out.stdout)
        .trim()
        .parse()
        .expect("a number of kilobytes");
    kilobytes * 1024
}

#[test]
fn shaping_and_drawing_an_emoji_read_little_of_the_emoji_font() {
    const MB: usize = 1024 * 1024;
    let mut rasterizer = GlyphRasterizer::new();
    drop(shape_text(&mut rasterizer, "plain text", 14.0));
    let before = resident_bytes();

    let shaped = shape_text(&mut rasterizer, "\u{1F600}", 14.0);
    assert_eq!(shaped.clusters.len(), 1);

    // It is drawn, in color, and not left blank.
    let drawn = rasterizer.rasterize_key(shaped.clusters[0].glyphs[0].key, 64.0);
    assert!(
        drawn.is_color && drawn.width > 0 && drawn.height > 0,
        "{} x {}",
        drawn.width,
        drawn.height
    );
    assert!(
        drawn.bitmap.iter().any(|byte| *byte != 0),
        "the picture has something in it"
    );

    let grown = resident_bytes().saturating_sub(before);
    assert!(grown < 50 * MB, "one emoji cost {} MB of resident memory", grown / MB);
}
