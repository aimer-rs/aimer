//! The [`Decoration`] trait and its blanket forms.
//!
//! A decoration records paint commands onto a canvas for a box and may describe
//! the geometry it implies (paint outsets, child insets, child clipping). This
//! module also forwards the trait through `Box<D>` and `Rc<D>`, implements it for
//! [`BoxDecoration`], and re-exports the type-erased
//! [`AnyDecor`].

use aimer_cupid::draw_cmd::Rect;
use aimer_cupid::utilities::inset_radius;
use std::rc::Rc;

use crate::BoxDecoration;
use aimer_attribute::{ResolvedSize, Vec2d};
use aimer_canvas::Canvas;
use aimer_rubick::ErasedFrom;
use aimer_widget::{ContentHash, ContentHasher};

mod any_decor;
pub use any_decor::AnyDecor;
mod collections;
mod components;

/// `value.max(0.0)` without the call a debug build makes for `f32::max`.
///
/// A NaN fails the comparison and becomes `0.0`, as `f32::max` returns its
/// non-NaN operand.
#[inline(always)]
fn at_least_zero(value: f32) -> f32 {
    if value > 0.0 { value } else { 0.0 }
}

/// `a.max(b)` without the call a debug build makes for `f32::max`, for the
/// non-NaN insets it is given here.
#[inline(always)]
fn larger(a: f32, b: f32) -> f32 {
    if a > b { a } else { b }
}

#[cfg(test)]
mod components_tests;

// SAFETY: Unsizing the null pointer supplies exactly D's Decoration vtable
// with a null data address. The template is never dereferenced.
unsafe impl<D: Decoration + 'static> ErasedFrom<D> for dyn Decoration {
    const TEMPLATE: *const Self = std::ptr::null::<D>() as *const dyn Decoration;
}

/// Paints a box and optionally describes its child insets and clipping.
///
/// `DecorationBox` uses only painting; `Container` also applies child geometry.
///
/// Decorations record element-local commands through an already open [`Canvas`].
/// Coordinates are logical pixels; layout sizes have already been divided by
/// the device scale. Implementations need neither `Clone` nor thread-safe state.
///
/// # Examples
///
/// ```
/// use aimer_attribute::{ResolvedSize, Vec2d};
/// use aimer_canvas::Canvas;
/// use aimer_container::SizedBox;
/// use aimer_decoration::{Decoration, DecorationBox};
/// use aimer_widget::base::Color;
///
/// struct Background;
/// impl Decoration for Background {
///     fn paint(&self, canvas: &Canvas, origin: Vec2d, size: ResolvedSize, _scale: f32) {
///         canvas.fill_color_rect(origin, size, Color::BLUE);
///     }
/// }
/// let widget = DecorationBox::new()
///     .decoration(Background)
///     .child(SizedBox::new().width(120).height(40));
/// ```
pub trait Decoration {
    /// Records decoration commands behind the child.
    ///
    /// `origin` locates the decorated box inside its retained paint list,
    /// including any left/top paint outsets. `size` is finite and nonnegative,
    /// both in logical pixels, and `scale` is how many device pixels one of them
    /// is: finite and positive, and of use only to snap to the device or to
    /// draw a line one device pixel wide. Add `origin` to local coordinates.
    /// Balance any canvas state scopes; unbalanced scopes panic when the
    /// wrapper commits the list. Do not draw children, open or finish another
    /// canvas, change layout, or perform application side effects here.
    fn paint(&self, canvas: &Canvas, origin: Vec2d, size: ResolvedSize, scale: f32);

    /// Tells an inspector what this decoration paints, shown with the widget
    /// that carries it. The default says nothing.
    ///
    /// Asked only while a tool reads the tree.
    fn inspect(&self, _properties: &mut aimer_widget::InspectProperties) {}

    /// Paints a layer and propagates its declared background to later layers.
    /// Composite decorations override this to propagate each leaf exactly once.
    #[doc(hidden)]
    #[inline]
    fn paint_layer(&self, canvas: &Canvas, origin: Vec2d, size: ResolvedSize, scale: f32) {
        self.paint(canvas, origin, size, scale);
        canvas.add_background_color(self.background_color());
    }

    /// Paints with a container's fallback background when no background is supplied.
    ///
    /// The default fills the box before calling [`Decoration::paint`]. A
    /// decoration with a shaped background can override this to incorporate
    /// the fallback into its existing background command.
    fn paint_with_background(
        &self,
        canvas: &Canvas,
        origin: Vec2d,
        size: ResolvedSize,
        scale: f32,
        background: Option<aimer_color::prelude::Color>,
    ) {
        if self.background_color().is_none() {
            if let Some(color) = background {
                canvas.fill_color_rect(origin, size, color);
            }
        }
        self.paint(canvas, origin, size, scale);
    }

