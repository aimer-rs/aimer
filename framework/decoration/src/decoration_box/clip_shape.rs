//! [`ClipShape`], which shows its child only inside a shape.

use std::hash::Hash;
use std::sync::Arc;

use aimer_attribute::{ResolvedSize, Vec2d};
use aimer_canvas::Canvas;
use aimer_shape::{ShapeFit, ShapePath, ShapePreset};
use aimer_widget::base::BuildContext;
use aimer_widget::{AnyElement, AnyWidget, ContentHash, ContentHasher};
use aimer_widget::{CreatedAt, RequiredChild, Widget};

use super::{ChildMask, ShapeDecoration, decoration_element_with};
use crate::Decoration;

/// How far from square a box may be, in logical pixels, and still count as one.
const SQUARE_TOLERANCE: f32 = 0.01;

/// The decoration of a [`ClipShape`]: the shape, and what a rounded clip needs to
/// stand in for it.
///
/// A circle, and the rounded square, fill a square box with circular corners, so
/// there the child can be clipped by those corners instead of masked by the
/// shape. That is a clip the renderer applies as it draws the child, where the
/// mask is two offscreen targets and a composite. In any other box, or for any
/// other outline, [`Decoration::child_clip_radius`] answers `None` and the shape
/// is drawn as the child's alpha.
struct ClipShapeDecoration {
    shape: ShapeDecoration,
    /// The corner radius as a fraction of the side, when the outline is one a
    /// rounded square can replace and the fit fills the box.
    corner: Option<f32>,
}

impl ClipShapeDecoration {
    fn new(path: Arc<ShapePath>, fit: ShapeFit) -> Self {
        // `None` and `ScaleDown` leave the outline at its own size, which is a
        // fraction of a pixel, so it is not the box.
        let fills = matches!(fit, ShapeFit::Fill | ShapeFit::Contain | ShapeFit::Cover);
        let corner = fills
            .then(|| {
                [ShapePreset::Circle, ShapePreset::Square]
                    .into_iter()
                    .find(|preset| path.id() == preset.shared().id())
                    .and_then(ShapePreset::corner_radius)
            })
            .flatten();
        Self {
            shape: ShapeDecoration::new(path).fit(fit),
            corner,
        }
    }
}

impl Decoration for ClipShapeDecoration {
    fn paint(&self, canvas: &Canvas, origin: Vec2d, size: ResolvedSize, scale: f32) {
        self.shape.paint(canvas, origin, size, scale);
    }

    fn child_clip_radius(&self, size: ResolvedSize, _scale: f32) -> Option<[f32; 4]> {
        let fraction = self.corner?;
        let square = size.width.is_finite()
            && size.height.is_finite()
            && size.width > 0.0
            && (size.width - size.height).abs() <= SQUARE_TOLERANCE;
        square.then_some([fraction * size.width; 4])
    }

    fn content_hash(&self) -> Option<ContentHash> {
        self.shape.content_hash()
    }
}

