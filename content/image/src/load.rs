//! Starting loads: reading an image's bytes and decoding them off the frame.
//!
//! Native targets read and decode on a Venus worker thread. The web fetches
//! with the browser and decodes with its native decoder between awaits. Either
//! way the result is posted to the cache's mailbox and the window is asked for
//! a frame, in which the elements showing the image pick it up.

use std::sync::Arc;

use aimer_alloc::SlotKey;
use aimer_widget::base::BuildContext;

use crate::cache::LoadResult;
use crate::decode::{Decoded, resource_from_shared};
use crate::source::{ImageSource, RgbaPixels, SourceKind, Target};

/// The most bytes a network image may have. Larger responses are refused
/// rather than read into memory.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub(crate) const MAX_DOWNLOAD_BYTES: u64 = 64 * 1024 * 1024;

/// Wraps pixels the caller supplied; there is nothing to decode.
fn ready_rgba(rgba: &RgbaPixels) -> LoadResult {
    resource_from_shared(rgba.pixels.clone(), rgba.width, rgba.height)
        .map(|resource| Decoded {
            resource,
            animation: None,
        })
        .ok_or_else(|| Arc::from("RGBA pixels do not match their size"))
}

/// Starts loading `source` for the entry `key`. Returns the result at once
/// when there is nothing to wait for, else posts it when it is done.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn start(
    key: SlotKey,
    source: &ImageSource,
    target: Target,
    ctx: &BuildContext,
) -> Option<LoadResult> {
    use aimer_venus::Venus;

    if let SourceKind::Rgba(rgba) = source.kind() {
        return Some(ready_rgba(rgba));
    }
    let Some(venus) = Venus::current() else {
        return Some(Err(Arc::from("Venus runtime is unavailable")));
    };
    let window = ctx.window().clone();
    let limit = crate::decode::upload_limit(&window);
    let source = source.clone();
    let worker = venus.clone();
    venus.spawn(async move {
        let result = worker
            .spawn_blocking(move || load_blocking(&source, target, limit))
            .await;
        crate::cache::post(key, result);
        crate::cache::announce(key, &window);
    });
    None
}

/// Reads and decodes `source` on the calling thread.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn load_blocking(source: &ImageSource, target: Target, limit: u32) -> LoadResult {
    use crate::decode::decode;

    match source.kind() {
        SourceKind::File(path) => {
            let bytes = std::fs::read(path).map_err(|error| {
                Arc::<str>::from(format!("Failed to read {}: {error}", path.display()))
            })?;
            decode(&bytes, None, target, limit)
        }
        SourceKind::Asset(key) => {
            let bytes = aimer_assets::read_asset_bytes(key).map_err(Arc::<str>::from)?;
            decode(&bytes, None, target, limit)
        }
        SourceKind::Network(request) => {
            let bytes = match crate::disk::read(request) {
                Some(bytes) => bytes,
                None => {
                    let (bytes, storable) = download(&request.url, &request.headers)?;
                    if storable {
                        crate::disk::write(request, &bytes);
                    }
                    bytes
                }
            };
            decode(&bytes, None, target, limit)
        }
        SourceKind::Memory(bytes) => decode(bytes, Some(bytes), target, limit),
        SourceKind::Rgba(rgba) => ready_rgba(rgba),
    }
}

