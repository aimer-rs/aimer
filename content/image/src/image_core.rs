//! What an image element keeps of its cache entry, and how it paints it.
//!
//! The plain [`ImageElement`](crate::element::ImageElement) holds one
//! [`ImageCore`] inline. An [`Image::builder`](crate::Image::builder) shares one
//! between the element that keeps it current and the picture its builder
//! places, which is why every field is a cell.

use std::cell::{Cell, RefCell};
use std::sync::Arc;

use aimer_alloc::SlotKey;
use aimer_canvas::Canvas;
use aimer_cupid::draw_cmd::{ImageResource, Rect};
use aimer_style::BoxFit;
use aimer_widget::base::{BuildContext, Color, Colors, ResolvedSize, Vec2d};
use aimer_widget::request_isolated_animation_frame;

use crate::cache::{self, Store, View};
use crate::gif::GifSlot;
use crate::source::{DecodeSize, ImageSource, SourceKind, Target};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ImagePaintGeometry {
    pub(crate) pos: Vec2d,
    pub(crate) size: ResolvedSize,
    pub(crate) use_cover: bool,
}

/// Where an image of `intrinsic` pixels is painted inside a `target` box,
/// both in device pixels. `scale_factor` grows it around the box center.
pub(crate) fn image_paint_geometry(
    target: ResolvedSize,
    intrinsic: Option<(u32, u32)>,
    fit: BoxFit,
    scale_factor: f32,
) -> Option<ImagePaintGeometry> {
    let (iw, ih) = intrinsic?;
    if iw == 0 || ih == 0 {
        return None;
    }

    let target_w = target.width.max(0.0);
    let target_h = target.height.max(0.0);
    let iw = iw as f32;
    let ih = ih as f32;
    let scale_x = target_w / iw;
    let scale_y = target_h / ih;
    let (final_w, final_h, use_cover) = match fit {
        BoxFit::Contain | BoxFit::ScaleDown | BoxFit::None => {
            let mut scale = scale_x.min(scale_y);
            if let BoxFit::ScaleDown = fit {
                scale = scale.min(1.0);
            }
            (iw * scale * scale_factor, ih * scale * scale_factor, false)
        }
        BoxFit::FitWidth => {
            let final_w = target_w * scale_factor;
            (final_w, final_w * (ih / iw), false)
        }
        BoxFit::FitHeight => {
            let final_h = target_h * scale_factor;
            (final_h * (iw / ih), final_h, false)
        }
        BoxFit::Cover => {
            let scale = scale_x.max(scale_y);
            (iw * scale * scale_factor, ih * scale * scale_factor, true)
        }
        BoxFit::Fill => {
            let scale = scale_x.min(scale_y);
            (iw * scale * scale_factor, ih * scale * scale_factor, false)
        }
    };

    Some(ImagePaintGeometry {
        pos: Vec2d {
            x: (target_w - final_w) * 0.5,
            y: (target_h - final_h) * 0.5,
        },
        size: ResolvedSize {
            width: final_w,
            height: final_h,
        },
        use_cover,
    })
}

/// What the element shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Phase {
    /// No entry is pinned yet: the element has not been laid out.
    Unrequested,
    Loading,
    Ready,
    Failed,
}

pub(crate) struct ImageCore {
    pub(crate) source: ImageSource,
    pub(crate) fit: BoxFit,
    pub(crate) scale: f32,
    pub(crate) decode_size: DecodeSize,
    /// The cache entry this core pins.
    pub(crate) slot: Cell<Option<SlotKey>>,
    /// What the pinned entry covers, and whether it is the full image: a
    /// box that grows past it asks for a more detailed decode.
    pub(crate) held: Cell<(Target, bool)>,
    pub(crate) phase: Cell<Phase>,
    /// The pixels painted. Kept while a more detailed decode loads, so a
    /// resize never flashes empty.
    pub(crate) shown: RefCell<Option<Arc<ImageResource>>>,
    /// Why the load failed, once it has.
    pub(crate) error: RefCell<Option<Arc<str>>>,
    pub(crate) animation_bytes: RefCell<Option<Arc<[u8]>>>,
    /// The cache epoch last looked at. Until it changes, a frame costs one
    /// atomic load.
    pub(crate) seen_epoch: Cell<u64>,
    /// Advances whenever what is painted changes: other pixels, another GIF
    /// frame or another phase. A painter records again when it differs from
    /// the revision it last painted.
    pub(crate) revision: Cell<u32>,
    pub(crate) animation: GifSlot,
}

