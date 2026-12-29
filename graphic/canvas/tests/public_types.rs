//! What an application needs to draw with a [`Canvas`] is reachable from the
//! canvas crate itself, so it does not have to depend on the renderer's crate.

use std::any::TypeId;

use aimer_canvas::{
    Canvas, CanvasText, FontFamily, FontStyle, Mat3, Rect, RenderColor, TextHorizontalAlign, TextOverflowMode,
};
use aimer_cupid::draw_cmd::{DrawCommand, RenderTree};

#[test]
fn the_types_the_canvas_draws_with_are_exported_and_are_the_renderers_own() {
    assert_eq!(TypeId::of::<Rect>(), TypeId::of::<aimer_cupid::utilities::Rect>());
    assert_eq!(
        TypeId::of::<RenderColor>(),
        TypeId::of::<aimer_cupid::utilities::Color>()
    );
    assert_eq!(TypeId::of::<Mat3>(), TypeId::of::<aimer_cupid::utilities::Mat3>());
}

#[test]
fn a_rounded_rect_can_be_drawn_with_nothing_but_the_canvas_crates_types() {
    let tree = RenderTree::new();
    let root = tree.add_root(Rect::new(0.0, 0.0, 40.0, 40.0)).unwrap();
    let context = tree.context(root).unwrap();
    let canvas = Canvas::of(&context);

    canvas.fill_rect_styled(
        Rect::new(0.0, 0.0, 20.0, 20.0),
        RenderColor::rgba8(10, 20, 30, 255),
        [4.0; 4],
        [0.0; 4],
        RenderColor::transparent(),
        [0.0; 4],
        RenderColor::transparent(),
    );
    assert_eq!(canvas.finish(), 1);

    let list = tree.draw_list_snapshot(root).unwrap();
    assert!(matches!(
        &list.commands[..],
        [DrawCommand::FillRect { color, .. }] if (color.r, color.g, color.b) == (10, 20, 30)
    ));
}

fn text_drawn_by(paint: impl FnOnce(&Canvas)) -> DrawCommand {
    let tree = RenderTree::new();
    let root = tree.add_root(Rect::new(0.0, 0.0, 40.0, 40.0)).unwrap();
    let context = tree.context(root).unwrap();
    let canvas = Canvas::of(&context);
    paint(&canvas);
    canvas.finish();
    let list = tree.draw_list_snapshot(root).unwrap();
    assert_eq!(list.commands.len(), 1);
    list.commands[0].clone()
}

#[test]
fn canvas_text_draws_with_every_setting_it_was_given() {
    let command = text_drawn_by(|canvas| {
        canvas.draw_canvas_text(
            CanvasText::new("Score", [3.0, 20.0], 18.0, RenderColor::rgba8(10, 20, 30, 40))
                .width(120.0)
                .height(50.0)
                .align(TextHorizontalAlign::Right)
                .overflow(TextOverflowMode::Wrap)
                .family(FontFamily::MONOSPACE)
                .style(FontStyle::Italic)
                .weight(600),
        );
    });
    let DrawCommand::DrawText {
        position,
        text,
        font_size,
        color,
        bounds_width,
        bounds_height,
        overflow,
        horizontal_align,
        font_family,
        font_style,
        font_weight,
        shadow,
        draw_glyphs,
        cell_width,
    } = command
    else {
        panic!("expected text");
    };
    assert_eq!((position.x, position.y), (3.0, 20.0));
    assert_eq!((&*text, font_size), ("Score", 18.0));
    assert_eq!((color.r, color.g, color.b, color.a), (10, 20, 30, 40));
    assert_eq!((bounds_width, bounds_height), (Some(120.0), Some(50.0)));
    assert!(overflow == TextOverflowMode::Wrap);
    assert!(horizontal_align == TextHorizontalAlign::Right);
    assert!(font_family == FontFamily::MONOSPACE);
    assert!(font_style == FontStyle::Italic);
    assert_eq!(font_weight, 600);
    assert!(shadow.is_none() && draw_glyphs && cell_width.is_none());
}

#[test]
fn canvas_text_without_settings_is_plain_text() {
    let built = text_drawn_by(|canvas| {
        canvas.draw_canvas_text(CanvasText::new("Hi", [1.0, 2.0], 12.0, RenderColor::rgba8(1, 2, 3, 4)));
    });
    let plain = text_drawn_by(|canvas| canvas.draw_text("Hi", [1.0, 2.0], 12.0, [1, 2, 3, 4]));
    assert_eq!(format!("{built:?}"), format!("{plain:?}"));
}
