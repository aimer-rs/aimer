//! Sprites draw through the real renderer: cut from a sheet, turned, tinted and
//! added.

use std::sync::Arc;

use super::mask_group_tests::{SIZE, near, pixel, record, render};
use crate::AntiAlias;
use crate::draw_cmd::{DrawCommand, Rect, RenderTree};
use crate::effects::{SPRITE_PIPELINE_NAME, Sprite, SpriteBatch, SpriteFilter, SpriteSheet};
use crate::utilities::Mat3;

const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const WHITE: [u8; 4] = [255; 4];
const NOTHING: [u8; 4] = [0; 4];

/// Red, green, blue and white texels in a row.
fn sheet(filter: SpriteFilter) -> Arc<SpriteSheet> {
    SpriteSheet::from_rgba(4, 1, [RED, GREEN, BLUE, WHITE].concat(), filter).unwrap()
}

fn draw(sheet: &Arc<SpriteSheet>, sprites: &[Sprite]) -> DrawCommand {
    let mut batch = SpriteBatch::new(sheet);
    for sprite in sprites {
        batch.push(sprite);
    }
    DrawCommand::DrawCustom {
        pipeline_name: Arc::from(SPRITE_PIPELINE_NAME),
        data: batch.encode(),
    }
}

/// Renders `commands` in a node at (32, 32), so local (0, 0) is the target's
/// (32, 32).
fn pixels(antialiasing: AntiAlias, commands: Vec<DrawCommand>) -> Vec<u8> {
    let tree = RenderTree::new();
    let root = tree.add_root(Rect::new(0.0, 0.0, SIZE as f32, SIZE as f32)).unwrap();
    let node = tree.add_child(root, Rect::new(32.0, 32.0, 64.0, 64.0)).unwrap();
    record(&tree, node, commands);
    render(antialiasing, &tree)
}

#[test]
fn a_sprite_is_its_part_of_the_sheet_with_hard_edges() {
    let sheet = sheet(SpriteFilter::Nearest);
    let sprite = Sprite::new([1.0, 0.0, 2.0, 1.0]).scale(16.0, 16.0);
    for antialiasing in [AntiAlias::Analytic, AntiAlias::Msaa4x] {
        let out = pixels(antialiasing, vec![draw(&sheet, &[sprite])]);
        near(pixel(&out, 33, 40), GREEN, 0, "no red bleeds in on the left");
        near(pixel(&out, 47, 40), GREEN, 0, "green up to the texel's edge");
        near(pixel(&out, 48, 40), BLUE, 0, "and blue right after it");
        near(pixel(&out, 62, 40), BLUE, 0, "no white bleeds in on the right");
        near(pixel(&out, 66, 40), NOTHING, 0, "right of the sprite");
    }
}

#[test]
fn a_linear_sheet_blends_inside_a_sprite_but_not_past_its_source() {
    let sheet = sheet(SpriteFilter::Linear);
    let out = pixels(
        AntiAlias::Analytic,
        vec![draw(&sheet, &[Sprite::new([1.0, 0.0, 2.0, 1.0]).scale(16.0, 16.0)])],
    );
    near(pixel(&out, 33, 40), GREEN, 1, "the neighbour is out of reach");
    let middle = pixel(&out, 48, 40);
    assert!(middle[1] > 90 && middle[2] > 90, "green meets blue: {middle:?}");
}

#[test]
fn a_sprite_turns_about_its_origin() {
    let sheet = sheet(SpriteFilter::Nearest);
    // Red then green along x; a quarter turn clockwise runs them down y.
    let sprite = Sprite::new([0.0, 0.0, 2.0, 1.0])
        .origin(0.0, 0.5)
        .position(32.0, 32.0)
        .rotation(std::f32::consts::FRAC_PI_2)
        .scale(10.0, 10.0);
    let out = pixels(AntiAlias::Analytic, vec![draw(&sheet, &[sprite])]);
    near(pixel(&out, 64, 69), RED, 0, "red below the origin");
    near(pixel(&out, 64, 79), GREEN, 0, "green below red");
    near(pixel(&out, 74, 64), NOTHING, 0, "nothing where it was before turning");
}

