//! Turning encoded bytes into the pixels the renderer uploads.
//!
//! Everything here runs on a decoding thread (or, on the web, between awaits),
//! never in the frame: decoding, scaling, hashing the pixels for their texture
//! identity, and wrapping them in the shared resource the render tree draws.

use std::sync::Arc;

use aimer_cupid::draw_cmd::ImageResource;

use crate::source::Target;

/// The largest GIF whose encoded bytes are kept to play it. Larger ones are
/// shown as their first frame.
pub(crate) const MAX_ANIMATION_BYTES: usize = 16 * 1024 * 1024;

/// A finished image: its pixels, and the encoded bytes when it is a GIF that
/// can be played.
#[derive(Clone)]
pub(crate) struct Decoded {
    pub(crate) resource: Arc<ImageResource>,
    pub(crate) animation: Option<Arc<[u8]>>,
}

impl std::fmt::Debug for Decoded {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Decoded")
            .field("width", &self.resource.width())
            .field("height", &self.resource.height())
            .field("animated", &self.animation.is_some())
            .finish()
    }
}

/// Whether `bytes` start with a GIF signature.
#[inline]
pub(crate) fn is_gif(bytes: &[u8]) -> bool {
    bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a")
}

/// `width` x `height` scaled down, aspect ratio kept, until neither side is
/// longer than `max_dimension`. Never scaled up, and never to an empty side.
pub(crate) fn constrained_image_size(width: u32, height: u32, max_dimension: u32) -> (u32, u32) {
    if width <= max_dimension && height <= max_dimension {
        return (width, height);
    }
    if width >= height {
        (
            max_dimension,
            ((u64::from(height) * u64::from(max_dimension)) / u64::from(width)).max(1) as u32,
        )
    } else {
        (
            ((u64::from(width) * u64::from(max_dimension)) / u64::from(height)).max(1) as u32,
            max_dimension,
        )
    }
}

/// The size a `width` x `height` image is uploaded at to cover `target`,
/// never larger than the image nor than `limit` on its longest side.
///
/// Covering (the larger of the two ratios) is what every fit needs: `Cover`
/// fills the box, `Contain` needs less, and `Fill` stretches each side
/// independently, which a cover-sized image also serves.
pub(crate) fn upload_size(width: u32, height: u32, target: Target, limit: u32) -> (u32, u32) {
    let (width_scaled, height_scaled) = if target == Target::UNBOUNDED || width == 0 || height == 0 {
        (width, height)
    } else {
        let scale = (f64::from(target.width) / f64::from(width))
            .max(f64::from(target.height) / f64::from(height));
        if scale >= 1.0 {
            (width, height)
        } else {
            (
                ((f64::from(width) * scale).ceil() as u32).clamp(1, width),
                ((f64::from(height) * scale).ceil() as u32).clamp(1, height),
            )
        }
    };
    constrained_image_size(width_scaled, height_scaled, limit)
}

/// The smallest upload limit: windows smaller than this still keep this much
/// detail, so that growing the window later does not show a blurry image.
pub(crate) const MIN_UPLOAD_LIMIT: u32 = 2048;

/// The longest side an image is worth uploading at, given the longest side of
/// its window in physical pixels.
///
/// A texture longer than the window cannot show its extra pixels: a 12
/// megapixel camera photo is 46 MiB to hold, to copy to the GPU and to sample
/// without mip levels, on a phone screen that shows a quarter of it. `0` means
/// the window's size is not known, and then nothing is scaled.
pub(crate) fn upload_limit_for(window_longest_side: u32) -> u32 {
    match window_longest_side {
        0 => u32::MAX,
        side => side.max(MIN_UPLOAD_LIMIT),
    }
}

/// The upload limit for images shown in `window`.
pub(crate) fn upload_limit(window: &aimer_widget::base::WindowHandle) -> u32 {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let size = window.inner_size();
        upload_limit_for(size.width.max(size.height))
    }
    // The browser scales while decoding; the web keeps a fixed limit.
    #[cfg(target_arch = "wasm32")]
    {
        let _ = window;
        BROWSER_MAX_DIMENSION
    }
}

/// The longest side the browser decoder is asked for.
#[cfg(target_arch = "wasm32")]
pub(crate) const BROWSER_MAX_DIMENSION: u32 = 2048;

// Averaging blocks of pixels is compiled in `aimer_simd`, which is optimized
// even in debug builds. `image::imageops::resize` is generic code that such a
// build compiles without optimization, and took four seconds for a 12 megapixel
// photo.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use aimer_simd::kernels::downscale_rgba8 as downscale_rgba;

