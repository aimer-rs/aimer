// Hand-authored HLSL for the native Direct3D 12 rectangle pipeline.
struct Viewport {
    float2 size;
    float surface_is_srgb;
    float _pad;
};
ConstantBuffer<Viewport> viewport : register(b0, space0);

struct RectVertexIn {
    float2 pos : TEXCOORD0;
    float2 size : TEXCOORD1;
    float4 color : TEXCOORD2;
    float4 border_radius : TEXCOORD3;
    float4 border_width : TEXCOORD4;
    float4 border_color : TEXCOORD5;
    float4 outline_width : TEXCOORD6;
    float4 outline_color : TEXCOORD7;
    float4 clip_rect : TEXCOORD8;
    float4 clip_border_radius : TEXCOORD9;
    float4 shadow_params : TEXCOORD10;
    float4 shadow_color : TEXCOORD11;
    float4 shadow_flags : TEXCOORD12;
};

struct RectVaryings {
    float4 position : SV_Position;
    float4 color : TEXCOORD0;
    float2 local_pos : TEXCOORD1;
    float2 rect_size : TEXCOORD2;
    float4 border_radius : TEXCOORD3;
    float4 border_width : TEXCOORD4;
    float4 border_color : TEXCOORD5;
    float4 outline_width : TEXCOORD6;
    float4 outline_color : TEXCOORD7;
    float2 pixel_pos : TEXCOORD8;
    float4 clip_rect : TEXCOORD9;
    float4 clip_border_radius : TEXCOORD10;
    float4 shadow_params : TEXCOORD11;
    float4 shadow_color : TEXCOORD12;
    float4 shadow_flags : TEXCOORD13;
};

RectVaryings vs_main(uint vertex_id : SV_VertexID, RectVertexIn inst) {
    static const float2 corners[6] = {
        float2(0, 0), float2(1, 0), float2(0, 1),
        float2(1, 0), float2(1, 1), float2(0, 1)
    };
    float2 corner = corners[vertex_id];
    // A box without a shadow may be turned about its middle, by the sine and the
    // cosine less one that its shadow parameters then hold. Its quad reaches a
    // pixel further out, for the soft edge: that is not on a row of pixels here.
    float2 local_pos = corner * inst.size;
    float2 pixel = inst.pos + corner * inst.size;
    float2 turn = inst.shadow_params.xy;
    if (inst.shadow_color.a <= 0.0 && (turn.x != 0.0 || turn.y != 0.0)) {
        float cosine = turn.y + 1.0;
        float2 half_size = inst.size * 0.5;
        local_pos = local_pos + corner * 2.0 - 1.0;
        float2 from_middle = local_pos - half_size;
        pixel = inst.pos + half_size + float2(
            from_middle.x * cosine - from_middle.y * turn.x,
            from_middle.x * turn.x + from_middle.y * cosine);
    }
    RectVaryings output;
    output.position = float4(pixel.x / viewport.size.x * 2.0 - 1.0,
                             1.0 - pixel.y / viewport.size.y * 2.0, 0.0, 1.0);
    output.color = inst.color;
    output.local_pos = local_pos;
    output.rect_size = inst.size;
    output.border_radius = inst.border_radius;
    output.border_width = inst.border_width;
    output.border_color = inst.border_color;
    output.outline_width = inst.outline_width;
    output.outline_color = inst.outline_color;
    output.pixel_pos = pixel;
    output.clip_rect = inst.clip_rect;
    output.clip_border_radius = inst.clip_border_radius;
    output.shadow_params = inst.shadow_params;
    output.shadow_color = inst.shadow_color;
    output.shadow_flags = inst.shadow_flags;
    return output;
}

