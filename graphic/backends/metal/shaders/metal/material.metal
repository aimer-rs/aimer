#include <metal_stdlib>

using namespace metal;

struct MaterialUniform {
    float4 bounds;
    float4 tint;
    float4 border_color;
    float4 shadow;
    float4 effect;
    float4 light;
    float4 detail;
    float4 radii;
    float4 clip_rect;
    float4 clip_radii;
    float4 viewport;
    float4 backdrop_rect;
    float4 liquid;
    float4 liquid2;
};

constant float2 kMaterialCorners[6] = {
    float2(0.0, 0.0), float2(1.0, 0.0), float2(0.0, 1.0),
    float2(1.0, 0.0), float2(1.0, 1.0), float2(0.0, 1.0),
};

struct MaterialVaryings {
    float4 position [[position]];
    float2 uv [[user(loc0)]];
    float2 pixel_pos [[user(loc1)]];
};

vertex MaterialVaryings vs_main(uint vertex_id [[vertex_id]],
                                constant MaterialUniform& material [[buffer(0)]]) {
    float2 uv = kMaterialCorners[vertex_id];
    float2 pixel = material.bounds.xy + uv * material.bounds.zw;
    float2 ndc = float2(pixel.x / max(material.viewport.x, 1.0) * 2.0 - 1.0,
                        1.0 - pixel.y / max(material.viewport.y, 1.0) * 2.0);

    MaterialVaryings out;
    out.position = float4(ndc, 0.0, 1.0);
    out.uv = uv;
    out.pixel_pos = pixel;
    return out;
}

static float selected_radius(float2 point, float4 radii) {
    if (point.x < 0.0) {
        return point.y < 0.0 ? radii.x : radii.w;
    }
    return point.y < 0.0 ? radii.y : radii.z;
}

// One corner of Apple's continuous shape. `inward` is the distance in from the
// two edges that meet there and `reach` how far along each of them the curve
// starts. `curve` is a fit of the Bezier path SwiftUI draws, as its distance in
// from the edge in radii, over the direction `t` from the corner's inner origin
// and the room `x`. The path's outer and middle segments are fitted apart, split
// at `join`, to within 0.0002 radii.
static float continuous_corner(float2 inward, float radius, float2 reach) {
    float near = min(inward.x, inward.y);
    float room = inward.x > inward.y ? reach.x : reach.y;
    float low = room - max(inward.x, inward.y);
    if (low <= 0.0) {
        return -near;
    }
    float t = low / (room - near);
    float x = (room / radius - 1.0) / 0.528665;
    float join = (room - 0.63149 * radius) / (room - 0.07491 * radius);
    float curve;
    if (t < join) {
        float u = t / join;
        float4 powers = float4(1.0, x, x * x, x * x * x);
        curve = u * u * (dot(float4(0.07490561, -0.5251924, 0.9621962, -0.5018064), powers)
            + u * (dot(float4(0.07234517, 1.047924, -2.789277, 1.618087), powers)
            + u * (dot(float4(-0.1271958, -0.6480645, 2.730154, -1.752133), powers)
            + u * dot(float4(0.05498874, 0.1251777, -0.9030471, 0.6359725), powers))));
    } else {
        float3 powers = float3(1.0, x, x * x);
        curve = dot(float3(0.02927194, 0.06454788, 0.1859326), powers)
            + t * (dot(float3(-0.1409242, -0.8825157, -0.5421271), powers)
            + t * (dot(float3(0.8555996, 1.470191, 0.5627541), powers)
            + t * (dot(float3(-0.5940329, -0.8141956, -0.2432254), powers)
            + t * dot(float3(0.1415881, 0.1619623, 0.03667098), powers))));
    }
    return max((radius * curve - near) * sqrt(1.0 + t * t), -near);
}

// The distance when one radius rounds the whole box. A negative radius is
// Apple's continuous corner of that size, reaching 1.528665 radii along an edge
// where there is space.
static float corner_distance(float2 point, float2 half_size, float signed_radius) {
    float limit = min(half_size.x, half_size.y);
    float radius = min(abs(signed_radius), limit);
    if (signed_radius < 0.0 && radius > 0.0) {
        float longest = radius * 1.528665;
        return continuous_corner(half_size - abs(point), radius, min(float2(longest, longest), half_size));
    }
    float2 q = abs(point) - half_size + float2(radius, radius);
    return length(max(q, float2(0.0, 0.0))) + min(max(q.x, q.y), 0.0) - radius;
}

// Whether the box has continuous corners of different sizes.
static bool uneven_continuous(float4 radii) {
    return (radii.x < 0.0 || radii.y < 0.0 || radii.z < 0.0 || radii.w < 0.0)
        && (radii.x != radii.y || radii.x != radii.z || radii.x != radii.w);
}

// The size each of those corners is drawn at: radii are limited along the top and
// bottom first, then along the sides.
static float4 continuous_radii(float2 half_size, float4 radii) {
    float2 size = half_size * 2.0;
    float4 asked = abs(radii);
    float4 wide = min(asked, max(size.x - asked.yxwz, float4(half_size.x, half_size.x, half_size.x, half_size.x)));
    return min(wide, max(size.y - wide.wzyx, float4(half_size.y, half_size.y, half_size.y, half_size.y)));
}