/// Wraps decoded pixels for the renderer, hashing them for their texture
/// identity here rather than in the frame they first appear in.
pub(crate) fn resource_from_rgba(
    rgba: Vec<u8>,
    upload_width: u32,
    upload_height: u32,
    intrinsic_width: u32,
    intrinsic_height: u32,
) -> Option<Arc<ImageResource>> {
    let texture_id = ImageResource::texture_id_for(&rgba, upload_width, upload_height);
    let revision = ImageResource::content_revision_for(&rgba, upload_width, upload_height);
    ImageResource::rgba8_with_intrinsic_size(
        texture_id,
        revision,
        upload_width,
        upload_height,
        intrinsic_width,
        intrinsic_height,
        Arc::from(rgba),
    )
    .map(Arc::new)
}

/// Wraps pixels the caller already holds, without copying them.
pub(crate) fn resource_from_shared(
    pixels: Arc<[u8]>,
    width: u32,
    height: u32,
) -> Option<Arc<ImageResource>> {
    let texture_id = ImageResource::texture_id_for(&pixels, width, height);
    let revision = ImageResource::content_revision_for(&pixels, width, height);
    ImageResource::rgba8(texture_id, revision, width, height, pixels).map(Arc::new)
}

/// Scales a decoded image to cover `target` within `limit`, then wraps it.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn prepare(
    image: image::RgbaImage,
    target: Target,
    limit: u32,
) -> Option<Arc<ImageResource>> {
    let (width, height) = image.dimensions();
    let (upload_width, upload_height) = upload_size(width, height, target, limit);
    let rgba = if (upload_width, upload_height) == (width, height) {
        image.into_raw()
    } else {
        downscale_rgba(image.as_raw(), width, height, upload_width, upload_height)
    };
    resource_from_rgba(rgba, upload_width, upload_height, width, height)
}

/// The encoded bytes to keep for playback when `bytes` are a playable GIF.
/// `shared` is the same bytes when the caller already holds them shared.
pub(crate) fn animation_bytes(bytes: &[u8], shared: Option<&Arc<[u8]>>) -> Option<Arc<[u8]>> {
    if !is_gif(bytes) || bytes.len() > MAX_ANIMATION_BYTES {
        return None;
    }
    Some(shared.cloned().unwrap_or_else(|| Arc::from(bytes)))
}

/// Decodes encoded `bytes` to cover `target` within `limit`.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn decode(
    bytes: &[u8],
    shared: Option<&Arc<[u8]>>,
    target: Target,
    limit: u32,
) -> Result<Decoded, Arc<str>> {
    let image = image::load_from_memory(bytes)
        .map_err(|error| Arc::<str>::from(format!("Failed to decode image: {error}")))?;
    let resource = prepare(image.into_rgba8(), target, limit)
        .ok_or_else(|| Arc::<str>::from("Decoded image has no pixels"))?;
    Ok(Decoded {
        resource,
        animation: animation_bytes(bytes, shared),
    })
}

