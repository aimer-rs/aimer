//! [`SdfAnimation`], a shape that morphs into other shapes.
//!
//! Two outlines are baked into distance fields and the GPU blends them pixel by
//! pixel, so any shape of the catalogue turns into any other. The same animation
//! drives a filled shape ([`SdfShapeDecoration`]) and a clip ([`ClipShape::morph`]).
//! Pick a shape to morph to; the sliders add a soft edge, an outline ring and a
//! halo.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use aimer::animation::{AnimatedBuilder, SdfAnimation, SdfLook, curves};
use aimer::decoration::{ClipShape, DecorationBox, Gradient, SdfShapeDecoration};
use aimer::quiver::AimerApp;
use aimer::range::{Slider, SliderThumb, SliderTrail};
use aimer::shape::ShapePreset;
use aimer::style::{
    BoxDecoration, Color, FontWeight, LayoutSpacing, TextDecoration, TextStyle, Theme, ThemeData,
};
use aimer::text::{Text, TextButton};
use aimer::{
    AnyWidget, BuildContext, Column, Container, OverflowBehavior, Row, ScrollAxis, Scrollable,
    SizedBox, State, StateUpdater, StateView, StatefulWidget, Widget,
};

use crate::theme;

/// How long a morph takes.
const DURATION: Duration = Duration::from_millis(700);
/// The side of both pictures.
const SIDE: u32 = 200;
/// The shapes the tour visits.
const TOUR: [ShapePreset; 6] = [
    ShapePreset::Circle,
    ShapePreset::Cookie9,
    ShapePreset::Heart,
    ShapePreset::Boom,
    ShapePreset::Flower,
    ShapePreset::Pill,
];
/// How far a look slider goes, in sides: what the distance field can hold.
const LOOK_RANGE: (f32, f32) = (0.0, 0.125);

/// Builds the SDF morph page without starting the application.
pub fn sdf_morph_example() -> impl Widget {
    Scrollable::new()
        .axis(ScrollAxis::Vertical)
        .child(SdfMorphExample::new())
}

/// Starts the standalone SDF morph showcase.
pub fn start_sdf_morph_example() {
    AimerApp::start(theme::provide(sdf_morph_example()));
}

/// The SDF morph showcase page.
#[derive(StatefulWidget)]
pub struct SdfMorphExample {}

impl SdfMorphExample {
    /// Creates the page, resting on a circle.
    #[inline]
    pub const fn new() -> Self {
        Self {}
    }
}

impl Default for SdfMorphExample {
    fn default() -> Self {
        Self::new()
    }
}

pub struct SdfMorphExampleState {
    /// The shape the picture rests on, or is morphing to.
    shape: ShapePreset,
    animation: SdfAnimation,
    /// Shared with the picture's builder, which outlives any one page rebuild.
    look: Rc<Cell<SdfLook>>,
}

impl SdfMorphExampleState {
    /// A morph that is already at its end, so the page opens on `shape`.
    fn resting(shape: ShapePreset) -> SdfAnimation {
        let animation = SdfAnimation::new(shape, shape, DURATION, curves::EASE_IN_OUT);
        animation
            .controller()
            .set_value(1.0);
        animation
    }

    /// Starts morphing from wherever the picture is to `shape`.
    fn morph_to(&mut self, shape: ShapePreset) {
        self.animation = SdfAnimation::new(self.shape, shape, DURATION, curves::EASE_IN_OUT);
        self.animation
            .forward_from_first_tick();
        self.shape = shape;
    }

    /// Plays the whole tour, one hop after another.
    fn tour(&mut self) {
        let mut animation = SdfAnimation::new(TOUR[0], TOUR[1], DURATION, curves::EASE_IN_OUT);
        for shape in &TOUR[2..] {
            animation = animation.then(*shape);
        }
        animation.forward_from_first_tick();
        self.animation = animation;
        self.shape = TOUR[TOUR.len() - 1];
    }
}

impl State<SdfMorphExample> for SdfMorphExampleState {
    fn create(_: SdfMorphExample) -> Self {
        Self {
            shape: ShapePreset::Circle,
            animation: Self::resting(ShapePreset::Circle),
            look: Rc::new(Cell::new(SdfLook {
                softness: 0.0,
                outline: 0.03,
                glow: 0.06,
            })),
        }
    }

    fn build(this: StateView<Self>, ctx: &BuildContext) -> impl Widget {
        let app_theme = ThemeData::copied(ctx);
        let look = this.look.get();

        let pictures = {
            let animation = this
                .animation
                .clone();
            let shared = Rc::clone(&this.look);
            let fill = app_theme.primary_color;
            AnimatedBuilder::new(
                this.animation
                    .controller()
                    .clone(),
                move |progress| {
                    let mut frame = animation.frame_at(progress);
                    frame.look = shared
                        .get()
                        .clamped();
                    Row::new()
                        .gaps(LayoutSpacing::all(48))
                        .children([
                            // The morph as a filled shape.
                            Container::new()
                                .padding(LayoutSpacing::all(24))
                                .child(
                                    DecorationBox::new()
                                        .decoration(
                                            SdfShapeDecoration::new(frame.clone())
                                                .color(fill)
                                                .outline_color(Color::WHITE)
                                                .glow_color(fill.with_alpha(0.6)),
                                        )
                                        .child(
                                            SizedBox::new()
                                                .width(SIDE)
                                                .height(SIDE),
                                        ),
                                )
                                .boxed(),
                            // The same morph as a clip over a picture.
                            Container::new()
                                .padding(LayoutSpacing::all(24))
                                .child(
                                    ClipShape::new()
                                        .morph(frame)
                                        .child(artwork()),
                                )
                                .boxed(),
                        ])
                },
            )
        };

        let slider = |label: &'static str, value: f32, set: fn(&mut SdfLook, f32)| {
            let shared = Rc::clone(&this.look);
            let updater = this.updater();
            let control = Slider::new()
                .range(f64::from(LOOK_RANGE.0)..f64::from(LOOK_RANGE.1))
                .step(0.005)
                .value(f64::from(value))
                .width(320.0)
                .trail(
                    SliderTrail::new()
                        .height(6.0)
                        .radius(3.0)
                        .color(app_theme.primary_color),
                )
                .thumb(
                    SliderThumb::new()
                        .size(20.0)
                        .radius(10.0)
                        .color(app_theme.primary_color),
                )
                .on_change(move |next| {
                    let mut look = shared.get();
                    set(&mut look, next as f32);
                    shared.set(look.clamped());
                    // The pictures read `shared` themselves on their next frame;
                    // this refreshes the readout and the slider.
                    updater.set_state(|_| {});
                });
            labelled(label, format!("{value:.3}"), control.boxed(), app_theme)
        };

