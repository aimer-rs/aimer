//! Corner-rounding polygon engine behind [`ShapePreset`](crate::ShapePreset).
//!
//! A polygon is described by its vertices and, per vertex, a [`Rounding`]. Each
//! rounded corner is replaced by one cubic that is tangent to both adjoining
//! edges, so the outline stays `G1` continuous wherever it is rounded. All
//! geometry here is plain `f32` in an arbitrary local space; the caller
//! normalises the finished contour.

use core::f32::consts::{FRAC_PI_2, PI, TAU};

use crate::ShapeCommand;

/// A 2D point as `(x, y)`, `y` growing downwards.
pub(crate) type Pt = (f32, f32);

/// Distances below this are treated as "the same point" so no zero-length
/// segment reaches the path validator.
const EPS: f32 = 1e-5;

/// How a single polygon corner is rounded.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Rounding {
    /// Radius of the circle the corner is tangent to.
    pub radius: f32,
    /// How far the rounding is stretched along the edges, as a fraction of the
    /// circular cut. `0` is a circular corner; larger values ease in and out
    /// over a longer stretch, which reads as a softer, squircle-like corner.
    pub smoothing: f32,
}

impl Rounding {
    /// A sharp corner.
    pub const SHARP: Self = Self::new(0.0, 0.0);

    pub const fn new(radius: f32, smoothing: f32) -> Self {
        Self { radius, smoothing }
    }

    /// A circular corner of `radius`.
    pub const fn circular(radius: f32) -> Self {
        Self::new(radius, 0.0)
    }
}

/// A polygon corner and how it is rounded.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Vertex {
    pub at: Pt,
    pub rounding: Rounding,
}

impl Vertex {
    pub const fn new(x: f32, y: f32, rounding: Rounding) -> Self {
        Self {
            at: (x, y),
            rounding,
        }
    }
}

/// Rotates `p` by `angle` radians about `about`.
pub(crate) fn rotate_about(p: Pt, about: Pt, angle: f32) -> Pt {
    let (sin, cos) = angle.sin_cos();
    let (dx, dy) = (p.0 - about.0, p.1 - about.1);
    (about.0 + dx * cos - dy * sin, about.1 + dx * sin + dy * cos)
}

/// Vertices of a regular star with `points` outer tips, the first one pointing
/// up. Outer tips sit on the unit circle and valleys on `inner`.
pub(crate) fn star(points: usize, inner: f32, outer: Rounding, valley: Rounding) -> Vec<Vertex> {
    (0..points * 2)
        .map(|k| {
            let angle = -FRAC_PI_2 + k as f32 * PI / points as f32;
            let (radius, rounding) = if k % 2 == 0 {
                (1.0, outer)
            } else {
                (inner, valley)
            };
            Vertex::new(radius * angle.cos(), radius * angle.sin(), rounding)
        })
        .collect()
}

/// A regular polygon with `sides` corners on the unit circle, the first one
/// pointing up.
pub(crate) fn regular(sides: usize, rounding: Rounding) -> Vec<Vertex> {
    (0..sides)
        .map(|k| {
            let angle = -FRAC_PI_2 + k as f32 * TAU / sides as f32;
            Vertex::new(angle.cos(), angle.sin(), rounding)
        })
        .collect()
}

/// Expands a half outline into a full one.
///
/// With `mirror`, the vertices are reflected across the vertical line
/// `x = 0.5` and appended in reverse; vertices lying on that line are not
/// duplicated. The result is then repeated `repeat` times, each copy rotated by
/// a further `360 / repeat` degrees about `(0.5, 0.5)`.
pub(crate) fn symmetric(half: &[Vertex], mirror: bool, repeat: usize) -> Vec<Vertex> {
    let mut base = half.to_vec();
    if mirror {
        base.extend(
            half.iter()
                .rev()
                .filter(|v| (v.at.0 - 0.5).abs() > 0.01)
                .map(|v| Vertex {
                    at: (1.0 - v.at.0, v.at.1),
                    rounding: v.rounding,
                }),
        );
    }
    let mut all = Vec::with_capacity(base.len() * repeat);
    for copy in 0..repeat {
        let angle = copy as f32 * TAU / repeat as f32;
        all.extend(base.iter().map(|v| Vertex {
            at: rotate_about(v.at, (0.5, 0.5), angle),
            rounding: v.rounding,
        }));
    }
    all
}

/// Appends commands to a contour, dropping segments that would be zero-length.
pub(crate) struct Contour {
    commands: Vec<ShapeCommand>,
    current: Pt,
}

impl Contour {
    pub fn start(at: Pt) -> Self {
        Self {
            commands: vec![ShapeCommand::move_to(at.0, at.1)],
            current: at,
        }
    }

