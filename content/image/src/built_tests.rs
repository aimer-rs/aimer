use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use aimer_cupid::draw_cmd::{DrawCommand, DrawListSnapshot, Rect, RenderTree};
use aimer_venus::Venus;
use aimer_widget::base::BuildContext;
use aimer_container::ZeroSizedBox;
use aimer_widget::{AnyElement, Element, Widget};

use super::*;
use crate::test_support::context;
use crate::{Image, ImagePhase, ImageSource};

fn png(width: u32, height: u32, shade: u8) -> Arc<[u8]> {
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
        width,
        height,
        image::Rgba([shade, 0, 0, 255]),
    ))
    .write_to(&mut bytes, image::ImageFormat::Png)
    .expect("a PNG encodes");
    Arc::from(bytes.into_inner())
}

fn red_rgba(width: u32, height: u32) -> ImageSource {
    let pixels: Vec<u8> = [255_u8, 0, 0, 255].repeat((width * height) as usize);
    ImageSource::rgba(width, height, pixels).expect("sizes match")
}

/// One call of a builder: the phase and the error it was given.
type Call = (ImagePhase, Option<String>);

/// What a builder was asked to show, in order.
#[derive(Clone, Default)]
struct Seen(Rc<RefCell<Vec<Call>>>);

impl Seen {
    fn phases(&self) -> Vec<ImagePhase> {
        self.0.borrow().iter().map(|(phase, _)| *phase).collect()
    }

    fn last_error(&self) -> Option<String> {
        self.0.borrow().last().and_then(|(_, error)| error.clone())
    }
}

/// An image whose builder records each call and shows the picture once ready.
fn observed(image: Image<ImageSource>, seen: &Seen) -> Image<ImageSource> {
    let seen = seen.clone();
    image.width(16.0).height(16.0).builder(move |state| {
        seen.0
            .borrow_mut()
            .push((state.phase(), state.error().map(str::to_owned)));
        match state.phase() {
            ImagePhase::Ready => Widget::boxed(state.image()),
            ImagePhase::Loading | ImagePhase::Failed => Widget::boxed(ZeroSizedBox),
        }
    })
}

/// One frame: finished loads land, pending rebuilds run, the tree updates.
fn frame(element: &AnyElement, ctx: &BuildContext, venus: &Venus) {
    venus.run_microtasks();
    element.rebuild_if_dirty(ctx);
    element.update(ctx);
    element.sync_paint_state(ctx);
}

/// Runs frames until `done` or a generous limit.
fn run_until(
    element: &AnyElement,
    ctx: &BuildContext,
    venus: &Venus,
    done: impl Fn() -> bool,
) -> bool {
    for _ in 0..5_000 {
        frame(element, ctx, venus);
        if done() {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    false
}

/// The innermost element named `name` in the subtree. A retained child's
/// proxy reports the name of the element it places, so the innermost match is
/// the element itself.
fn find<'a>(element: &'a dyn Element, name: &str) -> Option<&'a dyn Element> {
    let mut found = None;
    element.visit_children(&mut |child| {
        if found.is_none() {
            found = find(child, name);
        }
    });
    found.or((element.name() == name).then_some(element))
}

fn record_paint(element: &dyn Element, ctx: &BuildContext) -> DrawListSnapshot {
    let tree = RenderTree::new();
    let node = tree.add_root(Rect::new(0.0, 0.0, 16.0, 16.0)).unwrap();
    let node_context = tree.context(node).unwrap();
    ctx.with_local_v2_paint_context(node_context, |ctx| element.paint(ctx));
    tree.draw_list_snapshot(node).unwrap()
}