    /// Returns conservative logical paint outsets in left/top/right/bottom order.
    ///
    /// Include every pixel outside `size`, such as shadows or outlines, across
    /// all retained revisions. The default confines paint to the box. Negative
    /// or nonfinite values are treated as zero. For unchanged size and scale,
    /// changing these declared bounds requires rebuilding the widget.
    #[inline]
    fn paint_outsets(&self, _size: ResolvedSize, _scale: f32) -> [f32; 4] {
        [0.0; 4]
    }

    /// Returns logical child insets in left/top/right/bottom order.
    ///
    /// The default adds no inset. `size` is the logical decorated box size;
    /// `scale` is finite and positive. Negative or nonfinite results are treated
    /// as zero. Geometry must remain unchanged until the owner is rebuilt.
    /// This method is called during layout and must be cheap and side-effect-free.
    #[inline]
    fn content_insets(&self, _size: ResolvedSize, _scale: f32) -> [f32; 4] {
        [0.0; 4]
    }

    /// Returns logical corner radii for clipping the region inside the insets.
    ///
    /// Radii are ordered top-left, top-right, bottom-right, bottom-left.
    /// `None` leaves the child unclipped; `Some([0.0; 4])` clips to a rectangle.
    /// Padding is inside this region. The default is no clip. Geometry must
    /// remain unchanged until the owner is rebuilt.
    #[inline]
    fn child_clip_radius(&self, _size: ResolvedSize, _scale: f32) -> Option<[f32; 4]> {
        None
    }

    /// Returns the background color, if the decoration supplies one.
    ///
    /// Containers use this to select their fallback color and to occlude scroll
    /// events over a painted background. The default supplies no background.
    #[inline]
    fn background_color(&self) -> Option<aimer_color::prelude::Color> {
        None
    }

    /// Returns whether the decoration paints nothing and supplies no geometry.
    ///
    /// The conservative default is `false`. Return `true` only when bypassing
    /// this decoration preserves painting, layout, clipping and interaction.
    #[inline]
    fn is_empty(&self) -> bool {
        false
    }

    /// Identifies the current paint values for retained command reuse.
    ///
    /// The default is suitable for immutable decorations. Interior-mutable
    /// implementations must return a different value when their paint changes
    /// and have their owner request a redraw, for example through
    /// [`aimer_widget::base::WindowHandle::request_redraw`]. Revision checks do
    /// not schedule frames. This query runs during retained traversal and
    /// should be cheap and side-effect-free.
    #[inline]
    fn revision(&self) -> u64 {
        0
    }

    /// Returns a content hash of everything this decoration paints, or `None`.
    ///
    /// Unlike [`revision`](Decoration::revision), which tells one decoration's
    /// successive states apart, this compares two decorations: equal `Some`
    /// hashes mean they paint the same, and a widget wearing one uses it to
    /// report its own hash. The default, `None`, means no hash is available and
    /// is never taken to equal another's. An override must cover every field
    /// that affects paint, outsets, insets or clipping, and should seed its
    /// hasher with its own type.
    #[inline]
    fn content_hash(&self) -> Option<ContentHash> {
        None
    }

    /// Consumes this decoration and erases its concrete type into [`AnyDecor`].
    ///
    /// Small values stay inline. Heap storage uses the active UI allocator, or
    /// Rubick's thread-local pool outside a UI allocation scope. Nothing is
    /// cloned, and an existing `AnyDecor` is returned unchanged.
    ///
    /// ```
    /// use aimer_decoration::{AnyDecor, BorderRadius, BoxShadow, Decoration};
    ///
    /// let layers: Vec<AnyDecor> = vec![
    ///     BorderRadius::from(12).notype(),
    ///     BoxShadow::new().blur(8.0).notype(),
    /// ];
    /// ```
    #[inline]
    fn notype(self) -> AnyDecor
    where
        Self: Sized + 'static,
    {
        AnyDecor::new(self)
    }
}

impl Decoration for BoxDecoration {
    fn inspect(&self, properties: &mut aimer_widget::InspectProperties) {
        if let Some(color) = self.background_color.get() {
            properties.color("background", color);
        }
        self.border_radius.inspect(properties);
        self.border.inspect(properties);
        self.outline.inspect(properties);
        if !self.box_shadow.is_empty() {
            properties.add("shadows", self.box_shadow.len());
        }
    }

