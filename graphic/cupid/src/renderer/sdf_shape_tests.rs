//! A morphing shape draws through the real renderer, from baked distance fields.

use std::sync::Arc;

use aimer_shape::{ShapePreset, ShapeSdf};

use super::mask_group_tests::{SIZE, near, pixel, record, render};
use crate::AntiAlias;
use crate::draw_cmd::{DrawCommand, Rect, RenderTree};
use crate::effects::{SDF_PIPELINE_NAME, SdfDraw};

const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
const BLUE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
const NONE: [f32; 4] = [0.0; 4];

fn draw(from: &Arc<ShapeSdf>, to: &Arc<ShapeSdf>, mix: f32) -> SdfDraw {
    SdfDraw {
        shape_box: [0.0, 0.0, 64.0, 64.0],
        from: from.path_id(),
        to: to.path_id(),
        mix,
        softness: 0.0,
        outline: 0.0,
        glow: 0.0,
        fill: RED,
        outline_color: NONE,
        glow_color: NONE,
    }
}

fn custom(draw: &SdfDraw) -> DrawCommand {
    DrawCommand::DrawCustom {
        pipeline_name: Arc::from(SDF_PIPELINE_NAME),
        data: draw.encode(),
    }
}

/// root -> node at (32, 32), 64x64, recording `commands` in local space.
fn scene(commands: Vec<DrawCommand>) -> RenderTree {
    let tree = RenderTree::new();
    let root = tree.add_root(Rect::new(0.0, 0.0, SIZE as f32, SIZE as f32)).unwrap();
    let node = tree.add_child(root, Rect::new(32.0, 32.0, 64.0, 64.0)).unwrap();
    record(&tree, node, commands);
    tree
}

fn fields(from: ShapePreset, to: ShapePreset) -> (Arc<ShapeSdf>, Arc<ShapeSdf>) {
    (ShapeSdf::preset(from), ShapeSdf::preset(to))
}

fn alpha(pixels: &[u8], x: u32, y: u32) -> u8 {
    pixel(pixels, x, y)[3]
}

#[test]
fn a_shape_with_no_morph_is_its_outline_filled() {
    let (circle, square) = fields(ShapePreset::Circle, ShapePreset::Square);
    for antialiasing in [AntiAlias::Analytic, AntiAlias::Msaa4x] {
        let pixels = render(antialiasing, &scene(vec![custom(&draw(&circle, &square, 0.0))]));
        // The node sits at (32, 32), so local (32, 32) is the target's (64, 64).
        near(pixel(&pixels, 64, 64), [255, 0, 0, 255], 2, "the centre of the circle");
        // The box's corner is farther than the radius from the centre.
        near(
            pixel(&pixels, 34, 34),
            [0, 0, 0, 0],
            0,
            "the corner of the box, outside a circle",
        );
        near(pixel(&pixels, 20, 64), [0, 0, 0, 0], 0, "left of the box");
        near(pixel(&pixels, 64, 100), [0, 0, 0, 0], 0, "below the box");
    }
}

#[test]
fn the_morph_runs_from_the_first_outline_to_the_second() {
    let (circle, square) = fields(ShapePreset::Circle, ShapePreset::Square);
    // Local (8, 8): outside the circle, inside the square's rounded corner.
    let corner = (40, 40);
    let at = |mix: f32| {
        let pixels = render(AntiAlias::Analytic, &scene(vec![custom(&draw(&circle, &square, mix))]));
        alpha(&pixels, corner.0, corner.1)
    };
    assert_eq!(at(0.0), 0, "a circle leaves the corner empty");
    assert_eq!(at(1.0), 255, "a rounded square fills it");
    let (middle, near_end) = (at(0.5), at(0.8));
    assert!(
        middle > 0 && near_end >= middle,
        "coverage grows along the morph: {middle}, {near_end}"
    );
}

#[test]
fn an_overshooting_mix_overshoots_the_shape() {
    let (circle, square) = fields(ShapePreset::Circle, ShapePreset::Square);
    // Past the square the distance keeps growing inwards: the corner is covered
    // even deeper, and at a negative mix the circle shrinks past itself.
    let pixels = render(AntiAlias::Analytic, &scene(vec![custom(&draw(&circle, &square, -2.0))]));
    assert_eq!(alpha(&pixels, 64, 64), 255, "the middle is still inside");
    assert_eq!(alpha(&pixels, 40, 40), 0);
}

