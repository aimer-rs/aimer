struct MaterialUniform {
    bounds: vec4<f32>,
    tint: vec4<f32>,
    border_color: vec4<f32>,
    shadow: vec4<f32>,
    // x: material kind (0 = Glass, 1 = Liquid, 2 = filter, 3 = lens, 4 = light edge,
    // 5 = gradient, -1 = horizontal blur)
    // y: opacity, z: animation phase, w: distortion strength
    effect: vec4<f32>,
    // x: saturation, y: brightness, z: contrast, w: edge lighting
    light: vec4<f32>,
    // x: specular, y: interaction, z: blur radius, w: border width
    detail: vec4<f32>,
    radii: vec4<f32>,
    clip_rect: vec4<f32>,
    clip_radii: vec4<f32>,
    // x: viewport width, y: viewport height, z: surface is sRGB,
    // w: a captured frame texture is bound
    viewport: vec4<f32>,
    // xy: capture origin in frame pixels, zw: valid captured extent
    backdrop_rect: vec4<f32>,
    // x: blob amount, y: blob seed, z: magnification, w: tip pull
    liquid: vec4<f32>,
    // x: chromatic aberration, y: bevel radius/depth, z/w: Gaussian recurrence
    // Magnification uses z for the corner-bounded bevel width.
    liquid2: vec4<f32>,
};

@group(0) @binding(0)
var<uniform> material: MaterialUniform;

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) pixel_pos: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vertex_index: u32) -> VertexOutput {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(0.0, 1.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(0.0, 1.0),
    );

    let uv = corners[vertex_index];
    let pixel = material.bounds.xy + uv * material.bounds.zw;
    let ndc = vec2<f32>(
        pixel.x / max(material.viewport.x, 1.0) * 2.0 - 1.0,
        1.0 - pixel.y / max(material.viewport.y, 1.0) * 2.0,
    );

    var output: VertexOutput;
    output.position = vec4<f32>(ndc, 0.0, 1.0);
    output.uv = uv;
    output.pixel_pos = pixel;
    return output;
}

