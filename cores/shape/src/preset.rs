use std::sync::{Arc, OnceLock};

use core::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI};

use crate::rounded::{
    self, Contour, Pt, Rounding, Vertex, circle, map_points, rotate_about, rounded_polygon, star,
    symmetric,
};
use crate::{ShapeCommand, ShapePath};

/// A ready-made outline from the expressive shape catalogue.
///
/// Every preset is a single closed contour of lines and cubic Béziers, fitted
/// to the unit square: its larger side is exactly `1.0` and it is centred on
/// `(0.5, 0.5)`. A wide shape such as [`Semicircle`](Self::Semicircle) therefore
/// keeps its proportions instead of being stretched into a square. Scale the
/// path to its final size with a [`ShapeTransform`](crate::ShapeTransform), for
/// example one computed by [`ShapeFit::transform`](crate::ShapeFit::transform).
///
/// Paths are built once per preset and shared afterwards, so
/// [`ShapePreset::path`] and [`ShapePreset::shared`] cost a reference-count
/// bump on the hot path.
///
/// # Examples
///
/// ```
/// use aimer_shape::ShapePreset;
///
/// let heart = ShapePreset::Heart.path();
/// assert!(heart.is_closed());
/// assert!(heart.bounds().max.y <= 1.0);
///
/// // Every preset is listed, in catalogue order.
/// assert_eq!(ShapePreset::ALL.len(), ShapePreset::COUNT);
/// ```
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum ShapePreset {
    /// A perfect circle.
    Circle,
    /// A square with generous rounded corners.
    Square,
    /// A rounded parallelogram leaning to the right.
    Slanted,
    /// A semicircular top on a flat, softly cornered base.
    Arch,
    /// A flattened half disc with short vertical sides.
    Semicircle,
    /// An ellipse tilted 45 degrees.
    Oval,
    /// A capsule tilted 45 degrees.
    Pill,
    /// A rounded equilateral triangle pointing up.
    Triangle,
    /// A triangle with a soft, concave base, like an arrow head.
    Arrow,
    /// A quarter disc with rounded corners.
    Fan,
    /// A rounded rhombus.
    Diamond,
    /// A wide hexagon with flat top and bottom and pointed sides.
    Clamshell,
    /// A rounded pentagon pointing up.
    Pentagon,
    /// A cut-gem silhouette with a flat top and a pointed bottom.
    Gem,
    /// An eight-point rounded star.
    Sunny,
    /// A deeper eight-point rounded star.
    VerySunny,
    /// A four-lobed cookie.
    Cookie4,
    /// A six-lobed cookie.
    Cookie6,
    /// A seven-lobed cookie.
    Cookie7,
    /// A nine-lobed cookie.
    Cookie9,
    /// A twelve-lobed cookie.
    Cookie12,
    /// Four round leaves meeting in sharp notches.
    Clover4,
    /// Eight round leaves meeting in sharp notches.
    Clover8,
    /// A twelve-point star with sharp tips.
    Burst,
    /// A ten-point star with softened tips and valleys.
    SoftBurst,
    /// A fifteen-point star with thin, sharp spikes.
    Boom,
    /// A sixteen-petal star with rounded tips.
    SoftBoom,
    /// Eight petals, the four on the axes longer than the diagonal ones.
    Flower,
    /// A wide cloud made of round bumps.
    Puffy,
    /// A diamond-shaped cloud made of round bumps.
    PuffyDiamond,
    /// An arched top over a gently wavy base, like a cartoon ghost.
    Ghostish,
    /// A circle approximated by square steps.
    PixelCircle,
    /// A right-pointing triangle approximated by square steps.
    PixelTriangle,
    /// Two stacked, slightly overlapping capsules.
    Bun,
    /// A heart.
    Heart,
}

/// How round the corners of [`ShapePreset::Square`] are, as a fraction of its side.
const SQUARE_CORNER: f32 = 0.3;

impl ShapePreset {
    /// The number of presets in the catalogue.
    pub const COUNT: usize = 35;

