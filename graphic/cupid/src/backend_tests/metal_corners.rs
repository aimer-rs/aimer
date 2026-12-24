//! Circular and continuous corners, read back from every pipeline that rounds.
//!
//! A continuous radius reaches the shaders as a negative number. With a radius
//! of 100 on a 320 pixel box the two shapes disagree at pixel `(95, 0)`: a
//! circular arc is nearly flat there, so the pixel is covered, while the
//! continuous curve is still turning and passes under it.

use std::sync::Arc;

use aimer_metal::*;
use objc2_metal::MTLPixelFormat;

use crate::backend::*;
use crate::pipeline::material::{MATERIAL_PIPELINE_NAME, MaterialClip, MaterialKind, MaterialRequest};
use crate::render_list::DrawList;
use crate::renderer::RendererImpl;
use crate::svg::{
    SvgColor, SvgElementKind, SvgFill, SvgFillRule, SvgGeometry, SvgNode, SvgNodeId, SvgPaintOrder, SvgPathCommand,
    SvgScene, SvgTransform, SvgViewport,
};
use crate::utilities::{Color, Rect};

const SIDE: u32 = 320;
const BOX: Rect = Rect {
    x: 0.0,
    y: 0.0,
    width: 320.0,
    height: 320.0,
};
const INSET: Rect = Rect {
    x: 20.0,
    y: 20.0,
    width: 280.0,
    height: 280.0,
};
const FORMAT: MTLPixelFormat = MTLPixelFormat::RGBA8Unorm;
const CIRCULAR: f32 = 100.0;
const CONTINUOUS: f32 = -100.0;

fn render(backend: &MetalBackend, record: impl FnOnce(&mut DrawList)) -> Vec<u8> {
    let mut renderer = RendererImpl::<MetalBackend>::new(backend, FORMAT);
    let mut draw = DrawList::new();
    record(&mut draw);
    let target = backend.create_texture(&TextureDescriptor {
        label: Some("corner style target".to_string()),
        size: (SIDE, SIDE, 1),
        mip_level_count: 1,
        sample_count: 1,
        dimension: TextureDimension::D2,
        format: FORMAT,
        usage: vec![TextureUsage::RenderAttachment, TextureUsage::CopySrc],
    });
    let view = backend.create_texture_view(&target, "corner style view");
    renderer.render(backend, &view, SIDE, SIDE, false, &draw);
    let bytes = u64::from(SIDE * SIDE * 4);
    let readback = backend.create_buffer(&BufferDescriptor {
        label: Some("corner style readback".to_string()),
        size: bytes,
        usage: vec![BufferUsage::CopyDst, BufferUsage::MapRead],
    });
    let mut encoder = backend.create_command_encoder("corner style readback");
    backend.copy_texture_to_buffer(
        &mut encoder,
        &TexelCopyTextureInfo {
            texture: &target,
            mip_level: 0,
            origin: Origin3d::ZERO,
            aspect: TextureAspect::All,
        },
        &TexelCopyBufferInfo {
            buffer: &readback,
            layout: TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(SIDE * 4),
                rows_per_image: Some(SIDE),
            },
        },
        Extent3d {
            width: SIDE,
            height: SIDE,
            depth_or_array_layers: 1,
        },
    );
    backend.submit(encoder);
    backend.read_buffer(&readback, bytes)
}

fn pixel(data: &[u8], x: u32, y: u32) -> [u8; 4] {
    let offset = ((y * SIDE + x) * 4) as usize;
    [data[offset], data[offset + 1], data[offset + 2], data[offset + 3]]
}

fn fill(draw: &mut DrawList, rect: Rect, radius: f32) {
    draw.fill_rect(rect, Color::red(), [radius; 4], [0.0; 4], Color::transparent());
}

fn clipped(draw: &mut DrawList, radius: f32, content: impl FnOnce(&mut DrawList)) {
    draw.push_clip_rounded(BOX, [radius; 4]);
    content(draw);
    draw.pop_clip();
}

