//! How a [`ColorPanel`](super::ColorPanel) is drawn. Everything is in logical pixels from its top left.

use aimer_attribute::position::Vec2d;
use aimer_attribute::size::ResolvedSize;
use aimer_canvas::Canvas;
use aimer_cupid::draw_cmd::Rect;
use aimer_decoration::{Decoration, Gradient};
use aimer_widget::base::{BuildContext, Color};

use super::color_panel::{PanelCore, PanelPart};
use crate::{ColorChannel, Hsva};

/// The hues at every sixth of the circle, and the first again.
const HUES: [Color; 7] = [
    Color::Hex(0xFF0000),
    Color::Hex(0xFFFF00),
    Color::Hex(0x00FF00),
    Color::Hex(0x00FFFF),
    Color::Hex(0x0000FF),
    Color::Hex(0xFF00FF),
    Color::Hex(0xFF0000),
];
/// The squares behind a color that is see-through.
const CHECKER: [Color; 2] = [Color::Rgb(255, 255, 255), Color::Rgb(190, 190, 190)];
const CHECKER_SIZE: f32 = 6.0;
const THUMB: f32 = 14.0;

pub(super) fn paint_panel(canvas: &Canvas, ctx: &BuildContext, core: &PanelCore) {
    let (layout, tokens) = (&core.layout, &core.tokens);
    let color = core.runtime.color.get();
    let opaque = color.with_channel(ColorChannel::Alpha, 100.0).to_color();
    let small = tokens.shape.small;
    let area = layout.area();
    let whole = Rect::new(0.0, 0.0, area.width + 2.0 * area.x, layout.height());
    fill(canvas, whole, tokens.colors.surface, tokens.shape.medium);
    stroke(canvas, whole, tokens.colors.outline, 1.0, tokens.shape.medium);

    // White to the hue across, and to black down, over it: which is what saturation and brightness are.
    let hue = Hsva::from_color(Color::RED)
        .with_channel(ColorChannel::Hue, color.hue())
        .to_color();
    ramp(canvas, area, small, 90.0, [Color::WHITE, hue]);
    ramp(canvas, area, small, 180.0, [Color::BLACK.with_opacity(0), Color::BLACK]);

    let bar = layout.hue();
    ramp(canvas, bar, bar.height / 2.0, 90.0, HUES);
    let ringed = core.runtime.ringed();
    let ring = |rect: Rect, radius: f32| {
        let around = Rect::new(rect.x - 3.0, rect.y - 3.0, rect.width + 6.0, rect.height + 6.0);
        stroke(canvas, around, tokens.colors.primary, 1.5, radius + 3.0);
    };
    if ringed == Some(PanelPart::Hue) {
        ring(bar, bar.height / 2.0);
    }
    let middle = |bar: Rect, share: f32| (bar.x + share * bar.width, bar.y + bar.height / 2.0);
    thumb(canvas, middle(bar, color.hue() / 360.0), hue);
    if let Some(bar) = layout.alpha() {
        checker(canvas, bar);
        ramp(canvas, bar, 0.0, 90.0, [opaque.with_opacity(0), opaque]);
        if ringed == Some(PanelPart::Alpha) {
            ring(bar, 0.0);
        }
        thumb(canvas, middle(bar, color.alpha() / 100.0), color.to_color());
    }
    let at = (
        area.x + color.saturation() / 100.0 * area.width,
        area.y + (1.0 - color.value() / 100.0) * area.height,
    );
    thumb(canvas, at, opaque);

    swatch(canvas, layout.preview(), color.to_color(), tokens.colors.outline, small);

    let button = layout.notation();
    fill(canvas, button, tokens.colors.background, small);
    label(canvas, ctx, core, button);

    for (index, offered) in core.swatches().iter().enumerate() {
        let rect = layout.swatch(index);
        let shown = if offered.is_disabled() {
            offered.color().to_color().with_alpha(0.3)
        } else {
            offered.color().to_color()
        };
        swatch(canvas, rect, shown, tokens.colors.outline, small.min(4.0));
        if offered.color().to_color() == color.to_color() {
            let around = Rect::new(rect.x - 2.0, rect.y - 2.0, rect.width + 4.0, rect.height + 4.0);
            stroke(canvas, around, tokens.colors.primary, 1.5, small.min(4.0) + 2.0);
        }
    }
}