/// The MIME type the browser decoder is told, sniffed from the signature.
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
pub(crate) fn image_mime_type(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(&[0x89, 0x50, 0x4E, 0x47]) {
        "image/png"
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        "image/jpeg"
    } else if is_gif(bytes) {
        "image/gif"
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        "image/webp"
    } else {
        "image/png"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rgba_from(width: u32, height: u32, pixel: impl Fn(u32, u32) -> [u8; 4]) -> Vec<u8> {
        let mut rgba = Vec::with_capacity((width * height * 4) as usize);
        for y in 0..height {
            for x in 0..width {
                rgba.extend_from_slice(&pixel(x, y));
            }
        }
        rgba
    }

    #[test]
    fn an_image_is_constrained_to_the_limit_keeping_its_aspect_ratio() {
        assert_eq!(constrained_image_size(4000, 3000, 2000), (2000, 1500));
        assert_eq!(constrained_image_size(3000, 4000, 2000), (1500, 2000));
        assert_eq!(constrained_image_size(100, 50, 2000), (100, 50));
    }

    #[test]
    fn a_very_thin_image_is_never_constrained_to_an_empty_side() {
        assert_eq!(constrained_image_size(100_000, 1, 100), (100, 1));
        assert_eq!(constrained_image_size(1, 100_000, 100), (1, 100));
    }

    #[test]
    fn the_upload_limit_follows_the_window_but_not_below_the_floor() {
        assert_eq!(upload_limit_for(0), u32::MAX);
        assert_eq!(upload_limit_for(800), MIN_UPLOAD_LIMIT);
        assert_eq!(upload_limit_for(2556), 2556);
    }

    #[test]
    fn an_image_is_decoded_to_cover_its_target() {
        let target = Target {
            width: 192,
            height: 128,
        };
        // A 4000x3000 photo covering a 192x128 box: width ratio 0.048, height
        // ratio 0.0427; the larger one keeps both sides covered.
        assert_eq!(upload_size(4000, 3000, target, u32::MAX), (192, 144));
    }

    #[test]
    fn an_image_smaller_than_its_target_is_never_scaled_up() {
        let target = Target {
            width: 1024,
            height: 1024,
        };
        assert_eq!(upload_size(300, 200, target, u32::MAX), (300, 200));
    }

    #[test]
    fn an_unbounded_target_keeps_the_image_size_within_the_limit() {
        assert_eq!(upload_size(4000, 3000, Target::UNBOUNDED, 2000), (2000, 1500));
        assert_eq!(upload_size(400, 300, Target::UNBOUNDED, 2000), (400, 300));
    }

    #[test]
    fn the_limit_still_applies_to_a_large_target() {
        let target = Target {
            width: 8192,
            height: 8192,
        };
        assert_eq!(upload_size(4000, 3000, target, 2000), (2000, 1500));
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_photo_scaled_for_its_box_keeps_its_own_intrinsic_size() {
        let photo = image::RgbaImage::from_pixel(400, 300, image::Rgba([10, 20, 30, 255]));
        let resource = prepare(
            photo,
            Target {
                width: 96,
                height: 64,
            },
            u32::MAX,
        )
        .expect("a photo has pixels");
        assert_eq!((resource.width(), resource.height()), (96, 72));
        assert_eq!(
            (resource.intrinsic_width(), resource.intrinsic_height()),
            (400, 300)
        );
        assert_eq!(&resource.rgba()[..4], &[10, 20, 30, 255]);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn an_image_within_its_target_is_uploaded_exactly_as_decoded() {
        let rgba = rgba_from(3, 2, |x, y| [x as u8, y as u8, 7, 255]);
        let image = image::RgbaImage::from_raw(3, 2, rgba.clone()).expect("sizes match");
        let resource = prepare(image, Target::UNBOUNDED, u32::MAX).expect("pixels");
        assert_eq!(resource.rgba(), &rgba[..]);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn downscaling_averages_the_pixels_each_output_pixel_covers() {
        let rgba = rgba_from(2, 2, |x, _| if x == 0 { [0, 0, 0, 255] } else { [200, 100, 50, 255] });
        assert_eq!(downscale_rgba(&rgba, 2, 2, 1, 1), vec![100, 50, 25, 255]);
    }

    #[test]
    fn decoded_pixels_carry_the_identity_the_renderer_would_have_computed() {
        let rgba = (0..2 * 3 * 4).map(|byte| byte as u8).collect::<Vec<u8>>();
        let expected_id = ImageResource::texture_id_for(&rgba, 2, 3);
        let expected_revision = ImageResource::content_revision_for(&rgba, 2, 3);
        let resource = resource_from_rgba(rgba.clone(), 2, 3, 2, 3).expect("sizes match");
        assert_eq!(resource.texture_id(), expected_id);
        assert_eq!(resource.revision(), expected_revision);
        assert_eq!(resource.rgba(), &rgba[..]);
    }

    #[test]
    fn retaining_decoded_pixels_moves_the_buffer_instead_of_copying_it() {
        let shared: Arc<[u8]> = Arc::from(vec![9_u8; 2 * 2 * 4]);
        let pointer = shared.as_ptr();
        let resource = resource_from_shared(shared, 2, 2).expect("sizes match");
        assert_eq!(resource.rgba().as_ptr(), pointer);
    }

    #[test]
    fn only_playable_gifs_keep_their_bytes() {
        assert!(animation_bytes(b"GIF89a....", None).is_some());
        assert!(animation_bytes(b"\x89PNG....", None).is_none());
        let shared: Arc<[u8]> = Arc::from(&b"GIF87a...."[..]);
        let kept = animation_bytes(&shared, Some(&shared)).expect("a GIF");
        assert!(Arc::ptr_eq(&kept, &shared), "shared GIF bytes are not copied");
    }

    #[test]
    fn detects_browser_supported_image_mime_types() {
        assert_eq!(image_mime_type(b"\x89PNG\r\n\x1a\n"), "image/png");
        assert_eq!(image_mime_type(b"\xff\xd8\xff\xe0"), "image/jpeg");
        assert_eq!(image_mime_type(b"GIF89a"), "image/gif");
        assert_eq!(image_mime_type(b"RIFF\x04\x00\x00\x00WEBP"), "image/webp");
        assert_eq!(image_mime_type(b"????"), "image/png");
    }
}