fn square_svg() -> Arc<SvgScene> {
    Arc::new(SvgScene {
        viewport: SvgViewport {
            width: 10.0,
            height: 10.0,
        },
        nodes: Arc::new([SvgNode {
            node_id: SvgNodeId(0),
            svg_id: None,
            classes: Arc::new([]),
            element: SvgElementKind::Path,
            is_definition: false,
            definition_owner: None,
            clip_path: None,
            mask: None,
            filter: None,
            parent: None,
            children: Arc::new([]),
            transform: SvgTransform::default(),
            opacity: 1.0,
            geometry: Some(0),
            fill_rule: SvgFillRule::NonZero,
            fill: Some(SvgFill {
                color: SvgColor::rgba8(255, 0, 0, 255),
                rule: SvgFillRule::NonZero,
            }),
            stroke: None,
            fill_paint: None,
            stroke_paint: None,
            paint_order: SvgPaintOrder::FillAndStroke,
            visible: true,
        }]),
        geometries: Arc::new([SvgGeometry {
            commands: Arc::new([
                SvgPathCommand::MoveTo { x: 0.0, y: 0.0 },
                SvgPathCommand::LineTo { x: 10.0, y: 0.0 },
                SvgPathCommand::LineTo { x: 10.0, y: 10.0 },
                SvgPathCommand::LineTo { x: 0.0, y: 10.0 },
                SvgPathCommand::Close,
            ]),
        }]),
        resources: Arc::new(crate::svg::SvgResourceGraph::empty()),
    })
}

fn material(kind: MaterialKind, radius: f32) -> MaterialRequest {
    let mut request = MaterialRequest::new(kind, [0.0, 0.0, 320.0, 320.0]);
    request.corner_radii = [radius; 4];
    request.tint = [1.0, 0.0, 0.0, 1.0];
    request.opacity = 1.0;
    request.shadow_color = [0.0; 4];
    request.border_color = [1.0, 0.0, 0.0, 1.0];
    request.border_width = 4.0;
    request
}

type Scene = fn(&mut DrawList, f32);

