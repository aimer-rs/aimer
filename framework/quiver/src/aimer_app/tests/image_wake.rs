//! An image whose load finishes is brought up to date on its own: the frame
//! that shows it revisits the image and leaves the rest of the tree alone.
//!
//! The probes count every `update` they receive, so the tests can tell an
//! element that was revisited from one that was left alone.

use super::*;

use std::time::Duration;

use aimer_animation::{AnimatedSwitcher, curves};
use aimer_cupid::draw_cmd::{DrawCommand as LocalCommand, RenderOp};
use aimer_image::{Image, ImagePhase, ImageSource};

use super::retained_switcher::RED_PNG;

const PROBES: usize = 24;

struct Probe {
    updates: Rc<Cell<usize>>,
}

impl Widget for Probe {
    fn to_element(self, _ctx: &BuildContext) -> AnyElement {
        ProbeElement {
            updates: self.updates,
        }
        .boxed()
    }
}

struct ProbeElement {
    updates: Rc<Cell<usize>>,
}

impl VisitorElement for ProbeElement {}

impl Element for ProbeElement {
    fn name(&self) -> &'static str {
        "ImageWakeProbe"
    }
}

impl EventElement for ProbeElement {}
impl Rebuildable for ProbeElement {}

impl LayoutElement for ProbeElement {
    fn size(&self) -> Option<Size> {
        Some(Size::new(Dimension::Px(40.0), Dimension::Px(10.0)))
    }
}

impl Drawable for ProbeElement {
    fn update(&self, _ctx: &BuildContext) {
        self.updates.set(self.updates.get() + 1);
    }

    fn can_paint(&self, _ctx: &BuildContext) -> bool {
        true
    }

    fn paint(&self, ctx: &BuildContext) {
        let canvas = Canvas::of(ctx);
        canvas.fill_rect(Rect::new(0.0, 0.0, 40.0, 10.0), [200, 200, 200, 255]);
        canvas.finish();
    }
}

/// A named pipe that [`RED_PNG`] is written to only when [`settle`] says so,
/// so the load cannot finish before the test is ready to watch it.
struct Pipe(std::path::PathBuf);

impl Pipe {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "aimer-image-wake-{}-{}.png",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let _ = std::fs::remove_file(&path);
        let made = std::process::Command::new("mkfifo")
            .arg(&path)
            .status()
            .expect("mkfifo runs");
        assert!(made.success(), "mkfifo made {}", path.display());
        Self(path)
    }

    /// A 40-pixel image read from the pipe.
    fn image(&self) -> Image<ImageSource> {
        Image::file(&self.0).width(40.0).height(40.0)
    }

    /// Lets the load read the picture.
    fn release(&self) {
        let path = self.0.clone();
        std::thread::spawn(move || std::fs::write(path, RED_PNG).expect("the load opens the pipe"));
    }
}

impl Drop for Pipe {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// What happened between the frame before a load settled and the first idle
/// frame after it.
struct Settled {
    /// Probe updates over the whole stretch.
    probe_updates: usize,
    /// Whole-tree walks over the whole stretch.
    walks: u64,
    /// Frames drawn over the whole stretch.
    frames: usize,
    /// Whether the frame that first showed the picture repainted everything.
    full_damage: bool,
    /// Fills drawn over the image's box once idle: a loading widget left on
    /// screen. The probes are drawn below it.
    fills_over_image: usize,
}

/// How many images the render tree draws.
fn drawn_images<W: Widget + 'static>(app: &HeadlessAimerApp<W>) -> usize {
    app.app
        .render_tree()
        .render_order(&[Rect::new(0.0, 0.0, 200.0, 800.0)])
        .into_iter()
        .filter(|operation| {
            matches!(operation, RenderOp::Draw(item) if item
                .snapshot()
                .commands
                .iter()
                .any(|command| matches!(command, LocalCommand::DrawImageWithResource { .. })))
        })
        .count()
}

/// How many paint items fill a rectangle inside the image's 40-pixel box.
fn fills_over_image<W: Widget + 'static>(app: &HeadlessAimerApp<W>) -> usize {
    app.app
        .render_tree()
        .render_order(&[Rect::new(0.0, 0.0, 200.0, 800.0)])
        .into_iter()
        .filter(|operation| {
            matches!(operation, RenderOp::Draw(item) if item.bounds.y < 40.0
                && item
                    .snapshot()
                    .commands
                    .iter()
                    .any(|command| matches!(command, LocalCommand::FillRect { .. })))
        })
        .count()
}