// Continuous corners of different sizes, as SwiftUI's `UnevenRoundedRectangle`
// lays them out: radii are limited along the top and bottom first, then along the
// sides, and the two corners on a side split it in proportion to their radii. A
// corner may pass the middle of the box, so each is asked.
// radii = (top-left, top-right, bottom-right, bottom-left)
static float uneven_distance(float2 point, float2 half_size, float4 radii) {
    float2 size = half_size * 2.0;
    float4 r = continuous_radii(half_size, radii);
    float4 longest = r * 1.528665;
    float4 ex = min(longest, size.x * r / max(r + r.yxwz, float4(0.000001, 0.000001, 0.000001, 0.000001)));
    float4 ey = min(longest, size.y * r / max(r + r.wzyx, float4(0.000001, 0.000001, 0.000001, 0.000001)));
    float2 q = abs(point) - half_size;
    float d = length(max(q, float2(0.0, 0.0))) + min(max(q.x, q.y), 0.0);
    float2 from_min = half_size + point;
    float2 from_max = half_size - point;
    if (r.x > 0.0) {
        d = max(d, continuous_corner(float2(from_min.x, from_min.y), r.x, float2(ex.x, ey.x)));
    }
    if (r.y > 0.0) {
        d = max(d, continuous_corner(float2(from_max.x, from_min.y), r.y, float2(ex.y, ey.y)));
    }
    if (r.z > 0.0) {
        d = max(d, continuous_corner(float2(from_max.x, from_max.y), r.z, float2(ex.z, ey.z)));
    }
    if (r.w > 0.0) {
        d = max(d, continuous_corner(float2(from_min.x, from_max.y), r.w, float2(ex.w, ey.w)));
    }
    return d;
}

static float sdf_rounded_rect(float2 point, float2 half_size, float4 radii) {
    if (uneven_continuous(radii)) {
        return uneven_distance(point, half_size, radii);
    }
    return corner_distance(point, half_size, selected_radius(point, radii));
}

static float sdf_alpha(float distance) {
    float antialias = max(fwidth(distance), 0.65);
    return 1.0 - smoothstep(-antialias, antialias, distance);
}

static float liquid_shape_distance(constant MaterialUniform& material, float2 uv) {
    float2 size = max(material.bounds.zw, float2(1.0));
    float2 half_size = size * 0.5;
    float2 point = (uv - float2(0.5)) * size;

    float tip_pull = material.liquid.w;
    if (tip_pull > 0.0) {
        float vertical_t = clamp(point.y / max(half_size.y, 1.0) * 0.5 + 0.5,
                                 0.0, 1.0);
        float taper = mix(1.0 - tip_pull * 0.82, 1.0, vertical_t);
        point.x /= max(taper, 0.12);
    }

    float distance = sdf_rounded_rect(point, half_size, material.radii);
    float blob_amount = material.liquid.x;
    if (blob_amount > 0.0) {
        float seed = material.liquid.y * 6.28318;
        float angle = atan2(point.y, point.x);
        float wobble = sin(angle * 3.0 + seed) * 0.5
            + sin(angle * 5.0 - seed * 1.7) * 0.3
            + sin(angle * 7.0 + seed * 2.3) * 0.2;
        float amplitude = blob_amount * min(half_size.x, half_size.y) * 0.20;
        distance -= wobble * amplitude;
    }
    return distance;
}

static float surface_alpha(constant MaterialUniform& material, float2 uv) {
    float distance;
    if (material.effect.x > 0.5 && material.effect.x < 1.5) {
        distance = liquid_shape_distance(material, uv);
    } else {
        float2 size = max(material.bounds.zw, float2(1.0));
        float2 point = (uv - float2(0.5)) * size;
        distance = sdf_rounded_rect(point, size * 0.5, material.radii);
    }
    return sdf_alpha(distance);
}

static float clip_alpha(constant MaterialUniform& material, float2 pixel) {
    if (material.clip_rect.z < 0.0) {
        return 1.0;
    }
    if (material.clip_rect.z <= 0.0 || material.clip_rect.w <= 0.0) {
        return 0.0;
    }
    float2 point = pixel - (material.clip_rect.xy + material.clip_rect.zw * 0.5);
    float distance = sdf_rounded_rect(point, material.clip_rect.zw * 0.5,
                                      material.clip_radii);
    return sdf_alpha(distance);
}

static float srgb_to_linear(float value) {
    if (value <= 0.04045) {
        return value / 12.92;
    }
    return pow((value + 0.055) / 1.055, 2.4);
}

static float3 srgb_rgb_to_linear(float3 color) {
    return float3(srgb_to_linear(color.r), srgb_to_linear(color.g),
                  srgb_to_linear(color.b));
}

static float linear_to_srgb(float value) {
    if (value <= 0.0031308) {
        return value * 12.92;
    }
    return 1.055 * pow(value, 1.0 / 2.4) - 0.055;
}

static float3 linear_rgb_to_srgb(float3 color) {
    return float3(linear_to_srgb(color.r), linear_to_srgb(color.g),
                  linear_to_srgb(color.b));
}

static float4 sample_backdrop(constant MaterialUniform& material,
                              texture2d<float> backdrop,
                              sampler backdrop_sampler,
                              float2 pixel) {
    float2 valid_size = max(material.backdrop_rect.zw, float2(1.0));
    float center_offset = (material.effect.x > 1.5 || material.effect.x < -0.5) ? 0.5 : 0.0;
    float2 local_pixel = clamp(pixel - material.backdrop_rect.xy - float2(center_offset),
                               float2(0.0), valid_size - float2(1.0));
    float2 texture_size = float2(float(backdrop.get_width()),
                                 float(backdrop.get_height()));
    return backdrop.sample(backdrop_sampler,
                           (local_pixel + float2(0.5)) / max(texture_size, float2(1.0)));
}

static float4 gaussian_backdrop(constant MaterialUniform& material, texture2d<float> source, sampler backdrop_sampler, float2 pixel) {
    float2 axis = material.effect.x < -0.5 ? float2(1.0, 0.0) : float2(0.0, 1.0);
    int support = int(ceil(material.detail.z));
    float4 total = sample_backdrop(material, source, backdrop_sampler, pixel);
    float normalization = 1.0;
    float previous = 1.0;
    float ratio = material.liquid2.z;
    for (int tap = 1; tap <= support; tap += 2) {
        float first = previous * ratio;
        ratio *= material.liquid2.w;
        float second = tap + 1 <= support ? first * ratio : 0.0;
        float weight = first + second;
        float2 offset = axis * (float(tap) + second / max(weight, 0.00000001));
        total += (sample_backdrop(material, source, backdrop_sampler, pixel + offset) + sample_backdrop(material, source, backdrop_sampler, pixel - offset)) * weight;
        normalization += 2.0 * weight;
        previous = second;
        ratio *= material.liquid2.w;
    }
    return total / normalization;
}