    /// Every preset, in catalogue order.
    pub const ALL: [Self; Self::COUNT] = [
        Self::Circle,
        Self::Square,
        Self::Slanted,
        Self::Arch,
        Self::Semicircle,
        Self::Oval,
        Self::Pill,
        Self::Triangle,
        Self::Arrow,
        Self::Fan,
        Self::Diamond,
        Self::Clamshell,
        Self::Pentagon,
        Self::Gem,
        Self::Sunny,
        Self::VerySunny,
        Self::Cookie4,
        Self::Cookie6,
        Self::Cookie7,
        Self::Cookie9,
        Self::Cookie12,
        Self::Clover4,
        Self::Clover8,
        Self::Burst,
        Self::SoftBurst,
        Self::Boom,
        Self::SoftBoom,
        Self::Flower,
        Self::Puffy,
        Self::PuffyDiamond,
        Self::Ghostish,
        Self::PixelCircle,
        Self::PixelTriangle,
        Self::Bun,
        Self::Heart,
    ];

    /// The position of this preset in [`ShapePreset::ALL`].
    #[inline]
    pub const fn index(self) -> usize {
        self as usize
    }

    /// A short, human-readable name such as `"4-sided cookie"`.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Circle => "Circle",
            Self::Square => "Square",
            Self::Slanted => "Slanted",
            Self::Arch => "Arch",
            Self::Semicircle => "Semicircle",
            Self::Oval => "Oval",
            Self::Pill => "Pill",
            Self::Triangle => "Triangle",
            Self::Arrow => "Arrow",
            Self::Fan => "Fan",
            Self::Diamond => "Diamond",
            Self::Clamshell => "Clamshell",
            Self::Pentagon => "Pentagon",
            Self::Gem => "Gem",
            Self::Sunny => "Sunny",
            Self::VerySunny => "Very sunny",
            Self::Cookie4 => "4-sided cookie",
            Self::Cookie6 => "6-sided cookie",
            Self::Cookie7 => "7-sided cookie",
            Self::Cookie9 => "9-sided cookie",
            Self::Cookie12 => "12-sided cookie",
            Self::Clover4 => "4-leaf clover",
            Self::Clover8 => "8-leaf clover",
            Self::Burst => "Burst",
            Self::SoftBurst => "Soft burst",
            Self::Boom => "Boom",
            Self::SoftBoom => "Soft boom",
            Self::Flower => "Flower",
            Self::Puffy => "Puffy",
            Self::PuffyDiamond => "Puffy diamond",
            Self::Ghostish => "Ghost-ish",
            Self::PixelCircle => "Pixel circle",
            Self::PixelTriangle => "Pixel triangle",
            Self::Bun => "Bun",
            Self::Heart => "Heart",
        }
    }

    /// The preset's path in the unit square.
    ///
    /// The path is built on first use and shared afterwards. This is
    /// [`ShapePreset::shared`] without the handle.
    #[inline]
    pub fn path(self) -> ShapePath {
        ShapePath::clone(&self.shared())
    }

    /// The corner radius, as a fraction of the shape's side, of a preset that is
    /// a square with circular corners; `None` for every other outline.
    ///
    /// A [`Circle`](Self::Circle) is the limit, `0.5`. These are the presets that
    /// a rounded rectangle can stand in for, which is what a renderer clips with
    /// far more cheaply than it masks with a path: in a square box, a clip with
    /// this radius in every corner covers exactly what the outline does.
    ///
    /// # Examples
    ///
    /// ```
    /// use aimer_shape::ShapePreset;
    ///
    /// assert_eq!(ShapePreset::Circle.corner_radius(), Some(0.5));
    /// assert_eq!(ShapePreset::Heart.corner_radius(), None);
    /// ```
    pub fn corner_radius(self) -> Option<f32> {
        match self {
            Self::Circle => Some(0.5),
            Self::Square => Some(SQUARE_CORNER),
            _ => None,
        }
    }

    /// The preset's path in the unit square as a shared handle.
    ///
    /// Every call returns the same allocation, so a widget that keeps the handle
    /// lets a renderer recognise the path by identity instead of by comparing
    /// commands.
    pub fn shared(self) -> Arc<ShapePath> {
        static PATHS: [OnceLock<Arc<ShapePath>>; ShapePreset::COUNT] =
            [const { OnceLock::new() }; ShapePreset::COUNT];
        Arc::clone(PATHS[self.index()].get_or_init(|| {
            Arc::new(
                ShapePath::try_from_commands(self.commands())
                    .expect("preset outlines are finite closed contours without empty segments"),
            )
        }))
    }

    /// The outline fitted to the unit square.
    fn commands(self) -> Vec<ShapeCommand> {
        let mut commands = self.outline();
        let bounds = ShapePath::try_from_commands(commands.iter().copied())
            .expect("preset outlines are finite closed contours without empty segments")
            .bounds();
        let scale = 1.0 / bounds.width().max(bounds.height());
        let center = bounds.center();
        map_points(&mut commands, |(x, y)| {
            ((x - center.x) * scale + 0.5, (y - center.y) * scale + 0.5)
        });
        commands
    }

    /// The outline in this preset's own coordinates.
    fn outline(self) -> Vec<ShapeCommand> {
        match self {
            Self::Circle => circle((0.5, 0.5), 0.5),
            Self::Square => rounded_polygon(&rect(1.0, 1.0, [r(SQUARE_CORNER); 4])),
            Self::Slanted => rounded_polygon(&symmetric(
                &[v(0.926, 0.970, 0.189, 0.811), v(-0.021, 0.967, 0.187, 0.057)],
                false,
                2,
            )),
            Self::Arch => rounded_polygon(&rect(1.0, 1.0, [r(0.5), r(0.5), r(0.12), r(0.12)])),
            Self::Semicircle => {
                rounded_polygon(&rect(1.0, 0.6, [r(0.5), r(0.5), r(0.08), r(0.08)]))
            }
            Self::Oval => {
                let mut commands = circle((0.0, 0.0), 0.5);
                map_points(&mut commands, |(x, y)| {
                    rotate_about((x, y * 0.64), (0.0, 0.0), -FRAC_PI_4)
                });
                commands
            }
            Self::Pill => {
                let mut commands = rounded_polygon(&rect(1.0, 0.76, [r(0.38); 4]));
                map_points(&mut commands, |p| rotate_about(p, (0.5, 0.38), -FRAC_PI_4));
                commands
            }
            Self::Triangle => rounded_polygon(&rounded::regular(3, r(0.2))),
            Self::Arrow => rounded_polygon(&[
                v(0.5, 0.892, 0.313, 0.0),
                v(-0.216, 1.050, 0.207, 0.0),
                v(0.499, -0.160, 0.15, 0.3),
                v(1.225, 1.060, 0.211, 0.0),
            ]),
            Self::Fan => rounded_polygon(&[
                v(1.004, 1.0, 0.148, 0.417),
                v(0.0, 1.0, 0.151, 0.0),
                v(0.0, -0.003, 0.148, 0.0),
                v(0.978, 0.020, 0.803, 0.0),
            ]),
            Self::Diamond => rounded_polygon(&symmetric(
                &[v(0.5, 1.096, 0.151, 0.524), v(0.04, 0.5, 0.159, 0.0)],
                false,
                2,
            )),
            Self::Clamshell => rounded_polygon(&symmetric(
                &[
                    v(0.171, 0.841, 0.159, 0.0),
                    v(-0.020, 0.5, 0.140, 0.0),
                    v(0.170, 0.159, 0.159, 0.0),
                ],
                true,
                1,
            )),
            Self::Pentagon => rounded_polygon(&symmetric(
                &[
                    v(0.5, -0.009, 0.172, 0.0),
                    v(1.030, 0.365, 0.164, 0.0),
                    v(0.828, 0.970, 0.169, 0.0),
                ],
                true,
                1,
            )),
            Self::Gem => rounded_polygon(&symmetric(
                &[
                    v(0.499, 1.023, 0.241, 0.778),
                    v(-0.005, 0.792, 0.208, 0.0),
                    v(0.073, 0.258, 0.228, 0.0),
                    v(0.433, 0.0, 0.491, 0.0),
                ],
                true,
                1,
            )),
            Self::Sunny => spun(star(8, 0.8, r(0.15), r(0.15)), 0.0),
            Self::VerySunny => spun(star(8, 0.65, r(0.15), r(0.15)), 0.0),
            Self::Cookie4 => spun(star(4, 0.5, r(0.5), r(0.5)), FRAC_PI_4),
            Self::Cookie6 => spun(star(6, 0.75, r(0.5), r(0.5)), 0.0),
            Self::Cookie7 => spun(star(7, 0.8, r(0.5), r(0.5)), 0.0),
            Self::Cookie9 => spun(star(9, 0.8, r(0.5), r(0.5)), 0.0),
            Self::Cookie12 => spun(star(12, 0.8, r(0.5), r(0.5)), 0.0),
            Self::Clover4 => spun(star(4, 0.2, r(0.4), Rounding::SHARP), FRAC_PI_4),
            Self::Clover8 => spun(star(8, 0.5, r(0.4), Rounding::SHARP), PI / 8.0),
            Self::Burst => spun(star(12, 0.7, Rounding::SHARP, Rounding::SHARP), 0.0),
            Self::SoftBurst => spun(star(10, 0.65, r(0.1), r(0.1)), 0.0),
            Self::Boom => spun(star(15, 0.42, Rounding::SHARP, Rounding::SHARP), 0.0),
            Self::SoftBoom => spun(star(16, 0.42, r(0.06), Rounding::SHARP), 0.0),
            Self::Flower => {
                // Tips on the axes are longer than the diagonal ones.
                let mut vertices = star(8, 0.32, r(0.09), Rounding::SHARP);
                for (k, vertex) in vertices.iter_mut().enumerate() {
                    if k % 4 == 2 {
                        vertex.at = (vertex.at.0 * 0.78, vertex.at.1 * 0.78);
                    }
                }
                rounded_polygon(&vertices)
            }
            Self::Puffy => {
                let mut commands =
                    rounded_polygon(&star(12, 0.78, r(0.5), Rounding::SHARP));
                map_points(&mut commands, |(x, y)| (x, y * 0.7));
                commands
            }
            Self::PuffyDiamond => {
                // Small knobs on the axes, bumps along the diagonal sides.
                let mut vertices = star(12, 0.45, r(0.1), Rounding::SHARP);
                for (k, vertex) in vertices.iter_mut().enumerate() {
                    if k % 6 != 0 && k % 2 == 0 {
                        vertex.at = (vertex.at.0 * 0.73, vertex.at.1 * 0.73);
                    }
                }
                rounded_polygon(&vertices)
            }
            Self::Ghostish => ghostish(),
            Self::PixelCircle => staircase(&[
                (3.0, 7.0),
                (2.0, 8.0),
                (1.0, 9.0),
                (0.0, 10.0),
                (0.0, 10.0),
                (0.0, 10.0),
                (0.0, 10.0),
                (1.0, 9.0),
                (2.0, 8.0),
                (3.0, 7.0),
            ]),
            Self::PixelTriangle => staircase(&[
                (0.0, 1.0),
                (0.0, 2.0),
                (0.0, 3.0),
                (0.0, 4.0),
                (0.0, 5.0),
                (0.0, 5.0),
                (0.0, 4.0),
                (0.0, 3.0),
                (0.0, 2.0),
                (0.0, 1.0),
            ]),
            Self::Bun => bun(),
            Self::Heart => rounded_polygon(&[
                v(0.5, 0.27, 0.05, 0.0),
                v(0.78, -0.02, 0.27, 0.0),
                v(1.05, 0.38, 0.34, 0.0),
                v(0.5, 1.0, 0.04, 0.0),
                v(-0.05, 0.38, 0.34, 0.0),
                v(0.22, -0.02, 0.27, 0.0),
            ]),
        }
    }
}

