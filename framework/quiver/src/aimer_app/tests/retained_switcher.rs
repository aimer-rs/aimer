use super::*;

use std::time::Duration;

use aimer_animation::{AnimatedSwitcher, curves};
use aimer_cupid::draw_cmd::{DrawCommand as LocalCommand, ImageResource, RenderOp};
use aimer_image::{Image, ImageSource};

/// An image whose pixels are ready the moment it is built.
#[derive(Clone, Debug)]
struct ReadyImage {
    source: ImageSource,
    texture_id: u32,
}

impl ReadyImage {
    /// A `width` x `height` image of one `shade`.
    fn new(width: u32, height: u32, shade: u8) -> Self {
        let pixels: Arc<[u8]> = Arc::from([shade, 0, 0, 255].repeat((width * height) as usize));
        Self {
            texture_id: ImageResource::texture_id_for(&pixels, width, height),
            source: ImageSource::rgba(width, height, pixels).unwrap(),
        }
    }
}

impl Widget for ReadyImage {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        Image::new().source(self.source).to_element(ctx)
    }
}

struct ImagePage {
    updater: Rc<Cell<Option<StateUpdater<ImagePageState>>>>,
    images: [ReadyImage; 2],
}

struct ImagePageState {
    selected: usize,
    duration: Duration,
    updater: Rc<Cell<Option<StateUpdater<Self>>>>,
    images: [ReadyImage; 2],
}

impl State<ImagePage> for ImagePageState {
    fn create(widget: ImagePage) -> Self {
        ImagePageState {
            selected: 0,
            duration: Duration::from_secs(86_400),
            updater: widget.updater,
            images: widget.images,
        }
    }


    fn build(this: StateView<Self>, _ctx: &BuildContext) -> impl Widget {
        this.updater.set(Some(this.updater()));
        aimer_container::Container::new().height(80.0).child(
            AnimatedSwitcher::new(
                this.duration,
                curves::LINEAR,
                this.images[this.selected].clone(),
            )
            .child_key(if this.selected == 0 {
                "wide"
            } else {
                "portrait"
            })
            .key("platform-image-switcher"),
        )
    }
}

impl Widget for ImagePage {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        StatefulElement::new_with_name::<Self, ImagePageState>(self, ctx, "ImagePage", None)
            .0
            .boxed()
    }
}

struct SwitchDuringDraw {
    updater: Rc<Cell<Option<StateUpdater<ImagePageState>>>>,
    selected: Rc<Cell<Option<usize>>>,
    images: [ReadyImage; 2],
}

struct SwitchDuringDrawElement {
    updater: Rc<Cell<Option<StateUpdater<ImagePageState>>>>,
    selected: Rc<Cell<Option<usize>>>,
    child: AnyElement,
}

impl Widget for SwitchDuringDraw {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        let child = ImagePage {
            updater: self.updater.clone(),
            images: self.images,
        }
        .to_element(ctx);
        SwitchDuringDrawElement {
            updater: self.updater,
            selected: self.selected,
            child,
        }
        .boxed()
    }
}

impl VisitorElement for SwitchDuringDrawElement {
    fn visit_children<'a>(&'a self, visitor: &mut dyn FnMut(&'a dyn Element)) {
        visitor(self.child.as_ref());
    }
}

impl Element for SwitchDuringDrawElement {
    fn name(&self) -> &'static str {
        "SwitchDuringDraw"
    }
}
impl EventElement for SwitchDuringDrawElement {}
impl Rebuildable for SwitchDuringDrawElement {
    fn rebuild_if_dirty(&self, ctx: &BuildContext) {
        self.child.rebuild_if_dirty(ctx);
    }
}
impl LayoutElement for SwitchDuringDrawElement {
    fn computed_size(&self, ctx: &BuildContext) -> ResolvedSize {
        self.child.computed_size(ctx)
    }
    fn content_size(&self, ctx: &BuildContext) -> ResolvedSize {
        self.child.content_size(ctx)
    }
}
impl Drawable for SwitchDuringDrawElement {
    fn can_paint(&self, _ctx: &BuildContext) -> bool {
        true
    }
    fn paint(&self, ctx: &BuildContext) {
        Canvas::of(ctx).finish();
    }
    fn update(&self, ctx: &BuildContext) {
        if let Some(selected) = self.selected.take() {
            self.updater
                .get()
                .unwrap()
                .set_state(move |state| state.selected = selected);
        }
        self.child.update(ctx);
    }
}

fn presented_images(tree: &aimer_cupid::draw_cmd::RenderTree) -> Vec<(u32, f32, Rect)> {
    let mut opacity = vec![1.0];
    let mut images = Vec::new();
    for operation in tree.render_order(&[Rect::new(0.0, 0.0, 320.0, 240.0)]) {
        match operation {
            RenderOp::BeginOpacityGroup { opacity: value, .. } => {
                opacity.push(opacity.last().unwrap() * value);
            }
            RenderOp::EndOpacityGroup { .. } => {
                opacity.pop();
            }
            RenderOp::Draw(item) => {
                for command in item.snapshot().commands.iter() {
                    if let LocalCommand::DrawImageWithResource { resource, rect } = command {
                        images.push((
                            resource.texture_id(),
                            opacity.last().unwrap() * item.opacity,
                            *rect,
                        ));
                    }
                }
            }
        }
    }
    images
}