    #[inline]
    fn content_hash(&self) -> Option<ContentHash> {
        hash_of_value(self)
    }

    #[inline]
    fn paint(&self, canvas: &Canvas, origin: Vec2d, size: ResolvedSize, scale: f32) {
        self.record_local_v2(canvas, origin, size.width, size.height, scale);
    }

    #[inline]
    fn paint_with_background(
        &self,
        canvas: &Canvas,
        origin: Vec2d,
        size: ResolvedSize,
        scale: f32,
        background: Option<aimer_color::prelude::Color>,
    ) {
        self.record_local_v2_with_background(canvas, origin, size.width, size.height, scale, background);
    }

    #[inline]
    fn paint_outsets(&self, size: ResolvedSize, scale: f32) -> [f32; 4] {
        self.local_v2_paint_outsets(size.width, size.height, scale)
    }

    #[inline]
    fn content_insets(&self, size: ResolvedSize, _scale: f32) -> [f32; 4] {
        let resolve = |dimension: aimer_attribute::Dimension, parent: f32| {
            at_least_zero(match dimension {
                aimer_attribute::Dimension::Auto => 0.0,
                aimer_attribute::Dimension::Px(value) => value,
                aimer_attribute::Dimension::Percent(value) => parent * (value / 100.0),
            })
        };
        [
            resolve(self.border.left.stroke, size.width),
            resolve(self.border.top.stroke, size.height),
            resolve(self.border.right.stroke, size.width),
            resolve(self.border.bottom.stroke, size.height),
        ]
    }

    #[inline]
    fn child_clip_radius(&self, size: ResolvedSize, scale: f32) -> Option<[f32; 4]> {
        let [left, top, right, bottom] = self.content_insets(size, scale);
        // Written out rather than `[f32; 4]::map`, `max` and `max(0.0)`: a debug
        // build turns each into non-inlined calls, and a container asks for this
        // on every geometry query.
        let [r0, r1, r2, r3] = self.border_radius.resolve(size.width, size.height);
        Some([
            inset_radius(r0, larger(top, left)),
            inset_radius(r1, larger(top, right)),
            inset_radius(r2, larger(bottom, right)),
            inset_radius(r3, larger(bottom, left)),
        ])
    }

    #[inline]
    fn background_color(&self) -> Option<aimer_color::prelude::Color> {
        self.background_color.get()
    }

    #[inline]
    fn is_empty(&self) -> bool {
        self == &Self::default()
    }

    #[inline]
    fn revision(&self) -> u64 {
        self.background_color
            .get()
            .map_or(0, |color| u64::from(color.as_u32()) + 1)
    }
}

impl<D: Decoration + ?Sized> Decoration for Box<D> {
    fn inspect(&self, properties: &mut aimer_widget::InspectProperties) {
        self.as_ref().inspect(properties);
    }

    #[inline]
    fn content_hash(&self) -> Option<ContentHash> {
        self.as_ref().content_hash()
    }

    #[inline]
    fn paint_layer(&self, canvas: &Canvas, origin: Vec2d, size: ResolvedSize, scale: f32) {
        self.as_ref().paint_layer(canvas, origin, size, scale);
    }

    #[inline]
    fn paint(&self, canvas: &Canvas, origin: Vec2d, size: ResolvedSize, scale: f32) {
        self.as_ref().paint(canvas, origin, size, scale);
    }

    #[inline]
    fn paint_with_background(
        &self,
        canvas: &Canvas,
        origin: Vec2d,
        size: ResolvedSize,
        scale: f32,
        background: Option<aimer_color::prelude::Color>,
    ) {
        self.as_ref()
            .paint_with_background(canvas, origin, size, scale, background);
    }

    #[inline]
    fn paint_outsets(&self, size: ResolvedSize, scale: f32) -> [f32; 4] {
        self.as_ref().paint_outsets(size, scale)
    }

    #[inline]
    fn content_insets(&self, size: ResolvedSize, scale: f32) -> [f32; 4] {
        self.as_ref().content_insets(size, scale)
    }

    #[inline]
    fn child_clip_radius(&self, size: ResolvedSize, scale: f32) -> Option<[f32; 4]> {
        self.as_ref().child_clip_radius(size, scale)
    }

    #[inline]
    fn background_color(&self) -> Option<aimer_color::prelude::Color> {
        self.as_ref().background_color()
    }

    #[inline]
    fn is_empty(&self) -> bool {
        self.as_ref().is_empty()
    }

    #[inline]
    fn revision(&self) -> u64 {
        self.as_ref().revision()
    }
}

