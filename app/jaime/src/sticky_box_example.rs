//! [`StickyBox`], which pins its child to the edge of a scroll view.
//!
//! Three sections each carry a sticky header that stays at the top until the
//! section ends and the next header pushes it away, and the last section also
//! holds a footer pinned to the bottom edge.

use aimer::quiver::AimerApp;
use aimer::style::{Color, FontWeight, LayoutSpacing, TextStyle, ThemeData};
use aimer::text::Text;
use aimer::{AnyWidget, Column, Container, ScrollAxis, Scrollable, StickyBox, Widget};

use crate::theme;

/// Rows under each section's header.
const ROWS: usize = 9;
/// A row's height, so a section is taller than a small window.
const ROW_HEIGHT: f32 = 56.0;
/// A header's or footer's height.
const BAR_HEIGHT: f32 = 44.0;

/// The sections: a title and the colour of its header.
const SECTIONS: [(&str, Color); 3] = [
    ("Fruit", Color::Rgb(214, 69, 65)),
    ("Vegetables", Color::Rgb(46, 139, 87)),
    ("Grains", Color::Rgb(70, 110, 200)),
];

/// Builds the sticky-box page without starting the application.
pub fn sticky_box_example() -> impl Widget {
    Scrollable::new()
        .axis(ScrollAxis::Vertical)
        .child(page(theme::app_theme()))
}

/// Starts the standalone sticky-box showcase.
pub fn start_sticky_box_example() {
    AimerApp::start(theme::provide(sticky_box_example()));
}

fn page(app_theme: ThemeData) -> impl Widget {
    let intro = Container::new()
        .padding(LayoutSpacing::all(28))
        .child(
            Column::new()
                .gaps(LayoutSpacing::all(10))
                .children([
                    Text::new("Sticky box")
                        .text_style(
                            TextStyle::new()
                                .font_size(28)
                                .font_weight(FontWeight::Bold)
                                .color(app_theme.on_background_color),
                        )
                        .boxed(),
                    Text::new(
                        "A StickyBox takes its place in the column like any child, then holds the \
                     edge of the scroll view while the column that contains it is on screen. \
                     Scroll down: each header stays at the top until its section ends.",
                    )
                    .text_style(
                        TextStyle::new()
                            .font_size(15)
                            .color(theme::muted_text(&app_theme)),
                    )
                    .wrapped()
                    .boxed(),
                ]),
        );

    let last = SECTIONS.len() - 1;
    let mut sections: Vec<AnyWidget> = vec![intro.boxed()];
    sections.extend(
        SECTIONS
            .iter()
            .enumerate()
            .map(|(index, (title, color))| section(title, *color, index == last, &app_theme)),
    );

    Container::new()
        .color(app_theme.background_color)
        .child(Column::new().children(sections))
}

/// One section: a sticky header over `ROWS` rows, and a sticky footer when
/// `with_footer` is set.
fn section(
    title: &'static str,
    color: Color,
    with_footer: bool,
    app_theme: &ThemeData,
) -> AnyWidget {
    let mut children: Vec<AnyWidget> = Vec::with_capacity(ROWS + 2);
    children.push(
        StickyBox::new()
            .top(0.0)
            .box_child(bar(title, color)),
    );
    children.extend((1..=ROWS).map(|number| row(title, number, app_theme)));
    if with_footer {
        children.push(
            StickyBox::new()
                .bottom(0.0)
                .box_child(bar("Pinned to the bottom edge", Color::Rgb(60, 60, 70))),
        );
    }
    Column::new()
        .children(children)
        .boxed()
}

/// A full-width coloured bar with a title, opaque so rows scrolling under it
/// are hidden.
fn bar(title: &'static str, color: Color) -> impl Widget {
    Container::new()
        .height(BAR_HEIGHT)
        .color(color)
        .padding(LayoutSpacing::horizontal(20))
        .child(
            Text::new(title).text_style(
                TextStyle::new()
                    .font_size(18)
                    .font_weight(FontWeight::Bold)
                    .color(Color::Rgb(255, 255, 255)),
            ),
        )
}

fn row(title: &str, number: usize, app_theme: &ThemeData) -> AnyWidget {
    Container::new()
        .height(ROW_HEIGHT)
        .padding(LayoutSpacing::horizontal(20))
        .child(
            Text::new(format!("{title} {number}")).text_style(
                TextStyle::new()
                    .font_size(16)
                    .color(app_theme.on_background_color),
            ),
        )
        .boxed()
}

#[cfg(test)]
mod tests {
    use super::*;
    use aimer::quiver::HeadlessOptions;
    use aimer::quiver::winit::dpi::PhysicalPosition;
    use aimer::quiver::winit::dpi::PhysicalSize;
    use aimer::quiver::winit::event::{DeviceId, MouseScrollDelta, TouchPhase, WindowEvent};
    use aimer_cupid::draw_cmd::RenderOp;

    /// The tops of the bars on screen, in window coordinates.
    fn bar_tops(app: &aimer::quiver::HeadlessAimerApp<impl Widget + 'static>) -> Vec<f32> {
        app.render_ops()
            .into_iter()
            .filter_map(|operation| match operation {
                RenderOp::Draw(item) if item.bounds.height == BAR_HEIGHT => Some(item.bounds.y),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_header_stays_at_the_top_while_its_section_scrolls() {
        let mut app = AimerApp::start_headless_with(
            theme::provide(sticky_box_example()),
            HeadlessOptions {
                size: PhysicalSize::new(600, 400),
                scale_factor: 1.0,
            },
        );
        app.pump_frames(4);
        app.send_window_event(WindowEvent::CursorMoved {
            device_id: DeviceId::dummy(),
            position: PhysicalPosition::new(300.0, 200.0),
        });
        app.render_frame();
        // Far enough that the first header's natural place is well above the window.
        for _ in 0..8 {
            app.send_window_event(WindowEvent::MouseWheel {
                device_id: DeviceId::dummy(),
                delta: MouseScrollDelta::PixelDelta(PhysicalPosition::new(0.0, -80.0)),
                phase: TouchPhase::Moved,
            });
            app.render_frame();
        }
        app.pump_frames(30);

        assert!(
            bar_tops(&app).contains(&0.0),
            "a header is pinned at the top: {:?}",
            bar_tops(&app)
        );
    }
}