#[test]
fn an_outline_ring_is_drawn_inside_the_edge() {
    let (circle, square) = fields(ShapePreset::Circle, ShapePreset::Square);
    let mut ring = draw(&circle, &square, 0.0);
    ring.outline = 0.1; // 6.4 px
    ring.outline_color = BLUE;
    let pixels = render(AntiAlias::Analytic, &scene(vec![custom(&ring)]));
    // Local (32, 3) is 3 px inside the circle's top edge.
    near(pixel(&pixels, 64, 35), [0, 0, 255, 255], 6, "inside the ring");
    near(pixel(&pixels, 64, 64), [255, 0, 0, 255], 2, "the fill in the middle");
}

#[test]
fn a_glow_fades_out_from_the_edge() {
    let (circle, square) = fields(ShapePreset::Circle, ShapePreset::Square);
    let mut glowing = draw(&circle, &square, 0.0);
    glowing.glow = 0.125; // 8 px, as far as the field reaches
    glowing.glow_color = BLUE;
    let pixels = render(AntiAlias::Analytic, &scene(vec![custom(&glowing)]));
    // Local (32, -2) is 2 px above the circle's top edge; (32, -7) is 7 px.
    let (close, far) = (alpha(&pixels, 64, 30), alpha(&pixels, 64, 25));
    assert!(close > far && far > 0, "the halo fades with distance: {close}, {far}");
    near(pixel(&pixels, 64, 64), [255, 0, 0, 255], 2, "the fill is untouched");
}

#[test]
fn a_shape_is_clipped_and_takes_the_inherited_opacity() {
    let (circle, square) = fields(ShapePreset::Circle, ShapePreset::Square);
    let tree = scene(vec![
        DrawCommand::PushClip {
            rect: Rect::new(0.0, 0.0, 32.0, 64.0),
            border_radius: [0.0; 4],
        },
        custom(&draw(&circle, &square, 0.0)),
        DrawCommand::PopClip,
    ]);
    let pixels = render(AntiAlias::Analytic, &tree);
    near(pixel(&pixels, 48, 64), [255, 0, 0, 255], 2, "left of the clip's edge");
    near(pixel(&pixels, 80, 64), [0, 0, 0, 0], 0, "right of it");
}

#[test]
fn a_shape_nobody_holds_draws_nothing() {
    let (circle, square) = fields(ShapePreset::Circle, ShapePreset::Square);
    let mut lost = draw(&circle, &square, 0.0);
    lost.to = aimer_shape::ShapePathId(0xdead_beef);
    let pixels = render(AntiAlias::Analytic, &scene(vec![custom(&lost)]));
    near(pixel(&pixels, 64, 64), [0, 0, 0, 0], 0, "nothing was drawn");
}

#[test]
fn shapes_order_with_the_commands_around_them() {
    let (circle, square) = fields(ShapePreset::Circle, ShapePreset::Square);
    let mut blue = draw(&circle, &square, 0.0);
    blue.shape_box = [16.0, 16.0, 32.0, 32.0];
    blue.fill = BLUE;
    let tree = scene(vec![custom(&draw(&circle, &square, 0.0)), custom(&blue)]);
    let pixels = render(AntiAlias::Analytic, &tree);
    near(pixel(&pixels, 64, 64), [0, 0, 255, 255], 2, "the later shape is on top");
    near(
        pixel(&pixels, 44, 64),
        [255, 0, 0, 255],
        2,
        "the earlier one shows beside it",
    );
}

