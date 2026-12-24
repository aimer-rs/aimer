//! A `StickyBox` follows the scroll viewport edge until its container leaves.
//!
//! The page is a banner, a section (the sticky header over three rows) and a
//! long filler, so the header has somewhere to stick and a container end to stop
//! at. What is checked is where the header is drawn: the retained draw whose
//! size is the header's.

use aimer::quiver::winit::dpi::PhysicalSize;
use aimer::quiver::{AimerApp, HeadlessAimerApp, HeadlessOptions};
use aimer::{Color, Column, Container, ScrollController, Scrollable, StickyBox, Vec2d, Widget, ZeroSizedBox};
use aimer_cupid::draw_cmd::RenderOp;

const WIDTH: f32 = 400.0;
const VIEWPORT: f32 = 300.0;
const BANNER: f32 = 100.0;
const HEADER: f32 = 40.0;
const ROW: f32 = 50.0;
/// The section is the header over three rows: it spans `BANNER..BANNER + 190`.
const SECTION: f32 = HEADER + 3.0 * ROW;

fn block(height: f32, color: Color) -> impl Widget {
    Container::new()
        .width(WIDTH)
        .height(height)
        .color(color)
        .child(ZeroSizedBox)
}

fn app_with(controller: &ScrollController, header: impl Widget + 'static) -> HeadlessAimerApp<impl Widget + 'static> {
    let section = Column::new().children(vec![
        header.boxed(),
        block(ROW, Color::Rgba(40, 160, 40, 255)).boxed(),
        block(ROW, Color::Rgba(40, 170, 40, 255)).boxed(),
        block(ROW, Color::Rgba(40, 180, 40, 255)).boxed(),
    ]);
    let page = Scrollable::new()
        .controller(controller.clone())
        .child(Column::new().children(vec![
            block(BANNER, Color::Rgba(200, 40, 40, 255)).boxed(),
            section.boxed(),
            block(900.0, Color::Rgba(120, 120, 120, 255)).boxed(),
        ]));
    let mut app = AimerApp::start_headless_with(
        page,
        HeadlessOptions {
            size: PhysicalSize::new(WIDTH as u32, VIEWPORT as u32),
            scale_factor: 1.0,
        },
    );
    app.pump_frames(4);
    app
}

fn header_color() -> Color {
    Color::Rgba(40, 40, 200, 255)
}

fn sticky_header() -> impl Widget {
    StickyBox::new().top(0.0).child(block(HEADER, header_color()))
}

/// Scrolls to `offset` and reports where the header's retained draw sits in the
/// window, or `None` when nothing of that size is drawn.
fn header_top(
    app: &mut HeadlessAimerApp<impl Widget + 'static>,
    controller: &ScrollController,
    offset: f32,
) -> Option<f32> {
    controller.jump_to(Vec2d { x: 0.0, y: offset });
    app.pump_frames(6);
    app.render_ops().into_iter().find_map(|operation| match operation {
        RenderOp::Draw(item) if item.bounds.width == WIDTH && item.bounds.height == HEADER => Some(item.bounds.y),
        _ => None,
    })
}

#[test]
fn the_header_is_where_layout_put_it_until_it_reaches_the_top() {
    let controller = ScrollController::new();
    let mut app = app_with(&controller, sticky_header());

    assert_eq!(header_top(&mut app, &controller, 0.0), Some(BANNER));
    assert_eq!(header_top(&mut app, &controller, 60.0), Some(BANNER - 60.0));
}

#[test]
fn the_header_sticks_to_the_top_of_the_viewport() {
    let controller = ScrollController::new();
    let mut app = app_with(&controller, sticky_header());

    assert_eq!(header_top(&mut app, &controller, 150.0), Some(0.0));
    assert_eq!(header_top(&mut app, &controller, 200.0), Some(0.0));
}

#[test]
fn the_header_leaves_with_the_end_of_its_section() {
    let controller = ScrollController::new();
    let mut app = app_with(&controller, sticky_header());

    // The section ends at BANNER + SECTION. At 260 the header would sit at 260
    // but the section only leaves room for it up to its end minus the header.
    let end = BANNER + SECTION;
    let offset = 270.0;
    assert_eq!(header_top(&mut app, &controller, offset), Some(end - HEADER - offset));
}

#[test]
fn a_header_with_no_edge_scrolls_away() {
    let controller = ScrollController::new();
    let inert = StickyBox::new().child(block(HEADER, header_color()));
    let mut app = app_with(&controller, inert);

    // Scrolled until it is half out of view, it has not moved with the viewport.
    assert_eq!(header_top(&mut app, &controller, 120.0), Some(BANNER - 120.0));
}

#[test]
fn scrolling_back_returns_the_header_to_its_slot() {
    let controller = ScrollController::new();
    let mut app = app_with(&controller, sticky_header());

    assert_eq!(header_top(&mut app, &controller, 200.0), Some(0.0));
    assert_eq!(header_top(&mut app, &controller, 20.0), Some(BANNER - 20.0));
    assert_eq!(header_top(&mut app, &controller, 0.0), Some(BANNER));
}

#[test]
fn the_rows_under_the_header_do_not_follow_it() {
    let controller = ScrollController::new();
    let mut app = app_with(&controller, sticky_header());
    controller.jump_to(Vec2d { x: 0.0, y: 150.0 });
    app.pump_frames(6);

    let rows: Vec<f32> = app
        .render_ops()
        .into_iter()
        .filter_map(|operation| match operation {
            RenderOp::Draw(item)
                if item.bounds.width == WIDTH && item.bounds.height == ROW && item.bounds.y < 200.0 =>
            {
                Some(item.bounds.y)
            }
            _ => None,
        })
        .collect();
    // Rows sit at 140, 190 and 240 in the page: 150 up, they are -10, 40 and 90.
    assert!(
        rows.contains(&-10.0) && rows.contains(&40.0) && rows.contains(&90.0),
        "{rows:?}"
    );
}

/// A footer under six rows, so it starts below the viewport and has to be held at
/// its bottom edge.
fn footer_app(controller: &ScrollController) -> HeadlessAimerApp<impl Widget + 'static> {
    let mut rows: Vec<aimer::AnyWidget> = (0..6)
        .map(|_| block(ROW, Color::Rgba(40, 160, 40, 255)).boxed())
        .collect();
    rows.push(
        StickyBox::new()
            .bottom(0.0)
            .child(block(HEADER, header_color()))
            .boxed(),
    );
    let page = Scrollable::new()
        .controller(controller.clone())
        .child(Column::new().children(vec![
            block(BANNER, Color::Rgba(200, 40, 40, 255)).boxed(),
            Column::new().children(rows).boxed(),
            block(900.0, Color::Rgba(120, 120, 120, 255)).boxed(),
        ]));
    let mut app = AimerApp::start_headless_with(
        page,
        HeadlessOptions {
            size: PhysicalSize::new(WIDTH as u32, VIEWPORT as u32),
            scale_factor: 1.0,
        },
    );
    app.pump_frames(4);
    app
}

