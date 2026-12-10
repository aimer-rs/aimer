//! [`Image::builder`](crate::Image::builder): an image whose look follows its
//! loading phase.
//!
//! Three elements share one [`ImageCore`]:
//!
//! * a stateful element owns it and calls the builder, once per phase;
//! * a pass-through [`DriverElement`] around the builder's output keeps the
//!   core current every frame and asks for that rebuild when the phase moves;
//! * the retained [`PictureElement`] the builder places paints the pixels and
//!   plays a GIF.
//!
//! The picture is a retained child, so a rebuild — a phase change, or a parent
//! rebuilding the same image — never creates it again.

use std::cell::Cell;
use std::rc::Rc;

use aimer_attribute::Dimension;
use aimer_attribute::size::Size;
use aimer_canvas::Canvas;
use aimer_container::Container;
use aimer_decoration::Decoration;
use aimer_widget::base::{BuildContext, ResolvedSize, Vec2d};
use aimer_widget::{
    AnyElement, AnyWidget, ChildBuilder, Drawable, Element, EventElement, EventTreeRole,
    LayoutCache, LayoutElement, Rebuildable, State, StateUpdater, StateView, StatefulElement,
    VisitorElement, Widget,
};

use crate::image_core::{ImageCore, Phase};

/// The name the picture element reports.
pub(crate) const PICTURE_NAME: &str = "ImagePicture";

/// Where an image is in its life, as an [`Image::builder`](crate::Image::builder)
/// sees it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ImagePhase {
    /// The image is being read or decoded; there are no pixels yet.
    Loading,
    /// The pixels are ready. A larger decode may still be loading for a box
    /// that grew; the smaller one is shown meanwhile and the phase stays
    /// `Ready`.
    Ready,
    /// The image could not be read or decoded; see [`ImageState::error`].
    Failed,
}

/// What an [`Image::builder`](crate::Image::builder) closure is given.
pub struct ImageState<'a> {
    phase: ImagePhase,
    error: Option<&'a str>,
    picture: &'a ChildBuilder,
}

impl ImageState<'_> {
    /// Where the image is: loading, ready or failed.
    #[inline]
    pub fn phase(&self) -> ImagePhase {
        self.phase
    }

    /// Why the image failed, while the phase is [`ImagePhase::Failed`].
    #[inline]
    pub fn error(&self) -> Option<&str> {
        self.error
    }

    /// The image itself, painted the way the [`Image`](crate::Image) is
    /// configured, filling the box it is placed in.
    ///
    /// It is one retained element: place it at most once in what the builder
    /// returns. It paints nothing until the phase is [`ImagePhase::Ready`],
    /// and a checkerboard if the image failed.
    #[inline]
    pub fn image(&self) -> ChildBuilder {
        self.picture.clone()
    }
}

/// The closure given to [`Image::builder`](crate::Image::builder).
pub(crate) type Builder = Rc<dyn for<'a> Fn(ImageState<'a>) -> AnyWidget>;

/// Lets the driver ask the stateful element for a rebuild.
#[derive(Default)]
struct Link {
    updater: Cell<Option<StateUpdater<BuiltImageState>>>,
    /// Whether the cache will say when the load settles.
    listening: Cell<bool>,
}

impl crate::cache::Listener for Link {
    /// Rebuilds from the task that finished the load, which lets the frame that
    /// applies it be a scoped one.
    fn settled(&self) {
        self.listening.set(false);
        if let Some(updater) = self.updater.get() {
            updater.set_state(|_| {});
        }
    }
}

/// An image with a builder, as the stateful element receives it.
pub(crate) struct BuiltImage {
    core: Rc<ImageCore>,
    width: Dimension,
    height: Dimension,
    builder: Builder,
}

impl BuiltImage {
    pub(crate) fn new(core: ImageCore, width: Dimension, height: Dimension, builder: Builder) -> Self {
        Self {
            core: Rc::new(core),
            width,
            height,
            builder,
        }
    }

    #[cfg(test)]
    pub(crate) fn from_image(
        image: crate::Image<crate::ImageSource>,
        _ctx: &BuildContext,
    ) -> Self {
        image.into_built().expect("the test image has a builder")
    }
}

impl Widget for BuiltImage {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        StatefulElement::new_with_name::<Self, BuiltImageState>(self, ctx, "Image", None)
            .0
            .boxed()
    }

    fn name(&self) -> &'static str {
        "Image"
    }
}

