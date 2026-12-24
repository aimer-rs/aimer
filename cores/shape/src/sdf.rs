//! Baked signed distance fields of shape outlines.
//!
//! A [`ShapeSdf`] is a small grid of distances to an outline, fitted to the unit
//! square. A renderer uploads the grid as a one-channel texture and samples it,
//! so an outline of any complexity costs the same few texture reads, and two
//! outlines can be morphed by blending their distances before the edge is cut.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak};

use crate::{FitError, ShapeError, ShapeFit, ShapePath, ShapePathId, ShapePreset, ShapeSize};

/// How far the field reaches past the unit square, and how far from the outline
/// a distance is kept, in units of the shape's side.
///
/// Distances beyond this saturate; it bounds how soft an edge or how wide a glow
/// built on the field can be.
pub const SDF_SPREAD: f32 = 0.125;

fn registry() -> &'static Mutex<HashMap<ShapePathId, Weak<ShapeSdf>>> {
    static REGISTRY: OnceLock<Mutex<HashMap<ShapePathId, Weak<ShapeSdf>>>> = OnceLock::new();
    REGISTRY.get_or_init(Mutex::default)
}

/// How far a flattened curve may stray from the outline, as a fraction of the
/// outline's longest side: a twentieth of a texel at the default resolution.
const FLATTEN_TOLERANCE: f32 = 0.0005;

/// One straight piece of the outline, with what a distance query needs ready.
#[derive(Clone, Copy)]
struct Segment {
    start: (f32, f32),
    delta: (f32, f32),
    length_squared: f32,
}

impl Segment {
    fn new(start: (f32, f32), end: (f32, f32)) -> Self {
        let delta = (end.0 - start.0, end.1 - start.1);
        Self {
            start,
            delta,
            length_squared: delta.0 * delta.0 + delta.1 * delta.1,
        }
    }

    fn bounds(&self) -> ((f32, f32), (f32, f32)) {
        let end = (self.start.0 + self.delta.0, self.start.1 + self.delta.1);
        (
            (self.start.0.min(end.0), self.start.1.min(end.1)),
            (self.start.0.max(end.0), self.start.1.max(end.1)),
        )
    }

    fn distance_squared(&self, point: (f32, f32)) -> f32 {
        let (px, py) = (point.0 - self.start.0, point.1 - self.start.1);
        let t = ((px * self.delta.0 + py * self.delta.1) / self.length_squared).clamp(0.0, 1.0);
        let (dx, dy) = (px - self.delta.0 * t, py - self.delta.1 * t);
        dx * dx + dy * dy
    }

    /// Where the segment crosses the horizontal line `y`, and which way it goes
    /// (`1` downwards). The same half-open rule as the hit test, so a vertex on
    /// the line is counted once.
    fn crossing(&self, y: f32) -> Option<(f32, i32)> {
        let end_y = self.start.1 + self.delta.1;
        if (self.start.1 > y) == (end_y > y) {
            return None;
        }
        let x = self.start.0 + (y - self.start.1) * self.delta.0 / self.delta.1;
        Some((x, if end_y > self.start.1 { 1 } else { -1 }))
    }
}

/// Why an outline could not be baked.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SdfError {
    /// The resolution is below [`ShapeSdf::MIN_RESOLUTION`] or above
    /// [`ShapeSdf::MAX_RESOLUTION`].
    InvalidResolution(u32),
    /// The outline could not be flattened.
    Flatten(ShapeError),
    /// The outline could not be fitted to the unit square.
    Fit(FitError),
    /// The outline has no segment to measure a distance to.
    Empty,
}

/// A signed distance field of one outline, baked on the CPU.
#[derive(Clone, Debug)]
pub struct ShapeSdf {
    resolution: u32,
    texels: Arc<[u8]>,
    path_id: ShapePathId,
}

impl ShapeSdf {
    /// The resolution presets are baked at.
    pub const DEFAULT_RESOLUTION: u32 = 128;
    /// The smallest resolution that can be baked.
    pub const MIN_RESOLUTION: u32 = 8;
    /// The largest resolution that can be baked.
    pub const MAX_RESOLUTION: u32 = 1024;