// A large blur is made on a texture `material.liquid.x` times smaller in each
// direction (a power of two up to 8; below 2 the blur is made at full size). One
// pass averages each block of the capture into a texel, a horizontal and a
// vertical Gaussian then run over the small texture, where every pass center is
// a texel center and the two-taps-in-one bilinear read of `gaussian_backdrop` is
// exact, and the material's pass reads the result back with bilinear filtering.
// Sigma is at least four texels there, so the filtering costs under a level.
static float4 reduced_fetch(texture2d<float> source, sampler backdrop_sampler,
                            float2 position, float2 valid) {
    float2 clamped = clamp(position, float2(0.5), valid - float2(0.5));
    float2 texture_size = float2(float(source.get_width()), float(source.get_height()));
    return source.sample(backdrop_sampler, clamped / texture_size);
}

// The average of the `factor` x `factor` block of capture texels under a texel
// of the small texture, as `factor / 2` x `factor / 2` bilinear reads of four
// texels each.
static float4 decimate_backdrop(constant MaterialUniform& material,
                                texture2d<float> backdrop,
                                sampler backdrop_sampler, float2 pixel) {
    float factor = material.liquid.x;
    int count = int(factor) / 2;
    float2 center = pixel * factor;
    float2 valid = max(material.backdrop_rect.zw, float2(1.0));
    float4 total = float4(0.0);
    for (int row = 0; row < count; row++) {
        for (int column = 0; column < count; column++) {
            float2 offset = float2(float(2 * column - (count - 1)), float(2 * row - (count - 1)));
            total += reduced_fetch(backdrop, backdrop_sampler, center + offset, valid);
        }
    }
    return total / float(count * count);
}

// `gaussian_backdrop` over the small texture, along `axis`.
static float4 gaussian_reduced(constant MaterialUniform& material,
                               texture2d<float> source, sampler backdrop_sampler,
                               float2 pixel, float2 axis) {
    float2 valid = max(material.backdrop_rect.zw, float2(1.0));
    int support = int(ceil(material.detail.z));
    float4 total = reduced_fetch(source, backdrop_sampler, pixel, valid);
    float normalization = 1.0;
    float previous = 1.0;
    float ratio = material.liquid2.z;
    for (int tap = 1; tap <= support; tap += 2) {
        float first = previous * ratio;
        ratio *= material.liquid2.w;
        float second = tap + 1 <= support ? first * ratio : 0.0;
        float weight = first + second;
        float2 offset = axis * (float(tap) + second / max(weight, 0.00000001));
        total += (reduced_fetch(source, backdrop_sampler, pixel + offset, valid) + reduced_fetch(source, backdrop_sampler, pixel - offset, valid)) * weight;
        normalization += 2.0 * weight;
        previous = second;
        ratio *= material.liquid2.w;
    }
    return total / normalization;
}

// The blurred small texture under a fragment of the material's own pass.
static float4 reduced_result(constant MaterialUniform& material,
                             texture2d<float> source, sampler backdrop_sampler,
                             float2 pixel) {
    float factor = material.liquid.x;
    float2 valid = max(ceil(material.backdrop_rect.zw / factor), float2(1.0));
    return reduced_fetch(source, backdrop_sampler, (pixel - material.backdrop_rect.xy) / factor, valid);
}

static float4 frosted_backdrop(constant MaterialUniform& material,
                               texture2d<float> backdrop,
                               sampler backdrop_sampler,
                               float2 pixel) {
    float radius = material.detail.z;
    if (radius <= 0.0) {
        return sample_backdrop(material, backdrop, backdrop_sampler, pixel);
    }
    float2 center = pixel;
    if (material.effect.x < 1.5) {
        float reed = sin(pixel.x * 0.115) + sin(pixel.x * 0.037 + pixel.y * 0.021);
        float ripple = cos(pixel.y * 0.083 + reed * 0.7);
        center = pixel + float2(reed * radius * 0.075, ripple * radius * 0.035);
    }
    float axis = radius * 0.42;
    float diagonal = radius * 0.24;
    float4 total = sample_backdrop(material, backdrop, backdrop_sampler, center) * 0.20;
    total += sample_backdrop(material, backdrop, backdrop_sampler,
                             center + float2(axis, 0.0)) * 0.12;
    total += sample_backdrop(material, backdrop, backdrop_sampler,
                             center - float2(axis, 0.0)) * 0.12;
    total += sample_backdrop(material, backdrop, backdrop_sampler,
                             center + float2(0.0, axis)) * 0.12;
    total += sample_backdrop(material, backdrop, backdrop_sampler,
                             center - float2(0.0, axis)) * 0.12;
    total += sample_backdrop(material, backdrop, backdrop_sampler,
                             center + float2(diagonal, diagonal)) * 0.08;
    total += sample_backdrop(material, backdrop, backdrop_sampler,
                             center + float2(diagonal, -diagonal)) * 0.08;
    total += sample_backdrop(material, backdrop, backdrop_sampler,
                             center + float2(-diagonal, diagonal)) * 0.08;
    total += sample_backdrop(material, backdrop, backdrop_sampler,
                             center - float2(diagonal, diagonal)) * 0.08;
    return total;
}

static float3 backdrop_to_material_rgb(constant MaterialUniform& material,
                                       float3 color) {
    if (material.viewport.w > 0.5 && material.viewport.z > 0.5) {
        return linear_rgb_to_srgb(color);
    }
    return color;
}

static float3 adjust_backdrop(constant MaterialUniform& material, float3 color) {
    float luminance = dot(color, float3(0.2126, 0.7152, 0.0722));
    float3 saturated = mix(float3(luminance), color, material.light.x);
    float3 contrasted = (saturated - float3(0.5)) * material.light.z + float3(0.5);
    return clamp(contrasted * material.light.y, float3(0.0), float3(1.0));
}

