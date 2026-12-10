//! A windowed list holds a prediction for the rows it has not painted. When a
//! row above the viewport is painted and turns out taller or shorter than
//! predicted, every row below it moves — including the ones on screen — unless
//! the viewport moves its offset by the same amount. The reader must not see it.
//!
//! The common way into this is a list built anew at a position it remembered,
//! such as a page rebuilt by navigating back to it: every row above the
//! restored position is a prediction, and scrolling up corrects them one by one.

use super::*;

use aimer_cupid::draw_cmd::{DrawCommand as LocalCommand, RenderOp};
use aimer_scroll::ScrollController;

const VIEWPORT: f32 = 400.0;
const ROWS: usize = 80;

/// Rows of three heights, so a prediction from any one row is wrong for the
/// other two.
fn height(index: usize) -> f32 {
    60.0 + 50.0 * (index % 3) as f32
}

/// A row that paints a fill whose colour names it.
fn row(index: usize) -> impl Widget {
    aimer_container::Container::new()
        .color(Color::Hex(0xFF00_0000 | ((index as u32 + 1) << 16)))
        .child(
            SizedBox::new()
                .width(Dimension::Px(200.0))
                .height(Dimension::Px(height(index))),
        )
}

fn rows() -> impl Widget {
    Column::new().list(0..ROWS).builder(|&index| row(index))
}

fn viewport(controller: ScrollController, content: aimer_widget::AnyWidget) -> impl Widget {
    SizedBox::new()
        .width(Dimension::Px(200.0))
        .height(Dimension::Px(VIEWPORT))
        .child(
            Scrollable::new()
                .vertical_scroll_bar(None)
                .horizontal_scroll_bar(None)
                .controller(controller)
                .child(content),
        )
}

/// Top edge on screen of every row drawn, by row index.
fn row_tops<W: Widget + 'static>(app: &HeadlessAimerApp<W>) -> Vec<(usize, f32)> {
    let mut rows: Vec<(usize, f32)> = app
        .app
        .render_tree()
        .render_order(&[Rect::new(0.0, 0.0, 200.0, VIEWPORT)])
        .into_iter()
        .filter_map(|operation| match operation {
            RenderOp::Draw(item) => item.snapshot().commands.iter().find_map(|command| match command {
                LocalCommand::FillRect { color, .. } if color.g == 0 && color.b == 0 && color.r > 0 => {
                    Some((color.r as usize - 1, item.bounds.y))
                }
                _ => None,
            }),
            _ => None,
        })
        .collect();
    rows.sort_by_key(|row| row.0);
    rows.dedup_by_key(|row| row.0);
    rows
}

fn start<W: Widget + 'static>(widget: W) -> HeadlessAimerApp<aimer_modal::ModalHost<W>> {
    let mut app = AimerApp::start_headless_with(
        widget,
        HeadlessOptions {
            size: PhysicalSize::new(200, VIEWPORT as u32),
            scale_factor: 1.0,
        },
    );
    app.pump_frames(4);
    app
}

/// Scrolls by `step` at a time until the offset reaches `until`, and describes
/// every step after which a row that stayed on screen moved by anything other
/// than the step.
fn jumps<W: Widget + 'static>(
    app: &mut HeadlessAimerApp<W>,
    controller: &ScrollController,
    step: f32,
    until: f32,
) -> Vec<String> {
    let mut jumps = Vec::new();
    let mut before = row_tops(app);
    for _ in 0..1_000 {
        let offset = controller.offset().y;
        if (step > 0.0 && offset >= until) || (step < 0.0 && offset <= until) {
            break;
        }
        controller.jump_to(Vec2d { x: 0.0, y: (offset + step).max(0.0) });
        let asked = controller.offset().y - offset;
        // Every frame is looked at: a jump that the next frame puts right is
        // still a jump the reader sees.
        let mut after = before.clone();
        for frame in 0..3 {
            app.pump_frames(1);
            after = row_tops(app);
            let moved = after.iter().find_map(|(row, top)| {
                before
                    .iter()
                    .find(|(was_row, _)| was_row == row)
                    .map(|(_, was)| (*row, top - was))
            });
            if let Some((row, moved)) = moved
                && (moved + asked).abs() > 0.5
                && (frame > 0 || moved.abs() > 0.5)
            {
                jumps.push(format!(
                    "at {offset:.0} scrolling {asked:+.0}, frame {frame}: row {row} moved {moved:+.0}"
                ));
                break;
            }
        }
        before = after;
    }
    jumps
}