        let picker = ShapePreset::ALL.map(|preset| shape_button(preset, &this, &app_theme));

        Container::new()
            .color(app_theme.background_color)
            .padding(LayoutSpacing::all(28))
            .child(Column::new().gaps(LayoutSpacing::all(16)).children([
                heading("SDF morph", 28, &app_theme),
                note(
                    "An SdfAnimation turns one catalogue shape into another by blending their \
                     signed distance fields on the GPU, so any two outlines morph, whatever \
                     their commands. The left picture is a filled shape with an outline ring \
                     and a halo; the right one clips an image to the same morph. A spring or \
                     back curve would overshoot the shape the same way it overshoots a number.",
                    &app_theme,
                ),
                pictures.boxed(),
                Row::new()
                    .gaps(LayoutSpacing::all(16))
                    .children([
                        text_button("Play the tour", false, &app_theme, {
                            let updater = this.updater();
                            move || updater.set_state(|state| state.tour())
                        }),
                        text_button("Back to the circle", false, &app_theme, {
                            let updater = this.updater();
                            move || updater.set_state(|state| state.morph_to(ShapePreset::Circle))
                        }),
                    ])
                    .boxed(),
                slider("Soft edge", look.softness, |look, value| look.softness = value),
                slider("Outline", look.outline, |look, value| look.outline = value),
                slider("Glow", look.glow, |look, value| look.glow = value),
                heading("Morph to", 20, &app_theme),
                Row::new()
                    .overflow(OverflowBehavior::Wrap)
                    .gaps(LayoutSpacing::all(14))
                    .children(picker)
                    .boxed(),
            ]))
    }
}

/// One button that morphs the picture to `preset`.
fn shape_button(
    preset: ShapePreset,
    this: &StateView<SdfMorphExampleState>,
    app_theme: &ThemeData,
) -> AnyWidget {
    let updater: StateUpdater<SdfMorphExampleState> = this.updater();
    text_button(preset.name(), this.shape == preset, app_theme, move || {
        updater.set_state(move |state| state.morph_to(preset));
    })
}

fn text_button(
    label: &'static str,
    selected: bool,
    app_theme: &ThemeData,
    on_press: impl Fn() + 'static,
) -> AnyWidget {
    let style = TextStyle::new()
        .font_size(16)
        .font_weight(if selected {
            FontWeight::Bolder
        } else {
            FontWeight::Normal
        })
        .color(if selected {
            app_theme.primary_color
        } else {
            app_theme.on_background_color
        })
        .text_decoration(if selected {
            TextDecoration::Underline
        } else {
            TextDecoration::None
        });
    TextButton::new(label)
        .style(style.clone())
        .hover_style(
            style.color(
                app_theme
                    .primary_color
                    .lighten(0.22),
            ),
        )
        .on_press(on_press)
        .boxed()
}

fn heading(text: &'static str, size: u32, app_theme: &ThemeData) -> AnyWidget {
    Text::new(text)
        .text_style(
            TextStyle::new()
                .font_size(size)
                .font_weight(FontWeight::Bold)
                .color(app_theme.on_background_color),
        )
        .boxed()
}

fn note(text: &'static str, app_theme: &ThemeData) -> AnyWidget {
    Text::new(text)
        .text_style(
            TextStyle::new()
                .font_size(15)
                .color(theme::muted_text(app_theme)),
        )
        .wrapped()
        .boxed()
}

/// A diagonal gradient, so the clip shows both where it cuts and what it keeps.
fn artwork() -> impl Widget {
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
                .width(SIDE)
                .height(SIDE),
        )
}

/// A row: the label and its value above a control.
fn labelled(
    label: &'static str,
    value: String,
    control: AnyWidget,
    app_theme: ThemeData,
) -> AnyWidget {
    Container::new()
        .padding(LayoutSpacing::all(12))
        .box_decoration(
            BoxDecoration::new()
                .background_color(app_theme.surface_color)
                .border_radius(12),
        )
        .child(
            Column::new()
                .gaps(LayoutSpacing::all(8))
                .children([
                    Text::new(format!("{label}: {value}"))
                        .text_style(
                            TextStyle::new()
                                .font_size(14)
                                .font_weight(FontWeight::Bold)
                                .color(app_theme.on_surface_color),
                        )
                        .boxed(),
                    control,
                ]),
        )
        .boxed()
}