#[test]
fn a_negative_scale_mirrors() {
    let sheet = sheet(SpriteFilter::Nearest);
    let sprite = Sprite::new([0.0, 0.0, 2.0, 1.0])
        .origin(1.0, 0.0)
        .position(32.0, 0.0)
        .scale(-10.0, 10.0);
    let out = pixels(AntiAlias::Analytic, vec![draw(&sheet, &[sprite])]);
    near(pixel(&out, 59, 36), GREEN, 0, "green is on the left now");
    near(pixel(&out, 69, 36), RED, 0, "and red on the right");
}

#[test]
fn a_tint_multiplies_and_its_alpha_fades() {
    let sheet = sheet(SpriteFilter::Nearest);
    let sprite = Sprite::new([3.0, 0.0, 1.0, 1.0])
        .scale(16.0, 16.0)
        .tint([1.0, 0.5, 0.0, 0.5]);
    let out = pixels(AntiAlias::Analytic, vec![draw(&sheet, &[sprite])]);
    near(
        pixel(&out, 40, 40),
        [128, 64, 0, 128],
        1,
        "half-faded orange, premultiplied",
    );
}

#[test]
fn an_additive_sprite_adds_to_what_is_behind_it_in_the_same_batch() {
    let sheet = sheet(SpriteFilter::Nearest);
    let texel = |index: f32| Sprite::new([index, 0.0, 1.0, 1.0]).scale(16.0, 16.0);
    let out = pixels(
        AntiAlias::Analytic,
        vec![draw(&sheet, &[texel(0.0), texel(1.0).additive(1.0)])],
    );
    near(pixel(&out, 40, 40), [255, 255, 0, 255], 1, "red and green make yellow");
    let out = pixels(AntiAlias::Analytic, vec![draw(&sheet, &[texel(0.0), texel(1.0)])]);
    near(pixel(&out, 40, 40), GREEN, 1, "without it the later one covers");
}

#[test]
fn a_batch_takes_the_transform_and_the_clip_around_it() {
    let sheet = sheet(SpriteFilter::Nearest);
    let sprite = Sprite::new([0.0, 0.0, 1.0, 1.0]).scale(16.0, 16.0);
    let out = pixels(
        AntiAlias::Analytic,
        vec![
            DrawCommand::PushClip {
                rect: Rect::new(0.0, 0.0, 8.0, 64.0),
                border_radius: [0.0; 4],
            },
            draw(&sheet, &[sprite]),
            DrawCommand::PopClip,
        ],
    );
    near(pixel(&out, 36, 40), RED, 0, "inside the clip");
    near(pixel(&out, 44, 40), NOTHING, 0, "outside it");

    // Local commands sit under the node's own transform.
    let out = pixels(
        AntiAlias::Analytic,
        vec![
            DrawCommand::PushTransform {
                matrix: Mat3::scale(2.0, 2.0),
            },
            draw(&sheet, &[sprite]),
            DrawCommand::PopTransform,
        ],
    );
    near(pixel(&out, 60, 60), RED, 0, "the scale doubles the sprite");
}

#[test]
fn batches_of_two_sheets_keep_their_order_and_their_sprites() {
    let (first, second) = (sheet(SpriteFilter::Nearest), sheet(SpriteFilter::Nearest));
    let below = Sprite::new([0.0, 0.0, 1.0, 1.0]).scale(32.0, 32.0);
    let above = Sprite::new([2.0, 0.0, 1.0, 1.0]).scale(16.0, 16.0);
    let out = pixels(
        AntiAlias::Analytic,
        vec![draw(&first, &[below]), draw(&second, &[above])],
    );
    near(pixel(&out, 40, 40), BLUE, 0, "the later batch is on top");
    near(pixel(&out, 56, 56), RED, 0, "the earlier one shows beside it");
}

#[test]
fn a_batch_whose_sheet_is_gone_draws_nothing() {
    let sheet = sheet(SpriteFilter::Nearest);
    let command = draw(&sheet, &[Sprite::new([0.0, 0.0, 1.0, 1.0]).scale(16.0, 16.0)]);
    drop(sheet);
    let out = pixels(AntiAlias::Analytic, vec![command]);
    near(pixel(&out, 40, 40), NOTHING, 0, "nothing was drawn");
}