#[test]
fn every_rounded_pipeline_draws_both_corner_styles_on_metal() {
    let Some(backend) = MetalBackend::new() else {
        eprintln!("skipping: this host exposes no Metal device");
        return;
    };

    let scenes: [(&str, Scene); 11] = [
        ("rect fill", |draw, radius| fill(draw, BOX, radius)),
        ("rect clip", |draw, radius| {
            clipped(draw, radius, |draw| fill(draw, BOX, 0.0))
        }),
        ("image clip", |draw, radius| {
            let texture = draw.load_image(&[[255, 0, 0, 255]; 4].concat(), 2, 2);
            clipped(draw, radius, |draw| draw.draw_image(BOX, texture));
        }),
        ("svg clip", |draw, radius| {
            clipped(draw, radius, |draw| draw.draw_svg(square_svg(), BOX, Arc::from([])));
        }),
        ("text decoration clip", |draw, radius| {
            clipped(draw, radius, |draw| {
                draw.draw_text_decoration(Rect::new(0.0, 0.0, 320.0, 12.0), Color::red(), 0, 12.0, 8.0);
            });
        }),
        ("material shape", |draw, radius| {
            draw.draw_custom(MATERIAL_PIPELINE_NAME, material(MaterialKind::Glass, radius));
        }),
        // A custom command carries its own clip; the draw list's does not reach it.
        ("material clip", |draw, radius| {
            let mut request = material(MaterialKind::Glass, 0.0);
            request.clip = Some(MaterialClip {
                rect: [0.0, 0.0, 320.0, 320.0],
                corner_radii: [radius; 4],
            });
            draw.draw_custom(MATERIAL_PIPELINE_NAME, request);
        }),
        ("light edge", |draw, radius| {
            draw.draw_custom(MATERIAL_PIPELINE_NAME, material(MaterialKind::LightEdge, radius));
        }),
        // The outline and the shadow grow a radius of 80 out to 100.
        ("outline", |draw, radius| {
            let inner = radius - 20.0 * radius.signum();
            draw.fill_rect_with_outline(
                INSET,
                Color::red(),
                [inner; 4],
                [0.0; 4],
                Color::transparent(),
                [20.0; 4],
                Color::red(),
            );
        }),
        ("shadow spread", |draw, radius| {
            let inner = radius - 20.0 * radius.signum();
            draw.draw_shadow_rect(INSET, Color::red(), [0.0, 0.0, 0.0, 20.0], [inner; 4], false, [0.0; 3]);
        }),
        // A 20 pixel border shrinks 100 to 80 for the fill inside it, whose
        // edge is probed 20 pixels further in than the others.
        ("border inner edge", |draw, radius| {
            draw.fill_rect(BOX, Color::green(), [radius; 4], [20.0; 4], Color::red());
        }),
    ];

    let mut failures = Vec::new();
    for (name, scene) in scenes {
        let circular = render(&backend, |draw| scene(draw, CIRCULAR));
        let continuous = render(&backend, |draw| scene(draw, CONTINUOUS));
        if name == "border inner edge" {
            // Green where the circular fill reaches, red border where the
            // continuous fill has not started yet.
            let (round, smooth) = (pixel(&circular, 95, 20), pixel(&continuous, 95, 20));
            if !(round[1] > 200 && smooth[0] > 200 && smooth[1] < 60) {
                failures.push(format!("{name}: circular {round:?}, continuous {smooth:?}"));
            }
            continue;
        }
        let (round, smooth) = (pixel(&circular, 95, 0), pixel(&continuous, 95, 0));
        // Far enough in that both shapes cover it, and a corner both leave out.
        let (inside, corner) = (pixel(&continuous, 160, 3), pixel(&continuous, 3, 3));
        // The edge light is a thin, faint ring: lit on the outline only.
        let passes = if name == "light edge" {
            round[3] > 8 && smooth[3] < 4 && corner[3] < 4
        } else {
            round[3] > 100 && smooth[3] < 30 && inside[3] > 100 && corner[3] < 30
        };
        if !passes {
            failures.push(format!(
                "{name}: circular {round:?}, continuous {smooth:?}, inside {inside:?}, corner {corner:?}"
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// How far along an edge Apple's continuous corner reaches, in radii.
const REACH: f32 = 1.528665;

/// The half of Apple's corner that ends on one edge, from that end to the
/// diagonal, as `(along the edge, in from the edge)` in radii. These are the
/// control points of SwiftUI's `RoundedRectangle(style: .continuous)`; `reach`
/// is the room the corner has along this edge.
fn apple_half(reach: f32) -> Vec<(f32, f32)> {
    let outer = [
        (reach, 0.0),
        (0.96 + 0.24304 * (reach - 1.0), 0.0),
        (0.82 + 0.09156 * (reach - 1.0), 0.0),
        (0.63149, 0.07491),
    ];
    let middle = [
        (0.63149, 0.07491),
        (0.37282, 0.16906),
        (0.16906, 0.37282),
        (0.07491, 0.63149),
    ];
    let point = |p: [(f32, f32); 4], s: f32| {
        let u = 1.0 - s;
        let weights = [u * u * u, 3.0 * u * u * s, 3.0 * u * s * s, s * s * s];
        let along: f32 = (0..4).map(|i| weights[i] * p[i].0).sum();
        let inward: f32 = (0..4).map(|i| weights[i] * p[i].1).sum();
        (along, inward)
    };
    (0..=60)
        .map(|i| point(outer, i as f32 / 60.0))
        .chain((1..=30).map(|i| point(middle, i as f32 / 60.0)))
        .collect()
}

fn segment_distance(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let length = dx * dx + dy * dy;
    let t = if length > 0.0 {
        (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / length).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (p.0 - a.0 - t * dx).hypot(p.1 - a.1 - t * dy)
}

/// One corner as SwiftUI draws it, in pixels: its radius and how far along the
/// horizontal and the vertical edge its curve starts. All zero is square.
type Corner = (f32, f32, f32);

const SQUARE: Corner = (0.0, 0.0, 0.0);

/// The outline of a box whose corners are top-left, top-right, bottom-right and
/// bottom-left, clockwise.
fn apple_outline(width: f32, height: f32, corners: [Corner; 4]) -> Vec<(f32, f32)> {
    let mut outline = Vec::new();
    for (index, (radius, reach_x, reach_y)) in corners.into_iter().enumerate() {
        let from_corner = |x: f32, y: f32| {
            (
                if index == 0 || index == 3 { x } else { width - x },
                if index < 2 { y } else { height - y },
            )
        };
        if radius == 0.0 {
            outline.push(from_corner(0.0, 0.0));
            continue;
        }
        // From the diagonal out to the end on each edge.
        let across: Vec<_> = apple_half(reach_x / radius)
            .into_iter()
            .map(|(along, inward)| from_corner(along * radius, inward * radius))
            .collect();
        let down: Vec<_> = apple_half(reach_y / radius)
            .into_iter()
            .map(|(along, inward)| from_corner(inward * radius, along * radius))
            .collect();
        // Clockwise leaves a vertical edge at the top-left and bottom-right.
        if index % 2 == 0 {
            outline.extend(down.iter().copied().chain(across.iter().rev().copied()));
        } else {
            outline.extend(across.iter().copied().chain(down.iter().rev().copied()));
        }
    }
    outline
}

/// The largest alpha difference between a rendered box and Apple's path, over
/// the pixels near the outline.
fn worst_alpha_error(pixels: &[u8], width: f32, height: f32, corners: [Corner; 4]) -> (f32, u32, u32) {
    let outline = apple_outline(width, height, corners);
    let mut worst = (0.0, 0, 0);
    for y in 0..height as u32 {
        for x in 0..width as u32 {
            let p = (x as f32 + 0.5, y as f32 + 0.5);
            let mut distance = f32::MAX;
            let mut inside = false;
            for (i, &a) in outline.iter().enumerate() {
                let b = outline[(i + 1) % outline.len()];
                distance = distance.min(segment_distance(p, a, b));
                if (a.1 > p.1) != (b.1 > p.1) && p.0 < a.0 + (p.1 - a.1) / (b.1 - a.1) * (b.0 - a.0) {
                    inside = !inside;
                }
            }
            if distance > 2.0 {
                continue;
            }
            let signed = if inside { -distance } else { distance };
            // The shader's one pixel `smoothstep` across the edge.
            let t = (signed + 0.5).clamp(0.0, 1.0);
            let expected = 255.0 * (1.0 - t * t * (3.0 - 2.0 * t));
            let error = (expected - f32::from(pixel(pixels, x, y)[3])).abs();
            if error > worst.0 {
                worst = (error, x, y);
            }
        }
    }
    worst
}

#[test]
fn continuous_corners_follow_apples_curve_on_metal() {
    let Some(backend) = MetalBackend::new() else {
        eprintln!("skipping: this host exposes no Metal device");
        return;
    };
    // Room on both edges, a button short on room, unequal room, and a pill.
    let mut failures = Vec::new();
    for (width, height, radius) in [
        (320.0_f32, 320.0_f32, 100.0_f32),
        (320.0, 100.0, 30.0),
        (320.0, 100.0, 40.0),
        (320.0, 100.0, 50.0),
        (250.0, 320.0, 100.0),
    ] {
        let rect = Rect {
            x: 0.0,
            y: 0.0,
            width,
            height,
        };
        let pixels = render(&backend, |draw| fill(draw, rect, -radius));
        let corner = (
            radius,
            (REACH * radius).min(width / 2.0),
            (REACH * radius).min(height / 2.0),
        );
        let (error, x, y) = worst_alpha_error(&pixels, width, height, [corner; 4]);
        if error > 20.0 {
            failures.push(format!("{width}x{height} r={radius}: {error:.0}/255 at ({x}, {y})"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn uneven_continuous_corners_share_their_sides_like_apples_on_metal() {
    let Some(backend) = MetalBackend::new() else {
        eprintln!("skipping: this host exposes no Metal device");
        return;
    };
    // Each shape is a size, the radii asked for, and the corners SwiftUI's
    // `UnevenRoundedRectangle(style: .continuous)` answers with.
    let shapes: [(&str, f32, f32, [f32; 4], [Corner; 4]); 6] = [
        (
            "one large corner",
            300.0,
            200.0,
            [0.0, 150.0, 0.0, 0.0],
            [SQUARE, (150.0, 229.3, 200.0), SQUARE, SQUARE],
        ),
        (
            "sheet",
            300.0,
            200.0,
            [100.0, 100.0, 0.0, 0.0],
            [(100.0, 150.0, 152.866), (100.0, 150.0, 152.866), SQUARE, SQUARE],
        ),
        (
            "four sizes",
            300.0,
            200.0,
            [200.0, 150.0, 100.0, 50.0],
            [
                (150.0, 180.0, 150.0),
                (100.0, 120.0, 100.0),
                (100.0, 152.866, 100.0),
                (50.0, 76.433, 50.0),
            ],
        ),
        (
            "wide, sides limit in turn",
            300.0,
            250.0,
            [250.0, 180.0, 0.0, 150.0],
            [
                (125.0, 136.364, 125.0),
                (150.0, 163.636, 229.3),
                SQUARE,
                (125.0, 191.083, 125.0),
            ],
        ),
        (
            "tall, a corner grows back",
            190.0,
            258.0,
            [467.0, 105.0, 0.0, 470.0],
            [(95.0, 95.0, 95.0), (95.0, 95.0, 145.22), SQUARE, (163.0, 190.0, 163.0)],
        ),
        (
            "opposite corners overlap",
            300.0,
            200.0,
            [200.0, 0.0, 200.0, 0.0],
            [(200.0, 300.0, 200.0), SQUARE, (200.0, 300.0, 200.0), SQUARE],
        ),
    ];
    let mut failures = Vec::new();
    for (name, width, height, asked, corners) in shapes {
        let rect = Rect {
            x: 0.0,
            y: 0.0,
            width,
            height,
        };
        let pixels = render(&backend, |draw| {
            draw.fill_rect(
                rect,
                Color::red(),
                asked.map(|radius| -radius),
                [0.0; 4],
                Color::transparent(),
            );
        });
        let (error, x, y) = worst_alpha_error(&pixels, width, height, corners);
        if error > 20.0 {
            failures.push(format!("{name}: {error:.0}/255 at ({x}, {y})"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// A single corner larger than half the box has to be drawn that large by every
/// pipeline: past `(60, 60)`, which a corner stopped at half would still cover.
#[test]
fn every_rounded_pipeline_lets_a_lone_continuous_corner_pass_half_on_metal() {
    let Some(backend) = MetalBackend::new() else {
        eprintln!("skipping: this host exposes no Metal device");
        return;
    };
    const LONE: [f32; 4] = [-320.0, 0.0, 0.0, 0.0];
    let clip = |draw: &mut DrawList, content: fn(&mut DrawList)| {
        draw.push_clip_rounded(BOX, LONE);
        content(draw);
        draw.pop_clip();
    };
    let scenes: [(&str, Vec<u8>); 6] = [
        (
            "rect fill",
            render(&backend, |draw| {
                draw.fill_rect(BOX, Color::red(), LONE, [0.0; 4], Color::transparent());
            }),
        ),
        (
            "rect clip",
            render(&backend, |draw| clip(draw, |draw| fill(draw, BOX, 0.0))),
        ),
        (
            "image clip",
            render(&backend, |draw| {
                clip(draw, |draw| {
                    let texture = draw.load_image(&[[255, 0, 0, 255]; 4].concat(), 2, 2);
                    draw.draw_image(BOX, texture);
                });
            }),
        ),
        (
            "svg clip",
            render(&backend, |draw| {
                clip(draw, |draw| draw.draw_svg(square_svg(), BOX, Arc::from([])));
            }),
        ),
        (
            "material shape",
            render(&backend, |draw| {
                let mut request = material(MaterialKind::Glass, 0.0);
                request.corner_radii = LONE;
                draw.draw_custom(MATERIAL_PIPELINE_NAME, request);
            }),
        ),
        (
            "material clip",
            render(&backend, |draw| {
                let mut request = material(MaterialKind::Glass, 0.0);
                request.clip = Some(MaterialClip {
                    rect: [0.0, 0.0, 320.0, 320.0],
                    corner_radii: LONE,
                });
                draw.draw_custom(MATERIAL_PIPELINE_NAME, request);
            }),
        ),
    ];
    // The text pipelines only paint their own bar, so it is laid across y = 60.
    let text = render(&backend, |draw| {
        clip(draw, |draw| {
            draw.draw_text_decoration(Rect::new(0.0, 54.0, 320.0, 12.0), Color::red(), 0, 12.0, 8.0);
        });
    });

    let mut failures = Vec::new();
    for (name, pixels) in &scenes {
        let (cut, inside, square) = (pixel(pixels, 60, 60), pixel(pixels, 200, 200), pixel(pixels, 316, 3));
        if !(cut[3] < 30 && inside[3] > 100 && square[3] > 100) {
            failures.push(format!("{name}: cut {cut:?}, inside {inside:?}, square {square:?}"));
        }
    }
    let (cut, inside) = (pixel(&text, 60, 60), pixel(&text, 200, 60));
    if !(cut[3] < 30 && inside[3] > 100) {
        failures.push(format!("text decoration clip: cut {cut:?}, inside {inside:?}"));
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// A lone corner as tall as the lens: 48 pixels, twice what half the box allows.
/// The lens is 112 by 48 at `(8, 24)` over columns whose red is twice their `x`.
const LONE_LENS: [f32; 4] = [-112.0, 0.0, 0.0, 0.0];

fn lone_corner_lens(style: crate::pipeline::material::MagnificationStyle) -> Option<Vec<u8>> {
    super::metal::render_lens(|request| {
        request.magnification_style = style;
        request.bulge_strength = 0.0;
        request.bevel_radius = 24.0;
        request.corner_radii = LONE_LENS;
    })
}

fn lens_red(frame: &[u8], x: usize, y: usize) -> u8 {
    frame[(y * 128 + x) * 4]
}

#[test]
fn the_rim_bevel_bends_along_a_continuous_corner_past_half_on_metal() {
    use crate::pipeline::material::MagnificationStyle;
    let style = MagnificationStyle::UNIFORM | MagnificationStyle::REFRACTION;
    let Some(frame) = lone_corner_lens(style) else { return };
    // 28 pixels along the top edge is still on the 48 pixel arc, so the rim
    // bends sideways. Stopped at 24 pixels it would be straight here and the
    // column would read its own red, 73.
    let red = lens_red(&frame, 36, 30);
    assert!(red >= 79, "red {red}");
}

#[test]
fn the_lens_band_is_measured_from_a_continuous_corner_past_half_on_metal() {
    use crate::pipeline::material::MagnificationStyle;
    let style = MagnificationStyle::UNIFORM | MagnificationStyle::RADIAL;
    let Some(frame) = lone_corner_lens(style) else { return };
    // 20 pixels along and 12 down is 3 pixels inside the 48 pixel arc, so the
    // pull there is strong. Measured from a 24 pixel arc it is 12 pixels
    // inside and the column reads about 60.
    let red = lens_red(&frame, 28, 36);
    assert!(red >= 64, "red {red}");
}

#[test]
fn the_edge_light_faces_a_continuous_corner_past_half_on_metal() {
    let Some(backend) = MetalBackend::new() else {
        eprintln!("skipping: this host exposes no Metal device");
        return;
    };
    let pixels = render(&backend, |draw| {
        let mut request = material(MaterialKind::LightEdge, 0.0);
        request.corner_radii = [-320.0, 0.0, 0.0, 0.0];
        request.border_width = 12.0;
        request.specular_highlight = 1.0;
        // Light from the left: a straight top edge would not catch any.
        request.light_angle = 180.0;
        draw.draw_custom(MATERIAL_PIPELINE_NAME, request);
    });
    // Column 200 is past the middle of the box and still on the corner.
    let brightest = (0..80).map(|y| pixel(&pixels, 200, y)[3]).max().unwrap_or(0);
    assert!(brightest >= 10, "alpha {brightest}");
}

#[test]
fn a_large_corner_does_not_turn_the_light_on_the_opposite_edge_on_metal() {
    let Some(backend) = MetalBackend::new() else {
        eprintln!("skipping: this host exposes no Metal device");
        return;
    };
    let pixels = render(&backend, |draw| {
        let mut request = material(MaterialKind::LightEdge, 0.0);
        // The top-left corner is as tall as the box, so its square reaches the
        // bottom edge.
        request.bounds = [0.0, 0.0, 320.0, 240.0];
        request.corner_radii = [-320.0, 0.0, 0.0, 0.0];
        request.border_width = 12.0;
        request.specular_highlight = 1.0;
        request.edge_lighting = 0.0;
        // Light from below, which the bottom edge faces squarely.
        request.light_angle = 90.0;
        draw.draw_custom(MATERIAL_PIPELINE_NAME, request);
    });
    let (near_the_corner, past_it) = (pixel(&pixels, 100, 239)[3], pixel(&pixels, 280, 239)[3]);
    assert!(past_it > 100, "straight edge: alpha {past_it}");
    assert!(
        near_the_corner.abs_diff(past_it) <= 4,
        "alpha {near_the_corner} against {past_it}"
    );
}

#[test]
fn a_square_corner_beside_a_large_one_lights_like_any_square_corner_on_metal() {
    let Some(backend) = MetalBackend::new() else {
        eprintln!("skipping: this host exposes no Metal device");
        return;
    };
    // The top-left corner takes the whole left side, up to the bottom-left one.
    let lit = |radii: [f32; 4]| {
        let pixels = render(&backend, |draw| {
            let mut request = material(MaterialKind::LightEdge, 0.0);
            request.bounds = [0.0, 0.0, 320.0, 240.0];
            request.corner_radii = radii;
            request.border_width = 40.0;
            request.specular_highlight = 1.0;
            request.edge_lighting = 0.0;
            request.light_angle = 90.0;
            draw.draw_custom(MATERIAL_PIPELINE_NAME, request);
        });
        [1, 8].map(|x| pixel(&pixels, x, 238)[3])
    };
    let (square, beside) = (lit([0.0; 4]), lit([-320.0, 0.0, 0.0, 0.0]));
    assert!(square[1] > 100, "square box: alpha {square:?}");
    // Right at the corner, where the large arc runs into the left edge, and
    // further along it.
    assert!(
        beside[0].abs_diff(square[0]) <= 4 && beside[1].abs_diff(square[1]) <= 4,
        "alpha {beside:?} against {square:?}"
    );
}