impl ImageCore {
    pub(crate) fn new(
        source: ImageSource,
        fit: BoxFit,
        scale: f32,
        decode_size: DecodeSize,
        animation: GifSlot,
    ) -> Self {
        Self {
            source,
            fit,
            scale,
            decode_size,
            slot: Cell::new(None),
            held: Cell::new((Target::UNBOUNDED, false)),
            phase: Cell::new(Phase::Unrequested),
            shown: RefCell::new(None),
            error: RefCell::new(None),
            animation_bytes: RefCell::new(None),
            seen_epoch: Cell::new(0),
            revision: Cell::new(0),
            animation,
        }
    }

    /// Whether `other` would load and paint exactly what this one does.
    pub(crate) fn same_image(&self, other: &Self) -> bool {
        self.source == other.source
            && self.fit == other.fit
            && self.scale.to_bits() == other.scale.to_bits()
            && self.decode_size == other.decode_size
    }

    #[inline]
    fn changed(&self) {
        self.revision.set(self.revision.get().wrapping_add(1));
    }

    /// The size the image should be decoded to cover, in physical pixels.
    pub(crate) fn desired_target(&self, box_size: &dyn Fn() -> ResolvedSize) -> Target {
        match self.decode_size {
            DecodeSize::Original => Target::UNBOUNDED,
            DecodeSize::Max { width, height } => Target {
                width: width.max(1),
                height: height.max(1),
            },
            DecodeSize::Auto => {
                let size = box_size();
                // A magnified image shows more of its pixels.
                let magnify = if self.scale.is_finite() {
                    self.scale.max(1.0)
                } else {
                    1.0
                };
                Target::for_box(size.width * magnify, size.height * magnify)
            }
        }
    }

    /// Pins whatever the cache already holds for the source, without
    /// starting a load, so that a widget deciding what to show before layout
    /// sees cached pixels at once. Pixels handed over in memory are ready by
    /// definition and are taken in full.
    pub(crate) fn prime(&self, ctx: &BuildContext) {
        if let Some(key) = self.slot.get() {
            // A builder rebuilt because the load settled reads the outcome here,
            // before anything has been laid out. An evicted entry waits for the
            // update that knows the box to load it again.
            if cache::epoch() != self.seen_epoch.get()
                && Store::with(|store| !matches!(store.view(key), View::Unlinked))
            {
                self.observe(ctx, &|| ResolvedSize::default());
            }
            return;
        }
        let key = Store::with(|store| match self.source.kind() {
            SourceKind::Rgba(_) => Some(store.acquire(&self.source, Target::UNBOUNDED, ctx)),
            _ => store.acquire_settled(&self.source),
        });
        if let Some(key) = key {
            self.slot.set(Some(key));
            // A settled entry is linked, so no box size is needed to read it.
            self.observe(ctx, &|| ResolvedSize::default());
        }
    }

    /// Brings what is shown up to date. With `check_size`, also asks for a
    /// more detailed decode when the box has outgrown the pinned one.
    /// `box_size` is the box the image is painted in, in device pixels; it is
    /// asked only when a decode size has to be chosen.
    pub(crate) fn refresh(
        &self,
        ctx: &BuildContext,
        check_size: bool,
        box_size: &dyn Fn() -> ResolvedSize,
    ) {
        if self.slot.get().is_none() {
            self.acquire(self.desired_target(box_size), ctx, box_size);
            return;
        }
        if check_size {
            let (held, full) = self.held.get();
            if !full {
                let target = self.desired_target(box_size);
                if !held.covers(target) {
                    self.acquire(target, ctx, box_size);
                    return;
                }
            }
        }
        if cache::epoch() != self.seen_epoch.get() {
            self.observe(ctx, box_size);
        }
    }