// One corner of Apple's continuous shape. `inward` is the distance in from the
// two edges that meet there and `reach` how far along each of them the curve
// starts. `curve` is a fit of the Bezier path SwiftUI draws, as its distance in
// from the edge in radii, over the direction `t` from the corner's inner origin
// and the room `x`. The path's outer and middle segments are fitted apart, split
// at `join`, to within 0.0002 radii.
float continuous_corner(float2 inward, float radius, float2 reach) {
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
float corner_distance(float2 position, float2 half_size, float signed_radius) {
    float limit = min(half_size.x, half_size.y);
    float radius = min(abs(signed_radius), limit);
    if (signed_radius < 0.0 && radius > 0.0) {
        float longest = radius * 1.528665;
        return continuous_corner(half_size - abs(position), radius, min(float2(longest, longest), half_size));
    }
    float2 q = abs(position) - half_size + float2(radius, radius);
    return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - radius;
}

// Continuous corners of different sizes, as SwiftUI's `UnevenRoundedRectangle`
// lays them out: radii are limited along the top and bottom first, then along the
// sides, and the two corners on a side split it in proportion to their radii. A
// corner may pass the middle of the box, so each is asked.
// radii = (top-left, top-right, bottom-right, bottom-left)
float uneven_distance(float2 position, float2 half_size, float4 radii) {
    float2 size = half_size * 2.0;
    float4 asked = abs(radii);
    float4 wide = min(asked, max(size.x - asked.yxwz, float4(half_size.x, half_size.x, half_size.x, half_size.x)));
    float4 r = min(wide, max(size.y - wide.wzyx, float4(half_size.y, half_size.y, half_size.y, half_size.y)));
    float4 longest = r * 1.528665;
    float4 ex = min(longest, size.x * r / max(r + r.yxwz, float4(0.000001, 0.000001, 0.000001, 0.000001)));
    float4 ey = min(longest, size.y * r / max(r + r.wzyx, float4(0.000001, 0.000001, 0.000001, 0.000001)));
    float2 q = abs(position) - half_size;
    float d = length(max(q, 0.0)) + min(max(q.x, q.y), 0.0);
    float2 from_min = half_size + position;
    float2 from_max = half_size - position;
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

// Grows (or, with a negative delta, shrinks) a corner and keeps its style.
float offset_radius(float radius, float delta) {
    return radius < 0.0 ? min(radius - delta, 0.0) : max(radius + delta, 0.0);
}

float rounded_rect_sdf(float2 p, float2 half_size, float4 radii) {
    if ((radii.x < 0.0 || radii.y < 0.0 || radii.z < 0.0 || radii.w < 0.0)
        && (radii.x != radii.y || radii.x != radii.z || radii.x != radii.w)) {
        return uneven_distance(p, half_size, radii);
    }
    float radius = p.x < 0.0 ? (p.y < 0.0 ? radii.x : radii.w)
                             : (p.y < 0.0 ? radii.y : radii.z);
    return corner_distance(p, half_size, radius);
}

float gaussian_integral(float x, float sigma) {
    float normalized = x / (sigma * 1.4142135);
    float t = 1.0 / (1.0 + 0.3275911 * abs(normalized));
    float polynomial = t * (0.254829592 + t * (-0.284496736 + t * (1.421413741
        + t * (-1.453152027 + t * 1.061405429))));
    float erf_value = 1.0 - polynomial * exp(-normalized * normalized);
    return 0.5 + 0.5 * sign(normalized) * erf_value;
}

float shadow_alpha(float distance, float blur, bool is_inset) {
    float sigma = blur * 0.5;
    float alpha = 0.0;
    if (sigma < 0.001) {
        if (is_inset) alpha = distance < 0.0 ? 0.0 : 1.0;
        else alpha = distance < 0.0 ? 1.0 : 0.0;
    } else {
        alpha = gaussian_integral(-distance, sigma);
        if (is_inset) alpha = 1.0 - alpha;
    }
    return alpha;
}

float clip_coverage(float2 pixel, float4 rect, float4 radii) {
    float coverage = 1.0;
    if (rect.z >= 0.0) {
        if (rect.z <= 0.01 || rect.w <= 0.01) {
            coverage = 0.0;
        } else if (any(radii != 0.0)) {
            float2 half_size = rect.zw * 0.5;
            coverage = 1.0 - smoothstep(-0.5, 0.5,
                rounded_rect_sdf(pixel - rect.xy - half_size, half_size, radii));
        } else {
            float2 high = rect.xy + rect.zw;
            coverage = smoothstep(-0.5, 0.5, pixel.x - rect.x)
                     * smoothstep(-0.5, 0.5, high.x - pixel.x)
                     * smoothstep(-0.5, 0.5, pixel.y - rect.y)
                     * smoothstep(-0.5, 0.5, high.y - pixel.y);
        }
    }
    return coverage;
}

float shadow_side_mask(float2 centered, float2 half_size, float side_type,
                       float angle_start, float angle_end) {
    float mask = 0.0;
    const float edge = 2.0;
    if (side_type < 0.5) {
        mask = 1.0;
    } else if (side_type < 1.5) {
        mask = 1.0 - smoothstep(-half_size.y - edge, -half_size.y + edge, centered.y);
    } else if (side_type < 2.5) {
        mask = smoothstep(half_size.x - edge, half_size.x + edge, centered.x);
    } else if (side_type < 3.5) {
        mask = smoothstep(half_size.y - edge, half_size.y + edge, centered.y);
    } else if (side_type < 4.5) {
        mask = 1.0 - smoothstep(-half_size.x - edge, -half_size.x + edge, centered.x);
    } else if (side_type < 5.5) {
        float distance_y = abs(centered.y) - half_size.y;
        float distance_x = abs(centered.x) - half_size.x;
        mask = smoothstep(-edge, edge, distance_y - distance_x);
    } else if (side_type < 6.5) {
        float distance_x = abs(centered.x) - half_size.x;
        float distance_y = abs(centered.y) - half_size.y;
        mask = smoothstep(-edge, edge, distance_x - distance_y);
    } else {
        float distance_top = -(centered.y + half_size.y);
        float distance_right = centered.x - half_size.x;
        float distance_bottom = centered.y - half_size.y;
        float distance_left = -(centered.x + half_size.x);
        if (side_type >= 7.5 && side_type < 8.5) {
            mask = smoothstep(-edge, edge,
                max(distance_top, distance_left) - max(distance_bottom, distance_right));
        } else if (side_type >= 8.5 && side_type < 9.5) {
            mask = smoothstep(-edge, edge,
                max(distance_top, distance_right) - max(distance_bottom, distance_left));
        } else if (side_type >= 9.5 && side_type < 10.5) {
            mask = smoothstep(-edge, edge,
                max(distance_bottom, distance_right) - max(distance_top, distance_left));
        } else if (side_type >= 10.5 && side_type < 11.5) {
            mask = smoothstep(-edge, edge,
                max(distance_bottom, distance_left) - max(distance_top, distance_right));
        } else {
            float angle = atan2(centered.y, centered.x);
            float wrapped_angle = angle - angle_start;
            float range = angle_end - angle_start;
            const float two_pi = 6.2831853;
            wrapped_angle -= floor(wrapped_angle / two_pi) * two_pi;
            range -= floor(range / two_pi) * two_pi;
            mask = wrapped_angle <= range ? 1.0 : 0.0;
        }
    }
    return mask;
}

float srgb_to_linear(float c) {
    return c <= 0.04045 ? c / 12.92 : pow(max((c + 0.055) / 1.055, 0.0), 2.4);
}
float linear_to_srgb(float c) {
    return c <= 0.0031308 ? c * 12.92 : 1.055 * pow(max(c, 0.0), 1.0 / 2.4) - 0.055;
}
float4 srgb_color_to_linear(float4 color) {
    return float4(srgb_to_linear(color.r), srgb_to_linear(color.g),
                  srgb_to_linear(color.b), color.a);
}
float4 finalize_color(float4 color, float alpha) {
    float4 converted = viewport.surface_is_srgb >= 1.5
        ? color : srgb_color_to_linear(color);
    float4 result = float4(converted.rgb * converted.a, converted.a) * alpha;
    if (viewport.surface_is_srgb < 0.5 && result.a > 0.00001) {
        float3 straight = result.rgb / result.a;
        result.rgb = float3(linear_to_srgb(straight.r), linear_to_srgb(straight.g),
                            linear_to_srgb(straight.b)) * result.a;
    }
    return result;
}

float4 fs_main(RectVaryings input) : SV_Target0 {
    if (input.shadow_color.a > 0.0) {
        float2 shadow_offset = input.shadow_params.xy;
        float shadow_blur = input.shadow_params.z;
        float shadow_spread = input.shadow_params.w;
        bool is_inset = input.shadow_flags.x > 0.5;
        float expand_x = shadow_blur + abs(shadow_spread) + abs(shadow_offset.x);
        float expand_y = shadow_blur + abs(shadow_spread) + abs(shadow_offset.y);
        float2 original_size = input.rect_size - float2(expand_x, expand_y) * 2.0;
        float2 original_half = original_size * 0.5;
        float2 centered = input.local_pos - input.rect_size * 0.5;
        float2 shadow_half = original_half + shadow_spread;
        float2 shadow_point = centered - shadow_offset;
        float4 spread_radii = float4(
            offset_radius(input.border_radius.x, shadow_spread),
            offset_radius(input.border_radius.y, shadow_spread),
            offset_radius(input.border_radius.z, shadow_spread),
            offset_radius(input.border_radius.w, shadow_spread));
        float distance = rounded_rect_sdf(shadow_point, shadow_half, spread_radii);
        float alpha = shadow_alpha(distance, shadow_blur, is_inset);
        alpha *= shadow_side_mask(centered, original_half, input.shadow_flags.y,
                                  input.shadow_flags.z, input.shadow_flags.w);
        float clip = clip_coverage(input.pixel_pos, input.clip_rect,
                                   input.clip_border_radius);
        if (is_inset) {
            float original_distance = rounded_rect_sdf(centered, original_half,
                                                       input.border_radius);
            float inside = 1.0 - smoothstep(-0.5, 0.5, original_distance);
            return finalize_color(input.shadow_color, alpha * inside * clip);
        }
        return finalize_color(input.shadow_color, alpha * clip);
    }

    float outline_top = input.outline_width.x;
    float outline_right = input.outline_width.y;
    float outline_bottom = input.outline_width.z;
    float outline_left = input.outline_width.w;
    bool has_outline = outline_top + outline_right + outline_bottom + outline_left > 0.0;
    float2 original_size = float2(input.rect_size.x - outline_left - outline_right,
                                 input.rect_size.y - outline_top - outline_bottom);
    float2 original_half = original_size * 0.5;
    float2 original_local = input.local_pos - float2(outline_left, outline_top);
    float2 original_centered = original_local - original_half;
    float distance = rounded_rect_sdf(original_centered, original_half,
                                      input.border_radius);
    float outer_alpha = 1.0 - smoothstep(-0.5, 0.5, distance);
    float clip = clip_coverage(input.pixel_pos, input.clip_rect,
                               input.clip_border_radius);

    float4 fill_color = input.color;
    float4 stroke_color = input.border_color;
    float4 outline_color = input.outline_color;
    if (viewport.surface_is_srgb < 1.5) {
        fill_color = srgb_color_to_linear(fill_color);
        stroke_color = srgb_color_to_linear(stroke_color);
        outline_color = srgb_color_to_linear(outline_color);
    }

    float4 outline_premultiplied = 0.0;
    if (has_outline) {
        float2 expanded_half = input.rect_size * 0.5;
        float2 expanded_centered = input.local_pos - expanded_half;
        float4 outline_radii = float4(
            input.border_radius.x != 0.0 ? offset_radius(input.border_radius.x, max(outline_top, outline_left)) : 0.0,
            input.border_radius.y != 0.0 ? offset_radius(input.border_radius.y, max(outline_top, outline_right)) : 0.0,
            input.border_radius.z != 0.0 ? offset_radius(input.border_radius.z, max(outline_bottom, outline_right)) : 0.0,
            input.border_radius.w != 0.0 ? offset_radius(input.border_radius.w, max(outline_bottom, outline_left)) : 0.0);
        float outline_distance = rounded_rect_sdf(expanded_centered, expanded_half,
                                                   outline_radii);
        float outline_outer_alpha = 1.0 - smoothstep(-0.5, 0.5, outline_distance);
        float outline_ring_alpha = saturate(outline_outer_alpha - outer_alpha);
        outline_premultiplied = float4(outline_color.rgb * outline_color.a,
                                       outline_color.a) * outline_ring_alpha;
    }

    bool has_border = input.border_width.x + input.border_width.y
        + input.border_width.z + input.border_width.w > 0.0;
    if (has_border) {
        float border_top = input.border_width.x;
        float border_right = input.border_width.y;
        float border_bottom = input.border_width.z;
        float border_left = input.border_width.w;
        float2 inner_offset = float2((border_left - border_right) * 0.5,
                                     (border_top - border_bottom) * 0.5);
        float2 inner_half = max(float2(original_half.x - (border_left + border_right) * 0.5,
                                       original_half.y - (border_top + border_bottom) * 0.5),
                                float2(0.0, 0.0));
        float4 inner_radii = float4(
            offset_radius(input.border_radius.x, -max(border_top, border_left)),
            offset_radius(input.border_radius.y, -max(border_top, border_right)),
            offset_radius(input.border_radius.z, -max(border_bottom, border_right)),
            offset_radius(input.border_radius.w, -max(border_bottom, border_left)));
        float2 inner_point = original_centered - inner_offset;
        float inner_distance = rounded_rect_sdf(inner_point, inner_half, inner_radii);
        float inner_alpha = 1.0 - smoothstep(-0.5, 0.5, inner_distance);
        float border_alpha = saturate(outer_alpha - inner_alpha);
        float final_inner_alpha = min(inner_alpha, outer_alpha);
        float4 fill_premultiplied = float4(fill_color.rgb * fill_color.a,
                                          fill_color.a) * final_inner_alpha;
        float4 border_premultiplied = float4(stroke_color.rgb * stroke_color.a,
                                            stroke_color.a) * border_alpha;
        float4 combined = (outline_premultiplied + border_premultiplied
                           + fill_premultiplied) * clip;
        if (viewport.surface_is_srgb < 0.5 && combined.a > 0.00001) {
            float3 straight = combined.rgb / combined.a;
            combined.rgb = float3(linear_to_srgb(straight.r), linear_to_srgb(straight.g),
                                  linear_to_srgb(straight.b)) * combined.a;
        }
        return combined;
    }

    float4 fill_premultiplied = float4(fill_color.rgb * fill_color.a,
                                       fill_color.a) * outer_alpha;
    float4 combined = (outline_premultiplied + fill_premultiplied) * clip;
    if (viewport.surface_is_srgb < 0.5 && combined.a > 0.000001) {
        float3 straight = combined.rgb / combined.a;
        combined.rgb = float3(linear_to_srgb(straight.r), linear_to_srgb(straight.g),
                              linear_to_srgb(straight.b)) * combined.a;
    }
    return combined;
}