/// Shows its child only where a shape is: a [`ShapePreset`] or any
/// [`ShapePath`], fitted to the child's box.
///
/// Everything the child paints outside the outline is cut away, anti-aliased
/// along the edge, so an image becomes a heart, a cookie or a pill, and a photo
/// a circular avatar. The child lays out as it would without the clip; the shape
/// is fitted to the box the child ends up with, [`Contain`](ShapeFit::Contain) by
/// default, so a square shape stays square in a wide box and is centred in it.
/// Use [`fit`](ClipShape::fit) with [`ShapeFit::Fill`] to stretch it instead.
///
/// With no shape chosen the clip is a [circle](ShapePreset::Circle).
///
/// # Events and cost
///
/// Only paint is clipped. Pointer events, focus and semantics are the child's own
/// and still reach it in the corners the shape cuts away, so a button clipped to a
/// circle is also pressed by a tap just outside it.
///
/// A [circle](ShapePreset::Circle) or a [square](ShapePreset::Square) in a box
/// that is square is clipped by rounded corners as the child is drawn, which
/// costs about what a rounded `Container` does. Every other shape, and those two
/// in a box that is not square, are rendered into two offscreen targets the size
/// of the box and composited, exactly like [`OpacityMaskBox`]. The renderer keeps
/// the result of such a clip while the child does not change, so one that
/// scrolls or fades is composited from it, not drawn again; one whose child
/// changes every frame pays for the targets every frame. Keep the clip to the
/// avatar, tile or card that needs it rather than a whole page.
///
/// # Examples
///
/// ```
/// use aimer_container::SizedBox;
/// use aimer_decoration::ClipShape;
/// use aimer_shape::{ShapeFit, ShapePreset};
///
/// // A square picture cut to a nine-sided cookie.
/// let cookie = ClipShape::new()
///     .preset(ShapePreset::Cookie9)
///     .child(SizedBox::new().width(96).height(96));
///
/// // The same shape stretched over a wide box instead of centred in it.
/// let stretched = ClipShape::new()
///     .preset(ShapePreset::Oval)
///     .fit(ShapeFit::Fill)
///     .child(SizedBox::new().width(160).height(96));
/// ```
pub struct ClipShape<W = RequiredChild> {
    path: Arc<ShapePath>,
    fit: ShapeFit,
    child: W,
    /// Where this widget was created, for an inspector.
    created_at: CreatedAt,
}

impl Default for ClipShape {
    #[track_caller]
    fn default() -> Self {
        Self::new()
    }
}

impl ClipShape {
    /// Creates a circular clip that requires a child.
    ///
    /// Choose another outline with [`ClipShape::preset`] or [`ClipShape::path`],
    /// then finish with [`ClipShape::child`] or [`ClipShape::box_child`].
    #[inline]
    #[track_caller]
    pub fn new() -> Self {
        Self {
            created_at: CreatedAt::here(),
            path: ShapePreset::Circle.shared(),
            fit: ShapeFit::Contain,
            child: RequiredChild,
        }
    }
}

impl<W> ClipShape<W> {
    /// Clips to one of the catalogue shapes.
    #[inline]
    pub fn preset(mut self, preset: ShapePreset) -> Self {
        self.path = preset.shared();
        self
    }

    /// Clips to `path`, which may be a [`ShapePath`] or an already shared
    /// `Arc<ShapePath>`; a shared handle is kept, not copied.
    ///
    /// The path is scaled into the child's box by [`fit`](Self::fit), so it can
    /// be drawn in any coordinate space.
    #[inline]
    pub fn path(mut self, path: impl Into<Arc<ShapePath>>) -> Self {
        self.path = path.into();
        self
    }

    /// Sets how the shape is scaled into the child's box. The default is
    /// [`ShapeFit::Contain`].
    #[inline]
    pub fn fit(mut self, fit: ShapeFit) -> Self {
        self.fit = fit;
        self
    }
}

impl ClipShape {
    /// Attaches the required child and completes the builder.
    #[inline]
    pub fn child<W: Widget>(self, child: W) -> ClipShape<W> {
        ClipShape {
            created_at: self.created_at,
            path: self.path,
            fit: self.fit,
            child,
        }
    }

    /// Attaches a child and erases the completed widget's concrete type.
    #[inline]
    pub fn box_child<W: Widget + 'static>(self, child: W) -> AnyWidget {
        self.child(child).boxed()
    }
}

impl<W: Widget> Widget for ClipShape<W> {
    fn hash(&self) -> Option<ContentHash> {
        let mut hasher = ContentHasher::named("ClipShape");
        self.path.id().hash(&mut hasher);
        self.fit.hash(&mut hasher);
        hasher.write_child(self.child.hash());
        hasher.finish_hash()
    }

    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        decoration_element_with(
            ClipShapeDecoration::new(self.path, self.fit),
            self.child,
            ctx,
            "ClipShape",
            ChildMask::ClipOrFade,
        )
        .created_at(self.created_at)
    }

    fn name(&self) -> &'static str {
        "ClipShape"
    }
}
