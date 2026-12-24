//! Renderer-neutral fallback painting for picker surfaces.

use aimer_attribute::position::Vec2d;
use aimer_attribute::size::ResolvedSize;
use aimer_canvas::Canvas;
use aimer_style::{ThemeTokens, apply_state_layer};
use aimer_widget::base::{BuildContext, Color};

pub(crate) trait PickerPaintCanvas {
    fn fill_color_rect(
        &self,
        pos: Vec2d,
        size: ResolvedSize,
        color: Color,
        border_radius: [f32; 4],
    );
    fn stroke_rect(
        &self,
        pos: Vec2d,
        size: ResolvedSize,
        color: Color,
        stroke_width: f32,
        border_radius: [f32; 4],
    );
    fn draw_text(&self, text: &str, pos: Vec2d, font_size: f32, color: Color, font_weight: u16);
}

pub(crate) struct RetainedPickerCanvas<'a> {
    canvas: &'a Canvas,
}

impl<'a> RetainedPickerCanvas<'a> {
    pub(crate) fn new(canvas: &'a Canvas) -> Self {
        Self {
            canvas,
        }
    }
}

pub(crate) fn record_local_v2(ctx: &BuildContext, paint: impl FnOnce(&RetainedPickerCanvas<'_>)) {
    let canvas = Canvas::of(ctx);
    let painter = RetainedPickerCanvas::new(&canvas);
    paint(&painter);
    canvas.finish();
}

impl PickerPaintCanvas for RetainedPickerCanvas<'_> {
    fn fill_color_rect(
        &self,
        pos: Vec2d,
        size: ResolvedSize,
        color: Color,
        border_radius: [f32; 4],
    ) {
        let (red, green, blue, alpha) = color.to_rgba();
        self.canvas.fill_rect_styled(
            aimer_cupid::utilities::Rect::new(
                pos.x,
                pos.y,
                size.width,
                size.height,
            ),
            aimer_cupid::utilities::Color::rgba8(red, green, blue, alpha),
            border_radius,
            [0.0; 4],
            aimer_cupid::utilities::Color::transparent(),
            [0.0; 4],
            aimer_cupid::utilities::Color::transparent(),
        );
    }

    fn stroke_rect(
        &self,
        pos: Vec2d,
        size: ResolvedSize,
        color: Color,
        stroke_width: f32,
        border_radius: [f32; 4],
    ) {
        let (red, green, blue, alpha) = color.to_rgba();
        self.canvas.fill_rect_styled(
            aimer_cupid::utilities::Rect::new(
                pos.x,
                pos.y,
                size.width,
                size.height,
            ),
            aimer_cupid::utilities::Color::transparent(),
            border_radius,
            [stroke_width; 4],
            aimer_cupid::utilities::Color::rgba8(red, green, blue, alpha),
            [0.0; 4],
            aimer_cupid::utilities::Color::transparent(),
        );
    }

    fn draw_text(&self, text: &str, pos: Vec2d, font_size: f32, color: Color, font_weight: u16) {
        let (red, green, blue, alpha) = color.to_rgba();
        self.canvas.draw_text_styled(
            std::sync::Arc::<str>::from(text),
            aimer_cupid::utilities::Vec2d::new(pos.x, pos.y),
            font_size,
            aimer_cupid::utilities::Color::rgba8(red, green, blue, alpha),
            None,
            None,
            aimer_cupid::text_pipeline::TextOverflowMode::Clip,
            aimer_cupid::text_pipeline::text_layout::TextHorizontalAlign::Left,
            aimer_cupid::font::FontFamily::SANS_SERIF,
            aimer_cupid::font::FontStyle::Normal,
            font_weight,
            None,
            true,
        );
    }
}

pub(crate) fn draw_picker_field(
    ctx: &impl PickerPaintCanvas,
    text: &str,
    width: f32,
    open: bool,
    focused: bool,
    tokens: &ThemeTokens,
) {
    let background = if focused {
        apply_state_layer(tokens.colors.surface, tokens.state.selected)
    } else {
        tokens.colors.surface
    };
    ctx.fill_color_rect(
        Vec2d::default(),
        ResolvedSize {
            width,
            height: super::PICKER_FIELD_HEIGHT,
        },
        background,
        [tokens.shape.medium; 4],
    );
    if focused {
        ctx.stroke_rect(
            Vec2d::default(),
            ResolvedSize {
                width: (width - tokens.control.focus_ring.ring_width).max(0.0),
                height: (super::PICKER_FIELD_HEIGHT
                    - tokens.control.focus_ring.ring_width)
                    .max(0.0),
            },
            tokens.control.focus_ring.ring_color,
            tokens.control.focus_ring.ring_width,
            [tokens.shape.medium; 4],
        );
    }
    ctx.draw_text(
        text,
        Vec2d {
            x: tokens.spacing.medium,
            y: 26.0,
        },
        tokens.typography.body.font_size * 0.875,
        tokens.colors.on_surface,
        text_weight(tokens.typography.body.font_weight),
    );
    ctx.draw_text(
        if open { "▲" } else { "▼" },
        Vec2d {
            x: (width - tokens.spacing.medium * 1.5).max(0.0),
            y: 26.0,
        },
        tokens.typography.label.font_size * 0.875,
        tokens.colors.on_surface,
        text_weight(tokens.typography.label.font_weight),
    );
}

fn text_weight(weight: f32) -> u16 {
    weight.round().clamp(1.0, 1000.0) as u16
}
