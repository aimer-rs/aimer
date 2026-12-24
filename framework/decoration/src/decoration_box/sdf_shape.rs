//! [`SdfShapeDecoration`], a morph between two outlines, filled.

use std::hash::Hash;

use aimer_attribute::{ResolvedSize, Vec2d};
use aimer_canvas::Canvas;
use aimer_color::prelude::Color;
use aimer_cupid::effects::{SDF_PIPELINE_NAME, SdfDraw};
use aimer_shape::{SdfFrame, ShapeFit};
use aimer_widget::{ContentHash, ContentHasher};

use super::Decoration;

/// What the renderer needs to draw one [`SdfFrame`] in a box: where the unit
/// square lands and the draw command.
struct Placement {
    /// `[x, y, width, height]` of the unit square, relative to the box.
    shape_box: [f32; 4],
}

/// One [`SdfFrame`] of an `SdfAnimation`, drawn as a filled shape.
///
/// The two outlines of the frame are blended in distance by the GPU, so any
/// shape morphs into any other, and the frame's look adds a soft edge, an outline
/// ring inside the edge and a halo outside it. The outlines are fitted to the
/// box with a [`ShapeFit`]: [`Contain`](ShapeFit::Contain) by default, which
/// keeps them undistorted and centred, or [`Fill`](ShapeFit::Fill), which
/// stretches them to the box. Other fits behave as `Contain`.
///
/// Used behind a child it is a shaped background. [`ClipShape::morph`] clips a
/// child to the same shape.
///
/// The decoration holds the frame, and with it the outlines' distance fields the
/// renderer looks up by id, for as long as it lives; build a new one from the
/// animation each tick.
///
/// The halo and soft edge reach outside the box, which the decoration declares
/// as paint outsets. Morphs are drawn by a GPU shader that the Metal, Vulkan,
/// Direct3D 12, OpenGL and wgpu renderers compile at run time; the WebGL
/// renderer does not draw them.
///
/// # Examples
///
/// ```
/// use std::time::Duration;
///
/// use aimer_animation::{SdfAnimation, curves};
/// use aimer_color::prelude::Color;
/// use aimer_container::SizedBox;
/// use aimer_decoration::{DecorationBox, SdfShapeDecoration};
/// use aimer_shape::ShapePreset;
///
/// let morph = SdfAnimation::new(
///     ShapePreset::Circle,
///     ShapePreset::Cookie9,
///     Duration::from_millis(400),
///     curves::EASE_IN_OUT,
/// );
/// let badge = DecorationBox::new()
///     .decoration(SdfShapeDecoration::new(morph.frame()).color(Color::RED))
///     .child(SizedBox::new().width(96).height(96));
/// ```
///
/// [`ClipShape::morph`]: crate::ClipShape::morph
#[derive(Clone, Debug)]
pub struct SdfShapeDecoration {
    frame: SdfFrame,
    fit: ShapeFit,
    fill: Color,
    outline_color: Color,
    glow_color: Color,
}

impl SdfShapeDecoration {
    /// Draws `frame`, filled with opaque black; the outline and halo take the
    /// fill's colour until [`outline_color`](Self::outline_color) and
    /// [`glow_color`](Self::glow_color) say otherwise.
    #[inline]
    pub fn new(frame: SdfFrame) -> Self {
        Self {
            frame,
            fit: ShapeFit::Contain,
            fill: Color::BLACK,
            outline_color: Color::BLACK,
            glow_color: Color::BLACK,
        }
    }

    /// Sets the fill colour. The outline ring and the halo follow it until set.
    #[inline]
    pub fn color(mut self, color: Color) -> Self {
        if self.outline_color == self.fill {
            self.outline_color = color;
        }
        if self.glow_color == self.fill {
            self.glow_color = color;
        }
        self.fill = color;
        self
    }

    /// Sets the colour of the outline ring drawn inside the edge.
    #[inline]
    pub fn outline_color(mut self, color: Color) -> Self {
        self.outline_color = color;
        self
    }

