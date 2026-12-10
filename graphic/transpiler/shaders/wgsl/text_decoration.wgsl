// Text decoration shader — draws styled decoration lines (underline, overline,
// line-through) as solid-color quads with a procedural coverage mask so a single
// pipeline covers Solid / Double / Dotted / Dashed / Wavy without any atlas.

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) pixel_pos: vec2<f32>,
    @location(3) clip_rect: vec4<f32>,
    @location(4) clip_border_radius: vec4<f32>,
    // params: [style_id, thickness_px, period_px, band_height_px]
    @location(5) params: vec4<f32>,
    @location(6) size: vec2<f32>,
};

struct FragmentInput {
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) pixel_pos: vec2<f32>,
    @location(3) clip_rect: vec4<f32>,
    @location(4) clip_border_radius: vec4<f32>,
    @location(5) params: vec4<f32>,
    @location(6) size: vec2<f32>,
};

struct Viewport {
    resolution: vec2<f32>,
    surface_is_srgb: f32,
    _pad: f32,
};

// Bindings mirror the text pipeline's layout (viewport + atlas + sampler) so the
// same bind group can be reused; the atlas/sampler are intentionally unused here.
@group(0) @binding(0) var<uniform> viewport: Viewport;
@group(0) @binding(1) var atlas_texture: texture_2d<f32>;
@group(0) @binding(2) var atlas_sampler: sampler;

@vertex
fn vs_main(
    @builtin(vertex_index) vertex_idx: u32,
    @location(0) inst_pos: vec2<f32>,
    @location(1) inst_size: vec2<f32>,
    @location(2) inst_color: vec4<f32>,
    @location(3) clip_rect: vec4<f32>,
    @location(4) clip_radius: vec4<f32>,
    @location(5) inst_params: vec4<f32>,
) -> VertexOutput {
    let tri_idx = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(0.0, 1.0),
        vec2<f32>(0.0, 1.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(1.0, 1.0),
    );
    let c = tri_idx[vertex_idx];

    let pixel_pos = inst_pos + c * inst_size;
    let ndc = vec2<f32>(
        pixel_pos.x / viewport.resolution.x * 2.0 - 1.0,
        -(pixel_pos.y / viewport.resolution.y * 2.0 - 1.0),
    );

    var out: VertexOutput;
    out.position = vec4<f32>(ndc, 0.0, 1.0);
    out.uv = c;
    out.color = inst_color;
    out.pixel_pos = pixel_pos;
    out.clip_rect = clip_rect;
    out.clip_border_radius = clip_radius;
    out.params = inst_params;
    out.size = inst_size;
    return out;
}

// One corner of Apple's continuous shape. `inward` is the distance in from the
// two edges that meet there and `reach` how far along each of them the curve
// starts. `curve` is a fit of the Bezier path SwiftUI draws, as its distance in
// from the edge in radii, over the direction `t` from the corner's inner origin
// and the room `x`. The path's outer and middle segments are fitted apart, split
// at `join`, to within 0.0002 radii.
fn continuous_corner(inward: vec2<f32>, radius: f32, reach: vec2<f32>) -> f32 {
    let near = min(inward.x, inward.y);
    let room = select(reach.y, reach.x, inward.x > inward.y);
    let low = room - max(inward.x, inward.y);
    if low <= 0.0 {
        return -near;
    }
    let t = low / (room - near);
    let x = (room / radius - 1.0) / 0.528665;
    let join = (room - 0.63149 * radius) / (room - 0.07491 * radius);
    var curve: f32;
    if t < join {
        let u = t / join;
        let powers = vec4<f32>(1.0, x, x * x, x * x * x);
        curve = u * u * (dot(vec4<f32>(0.07490561, -0.5251924, 0.9621962, -0.5018064), powers)
            + u * (dot(vec4<f32>(0.07234517, 1.047924, -2.789277, 1.618087), powers)
            + u * (dot(vec4<f32>(-0.1271958, -0.6480645, 2.730154, -1.752133), powers)
            + u * dot(vec4<f32>(0.05498874, 0.1251777, -0.9030471, 0.6359725), powers))));
    } else {
        let powers = vec3<f32>(1.0, x, x * x);
        curve = dot(vec3<f32>(0.02927194, 0.06454788, 0.1859326), powers)
            + t * (dot(vec3<f32>(-0.1409242, -0.8825157, -0.5421271), powers)
            + t * (dot(vec3<f32>(0.8555996, 1.470191, 0.5627541), powers)
            + t * (dot(vec3<f32>(-0.5940329, -0.8141956, -0.2432254), powers)
            + t * dot(vec3<f32>(0.1415881, 0.1619623, 0.03667098), powers))));
    }
    return max((radius * curve - near) * sqrt(1.0 + t * t), -near);
}