impl<D: Decoration + ?Sized> Decoration for Rc<D> {
    fn inspect(&self, properties: &mut aimer_widget::InspectProperties) {
        self.as_ref().inspect(properties);
    }

    #[inline]
    fn content_hash(&self) -> Option<ContentHash> {
        self.as_ref().content_hash()
    }

    #[inline]
    fn paint_layer(&self, canvas: &Canvas, origin: Vec2d, size: ResolvedSize, scale: f32) {
        self.as_ref().paint_layer(canvas, origin, size, scale);
    }

    #[inline]
    fn paint(&self, canvas: &Canvas, origin: Vec2d, size: ResolvedSize, scale: f32) {
        self.as_ref().paint(canvas, origin, size, scale);
    }

    #[inline]
    fn paint_with_background(
        &self,
        canvas: &Canvas,
        origin: Vec2d,
        size: ResolvedSize,
        scale: f32,
        background: Option<aimer_color::prelude::Color>,
    ) {
        self.as_ref()
            .paint_with_background(canvas, origin, size, scale, background);
    }

    #[inline]
    fn paint_outsets(&self, size: ResolvedSize, scale: f32) -> [f32; 4] {
        self.as_ref().paint_outsets(size, scale)
    }

    #[inline]
    fn content_insets(&self, size: ResolvedSize, scale: f32) -> [f32; 4] {
        self.as_ref().content_insets(size, scale)
    }

    #[inline]
    fn child_clip_radius(&self, size: ResolvedSize, scale: f32) -> Option<[f32; 4]> {
        self.as_ref().child_clip_radius(size, scale)
    }

    #[inline]
    fn background_color(&self) -> Option<aimer_color::prelude::Color> {
        self.as_ref().background_color()
    }

    #[inline]
    fn is_empty(&self) -> bool {
        self.as_ref().is_empty()
    }

    #[inline]
    fn revision(&self) -> u64 {
        self.as_ref().revision()
    }
}

/// The content hash of a value that is `Hash` and seeds its own type.
///
/// What a plain-data decoration answers with: everything it paints is in the
/// fields its `Hash` covers.
#[inline]
pub(crate) fn hash_of_value<T: std::hash::Hash + 'static>(value: &T) -> Option<ContentHash> {
    let mut hasher = ContentHasher::new::<T>();
    value.hash(&mut hasher);
    hasher.finish_hash()
}

/// The corner radii for what is left of a rounded clip when it is narrowed to `narrowed`.
///
/// `radii` are those of `clip`, from the top left on clockwise. A corner that both rectangles share keeps its radius. One that
/// was moved in is not where the arc is any more, and has as much of a radius as the arc still cuts from it along its diagonal:
/// none, as soon as it is inside of the arc. Rounding it as before would cut into what is there.
#[doc(hidden)]
pub fn narrowed_clip_radii(clip: Rect, narrowed: Rect, radii: [f32; 4]) -> [f32; 4] {
    let left = narrowed.x - clip.x;
    let top = narrowed.y - clip.y;
    let right = clip.x + clip.width - narrowed.x - narrowed.width;
    let bottom = clip.y + clip.height - narrowed.y - narrowed.height;
    // What most children have: no clip, or one that is not inside of this.
    if left <= 0.0 && top <= 0.0 && right <= 0.0 && bottom <= 0.0 {
        return radii;
    }
    let [r0, r1, r2, r3] = radii;
    [
        narrowed_radius(r0, left, top),
        narrowed_radius(r1, right, top),
        narrowed_radius(r2, right, bottom),
        narrowed_radius(r3, left, bottom),
    ]
}

fn narrowed_radius(radius: f32, across: f32, down: f32) -> f32 {
    // The sums of large extents can be off by a little, which is no reason to change a corner.
    const TOUCHING: f32 = 1e-3;
    if radius == 0.0 || (across <= TOUCHING && down <= TOUCHING) {
        return radius;
    }
    // A continuous corner is told by the sign.
    let (radius, style) = (radius.abs(), radius.signum());
    // From the corner to the center of the arc.
    let (x, y) = (radius - across.max(0.0), radius - down.max(0.0));
    if x <= 0.0 || y <= 0.0 || x * x + y * y <= radius * radius {
        return 0.0;
    }
    // How far in from both sides the diagonal meets the arc, and the radius that meets it there.
    let cut = (x + y - (2.0 * radius * radius - (x - y) * (x - y)).sqrt()) / 2.0;
    style * cut / (1.0 - std::f32::consts::FRAC_1_SQRT_2)
}
