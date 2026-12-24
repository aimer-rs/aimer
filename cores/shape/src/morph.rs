//! The values a morph between two outlines is drawn from.
//!
//! Plain data: the animation that produces them lives in `aimer_animation`, and
//! what draws them in `aimer_decoration`, so neither needs the other.

use std::sync::{Arc, OnceLock};

use crate::{SDF_SPREAD, ShapePath, ShapePathId, ShapePreset, ShapeSdf};

/// An outline a morph goes to or from, with its distance field.
///
/// A handle: cloning it copies a pointer, and clones share one baked field. Two
/// handles are equal when their paths are, so a renderer keeps one field for
/// every animation that uses the outline.
///
/// The field is baked the first time it is asked for, by [`field`](Self::field),
/// and is kept for as long as any clone lives. Whoever draws a morph holds its
/// shapes for as long as the draw may be on screen: a draw command names a
/// field by id only.
#[derive(Clone, Debug)]
pub struct SdfShape {
    inner: Arc<Inner>,
}

#[derive(Debug)]
struct Inner {
    path: Arc<ShapePath>,
    /// Set for a catalogue shape, whose field is shared by the whole process.
    preset: Option<ShapePreset>,
    field: OnceLock<Option<Arc<ShapeSdf>>>,
}

impl SdfShape {
    /// Wraps a shared path.
    #[inline]
    pub fn new(path: Arc<ShapePath>) -> Self {
        Self::with(path, None)
    }

    fn with(path: Arc<ShapePath>, preset: Option<ShapePreset>) -> Self {
        Self {
            inner: Arc::new(Inner {
                path,
                preset,
                field: OnceLock::new(),
            }),
        }
    }

    /// The outline.
    #[inline]
    pub fn path(&self) -> &Arc<ShapePath> {
        &self.inner.path
    }

    /// The identity of the outline.
    #[inline]
    pub fn id(&self) -> ShapePathId {
        self.inner.path.id()
    }

    /// The outline's distance field, baked on first use.
    ///
    /// `None` when the outline cannot be baked, such as one with no segments;
    /// a shape without a field draws nothing.
    pub fn field(&self) -> Option<Arc<ShapeSdf>> {
        self.inner
            .field
            .get_or_init(|| match self.inner.preset {
                Some(preset) => Some(ShapeSdf::preset(preset)),
                None => ShapeSdf::shared(&self.inner.path).ok(),
            })
            .clone()
    }
}

impl PartialEq for SdfShape {
    #[inline]
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner) || self.id() == other.id()
    }
}

impl From<ShapePreset> for SdfShape {
    #[inline]
    fn from(preset: ShapePreset) -> Self {
        Self::with(preset.shared(), Some(preset))
    }
}

impl From<Arc<ShapePath>> for SdfShape {
    #[inline]
    fn from(path: Arc<ShapePath>) -> Self {
        Self::new(path)
    }
}

impl From<ShapePath> for SdfShape {
    #[inline]
    fn from(path: ShapePath) -> Self {
        Self::new(Arc::new(path))
    }
}

/// How a morphing shape is drawn beyond its fill, as fractions of the shape's
/// side so it looks the same at every size.
///
/// The distance field only reaches [`SDF_SPREAD`] past the outline, so no value
/// is used beyond that; [`SdfLook::clamped`] applies the limit.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SdfLook {
    /// How far the edge fades, centred on the outline. `0` is a crisp edge, one
    /// pixel of anti-aliasing aside.
    pub softness: f32,
    /// The width of an outline ring drawn inside the edge. `0` draws none.
    pub outline: f32,
    /// How far a halo reaches out from the edge. `0` draws none.
    pub glow: f32,
}

impl SdfLook {
    /// A crisp, filled shape with no ring and no halo.
    pub const CRISP: Self = Self {
        softness: 0.0,
        outline: 0.0,
        glow: 0.0,
    };

    /// This look with every value finite and within `0..=SDF_SPREAD`.
    ///
    /// A non-finite value becomes `0`.
    #[inline]
    pub fn clamped(self) -> Self {
        let clamp = |value: f32| {
            if value.is_finite() {
                value.clamp(0.0, SDF_SPREAD)
            } else {
                0.0
            }
        };
        Self {
            softness: clamp(self.softness),
            outline: clamp(self.outline),
            glow: clamp(self.glow),
        }
    }
}

/// What to draw at one instant of an an SDF animation.
///
/// The renderer blends the two outlines' distances, `d = from + (to - from) *
/// mix`, and cuts the edge from the result.
#[derive(Clone, Debug, PartialEq)]
pub struct SdfFrame {
    /// The outline being left.
    pub from: SdfShape,
    /// The outline being approached.
    pub to: SdfShape,
    /// How far from `from` towards `to`, after the curve. It is `0` and `1` at
    /// the two ends of a hop and is not clamped in between, so a curve that
    /// overshoots makes the shape overshoot too.
    pub mix: f32,
    /// The look at this instant, already [clamped](SdfLook::clamped).
    pub look: SdfLook,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shapes_compare_by_outline_not_by_allocation() {
        let a = SdfShape::from(ShapePreset::Heart);
        let b = SdfShape::from(ShapePreset::Heart.path());
        assert_eq!(a, b);
        assert_ne!(a, SdfShape::from(ShapePreset::Circle));
    }

    #[test]
    fn clones_share_one_baked_field_and_a_preset_uses_the_shared_one() {
        let heart = SdfShape::from(ShapePreset::Heart);
        let field = heart.field().expect("a preset bakes");
        assert!(Arc::ptr_eq(&field, &heart.clone().field().expect("shared")));
        assert!(Arc::ptr_eq(&field, &ShapeSdf::preset(ShapePreset::Heart)));
        // Another handle for the same preset finds the same field.
        assert!(Arc::ptr_eq(
            &field,
            &SdfShape::from(ShapePreset::Heart).field().expect("shared")
        ));
    }

    #[test]
    fn holding_a_shape_keeps_its_field_findable_by_id() {
        let path = ShapePath::builder()
            .move_to(0.0, 0.0)
            .line_to(7.0, 0.0)
            .line_to(7.0, 5.0)
            .close()
            .build()
            .expect("a triangle");
        let shape = SdfShape::from(path);
        assert!(ShapeSdf::lookup(shape.id()).is_none(), "not baked until asked");
        let field = shape.field().expect("a triangle bakes");
        assert!(Arc::ptr_eq(&field, &ShapeSdf::lookup(shape.id()).expect("held")));
        drop(field);
        assert!(ShapeSdf::lookup(shape.id()).is_some(), "the shape itself holds it");
        drop(shape);
        assert!(
            ShapeSdf::lookup(
                ShapePath::builder()
                    .move_to(0.0, 0.0)
                    .line_to(7.0, 0.0)
                    .line_to(7.0, 5.0)
                    .close()
                    .build()
                    .unwrap()
                    .id()
            )
            .is_none()
        );
    }

    #[test]
    fn a_look_is_kept_finite_and_inside_the_spread() {
        let wild = SdfLook {
            softness: f32::NAN,
            outline: -1.0,
            glow: 9.0,
        };
        assert_eq!(
            wild.clamped(),
            SdfLook {
                softness: 0.0,
                outline: 0.0,
                glow: SDF_SPREAD
            }
        );
        let fine = SdfLook {
            softness: 0.01,
            outline: 0.02,
            glow: 0.1,
        };
        assert_eq!(fine.clamped(), fine);
        assert_eq!(SdfLook::default(), SdfLook::CRISP);
    }
}
