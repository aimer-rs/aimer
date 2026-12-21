#![doc = include_str!("../README.md")]
pub mod color;
pub mod corner;
pub mod id_hasher;
pub mod mat3;
pub mod rgba8;

pub use color::*;
pub use corner::{clamp_radius, clamp_radius_to_box, inset_radius};
pub use id_hasher::{IdBuildHasher, IdHasher};
pub use mat3::*;
pub use rgba8::Rgba8;

/// Common types used throughout the cupid render engine.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    #[inline(always)]
    pub fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }
}

impl Rect {
    /// Returns this rectangle moved by `(x, y)`.
    #[inline(always)]
    pub fn translated(self, x: f32, y: f32) -> Self {
        Self::new(self.x + x, self.y + y, self.width, self.height)
    }

    /// Returns the x coordinate of the right edge.
    #[inline(always)]
    pub fn right(self) -> f32 {
        self.x + self.width
    }

    /// Returns the y coordinate of the bottom edge.
    #[inline(always)]
    pub fn bottom(self) -> f32 {
        self.y + self.height
    }

    /// Returns whether every component is finite and the size is non-negative.
    #[inline(always)]
    pub fn is_valid(self) -> bool {
        self.x.is_finite()
            && self.y.is_finite()
            && self.width.is_finite()
            && self.height.is_finite()
            && self.width >= 0.0
            && self.height >= 0.0
    }

    /// Returns the overlap of two valid rectangles, or `None` when they do not overlap by area.
    #[inline]
    pub fn intersection(self, other: Self) -> Option<Self> {
        if !self.is_valid() || !other.is_valid() {
            return None;
        }
        let x = self.x.max(other.x);
        let y = self.y.max(other.y);
        let right = self.right().min(other.right());
        let bottom = self.bottom().min(other.bottom());
        (right > x && bottom > y).then(|| Self::new(x, y, right - x, bottom - y))
    }

    /// Whether two rectangles overlap by area: the answer of `self.intersection(other).is_some()`
    /// without validating either again or building the overlap, which is what a scan over many
    /// rectangles needs.
    ///
    /// Both rectangles must be valid and non-empty (see [`Self::is_valid`]); the answer for an
    /// empty or invalid rectangle is unspecified, though it never panics. Rectangles that only
    /// share an edge or a corner do not overlap.
    ///
    /// Takes both by reference, unlike the rest of this type, because it is made for a scan: an
    /// unoptimized build copies each `Rect` passed by value, and with a list of them that copy
    /// was a measurable share of the scan.
    #[inline(always)]
    pub fn overlaps(&self, other: &Self) -> bool {
        // Comparisons on the fields, not `max` and `min` calls: an unoptimized build pays a call
        // for each, and a scan makes this test once per rectangle it holds.
        self.x < other.x + other.width
            && other.x < self.x + self.width
            && self.y < other.y + other.height
            && other.y < self.y + self.height
    }

    /// Tests whether a point lies within the rectangle's half-open bounds.
    #[inline]
    pub fn contains_point(self, x: f32, y: f32) -> bool {
        self.is_valid() && x >= self.x && y >= self.y && x < self.right() && y < self.bottom()
    }

    /// Returns the smallest rectangle containing both rectangles.
    #[inline]
    pub fn union(self, other: Self) -> Self {
        let x = self.x.min(other.x);
        let y = self.y.min(other.y);
        let right = self.right().max(other.right());
        let bottom = self.bottom().max(other.bottom());
        Self::new(x, y, right - x, bottom - y)
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Vec2d {
    pub x: f32,
    pub y: f32,
}

impl Vec2d {
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
}

pub type TextureId = u32;

#[cfg(test)]
mod tests {
    use super::Rect;

    /// Every rectangle on a coarse grid, with quarter-unit positions and sizes, so that edges
    /// meet, cross and nest in every combination. All of them are valid and non-empty.
    fn grid() -> Vec<Rect> {
        let steps = |count: u32| (0..count).map(|step| step as f32 * 0.5);
        let mut rects = Vec::new();
        for x in steps(6) {
            for y in steps(6) {
                for width in steps(5).skip(1) {
                    for height in steps(5).skip(1) {
                        rects.push(Rect::new(x, y, width, height));
                    }
                }
            }
        }
        rects
    }

    #[test]
    fn overlaps_agrees_with_intersection_for_every_pair_on_the_grid() {
        let rects = grid();
        for &a in &rects {
            for &b in &rects {
                assert_eq!(a.overlaps(&b), a.intersection(b).is_some(), "{a:?} and {b:?}");
            }
        }
    }

    #[test]
    fn overlap_is_symmetric() {
        let rects = grid();
        for &a in rects.iter().step_by(7) {
            for &b in rects.iter().step_by(5) {
                assert_eq!(a.overlaps(&b), b.overlaps(&a), "{a:?} and {b:?}");
            }
        }
    }

    #[test]
    fn rectangles_that_only_share_an_edge_or_a_corner_do_not_overlap() {
        let a = Rect::new(0.0, 0.0, 10.0, 10.0);
        assert!(!a.overlaps(&Rect::new(10.0, 0.0, 5.0, 10.0)), "right edge");
        assert!(!a.overlaps(&Rect::new(0.0, 10.0, 10.0, 5.0)), "bottom edge");
        assert!(!a.overlaps(&Rect::new(10.0, 10.0, 5.0, 5.0)), "corner");
    }

    #[test]
    fn nested_identical_and_crossing_rectangles_overlap() {
        let a = Rect::new(0.0, 0.0, 10.0, 10.0);
        assert!(a.overlaps(&a), "identical");
        assert!(a.overlaps(&Rect::new(2.0, 2.0, 3.0, 3.0)), "nested");
        assert!(Rect::new(2.0, 2.0, 3.0, 3.0).overlaps(&a), "containing");
        assert!(a.overlaps(&Rect::new(9.0, 9.0, 5.0, 5.0)), "a corner inside");
        assert!(Rect::new(0.0, 4.0, 10.0, 2.0).overlaps(&Rect::new(4.0, 0.0, 2.0, 10.0)), "a cross");
    }
}
