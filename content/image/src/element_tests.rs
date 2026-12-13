use std::sync::Arc;

use aimer_attribute::Dimension;
use aimer_container::ZeroSizedBox;
use aimer_cupid::draw_cmd::{DrawCommand, DrawListSnapshot, Rect, RenderTree};
use aimer_venus::Venus;
use aimer_widget::Widget;

use super::*;
use aimer_style::BoxFit;

use crate::source::Target;
use crate::test_support::context;

fn element(source: ImageSource, fit: BoxFit) -> ImageElement {
    ImageElement::new(
        source,
        Size::new(Dimension::Px(16.0), Dimension::Px(16.0)),
        fit,
        1.0,
        DecodeSize::Auto,
        GifSlot::default(),
    )
}

fn red_rgba(width: u32, height: u32) -> ImageSource {
    let pixels: Vec<u8> = [255_u8, 0, 0, 255].repeat((width * height) as usize);
    ImageSource::rgba(width, height, pixels).expect("sizes match")
}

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

fn record_paint(image: &ImageElement, ctx: &BuildContext) -> DrawListSnapshot {
    let tree = RenderTree::new();
    let node = tree.add_root(Rect::new(0.0, 0.0, 16.0, 16.0)).unwrap();
    let node_context = tree.context(node).unwrap();
    ctx.with_local_v2_paint_context(node_context, |ctx| image.paint(ctx));
    tree.draw_list_snapshot(node).unwrap()
}