/// Mounts the image `build` makes from a fresh pipe above the probes, lets the
/// tree settle, then releases the picture and draws frames as they are asked
/// for until it shows and the loop goes idle.
fn settle(build: impl FnOnce(Image<ImageSource>) -> aimer_widget::AnyWidget) -> Settled {
    let pipe = Pipe::new();
    let image = build(pipe.image());
    let updates = Rc::new(Cell::new(0));
    let mut children = vec![image];
    children.extend((0..PROBES).map(|_| {
        Probe {
            updates: updates.clone(),
        }
        .boxed()
    }));
    let mut app = AimerApp::start_headless_with(
        Column::new().children(children),
        HeadlessOptions {
            size: PhysicalSize::new(200, 800),
            scale_factor: 1.0,
        },
    );
    app.pump_frames(4);
    assert_eq!(drawn_images(&app), 0, "the decode is still running");
    let (updates_before, (walks_before, _)) = (updates.get(), aimer_widget::traversal_counts());
    pipe.release();

    let mut frames = 0;
    let mut full_damage = None;
    for _ in 0..2_000 {
        std::thread::sleep(Duration::from_millis(2));
        if app.pump_frames(1) == 0 {
            if full_damage.is_some() {
                break;
            }
            continue;
        }
        frames += 1;
        let damage = app.last_frame_result.take().expect("a frame was drawn").1;
        if full_damage.is_none() && drawn_images(&app) > 0 {
            full_damage = Some(damage.is_full());
        }
    }
    Settled {
        probe_updates: updates.get() - updates_before,
        walks: aimer_widget::traversal_counts().0 - walks_before,
        frames,
        full_damage: full_damage.expect("the picture was shown"),
        fills_over_image: fills_over_image(&app),
    }
}

#[test]
fn a_finished_load_revisits_the_image_alone() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());

    let settled = settle(|image| image.boxed());

    assert_eq!(settled.probe_updates, 0, "no neighbour is visited");
    assert_eq!(settled.walks, 0, "no frame walks the whole tree");
    assert!(!settled.full_damage, "only the image is repainted");
    assert_eq!(settled.frames, 1, "one frame shows the picture");
}

#[test]
fn a_finished_load_behind_a_loading_widget_shows_the_picture() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());

    let settled = settle(|image| {
        image
            .loading(
                SizedBox::new()
                    .width(Dimension::Px(40.0))
                    .height(Dimension::Px(40.0))
                    .color(Color::RED),
            )
            .boxed()
    });

    assert_eq!(settled.probe_updates, 0, "no neighbour is visited");
    assert_eq!(settled.walks, 0, "no frame walks the whole tree");
    assert_eq!(
        settled.fills_over_image, 0,
        "the loading widget left the screen when the picture arrived"
    );
    assert_eq!(settled.frames, 1, "one frame shows the picture");
}

#[test]
fn a_finished_load_rebuilds_a_built_image_alone() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());

    let settled = settle(|image| {
        image
            .builder(|state| match state.phase() {
                ImagePhase::Ready => Widget::boxed(state.image()),
                ImagePhase::Loading | ImagePhase::Failed => Widget::boxed(SizedBox::new()),
            })
            .boxed()
    });

    // The state's first rebuild: its context was kept ready while it loaded.
    assert_eq!(settled.probe_updates, 0, "no neighbour is visited");
    assert_eq!(settled.walks, 0, "no frame walks the whole tree");
    assert!(!settled.full_damage, "only the image is repainted");
    assert_eq!(settled.frames, 1, "one frame shows the picture");
}

/// A load can finish long after a cross-fade around the image has stopped; the
/// picture must still reach the screen.
#[test]
fn a_finished_load_inside_a_settled_cross_fade_is_shown() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());

    let settled = settle(|image| {
        AnimatedSwitcher::new(Duration::from_millis(1), curves::LINEAR, image.boxed())
            .child_key("image")
            .boxed()
    });

    assert_eq!(settled.probe_updates, 0, "no neighbour is visited");
    assert!(!settled.full_damage, "only the image is repainted");
    assert_eq!(settled.frames, 1, "one frame shows the picture");
}

/// The skeleton-then-fade an app gives its images: a placeholder while the
/// image loads, cross-faded to the picture once it is ready.
#[test]
fn a_finished_load_fades_a_built_image_in_without_walking_the_tree() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());

    let settled = settle(|image| {
        image
            .builder(|state| {
                let (key, shown) = match state.phase() {
                    ImagePhase::Ready => ("ready", Widget::boxed(state.image())),
                    ImagePhase::Loading | ImagePhase::Failed => (
                        "skeleton",
                        aimer_container::Container::new()
                            .color(Color::RED)
                            .child(aimer_container::ZeroSizedBox)
                            .boxed(),
                    ),
                };
                AnimatedSwitcher::new(Duration::from_millis(1), curves::LINEAR, shown).child_key(key)
            })
            .boxed()
    });

    assert_eq!(settled.probe_updates, 0, "no neighbour is visited");
    assert_eq!(settled.walks, 0, "no frame walks the whole tree");
    assert_eq!(settled.fills_over_image, 0, "the skeleton faded out");
}