/// A circular rounding of `radius`.
const fn r(radius: f32) -> Rounding {
    Rounding::circular(radius)
}

/// A vertex with a circular-plus-smoothing rounding.
const fn v(x: f32, y: f32, radius: f32, smoothing: f32) -> Vertex {
    Vertex::new(x, y, Rounding::new(radius, smoothing))
}

/// A `width` x `height` rectangle with per-corner rounding, clockwise from the
/// top-left.
fn rect(width: f32, height: f32, corners: [Rounding; 4]) -> [Vertex; 4] {
    [
        Vertex::new(0.0, 0.0, corners[0]),
        Vertex::new(width, 0.0, corners[1]),
        Vertex::new(width, height, corners[2]),
        Vertex::new(0.0, height, corners[3]),
    ]
}

/// Rounds `vertices` after rotating them by `angle` about the origin.
fn spun(mut vertices: Vec<Vertex>, angle: f32) -> Vec<ShapeCommand> {
    for vertex in &mut vertices {
        vertex.at = rotate_about(vertex.at, (0.0, 0.0), angle);
    }
    rounded_polygon(&vertices)
}

/// A straight-edged outline of stacked unit-high rows, each `(left, right)`.
fn staircase(rows: &[(f32, f32)]) -> Vec<ShapeCommand> {
    let mut points: Vec<Pt> = Vec::new();
    for (i, &(_, right)) in rows.iter().enumerate() {
        points.push((right, i as f32));
        points.push((right, i as f32 + 1.0));
    }
    for (i, &(left, _)) in rows.iter().enumerate().rev() {
        points.push((left, i as f32 + 1.0));
        points.push((left, i as f32));
    }
    // Merge repeated points and drop the middle of any straight run, leaving
    // only the real corners.
    points.dedup();
    if points.first() == points.last() {
        points.pop();
    }
    let count = points.len();
    let corners: Vec<Pt> = (0..count)
        .filter(|&i| {
            let (a, b, c) = (points[(i + count - 1) % count], points[i], points[(i + 1) % count]);
            (b.0 - a.0) * (c.1 - b.1) - (b.1 - a.1) * (c.0 - b.0) != 0.0
        })
        .map(|i| points[i])
        .collect();
    let mut contour = Contour::start(corners[0]);
    for &corner in &corners[1..] {
        contour.line_to(corner);
    }
    contour.close()
}