fn selected_radius(point: vec2<f32>, radii: vec4<f32>) -> f32 {
    if point.x < 0.0 {
        if point.y < 0.0 {
            return radii.x;
        }
        return radii.w;
    }
    if point.y < 0.0 {
        return radii.y;
    }
    return radii.z;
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

// Whether the box has continuous corners of different sizes.
fn uneven_continuous(radii: vec4<f32>) -> bool {
    return (radii.x < 0.0 || radii.y < 0.0 || radii.z < 0.0 || radii.w < 0.0)
        && (radii.x != radii.y || radii.x != radii.z || radii.x != radii.w);
}

// The size each of those corners is drawn at: radii are limited along the top and
// bottom first, then along the sides.
fn continuous_radii(half_size: vec2<f32>, radii: vec4<f32>) -> vec4<f32> {
    let size = half_size * 2.0;
    let asked = abs(radii);
    let wide = min(asked, max(size.x - asked.yxwz, vec4<f32>(half_size.x, half_size.x, half_size.x, half_size.x)));
    return min(wide, max(size.y - wide.wzyx, vec4<f32>(half_size.y, half_size.y, half_size.y, half_size.y)));
}

// Continuous corners of different sizes, as SwiftUI's `UnevenRoundedRectangle`
// lays them out: radii are limited along the top and bottom first, then along the
// sides, and the two corners on a side split it in proportion to their radii. A
// corner may pass the middle of the box, so each is asked.
// radii = (top-left, top-right, bottom-right, bottom-left)
fn uneven_distance(point: vec2<f32>, half_size: vec2<f32>, radii: vec4<f32>) -> f32 {
    let size = half_size * 2.0;
    let r = continuous_radii(half_size, radii);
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

fn sdf_rounded_rect(point: vec2<f32>, half_size: vec2<f32>, radii: vec4<f32>) -> f32 {
    if uneven_continuous(radii) {
        return uneven_distance(point, half_size, radii);
    }
    return corner_distance(point, half_size, selected_radius(point, radii));
}

fn sdf_alpha(distance: f32) -> f32 {
    let antialias = max(fwidth(distance), 0.65);
    return 1.0 - smoothstep(-antialias, antialias, distance);
}

fn clip_alpha(pixel: vec2<f32>) -> f32 {
    if material.clip_rect.z < 0.0 {
        return 1.0;
    }
    if material.clip_rect.z <= 0.0 || material.clip_rect.w <= 0.0 {
        return 0.0;
    }
    let point = pixel - (material.clip_rect.xy + material.clip_rect.zw * 0.5);
    let distance = sdf_rounded_rect(point, material.clip_rect.zw * 0.5, material.clip_radii);
    return sdf_alpha(distance);
}

fn srgb_to_linear(value: f32) -> f32 {
    if value <= 0.04045 {
        return value / 12.92;
    }
    return pow((value + 0.055) / 1.055, 2.4);
}

fn srgb_rgb_to_linear(color: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(
        srgb_to_linear(color.r),
        srgb_to_linear(color.g),
        srgb_to_linear(color.b),
    );
}

// The circle a lens normal is taken from at `point`: its radius, then the signs
// that fold its corner onto the bottom-right one. A continuous corner is stood in
// for by a circle of its size. Uneven ones may pass the middle of the box, so the
// corner is not simply the quadrant's: it is the one whose arc, or the `blend`
// beyond the arc's ends, reaches the point. Where none does the edge is straight.
fn lens_corner(point: vec2<f32>, half_size: vec2<f32>, radii: vec4<f32>, blend: f32) -> vec3<f32> {
    if uneven_continuous(radii) {
        let r = continuous_radii(half_size, radii);
        let size = half_size * 2.0;
        let extra_x = min(vec4<f32>(blend, blend, blend, blend), max((size.x - r - r.yxwz) * 0.5, vec4<f32>(0.0, 0.0, 0.0, 0.0)));
        let extra_y = min(vec4<f32>(blend, blend, blend, blend), max((size.y - r - r.wzyx) * 0.5, vec4<f32>(0.0, 0.0, 0.0, 0.0)));
        var best = vec3<f32>(0.0, select(1.0, -1.0, point.x < 0.0), select(1.0, -1.0, point.y < 0.0));
        let box_q = abs(point) - half_size;
        // The straight edges compete too: a large corner's square can reach past the
        // middle to pixels nearer the far edge. The margin lets a corner win a tie.
        var strongest = length(max(box_q, vec2<f32>(0.0, 0.0))) + min(max(box_q.x, box_q.y), 0.0) - 0.01;
        // A square corner owns its own blend zone, even where a large arc runs into it.
        if r.x <= 0.0 && half_size.x - point.x * -1.0 < blend && half_size.y - point.y * -1.0 < blend {
            return vec3<f32>(0.0, -1.0, -1.0);
        }
        if r.y <= 0.0 && half_size.x - point.x * 1.0 < blend && half_size.y - point.y * -1.0 < blend {
            return vec3<f32>(0.0, 1.0, -1.0);
        }
        if r.z <= 0.0 && half_size.x - point.x * 1.0 < blend && half_size.y - point.y * 1.0 < blend {
            return vec3<f32>(0.0, 1.0, 1.0);
        }
        if r.w <= 0.0 && half_size.x - point.x * -1.0 < blend && half_size.y - point.y * 1.0 < blend {
            return vec3<f32>(0.0, -1.0, 1.0);
        }
        if r.x > 0.0 {
            let q = vec2<f32>(point.x * -1.0, point.y * -1.0) - half_size + vec2<f32>(r.x, r.x);
            if q.x > -extra_x.x && q.y > -extra_y.x {
                let arc = length(max(q, vec2<f32>(0.0, 0.0))) + min(max(q.x, q.y), 0.0) - r.x;
                if arc > strongest {
                    strongest = arc;
                    best = vec3<f32>(r.x, -1.0, -1.0);
                }
            }
        }
        if r.y > 0.0 {
            let q = vec2<f32>(point.x * 1.0, point.y * -1.0) - half_size + vec2<f32>(r.y, r.y);
            if q.x > -extra_x.y && q.y > -extra_y.y {
                let arc = length(max(q, vec2<f32>(0.0, 0.0))) + min(max(q.x, q.y), 0.0) - r.y;
                if arc > strongest {
                    strongest = arc;
                    best = vec3<f32>(r.y, 1.0, -1.0);
                }
            }
        }
        if r.z > 0.0 {
            let q = vec2<f32>(point.x * 1.0, point.y * 1.0) - half_size + vec2<f32>(r.z, r.z);
            if q.x > -extra_x.z && q.y > -extra_y.z {
                let arc = length(max(q, vec2<f32>(0.0, 0.0))) + min(max(q.x, q.y), 0.0) - r.z;
                if arc > strongest {
                    strongest = arc;
                    best = vec3<f32>(r.z, 1.0, 1.0);
                }
            }
        }
        if r.w > 0.0 {
            let q = vec2<f32>(point.x * -1.0, point.y * 1.0) - half_size + vec2<f32>(r.w, r.w);
            if q.x > -extra_x.w && q.y > -extra_y.w {
                let arc = length(max(q, vec2<f32>(0.0, 0.0))) + min(max(q.x, q.y), 0.0) - r.w;
                if arc > strongest {
                    strongest = arc;
                    best = vec3<f32>(r.w, -1.0, 1.0);
                }
            }
        }
        return best;
    }
    let radius = min(abs(selected_radius(point, radii)), min(half_size.x, half_size.y));
    let side = sign(point);
    return vec3<f32>(radius, side.x, side.y);
}

// Half the straight edge left on each axis next to the corner `lens_corner` chose. A
// square corner blends as on a plain box, whatever its neighbours take.
fn lens_spare(half_size: vec2<f32>, radii: vec4<f32>, corner: vec3<f32>) -> vec2<f32> {
    if uneven_continuous(radii) && corner.x > 0.0 {
        let r = continuous_radii(half_size, radii);
        let size = half_size * 2.0;
        let spare_x = max((size.x - r - r.yxwz) * 0.5, vec4<f32>(0.0, 0.0, 0.0, 0.0));
        let spare_y = max((size.y - r - r.wzyx) * 0.5, vec4<f32>(0.0, 0.0, 0.0, 0.0));
        if corner.z < 0.0 {
            if corner.y < 0.0 {
                return vec2<f32>(spare_x.x, spare_y.x);
            }
            return vec2<f32>(spare_x.y, spare_y.y);
        }
        if corner.y < 0.0 {
            return vec2<f32>(spare_x.w, spare_y.w);
        }
        return vec2<f32>(spare_x.z, spare_y.z);
    }
    return max(half_size - vec2<f32>(corner.x, corner.x), vec2<f32>(0.0, 0.0));
}

// Analytic inward rim: shape normals are measured in device pixels so a
// wide pane catches the same light as a square pane. No backdrop is sampled.
fn light_edge(pixel: vec2<f32>) -> vec4<f32> {
    let half_size = material.bounds.zw * 0.5;
    let point = pixel - material.bounds.xy - half_size;
    let corner = lens_corner(point, half_size, material.radii, material.detail.w);
    let radius = corner.x;
    let q = point * corner.yz - half_size + vec2<f32>(radius);
    let outer = max(q, vec2<f32>(0.0));
    // Smooth only the lighting normal across straight/curved joins. Keep
    // the exact SDF for coverage; limiting the blend to flat spans preserves circles.
    let blend = min(vec2<f32>(material.detail.w), lens_spare(half_size, material.radii, corner));
    let join = max(blend - abs(q), vec2<f32>(0.0));
    let lighting_outer = outer + join * join / max(4.0 * blend, vec2<f32>(0.0001));
    var outward = select(vec2<f32>(0.0, 1.0), vec2<f32>(1.0, 0.0), q.x > q.y);
    if dot(lighting_outer, lighting_outer) > 0.0 { outward = normalize(lighting_outer); }
    outward *= corner.yz;
    let distance = sdf_rounded_rect(point, half_size, material.radii);
    // A cubic inward falloff has no solid band or abrupt inner boundary.
    // Grazing light narrows the bevel; the opposite side catches a weaker reflection.
    let alignment = dot(outward, material.effect.zw);
    let width = max(material.detail.w * (0.35 + 0.65 * abs(alignment)), 0.0001);
    let remaining = 1.0 - clamp(max(-distance, 0.0) / width, 0.0, 1.0);
    let coverage = sdf_alpha(distance) * remaining * remaining * remaining;
    let facing = pow(abs(alignment), 2.4) * select(material.light.w, 1.0, alignment >= 0.0);
    let alpha = clamp(coverage * facing * material.detail.x * material.border_color.a
        * material.effect.y * clip_alpha(pixel), 0.0, 1.0);
    let rgb = material.border_color.rgb;
    let converted = select(rgb, srgb_rgb_to_linear(rgb), material.viewport.z > 0.5);
    return vec4<f32>(converted * alpha, alpha);
}

@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    return light_edge(input.pixel_pos);
}