#[test]
fn a_footer_below_the_viewport_is_held_at_its_bottom_edge() {
    let controller = ScrollController::new();
    let mut app = footer_app(&controller);

    // Its slot is at 100 + 300 = 400, below the 300 high viewport.
    assert_eq!(header_top(&mut app, &controller, 0.0), Some(VIEWPORT - HEADER));
    // Scrolled until its slot is inside the viewport, it is where layout put it.
    assert_eq!(header_top(&mut app, &controller, 200.0), Some(400.0 - 200.0));
}

#[test]
fn the_inset_keeps_the_header_clear_of_the_edge() {
    let controller = ScrollController::new();
    let header = StickyBox::new().top(12.0).child(block(HEADER, header_color()));
    let mut app = app_with(&controller, header);

    assert_eq!(header_top(&mut app, &controller, 150.0), Some(12.0));
}

/// The rectangle the sticky element answers hit tests with, `[x, y, w, h]`.
fn sticky_hit_rect(app: &HeadlessAimerApp<impl Widget + 'static>) -> Option<[f32; 4]> {
    app.interaction_rects()
        .into_iter()
        .find_map(|(name, rect)| (name == "RawStickyElement").then_some(rect).flatten())
}

#[test]
fn the_stuck_header_answers_hit_tests_where_it_shows() {
    let controller = ScrollController::new();
    let mut app = app_with(&controller, sticky_header());

    controller.jump_to(Vec2d { x: 0.0, y: 150.0 });
    app.pump_frames(6);
    // The rectangle is `[left, top, right, bottom]` in the window.
    assert_eq!(sticky_hit_rect(&app), Some([0.0, 0.0, WIDTH, HEADER]));

    controller.jump_to(Vec2d { x: 0.0, y: 0.0 });
    app.pump_frames(6);
    assert_eq!(sticky_hit_rect(&app), Some([0.0, BANNER, WIDTH, BANNER + HEADER]));
}