#[test]
fn returning_to_a_ready_image_starts_the_crossfade_without_a_flash_or_resize() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let images = [ReadyImage::new(400, 200, 255), ReadyImage::new(100, 200, 128)];
    let ids = [images[0].texture_id, images[1].texture_id];
    assert_ne!(ids[0], ids[1]);
    let updater = Rc::new(Cell::new(None));
    let mut app = AimerApp::start_headless_with(
        ImagePage {
            updater: updater.clone(),
            images,
        },
        HeadlessOptions {
            size: PhysicalSize::new(320, 240),
            scale_factor: 1.0,
        },
    );
    app.render_frame();
    let updater = updater.get().unwrap();
    let initial = presented_images(app.app.render_tree());
    assert_eq!(initial.len(), 1);
    assert_eq!(initial[0].0, ids[0]);
    assert_eq!(initial[0].1, 1.0);

    for selected in [1, 0, 1, 0] {
        updater.set_state(move |state| {
            state.selected = selected;
            state.duration = Duration::from_secs(86_400);
        });
        for frame in 0..3 {
            app.render_frame();
            let images = presented_images(app.app.render_tree());
            assert_eq!(
                images.len(),
                2,
                "both ready images must be present on frame {frame}"
            );
            assert_eq!(images[0].0, ids[1 - selected]);
            assert!(
                images[0].1 > 0.999,
                "outgoing image must start visible: {images:?}"
            );
            assert_eq!(images[1].0, ids[selected]);
            assert!(
                images[1].1 < 0.001,
                "incoming image must start transparent: {images:?}"
            );
            let wide = images.iter().find(|image| image.0 == ids[0]).unwrap();
            assert_eq!(
                wide.2, initial[0].2,
                "returning to a ready image must preserve its geometry"
            );
        }
        // End the transition through configuration, without a wall-clock sleep.
        updater.set_state(|state| state.duration = Duration::ZERO);
        app.render_frame();
        app.render_frame();
        let images = presented_images(app.app.render_tree());
        assert_eq!(
            images.len(),
            1,
            "a completed transition must remove its outgoing image"
        );
        assert_eq!(images[0].0, ids[selected]);
        assert_eq!(images[0].1, 1.0);
    }
}

#[test]
fn a_ready_image_added_during_draw_starts_transparent_in_the_same_frame() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let ready_images = [ReadyImage::new(1, 1, 255), ReadyImage::new(1, 1, 64)];
    let ids = [ready_images[0].texture_id, ready_images[1].texture_id];
    assert_ne!(ids[0], ids[1]);
    let updater = Rc::new(Cell::new(None));
    let selected = Rc::new(Cell::new(None));
    let mut app = AimerApp::start_headless_with(
        SwitchDuringDraw {
            updater: updater.clone(),
            selected: selected.clone(),
            images: ready_images,
        },
        HeadlessOptions {
            size: PhysicalSize::new(320, 240),
            scale_factor: 1.0,
        },
    );
    app.render_frame();
    let updater = updater.get().unwrap();
    for index in [1, 0] {
        updater.set_state(|state| state.duration = Duration::from_secs(86_400));
        selected.set(Some(index));
        app.render_frame();
        let images = presented_images(app.app.render_tree());
        assert_eq!(
            images.len(),
            2,
            "the same frame must resolve both ready images: {images:?}"
        );
        assert_eq!(images[0].0, ids[1 - index]);
        assert!(
            images[0].1 > 0.999,
            "the outgoing image starts visible: {images:?}"
        );
        assert_eq!(images[1].0, ids[index]);
        assert!(
            images[1].1 < 0.001,
            "the incoming image must not flash at full opacity: {images:?}"
        );
        updater.set_state(|state| state.duration = Duration::ZERO);
        app.render_frame();
        app.render_frame();
        assert_eq!(presented_images(app.app.render_tree()).len(), 1);
    }
}