    /// Pins an entry for `target`, letting go of the previous one.
    fn acquire(&self, target: Target, ctx: &BuildContext, box_size: &dyn Fn() -> ResolvedSize) {
        Store::with(|store| {
            let key = store.acquire(&self.source, target, ctx);
            if let Some(previous) = self.slot.replace(Some(key)) {
                store.release(previous);
            }
        });
        self.observe(ctx, box_size);
    }

    /// Reads the pinned entry.
    fn observe(&self, ctx: &BuildContext, box_size: &dyn Fn() -> ResolvedSize) {
        let Some(key) = self.slot.get() else {
            return;
        };
        // Read before the entry: a load finishing after this is seen next frame.
        self.seen_epoch.set(cache::epoch());
        let (view, detail) = Store::with(|store| (store.view(key), store.detail(key)));
        if let Some(detail) = detail {
            self.held.set(detail);
        }
        match view {
            View::Unlinked => {
                // Evicted on request: load it again, showing the old pixels
                // until the new ones arrive.
                Store::with(|store| {
                    if let Some(previous) = self.slot.take() {
                        store.release(previous);
                    }
                });
                self.acquire(self.desired_target(box_size), ctx, box_size);
            }
            View::Loading => {
                if self.shown.borrow().is_none() {
                    self.set_phase(Phase::Loading);
                }
            }
            View::Ready(decoded) => {
                let changed = !self
                    .shown
                    .borrow()
                    .as_ref()
                    .is_some_and(|shown| Arc::ptr_eq(shown, &decoded.resource));
                if changed {
                    *self.shown.borrow_mut() = Some(decoded.resource);
                    self.changed();
                }
                if decoded.animation.is_some() {
                    *self.animation_bytes.borrow_mut() = decoded.animation;
                }
                self.set_phase(Phase::Ready);
            }
            View::Failed(reason) => {
                if self.shown.borrow().is_none() {
                    *self.error.borrow_mut() = Some(reason);
                    self.set_phase(Phase::Failed);
                }
            }
        }
    }

    fn set_phase(&self, phase: Phase) {
        if self.phase.replace(phase) != phase {
            // The new revision re-records the paint, whose damage is the
            // image's own bounds.
            self.changed();
        }
    }

    /// Leaves the element being updated waiting for the load to settle, so
    /// that [`cache::announce`] revisits it alone. Call it from the element
    /// that paints the image, on each update.
    pub(crate) fn await_load(&self, ctx: &BuildContext) {
        if self.phase.get() == Phase::Loading
            && let Some(key) = self.slot.get()
        {
            aimer_widget::await_wake(ctx, cache::wake_key(key));
        }
    }

    /// Has `listener` told when the load of the pinned entry settles, if it is
    /// still loading. Returns whether it listens.
    pub(crate) fn listen(&self, listener: std::rc::Weak<dyn cache::Listener>) -> bool {
        match self.slot.get() {
            Some(key) if self.phase.get() == Phase::Loading => {
                Store::with(|store| store.listen(key, listener));
                true
            }
            _ => false,
        }
    }

    /// Advances a playing GIF once the still image has settled. The caller
    /// must be the element that paints it: the frames it asks for revisit
    /// only that element.
    pub(crate) fn sync_animation(&self, ctx: &BuildContext) {
        if self.phase.get() != Phase::Ready {
            return;
        }
        let tick = self
            .animation
            .sync(ctx, || self.animation_bytes.borrow_mut().take());
        if tick.changed {
            self.changed();
        }
        if tick.wants_frame {
            // A frame of the animation changes this element's own picture and
            // nothing else, so the next frame may revisit it alone.
            request_isolated_animation_frame(ctx);
        }
    }

