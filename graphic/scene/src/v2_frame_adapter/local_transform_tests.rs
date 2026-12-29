//! A transform pushed by an element applies inside the ones around it, to text as to everything else.

use std::sync::Arc;

use crate::draw_cmd::{DrawCommand, Rect, RenderOp, RenderPaintSource, RenderTree};
use crate::frame::RetainedV2Item;
use crate::render_list::DrawCommand as LegacyDrawCommand;
use crate::utilities::{Color, Mat3, Vec2d};

const DEVICE_SCALE: f32 = 2.0;

fn push(matrix: Mat3) -> DrawCommand {
    DrawCommand::PushTransform { matrix }
}

fn text() -> DrawCommand {
    DrawCommand::DrawText {
        position: Vec2d::new(3.0, 4.0),
        text: Arc::<str>::from("Score"),
        font_size: 8.0,
        color: Color::white(),
        bounds_width: Some(10.0),
        bounds_height: Some(20.0),
        overflow: crate::text_pipeline::TextOverflowMode::Clip,
        horizontal_align: crate::text_pipeline::text_layout::TextHorizontalAlign::Left,
        font_family: crate::font::FontFamily::SANS_SERIF,
        font_style: crate::font::FontStyle::Normal,
        font_weight: 400,
        shadow: None,
        draw_glyphs: true,
        cell_width: Some(4.0),
    }
}

/// Lowers `commands` for a node at (5, 6) with `node_transform`.
fn lower(node_transform: Mat3, commands: Vec<DrawCommand>) -> Vec<LegacyDrawCommand> {
    let tree = RenderTree::new();
    let root = tree.add_root(Rect::new(5.0, 6.0, 64.0, 64.0)).unwrap();
    tree.set_paint_source(root, RenderPaintSource::LocalV2).unwrap();
    tree.context(root)
        .unwrap()
        .begin_recording()
        .unwrap()
        .commit(commands)
        .unwrap();
    let item = tree
        .render_all()
        .into_iter()
        .find_map(|operation| match operation {
            RenderOp::Draw(item) => Some(item),
            _ => None,
        })
        .expect("retained root item");
    let snapshot = item.snapshot();
    let retained = RetainedV2Item {
        element: item.element,
        revision: snapshot.revision,
        bounds: item.bounds,
        origin: item.origin,
        transform: node_transform,
        clip: item.clip,
        clip_radius: item.clip_radius,
        commands: snapshot.commands,
    };
    super::lower_retained_v2_commands(&retained, DEVICE_SCALE).unwrap()
}

/// Where each text lands on the target and how large it is, following the transforms as the renderer does.
fn placed_texts(commands: &[LegacyDrawCommand]) -> Vec<((f32, f32), f32)> {
    let mut current = Mat3::identity();
    let mut stack = Vec::new();
    let mut texts = Vec::new();
    for command in commands {
        match command {
            LegacyDrawCommand::PushTransform { matrix } => {
                stack.push(current);
                current = *matrix;
            }
            LegacyDrawCommand::PopTransform => current = stack.pop().expect("balanced transforms"),
            LegacyDrawCommand::SetTransform { matrix } => current = *matrix,
            LegacyDrawCommand::DrawText {
                position, font_size, ..
            } => texts.push((current.transform_point(position.x, position.y), *font_size)),
            _ => {}
        }
    }
    texts
}

#[test]
fn a_pushed_transform_applies_inside_the_one_around_it() {
    let commands = lower(
        Mat3::identity(),
        vec![
            push(Mat3::scale(2.0, 2.0)),
            push(Mat3::translate(10.0, 20.0)),
            text(),
            DrawCommand::PopTransform,
            text(),
            DrawCommand::PopTransform,
            text(),
        ],
    );

    // Device scale 2, origin (5, 6), text at (3, 4).
    assert_eq!(
        placed_texts(&commands),
        [((62.0, 108.0), 32.0), ((22.0, 28.0), 32.0), ((16.0, 20.0), 16.0)]
    );
}

#[test]
fn an_identity_pushed_inside_a_scale_changes_nothing() {
    let commands = lower(
        Mat3::identity(),
        vec![
            push(Mat3::scale(3.0, 3.0)),
            push(Mat3::identity()),
            text(),
            DrawCommand::PopTransform,
            text(),
            DrawCommand::PopTransform,
        ],
    );
    let texts = placed_texts(&commands);
    assert_eq!(texts[0], texts[1]);
}

#[test]
fn a_pushed_scale_enlarges_the_layout_of_text_with_its_glyphs() {
    let commands = lower(
        Mat3::identity(),
        vec![push(Mat3::scale(1.5, 1.5)), text(), DrawCommand::PopTransform],
    );
    let sizes = commands.iter().find_map(|command| match command {
        LegacyDrawCommand::DrawText {
            font_size,
            bounds_width,
            bounds_height,
            cell_width,
            ..
        } => Some((*font_size, *bounds_width, *bounds_height, *cell_width)),
        _ => None,
    });
    assert_eq!(sizes, Some((24.0, Some(30.0), Some(60.0), Some(12.0))));
}

#[test]
fn a_pushed_scale_multiplies_the_scale_of_the_node() {
    let commands = lower(
        Mat3::scale(1.5, 1.5),
        vec![push(Mat3::scale(2.0, 2.0)), text(), DrawCommand::PopTransform],
    );
    assert_eq!(placed_texts(&commands)[0].1, 48.0);
}

#[test]
fn a_set_transform_replaces_the_local_one_until_the_scope_ends() {
    let commands = lower(
        Mat3::identity(),
        vec![
            push(Mat3::scale(2.0, 2.0)),
            DrawCommand::SetTransform {
                matrix: Mat3::scale(3.0, 3.0),
            },
            push(Mat3::translate(1.0, 0.0)),
            text(),
            DrawCommand::PopTransform,
            DrawCommand::PopTransform,
            text(),
        ],
    );
    assert_eq!(
        placed_texts(&commands),
        [((34.0, 36.0), 48.0), ((16.0, 20.0), 16.0)]
    );
}

#[test]
fn text_that_is_only_turned_or_flipped_keeps_its_exact_size() {
    let turns = (0..360).map(|degrees| Mat3::rotate((degrees as f32).to_radians()));
    for matrix in turns.chain([Mat3::scale(-1.0, 1.0), Mat3::scale(0.0, 0.0)]) {
        let commands = lower(
            Mat3::scale(1.5, 1.5),
            vec![push(matrix), text(), DrawCommand::PopTransform],
        );
        assert_eq!(placed_texts(&commands)[0].1, 24.0, "{matrix:?}");
    }
}
