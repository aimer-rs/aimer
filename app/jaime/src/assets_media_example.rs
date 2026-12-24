//! Jaime's image cache and optional-media fallback example.
//!
//! W17 owns central showcase registration and workspace dependency wiring. The
//! page remains a deterministic capability/fallback example on native and web
//! targets.

use aimer::image::{Image, ImageCache, ImageSource};
use aimer::style::BoxFit;
use aimer::text::Text;
use aimer::{
    AnyElement, BuildContext, Column, Container, Icon, IconContext, IconDirection, IconSource,
    IconTheme, IconTint, Widget,
};

use aimer::media::{
    CapabilitySet, MediaElement as ModelMediaElement, MediaId as ModelMediaId,
    MediaSource as ModelMediaSource,
};

/// The bundled picture the page precaches and shows.
const PICTURE: &str = "assets/my_image.png";

/// A small public snapshot used by the example test without requiring a renderer.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AssetsMediaSnapshot {
    cache_entries: usize,
    cache_budget_bytes: usize,
    icon_size: u32,
    media_is_unsupported: bool,
}

impl AssetsMediaSnapshot {
    /// Returns how many images the thread's image cache holds.
    pub const fn cache_entries(&self) -> usize {
        self.cache_entries
    }

    /// Returns the image cache's byte budget for idle images.
    pub const fn cache_budget_bytes(&self) -> usize {
        self.cache_budget_bytes
    }

    /// Returns the resolved icon size rounded to a logical pixel.
    pub const fn icon_size(&self) -> u32 {
        self.icon_size
    }

    /// Returns whether the optional media fallback is explicit.
    pub const fn media_is_unsupported(&self) -> bool {
        self.media_is_unsupported
    }
}

/// A deterministic assets/media showcase page.
pub struct AssetsMediaExample {
    icon: Icon,
    media: ModelMediaElement,
}

impl AssetsMediaExample {
    /// Creates an image cache, icon, and unsupported-media demonstration.
    pub fn new() -> Self {
        let icon = Icon::new(IconSource::glyph("Symbols", '✓'))
            .size(24.0)
            .expect("the example icon size is finite")
            .tint(IconTint::rgba(0, 0, 0, 255));

        let mut media = ModelMediaElement::video(
            ModelMediaId::new(13),
            ModelMediaSource::url("https://cdn.example.test/video.mp4"),
            CapabilitySet::new(),
        )
        .expect("the example media source is non-empty");
        let _ = media.load();

        Self { icon, media }
    }

    /// Builds the model-only state asserted by the integration test.
    pub fn snapshot(&self) -> AssetsMediaSnapshot {
        let stats = ImageCache::stats();
        let icon = self
            .icon
            .resolve(IconContext::new(IconTheme::Dark, IconDirection::Ltr, false));
        AssetsMediaSnapshot {
            cache_entries: stats.entries,
            cache_budget_bytes: ImageCache::budget().bytes,
            icon_size: icon.size().round() as u32,
            media_is_unsupported: matches!(
                self.media.state(),
                aimer::media::MediaState::Unsupported { .. }
            ),
        }
    }
}

impl Default for AssetsMediaExample {
    fn default() -> Self {
        Self::new()
    }
}

impl Widget for AssetsMediaExample {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        // Starts decoding before the picture below asks for it; both share
        // the one cache entry.
        ImageCache::precache(ctx, ImageSource::asset(PICTURE));
        let snapshot = self.snapshot();
        let icon = self
            .icon
            .resolve(IconContext::new(IconTheme::Dark, IconDirection::Ltr, false));
        Container::new()
            .child(
                Column::new().children([
                    Text::new("Assets and optional media")
                        .wrapped()
                        .boxed(),
                    Text::new(format!(
                        "Image cache: {} entries, {} MiB budget for idle images",
                        snapshot.cache_entries(),
                        snapshot.cache_budget_bytes() / (1024 * 1024)
                    ))
                    .wrapped()
                    .boxed(),
                    Image::asset(PICTURE)
                        .height(120.0)
                        .fit(BoxFit::Contain)
                        .boxed(),
                    Text::new(format!(
                        "Icon: glyph at {}px, tint={:?}",
                        icon.size(),
                        icon.tint()
                            .map(IconTint::channels)
                    ))
                    .wrapped()
                    .boxed(),
                    Text::new(format!(
                        "Optional video capability: {}",
                        if snapshot.media_is_unsupported() {
                            "unsupported on this adapter"
                        } else {
                            "available"
                        }
                    ))
                    .wrapped()
                    .boxed(),
                ]),
            )
            .to_element(ctx)
    }

    fn name(&self) -> &'static str {
        "AssetsMediaExample"
    }
}

/// Builds the assets/media showcase without starting an application.
pub fn assets_media_example() -> impl Widget {
    AssetsMediaExample::new()
}