/// Runs frames until every element settled or `limit` frames passed.
fn settle(elements: &[ImageElement], ctx: &BuildContext, venus: &Venus) -> bool {
    for _ in 0..5_000 {
        venus.run_microtasks();
        for element in elements {
            element.update(ctx);
            element.sync_paint_state(ctx);
        }
        if elements
            .iter()
            .all(|element| matches!(element.core.phase.get(), Phase::Ready | Phase::Failed))
        {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    false
}

fn children(image: &ImageElement) -> Vec<*const ()> {
    let mut children = Vec::new();
    image.visit_children(&mut |child| children.push(child as *const dyn Element as *const ()));
    children
}

#[test]
fn aspect_preserving_geometry_waits_for_intrinsic_dimensions() {
    let target = ResolvedSize {
        width: 1_000.0,
        height: 450.0,
    };
    assert_eq!(
        image_paint_geometry(target, None, BoxFit::Contain, 1.0),
        None,
        "missing image metadata must not turn the layout box into a stretched image"
    );
}

#[test]
fn aspect_preserving_geometry_contains_a_wide_image() {
    let target = ResolvedSize {
        width: 1_000.0,
        height: 450.0,
    };
    let geometry = image_paint_geometry(target, Some((2_170, 1_516)), BoxFit::Contain, 1.0)
        .expect("known image metadata produces paint geometry");
    assert!((geometry.pos.x - 177.9353).abs() < 0.01);
    assert!(geometry.pos.y.abs() < 0.01);
    assert!((geometry.size.width - 644.1293).abs() < 0.01);
    assert!((geometry.size.height - 450.0).abs() < 0.01);
    assert!(!geometry.use_cover);
}

#[test]
fn ready_pixels_paint_on_the_first_frame_with_a_cover_clip() {
    let ctx = context();
    let image = element(red_rgba(2, 1), BoxFit::Cover);
    assert!(image.sync_paint_state(&ctx));
    assert_eq!(image.core.phase.get(), Phase::Ready);
    assert!(image.paint_needs_recording(&ctx));

    let snapshot = record_paint(&image, &ctx);
    assert!(matches!(
        snapshot.commands.as_ref(),
        [
            DrawCommand::PushClip { rect, .. },
            DrawCommand::DrawImageWithResource { rect: image_rect, .. },
            DrawCommand::PopClip,
        ] if *rect == Rect::new(0.0, 0.0, 16.0, 16.0)
            && *image_rect == Rect::new(-8.0, 0.0, 32.0, 16.0)
    ));
    assert!(!image.paint_needs_recording(&ctx), "recording consumes the change");
}

#[test]
fn a_settled_image_does_not_record_again() {
    let ctx = context();
    let image = element(red_rgba(1, 1), BoxFit::Fill);
    image.sync_paint_state(&ctx);
    record_paint(&image, &ctx);
    for _ in 0..3 {
        image.update(&ctx);
        image.sync_paint_state(&ctx);
        assert!(!image.paint_needs_recording(&ctx));
    }
}

#[test]
fn a_failed_image_paints_the_error_checkerboard_locally() {
    let ctx = context();
    Venus::uninstall();
    let image = element(ImageSource::file("/not/there.png"), BoxFit::Fill);
    image.sync_paint_state(&ctx);
    assert_eq!(image.core.phase.get(), Phase::Failed);
    let snapshot = record_paint(&image, &ctx);
    assert!(matches!(
        snapshot.commands.as_ref(),
        [DrawCommand::FillRect { rect, .. }] if *rect == Rect::new(0.0, 0.0, 16.0, 16.0)
    ));
}

#[test]
fn a_loading_image_paints_nothing_and_shows_its_loading_element() {
    let ctx = context();
    let venus = Venus::new();
    venus.install();
    let mut image = element(ImageSource::file("/never/polled.png"), BoxFit::Fill);
    image.loading_element = Some(ZeroSizedBox.to_element(&ctx));
    image.error_element = Some(ZeroSizedBox.to_element(&ctx));
    let loading = image.loading_element.as_ref().unwrap().as_ref() as *const dyn Element as *const ();

    assert_eq!(children(&image), vec![loading], "an unrequested image counts as loading");
    image.sync_paint_state(&ctx);
    assert_eq!(image.core.phase.get(), Phase::Loading);
    assert_eq!(children(&image), vec![loading]);
    assert!(record_paint(&image, &ctx).commands.is_empty());
    Venus::uninstall();
}

#[test]
fn only_the_error_element_is_a_child_once_the_load_failed() {
    let ctx = context();
    Venus::uninstall();
    let mut image = element(ImageSource::file("/not/there.png"), BoxFit::Fill);
    image.loading_element = Some(ZeroSizedBox.to_element(&ctx));
    image.error_element = Some(ZeroSizedBox.to_element(&ctx));
    let error = image.error_element.as_ref().unwrap().as_ref() as *const dyn Element as *const ();
    image.sync_paint_state(&ctx);
    assert_eq!(children(&image), vec![error]);
    assert!(
        record_paint(&image, &ctx).commands.is_empty(),
        "the error element replaces the checkerboard"
    );
}

#[test]
fn a_background_load_settles_and_requests_one_recording() {
    let ctx = context();
    let venus = Venus::new();
    venus.install();
    let image = element(ImageSource::memory(png(4, 4, 200)), BoxFit::Fill);
    image.sync_paint_state(&ctx);
    assert_eq!(image.core.phase.get(), Phase::Loading);
    record_paint(&image, &ctx);

    assert!(settle(std::slice::from_ref(&image), &ctx, &venus));
    assert_eq!(image.core.phase.get(), Phase::Ready);
    assert!(image.paint_needs_recording(&ctx), "loading to ready re-records");
    assert!(matches!(
        record_paint(&image, &ctx).commands.as_ref(),
        [DrawCommand::DrawImageWithResource { .. }]
    ));
    Venus::uninstall();
}

/// Regression: a burst of images loading together used to thrash, finished
/// loads being evicted before their element claimed them.
#[test]
fn many_images_loading_at_once_all_settle() {
    let ctx = context();
    let venus = Venus::new();
    venus.install();
    let images: Vec<ImageElement> = (0..200)
        .map(|index| element(ImageSource::memory(png(4, 4, index as u8)), BoxFit::Fill))
        .collect();
    assert!(settle(&images, &ctx, &venus), "every image settles");
    assert!(images.iter().all(|image| image.core.phase.get() == Phase::Ready));
    assert_eq!(crate::ImageCache::stats().misses, 200, "each loaded exactly once");
    Venus::uninstall();
}

#[test]
fn widgets_showing_the_same_source_share_one_decode() {
    let ctx = context();
    let source = red_rgba(3, 3);
    let first = element(source.clone(), BoxFit::Fill);
    let second = element(source, BoxFit::Fill);
    first.sync_paint_state(&ctx);
    second.sync_paint_state(&ctx);
    assert!(Arc::ptr_eq(
        first.core.shown.borrow().as_ref().unwrap(),
        second.core.shown.borrow().as_ref().unwrap()
    ));
    assert_eq!(first.core.slot.get(), second.core.slot.get());
}

#[test]
fn dropping_the_last_element_leaves_its_image_idle_in_the_cache() {
    let ctx = context();
    let image = element(red_rgba(2, 2), BoxFit::Fill);
    image.sync_paint_state(&ctx);
    let before = crate::ImageCache::stats();
    drop(image);
    let after = crate::ImageCache::stats();
    assert_eq!(after.idle, before.idle + 1);
    assert_eq!(after.entries, before.entries);
}

#[test]
fn an_evicted_image_loads_again_in_place() {
    let ctx = context();
    let source = red_rgba(2, 2);
    let image = element(source.clone(), BoxFit::Fill);
    image.sync_paint_state(&ctx);
    let first_slot = image.core.slot.get();

    crate::ImageCache::evict(&source);
    image.update(&ctx);
    image.sync_paint_state(&ctx);
    assert_ne!(image.core.slot.get(), first_slot);
    assert_eq!(image.core.phase.get(), Phase::Ready);
}

#[test]
fn the_decode_target_follows_the_box_and_the_scale() {
    let ctx = context();
    let mut image = element(red_rgba(1, 1), BoxFit::Fill);
    assert_eq!(
        image.desired_target(&ctx),
        Target {
            width: 32,
            height: 32
        }
    );
    image.core.scale = 4.0;
    assert_eq!(
        image.desired_target(&ctx),
        Target {
            width: 64,
            height: 64
        }
    );
    image.core.decode_size = DecodeSize::Original;
    assert_eq!(image.desired_target(&ctx), Target::UNBOUNDED);
    image.core.decode_size = DecodeSize::Max {
        width: 0,
        height: 300,
    };
    assert_eq!(
        image.desired_target(&ctx),
        Target {
            width: 1,
            height: 300
        }
    );
}

#[test]
fn a_photo_is_decoded_for_its_box_and_keeps_its_own_proportions() {
    let ctx = context();
    let venus = Venus::new();
    venus.install();
    let image = element(ImageSource::memory(png(400, 200, 9)), BoxFit::Contain);
    assert!(settle(std::slice::from_ref(&image), &ctx, &venus));
    let shown = image.core.shown.borrow().clone().expect("ready");
    // A 16 px box rounds up to a 32 px target; covering it needs 64x32.
    assert_eq!((shown.width(), shown.height()), (64, 32));
    assert_eq!((shown.intrinsic_width(), shown.intrinsic_height()), (400, 200));
    Venus::uninstall();
}

#[test]
fn an_overflowing_image_reports_its_paint_outsets() {
    let ctx = context();
    let mut image = element(red_rgba(1, 1), BoxFit::Fill);
    image.core.scale = 2.0;
    image.sync_paint_state(&ctx);
    assert_eq!(
        image.paint_outsets(&ctx),
        Some([8.0, 8.0, 8.0, 8.0]),
        "a 2x image overflows its 16px box by half its size on every side"
    );
    let snapshot = record_paint(&image, &ctx);
    assert!(matches!(
        snapshot.commands.as_ref(),
        [DrawCommand::DrawImageWithResource { rect, .. }] if *rect == Rect::new(-8.0, -8.0, 32.0, 32.0)
    ));
}

fn two_frame_gif() -> Arc<[u8]> {
    use image::codecs::gif::{GifEncoder, Repeat};
    use image::{Delay, Frame, Rgba, RgbaImage};

    let mut bytes = Vec::new();
    {
        let mut encoder = GifEncoder::new(&mut bytes);
        encoder.set_repeat(Repeat::Infinite).unwrap();
        for color in [[255, 0, 0, 255], [0, 255, 0, 255]] {
            let image = RgbaImage::from_pixel(4, 4, Rgba(color));
            let delay = Delay::from_numer_denom_ms(100, 1);
            encoder
                .encode_frame(Frame::from_parts(image, 0, 0, delay))
                .unwrap();
        }
    }
    Arc::from(bytes)
}

#[test]
fn a_gif_paints_its_animation_instead_of_the_still_frame() {
    let ctx = context();
    let venus = Venus::new();
    venus.install();
    let image = element(ImageSource::memory(two_frame_gif()), BoxFit::Fill);
    assert!(settle(std::slice::from_ref(&image), &ctx, &venus));
    image.sync_paint_state(&ctx);
    let frame = image
        .core
        .animation
        .current_resource()
        .expect("the animation shows a frame");
    let still = image.core.shown.borrow().clone().expect("the still frame");
    assert!(!Arc::ptr_eq(&frame, &still), "the player's frame is painted");
    Venus::uninstall();
}

/// A percentage of the parent is not part of the box constraint, so the size
/// an image reports must follow the parent even when the constraint is the
/// same.
#[test]
fn a_percentage_size_follows_the_parent_under_the_same_constraint() {
    let mut ctx = context();
    let image = ImageElement::new(
        red_rgba(2, 2),
        Size::new(Dimension::Percent(50.0), Dimension::Px(8.0)),
        BoxFit::Fill,
        1.0,
        DecodeSize::Auto,
        GifSlot::default(),
    );
    assert_eq!(image.computed_size(&ctx).width, 16.0);

    ctx.parent_size = ResolvedSize {
        width: 20.0,
        height: 32.0,
    };

    assert_eq!(image.computed_size(&ctx).width, 10.0);
}

/// An image sizes itself from its own size alone; the loading and error
/// elements it holds never enter it.
#[test]
fn an_image_is_a_relayout_boundary() {
    assert!(element(red_rgba(2, 2), BoxFit::Fill).is_relayout_boundary());
}