    /// Bakes `path`, fitted to the unit square, at `resolution` texels a side.
    ///
    /// The outline keeps its aspect ratio and is centred, like
    /// [`ShapeFit::Contain`]. Every contour is measured as closed and the inside
    /// is the non-zero winding, the same rule a fill uses. The field covers the
    /// unit square and [`SDF_SPREAD`] past it on every side.
    ///
    /// Each segment only visits the texels within [`SDF_SPREAD`] of it, so the
    /// cost grows with the outline's length, not with segments times texels.
    /// Callers that draw the same outline repeatedly should keep the result.
    pub fn bake(path: &ShapePath, resolution: u32) -> Result<Self, SdfError> {
        if !(Self::MIN_RESOLUTION..=Self::MAX_RESOLUTION).contains(&resolution) {
            return Err(SdfError::InvalidResolution(resolution));
        }
        let bounds = path.bounds();
        let fit = ShapeFit::Contain
            .transform(bounds, ShapeSize::new(1.0, 1.0))
            .map_err(SdfError::Fit)?;
        let extent = bounds.width().max(bounds.height());
        let extent = if extent > 0.0 { extent } else { 1.0 };
        let polylines = path.flattened(extent * FLATTEN_TOLERANCE).map_err(SdfError::Flatten)?;

        let mut segments = Vec::new();
        for polyline in &polylines {
            let points: Vec<(f32, f32)> = polyline
                .points
                .iter()
                .map(|&point| {
                    let point = fit.transform_point(point);
                    (point.x, point.y)
                })
                .collect();
            for pair in points.windows(2) {
                segments.push(Segment::new(pair[0], pair[1]));
            }
            // A fill closes every contour, so the distance does too.
            if let (Some(&first), Some(&last)) = (points.first(), points.last()) {
                segments.push(Segment::new(last, first));
            }
        }
        segments.retain(|segment| segment.length_squared > 0.0);
        if segments.is_empty() {
            return Err(SdfError::Empty);
        }

        let side = resolution as usize;
        let cell = (1.0 + 2.0 * SDF_SPREAD) / resolution as f32;
        let centre = |index: usize| -SDF_SPREAD + (index as f32 + 0.5) * cell;
        // Squared distance, saturated at the spread: farther texels never need
        // an exact value, so each segment only visits the texels it can reach.
        let mut nearest = vec![SDF_SPREAD * SDF_SPREAD; side * side];
        let to_index = |value: f32| (value + SDF_SPREAD) / cell - 0.5;
        for segment in &segments {
            let (low, high) = segment.bounds();
            let first_x = (to_index(low.0 - SDF_SPREAD).floor().max(0.0)) as usize;
            let last_x = (to_index(high.0 + SDF_SPREAD).ceil().min(side as f32 - 1.0)).max(0.0) as usize;
            let first_y = (to_index(low.1 - SDF_SPREAD).floor().max(0.0)) as usize;
            let last_y = (to_index(high.1 + SDF_SPREAD).ceil().min(side as f32 - 1.0)).max(0.0) as usize;
            for row in first_y..=last_y {
                let y = centre(row);
                let line = &mut nearest[row * side..(row + 1) * side];
                for column in first_x..=last_x {
                    let distance = segment.distance_squared((centre(column), y));
                    if distance < line[column] {
                        line[column] = distance;
                    }
                }
            }
        }

        let mut texels = vec![0u8; side * side];
        let mut crossings: Vec<(f32, i32)> = Vec::new();
        for row in 0..side {
            let y = centre(row);
            crossings.clear();
            for segment in &segments {
                if let Some(crossing) = segment.crossing(y) {
                    crossings.push(crossing);
                }
            }
            crossings.sort_by(|a, b| a.0.total_cmp(&b.0));
            let total: i32 = crossings.iter().map(|&(_, direction)| direction).sum();
            let mut passed = 0;
            let mut winding = total;
            for column in 0..side {
                let x = centre(column);
                // A crossing at or left of the texel no longer lies to its right.
                while passed < crossings.len() && crossings[passed].0 <= x {
                    winding -= crossings[passed].1;
                    passed += 1;
                }
                let distance = nearest[row * side + column].sqrt();
                let signed = if winding != 0 { -distance } else { distance };
                texels[row * side + column] = encode_distance(signed);
            }
        }

        Ok(Self {
            resolution,
            texels: texels.into(),
            path_id: path.id(),
        })
    }