// The distance when one radius rounds the whole box. A negative radius is
// Apple's continuous corner of that size, reaching 1.528665 radii along an edge
// where there is space.
fn corner_distance(point: vec2<f32>, half_size: vec2<f32>, signed_radius: f32) -> f32 {
    let limit = min(half_size.x, half_size.y);
    let radius = min(abs(signed_radius), limit);
    if signed_radius < 0.0 && radius > 0.0 {
        let longest = radius * 1.528665;
        return continuous_corner(half_size - abs(point), radius, min(vec2<f32>(longest, longest), half_size));
    }
    let q = abs(point) - half_size + vec2<f32>(radius, radius);
    return length(max(q, vec2<f32>(0.0, 0.0))) + min(max(q.x, q.y), 0.0) - radius;
}

// Continuous corners of different sizes, as SwiftUI's `UnevenRoundedRectangle`
// lays them out: radii are limited along the top and bottom first, then along the
// sides, and the two corners on a side split it in proportion to their radii. A
// corner may pass the middle of the box, so each is asked.
// radii = (top-left, top-right, bottom-right, bottom-left)
fn uneven_distance(point: vec2<f32>, half_size: vec2<f32>, radii: vec4<f32>) -> f32 {
    let size = half_size * 2.0;
    let asked = abs(radii);
    let wide = min(asked, max(size.x - asked.yxwz, vec4<f32>(half_size.x, half_size.x, half_size.x, half_size.x)));
    let r = min(wide, max(size.y - wide.wzyx, vec4<f32>(half_size.y, half_size.y, half_size.y, half_size.y)));
    let longest = r * 1.528665;
    let ex = min(longest, size.x * r / max(r + r.yxwz, vec4<f32>(0.000001, 0.000001, 0.000001, 0.000001)));
    let ey = min(longest, size.y * r / max(r + r.wzyx, vec4<f32>(0.000001, 0.000001, 0.000001, 0.000001)));
    let q = abs(point) - half_size;
    var d = length(max(q, vec2<f32>(0.0, 0.0))) + min(max(q.x, q.y), 0.0);
    let from_min = half_size + point;
    let from_max = half_size - point;
    if r.x > 0.0 {
        d = max(d, continuous_corner(vec2<f32>(from_min.x, from_min.y), r.x, vec2<f32>(ex.x, ey.x)));
    }
    if r.y > 0.0 {
        d = max(d, continuous_corner(vec2<f32>(from_max.x, from_min.y), r.y, vec2<f32>(ex.y, ey.y)));
    }
    if r.z > 0.0 {
        d = max(d, continuous_corner(vec2<f32>(from_max.x, from_max.y), r.z, vec2<f32>(ex.z, ey.z)));
    }
    if r.w > 0.0 {
        d = max(d, continuous_corner(vec2<f32>(from_min.x, from_max.y), r.w, vec2<f32>(ex.w, ey.w)));
    }
    return d;
}

fn sdf_rounded_rect(p: vec2<f32>, half_size: vec2<f32>, radii: vec4<f32>) -> f32 {
    if (radii.x < 0.0 || radii.y < 0.0 || radii.z < 0.0 || radii.w < 0.0)
        && (radii.x != radii.y || radii.x != radii.z || radii.x != radii.w) {
        return uneven_distance(p, half_size, radii);
    }
    var r: f32;
    if p.x < 0.0 {
        if p.y < 0.0 { r = radii.x; } else { r = radii.w; }
    } else {
        if p.y < 0.0 { r = radii.y; } else { r = radii.z; }
    }
    return corner_distance(p, half_size, r);
}

