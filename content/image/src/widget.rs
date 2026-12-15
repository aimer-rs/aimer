//! The [`Image`] widget builder.

use aimer_widget::CreatedAt;
use std::path::Path;
use std::sync::Arc;

use aimer_attribute::Dimension;
use aimer_attribute::size::Size;
use aimer_style::BoxFit;
use aimer_widget::base::BuildContext;
use aimer_widget::{AnyElement, AnyWidget, Element, Widget};

use crate::built::{BuiltImage, Builder, ImageState};
use crate::element::ImageElement;
use crate::gif::{GifController, GifLoops, GifOptions, GifSlot};
use crate::image_core::ImageCore;
use crate::source::{DecodeSize, ImageSource};

/// The state of an [`Image`] builder that has no source yet.
///
/// An `Image<RequiredSource>` is not a widget; give it a source with
/// [`Image::source`], or start from [`Image::file`], [`Image::asset`],
/// [`Image::network`] or [`Image::memory`].
#[derive(Clone, Copy, Debug, Default)]
pub struct RequiredSource;

/// Shows an image from a file, a bundled asset, the network, or memory.
///
/// Images load and decode off the frame and are shared through the thread's
/// [`ImageCache`](crate::ImageCache): every widget showing the same source
/// shows one decoded copy, and an image shown again later is usually still
/// cached. Until it is ready the [`loading`](Image::loading) widget is shown,
/// or nothing. If it cannot be read or decoded the [`error`](Image::error)
/// widget is shown, or a magenta-and-black checkerboard.
///
/// By default an image is decoded no larger than its box needs, see
/// [`Image::decode_size`]. Its layout size and [`fit`](Image::fit) always use
/// the image's own proportions.
///
/// A GIF plays as an animation; see [`Image::gif_controller`] and
/// [`Image::gif_loops`].
///
/// To choose what is shown in each phase — a skeleton while loading, the
/// picture inside a frame once ready, a message on failure — use
/// [`Image::builder`].
///
/// # Examples
///
/// ```
/// use aimer_image::Image;
/// use aimer_style::BoxFit;
///
/// let photo = Image::file("photos/beach.jpg")
///     .width(320.0)
///     .height(180.0)
///     .fit(BoxFit::Cover);
///
/// let avatar = Image::network("https://example.com/avatar.png")
///     .header("Authorization", "Bearer token")
///     .width(48.0)
///     .height(48.0);
///
/// let logo = Image::asset("assets/logo.png").fit(BoxFit::Contain);
/// # let _ = (photo, avatar, logo);
/// ```
pub struct Image<S = RequiredSource> {
    source: S,
    width: Dimension,
    height: Dimension,
    fit: BoxFit,
    scale: f32,
    decode_size: DecodeSize,
    loading: Option<AnyWidget>,
    error: Option<AnyWidget>,
    builder: Option<Builder>,
    animation: GifOptions,
    /// Where this widget was created, for an inspector.
    created_at: CreatedAt,
}

impl Default for Image {
    #[inline]
    #[track_caller]
    fn default() -> Self {
        Self::new()
    }
}

impl Image {
    /// Creates an image builder without a source.
    ///
    /// Width and height default to [`Dimension::Auto`], [`BoxFit::None`] is
    /// used, the drawing scale is `1.0` and the decode size is
    /// [`DecodeSize::Auto`]. Finish it with [`Image::source`].
    #[inline]
    #[track_caller]
    pub fn new() -> Self {
        Self {
            created_at: CreatedAt::here(),
            source: RequiredSource,
            width: Dimension::default(),
            height: Dimension::default(),
            fit: BoxFit::default(),
            scale: 1.0,
            decode_size: DecodeSize::Auto,
            loading: None,
            error: None,
            builder: None,
            animation: GifOptions::new(),
        }
    }

    /// Sets where the image comes from and completes this builder.
    #[inline]
    pub fn source(self, source: impl Into<ImageSource>) -> Image<ImageSource> {
        Image {
            created_at: self.created_at,
            source: source.into(),
            width: self.width,
            height: self.height,
            fit: self.fit,
            scale: self.scale,
            decode_size: self.decode_size,
            loading: self.loading,
            error: self.error,
            builder: self.builder,
            animation: self.animation,
        }
    }

    /// An image read from a file; see [`ImageSource::file`].
    #[inline]
    #[track_caller]
    pub fn file(path: impl AsRef<Path>) -> Image<ImageSource> {
        Self::new().source(ImageSource::file(path))
    }

    /// An image bundled with the app; see [`ImageSource::asset`].
    ///
    /// Takes the `aimer.toml` path or a [`BundleImage`](aimer_assets::BundleImage)
    /// constant from `declare_assets!`.
    #[inline]
    #[track_caller]
    pub fn asset(key: impl AsRef<str>) -> Image<ImageSource> {
        Self::new().source(ImageSource::asset(key))
    }

    /// An image downloaded from `url`; see [`ImageSource::network`].
    #[inline]
    #[track_caller]
    pub fn network(url: impl AsRef<str>) -> Image<ImageSource> {
        Self::new().source(ImageSource::network(url))
    }

    /// An encoded image held in memory; see [`ImageSource::memory`].
    #[inline]
    #[track_caller]
    pub fn memory(bytes: impl Into<Arc<[u8]>>) -> Image<ImageSource> {
        Self::new().source(ImageSource::memory(bytes))
    }
}

impl<S> Image<S> {
    /// Sets the width of the widget's layout box.
    ///
    /// The default is [`Dimension::Auto`].
    #[inline]
    pub fn width(mut self, width: impl Into<Dimension>) -> Self {
        self.width = width.into();
        self
    }