    pub fn line_to(&mut self, to: Pt) {
        if near(self.current, to) {
            return;
        }
        self.commands.push(ShapeCommand::line_to(to.0, to.1));
        self.current = to;
    }

    pub fn cubic_to(&mut self, c1: Pt, c2: Pt, to: Pt) {
        if near(self.current, to) && near(self.current, c1) && near(self.current, c2) {
            return;
        }
        self.commands
            .push(ShapeCommand::cubic_to(c1.0, c1.1, c2.0, c2.1, to.0, to.1));
        self.current = to;
    }

    /// Appends the circular arc of `radius` about `center` from `from` to `to`
    /// radians (angles grow clockwise on screen), as cubics of at most a
    /// quarter turn each.
    pub fn arc_to(&mut self, center: Pt, radius: f32, from: f32, to: f32) {
        let sweep = to - from;
        let steps = (sweep.abs() / FRAC_PI_2).ceil().max(1.0) as usize;
        let step = sweep / steps as f32;
        let k = 4.0 / 3.0 * (step / 4.0).tan();
        let on = |a: f32| (center.0 + radius * a.cos(), center.1 + radius * a.sin());
        for i in 0..steps {
            let a0 = from + step * i as f32;
            let a1 = a0 + step;
            let (p0, p3) = (on(a0), on(a1));
            let c1 = (p0.0 - k * radius * a0.sin(), p0.1 + k * radius * a0.cos());
            let c2 = (p3.0 + k * radius * a1.sin(), p3.1 - k * radius * a1.cos());
            self.cubic_to(c1, c2, p3);
        }
    }

    pub fn close(mut self) -> Vec<ShapeCommand> {
        self.commands.push(ShapeCommand::Close);
        self.commands
    }
}

fn near(a: Pt, b: Pt) -> bool {
    (a.0 - b.0).abs() <= EPS && (a.1 - b.1).abs() <= EPS
}

/// A full circle of `radius` about `center` as four cubics.
pub(crate) fn circle(center: Pt, radius: f32) -> Vec<ShapeCommand> {
    let mut contour = Contour::start((center.0 + radius, center.1));
    contour.arc_to(center, radius, 0.0, TAU);
    contour.close()
}

/// Applies `f` to every point of `commands`.
pub(crate) fn map_points(commands: &mut [ShapeCommand], f: impl Fn(Pt) -> Pt) {
    for command in commands {
        match command {
            ShapeCommand::MoveTo { x, y } | ShapeCommand::LineTo { x, y } => {
                (*x, *y) = f((*x, *y));
            }
            ShapeCommand::CubicTo {
                control1_x,
                control1_y,
                control2_x,
                control2_y,
                x,
                y,
            } => {
                (*control1_x, *control1_y) = f((*control1_x, *control1_y));
                (*control2_x, *control2_y) = f((*control2_x, *control2_y));
                (*x, *y) = f((*x, *y));
            }
            _ => {}
        }
    }
}

/// A corner after its cut distances have been resolved against its edges.
struct Corner {
    at: Pt,
    /// Unit vector towards the previous vertex.
    towards_prev: Pt,
    /// Unit vector towards the next vertex.
    towards_next: Pt,
    /// Distance from the vertex to the circular arc's tangent points.
    arc_cut: f32,
    /// Distance from the vertex to the near end of the arc's control handle.
    handle: f32,
    /// Where the rounding starts and ends along an edge, measured from `at`.
    cut: f32,
}

