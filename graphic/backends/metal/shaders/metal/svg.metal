struct SvgVertexIn {
    float2 position [[attribute(0)]];
    float4 transform_x [[attribute(1)]];
    float4 transform_y [[attribute(2)]];
    float4 color [[attribute(3)]];
    float4 clip_rect [[attribute(4)]];
    float4 clip_border_radius [[attribute(5)]];
    float4 viewport [[attribute(6)]];
    float coverage [[attribute(7)]];
};

struct SvgVaryings {
    float4 position [[position]];
    float4 color [[user(loc0)]];
    float2 pixel_pos [[user(loc1)]];
    float4 clip_rect [[user(loc2)]];
    float4 clip_border_radius [[user(loc3)]];
    float surface_is_srgb [[user(loc4)]];
    float coverage [[user(loc5)]];
};

struct SvgFragmentIn {
    float4 color [[user(loc0)]];
    float2 pixel_pos [[user(loc1)]];
    float4 clip_rect [[user(loc2)]];
    float4 clip_border_radius [[user(loc3)]];
    float surface_is_srgb [[user(loc4)]];
    float coverage [[user(loc5)]];
};

vertex SvgVaryings vs_main(SvgVertexIn attributes [[stage_in]]) {
    float3 local = float3(attributes.position, 1.0);
    float2 pixel_pos = float2(dot(local, attributes.transform_x.xyz),
                              dot(local, attributes.transform_y.xyz));
    float2 ndc = float2(pixel_pos.x / attributes.viewport.x * 2.0 - 1.0,
                        1.0 - pixel_pos.y / attributes.viewport.y * 2.0);

    SvgVaryings out;
    out.position = float4(ndc, 0.0, 1.0);
    out.color = attributes.color;
    out.pixel_pos = pixel_pos;
    out.clip_rect = attributes.clip_rect;
    out.clip_border_radius = attributes.clip_border_radius;
    out.surface_is_srgb = attributes.viewport.z;
    out.coverage = attributes.coverage;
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

// Continuous corners of different sizes, as SwiftUI's `UnevenRoundedRectangle`
// lays them out: radii are limited along the top and bottom first, then along the
// sides, and the two corners on a side split it in proportion to their radii. A
// corner may pass the middle of the box, so each is asked.
// radii = (top-left, top-right, bottom-right, bottom-left)
static float uneven_distance(float2 point, float2 half_size, float4 radii) {
    float2 size = half_size * 2.0;
    float4 asked = abs(radii);
    float4 wide = min(asked, max(size.x - asked.yxwz, float4(half_size.x, half_size.x, half_size.x, half_size.x)));
    float4 r = min(wide, max(size.y - wide.wzyx, float4(half_size.y, half_size.y, half_size.y, half_size.y)));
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
    if ((radii.x < 0.0 || radii.y < 0.0 || radii.z < 0.0 || radii.w < 0.0)
        && (radii.x != radii.y || radii.x != radii.z || radii.x != radii.w)) {
        return uneven_distance(point, half_size, radii);
    }
    return corner_distance(point, half_size, selected_radius(point, radii));
}

static float clip_alpha(float2 pixel_pos, float4 clip_rect, float4 radii) {
    if (clip_rect.z <= 0.0) {
        return 1.0;
    }
    float2 half_size = clip_rect.zw * 0.5;
    float2 center = clip_rect.xy + half_size;
    float distance = sdf_rounded_rect(pixel_pos - center, half_size, radii);
    return 1.0 - smoothstep(-0.5, 0.5, distance);
}

fragment float4 fs_main(SvgFragmentIn varyings [[stage_in]]) {
    float clip = clip_alpha(varyings.pixel_pos, varyings.clip_rect,
                            varyings.clip_border_radius);
    float4 color = varyings.color;
    if (varyings.surface_is_srgb < 1.5) {
        color = float4(srgb_to_linear(color.r), srgb_to_linear(color.g),
                       srgb_to_linear(color.b), color.a);
    }
    float4 result = float4(color.rgb * color.a, color.a) * clip * varyings.coverage;
    if (varyings.surface_is_srgb < 0.5 && result.a > 0.000001) {
        float3 unpremultiplied = result.rgb / result.a;
        result = float4(float3(linear_to_srgb(unpremultiplied.r),
                               linear_to_srgb(unpremultiplied.g),
                               linear_to_srgb(unpremultiplied.b)) * result.a,
                        result.a);
    }
    return result;
}