/// Two capsules stacked with a slight overlap, pinched at the waist.
fn bun() -> Vec<ShapeCommand> {
    let radius: f32 = 0.275;
    let (left, right) = (radius, 1.0 - radius);
    let (top_y, bottom_y) = (radius, 1.0 - radius);
    // Where the two end caps cross, measured from a cap's centre.
    let drop = 0.5 - top_y;
    let reach = (radius * radius - drop * drop).sqrt();
    let angle = drop.atan2(reach);
    let mut contour = Contour::start((left, 0.0));
    contour.line_to((right, 0.0));
    contour.arc_to((right, top_y), radius, -FRAC_PI_2, angle);
    contour.arc_to((right, bottom_y), radius, -angle, FRAC_PI_2);
    contour.line_to((left, 1.0));
    contour.arc_to((left, bottom_y), radius, FRAC_PI_2, PI + angle);
    contour.arc_to((left, top_y), radius, PI - angle, 1.5 * PI);
    contour.close()
}

/// A dome over a gently wavy base.
fn ghostish() -> Vec<ShapeCommand> {
    let mut contour = Contour::start((0.0, 0.5));
    contour.arc_to((0.5, 0.5), 0.5, PI, 2.0 * PI);
    contour.line_to((1.0, 0.80));
    contour.cubic_to((1.0, 0.90), (0.94, 0.96), (0.85, 0.96));
    contour.cubic_to((0.72, 0.96), (0.68, 0.90), (0.56, 0.90));
    contour.cubic_to((0.44, 0.90), (0.40, 1.0), (0.27, 1.0));
    contour.cubic_to((0.10, 1.0), (0.0, 0.93), (0.0, 0.80));
    contour.close()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{FillStyle, Point, ShapeColor, ShapeHitTest};

    const SCALE: f32 = 400.0;

    /// Scales a unit path up so the hit-test flattening tolerance (0.25) is
    /// negligible.
    fn scaled(preset: ShapePreset) -> ShapePath {
        let commands: Vec<ShapeCommand> = preset
            .path()
            .commands()
            .iter()
            .map(|command| match *command {
                ShapeCommand::MoveTo { x, y } => ShapeCommand::move_to(x * SCALE, y * SCALE),
                ShapeCommand::LineTo { x, y } => ShapeCommand::line_to(x * SCALE, y * SCALE),
                ShapeCommand::CubicTo {
                    control1_x,
                    control1_y,
                    control2_x,
                    control2_y,
                    x,
                    y,
                } => ShapeCommand::cubic_to(
                    control1_x * SCALE,
                    control1_y * SCALE,
                    control2_x * SCALE,
                    control2_y * SCALE,
                    x * SCALE,
                    y * SCALE,
                ),
                other => other,
            })
            .collect();
        ShapePath::try_from_commands(commands).expect("scaled preset stays valid")
    }

    /// Whether `(x, y)` in unit space is inside the scaled path.
    fn filled(path: &ShapePath, x: f32, y: f32) -> bool {
        let fill = FillStyle::solid(ShapeColor::rgba8(0, 0, 0, 255));
        path.hit_test(
            Point::new(x * SCALE, y * SCALE),
            ShapeHitTest::Fill,
            Some(&fill),
            None,
        )
    }

    fn contains(preset: ShapePreset, x: f32, y: f32) -> bool {
        filled(&scaled(preset), x, y)
    }

    #[test]
    fn catalogue_is_complete_and_indexed() {
        assert_eq!(ShapePreset::ALL.len(), ShapePreset::COUNT);
        for (position, preset) in ShapePreset::ALL.into_iter().enumerate() {
            assert_eq!(preset.index(), position, "{preset:?}");
            assert!(!preset.name().is_empty());
        }
        let mut names: Vec<_> = ShapePreset::ALL.iter().map(|p| p.name()).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), ShapePreset::COUNT, "names must be unique");
    }

    #[test]
    fn every_preset_is_one_closed_contour_fitted_to_the_unit_square() {
        const EPS: f32 = 1e-3;
        for preset in ShapePreset::ALL {
            let path = preset.path();
            assert_eq!(path.contour_count(), 1, "{preset:?}");
            assert!(path.is_closed(), "{preset:?}");
            let bounds = path.bounds();
            assert!(bounds.min.x >= -EPS && bounds.min.y >= -EPS, "{preset:?}");
            assert!(bounds.max.x <= 1.0 + EPS && bounds.max.y <= 1.0 + EPS, "{preset:?}");
            let longest = bounds.width().max(bounds.height());
            assert!((longest - 1.0).abs() < EPS, "{preset:?} longest side {longest}");
            let center = bounds.center();
            assert!(
                (center.x - 0.5).abs() < EPS && (center.y - 0.5).abs() < EPS,
                "{preset:?} centre {center:?}"
            );
        }
    }

    #[test]
    fn shared_hands_out_one_allocation_per_preset() {
        for preset in ShapePreset::ALL {
            assert!(
                Arc::ptr_eq(&preset.shared(), &preset.shared()),
                "{preset:?} must not be rebuilt or reallocated"
            );
            assert_eq!(*preset.shared(), preset.path(), "{preset:?}");
        }
    }

    #[test]
    fn path_is_built_once_and_shared() {
        for preset in ShapePreset::ALL {
            assert_eq!(preset.path().id(), preset.path().id(), "{preset:?}");
            assert_eq!(preset.path(), preset.path(), "{preset:?}");
        }
    }

    #[test]
    fn proportions_follow_the_catalogue() {
        let aspect = |preset: ShapePreset| {
            let bounds = preset.path().bounds();
            bounds.height() / bounds.width()
        };
        assert!((aspect(ShapePreset::Circle) - 1.0).abs() < 1e-3);
        assert!((aspect(ShapePreset::Square) - 1.0).abs() < 1e-3);
        // Wider than tall.
        assert!((0.5..0.75).contains(&aspect(ShapePreset::Semicircle)));
        assert!((0.5..0.8).contains(&aspect(ShapePreset::Clamshell)));
        assert!((0.5..0.8).contains(&aspect(ShapePreset::Puffy)));
        // Equilateral triangle: height is about 0.87 of the width.
        assert!((0.8..0.95).contains(&aspect(ShapePreset::Triangle)));
    }

    #[test]
    fn corner_radius_is_that_of_the_outline_for_the_presets_that_are_rounded_squares() {
        // Only a circle and a rounded square can be told from the box they fill.
        for preset in ShapePreset::ALL {
            let expected = matches!(preset, ShapePreset::Circle | ShapePreset::Square);
            assert_eq!(preset.corner_radius().is_some(), expected, "{preset:?}");
        }
        // The outline's corner arc is centred `radius` in from both sides, so its
        // middle lies `radius * (1 - 1/sqrt 2)` in from each: points a little to
        // either side of it are inside and outside the shape.
        for preset in [ShapePreset::Circle, ShapePreset::Square] {
            let radius = preset.corner_radius().expect("a rounded square");
            let middle = radius * (1.0 - std::f32::consts::FRAC_1_SQRT_2);
            assert!(contains(preset, middle + 0.01, middle + 0.01), "{preset:?} just inside the corner");
            assert!(!contains(preset, middle - 0.01, middle - 0.01), "{preset:?} just outside the corner");
            // And the sides are straight where the corners end, or, for the circle,
            // where there are no sides at all.
            assert!(contains(preset, 0.5, 0.005), "{preset:?} top middle");
        }
        assert_eq!(ShapePreset::Circle.corner_radius(), Some(0.5));
    }

    #[test]
    fn circle_is_round() {
        assert!(contains(ShapePreset::Circle, 0.5, 0.5));
        assert!(contains(ShapePreset::Circle, 0.5 + 0.49, 0.5));
        assert!(!contains(ShapePreset::Circle, 0.5 + 0.51, 0.5));
        assert!(!contains(ShapePreset::Circle, 0.06, 0.06), "corner is outside");
        assert!(contains(ShapePreset::Circle, 0.5 + 0.34, 0.5 + 0.34));
    }

    #[test]
    fn square_rounds_its_corners_but_not_its_sides() {
        assert!(contains(ShapePreset::Square, 0.5, 0.5));
        assert!(contains(ShapePreset::Square, 0.5, 0.01), "top edge middle");
        assert!(contains(ShapePreset::Square, 0.01, 0.5), "left edge middle");
        assert!(!contains(ShapePreset::Square, 0.02, 0.02), "corner is cut");
    }

    #[test]
    fn triangle_points_up() {
        assert!(contains(ShapePreset::Triangle, 0.5, 0.2));
        assert!(contains(ShapePreset::Triangle, 0.5, 0.8));
        assert!(!contains(ShapePreset::Triangle, 0.05, 0.2), "top-left is empty");
        assert!(!contains(ShapePreset::Triangle, 0.95, 0.2), "top-right is empty");
        assert!(contains(ShapePreset::Triangle, 0.15, 0.85), "base corner is filled");
    }

    #[test]
    fn semicircle_is_flat_below_and_round_above() {
        // Shape occupies y in [0.2, 0.8] after centring.
        assert!(contains(ShapePreset::Semicircle, 0.5, 0.75), "near the flat base");
        assert!(!contains(ShapePreset::Semicircle, 0.5, 0.85), "below the base");
        assert!(!contains(ShapePreset::Semicircle, 0.05, 0.3), "above the shoulder");
        assert!(contains(ShapePreset::Semicircle, 0.5, 0.25), "top of the dome");
    }

    #[test]
    fn heart_has_a_notch_at_the_top_and_a_point_below() {
        assert!(!contains(ShapePreset::Heart, 0.5, 0.05), "notch is empty");
        assert!(contains(ShapePreset::Heart, 0.5, 0.55));
        assert!(contains(ShapePreset::Heart, 0.27, 0.2), "left lobe");
        assert!(contains(ShapePreset::Heart, 0.73, 0.2), "right lobe");
        assert!(!contains(ShapePreset::Heart, 0.05, 0.9), "bottom-left corner is empty");
        assert!(!contains(ShapePreset::Heart, 0.95, 0.9), "bottom-right corner is empty");
    }

    #[test]
    fn clover_has_sharp_notches_on_the_axes() {
        assert!(!contains(ShapePreset::Clover4, 0.5, 0.02), "top notch");
        assert!(!contains(ShapePreset::Clover4, 0.02, 0.5), "left notch");
        assert!(contains(ShapePreset::Clover4, 0.5, 0.5));
        assert!(contains(ShapePreset::Clover4, 0.27, 0.27), "upper-left leaf");
        assert!(contains(ShapePreset::Clover4, 0.73, 0.73), "lower-right leaf");
    }

    #[test]
    fn bun_pinches_between_its_two_halves() {
        assert!(contains(ShapePreset::Bun, 0.5, 0.5), "the halves are joined");
        assert!(contains(ShapePreset::Bun, 0.5, 0.05), "top half");
        assert!(contains(ShapePreset::Bun, 0.5, 0.95), "bottom half");
        assert!(!contains(ShapePreset::Bun, 0.02, 0.5), "waist is pinched on the left");
        assert!(!contains(ShapePreset::Bun, 0.98, 0.5), "waist is pinched on the right");
    }

    #[test]
    fn pixel_shapes_only_use_axis_aligned_steps() {
        for preset in [ShapePreset::PixelCircle, ShapePreset::PixelTriangle] {
            let mut previous: Option<(f32, f32)> = None;
            for command in preset.path().commands() {
                match *command {
                    ShapeCommand::MoveTo { x, y } => previous = Some((x, y)),
                    ShapeCommand::LineTo { x, y } => {
                        let (px, py) = previous.expect("line follows a move");
                        assert!(
                            (x - px).abs() < 1e-6 || (y - py).abs() < 1e-6,
                            "{preset:?} has a diagonal edge ({px},{py}) -> ({x},{y})"
                        );
                        previous = Some((x, y));
                    }
                    ShapeCommand::Close => {}
                    other => panic!("{preset:?} must be straight-edged, found {other:?}"),
                }
            }
        }
    }

    #[test]
    fn pixel_triangle_is_flat_on_the_left_and_stepped_on_the_right() {
        // Taller than wide: the outline spans x in [0.25, 0.75].
        assert!(!contains(ShapePreset::PixelTriangle, 0.2, 0.5), "left of the flat edge");
        assert!(contains(ShapePreset::PixelTriangle, 0.27, 0.5));
        assert!(contains(ShapePreset::PixelTriangle, 0.27, 0.02), "flat edge has no steps");
        assert!(contains(ShapePreset::PixelTriangle, 0.73, 0.5), "tip");
        assert!(!contains(ShapePreset::PixelTriangle, 0.73, 0.05), "steps taper off");
    }

    /// Star-like presets repeat every `360 / n` degrees about the centroid of
    /// their filled area. (The outline is centred on its bounds, which for an
    /// odd `n` is not the rotation centre.)
    #[test]
    fn star_presets_have_rotational_symmetry() {
        let cases = [
            (ShapePreset::Sunny, 8),
            (ShapePreset::VerySunny, 8),
            (ShapePreset::Cookie6, 6),
            (ShapePreset::Cookie9, 9),
            (ShapePreset::Cookie12, 12),
            (ShapePreset::Clover4, 4),
            (ShapePreset::Clover8, 8),
            (ShapePreset::Burst, 12),
            (ShapePreset::Boom, 15),
        ];
        const GRID: usize = 48;
        for (preset, folds) in cases {
            let path = scaled(preset);
            let (mut sum_x, mut sum_y, mut count) = (0.0, 0.0, 0.0);
            for row in 0..GRID {
                for column in 0..GRID {
                    let x = (column as f32 + 0.5) / GRID as f32;
                    let y = (row as f32 + 0.5) / GRID as f32;
                    if filled(&path, x, y) {
                        sum_x += x;
                        sum_y += y;
                        count += 1.0;
                    }
                }
            }
            let (cx, cy) = (sum_x / count, sum_y / count);
            let (sin, cos) = (core::f32::consts::TAU / folds as f32).sin_cos();
            let mut mismatches = 0;
            for row in 0..GRID {
                for column in 0..GRID {
                    let dx = (column as f32 + 0.5) / GRID as f32 - cx;
                    let dy = (row as f32 + 0.5) / GRID as f32 - cy;
                    let (rx, ry) = (dx * cos - dy * sin, dx * sin + dy * cos);
                    if filled(&path, cx + dx, cy + dy) != filled(&path, cx + rx, cy + ry) {
                        mismatches += 1;
                    }
                }
            }
            // Samples that straddle the outline may disagree; a wrong fold
            // count would disagree on a large share of the area.
            assert!(
                mismatches * 100 < GRID * GRID,
                "{preset:?} is not {folds}-fold symmetric: {mismatches}/{}",
                GRID * GRID
            );
        }
    }
}