    /// The pixels to paint and where in a `target` box, in device pixels.
    pub(crate) fn paint_geometry(
        &self,
        ctx: &BuildContext,
        target: ResolvedSize,
    ) -> Option<(Arc<ImageResource>, ImagePaintGeometry)> {
        let resource = self
            .animation
            .current_resource()
            .or_else(|| self.shown.borrow().clone())?;
        if !ctx.scale.is_finite() || ctx.scale <= 0.0 {
            return None;
        }
        if !target.width.is_finite()
            || !target.height.is_finite()
            || target.width < 0.0
            || target.height < 0.0
            || !self.scale.is_finite()
            || self.scale < 0.0
        {
            return None;
        }
        let geometry = if self.fit == BoxFit::Fill {
            let width = target.width * self.scale;
            let height = target.height * self.scale;
            ImagePaintGeometry {
                pos: Vec2d {
                    x: (target.width - width) * 0.5,
                    y: (target.height - height) * 0.5,
                },
                size: ResolvedSize { width, height },
                use_cover: false,
            }
        } else {
            image_paint_geometry(
                target,
                Some((resource.intrinsic_width(), resource.intrinsic_height())),
                self.fit,
                self.scale,
            )?
        };
        let finite = geometry.pos.x.is_finite()
            && geometry.pos.y.is_finite()
            && geometry.size.width.is_finite()
            && geometry.size.height.is_finite()
            && geometry.size.width >= 0.0
            && geometry.size.height >= 0.0;
        finite.then_some((resource, geometry))
    }

    /// How far the painted image reaches past a `target` box, in logical
    /// pixels, if it does.
    pub(crate) fn paint_outsets(&self, ctx: &BuildContext, target: ResolvedSize) -> Option<[f32; 4]> {
        let (_, geometry) = self.paint_geometry(ctx, target)?;
        if geometry.use_cover {
            return None;
        }
        let scale = ctx.scale;
        let outsets = [
            (-geometry.pos.x).max(0.0),
            (-geometry.pos.y).max(0.0),
            (geometry.pos.x + geometry.size.width - target.width).max(0.0),
            (geometry.pos.y + geometry.size.height - target.height).max(0.0),
        ]
        .map(|outset| outset / scale);
        outsets
            .iter()
            .any(|outset| *outset > 0.0)
            .then_some(outsets)
    }

    /// Records the image into a `target` box, in device pixels. A failed
    /// image is drawn as a checkerboard when `checkerboard` is set.
    pub(crate) fn paint(&self, ctx: &BuildContext, target: ResolvedSize, checkerboard: bool) {
        let canvas = Canvas::of(ctx);
        let scale = ctx.scale;
        if let Some((resource, geometry)) = self.paint_geometry(ctx, target) {
            if geometry.use_cover {
                canvas.push_clip(
                    Rect::new(0.0, 0.0, target.width / scale, target.height / scale),
                    [0.0; 4],
                );
            }
            let destination = Rect::new(
                geometry.pos.x / scale,
                geometry.pos.y / scale,
                geometry.size.width / scale,
                geometry.size.height / scale,
            );
            canvas.draw_image_with_resource(destination, resource);
            if geometry.use_cover {
                canvas.pop_clip();
            }
        } else if checkerboard
            && self.phase.get() == Phase::Failed
            && scale.is_finite()
            && scale > 0.0
        {
            paint_error_checkerboard(&canvas, target, scale);
        }
        canvas.finish();
    }
}

impl Drop for ImageCore {
    fn drop(&mut self) {
        if let Some(key) = self.slot.take() {
            Store::try_with(|store| store.release(key));
        }
    }
}

/// Records the magenta/black checkerboard shown for a failed image. `target`
/// is in device pixels, the list in logical.
fn paint_error_checkerboard(canvas: &Canvas, target: ResolvedSize, scale: f32) {
    let grid_size = 32.0;
    let rows = (target.height / grid_size).ceil() as i32;
    let cols = (target.width / grid_size).ceil() as i32;
    for row in 0..rows {
        for col in 0..cols {
            let color = if (row + col) % 2 == 0 {
                Color::Basic(Colors::Magenta)
            } else {
                Color::Basic(Colors::Black)
            };
            let x = col as f32 * grid_size;
            let y = row as f32 * grid_size;
            let width = grid_size.min(target.width - x);
            let height = grid_size.min(target.height - y);
            if width > 0.0 && height > 0.0 {
                let (red, green, blue, alpha) = color.to_rgba();
                canvas.fill_rect(
                    Rect::new(x / scale, y / scale, width / scale, height / scale),
                    [red, green, blue, alpha],
                );
            }
        }
    }
}