#[test]
fn scrolling_up_from_a_position_the_list_was_built_at_moves_only_by_the_scroll() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let controller = ScrollController::new();
    let mut app = start(viewport(controller.clone(), rows().boxed()));
    controller.jump_to(Vec2d { x: 0.0, y: 3_000.0 });
    app.pump_frames(4);

    let jumps = jumps(&mut app, &controller, -20.0, 0.0);

    assert!(jumps.is_empty(), "{} jumps: {jumps:#?}", jumps.len());
}

/// The list need not be the viewport's content: here it sits below a header,
/// inside a column, as a feed's list does.
#[test]
fn a_list_below_other_content_is_anchored_too() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let controller = ScrollController::new();
    let content = Column::new().children(vec![
        SizedBox::new()
            .width(Dimension::Px(200.0))
            .height(Dimension::Px(90.0))
            .boxed(),
        rows().boxed(),
    ]);
    let mut app = start(viewport(controller.clone(), content.boxed()));
    controller.jump_to(Vec2d { x: 0.0, y: 3_000.0 });
    app.pump_frames(4);

    let jumps = jumps(&mut app, &controller, -20.0, 0.0);

    assert!(jumps.is_empty(), "{} jumps: {jumps:#?}", jumps.len());
}

/// Rows corrected below the viewport move nothing on screen, so scrolling
/// down — which corrects every row as it comes into view — goes exactly where
/// it was asked to, and so does scrolling back over rows already corrected.
#[test]
fn scrolling_down_and_back_moves_only_by_the_scroll() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let controller = ScrollController::new();
    let mut app = start(viewport(controller.clone(), rows().boxed()));

    let down = jumps(&mut app, &controller, 20.0, 3_000.0);
    let landed = controller.offset().y;
    let up = jumps(&mut app, &controller, -20.0, 0.0);

    assert!(down.is_empty(), "down: {down:#?}");
    assert_eq!(landed, 3_000.0, "scrolling down is never anchored");
    assert!(up.is_empty(), "up: {up:#?}");
}

/// A viewport that remembers its position under `key`, as a page that is
/// rebuilt when it is navigated back to does.
fn remembered(key: &'static str, controller: ScrollController, content: aimer_widget::AnyWidget) -> impl Widget {
    SizedBox::new()
        .width(Dimension::Px(200.0))
        .height(Dimension::Px(VIEWPORT))
        .child(
            Scrollable::new()
                .key(key)
                .vertical_scroll_bar(None)
                .horizontal_scroll_bar(None)
                .controller(controller)
                .child(content),
        )
}

/// Scrolls `content` down to `until` the way a reader does, leaves the page,
/// and comes back to a page built anew under the same key. Asserts that every
/// frame of the page that came back shows the rows on screen when it was left
/// where they were, and that scrolling back up from there moves the rows by
/// the scroll alone.
fn leave_and_return(key: &'static str, content: impl Fn() -> aimer_widget::AnyWidget, until: f32) {
    let controller = ScrollController::new();
    let mut app = start(remembered(key, controller.clone(), content()));
    let down = jumps(&mut app, &controller, 40.0, until);
    assert!(down.is_empty(), "down: {down:#?}");
    app.pump_frames(2);
    let left = row_tops(&app);
    assert!(!left.is_empty(), "rows were on screen");
    drop(app);

    let controller = ScrollController::new();
    let mut app = AimerApp::start_headless_with(
        remembered(key, controller.clone(), content()),
        HeadlessOptions {
            size: PhysicalSize::new(200, VIEWPORT as u32),
            scale_factor: 1.0,
        },
    );
    for frame in 0..6 {
        app.pump_frames(1);
        assert_eq!(row_tops(&app), left, "frame {frame} of the page that came back shows other rows");
    }

    let up = jumps(&mut app, &controller, -20.0, 0.0);
    assert!(up.is_empty(), "{} jumps scrolling up: {up:#?}", up.len());
}

/// Coming back shows the rows that were on screen where they were, although
/// the new list knows none of the heights of the rows above them.
#[test]
fn a_list_built_again_at_a_remembered_position_shows_the_rows_it_showed() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());

    leave_and_return("anchor-restore-list", || rows().boxed(), 3_000.0);
}

/// The same with the list below a header, as a feed's is.
#[test]
fn a_list_below_other_content_comes_back_where_it_was() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let content = || {
        Column::new()
            .children(vec![
                SizedBox::new()
                    .width(Dimension::Px(200.0))
                    .height(Dimension::Px(90.0))
                    .boxed(),
                rows().boxed(),
            ])
            .boxed()
    };

    leave_and_return("anchor-restore-feed", content, 3_000.0);
}