    /// The field of `path` at [`ShapeSdf::DEFAULT_RESOLUTION`], baked once for
    /// as long as anyone holds it.
    ///
    /// A draw command names an outline by its [`ShapePathId`] only, so the
    /// renderer finds the field again through [`ShapeSdf::lookup`]. This is how
    /// a field is put where `lookup` can see it: every holder of the returned
    /// handle shares one bake, and the field is forgotten when the last handle
    /// goes.
    pub fn shared(path: &ShapePath) -> Result<Arc<Self>, SdfError> {
        let id = path.id();
        let mut registry = registry().lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(field) = registry.get(&id).and_then(Weak::upgrade) {
            return Ok(field);
        }
        let field = Arc::new(Self::bake(path, Self::DEFAULT_RESOLUTION)?);
        // Forgotten fields would otherwise pile up one entry per path ever seen.
        registry.retain(|_, field| field.strong_count() > 0);
        registry.insert(id, Arc::downgrade(&field));
        Ok(field)
    }

    /// The field [`ShapeSdf::shared`] made for the outline with this id, if
    /// somebody still holds it.
    pub fn lookup(id: ShapePathId) -> Option<Arc<Self>> {
        registry()
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&id)
            .and_then(Weak::upgrade)
    }

    /// The shared field of a preset at [`ShapeSdf::DEFAULT_RESOLUTION`].
    ///
    /// It is baked on first use and every later call returns the same
    /// allocation, so a renderer can recognise a field by identity.
    pub fn preset(preset: ShapePreset) -> Arc<Self> {
        static FIELDS: [OnceLock<Arc<ShapeSdf>>; ShapePreset::COUNT] = [const { OnceLock::new() }; ShapePreset::COUNT];
        Arc::clone(FIELDS[preset.index()].get_or_init(|| {
            Self::shared(&preset.shared()).expect("preset outlines are finite closed contours that fit the unit square")
        }))
    }

    /// Texels along one side.
    #[inline]
    pub fn resolution(&self) -> u32 {
        self.resolution
    }

    /// The texels, row by row from the top, one byte each.
    #[inline]
    pub fn texels(&self) -> &[u8] {
        &self.texels
    }

    /// The identity of the baked outline.
    #[inline]
    pub fn path_id(&self) -> ShapePathId {
        self.path_id
    }

    /// The signed distance at a point in the unit square, in units of the side.
    ///
    /// Negative inside. Samples bilinearly between texel centres, as a texture
    /// does, and clamps to the edge of the field outside it.
    pub fn distance(&self, x: f32, y: f32) -> f32 {
        let side = self.resolution as usize;
        let cell = (1.0 + 2.0 * SDF_SPREAD) / self.resolution as f32;
        let last = side as f32 - 1.0;
        let u = (((x + SDF_SPREAD) / cell - 0.5).clamp(0.0, last)).max(0.0);
        let v = (((y + SDF_SPREAD) / cell - 0.5).clamp(0.0, last)).max(0.0);
        let (x0, y0) = (u as usize, v as usize);
        let (x1, y1) = ((x0 + 1).min(side - 1), (y0 + 1).min(side - 1));
        let (fx, fy) = (u - x0 as f32, v - y0 as f32);
        let at = |column: usize, row: usize| decode_distance(self.texels[row * side + column]);
        let top = at(x0, y0) + (at(x1, y0) - at(x0, y0)) * fx;
        let bottom = at(x0, y1) + (at(x1, y1) - at(x0, y1)) * fx;
        top + (bottom - top) * fy
    }
}

