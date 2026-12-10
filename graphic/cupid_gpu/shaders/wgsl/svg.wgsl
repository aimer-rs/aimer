struct SvgVertex {
    @location(0) position: vec2<f32>,
    @location(7) coverage: f32,
};

struct SvgInstance {
    @location(1) transform_x: vec4<f32>,
    @location(2) transform_y: vec4<f32>,
    @location(3) color: vec4<f32>,
    @location(4) clip_rect: vec4<f32>,
    @location(5) clip_border_radius: vec4<f32>,
    @location(6) viewport: vec4<f32>,
};

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) color: vec4<f32>,
    @location(1) pixel_pos: vec2<f32>,
    @location(2) clip_rect: vec4<f32>,
    @location(3) clip_border_radius: vec4<f32>,
    @location(4) surface_is_srgb: f32,
    @location(5) coverage: f32,
};

@vertex
fn vs_main(vertex: SvgVertex, instance: SvgInstance) -> VertexOutput {
    let local = vec3<f32>(vertex.position, 1.0);
    let pixel_pos = vec2<f32>(
        dot(local, instance.transform_x.xyz),
        dot(local, instance.transform_y.xyz),
    );
    let ndc = vec2<f32>(
        pixel_pos.x / instance.viewport.x * 2.0 - 1.0,
        1.0 - pixel_pos.y / instance.viewport.y * 2.0,
    );
    var output: VertexOutput;
    output.position = vec4<f32>(ndc, 0.0, 1.0);
    output.color = instance.color;
    output.pixel_pos = pixel_pos;
    output.clip_rect = instance.clip_rect;
    output.clip_border_radius = instance.clip_border_radius;
    output.surface_is_srgb = instance.viewport.z;
    output.coverage = vertex.coverage;
    return output;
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

fn rounded_rect_distance(input_point: vec2<f32>, half_size: vec2<f32>, radii: vec4<f32>) -> f32 {
    if (radii.x < 0.0 || radii.y < 0.0 || radii.z < 0.0 || radii.w < 0.0)
        && (radii.x != radii.y || radii.x != radii.z || radii.x != radii.w) {
        return uneven_distance(input_point, half_size, radii);
    }
    var radius: f32;
    if input_point.x < 0.0 {
        radius = select(radii.w, radii.x, input_point.y < 0.0);
    } else {
        radius = select(radii.z, radii.y, input_point.y < 0.0);
    }
    return corner_distance(input_point, half_size, radius);
}

fn clip_alpha(pixel_pos: vec2<f32>, clip_rect: vec4<f32>, radii: vec4<f32>) -> f32 {
    if clip_rect.z <= 0.0 {
        return 1.0;
    }
    let half_size = clip_rect.zw * 0.5;
    let center = clip_rect.xy + half_size;
    let distance = rounded_rect_distance(pixel_pos - center, half_size, radii);
    return 1.0 - smoothstep(-0.5, 0.5, distance);
}

@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    let clip = clip_alpha(input.pixel_pos, input.clip_rect, input.clip_border_radius);
    var color = input.color;
    if input.surface_is_srgb < 1.5 {
        color = vec4<f32>(
            srgb_to_linear(color.r),
            srgb_to_linear(color.g),
            srgb_to_linear(color.b),
            color.a,
        );
    }
    var result = vec4<f32>(color.rgb * color.a, color.a) * clip * input.coverage;
    if input.surface_is_srgb < 0.5 && result.a > 0.000001 {
        let unpremultiplied = result.rgb / result.a;
        result = vec4<f32>(
            vec3<f32>(linear_to_srgb(unpremultiplied.r), linear_to_srgb(unpremultiplied.g), linear_to_srgb(unpremultiplied.b)) * result.a,
            result.a,
        );
    }
    return result;
}