/// Where the render tree draws the image, top edge in window coordinates.
fn image_top<W: Widget + 'static>(app: &HeadlessAimerApp<W>) -> Option<f32> {
    app.app
        .render_tree()
        .render_order(&[Rect::new(0.0, 0.0, 200.0, 800.0)])
        .into_iter()
        .find_map(|operation| match operation {
            RenderOp::Draw(item)
                if item
                    .snapshot()
                    .commands
                    .iter()
                    .any(|command| matches!(command, LocalCommand::DrawImageWithResource { .. })) =>
            {
                Some(item.bounds.y)
            }
            _ => None,
        })
}

/// A list scrolls by moving its content node during the walk, which no
/// synchronization records. A built image that settles below it changes the
/// shape of its subtree; bringing the render tree's structure up to date for
/// that must keep the list where it was scrolled to, not put it back where the
/// last whole-window synchronization saw it.
#[test]
fn a_built_image_settling_in_a_scrolled_list_stays_where_the_list_was_scrolled() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    const LEAD: f32 = 300.0;
    const SCROLLED: f32 = 100.0;

    let pipe = Pipe::new();
    let controller = aimer_scroll::ScrollController::new();
    let image = pipe.image().builder(|state| match state.phase() {
        ImagePhase::Ready => Widget::boxed(state.image()),
        ImagePhase::Loading | ImagePhase::Failed => Widget::boxed(SizedBox::new()),
    });
    let content = Column::new().children(vec![
        SizedBox::new()
            .width(Dimension::Px(200.0))
            .height(Dimension::Px(LEAD))
            .boxed(),
        image.boxed(),
        SizedBox::new()
            .width(Dimension::Px(200.0))
            .height(Dimension::Px(2_000.0))
            .boxed(),
    ]);
    let mut app = AimerApp::start_headless_with(
        SizedBox::new()
            .width(Dimension::Px(200.0))
            .height(Dimension::Px(800.0))
            .child(
                Scrollable::new()
                    .vertical_scroll_bar(None)
                    .horizontal_scroll_bar(None)
                    .controller(controller.clone())
                    .child(content),
            ),
        HeadlessOptions {
            size: PhysicalSize::new(200, 800),
            scale_factor: 1.0,
        },
    );
    app.pump_frames(4);
    controller.jump_to(Vec2d { x: 0.0, y: SCROLLED });
    app.pump_frames(6);
    assert_eq!(controller.offset().y, SCROLLED);
    assert_eq!(drawn_images(&app), 0, "the decode is still running");
    pipe.release();

    let mut first_shown = None;
    for _ in 0..2_000 {
        std::thread::sleep(Duration::from_millis(2));
        if app.pump_frames(1) == 0 {
            if first_shown.is_some() {
                break;
            }
            continue;
        }
        if first_shown.is_none() {
            first_shown = image_top(&app);
        }
    }

    let expected = LEAD - SCROLLED;
    assert_eq!(first_shown, Some(expected), "the frame that shows the picture keeps the scroll");
    assert_eq!(image_top(&app), Some(expected), "and so does every frame after it");
}

/// A cross-fade changes only how its two children are shown, so its frames
/// revisit the switcher and nothing inside it: the content of a faded image is
/// not brought up to date again on every frame of the fade.
#[test]
fn the_frames_of_a_cross_fade_leave_the_faded_children_alone() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());

    let inner = Rc::new(Cell::new(0));
    let counted = inner.clone();
    let settled = settle(move |image| {
        image
            .builder(move |state| {
                let (key, shown) = match state.phase() {
                    ImagePhase::Ready => ("ready", Widget::boxed(state.image())),
                    ImagePhase::Loading | ImagePhase::Failed => ("skeleton", Widget::boxed(SizedBox::new())),
                };
                let mut content = vec![shown];
                content.extend((0..PROBES).map(|_| {
                    Probe {
                        updates: counted.clone(),
                    }
                    .boxed()
                }));
                AnimatedSwitcher::new(Duration::from_millis(200), curves::LINEAR, Column::new().children(content))
                    .child_key(key)
            })
            .boxed()
    });

    let fade_frames = settled.frames;
    let inner_updates = inner.get();
    assert!(fade_frames >= 8, "the fade drew its frames: {fade_frames}");
    // The frame that starts the fade brings the new content up to date, and the
    // frame that ends it drops the old one; the frames between touch neither.
    assert!(
        inner_updates <= 3 * PROBES,
        "{inner_updates} updates inside the switcher over {fade_frames} frames"
    );
    assert_eq!(settled.probe_updates, 0, "no neighbour is visited");
    assert_eq!(settled.walks, 0, "no frame walks the whole tree");
}
