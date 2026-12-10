struct Viewport {
    size: vec2<f32>,
    surface_is_srgb: f32,
    _pad: f32,
};

@group(0) @binding(0) var<uniform> viewport: Viewport;
@group(1) @binding(0) var t_diffuse: texture_2d<f32>;
@group(1) @binding(1) var s_diffuse: sampler;

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) pixel_pos: vec2<f32>,
    @location(2) clip_rect: vec4<f32>,
    @location(3) clip_border_radius: vec4<f32>,
    @location(4) alpha: f32,
    @location(5) source_premultiplied: f32,
};

struct ImageInstance {
    @location(0) pos: vec2<f32>,
    @location(1) size: vec2<f32>,
    @location(2) uv_offset: vec2<f32>,
    @location(3) uv_scale: vec2<f32>,
    @location(4) clip_rect: vec4<f32>,
    @location(5) clip_border_radius: vec4<f32>,
    @location(6) alpha: f32,
    @location(7) source_premultiplied: f32,
};

@vertex
fn vs_main(@builtin(vertex_index) vi: u32, inst: ImageInstance) -> VertexOutput {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(0.0, 1.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(0.0, 1.0),
    );

    let corner = corners[vi];
    let pixel_pos = inst.pos + corner * inst.size;

    let ndc = vec2<f32>(
        (pixel_pos.x / viewport.size.x) * 2.0 - 1.0,
        1.0 - (pixel_pos.y / viewport.size.y) * 2.0,
    );

    var out: VertexOutput;
    out.position = vec4<f32>(ndc, 0.0, 1.0);
    out.uv = inst.uv_offset + corner * inst.uv_scale;
    out.pixel_pos = pixel_pos;
    out.clip_rect = inst.clip_rect;
    out.clip_border_radius = inst.clip_border_radius;
    out.alpha = inst.alpha;
    out.source_premultiplied = inst.source_premultiplied;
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

/// Compute anti-aliased clip alpha from a clip rect in pixel coordinates.
/// clip_rect = (x, y, width, height). If width <= 0, clipping is disabled (returns 1.0).
/// SDF for a rounded rectangle with per-corner radii.
fn sdf_rounded_rect(p: vec2<f32>, half_size: vec2<f32>, radii: vec4<f32>) -> f32 {
    if (radii.x < 0.0 || radii.y < 0.0 || radii.z < 0.0 || radii.w < 0.0)
        && (radii.x != radii.y || radii.x != radii.z || radii.x != radii.w) {
        return uneven_distance(p, half_size, radii);
    }
    var r: f32;
    if p.x < 0.0 {
        if p.y < 0.0 {
            r = radii.x;
        } else {
            r = radii.w;
        }
    } else {
        if p.y < 0.0 {
            r = radii.y;
        } else {
            r = radii.z;
        }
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

    let d_left   = pixel_pos.x - clip_min.x;
    let d_right  = clip_max.x - pixel_pos.x;
    let d_top    = pixel_pos.y - clip_min.y;
    let d_bottom = clip_max.y - pixel_pos.y;

    // AA centered on the boundary so the clip does not erode ~1px inside each edge.
    let a_left   = smoothstep(-0.5, 0.5, d_left);
    let a_right  = smoothstep(-0.5, 0.5, d_right);
    let a_top    = smoothstep(-0.5, 0.5, d_top);
    let a_bottom = smoothstep(-0.5, 0.5, d_bottom);

    return a_left * a_right * a_top * a_bottom;
}




@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    var color = textureSample(t_diffuse, s_diffuse, in.uv);
    
    var result: vec4<f32>;
    if in.source_premultiplied > 0.5 {
        // Retained layers are render targets. Their RGB channels already
        // carry alpha, unlike decoded image uploads. On an unorm target the
        // stored channels are sRGB-encoded premultiplied values, so recover
        // straight sRGB before applying the ordinary image conversion. An
        // sRGB view decodes the layer to linear premultiplied values while it
        // is sampled; those values are already in the target blend space.
        let a = color_offset(color.a);
        if viewport.surface_is_srgb >= 1.5 {
            result = vec4<f32>(color.rgb, a);
        } else if viewport.surface_is_srgb < 0.5 {
            if a > 0.00001 {
                let straight = color.rgb / a;
                result = vec4<f32>(
                    linear_to_srgb(srgb_to_linear(straight.r)) * a,
                    linear_to_srgb(srgb_to_linear(straight.g)) * a,
                    linear_to_srgb(srgb_to_linear(straight.b)) * a,
                    a,
                );
            } else {
                result = vec4<f32>(0.0);
            }
        } else {
            result = vec4<f32>(color.rgb, a);
        }
    } else if viewport.surface_is_srgb >= 1.5 {
        // Ordinary decoded images are straight-alpha and already use the
        // platform's target encoding on Android.
        let a = color_offset(color.a);
        result = vec4<f32>(color.rgb * a, a);
    } else {
        color = vec4<f32>(
            srgb_to_linear(color.r),
            srgb_to_linear(color.g),
            srgb_to_linear(color.b),
            color_offset(color.a)
        );

        result = vec4<f32>(color.rgb * color.a, color.a);

        if viewport.surface_is_srgb < 0.5 {
            let a = color.a;
            if a > 0.00001 {
                let unpremul = result.rgb / a;
                let srgb_rgb = vec3<f32>(linear_to_srgb(unpremul.r), linear_to_srgb(unpremul.g), linear_to_srgb(unpremul.b));
                result = vec4<f32>(srgb_rgb * a, a);
            }
        }
    }
    
    let ca = clip_alpha(in.pixel_pos, in.clip_rect, in.clip_border_radius);
    return result * (ca * in.alpha);
}