    /// Sets the colour of the halo outside the edge. Its alpha is the halo's
    /// strength at the edge.
    #[inline]
    pub fn glow_color(mut self, color: Color) -> Self {
        self.glow_color = color;
        self
    }

    /// Sets how the outlines are scaled into the box. The default is
    /// [`ShapeFit::Contain`].
    #[inline]
    pub fn fit(mut self, fit: ShapeFit) -> Self {
        self.fit = fit;
        self
    }

    /// Where the unit square lands in a box of `size`, or `None` when the box
    /// has no area or a non-finite size.
    fn placement(&self, size: ResolvedSize) -> Option<Placement> {
        // `!(x > 0.0)` is also true for NaN.
        if !(size.width > 0.0 && size.height > 0.0) || !size.width.is_finite() || !size.height.is_finite() {
            return None;
        }
        let shape_box = match self.fit {
            ShapeFit::Fill => [0.0, 0.0, size.width, size.height],
            _ => {
                let side = size.width.min(size.height);
                [(size.width - side) * 0.5, (size.height - side) * 0.5, side, side]
            }
        };
        Some(Placement { shape_box })
    }

    /// How far the soft edge and the halo reach past the unit square, in sides.
    fn reach(&self) -> f32 {
        let look = self.frame.look.clamped();
        look.glow.max(look.softness * 0.5)
    }
}

fn channels(color: Color) -> [f32; 4] {
    let (red, green, blue, alpha) = color.to_rgba();
    [red, green, blue, alpha].map(|channel| f32::from(channel) / 255.0)
}

impl Decoration for SdfShapeDecoration {
    fn paint(&self, canvas: &Canvas, origin: Vec2d, size: ResolvedSize, _scale: f32) {
        let Some(placement) = self.placement(size) else {
            return;
        };
        // A shape with no field, an outline that cannot be baked, draws nothing.
        // The frame keeps both fields alive: a draw command names them by id.
        let (Some(from), Some(to)) = (self.frame.from.field(), self.frame.to.field()) else {
            return;
        };
        let look = self.frame.look.clamped();
        let [x, y, width, height] = placement.shape_box;
        // Logical units, like every decoration: the renderer maps the list
        // through the element transform, so `scale` is not applied here.
        let draw = SdfDraw {
            shape_box: [origin.x + x, origin.y + y, width, height],
            from: from.path_id(),
            to: to.path_id(),
            mix: self.frame.mix,
            softness: look.softness,
            outline: look.outline,
            glow: look.glow,
            fill: channels(self.fill),
            outline_color: channels(self.outline_color),
            glow_color: channels(self.glow_color),
        };
        if draw.mix.is_finite() {
            canvas.draw_custom(SDF_PIPELINE_NAME, draw.encode());
        }
    }

    fn paint_outsets(&self, size: ResolvedSize, _scale: f32) -> [f32; 4] {
        let Some(placement) = self.placement(size) else {
            return [0.0; 4];
        };
        let [x, y, width, height] = placement.shape_box;
        // Half a pixel of anti-aliasing on top of the look's own reach.
        let reach = self.reach() * width.min(height) + 0.5;
        let slack = |before: f32| (reach - before).max(0.0);
        [
            slack(x),
            slack(y),
            slack(size.width - x - width),
            slack(size.height - y - height),
        ]
    }

    fn content_hash(&self) -> Option<ContentHash> {
        let mut hasher = ContentHasher::new::<Self>();
        self.frame.from.id().hash(&mut hasher);
        self.frame.to.id().hash(&mut hasher);
        self.frame.mix.to_bits().hash(&mut hasher);
        let look = self.frame.look;
        [look.softness, look.outline, look.glow]
            .map(f32::to_bits)
            .hash(&mut hasher);
        self.fit.hash(&mut hasher);
        self.fill.hash(&mut hasher);
        self.outline_color.hash(&mut hasher);
        self.glow_color.hash(&mut hasher);
        hasher.finish_hash()
    }
}