    /// Sets the height of the widget's layout box.
    ///
    /// The default is [`Dimension::Auto`].
    #[inline]
    pub fn height(mut self, height: impl Into<Dimension>) -> Self {
        self.height = height.into();
        self
    }

    /// Sets how the image is fitted into its layout box.
    ///
    /// The default is [`BoxFit::None`]. Every mode except [`BoxFit::Fill`]
    /// preserves the image's aspect ratio; `Fill` stretches it to the box.
    #[inline]
    pub fn fit(mut self, fit: BoxFit) -> Self {
        self.fit = fit;
        self
    }

    /// Multiplies the final painted image size around the center of its layout
    /// box.
    ///
    /// This does not change the widget's layout size. The default is `1.0`;
    /// a value that is not finite or is negative paints nothing.
    #[inline]
    pub fn scale(mut self, scale: impl Into<f32>) -> Self {
        self.scale = scale.into();
        self
    }

    /// Sets how many pixels the image is decoded to.
    ///
    /// The default, [`DecodeSize::Auto`], decodes no larger than the box the
    /// image is drawn in; use [`DecodeSize::Original`] for an image that is
    /// zoomed or otherwise drawn larger than its box.
    #[inline]
    pub fn decode_size(mut self, decode_size: DecodeSize) -> Self {
        self.decode_size = decode_size;
        self
    }

    /// Sets the widget shown until the image is ready. By default nothing is
    /// shown.
    #[inline]
    pub fn loading(mut self, widget: impl Widget + 'static) -> Self {
        self.loading = Some(widget.notype());
        self
    }

    /// Sets the widget shown when the image cannot be read or decoded. By
    /// default a magenta-and-black checkerboard is drawn.
    #[inline]
    pub fn error(mut self, widget: impl Widget + 'static) -> Self {
        self.error = Some(widget.notype());
        self
    }

    /// Builds what the image shows from its [`ImageState`]: whether it is
    /// loading, ready or failed, why it failed, and the picture itself.
    ///
    /// The builder runs when the image is built and again each time the phase
    /// changes — not every frame. An image already in the cache is
    /// [`Ready`](crate::ImagePhase::Ready) on its first build, so a cached
    /// image never shows its loading widget. Width and height still size the
    /// box; what the builder returns is laid out inside it. Place
    /// [`ImageState::image`] at most once.
    ///
    /// A builder replaces [`loading`](Image::loading) and
    /// [`error`](Image::error), which then have no effect. Those two remain
    /// the cheaper choice when the placeholders do not depend on the state.
    ///
    /// # Examples
    ///
    /// ```
    /// use aimer_container::ZeroSizedBox;
    /// use aimer_image::{Image, ImagePhase};
    /// use aimer_widget::Widget;
    ///
    /// let avatar = Image::network("https://example.com/avatar.png")
    ///     .width(48.0)
    ///     .height(48.0)
    ///     .builder(|state| match state.phase() {
    ///         // A real app would show a skeleton here.
    ///         ImagePhase::Loading | ImagePhase::Failed => ZeroSizedBox.boxed(),
    ///         ImagePhase::Ready => state.image().boxed(),
    ///     });
    /// # let _ = avatar;
    /// ```
    #[inline]
    pub fn builder<F, W>(mut self, build: F) -> Self
    where
        F: for<'a> Fn(ImageState<'a>) -> W + 'static,
        W: Widget + 'static,
    {
        self.builder = Some(std::rc::Rc::new(move |state| build(state).boxed()));
        self
    }

    /// Attaches a controller that plays, pauses and seeks the image when it is
    /// an animated GIF. It has no effect on other images.
    #[inline]
    pub fn gif_controller(mut self, controller: GifController) -> Self {
        self.animation = self.animation.controller(controller);
        self
    }

    /// Sets how many times an animated GIF plays. The default follows the
    /// loop count stored in the file.
    #[inline]
    pub fn gif_loops(mut self, loops: GifLoops) -> Self {
        self.animation = self.animation.loops(loops);
        self
    }
}

impl Image<ImageSource> {
    /// Adds a request header to a network image; see
    /// [`ImageSource::with_header`]. Has no effect on other sources.
    #[inline]
    pub fn header(mut self, name: impl AsRef<str>, value: impl AsRef<str>) -> Self {
        self.source = self.source.with_header(name, value);
        self
    }

    /// The source this image shows.
    #[inline]
    pub fn image_source(&self) -> &ImageSource {
        &self.source
    }
}

impl Image<ImageSource> {
    /// The builder form of this image, if it has a builder.
    #[cfg(test)]
    pub(crate) fn into_built(mut self) -> Option<BuiltImage> {
        let builder = self.builder.take()?;
        Some(self.built(builder))
    }

    fn built(self, builder: Builder) -> BuiltImage {
        let core = ImageCore::new(
            self.source,
            self.fit,
            self.scale,
            self.decode_size,
            GifSlot::new(self.animation),
        );
        BuiltImage::new(core, self.width, self.height, builder)
    }
}

impl Widget for Image<ImageSource> {
    fn to_element(mut self, ctx: &BuildContext) -> AnyElement {
        let created_at = self.created_at;
        if let Some(builder) = self.builder.take() {
            return self.built(builder).to_element(ctx).created_at(created_at);
        }
        let this = self;
        ImageElement::new(
            this.source,
            Size::new(this.width, this.height),
            this.fit,
            this.scale,
            this.decode_size,
            GifSlot::new(this.animation),
        )
        .with_fallbacks(
            this.loading.map(|widget| widget.to_element(ctx)),
            this.error.map(|widget| widget.to_element(ctx)),
        )
        .boxed()
        .created_at(created_at)
    }

    fn name(&self) -> &'static str {
        "Image"
    }
}