/// A 2x2 opaque red PNG: decoding it takes a trip through the image cache's
/// background loader, unlike pixels handed over in memory.
pub(super) const RED_PNG: [u8; 74] = [
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x02, 0x08, 0x06, 0x00, 0x00, 0x00, 0x72, 0xb6, 0x0d,
    0x24, 0x00, 0x00, 0x00, 0x11, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0xf8, 0xcf, 0xc0, 0xf0,
    0x1f, 0x84, 0x19, 0x60, 0x0c, 0x00, 0x47, 0xca, 0x07, 0xf9, 0x67, 0x59, 0x6e, 0xb7, 0x00, 0x00,
    0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

/// An image whose builder shows a placeholder while it loads and cross-fades
/// to the picture, the way an app gives its images a skeleton. The fade lasts
/// a day, so a frame taken after the load sees its very start.
fn fading_image(bytes: Arc<[u8]>) -> Image<ImageSource> {
    Image::memory(bytes)
        .width(40.0)
        .height(40.0)
        .builder(|state| {
            let (key, shown) = match state.phase() {
                aimer_image::ImagePhase::Ready => ("ready", Widget::boxed(state.image())),
                aimer_image::ImagePhase::Loading | aimer_image::ImagePhase::Failed => (
                    "skeleton",
                    aimer_container::Container::new()
                        .color(aimer_widget::base::Colors::Gray.into())
                        .child(aimer_container::ZeroSizedBox)
                        .boxed(),
                ),
            };
            AnimatedSwitcher::new(Duration::from_secs(86_400), curves::LINEAR, shown)
                .child_key(key)
        })
}

/// [`fading_image`] in a 40-pixel box.
fn skeleton_then_fade(bytes: Arc<[u8]>) -> impl Widget {
    aimer_container::Container::new()
        .width(40.0)
        .height(40.0)
        .child(fading_image(bytes))
}

fn headless(widget: impl Widget + 'static) -> HeadlessAimerApp<impl Widget + 'static> {
    AimerApp::start_headless_with(
        widget,
        HeadlessOptions {
            size: PhysicalSize::new(320, 240),
            scale_factor: 1.0,
        },
    )
}

/// Renders frames until the picture is presented or a generous limit passes.
fn render_until_presented(app: &mut HeadlessAimerApp<impl Widget + 'static>) -> Vec<(u32, f32, Rect)> {
    for _ in 0..2_000 {
        app.render_frame();
        let images = presented_images(app.app.render_tree());
        if !images.is_empty() {
            return images;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    Vec::new()
}

#[test]
fn a_loading_image_builder_crossfades_from_its_skeleton_to_the_picture() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let mut app = headless(skeleton_then_fade(Arc::from(RED_PNG)));
    app.render_frame();
    assert!(
        presented_images(app.app.render_tree()).is_empty(),
        "nothing is decoded on the first frame, so only the skeleton shows"
    );

    let images = render_until_presented(&mut app);
    assert_eq!(images.len(), 1, "the picture arrives: {images:?}");
    assert!(
        images[0].1 < 0.001,
        "the picture fades in from transparent rather than popping in: {images:?}"
    );
    for _ in 0..3 {
        app.render_frame();
        let images = presented_images(app.app.render_tree());
        assert_eq!(images.len(), 1, "one picture, placed once: {images:?}");
        assert!(images[0].1 < 0.001, "still at the start of the fade: {images:?}");
    }
}

#[test]
fn a_cached_image_builder_shows_the_picture_at_once_without_a_fade() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    // Pixels in memory are told apart by their allocation: both apps share it.
    let bytes: Arc<[u8]> = Arc::from(RED_PNG);
    let mut first = headless(skeleton_then_fade(bytes.clone()));
    assert_eq!(render_until_presented(&mut first).len(), 1);
    drop(first);

    let mut again = headless(skeleton_then_fade(bytes));
    again.render_frame();
    let images = presented_images(again.app.render_tree());
    assert_eq!(images.len(), 1, "the cached picture shows on the first frame");
    assert_eq!(images[0].1, 1.0, "a cached picture is not faded in: {images:?}");
}

/// The clip corner radii of every image drawn, in render order.
fn image_clip_radii(tree: &aimer_cupid::draw_cmd::RenderTree) -> Vec<[f32; 4]> {
    let mut radii = Vec::new();
    for operation in tree.render_order(&[Rect::new(0.0, 0.0, 320.0, 240.0)]) {
        if let RenderOp::Draw(item) = operation
            && item
                .snapshot()
                .commands
                .iter()
                .any(|command| matches!(command, LocalCommand::DrawImageWithResource { .. }))
        {
            radii.push(item.clip_radius);
        }
    }
    radii
}

/// An app's round avatar: a container with a circular border radius around an
/// image whose builder fades it in. The picture sits several elements below
/// the container — the image's own box and the cross-fade — and must still be
/// clipped to the circle, both mid-fade and once settled.
#[test]
fn a_round_container_clips_a_built_image_to_its_circle() {
    let _serial = VIRTUALIZED_RENDER_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let round = |bytes: Arc<[u8]>| {
        aimer_container::Container::new()
            .width(40.0)
            .height(40.0)
            .box_decoration(aimer_style::BoxDecoration::new().border_radius(20.0))
            .child(fading_image(bytes))
    };
    let bytes: Arc<[u8]> = Arc::from(RED_PNG);

    let mut loading = headless(round(bytes.clone()));
    assert_eq!(render_until_presented(&mut loading).len(), 1);
    assert_eq!(
        image_clip_radii(loading.app.render_tree()),
        [[20.0; 4]],
        "the fading picture is clipped to the circle"
    );
    drop(loading);

    let mut cached = headless(round(bytes));
    cached.render_frame();
    assert_eq!(
        image_clip_radii(cached.app.render_tree()),
        [[20.0; 4]],
        "a picture shown at once is clipped to the circle"
    );
}