static float3 glass_frosted_base(constant MaterialUniform& material,
                                 float3 sampled_backdrop) {
    float3 milky_tint = mix(float3(0.86, 0.89, 0.92), material.tint.rgb, 0.72);
    float tint_strength = clamp(material.effect.y * material.tint.a * 0.76,
                                0.0, 0.82);
    return mix(sampled_backdrop, milky_tint, tint_strength);
}

static float3 glass_glow(constant MaterialUniform& material,
                         float2 uv,
                         float3 sampled_backdrop) {
    float2 blue_point = (uv - float2(0.60, 0.34)) * float2(1.35, 1.05);
    float blue = exp(-dot(blue_point, blue_point) * 3.2);
    float2 cyan_point = (uv - float2(0.18, 0.84)) * float2(1.5, 1.1);
    float cyan = exp(-dot(cyan_point, cyan_point) * 4.4);
    float diagonal = smoothstep(0.18, 0.92, uv.x + (1.0 - uv.y) * 0.32);
    float3 glass_base = glass_frosted_base(material, sampled_backdrop);
    float3 highlight_color = mix(float3(0.82, 0.91, 1.0), material.tint.rgb, 0.38);
    float highlight = (blue * 0.22 + cyan * 0.28 + diagonal * 0.08)
        * material.detail.x;
    return glass_base + highlight_color * highlight;
}

static float glass_rim(float2 uv) {
    float edge = min(min(uv.x, uv.y), min(1.0 - uv.x, 1.0 - uv.y));
    float rim = 1.0 - smoothstep(0.0, 0.075, edge);
    float top_sheen = 1.0 - smoothstep(0.0, 0.18, uv.y + uv.x * 0.18);
    return clamp(rim * 0.82 + top_sheen * 0.14, 0.0, 1.0);
}

static float2 liquid_warp(constant MaterialUniform& material, float2 uv) {
    float phase = material.effect.z;
    float strength = material.effect.w;
    float interaction = material.detail.y;
    return float2(
        sin(uv.y * 25.0 + phase * 1.2 + interaction * 4.0) * 0.006
            + sin(uv.y * 8.0 - phase * 0.55) * 0.004,
        cos(uv.x * 22.0 - phase * 0.9 + interaction * 3.0) * 0.0055
            + cos(uv.x * 7.0 + phase * 0.45) * 0.0035) * strength;
}

static float2 liquid_shape_normal(constant MaterialUniform& material, float2 uv) {
    float eps = 0.0015;
    float dx = liquid_shape_distance(material, uv + float2(eps, 0.0))
        - liquid_shape_distance(material, uv - float2(eps, 0.0));
    float dy = liquid_shape_distance(material, uv + float2(0.0, eps))
        - liquid_shape_distance(material, uv - float2(0.0, eps));
    float2 gradient = float2(dx, dy);
    float gradient_length = length(gradient);
    if (gradient_length < 1e-5) {
        return float2(0.0);
    }
    return gradient / gradient_length;
}

static float liquid_bevel_slope(float inset, float bevel_radius) {
    float t = clamp(inset / bevel_radius, 0.0, 1.0);
    float u = 1.0 - t;
    return u / sqrt(max(1.0 - u * u, 1e-4));
}

static float3 liquid_bevel_normal(constant MaterialUniform& material,
                                  float2 uv,
                                  float distance,
                                  float bevel_radius) {
    float inset = max(-distance, 0.0);
    float slope = liquid_bevel_slope(inset, bevel_radius);
    float2 outward = liquid_shape_normal(material, uv);
    return normalize(float3(outward * slope, 1.0));
}

static float2 liquid_bevel_refract_offset(float3 normal, float eta, float depth) {
    float3 incident = float3(0.0, 0.0, -1.0);
    float cos_i = -dot(normal, incident);
    float sin2_t = eta * eta * max(1.0 - cos_i * cos_i, 0.0);
    if (sin2_t >= 1.0) {
        return -normal.xy * depth;
    }
    float cos_t = sqrt(1.0 - sin2_t);
    float3 refracted = eta * incident + (eta * cos_i - cos_t) * normal;
    return refracted.xy / max(abs(refracted.z), 0.05) * depth;
}

static float3 liquid_chromatic_sample(constant MaterialUniform& material,
                                      texture2d<float> backdrop,
                                      sampler backdrop_sampler,
                                      float2 pixel,
                                      float3 normal,
                                      float eta,
                                      float depth,
                                      float aberration) {
    if (aberration <= 0.0) {
        float2 offset = liquid_bevel_refract_offset(normal, eta, depth);
        return backdrop_to_material_rgb(material,
            sample_backdrop(material, backdrop, backdrop_sampler, pixel + offset).rgb);
    }
    float spread = aberration * 0.05;
    float2 red_offset = liquid_bevel_refract_offset(normal, eta * (1.0 - spread), depth);
    float2 green_offset = liquid_bevel_refract_offset(normal, eta, depth);
    float2 blue_offset = liquid_bevel_refract_offset(normal, eta * (1.0 + spread), depth);
    float red = backdrop_to_material_rgb(material,
        sample_backdrop(material, backdrop, backdrop_sampler, pixel + red_offset).rgb).r;
    float green = backdrop_to_material_rgb(material,
        sample_backdrop(material, backdrop, backdrop_sampler, pixel + green_offset).rgb).g;
    float blue = backdrop_to_material_rgb(material,
        sample_backdrop(material, backdrop, backdrop_sampler, pixel + blue_offset).rgb).b;
    return float3(red, green, blue);
}

static float liquid_rim(constant MaterialUniform& material, float distance) {
    float2 size = max(material.bounds.zw, float2(1.0));
    float width = max(min(size.x, size.y) * 0.10, 3.0);
    float inner = clamp(-distance / width, 0.0, 1.0);
    return pow(1.0 - inner, 2.2);
}