/// The name of the notation, in the middle of its button.
fn label(canvas: &Canvas, ctx: &BuildContext, core: &PanelCore, button: Rect) {
    let style = core.text_style();
    let size = if style.font_size == 0 {
        14.0
    } else {
        style.font_size as f32
    } * 0.85;
    let text = core.runtime.notation.get().label();
    let metrics = ctx.canvas.measure_text_metrics_styled(
        text,
        size,
        0.0,
        style.font_family,
        style.font_style,
        style.font_weight.numeric(),
    );
    let (red, green, blue, alpha) = core.tokens.colors.on_surface.with_alpha(0.75).to_rgba();
    canvas.draw_text_styled(
        std::sync::Arc::<str>::from(text),
        aimer_cupid::utilities::Vec2d::new(
            button.x + (button.width - metrics.width) / 2.0,
            // The letters are capitals, which have nothing under the line they stand on.
            button.y + (button.height + size * 0.7) / 2.0,
        ),
        size,
        aimer_cupid::utilities::Color::rgba8(red, green, blue, alpha),
        None,
        None,
        aimer_cupid::text_pipeline::TextOverflowMode::Clip,
        aimer_cupid::text_pipeline::text_layout::TextHorizontalAlign::Left,
        style.font_family,
        style.font_style,
        style.font_weight.numeric(),
        None,
        true,
    );
}

/// A color in a box, over squares where it is see-through.
fn swatch(canvas: &Canvas, rect: Rect, color: Color, edge: Color, radius: f32) {
    if color.alpha() < u8::MAX {
        checker(canvas, rect);
        fill(canvas, rect, color, 0.0);
        stroke(canvas, rect, edge, 1.0, 0.0);
    } else {
        fill(canvas, rect, color, radius);
        stroke(canvas, rect, edge, 1.0, radius);
    }
}

fn checker(canvas: &Canvas, rect: Rect) {
    fill(canvas, rect, CHECKER[0], 0.0);
    let (columns, rows) = (
        (rect.width / CHECKER_SIZE).ceil() as usize,
        (rect.height / CHECKER_SIZE).ceil() as usize,
    );
    for row in 0..rows {
        for column in (row % 2..columns).step_by(2) {
            let (x, y) = (column as f32 * CHECKER_SIZE, row as f32 * CHECKER_SIZE);
            let square = Rect::new(
                rect.x + x,
                rect.y + y,
                CHECKER_SIZE.min(rect.width - x),
                CHECKER_SIZE.min(rect.height - y),
            );
            fill(canvas, square, CHECKER[1], 0.0);
        }
    }
}

/// The ring that is dragged, filled with the color it stands for: white in a dark line, so that it is seen on any color.
fn thumb(canvas: &Canvas, (x, y): (f32, f32), color: Color) {
    let rect = Rect::new(x - THUMB / 2.0, y - THUMB / 2.0, THUMB, THUMB);
    fill(canvas, rect, Color::BLACK.with_opacity(110), THUMB / 2.0);
    let inside = |by: f32| Rect::new(rect.x + by, rect.y + by, THUMB - 2.0 * by, THUMB - 2.0 * by);
    fill(canvas, inside(1.0), Color::WHITE, THUMB / 2.0 - 1.0);
    fill(canvas, inside(3.0), color.with_opacity(u8::MAX), THUMB / 2.0 - 3.0);
}

fn ramp(canvas: &Canvas, rect: Rect, radius: f32, angle: f32, colors: impl IntoIterator<Item = Color>) {
    canvas.set_corner_radii([radius; 4]);
    let (origin, size) = (
        Vec2d { x: rect.x, y: rect.y },
        ResolvedSize {
            width: rect.width,
            height: rect.height,
        },
    );
    Gradient::linear()
        .angle(angle)
        .colors(colors)
        .paint(canvas, origin, size, 1.0);
    canvas.set_corner_radii([0.0; 4]);
}

fn fill(canvas: &Canvas, rect: Rect, color: Color, radius: f32) {
    styled(canvas, rect, color, 0.0, Color::Transparent, radius);
}

fn stroke(canvas: &Canvas, rect: Rect, color: Color, width: f32, radius: f32) {
    styled(canvas, rect, Color::Transparent, width, color, radius);
}

fn styled(canvas: &Canvas, rect: Rect, color: Color, border: f32, border_color: Color, radius: f32) {
    let packed = |color: Color| {
        let (red, green, blue, alpha) = color.to_rgba();
        aimer_cupid::utilities::Color::rgba8(red, green, blue, alpha)
    };
    canvas.fill_rect_with_border(rect, packed(color), [radius; 4], border, packed(border_color));
}