pub(crate) struct BuiltImageState {
    pub(crate) core: Rc<ImageCore>,
    picture: ChildBuilder,
    width: Dimension,
    height: Dimension,
    builder: Builder,
    link: Rc<Link>,
}

impl State<BuiltImage> for BuiltImageState {
    fn create(widget: BuiltImage) -> Self {
        let picture = ChildBuilder::from_widget(Picture {
            core: widget.core.clone(),
        });
        Self {
            core: widget.core,
            picture,
            width: widget.width,
            height: widget.height,
            builder: widget.builder,
            link: Rc::new(Link::default()),
        }
    }

    /// A parent rebuilt the image. The same image keeps what it loaded and
    /// its picture; another one starts over with the new core.
    fn adopt_config_from(&mut self, new: Self) {
        if !self.core.same_image(&new.core) {
            self.core = new.core;
            self.picture = new.picture;
        }
        self.width = new.width;
        self.height = new.height;
        self.builder = new.builder;
    }

    fn build(this: StateView<Self>, ctx: &BuildContext) -> impl Widget {
        this.link.updater.set(Some(this.updater()));
        // Cached pixels are shown on the first build instead of a loading
        // widget that would be replaced a frame later.
        this.core.prime(ctx);
        let phase = public_phase(this.core.phase.get());
        // The load's task rebuilds this state; keep that rebuild scoped.
        this.updater().expect_task_rebuild(phase == ImagePhase::Loading);
        let error = this.core.error.borrow().clone();
        let content = (this.builder)(ImageState {
            phase,
            error: error.as_deref().filter(|_| phase == ImagePhase::Failed),
            picture: &this.picture,
        });
        Driver {
            core: this.core.clone(),
            link: this.link.clone(),
            built_for: phase,
            child: Container::new()
                .decoration(Unclipped)
                .width(this.width)
                .height(this.height)
                .child(content),
        }
    }
}

/// The decoration of the box the builder's output is laid out in: none.
///
/// A container clips its child to whatever its decoration asks, and the
/// renderer keeps the corner radii of the innermost clip only. The default
/// decoration clips square, which would square off a rounded container
/// around the image — a round avatar — so this box must not clip at all.
struct Unclipped;

impl Decoration for Unclipped {
    #[inline]
    fn paint(&self, _canvas: &Canvas, _origin: Vec2d, _size: ResolvedSize, _scale: f32) {}
}

#[inline]
fn public_phase(phase: Phase) -> ImagePhase {
    match phase {
        Phase::Unrequested | Phase::Loading => ImagePhase::Loading,
        Phase::Ready => ImagePhase::Ready,
        Phase::Failed => ImagePhase::Failed,
    }
}

/// Keeps the core current and wraps the builder's output.
struct Driver<W> {
    core: Rc<ImageCore>,
    link: Rc<Link>,
    built_for: ImagePhase,
    child: W,
}

impl<W: Widget> Widget for Driver<W> {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        DriverElement {
            core: self.core,
            link: self.link,
            built_for: self.built_for,
            requested: Cell::new(false),
            child: self.child.to_element(ctx),
        }
        .boxed()
    }

    fn name(&self) -> &'static str {
        "ImageDriver"
    }
}

/// A pass-through element: layout, paint and events are its child's. Each
/// update brings the shared core up to date for the child's box, and once
/// the phase differs from the one the builder was asked about, asks for one
/// rebuild.
struct DriverElement {
    core: Rc<ImageCore>,
    link: Rc<Link>,
    built_for: ImagePhase,
    /// Whether the rebuild was asked for; the next build replaces this element.
    requested: Cell<bool>,
    child: AnyElement,
}

impl Rebuildable for DriverElement {}

impl EventElement for DriverElement {
    fn event_tree_role(&self) -> EventTreeRole {
        EventTreeRole::Transparent
    }
}

impl Drawable for DriverElement {
    fn update(&self, ctx: &BuildContext) {
        self.core
            .refresh(ctx, true, &|| self.child.computed_size(ctx));
        if self.built_for == ImagePhase::Loading && !self.link.listening.get() {
            let link: Rc<dyn crate::cache::Listener> = self.link.clone();
            self.link.listening.set(self.core.listen(Rc::downgrade(&link)));
        }
        if !self.requested.get()
            && public_phase(self.core.phase.get()) != self.built_for
            && let Some(updater) = self.link.updater.get()
        {
            self.requested.set(true);
            updater.set_state(|_| {});
        }
        self.child.update(ctx);
    }