/// Downloads `url`. Also says whether the response may be stored, which it
/// may not when it asks for `Cache-Control: no-store`.
#[cfg(not(target_arch = "wasm32"))]
fn download(url: &str, headers: &[(Box<str>, Box<str>)]) -> Result<(Vec<u8>, bool), Arc<str>> {
    use std::io::Read;

    let mut request = ureq::get(url).header("User-Agent", "aimer/0.1.0");
    for (name, value) in headers {
        request = request.header(&**name, &**value);
    }
    let mut response = match request.call() {
        Ok(response) => response,
        Err(ureq::Error::StatusCode(status)) => {
            return Err(Arc::from(format!("HTTP error {status} for {url}")));
        }
        Err(error) => return Err(Arc::from(format!("Network error for {url}: {error}"))),
    };
    if !response.status().is_success() {
        return Err(Arc::from(format!("HTTP error {} for {url}", response.status())));
    }
    let storable = !response
        .headers()
        .get_all("cache-control")
        .iter()
        .filter_map(|value| value.to_str().ok())
        .any(|value| value.to_ascii_lowercase().contains("no-store"));
    let mut bytes = Vec::new();
    response
        .body_mut()
        .as_reader()
        .take(MAX_DOWNLOAD_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| Arc::<str>::from(format!("Failed to download {url}: {error}")))?;
    if bytes.len() as u64 > MAX_DOWNLOAD_BYTES {
        return Err(Arc::from(format!(
            "{url} is larger than {MAX_DOWNLOAD_BYTES} bytes"
        )));
    }
    Ok((bytes, storable))
}

/// Starts loading `source` for the entry `key` in the browser.
#[cfg(target_arch = "wasm32")]
pub(crate) fn start(
    key: SlotKey,
    source: &ImageSource,
    target: Target,
    ctx: &BuildContext,
) -> Option<LoadResult> {
    if let SourceKind::Rgba(rgba) = source.kind() {
        return Some(ready_rgba(rgba));
    }
    let source = source.clone();
    let window = ctx.window().clone();
    wasm_bindgen_futures::spawn_local(async move {
        let result = web::load(&source, target).await;
        crate::cache::post(key, result);
        crate::cache::announce(key, &window);
    });
    None
}

#[cfg(target_arch = "wasm32")]
mod web {
    use std::sync::Arc;

    use wasm_bindgen::JsCast;
    use wasm_bindgen::prelude::*;

    use crate::cache::LoadResult;
    use crate::decode::{
        BROWSER_MAX_DIMENSION, Decoded, animation_bytes, image_mime_type, resource_from_rgba,
        upload_size,
    };
    use crate::source::{ImageSource, SourceKind, Target};

    fn js_error(context: &str, error: impl std::fmt::Debug) -> Arc<str> {
        Arc::from(format!("{context}: {error:?}"))
    }

    pub(super) async fn load(source: &ImageSource, target: Target) -> LoadResult {
        let bytes = match source.kind() {
            SourceKind::File(path) => fetch(&path.to_string_lossy(), &[]).await?,
            // Assets are served from the site root.
            SourceKind::Asset(key) if key.starts_with('/') => fetch(key, &[]).await?,
            SourceKind::Asset(key) => fetch(&format!("/{key}"), &[]).await?,
            SourceKind::Network(request) => fetch(&request.url, &request.headers).await?,
            SourceKind::Memory(bytes) => return decode(bytes, Some(bytes), target).await,
            SourceKind::Rgba(rgba) => return super::ready_rgba(rgba),
        };
        decode(&bytes, None, target).await
    }

    /// Fetches `url` with the browser's `fetch`, which also caches it.
    async fn fetch(url: &str, headers: &[(Box<str>, Box<str>)]) -> Result<Vec<u8>, Arc<str>> {
        let window = web_sys::window().ok_or_else(|| Arc::<str>::from("No window found"))?;
        let promise = if headers.is_empty() {
            window.fetch_with_str(url)
        } else {
            let js_headers =
                web_sys::Headers::new().map_err(|error| js_error("Headers", error))?;
            for (name, value) in headers {
                js_headers
                    .append(name, value)
                    .map_err(|error| js_error("Header", error))?;
            }
            let init = web_sys::RequestInit::new();
            init.set_method("GET");
            init.set_headers(&JsValue::from(js_headers));
            window.fetch_with_str_and_init(url, &init)
        };
        let response: web_sys::Response = wasm_bindgen_futures::JsFuture::from(promise)
            .await
            .map_err(|error| js_error("Fetch failed", error))?
            .dyn_into()
            .map_err(|error| js_error("Response cast failed", error))?;
        if !response.ok() {
            return Err(Arc::from(format!("HTTP error {} for {url}", response.status())));
        }
        let buffer = wasm_bindgen_futures::JsFuture::from(
            response
                .array_buffer()
                .map_err(|error| js_error("Body read failed", error))?,
        )
        .await
        .map_err(|error| js_error("Body read failed", error))?;
        Ok(js_sys::Uint8Array::new(&buffer).to_vec())
    }