static float liquid_sheen(constant MaterialUniform& material, float2 uv, float rim) {
    float phase = material.effect.z;
    float interaction = material.detail.y;
    float seed = material.liquid.y;
    float light_angle = 3.9 + sin(seed * 6.28318) * 0.25
        + sin(phase * 0.2) * 0.10 + interaction * 0.15;
    float2 light_dir = float2(cos(light_angle), sin(light_angle));
    float2 outward = normalize(uv - float2(0.5) + float2(0.0001, -0.0001));
    float facing = clamp(dot(outward, light_dir), 0.0, 1.0);
    return rim * pow(facing, 2.4);
}

static float3 adaptive_tint(constant MaterialUniform& material,
                            float3 sampled_backdrop) {
    float luminance = dot(sampled_backdrop, float3(0.2126, 0.7152, 0.0722));
    float3 lightened = mix(material.tint.rgb, float3(1.0), 0.55);
    float3 darkened = mix(material.tint.rgb, float3(0.0), 0.45);
    return mix(lightened, darkened, luminance);
}

static float3 material_rgb(constant MaterialUniform& material,
                           float2 uv,
                           float3 sampled_backdrop) {
    if (material.effect.x < 0.5) {
        float3 glow = glass_glow(material, uv, sampled_backdrop);
        float rim = glass_rim(uv);
        float border_mix = material.border_color.a * clamp(material.detail.w, 0.0, 1.0);
        float3 edge_color = mix(material.tint.rgb, material.border_color.rgb, border_mix);
        float edge_strength = rim * material.light.w * 0.35;
        return mix(glow, edge_color, edge_strength);
    }

    float distance = liquid_shape_distance(material, uv);
    float rim = liquid_rim(material, distance);
    float sheen = liquid_sheen(material, uv, rim);
    float luminance = dot(sampled_backdrop, float3(0.2126, 0.7152, 0.0722));
    float tint_strength = clamp(material.tint.a * material.effect.y * 0.35, 0.0, 0.5);
    float3 tinted = mix(sampled_backdrop, adaptive_tint(material, sampled_backdrop),
                        tint_strength);
    float3 rim_tone = mix(float3(1.0), float3(0.0), luminance);
    float3 rim_shaded = mix(tinted, rim_tone, rim * material.light.w * 0.55);
    return mix(rim_shaded, float3(1.0), sheen * material.detail.x);
}

static float material_alpha(constant MaterialUniform& material, float2 uv) {
    float opacity = material.effect.y * material.tint.a;
    if (material.effect.x < 0.5) {
        float rim = glass_rim(uv);
        if (material.viewport.w > 0.5 && material.detail.z > 0.0) {
            return 1.0;
        }
        return opacity * (0.62 + rim * material.light.w * 0.30);
    }
    float distance = liquid_shape_distance(material, uv);
    float rim = liquid_rim(material, distance);
    float sheen = liquid_sheen(material, uv, rim);
    float base_alpha = mix(0.8, 1.0, clamp(opacity, 0.0, 1.0));
    return clamp(base_alpha + rim * material.light.w * 0.15
                 + sheen * material.detail.x * 0.15, 0.0, 1.0);
}

// The circle a lens normal is taken from at `point`: its radius, then the signs
// that fold its corner onto the bottom-right one. A continuous corner is stood in
// for by a circle of its size. Uneven ones may pass the middle of the box, so the
// corner is not simply the quadrant's: it is the one whose arc, or the `blend`
// beyond the arc's ends, reaches the point. Where none does the edge is straight.
static float3 lens_corner(float2 point, float2 half_size, float4 radii, float blend) {
    if (uneven_continuous(radii)) {
        float4 r = continuous_radii(half_size, radii);
        float2 size = half_size * 2.0;
        float4 extra_x = min(float4(blend, blend, blend, blend), max((size.x - r - r.yxwz) * 0.5, float4(0.0, 0.0, 0.0, 0.0)));
        float4 extra_y = min(float4(blend, blend, blend, blend), max((size.y - r - r.wzyx) * 0.5, float4(0.0, 0.0, 0.0, 0.0)));
        float3 best = float3(0.0, point.x < 0.0 ? -1.0 : 1.0, point.y < 0.0 ? -1.0 : 1.0);
        float2 box = abs(point) - half_size;
        // The straight edges compete too: a large corner's square can reach past the
        // middle to pixels nearer the far edge. The margin lets a corner win a tie.
        float strongest = length(max(box, float2(0.0, 0.0))) + min(max(box.x, box.y), 0.0) - 0.01;
        // A square corner owns its own blend zone, even where a large arc runs into it.
        if (r.x <= 0.0 && half_size.x - point.x * -1.0 < blend && half_size.y - point.y * -1.0 < blend) {
            return float3(0.0, -1.0, -1.0);
        }
        if (r.y <= 0.0 && half_size.x - point.x * 1.0 < blend && half_size.y - point.y * -1.0 < blend) {
            return float3(0.0, 1.0, -1.0);
        }
        if (r.z <= 0.0 && half_size.x - point.x * 1.0 < blend && half_size.y - point.y * 1.0 < blend) {
            return float3(0.0, 1.0, 1.0);
        }
        if (r.w <= 0.0 && half_size.x - point.x * -1.0 < blend && half_size.y - point.y * 1.0 < blend) {
            return float3(0.0, -1.0, 1.0);
        }
        if (r.x > 0.0) {
            float2 q = float2(point.x * -1.0, point.y * -1.0) - half_size + float2(r.x, r.x);
            if (q.x > -extra_x.x && q.y > -extra_y.x) {
                float arc = length(max(q, float2(0.0, 0.0))) + min(max(q.x, q.y), 0.0) - r.x;
                if (arc > strongest) {
                    strongest = arc;
                    best = float3(r.x, -1.0, -1.0);
                }
            }
        }
        if (r.y > 0.0) {
            float2 q = float2(point.x * 1.0, point.y * -1.0) - half_size + float2(r.y, r.y);
            if (q.x > -extra_x.y && q.y > -extra_y.y) {
                float arc = length(max(q, float2(0.0, 0.0))) + min(max(q.x, q.y), 0.0) - r.y;
                if (arc > strongest) {
                    strongest = arc;
                    best = float3(r.y, 1.0, -1.0);
                }
            }
        }
        if (r.z > 0.0) {
            float2 q = float2(point.x * 1.0, point.y * 1.0) - half_size + float2(r.z, r.z);
            if (q.x > -extra_x.z && q.y > -extra_y.z) {
                float arc = length(max(q, float2(0.0, 0.0))) + min(max(q.x, q.y), 0.0) - r.z;
                if (arc > strongest) {
                    strongest = arc;
                    best = float3(r.z, 1.0, 1.0);
                }
            }
        }
        if (r.w > 0.0) {
            float2 q = float2(point.x * -1.0, point.y * 1.0) - half_size + float2(r.w, r.w);
            if (q.x > -extra_x.w && q.y > -extra_y.w) {
                float arc = length(max(q, float2(0.0, 0.0))) + min(max(q.x, q.y), 0.0) - r.w;
                if (arc > strongest) {
                    strongest = arc;
                    best = float3(r.w, -1.0, 1.0);
                }
            }
        }
        return best;
    }
    float radius = min(abs(selected_radius(point, radii)), min(half_size.x, half_size.y));
    float2 side = sign(point);
    return float3(radius, side.x, side.y);
}

