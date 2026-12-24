//! [`ClipShape`], which shows its child only inside a shape.
//!
//! The first section cuts one gradient into every [`ShapePreset`]; the second
//! shows what [`ShapeFit`] does to a shape in a box that is not square, and the
//! third clips to a path the app drew itself.

use aimer::decoration::{ClipShape, DecorationBox, Gradient};
use aimer::quiver::AimerApp;
use aimer::shape::{ShapeFit, ShapePath, ShapePreset};
use aimer::style::{Color, FontWeight, LayoutSpacing, TextAlign, TextStyle, ThemeData};
use aimer::text::Text;
use aimer::{
    AnyWidget, Center, Column, Container, OverflowBehavior, Row, ScrollAxis, Scrollable, SizedBox,
    Widget,
};

use crate::theme;

/// The square every catalogue tile is clipped from.
const TILE_SIZE: u32 = 96;
/// A tile's width, wide enough for its longest name.
const TILE_WIDTH: f32 = 128.0;
/// A tile's height: the shape, a gap and one line of caption. A `Container`
/// with a width and no height fills the height it is offered, which in a
/// wrapping row would make every line as tall as the page.
const TILE_HEIGHT: f32 = 128.0;
/// The box the fit and path samples are clipped from: twice as wide as tall.
const WIDE: (u32, u32) = (192, 96);
/// A fit sample's width: the wide box itself.
const WIDE_WIDTH: f32 = WIDE.0 as f32;
/// Clips on the page besides the catalogue: two fits and one custom path.
#[cfg(test)]
const EXTRA_CLIPS: usize = 3;

/// Builds the clip-shape page without starting the application.
pub fn clip_shape_example() -> impl Widget {
    Scrollable::new()
        .axis(ScrollAxis::Vertical)
        .child(page(theme::app_theme()))
}

/// Starts the standalone clip-shape showcase.
pub fn start_clip_shape_example() {
    AimerApp::start(theme::provide(clip_shape_example()));
}

fn page(app_theme: ThemeData) -> impl Widget {
    let heading = |text: &'static str, size: u32| {
        Text::new(text)
            .text_style(
                TextStyle::new()
                    .font_size(size)
                    .font_weight(FontWeight::Bold)
                    .color(app_theme.on_background_color),
            )
            .boxed()
    };
    let note = |text: &'static str| {
        Text::new(text)
            .text_style(
                TextStyle::new()
                    .font_size(15)
                    .color(theme::muted_text(&app_theme)),
            )
            .wrapped()
            .boxed()
    };

    Container::new()
        .color(app_theme.background_color)
        .padding(LayoutSpacing::all(28))
        .child(Column::new().gaps(LayoutSpacing::all(14)).children([
            heading("Clip shape", 28),
            note(
                "ClipShape shows its child only inside a shape: one of the catalogue's \
                 ShapePresets, or any ShapePath. The edge is anti-aliased and the child lays \
                 out as it would without the clip. Only paint is clipped, so a tap just outside \
                 the shape still reaches the child.",
            ),
            heading("Every shape", 20),
            Row::new()
                .overflow(OverflowBehavior::Wrap)
                .gaps(LayoutSpacing::all(12))
                .children(ShapePreset::ALL.map(|preset| tile(preset, &app_theme)))
                .boxed(),
            heading("Fit in a box that is not square", 20),
            note(
                "Contain, the default, keeps the shape's proportions and centres it. Fill \
                 stretches it over the whole box.",
            ),
            Row::new()
                .gaps(LayoutSpacing::all(24))
                .children([
                    sample(
                        "Contain",
                        WIDE_WIDTH,
                        ClipShape::new()
                            .preset(ShapePreset::Circle)
                            .fit(ShapeFit::Contain)
                            .box_child(artwork(WIDE.0, WIDE.1)),
                        &app_theme,
                    ),
                    sample(
                        "Fill",
                        WIDE_WIDTH,
                        ClipShape::new()
                            .preset(ShapePreset::Circle)
                            .fit(ShapeFit::Fill)
                            .box_child(artwork(WIDE.0, WIDE.1)),
                        &app_theme,
                    ),
                ])
                .boxed(),
            heading("Your own path", 20),
            note("Any ShapePath works. This one is a four-pointed star drawn in 100 x 100 units, scaled into the box."),
            sample(
                "ShapePath",
                TILE_WIDTH,
                ClipShape::new()
                    .path(star_path())
                    .box_child(artwork(WIDE.1, WIDE.1)),
                &app_theme,
            ),
        ]))
}

/// One catalogue shape over the gradient, with its name underneath.
fn tile(preset: ShapePreset, app_theme: &ThemeData) -> AnyWidget {
    sample(
        preset.name(),
        TILE_WIDTH,
        ClipShape::new()
            .preset(preset)
            .box_child(artwork(TILE_SIZE, TILE_SIZE)),
        app_theme,
    )
}

/// A clipped `shape` with a caption centred under it.
fn sample(label: &'static str, width: f32, shape: AnyWidget, app_theme: &ThemeData) -> AnyWidget {
    Container::new()
        .width(width)
        .height(TILE_HEIGHT)
        .child(
            Column::new()
                .gaps(LayoutSpacing::all(8))
                .children([
                    Center::new()
                        .child(shape)
                        .boxed(),
                    Text::new(label)
                        .text_align(TextAlign::MidCenter)
                        .text_style(
                            TextStyle::new()
                                .font_size(13)
                                .color(theme::muted_text(app_theme)),
                        )
                        .boxed(),
                ]),
        )
        .boxed()
}

/// A diagonal gradient from coral through amber to blue, so a clip shows both
/// where it cuts and what it keeps.
fn artwork(width: u32, height: u32) -> impl Widget {
    DecorationBox::new()
        .decoration(
            Gradient::linear()
                .angle(135.0)
                .colors([
                    Color::Rgb(255, 94, 98),
                    Color::Rgb(255, 195, 113),
                    Color::Rgb(60, 120, 255),
                ]),
        )
        .child(
            SizedBox::new()
                .width(width)
                .height(height),
        )
}

/// A four-pointed star in a 100 x 100 box.
fn star_path() -> ShapePath {
    ShapePath::builder()
        .move_to(50.0, 0.0)
        .line_to(62.0, 38.0)
        .line_to(100.0, 50.0)
        .line_to(62.0, 62.0)
        .line_to(50.0, 100.0)
        .line_to(38.0, 62.0)
        .line_to(0.0, 50.0)
        .line_to(38.0, 38.0)
        .close()
        .build()
        .expect("the star's coordinates are finite")
}

/// The names under the catalogue tiles, in catalogue order.
#[cfg(test)]
fn tile_labels() -> Vec<&'static str> {
    ShapePreset::ALL
        .iter()
        .map(|preset| preset.name())
        .collect()
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod profile;