/// Writes a contact sheet of a morph to `SDF_CAPTURE_DIR`; a look at the real
/// output, not an assertion.
/// `SDF_CAPTURE_DIR=/path cargo nextest run -p aimer_cupid sdf_contact_sheet --run-ignored only`
#[test]
#[ignore = "writes images"]
fn sdf_contact_sheet() {
    let Ok(dir) = std::env::var("SDF_CAPTURE_DIR") else {
        return;
    };
    let chain = [
        ShapePreset::Circle,
        ShapePreset::Cookie9,
        ShapePreset::Heart,
        ShapePreset::Boom,
        ShapePreset::Pill,
    ];
    let steps = 6;
    let columns = (chain.len() - 1) * steps;
    let (mut sheet, width) = (Vec::new(), columns as u32 * SIZE);
    let mut rows: Vec<Vec<u8>> = vec![Vec::new(); SIZE as usize];
    for hop in 0..chain.len() - 1 {
        let (from, to) = fields(chain[hop], chain[hop + 1]);
        for step in 0..steps {
            let mut look = draw(&from, &to, step as f32 / steps as f32);
            look.fill = [0.2, 0.5, 1.0, 1.0];
            look.outline = 0.04;
            look.outline_color = [1.0, 1.0, 1.0, 1.0];
            look.glow = 0.1;
            look.glow_color = [0.2, 0.5, 1.0, 0.6];
            let pixels = render(AntiAlias::Msaa4x, &scene(vec![custom(&look)]));
            for (y, row) in rows.iter_mut().enumerate() {
                row.extend_from_slice(&pixels[y * SIZE as usize * 4..(y + 1) * SIZE as usize * 4]);
            }
        }
    }
    for row in rows {
        sheet.extend(row);
    }
    let mut ppm = format!("P6\n{width} {SIZE}\n255\n").into_bytes();
    // Over a dark backdrop, dropping alpha.
    for texel in sheet.chunks_exact(4) {
        let a = f32::from(texel[3]) / 255.0;
        for channel in &texel[..3] {
            ppm.push((f32::from(*channel) + 24.0 * (1.0 - a)).min(255.0) as u8);
        }
    }
    std::fs::write(format!("{dir}/sdf_sheet.ppm"), ppm).unwrap();
}

/// What `ClipShape::morph` records: the fade marker, then the blend as the mask,
/// over a child that fills its whole box.
fn clipped_scene(mix: f32) -> (RenderTree, Arc<ShapeSdf>, Arc<ShapeSdf>) {
    let (circle, square) = fields(ShapePreset::Circle, ShapePreset::Square);
    let tree = RenderTree::new();
    let root = tree.add_root(Rect::new(0.0, 0.0, SIZE as f32, SIZE as f32)).unwrap();
    let group = tree.add_child(root, Rect::new(32.0, 32.0, 64.0, 64.0)).unwrap();
    let content = tree.add_child(group, Rect::new(0.0, 0.0, 64.0, 64.0)).unwrap();
    let mut mask = draw(&circle, &square, mix);
    mask.fill = [1.0; 4];
    record(
        &tree,
        group,
        vec![
            DrawCommand::DrawCustom {
                pipeline_name: Arc::from(crate::draw_cmd::FADE_MASK_PIPELINE_NAME),
                data: Arc::from(Vec::new()),
            },
            custom(&mask),
        ],
    );
    record(
        &tree,
        content,
        vec![DrawCommand::FillRect {
            rect: Rect::new(0.0, 0.0, 64.0, 64.0),
            color: crate::utilities::Color::rgba8(0, 255, 0, 255),
            border_radius: [0.0; 4],
            border_width: [0.0; 4],
            border_color: crate::utilities::Color::transparent(),
            outline_width: [0.0; 4],
            outline_color: crate::utilities::Color::transparent(),
        }],
    );
    (tree, circle, square)
}

#[test]
fn a_morph_is_the_mask_a_child_is_clipped_to() {
    for antialiasing in [AntiAlias::Analytic, AntiAlias::Msaa4x] {
        // A circle: the child shows in the middle and not in the box's corner.
        let (tree, _circle, _square) = clipped_scene(0.0);
        let pixels = render(antialiasing, &tree);
        near(
            pixel(&pixels, 64, 64),
            [0, 255, 0, 255],
            3,
            &format!("{antialiasing:?} the middle"),
        );
        assert_eq!(alpha(&pixels, 34, 34), 0, "{antialiasing:?}: the corner of a circle");

        // A rounded square: the corner is inside the shape, so the child shows.
        let (tree, _circle, _square) = clipped_scene(1.0);
        let pixels = render(antialiasing, &tree);
        near(
            pixel(&pixels, 40, 40),
            [0, 255, 0, 255],
            3,
            &format!("{antialiasing:?} a square's corner"),
        );
        // The mask's own white never reaches the target, only the child's green.
        assert_eq!(pixel(&pixels, 64, 64)[0], 0, "{antialiasing:?}: no white from the mask");
        assert_eq!(alpha(&pixels, 2, 2), 0, "{antialiasing:?}: outside the group");
    }
}