// Half the straight edge left on each axis next to the corner `lens_corner` chose. A
// square corner blends as on a plain box, whatever its neighbours take.
static float2 lens_spare(float2 half_size, float4 radii, float3 corner) {
    if (uneven_continuous(radii) && corner.x > 0.0) {
        float4 r = continuous_radii(half_size, radii);
        float2 size = half_size * 2.0;
        float4 spare_x = max((size.x - r - r.yxwz) * 0.5, float4(0.0, 0.0, 0.0, 0.0));
        float4 spare_y = max((size.y - r - r.wzyx) * 0.5, float4(0.0, 0.0, 0.0, 0.0));
        if (corner.z < 0.0) {
            if (corner.y < 0.0) {
                return float2(spare_x.x, spare_y.x);
            }
            return float2(spare_x.y, spare_y.y);
        }
        if (corner.y < 0.0) {
            return float2(spare_x.w, spare_y.w);
        }
        return float2(spare_x.z, spare_y.z);
    }
    return max(half_size - float2(corner.x, corner.x), float2(0.0, 0.0));
}

// Rounded-rectangle normal in device pixels, independent of aspect ratio.
static float3 lens_bevel_normal(float2 point, float2 half_size, float4 radii, float distance, float bevel_width) {
    float3 corner = lens_corner(point, half_size, radii, 0.0);
    float radius = corner.x;
    float2 q = point * corner.yz - half_size + radius;
    float2 outer = max(q, float2(0.0));
    float2 outward = q.x > q.y ? float2(1.0, 0.0) : float2(0.0, 1.0);
    if (dot(outer, outer) > 0.0) outward = normalize(outer);
    outward *= corner.yz;
    float slope = liquid_bevel_slope(max(-distance, 0.0), bevel_width);
    return normalize(float3(outward * slope, 1.0));
}

// Position across a band of `width` inside the lens edge, and which way it
// faces: z is 0 at the edge and 1 from the inner contour inward, xy is the
// outward direction away from that contour. The inner contour is the lens shape
// pulled in by `width` that keeps the corner radius (as far as it fits), so a
// band wider than the corner radius still has round corners, where a plain
// distance to the edge goes square, and has no medial axis for a normal to jump on.
static float3 lens_band(float2 point, float2 half_size, float4 radii, float width) {
    float3 corner = lens_corner(point, half_size, radii, 0.0);
    float radius = corner.x;
    float2 edge_q = point * corner.yz - half_size + radius;
    float inset = max(-(length(max(edge_q, float2(0.0))) + min(max(edge_q.x, edge_q.y), 0.0) - radius), 0.0);
    float2 inner_half = max(half_size - width, float2(0.0));
    float3 pulled = lens_corner(point, inner_half, radii, 0.0);
    float inner_radius = pulled.x;
    float2 q = point * pulled.yz - inner_half + inner_radius;
    float2 outer = max(q, float2(0.0));
    float gap = max(length(outer) + min(max(q.x, q.y), 0.0) - inner_radius, 0.0);
    float2 outward = q.x > q.y ? float2(1.0, 0.0) : float2(0.0, 1.0);
    if (dot(outer, outer) > 0.0) outward = normalize(outer);
    outward *= pulled.yz;
    return float3(outward, inset / max(inset + gap, 0.0001));
}

static float4 light_edge(constant MaterialUniform& material, float2 pixel) {
    float2 half_size = material.bounds.zw * 0.5;
    float2 point = pixel - material.bounds.xy - half_size;
    float3 corner = lens_corner(point, half_size, material.radii, material.detail.w);
    float radius = corner.x;
    float2 q = point * corner.yz - half_size + float2(radius, radius);
    float2 outer = max(q, float2(0.0, 0.0));
    // Smooth only the lighting normal across straight/curved joins. Keep
    // the exact SDF for coverage; limiting the blend to flat spans preserves circles.
    float2 blend = min(float2(material.detail.w), lens_spare(half_size, material.radii, corner));
    float2 join = max(blend - abs(q), float2(0.0));
    float2 lighting_outer = outer + join * join / max(4.0 * blend, float2(0.0001));
    float2 outward = q.x > q.y ? float2(1.0, 0.0) : float2(0.0, 1.0);
    if (dot(lighting_outer, lighting_outer) > 0.0) outward = normalize(lighting_outer);
    outward *= corner.yz;
    float distance = sdf_rounded_rect(point, half_size, material.radii);
    // A cubic inward falloff has no solid band or abrupt inner boundary.
    // Grazing light narrows the bevel; the opposite side catches a weaker reflection.
    float alignment = dot(outward, material.effect.zw);
    float width = max(material.detail.w * (0.35 + 0.65 * abs(alignment)), 0.0001);
    float remaining = 1.0 - clamp(max(-distance, 0.0) / width, 0.0, 1.0);
    float coverage = sdf_alpha(distance) * remaining * remaining * remaining;
    float facing = pow(abs(alignment), 2.4) * (alignment >= 0.0 ? 1.0 : material.light.w);
    float alpha = clamp(coverage * facing * material.detail.x * material.border_color.a
        * material.effect.y * clip_alpha(material, pixel), 0.0, 1.0);
    float3 rgb = material.border_color.rgb;
    float3 converted = material.viewport.z > 0.5 ? srgb_rgb_to_linear(rgb) : rgb;
    return float4(converted * alpha, alpha);
}