/// A row of columns in a horizontal scroll view: a sticky column on the left.
#[test]
fn a_left_inset_holds_a_column_at_the_left_edge_of_a_horizontal_scroll_view() {
    use aimer::{Row, ScrollAxis};

    let controller = ScrollController::new();
    let tall = |width: f32, color: Color| {
        Container::new()
            .width(width)
            .height(VIEWPORT)
            .color(color)
            .child(ZeroSizedBox)
    };
    let sticky = StickyBox::new().left(0.0).child(tall(HEADER, header_color()));
    let page = Scrollable::new()
        .axis(ScrollAxis::Horizontal)
        .controller(controller.clone())
        .child(Row::new().children(vec![
            tall(BANNER, Color::Rgba(200, 40, 40, 255)).boxed(),
            Row::new()
                .children(vec![
                    sticky.boxed(),
                    tall(ROW, Color::Rgba(40, 160, 40, 255)).boxed(),
                    tall(ROW, Color::Rgba(40, 170, 40, 255)).boxed(),
                    tall(ROW, Color::Rgba(40, 180, 40, 255)).boxed(),
                ])
                .boxed(),
            tall(900.0, Color::Rgba(120, 120, 120, 255)).boxed(),
        ]));
    let mut app = AimerApp::start_headless_with(
        page,
        HeadlessOptions {
            size: PhysicalSize::new(WIDTH as u32, VIEWPORT as u32),
            scale_factor: 1.0,
        },
    );
    app.pump_frames(4);

    let left = |app: &HeadlessAimerApp<_>| {
        app.render_ops().into_iter().find_map(|operation| match operation {
            RenderOp::Draw(item) if item.bounds.width == HEADER && item.bounds.height == VIEWPORT => {
                Some(item.bounds.x)
            }
            _ => None,
        })
    };
    assert_eq!(left(&app), Some(BANNER));
    controller.jump_to(Vec2d { x: 150.0, y: 0.0 });
    app.pump_frames(6);
    assert_eq!(left(&app), Some(0.0));
}

/// Presses at `(x, y)` and releases.
fn click(app: &mut HeadlessAimerApp<impl Widget + 'static>, x: f64, y: f64) {
    use aimer::quiver::winit::dpi::PhysicalPosition;
    use aimer::quiver::winit::event::{DeviceId, ElementState, MouseButton, WindowEvent};

    app.send_window_event(WindowEvent::CursorMoved {
        device_id: DeviceId::dummy(),
        position: PhysicalPosition::new(x, y),
    });
    app.pump_frames(2);
    for state in [ElementState::Pressed, ElementState::Released] {
        app.send_window_event(WindowEvent::MouseInput {
            device_id: DeviceId::dummy(),
            state,
            button: MouseButton::Left,
        });
        app.pump_frames(2);
    }
}

#[test]
fn a_press_on_the_stuck_header_reaches_the_header_and_not_the_row_under_it() {
    use aimer::SizedBox;
    use aimer::input::button::Button;
    use std::cell::Cell;
    use std::rc::Rc;

    let header_presses = Rc::new(Cell::new(0));
    let row_presses = Rc::new(Cell::new(0));
    let header = {
        let presses = header_presses.clone();
        StickyBox::new().top(0.0).child(
            Button::new()
                .on_press(move || presses.set(presses.get() + 1))
                .child(SizedBox::new().width(WIDTH).height(HEADER)),
        )
    };
    let controller = ScrollController::new();
    let rows: Vec<aimer::AnyWidget> = std::iter::once(header.boxed())
        .chain((0..3).map(|_| {
            let presses = row_presses.clone();
            Button::new()
                .on_press(move || presses.set(presses.get() + 1))
                .child(SizedBox::new().width(WIDTH).height(ROW))
                .boxed()
        }))
        .collect();
    let page = Scrollable::new()
        .controller(controller.clone())
        .child(Column::new().children(vec![
            block(BANNER, Color::Rgba(200, 40, 40, 255)).boxed(),
            Column::new().children(rows).boxed(),
            block(900.0, Color::Rgba(120, 120, 120, 255)).boxed(),
        ]));
    let mut app = AimerApp::start_headless_with(
        page,
        HeadlessOptions {
            size: PhysicalSize::new(WIDTH as u32, VIEWPORT as u32),
            scale_factor: 1.0,
        },
    );
    app.pump_frames(4);

    // The first row now lies under the header, which is at the top of the window.
    controller.jump_to(Vec2d { x: 0.0, y: 160.0 });
    app.pump_frames(6);
    click(&mut app, 100.0, 20.0);

    assert_eq!((header_presses.get(), row_presses.get()), (1, 0));
}

#[test]
fn the_header_paints_after_the_rows_that_pass_under_it() {
    let controller = ScrollController::new();
    let mut app = app_with(&controller, sticky_header());
    controller.jump_to(Vec2d { x: 0.0, y: 160.0 });
    app.pump_frames(6);

    let order: Vec<(usize, f32)> = app
        .render_ops()
        .into_iter()
        .enumerate()
        .filter_map(|(at, operation)| match operation {
            RenderOp::Draw(item) if item.bounds.width == WIDTH => Some((at, item.bounds.height)),
            _ => None,
        })
        .collect();
    let header = order
        .iter()
        .find(|(_, height)| *height == HEADER)
        .expect("the header is drawn")
        .0;
    let last_row = order
        .iter()
        .filter(|(_, height)| *height == ROW)
        .map(|(at, _)| *at)
        .max()
        .expect("rows are drawn");
    assert!(header > last_row, "the header paints last: {order:?}");
}