#[test]
fn a_builder_sees_loading_then_ready_and_is_asked_once_per_phase() {
    let ctx = context();
    let venus = Venus::new();
    venus.install();
    let seen = Seen::default();
    let element = observed(Image::memory(png(4, 4, 90)), &seen).to_element(&ctx);
    assert_eq!(seen.phases(), [ImagePhase::Loading]);
    assert!(find(element.as_ref(), PICTURE_NAME).is_none(), "nothing shown yet");

    assert!(run_until(&element, &ctx, &venus, || seen.phases().len() == 2));
    assert_eq!(seen.phases(), [ImagePhase::Loading, ImagePhase::Ready]);
    for _ in 0..8 {
        frame(&element, &ctx, &venus);
    }
    assert_eq!(
        seen.phases().len(),
        2,
        "a settled image must not ask its builder again every frame"
    );
    Venus::uninstall();
}

#[test]
fn the_picture_paints_the_decoded_pixels() {
    let ctx = context();
    let venus = Venus::new();
    venus.install();
    let seen = Seen::default();
    let element = observed(Image::new().source(red_rgba(4, 4)), &seen).to_element(&ctx);
    frame(&element, &ctx, &venus);

    let picture = find(element.as_ref(), PICTURE_NAME).expect("the ready builder placed it");
    assert!(picture.paint_needs_recording(&ctx));
    assert!(matches!(
        record_paint(picture, &ctx).commands.as_ref(),
        [DrawCommand::DrawImageWithResource { .. }]
    ));
    assert!(
        !picture.paint_needs_recording(&ctx),
        "a painted picture records again only when its pixels change"
    );
    Venus::uninstall();
}

#[test]
fn pixels_that_are_ready_at_build_time_skip_the_loading_phase() {
    let ctx = context();
    let venus = Venus::new();
    venus.install();

    // Pixels handed over in memory.
    let seen = Seen::default();
    let _element = observed(Image::new().source(red_rgba(2, 2)), &seen).to_element(&ctx);
    assert_eq!(seen.phases(), [ImagePhase::Ready]);

    // An image another widget already decoded, now idle in the cache.
    let bytes = png(4, 4, 140);
    let first = Seen::default();
    let shown = observed(Image::memory(bytes.clone()), &first).to_element(&ctx);
    assert!(run_until(&shown, &ctx, &venus, || first.phases().len() == 2));
    drop(shown);
    let again = Seen::default();
    let element = observed(Image::memory(bytes), &again).to_element(&ctx);
    assert_eq!(
        again.phases(),
        [ImagePhase::Ready],
        "a cached image must not flash its loading widget"
    );
    frame(&element, &ctx, &venus);
    assert_eq!(again.phases(), [ImagePhase::Ready]);
    Venus::uninstall();
}

#[test]
fn a_failed_image_gives_its_builder_the_reason() {
    let ctx = context();
    let venus = Venus::new();
    venus.install();
    let seen = Seen::default();
    let element = observed(
        Image::memory(Arc::<[u8]>::from(&b"not an image"[..])),
        &seen,
    )
    .to_element(&ctx);

    assert!(run_until(&element, &ctx, &venus, || seen.phases().len() == 2));
    assert_eq!(seen.phases(), [ImagePhase::Loading, ImagePhase::Failed]);
    assert!(
        seen.last_error().is_some_and(|error| !error.is_empty()),
        "the builder can say why"
    );
    Venus::uninstall();
}

#[test]
fn a_parent_rebuild_with_the_same_image_keeps_what_was_loaded() {
    let ctx = context();
    // Pixels in memory are told apart by their allocation, so the same image
    // must share one.
    let pixels = red_rgba(3, 3);
    let source = || Image::new().source(pixels.clone());
    let build = |image: Image<ImageSource>| image.builder(|state| state.image());

    let mut live = BuiltImageState::create(BuiltImage::from_image(build(source()), &ctx));
    let core = live.core.clone();
    live.adopt_config_from(BuiltImageState::create(BuiltImage::from_image(
        build(source().width(20.0)),
        &ctx,
    )));
    assert!(Rc::ptr_eq(&core, &live.core), "the same image keeps its core");

    live.adopt_config_from(BuiltImageState::create(BuiltImage::from_image(
        build(Image::new().source(red_rgba(5, 5))),
        &ctx,
    )));
    assert!(!Rc::ptr_eq(&core, &live.core), "another image starts over");
}