// Analytic color ramp. The ramp lives in slots the other kinds use for other
// things (see `MaterialUniform::apply_gradient`): `tint` is the geometry,
// `light`/`detail` the stop offsets, `border_color`/`shadow` the packed RGBA8
// stop colors stored as raw float bits, and `liquid.xy` the shape and count.
static float gradient_stop_offset(constant MaterialUniform& material, uint index) {
    return index < 4u ? material.light[index] : material.detail[index - 4u];
}

static float4 gradient_stop_color(constant MaterialUniform& material, uint index) {
    float bits = index < 4u ? material.border_color[index] : material.shadow[index - 4u];
    uint packed = as_type<uint>(bits);
    float4 straight = float4(float(packed & 255u), float((packed >> 8u) & 255u),
                             float((packed >> 16u) & 255u), float(packed >> 24u)) / 255.0;
    // Blend premultiplied so a transparent stop does not tint its neighbors.
    return float4(straight.rgb * straight.a, straight.a);
}

static float4 gradient_ramp(constant MaterialUniform& material, float t) {
    uint count = uint(material.liquid.y);
    float4 previous = gradient_stop_color(material, 0u);
    float previous_offset = gradient_stop_offset(material, 0u);
    if (t <= previous_offset) return previous;
    for (uint index = 1u; index < count; index++) {
        float offset = gradient_stop_offset(material, index);
        float4 current = gradient_stop_color(material, index);
        if (t <= offset) {
            float f = clamp((t - previous_offset) / max(offset - previous_offset, 0.000001), 0.0, 1.0);
            return mix(previous, current, f);
        }
        previous = current;
        previous_offset = offset;
    }
    return previous;
}

static float4 gradient_fill(constant MaterialUniform& material, float2 pixel) {
    float2 half_size = material.bounds.zw * 0.5;
    float2 point = pixel - material.bounds.xy - half_size;
    float distance = sdf_rounded_rect(point, half_size, material.radii);
    float coverage = sdf_alpha(distance) * clip_alpha(material, pixel);
    float2 local = pixel - material.bounds.xy;
    float4 geometry = material.tint;
    float shape = material.liquid.x;
    float t;
    if (shape < 0.5) {
        float2 axis = geometry.zw - geometry.xy;
        t = dot(local - geometry.xy, axis) / max(dot(axis, axis), 0.000001);
    } else if (shape < 1.5) {
        t = length((local - geometry.xy) / max(geometry.zw, float2(0.0001)));
    } else {
        float2 offset = local - geometry.xy;
        t = fract((atan2(offset.y, offset.x) - geometry.z) / 6.28318530718);
    }
    float4 ramp = gradient_ramp(material, clamp(t, 0.0, 1.0));
    // Interleaved gradient noise, one 8-bit step wide, hides banding in slow ramps.
    float noise = fract(52.9829189 * fract(dot(pixel, float2(0.06711056, 0.00583715))));
    float3 rgb = clamp(ramp.rgb / max(ramp.a, 0.00001) + (noise - 0.5) / 255.0, 0.0, 1.0);
    float alpha = clamp(ramp.a * material.effect.y * coverage, 0.0, 1.0);
    float3 converted = material.viewport.z > 0.5 ? srgb_rgb_to_linear(rgb) : rgb;
    return float4(converted * alpha, alpha);
}