/// Encodes a signed distance (negative inside) as a texel.
///
/// `-SDF_SPREAD` is `0`, `SDF_SPREAD` is `255`, and distances beyond saturate. A
/// shader reads the texel `t` in `0..=1` back as `t * 2 * SDF_SPREAD - SDF_SPREAD`.
#[inline]
pub fn encode_distance(distance: f32) -> u8 {
    (((distance + SDF_SPREAD) / (2.0 * SDF_SPREAD)).clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

/// Decodes a texel into a signed distance in units of the shape's side.
#[inline]
pub fn decode_distance(texel: u8) -> f32 {
    f32::from(texel) * (2.0 * SDF_SPREAD / 255.0) - SDF_SPREAD
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ShapePathBuilder;

    fn square(min: f32, max: f32) -> ShapePath {
        ShapePathBuilder::new()
            .move_to(min, min)
            .line_to(max, min)
            .line_to(max, max)
            .line_to(min, max)
            .close()
            .build()
            .expect("finite square")
    }

    #[test]
    fn encoding_round_trips_inside_the_spread_and_saturates_beyond_it() {
        for step in -10..=10 {
            let distance = SDF_SPREAD * step as f32 / 10.0;
            let back = decode_distance(encode_distance(distance));
            assert!(
                (back - distance).abs() <= SDF_SPREAD / 255.0 + 1e-6,
                "{distance} -> {back}"
            );
        }
        assert_eq!(encode_distance(SDF_SPREAD * 4.0), 255);
        assert_eq!(encode_distance(-SDF_SPREAD * 4.0), 0);
        assert!(decode_distance(encode_distance(0.0)).abs() < SDF_SPREAD / 100.0);
    }

    #[test]
    fn a_circle_has_the_distance_of_a_circle() {
        let sdf = ShapeSdf::preset(ShapePreset::Circle);
        assert_eq!(sdf.resolution(), ShapeSdf::DEFAULT_RESOLUTION);
        assert_eq!(sdf.texels().len(), (sdf.resolution() * sdf.resolution()) as usize);
        // Radius 0.5 around (0.5, 0.5).
        for (x, y) in [(0.5, 0.5), (0.5, 0.1), (0.9, 0.5), (0.5, 0.97), (0.2, 0.3)] {
            // Past the spread the field saturates.
            let expected = (((x - 0.5f32).powi(2) + (y - 0.5f32).powi(2)).sqrt() - 0.5).clamp(-SDF_SPREAD, SDF_SPREAD);
            let got = sdf.distance(x, y);
            assert!((got - expected).abs() < 0.004, "({x}, {y}): {got} vs {expected}");
        }
        assert!(sdf.distance(0.5, 0.5) < 0.0, "the centre is inside");
        assert!(sdf.distance(-0.05, 0.5) > 0.0, "the margin is outside");
    }

    #[test]
    fn the_margin_past_the_unit_square_is_part_of_the_field() {
        let sdf = ShapeSdf::bake(&square(0.0, 1.0), 64).expect("square bakes");
        let got = sdf.distance(1.1, 0.5);
        assert!((got - 0.1).abs() < 0.01, "{got}");
        // Farther than the spread from the outline, the field saturates.
        assert!(sdf.distance(-0.12, -0.12) >= SDF_SPREAD - 0.005);
    }

    #[test]
    fn an_outline_is_fitted_to_the_unit_square_keeping_its_aspect() {
        // 200 x 100 contains into 1 x 0.5 centred vertically.
        let wide = ShapePathBuilder::new()
            .move_to(10.0, 10.0)
            .line_to(210.0, 10.0)
            .line_to(210.0, 110.0)
            .line_to(10.0, 110.0)
            .close()
            .build()
            .expect("finite rectangle");
        let sdf = ShapeSdf::bake(&wide, 64).expect("rectangle bakes");
        assert!(sdf.distance(0.5, 0.5) < 0.0);
        assert!(sdf.distance(0.5, 0.3) < 0.0, "inside near the top edge");
        assert!(sdf.distance(0.5, 0.1) > 0.0, "above the fitted rectangle");
        assert!((sdf.distance(0.5, 0.2) - 0.05).abs() < 0.01);
    }

    #[test]
    fn baking_is_deterministic_and_remembers_the_path() {
        let a = ShapeSdf::bake(&ShapePreset::Heart.path(), 32).expect("heart bakes");
        let b = ShapeSdf::bake(&ShapePreset::Heart.path(), 32).expect("heart bakes");
        assert_eq!(a.texels(), b.texels());
        assert_eq!(a.path_id(), ShapePreset::Heart.shared().id());
    }

    #[test]
    fn a_preset_is_baked_once_and_shared() {
        let a = ShapeSdf::preset(ShapePreset::Cookie9);
        let b = ShapeSdf::preset(ShapePreset::Cookie9);
        assert!(Arc::ptr_eq(&a, &b));
    }

    #[test]
    fn a_shared_field_is_found_by_the_id_of_its_outline_while_it_is_held() {
        let path = square(0.0, 3.0);
        assert!(ShapeSdf::lookup(path.id()).is_none(), "nothing baked it yet");

        let field = ShapeSdf::shared(&path).expect("square bakes");
        assert_eq!(field.resolution(), ShapeSdf::DEFAULT_RESOLUTION);
        assert!(Arc::ptr_eq(&field, &ShapeSdf::shared(&path).expect("square bakes")));
        assert!(Arc::ptr_eq(&field, &ShapeSdf::lookup(path.id()).expect("held")));

        drop(field);
        assert!(ShapeSdf::lookup(path.id()).is_none(), "the last holder let go");
    }

    #[test]
    fn a_preset_is_found_by_its_path_id() {
        let field = ShapeSdf::preset(ShapePreset::Pill);
        let found = ShapeSdf::lookup(ShapePreset::Pill.shared().id()).expect("presets stay held");
        assert!(Arc::ptr_eq(&field, &found));
    }

    #[test]
    fn every_preset_bakes_with_an_inside_and_an_outside() {
        for preset in ShapePreset::ALL {
            let sdf = ShapeSdf::bake(&preset.path(), 48).expect("preset bakes");
            let inside = sdf.texels().iter().filter(|&&t| decode_distance(t) < 0.0).count();
            let outside = sdf.texels().iter().filter(|&&t| decode_distance(t) > 0.0).count();
            assert!(inside > 0, "{} has no inside", preset.name());
            assert!(outside > 0, "{} has no outside", preset.name());
        }
    }

    /// `cargo nextest run -p aimer_shape bake_cost --run-ignored only --no-capture`
    #[test]
    #[ignore = "timing harness"]
    fn bake_cost() {
        for preset in [
            ShapePreset::Circle,
            ShapePreset::Cookie9,
            ShapePreset::Boom,
            ShapePreset::Heart,
        ] {
            let path = preset.path();
            let start = std::time::Instant::now();
            for _ in 0..10 {
                ShapeSdf::bake(&path, ShapeSdf::DEFAULT_RESOLUTION).expect("preset bakes");
            }
            println!("{:<10} {:?} per bake", preset.name(), start.elapsed() / 10);
        }
    }

    #[test]
    fn resolutions_outside_the_range_are_rejected() {
        let path = square(0.0, 1.0);
        assert_eq!(ShapeSdf::bake(&path, 0).unwrap_err(), SdfError::InvalidResolution(0));
        assert_eq!(
            ShapeSdf::bake(&path, ShapeSdf::MIN_RESOLUTION - 1).unwrap_err(),
            SdfError::InvalidResolution(ShapeSdf::MIN_RESOLUTION - 1)
        );
        assert_eq!(
            ShapeSdf::bake(&path, ShapeSdf::MAX_RESOLUTION + 1).unwrap_err(),
            SdfError::InvalidResolution(ShapeSdf::MAX_RESOLUTION + 1)
        );
    }

    #[test]
    fn sampling_clamps_to_the_edge_instead_of_wrapping() {
        let sdf = ShapeSdf::bake(&square(0.0, 1.0), 32).expect("square bakes");
        assert_eq!(sdf.distance(-5.0, 0.5), sdf.distance(-SDF_SPREAD, 0.5));
        assert_eq!(sdf.distance(5.0, 5.0), sdf.distance(1.0 + SDF_SPREAD, 1.0 + SDF_SPREAD));
    }
}