/// Rounds the corners of a closed polygon and returns its closed contour.
///
/// A corner's radius is shared out between its two edges: where two adjoining
/// corners would overlap on an edge, both are scaled down proportionally, and
/// smoothing is given up before radius is.
///
/// # Panics
///
/// Panics in debug builds if fewer than three vertices are given.
pub(crate) fn rounded_polygon(vertices: &[Vertex]) -> Vec<ShapeCommand> {
    let n = vertices.len();
    debug_assert!(n >= 3, "a polygon needs at least three vertices");

    // Raw circular cut `d = r / tan(theta / 2)` for every corner.
    let mut corners: Vec<Corner> = (0..n)
        .map(|i| {
            let at = vertices[i].at;
            let prev = vertices[(i + n - 1) % n].at;
            let next = vertices[(i + 1) % n].at;
            let towards_prev = unit((prev.0 - at.0, prev.1 - at.1));
            let towards_next = unit((next.0 - at.0, next.1 - at.1));
            let cos = (towards_prev.0 * towards_next.0 + towards_prev.1 * towards_next.1)
                .clamp(-1.0, 1.0);
            let theta = cos.acos();
            let radius = vertices[i].rounding.radius;
            // A straight or razor-thin corner cannot be rounded.
            let arc_cut = if radius > 0.0 && theta > 1e-3 && theta < PI - 1e-3 {
                radius / (theta / 2.0).tan()
            } else {
                0.0
            };
            Corner {
                at,
                towards_prev,
                towards_next,
                arc_cut,
                handle: 0.0,
                cut: 0.0,
            }
        })
        .collect();

    // Resolve overlaps edge by edge.
    let mut radius_scale = vec![1.0f32; n];
    let mut smoothing_scale = vec![1.0f32; n];
    for a in 0..n {
        let b = (a + 1) % n;
        let length = dist(corners[a].at, corners[b].at);
        let shared = corners[a].arc_cut + corners[b].arc_cut;
        let fit = if shared > length { length / shared } else { 1.0 };
        let spare = length - fit * shared;
        let wanted = fit
            * (corners[a].arc_cut * vertices[a].rounding.smoothing
                + corners[b].arc_cut * vertices[b].rounding.smoothing);
        let ease = if wanted > 1e-9 {
            (spare / wanted).min(1.0)
        } else {
            1.0
        };
        for index in [a, b] {
            radius_scale[index] = radius_scale[index].min(fit);
            smoothing_scale[index] = smoothing_scale[index].min(ease);
        }
    }

    for (i, corner) in corners.iter_mut().enumerate() {
        let rounding = vertices[i].rounding;
        let scale = radius_scale[i];
        let arc_cut = corner.arc_cut * scale;
        let cut = arc_cut * (1.0 + rounding.smoothing * smoothing_scale[i]);
        // Tangent handle of the circular arc that spans the turn `pi - theta`.
        let radius = rounding.radius * scale;
        let theta = {
            let cos = (corner.towards_prev.0 * corner.towards_next.0
                + corner.towards_prev.1 * corner.towards_next.1)
                .clamp(-1.0, 1.0);
            cos.acos()
        };
        let tangent = if arc_cut > 0.0 {
            4.0 / 3.0 * ((PI - theta) / 4.0).tan() * radius
        } else {
            0.0
        };
        corner.arc_cut = arc_cut;
        corner.cut = cut;
        // The control point stays where the circle's own handle would end, so
        // stretching the cut with smoothing keeps the tangents unchanged.
        corner.handle = arc_cut - tangent;
    }

    let toward = |corner: &Corner, direction: Pt, distance: f32| {
        (
            corner.at.0 + direction.0 * distance,
            corner.at.1 + direction.1 * distance,
        )
    };
    let entry = |corner: &Corner| toward(corner, corner.towards_prev, corner.cut);
    let exit = |corner: &Corner| toward(corner, corner.towards_next, corner.cut);
    let round = |contour: &mut Contour, corner: &Corner| {
        if corner.arc_cut > 0.0 {
            contour.cubic_to(
                toward(corner, corner.towards_prev, corner.handle),
                toward(corner, corner.towards_next, corner.handle),
                exit(corner),
            );
        }
    };

    let mut contour = Contour::start(exit(&corners[0]));
    for corner in corners.iter().skip(1) {
        contour.line_to(entry(corner));
        round(&mut contour, corner);
    }
    contour.line_to(entry(&corners[0]));
    round(&mut contour, &corners[0]);
    contour.close()
}

fn dist(a: Pt, b: Pt) -> f32 {
    ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt()
}