fragment float4 fs_main(MaterialVaryings varyings [[stage_in]],
                        constant MaterialUniform& material [[buffer(0)]],
                        texture2d<float> backdrop [[texture(1)]],
                        sampler backdrop_sampler [[sampler(2)]],
                        texture2d<float> horizontal_blur [[texture(3)]]) {
    if (material.effect.x > 4.5) return gradient_fill(material, varyings.pixel_pos);
    if (material.effect.x > 3.5) return light_edge(material, varyings.pixel_pos);
    if (material.effect.x > 1.5 && material.viewport.w < 0.5) {
        discard_fragment();
    }
    if (material.effect.x < -0.5) {
        if (material.effect.x < -3.5) return gaussian_reduced(material, horizontal_blur, backdrop_sampler, varyings.pixel_pos, float2(0.0, 1.0));
        if (material.effect.x < -2.5) return gaussian_reduced(material, horizontal_blur, backdrop_sampler, varyings.pixel_pos, float2(1.0, 0.0));
        if (material.effect.x < -1.5) return decimate_backdrop(material, backdrop, backdrop_sampler, varyings.pixel_pos);
        return gaussian_backdrop(material, backdrop, backdrop_sampler, varyings.pixel_pos);
    }
    if (material.effect.x > 2.5) {
        float2 center = material.bounds.xy + material.bounds.zw * 0.5;
        float distance = sdf_rounded_rect(varyings.pixel_pos - center, material.bounds.zw * 0.5, material.radii);
        float depth = material.liquid2.y;
        float bevel_width = material.liquid2.z;
        float2 offset = float2(0.0);
        if (material.tint.x > 0.5) {
            // Radial pull: the inward displacement grows with the square of the position
            // across the band, from nothing at its inner edge to `depth` at the rim.
            if (bevel_width < 0.0) {
                float3 band = lens_band(varyings.pixel_pos - center, material.bounds.zw * 0.5, material.radii, -bevel_width);
                float pull = 1.0 - band.z;
                offset = -band.xy * (depth * pull * pull);
            }
        } else {
            if (bevel_width > 0.0 && -distance < bevel_width) {
                float3 normal = lens_bevel_normal(varyings.pixel_pos - center, material.bounds.zw * 0.5, material.radii, distance, bevel_width);
                offset = liquid_bevel_refract_offset(normal, 2.0 / 3.0, depth);
            } else if (bevel_width < 0.0) {
                // An explicit width, negated: measured against an inner contour that keeps the corner radius.
                float explicit_width = -bevel_width;
                float3 band = lens_band(varyings.pixel_pos - center, material.bounds.zw * 0.5, material.radii, explicit_width);
                if (band.z < 1.0) {
                    float slope = liquid_bevel_slope(band.z * explicit_width, explicit_width);
                    float3 normal = normalize(float3(band.xy * slope, 1.0));
                    offset = liquid_bevel_refract_offset(normal, 2.0 / 3.0, depth);
                }
            }
        }
        float2 origin = material.liquid.xy;
        float2 axes = material.effect.zw;
        float bulge = 1.0;
        if (material.liquid.w > 0.0) {
            // A positive shoulder radius reshapes the bulge from a bell into a slab: full
            // swell across the middle, rolled off along a quarter circle across a band of
            // that width inside the edge. On both axes the band is `lens_band`, which
            // follows the box's own rounded shape; on one axis it is the distance to the
            // edge along that axis.
            if (material.liquid2.w > 0.0) {
                float rise = 1.0 - lens_band(varyings.pixel_pos - center, material.bounds.zw * 0.5, material.radii, material.liquid2.w).z;
                float2 edge_gap = material.bounds.zw * 0.5 - abs(varyings.pixel_pos - center);
                if (axes.x < 0.5) { rise = 1.0 - clamp(max(edge_gap.y, 0.0) / material.liquid2.w, 0.0, 1.0); }
                if (axes.y < 0.5) { rise = 1.0 - clamp(max(edge_gap.x, 0.0) / material.liquid2.w, 0.0, 1.0); }
                bulge += material.liquid.w * sqrt(max(1.0 - rise * rise, 0.0));
            } else {
                float2 extent = max(max(origin - material.bounds.xy, material.bounds.xy + material.bounds.zw - origin), float2(0.001, 0.001));
                float2 normalized = (varyings.pixel_pos - origin) / extent * axes;
                float falloff = max(0.0, 1.0 - dot(normalized, normalized));
                bulge += material.liquid.w * falloff * falloff;
            }
        }
        float2 warped = origin + (varyings.pixel_pos - origin + offset) / (material.liquid.z * bulge);
        float2 sample_pixel = mix(varyings.pixel_pos, warped, axes);
        float mask = clamp(material.effect.y * sdf_alpha(distance) * clip_alpha(material, varyings.pixel_pos), 0.0, 1.0);
        if (mask <= 0.0) discard_fragment();
        float4 enlarged = sample_backdrop(material, backdrop, backdrop_sampler, sample_pixel);
        if (mask >= 1.0) { return enlarged; }
        return mix(sample_backdrop(material, backdrop, backdrop_sampler, varyings.pixel_pos), enlarged, mask);
    }
    float4 filtered;
    if (material.effect.x > 1.5) {
        if (material.detail.z <= 0.0) {
            filtered = sample_backdrop(material, backdrop, backdrop_sampler, varyings.pixel_pos);
        } else if (material.liquid.x > 1.5) {
            filtered = reduced_result(material, horizontal_blur, backdrop_sampler, varyings.pixel_pos);
        } else {
            filtered = gaussian_backdrop(material, horizontal_blur, backdrop_sampler, varyings.pixel_pos);
        }
    } else {
        filtered = frosted_backdrop(material, backdrop, backdrop_sampler, varyings.pixel_pos);
    }
    if (material.effect.x > 1.5) {
        float3 color = backdrop_to_material_rgb(material, filtered.rgb / max(filtered.a, 0.00001));
        float3 rgb = adjust_backdrop(material, color);
        float3 converted = material.viewport.z > 0.5 ? srgb_rgb_to_linear(rgb) : rgb;
        float mask = surface_alpha(material, varyings.uv) * clip_alpha(material, varyings.pixel_pos);
        float weight = clamp(material.effect.y * mask, 0.0, 1.0);
        if (weight <= 0.0) {
            discard_fragment();
        }
        float4 result = float4(converted * filtered.a, filtered.a);
        if (weight < 1.0) {
            result = mix(sample_backdrop(material, backdrop, backdrop_sampler, varyings.pixel_pos), result, weight);
        }
        return result;
    }
    float3 softened = backdrop_to_material_rgb(material, filtered.rgb);
    float3 material_backdrop = softened;
    if (material.effect.x > 0.5 && material.effect.x < 1.5) {
        float2 size = max(material.bounds.zw, float2(1.0));
        float edge_distance = liquid_shape_distance(material, varyings.uv);
        float bevel_radius = max(material.liquid2.y, 1.0);
        float3 normal = liquid_bevel_normal(material, varyings.uv,
                                            edge_distance, bevel_radius);
        float magnification = material.liquid.z;
        float eta = 1.0 / (1.0 + magnification * 0.6);
        float depth = bevel_radius * (1.0 + magnification);
        float2 ripple_pixel = varyings.pixel_pos
            + liquid_warp(material, varyings.uv) * size;
        float3 refracted = liquid_chromatic_sample(
            material, backdrop, backdrop_sampler, ripple_pixel, normal, eta,
            depth, material.liquid2.x);
        material_backdrop = mix(softened, refracted, 0.78);
    }
    float3 sampled_backdrop = adjust_backdrop(material, material_backdrop);
    float3 rgb = clamp(material_rgb(material, varyings.uv, sampled_backdrop),
                       float3(0.0), float3(1.0));
    float mask = surface_alpha(material, varyings.uv)
        * clip_alpha(material, varyings.pixel_pos);
    float alpha = clamp(material_alpha(material, varyings.uv) * mask, 0.0, 1.0);
    float3 converted = material.viewport.z > 0.5
        ? srgb_rgb_to_linear(rgb)
        : rgb;
    return float4(converted * alpha, alpha);
}