    #[inline]
    fn paints_nothing(&self) -> bool {
        true
    }

    fn can_paint(&self, _ctx: &BuildContext) -> bool {
        true
    }

    fn paint(&self, _ctx: &BuildContext) {}

    fn sync_paint_geometry(&self, ctx: &BuildContext) {
        self.child.forward_paint_geometry(ctx);
    }
}

impl LayoutElement for DriverElement {
    fn size(&self) -> Option<Size> {
        self.child.size()
    }

    fn computed_size(&self, ctx: &BuildContext) -> ResolvedSize {
        self.child.computed_size(ctx)
    }

    fn content_size(&self, ctx: &BuildContext) -> ResolvedSize {
        self.child.content_size(ctx)
    }

    fn layer(&self) -> u32 {
        self.child.layer()
    }

    #[inline]
    fn is_absent(&self) -> bool {
        self.child.is_absent()
    }

    fn flex(&self) -> Option<f32> {
        self.child.flex()
    }

    fn get_size_from_child(&self) -> Option<Size> {
        self.child.get_size_from_child()
    }
}

impl VisitorElement for DriverElement {
    fn visit_children<'a>(&'a self, visitor: &mut dyn FnMut(&'a dyn Element)) {
        visitor(self.child.as_ref());
    }

    fn event_children<'a>(&'a self, visitor: &mut dyn FnMut(&'a dyn Element)) {
        visitor(self.child.as_ref());
    }
}

impl Element for DriverElement {
    fn name(&self) -> &'static str {
        "ImageDriver"
    }
}

/// The pixels of a built image; see [`ImageState::image`].
struct Picture {
    core: Rc<ImageCore>,
}

impl Widget for Picture {
    fn to_element(self, _ctx: &BuildContext) -> AnyElement {
        PictureElement {
            core: self.core,
            layout: LayoutCache::new(),
            painted: Cell::new(u32::MAX),
        }
        .boxed()
    }

    fn name(&self) -> &'static str {
        PICTURE_NAME
    }
}

/// Paints the shared core into whatever box it is given. It fills that box,
/// as an [`Image`](crate::Image) with no size does.
struct PictureElement {
    core: Rc<ImageCore>,
    layout: LayoutCache,
    /// The core revision last recorded; `u32::MAX` before the first paint.
    painted: Cell<u32>,
}

impl Rebuildable for PictureElement {}

impl EventElement for PictureElement {}

impl VisitorElement for PictureElement {}

impl Element for PictureElement {
    fn name(&self) -> &'static str {
        PICTURE_NAME
    }
}

impl LayoutElement for PictureElement {
    fn computed_size(&self, ctx: &BuildContext) -> ResolvedSize {
        let scale_bits = ctx.scale.to_bits();
        if let Some(cached) = self.layout.get_computed(ctx.box_constraint, scale_bits) {
            return cached;
        }
        let result = Size::new(Dimension::Auto, Dimension::Auto).resolve(&ctx.parent_size, ctx.scale);
        self.layout
            .set_computed(ctx.box_constraint, scale_bits, result);
        result
    }

    fn content_size(&self, ctx: &BuildContext) -> ResolvedSize {
        Size::new(Dimension::Auto, Dimension::Auto).resolve(&ctx.parent_size, ctx.scale)
    }

    fn invalidate_layout(&self) {
        self.layout.invalidate();
    }
}

impl Drawable for PictureElement {
    /// The driver above keeps the core current; nothing is left to do here.
    fn update(&self, _ctx: &BuildContext) {}

    #[inline]
    fn can_paint(&self, _ctx: &BuildContext) -> bool {
        true
    }

    /// Plays a GIF here rather than in the driver: an animation frame
    /// revisits only the element that asked for it.
    fn sync_paint_state(&self, ctx: &BuildContext) -> bool {
        self.sync_paint_geometry(ctx);
        self.core.sync_animation(ctx);
        true
    }

    #[inline]
    fn paint_needs_recording(&self, _ctx: &BuildContext) -> bool {
        self.painted.get() != self.core.revision.get()
    }

    fn paint_outsets(&self, ctx: &BuildContext) -> Option<[f32; 4]> {
        self.core.paint_outsets(ctx, self.computed_size(ctx))
    }

    fn paint(&self, ctx: &BuildContext) {
        self.painted.set(self.core.revision.get());
        self.core.paint(ctx, self.computed_size(ctx), true);
    }
}

#[cfg(test)]
#[path = "built_tests.rs"]
mod tests;