    /// Decodes with the browser's native decoder via `createImageBitmap`,
    /// letting it scale to the target before the pixels are read back.
    // `web_sys_unstable_apis` changes the `getImageData` signature.
    #[allow(unexpected_cfgs)]
    async fn decode(bytes: &[u8], shared: Option<&Arc<[u8]>>, target: Target) -> LoadResult {
        let parts = js_sys::Array::new();
        parts.push(&js_sys::Uint8Array::from(bytes));
        let options = web_sys::BlobPropertyBag::new();
        options.set_type(image_mime_type(bytes));
        let blob = web_sys::Blob::new_with_u8_array_sequence_and_options(&parts, &options)
            .map_err(|error| js_error("Blob creation failed", error))?;
        let window = web_sys::window().ok_or_else(|| Arc::<str>::from("No window found"))?;
        let bitmap: web_sys::ImageBitmap = wasm_bindgen_futures::JsFuture::from(
            window
                .create_image_bitmap_with_blob(&blob)
                .map_err(|error| js_error("Image bitmap creation failed", error))?,
        )
        .await
        .map_err(|error| js_error("Image decode failed", error))?
        .dyn_into()
        .map_err(|error| js_error("Image bitmap cast failed", error))?;
        let (width, height) = (bitmap.width(), bitmap.height());
        let (upload_width, upload_height) =
            upload_size(width, height, target, BROWSER_MAX_DIMENSION);

        let bitmap = if (upload_width, upload_height) == (width, height) {
            bitmap
        } else {
            let options = web_sys::ImageBitmapOptions::new();
            options.set_resize_width(upload_width);
            options.set_resize_height(upload_height);
            options.set_resize_quality(web_sys::ResizeQuality::High);
            let resized: web_sys::ImageBitmap = wasm_bindgen_futures::JsFuture::from(
                window
                    .create_image_bitmap_with_image_bitmap_and_image_bitmap_options(
                        &bitmap, &options,
                    )
                    .map_err(|error| js_error("Image bitmap resize failed", error))?,
            )
            .await
            .map_err(|error| js_error("Image bitmap resize failed", error))?
            .dyn_into()
            .map_err(|error| js_error("Resized image bitmap cast failed", error))?;
            bitmap.close();
            resized
        };

        let canvas = web_sys::OffscreenCanvas::new(upload_width, upload_height)
            .map_err(|error| js_error("OffscreenCanvas creation failed", error))?;
        let context: web_sys::OffscreenCanvasRenderingContext2d = canvas
            .get_context("2d")
            .map_err(|error| js_error("get_context failed", error))?
            .ok_or_else(|| Arc::<str>::from("No 2d context"))?
            .dyn_into()
            .map_err(|error| js_error("Context cast failed", error))?;
        context
            .draw_image_with_image_bitmap(&bitmap, 0.0, 0.0)
            .map_err(|error| js_error("drawImage failed", error))?;
        #[cfg(web_sys_unstable_apis)]
        let image_data = context
            .get_image_data(0, 0, upload_width as i32, upload_height as i32)
            .map_err(|error| js_error("getImageData failed", error))?;
        #[cfg(not(web_sys_unstable_apis))]
        let image_data = context
            .get_image_data(0.0, 0.0, f64::from(upload_width), f64::from(upload_height))
            .map_err(|error| js_error("getImageData failed", error))?;
        let rgba = image_data.data().to_vec();
        bitmap.close();

        let resource = resource_from_rgba(rgba, upload_width, upload_height, width, height)
            .ok_or_else(|| Arc::<str>::from("Decoded image has no pixels"))?;
        Ok(Decoded {
            resource,
            animation: animation_bytes(bytes, shared),
        })
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    use super::*;

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            width,
            height,
            image::Rgba([255, 0, 0, 255]),
        ))
        .write_to(&mut bytes, image::ImageFormat::Png)
        .expect("a PNG encodes");
        bytes.into_inner()
    }

    /// Serves `body` once with `extra` headers and returns the raw request.
    fn serve_once(body: Vec<u8>, extra: &'static str) -> (String, std::thread::JoinHandle<Vec<u8>>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a local port");
        let address = listener.local_addr().expect("an address");
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("a connection");
            let mut request = [0_u8; 4096];
            let length = stream.read(&mut request).expect("a request");
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n{extra}Connection: close\r\n\r\n",
                body.len()
            )
            .expect("headers are written");
            stream.write_all(&body).expect("the body is written");
            request[..length].to_vec()
        });
        (format!("http://{address}/image.png"), server)
    }

    #[test]
    fn a_file_is_read_and_decoded_for_its_target() {
        let dir = std::env::temp_dir().join(format!("aimer-image-load-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a temp dir");
        let path = dir.join("photo.png");
        std::fs::write(&path, png(400, 200)).expect("the file is written");

        let decoded = load_blocking(
            &ImageSource::file(&path),
            Target {
                width: 48,
                height: 48,
            },
            u32::MAX,
        )
        .expect("the file decodes");
        // Covering 48x48 needs a 96x48 image.
        assert_eq!(
            (decoded.resource.width(), decoded.resource.height()),
            (96, 48)
        );
        assert_eq!(decoded.resource.intrinsic_width(), 400);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_missing_file_fails_with_its_path() {
        let error = load_blocking(
            &ImageSource::file("/definitely/not/here.png"),
            Target::UNBOUNDED,
            u32::MAX,
        )
        .expect_err("a missing file fails");
        assert!(error.contains("/definitely/not/here.png"));
    }

    #[test]
    fn undecodable_memory_fails() {
        let result = load_blocking(
            &ImageSource::memory(vec![1_u8, 2, 3]),
            Target::UNBOUNDED,
            u32::MAX,
        );
        assert!(result.is_err());
    }

    #[test]
    fn a_memory_gif_keeps_its_own_buffer_for_playback() {
        let mut bytes = Vec::new();
        {
            let mut encoder = image::codecs::gif::GifEncoder::new(&mut bytes);
            encoder
                .encode_frame(image::Frame::new(image::RgbaImage::from_pixel(
                    2,
                    2,
                    image::Rgba([1, 2, 3, 255]),
                )))
                .expect("a frame encodes");
        }
        let shared: Arc<[u8]> = Arc::from(bytes);
        let decoded = load_blocking(
            &ImageSource::memory(shared.clone()),
            Target::UNBOUNDED,
            u32::MAX,
        )
        .expect("the GIF decodes");
        assert!(Arc::ptr_eq(
            decoded.animation.as_ref().expect("a GIF is playable"),
            &shared
        ));
    }

    #[test]
    fn network_requests_forward_their_headers() {
        let (url, server) = serve_once(png(1, 1), "");
        let (bytes, storable) =
            download(&url, &[("X-Aimer-Test".into(), "venus".into())]).expect("the download works");
        let request = server.join().expect("the server ends");
        assert_eq!(bytes, png(1, 1));
        assert!(storable);
        assert!(
            request
                .windows(b"X-Aimer-Test: venus".len())
                .any(|window| window.eq_ignore_ascii_case(b"X-Aimer-Test: venus"))
        );
    }

    #[test]
    fn a_no_store_response_is_not_storable() {
        let (url, server) = serve_once(png(1, 1), "Cache-Control: private, no-store\r\n");
        let (_, storable) = download(&url, &[]).expect("the download works");
        server.join().expect("the server ends");
        assert!(!storable);
    }

    #[test]
    fn a_venus_less_thread_fails_at_once_without_starting_work() {
        aimer_venus::Venus::uninstall();
        let ctx = crate::test_support::context();
        let result = start(
            aimer_alloc::SlotMap::new().insert(()),
            &ImageSource::network("http://127.0.0.1:9/no-venus.png"),
            Target::UNBOUNDED,
            &ctx,
        );
        assert!(matches!(result, Some(Err(error)) if error.contains("Venus runtime is unavailable")));
    }
}