fn unit(v: Pt) -> Pt {
    let length = (v.0 * v.0 + v.1 * v.1).sqrt();
    if length > 0.0 {
        (v.0 / length, v.1 / length)
    } else {
        (0.0, 0.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ShapePath;

    fn square(rounding: Rounding) -> Vec<Vertex> {
        [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)]
            .into_iter()
            .map(|(x, y)| Vertex::new(x, y, rounding))
            .collect()
    }

    fn build(commands: Vec<ShapeCommand>) -> ShapePath {
        ShapePath::try_from_commands(commands).expect("engine output is a valid path")
    }

    #[test]
    fn sharp_polygon_keeps_its_corners() {
        let commands = rounded_polygon(&square(Rounding::SHARP));
        assert_eq!(
            commands,
            vec![
                ShapeCommand::move_to(0.0, 0.0),
                ShapeCommand::line_to(1.0, 0.0),
                ShapeCommand::line_to(1.0, 1.0),
                ShapeCommand::line_to(0.0, 1.0),
                ShapeCommand::line_to(0.0, 0.0),
                ShapeCommand::Close,
            ]
        );
    }

    #[test]
    fn rounded_square_stays_inside_its_box_and_cuts_corners() {
        let path = build(rounded_polygon(&square(Rounding::circular(0.25))));
        let bounds = path.bounds();
        assert!((bounds.min.x - 0.0).abs() < 1e-6 && (bounds.max.x - 1.0).abs() < 1e-6);
        assert!((bounds.min.y - 0.0).abs() < 1e-6 && (bounds.max.y - 1.0).abs() < 1e-6);
        // Four straight edges plus four corner cubics.
        let cubics = path
            .commands()
            .iter()
            .filter(|c| matches!(c, ShapeCommand::CubicTo { .. }))
            .count();
        assert_eq!(cubics, 4);
    }

    #[test]
    fn circular_corner_is_a_good_quarter_circle() {
        // The cubic for a right-angle corner of radius r peaks r*(1-cos 45deg)
        // short of the vertex along the diagonal.
        let commands = rounded_polygon(&square(Rounding::circular(0.25)));
        let ShapeCommand::CubicTo {
            control1_x,
            control1_y,
            control2_x,
            control2_y,
            x,
            y,
        } = commands[2]
        else {
            panic!("expected the first corner cubic, got {:?}", commands[2]);
        };
        // Top-right corner: from (0.75, 0) to (1, 0.25) around (0.75, 0.25).
        let mid = (
            0.125 * 0.75 + 0.375 * control1_x + 0.375 * control2_x + 0.125 * x,
            0.125 * 0.0 + 0.375 * control1_y + 0.375 * control2_y + 0.125 * y,
        );
        let radial = ((mid.0 - 0.75).powi(2) + (mid.1 - 0.25).powi(2)).sqrt();
        assert!((radial - 0.25).abs() < 1e-3, "radius {radial}");
    }

    #[test]
    fn oversized_radius_is_clamped_to_the_edges() {
        let path = build(rounded_polygon(&square(Rounding::circular(10.0))));
        let bounds = path.bounds();
        assert!(bounds.min.x >= -1e-6 && bounds.max.x <= 1.0 + 1e-6);
        assert!(bounds.min.y >= -1e-6 && bounds.max.y <= 1.0 + 1e-6);
        // Rounding the whole square this way gives a circle.
        let mid = bounds.center();
        assert!((mid.x - 0.5).abs() < 1e-6 && (mid.y - 0.5).abs() < 1e-6);
    }

    #[test]
    fn smoothing_never_pushes_a_cut_past_its_edge() {
        let path = build(rounded_polygon(&square(Rounding::new(0.2, 5.0))));
        let bounds = path.bounds();
        assert!(bounds.min.x >= -1e-6 && bounds.max.x <= 1.0 + 1e-6);
        assert!(bounds.min.y >= -1e-6 && bounds.max.y <= 1.0 + 1e-6);
        for command in path.commands() {
            if let ShapeCommand::CubicTo { x, y, .. } = *command {
                assert!(x.is_finite() && y.is_finite());
            }
        }
    }

    #[test]
    fn straight_vertex_is_left_alone() {
        // A vertex halfway along an edge has a 180 degree corner.
        let vertices = [
            Vertex::new(0.0, 0.0, Rounding::SHARP),
            Vertex::new(0.5, 0.0, Rounding::circular(0.2)),
            Vertex::new(1.0, 0.0, Rounding::SHARP),
            Vertex::new(1.0, 1.0, Rounding::SHARP),
        ];
        let path = build(rounded_polygon(&vertices));
        assert!(path.commands().iter().all(|c| !matches!(c, ShapeCommand::CubicTo { .. })));
    }

    #[test]
    fn star_alternates_tips_and_valleys() {
        let vertices = star(5, 0.5, Rounding::SHARP, Rounding::SHARP);
        assert_eq!(vertices.len(), 10);
        let radius = |v: &Vertex| (v.at.0.powi(2) + v.at.1.powi(2)).sqrt();
        for (k, vertex) in vertices.iter().enumerate() {
            let expected = if k % 2 == 0 { 1.0 } else { 0.5 };
            assert!((radius(vertex) - expected).abs() < 1e-6);
        }
        // The first tip points up.
        assert!((vertices[0].at.0).abs() < 1e-6 && (vertices[0].at.1 + 1.0).abs() < 1e-6);
    }

    #[test]
    fn symmetric_mirrors_and_repeats() {
        let half = [
            Vertex::new(0.5, 0.0, Rounding::SHARP),
            Vertex::new(1.0, 0.5, Rounding::SHARP),
        ];
        // Mirroring skips the vertex on the axis: top, right, left.
        let mirrored = symmetric(&half, true, 1);
        assert_eq!(mirrored.len(), 3);
        assert!((mirrored[2].at.0 - 0.0).abs() < 1e-6);
        // Repeating twice rotates the copy half a turn about the centre.
        let twice = symmetric(&half, false, 2);
        assert_eq!(twice.len(), 4);
        assert!((twice[2].at.0 - 0.5).abs() < 1e-5 && (twice[2].at.1 - 1.0).abs() < 1e-5);
    }

    #[test]
    fn circle_helper_is_round() {
        let path = build(circle((0.0, 0.0), 2.0));
        let bounds = path.bounds();
        assert!((bounds.max.x - 2.0).abs() < 1e-4 && (bounds.min.y + 2.0).abs() < 1e-4);
    }
}
