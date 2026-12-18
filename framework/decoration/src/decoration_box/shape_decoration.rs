//! [`ShapeDecoration`], a path filled to fit its box.

use std::hash::Hash;
use std::sync::Arc;

use aimer_attribute::{ResolvedSize, Vec2d};
use aimer_canvas::{Canvas, DrawShape};
use aimer_color::prelude::Color;
use aimer_shape::{
    FillStyle, ShapeColor, ShapeFit, ShapePath, ShapePreset, ShapeSize, ShapeTransform,
};
use aimer_widget::{ContentHash, ContentHasher};

use super::Decoration;

/// A [`ShapePath`] filled with one color and fitted to the decorated box.
///
/// The path is scaled into the box with a [`ShapeFit`], [`Contain`](ShapeFit::Contain)
/// by default, so a path drawn in any coordinate space, such as a
/// [`ShapePreset`] in the unit square, fills the box without the caller
/// computing a transform. The fill is opaque black unless [`color`](Self::color)
/// says otherwise.
///
/// Used behind a child it is a shaped background. Its main use is as the
/// decoration of an [`OpacityMaskBox`](crate::OpacityMaskBox), where only its
/// alpha counts and the child shows through the shape; [`ClipShape`](crate::ClipShape)
/// is that pairing.
///
/// The path is shared, never copied: cloning a `ShapeDecoration` or building one
/// from a [`ShapePreset`] bumps a reference count, and the renderer recognises
/// the path by identity from frame to frame.
///
/// # Examples
///
/// ```
/// use aimer_color::prelude::Color;
/// use aimer_container::SizedBox;
/// use aimer_decoration::{DecorationBox, ShapeDecoration};
/// use aimer_shape::{ShapeFit, ShapePreset};
///
/// // A heart-shaped red background.
/// let badge = DecorationBox::new()
///     .decoration(
///         ShapeDecoration::preset(ShapePreset::Heart)
///             .color(Color::RED)
///             .fit(ShapeFit::Contain),
///     )
///     .child(SizedBox::new().width(64).height(64));
/// ```
#[derive(Clone, Debug)]
pub struct ShapeDecoration {
    path: Arc<ShapePath>,
    fit: ShapeFit,
    color: Color,
}

impl ShapeDecoration {
    /// Fills `path`, which may be a [`ShapePath`] or an already shared
    /// `Arc<ShapePath>`.
    #[inline]
    pub fn new(path: impl Into<Arc<ShapePath>>) -> Self {
        Self {
            path: path.into(),
            fit: ShapeFit::Contain,
            color: Color::BLACK,
        }
    }

    /// Fills one of the catalogue shapes.
    #[inline]
    pub fn preset(preset: ShapePreset) -> Self {
        Self::new(preset.shared())
    }

    /// Sets how the path is scaled into the box. The default is
    /// [`ShapeFit::Contain`].
    ///
    /// [`ShapeFit::Fill`] stretches the path to the box's aspect ratio and
    /// [`ShapeFit::None`] draws it unscaled, in the box's own pixels.
    #[inline]
    pub fn fit(mut self, fit: ShapeFit) -> Self {
        self.fit = fit;
        self
    }

    /// Sets the fill color. The default is opaque black.
    #[inline]
    pub fn color(mut self, color: Color) -> Self {
        self.color = color;
        self
    }

    /// The transform that maps the path into a box of `size`, or `None` when
    /// the box has no area or a non-finite size, or the fit is not finite.
    pub fn transform(&self, size: ResolvedSize) -> Option<ShapeTransform> {
        // `!(x > 0.0)` is also true for NaN.
        if !(size.width > 0.0 && size.height > 0.0)
            || !size.width.is_finite()
            || !size.height.is_finite()
        {
            return None;
        }
        self.fit
            .transform(self.path.bounds(), ShapeSize::new(size.width, size.height))
            .ok()
    }
}

impl Decoration for ShapeDecoration {
    fn paint(&self, canvas: &Canvas, origin: Vec2d, size: ResolvedSize, _scale: f32) {
        let Some(transform) = self.transform(size) else {
            return;
        };
        // Logical units, like every decoration: the renderer maps the list
        // through the element transform, so `scale` is not applied here.
        let (red, green, blue, alpha) = self.color.to_rgba();
        let request = DrawShape::new(Arc::clone(&self.path))
            .transform(transform)
            .fill(FillStyle::solid(ShapeColor::rgba8(red, green, blue, alpha)));
        let _ = canvas.draw_shape_at(&request, origin, ShapeSize::new(size.width, size.height));
    }

    fn content_hash(&self) -> Option<ContentHash> {
        let mut hasher = ContentHasher::new::<Self>();
        self.path.id().hash(&mut hasher);
        self.fit.hash(&mut hasher);
        self.color.hash(&mut hasher);
        hasher.finish_hash()
    }
}
