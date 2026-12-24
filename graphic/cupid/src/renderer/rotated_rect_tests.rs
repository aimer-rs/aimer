//! A rectangle under a rotation is drawn turned, not as the box around two of its corners.

use super::mask_group_tests::{SIZE, near, pixel, record, render};
use crate::AntiAlias;
use crate::draw_cmd::{DrawCommand, Rect, RenderTree};
use crate::utilities::{Color, Mat3};

const RED: [u8; 4] = [255, 0, 0, 255];

fn bar(rect: Rect, radius: f32, outline: f32) -> DrawCommand {
    DrawCommand::FillRect {
        rect,
        color: Color::rgba8(255, 0, 0, 255),
        border_radius: [radius; 4],
        border_width: [0.0; 4],
        border_color: Color::transparent(),
        outline_width: [outline; 4],
        outline_color: Color::rgba8(0, 0, 255, 255),
    }
}

/// The pixels of `bar` turned by `radians` about the middle of the picture, where its middle is.
fn turned(radians: f32, width: f32, height: f32, outline: f32) -> Vec<u8> {
    let middle = SIZE as f32 / 2.0;
    let tree = RenderTree::new();
    let root = tree.add_root(Rect::new(0.0, 0.0, SIZE as f32, SIZE as f32)).unwrap();
    record(
        &tree,
        root,
        vec![
            DrawCommand::PushTransform {
                matrix: Mat3::translate(middle, middle).mul(&Mat3::rotate(radians)),
            },
            bar(Rect::new(-width / 2.0, -height / 2.0, width, height), 0.0, outline),
            DrawCommand::PopTransform,
        ],
    );
    render(AntiAlias::Analytic, &tree)
}

#[test]
fn a_bar_turned_by_an_eighth_lies_on_the_diagonal() {
    let middle = SIZE / 2;
    let pixels = turned(std::f32::consts::FRAC_PI_4, 24.0, 4.0, 0.0);
    for along in [-6_i32, 0, 6] {
        let at = |x: i32, y: i32| pixel(&pixels, (middle as i32 + x) as u32, (middle as i32 + y) as u32);
        near(at(along, along), RED, 4, "the turned bar");
        near(at(along + 5, along - 5), [0; 4], 4, "the turned bar");
        near(at(along - 5, along + 5), [0; 4], 4, "the turned bar");
    }
}

#[test]
fn a_bar_turned_the_other_way_lies_on_the_other_diagonal() {
    let middle = SIZE / 2;
    let pixels = turned(-std::f32::consts::FRAC_PI_4, 24.0, 4.0, 0.0);
    near(pixel(&pixels, middle + 6, middle - 7), RED, 4, "the turned bar");
    near(pixel(&pixels, middle + 6, middle + 6), [0; 4], 4, "the turned bar");
}

#[test]
fn a_quarter_turn_stands_the_bar_up() {
    let middle = SIZE / 2;
    let pixels = turned(std::f32::consts::FRAC_PI_2, 24.0, 4.0, 0.0);
    near(pixel(&pixels, middle, middle + 9), RED, 4, "the turned bar");
    near(pixel(&pixels, middle + 9, middle), [0; 4], 4, "the turned bar");
}

#[test]
fn an_outline_turns_with_its_box() {
    let middle = SIZE / 2;
    let pixels = turned(std::f32::consts::FRAC_PI_4, 24.0, 4.0, 4.0);
    // Four units off the axis: outside the two of the bar, inside the four around them.
    let beside = pixel(&pixels, middle + 3, middle - 3);
    near(beside, [0, 0, 255, 255], 4, "the outline");
    near(pixel(&pixels, middle + 8, middle - 8), [0; 4], 4, "the turned bar");
}