fn clip_alpha(pixel_pos: vec2<f32>, clip_rect: vec4<f32>, clip_radii: vec4<f32>) -> f32 {
    if clip_rect.z < 0.0 {
        return 1.0;
    }
    if clip_rect.z <= 0.01 || clip_rect.w <= 0.01 {
        return 0.0;
    }
    if clip_radii.x != 0.0 || clip_radii.y != 0.0 || clip_radii.z != 0.0 || clip_radii.w != 0.0 {
        let clip_center = clip_rect.xy + clip_rect.zw * 0.5;
        let clip_half = clip_rect.zw * 0.5;
        let p = pixel_pos - clip_center;
        let d = sdf_rounded_rect(p, clip_half, clip_radii);
        return 1.0 - smoothstep(-0.5, 0.5, d);
    }
    let clip_min = clip_rect.xy;
    let clip_max = clip_rect.xy + clip_rect.zw;
    // AA centered on the boundary so the clip does not erode ~1px inside each edge.
    let a_left = smoothstep(-0.5, 0.5, pixel_pos.x - clip_min.x);
    let a_right = smoothstep(-0.5, 0.5, clip_max.x - pixel_pos.x);
    let a_top = smoothstep(-0.5, 0.5, pixel_pos.y - clip_min.y);
    let a_bottom = smoothstep(-0.5, 0.5, clip_max.y - pixel_pos.y);
    return a_left * a_right * a_top * a_bottom;
}

fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 { return c / 12.92; }
    return pow((c + 0.055) / 1.055, 2.4);
}

fn linear_to_srgb(c: f32) -> f32 {
    if c <= 0.0031308 { return c * 12.92; }
    return 1.055 * pow(c, 1.0 / 2.4) - 0.055;
}

// Anti-aliased "distance to stroke edge" coverage: 1 inside the stroke, 0 outside,
// with a ~1px smooth transition.
fn stroke_cov(dist: f32, half_thickness: f32) -> f32 {
    return smoothstep(0.5, -0.5, dist - half_thickness);
}

@fragment
fn fs_main(in: FragmentInput) -> @location(0) vec4<f32> {
    let style = in.params.x;
    let thickness = max(in.params.y, 0.5);
    let period = max(in.params.z, 1.0);
    let band = max(in.params.w, thickness);

    // Local coordinates inside the band's quad, in pixels.
    let px = in.uv.x * in.size.x;
    let py = in.uv.y * in.size.y;
    let center = band * 0.5;
    let ht = thickness * 0.5;

    var cov = 0.0;
    if style < 0.5 {
        // Solid.
        cov = stroke_cov(abs(py - center), ht);
    } else if style < 1.5 {
        // Double: two strokes at the top and bottom of the band.
        let c0 = ht;
        let c1 = band - ht;
        cov = max(stroke_cov(abs(py - c0), ht), stroke_cov(abs(py - c1), ht));
    } else if style < 2.5 {
        // Dotted: solid vertically, round dots along x (~50% duty at `period`).
        let line_pos = stroke_cov(abs(py - center), ht);
        let phase = px - period * floor(px / period);
        let dot = stroke_cov(abs(phase - period * 0.5), period * 0.25);
        cov = line_pos * dot;
    } else if style < 3.5 {
        // Dashed: solid vertically, longer dashes along x (~60% duty).
        let line_pos = stroke_cov(abs(py - center), ht);
        let phase = px - period * floor(px / period);
        let dash = step(phase, period * 0.6);
        cov = line_pos * dash;
    } else {
        // Wavy: sine curve whose amplitude fills the remaining band height.
        let amp = max((band - thickness) * 0.5, 0.0);
        let wave = center + amp * sin(px * 6.2831853 / period);
        cov = stroke_cov(abs(py - wave), ht);
    }

    let ca = clip_alpha(in.pixel_pos, in.clip_rect, in.clip_border_radius);
    let a = in.color.a * cov * ca;

    var result: vec4<f32>;
    if viewport.surface_is_srgb >= 1.5 {
        result = vec4<f32>(in.color.rgb * a, a);
    } else {
        let r_lin = srgb_to_linear(in.color.r);
        let g_lin = srgb_to_linear(in.color.g);
        let b_lin = srgb_to_linear(in.color.b);
        result = vec4<f32>(r_lin * a, g_lin * a, b_lin * a, a);
        if viewport.surface_is_srgb < 0.5 {
            if a > 0.00001 {
                result = vec4<f32>(linear_to_srgb(r_lin) * a, linear_to_srgb(g_lin) * a, linear_to_srgb(b_lin) * a, a);
            }
        }
    }
    return result;
}
