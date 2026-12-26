// Hand-authored HLSL for Cupid's light edge, which draws with the uniform all materials share.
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

ConstantBuffer<MaterialUniform> material : register(b0, space0);

struct MaterialVaryings {
    float4 position : SV_Position;
    float2 uv : TEXCOORD0;
    float2 pixel_pos : TEXCOORD1;
};

MaterialVaryings vs_main(uint vertex_id : SV_VertexID) {
    static const float2 corners[6] = {
        float2(0, 0), float2(1, 0), float2(0, 1),
        float2(1, 0), float2(1, 1), float2(0, 1)
    };
    float2 uv = corners[vertex_id];
    float2 pixel = material.bounds.xy + uv * material.bounds.zw;
    MaterialVaryings output;
    output.position = float4(pixel.x / max(material.viewport.x, 1.0) * 2.0 - 1.0,
                             1.0 - pixel.y / max(material.viewport.y, 1.0) * 2.0,
                             0.0, 1.0);
    output.uv = uv;
    output.pixel_pos = pixel;
    return output;
}

float selected_radius(float2 position, float4 radii) {
    float radius = radii.z;
    if (position.x < 0.0) {
        radius = position.y < 0.0 ? radii.x : radii.w;
    } else if (position.y < 0.0) {
        radius = radii.y;
    }
    return radius;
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

// Whether the box has continuous corners of different sizes.
bool uneven_continuous(float4 radii) {
    return (radii.x < 0.0 || radii.y < 0.0 || radii.z < 0.0 || radii.w < 0.0)
        && (radii.x != radii.y || radii.x != radii.z || radii.x != radii.w);
}

// The size each of those corners is drawn at: radii are limited along the top and
// bottom first, then along the sides.
float4 continuous_radii(float2 half_size, float4 radii) {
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
float uneven_distance(float2 position, float2 half_size, float4 radii) {
    float2 size = half_size * 2.0;
    float4 r = continuous_radii(half_size, radii);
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

float rounded_rect_sdf(float2 position, float2 half_size, float4 radii) {
    if (uneven_continuous(radii)) {
        return uneven_distance(position, half_size, radii);
    }
    return corner_distance(position, half_size, selected_radius(position, radii));
}

float sdf_alpha(float distance) {
    float antialias = max(fwidth(distance), 0.65);
    return 1.0 - smoothstep(-antialias, antialias, distance);
}

float clip_alpha(float2 pixel) {
    float coverage = 1.0;
    if (material.clip_rect.z >= 0.0) {
        if (material.clip_rect.z <= 0.0 || material.clip_rect.w <= 0.0) {
            coverage = 0.0;
        } else {
            float2 half_size = material.clip_rect.zw * 0.5;
            float2 center = material.clip_rect.xy + half_size;
            coverage = sdf_alpha(rounded_rect_sdf(pixel - center, half_size,
                                                   material.clip_radii));
        }
    }
    return coverage;
}

float srgb_to_linear(float value) {
    return value <= 0.04045 ? value / 12.92
        : pow(max((value + 0.055) / 1.055, 0.0), 2.4);
}

float3 srgb_rgb_to_linear(float3 color) {
    return float3(srgb_to_linear(color.r), srgb_to_linear(color.g),
                  srgb_to_linear(color.b));
}

// The circle a lens normal is taken from at `point`: its radius, then the signs
// that fold its corner onto the bottom-right one. A continuous corner is stood in
// for by a circle of its size. Uneven ones may pass the middle of the box, so the
// corner is not simply the quadrant's: it is the one whose arc, or the `blend`
// beyond the arc's ends, reaches the point. Where none does the edge is straight.
float3 lens_corner(float2 position, float2 half_size, float4 radii, float blend) {
    if (uneven_continuous(radii)) {
        float4 r = continuous_radii(half_size, radii);
        float2 size = half_size * 2.0;
        float4 extra_x = min(float4(blend, blend, blend, blend), max((size.x - r - r.yxwz) * 0.5, float4(0.0, 0.0, 0.0, 0.0)));
        float4 extra_y = min(float4(blend, blend, blend, blend), max((size.y - r - r.wzyx) * 0.5, float4(0.0, 0.0, 0.0, 0.0)));
        float3 best = float3(0.0, position.x < 0.0 ? -1.0 : 1.0, position.y < 0.0 ? -1.0 : 1.0);
        float2 box = abs(position) - half_size;
        // The straight edges compete too: a large corner's square can reach past the
        // middle to pixels nearer the far edge. The margin lets a corner win a tie.
        float strongest = length(max(box, float2(0.0, 0.0))) + min(max(box.x, box.y), 0.0) - 0.01;
        // A square corner owns its own blend zone, even where a large arc runs into it.
        if (r.x <= 0.0 && half_size.x - position.x * -1.0 < blend && half_size.y - position.y * -1.0 < blend) {
            return float3(0.0, -1.0, -1.0);
        }
        if (r.y <= 0.0 && half_size.x - position.x * 1.0 < blend && half_size.y - position.y * -1.0 < blend) {
            return float3(0.0, 1.0, -1.0);
        }
        if (r.z <= 0.0 && half_size.x - position.x * 1.0 < blend && half_size.y - position.y * 1.0 < blend) {
            return float3(0.0, 1.0, 1.0);
        }
        if (r.w <= 0.0 && half_size.x - position.x * -1.0 < blend && half_size.y - position.y * 1.0 < blend) {
            return float3(0.0, -1.0, 1.0);
        }
        if (r.x > 0.0) {
            float2 q = float2(position.x * -1.0, position.y * -1.0) - half_size + float2(r.x, r.x);
            if (q.x > -extra_x.x && q.y > -extra_y.x) {
                float arc = length(max(q, float2(0.0, 0.0))) + min(max(q.x, q.y), 0.0) - r.x;
                if (arc > strongest) {
                    strongest = arc;
                    best = float3(r.x, -1.0, -1.0);
                }
            }
        }
        if (r.y > 0.0) {
            float2 q = float2(position.x * 1.0, position.y * -1.0) - half_size + float2(r.y, r.y);
            if (q.x > -extra_x.y && q.y > -extra_y.y) {
                float arc = length(max(q, float2(0.0, 0.0))) + min(max(q.x, q.y), 0.0) - r.y;
                if (arc > strongest) {
                    strongest = arc;
                    best = float3(r.y, 1.0, -1.0);
                }
            }
        }
        if (r.z > 0.0) {
            float2 q = float2(position.x * 1.0, position.y * 1.0) - half_size + float2(r.z, r.z);
            if (q.x > -extra_x.z && q.y > -extra_y.z) {
                float arc = length(max(q, float2(0.0, 0.0))) + min(max(q.x, q.y), 0.0) - r.z;
                if (arc > strongest) {
                    strongest = arc;
                    best = float3(r.z, 1.0, 1.0);
                }
            }
        }
        if (r.w > 0.0) {
            float2 q = float2(position.x * -1.0, position.y * 1.0) - half_size + float2(r.w, r.w);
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
    float radius = min(abs(selected_radius(position, radii)), min(half_size.x, half_size.y));
    float2 side = sign(position);
    return float3(radius, side.x, side.y);
}

// Half the straight edge left on each axis next to the corner `lens_corner` chose. A
// square corner blends as on a plain box, whatever its neighbours take.
float2 lens_spare(float2 half_size, float4 radii, float3 corner) {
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

float4 light_edge(float2 pixel) {
    float2 half_size = material.bounds.zw * 0.5;
    float2 position = pixel - material.bounds.xy - half_size;
    float3 corner = lens_corner(position, half_size, material.radii, material.detail.w);
    float radius = corner.x;
    float2 q = position * corner.yz - half_size + float2(radius, radius);
    float2 outer = max(q, float2(0.0, 0.0));
    // Smooth only the lighting normal across straight/curved joins. Keep
    // the exact SDF for coverage; limiting the blend to flat spans preserves circles.
    float2 blend = min(float2(material.detail.w, material.detail.w), lens_spare(half_size, material.radii, corner));
    float2 join = max(blend - abs(q), float2(0.0, 0.0));
    float2 lighting_outer = outer + join * join / max(4.0 * blend, float2(0.0001, 0.0001));
    float2 outward = q.x > q.y ? float2(1.0, 0.0) : float2(0.0, 1.0);
    if (dot(lighting_outer, lighting_outer) > 0.0) outward = normalize(lighting_outer);
    outward *= corner.yz;
    float distance = rounded_rect_sdf(position, half_size, material.radii);
    // A cubic inward falloff has no solid band or abrupt inner boundary.
    // Grazing light narrows the bevel; the opposite side catches a weaker reflection.
    float alignment = dot(outward, material.effect.zw);
    float width = max(material.detail.w * (0.35 + 0.65 * abs(alignment)), 0.0001);
    float remaining = 1.0 - clamp(max(-distance, 0.0) / width, 0.0, 1.0);
    float coverage = sdf_alpha(distance) * remaining * remaining * remaining;
    float facing = pow(abs(alignment), 2.4) * (alignment >= 0.0 ? 1.0 : material.light.w);
    float alpha = clamp(coverage * facing * material.detail.x * material.border_color.a
        * material.effect.y * clip_alpha(pixel), 0.0, 1.0);
    float3 rgb = material.border_color.rgb;
    float3 converted = material.viewport.z > 0.5 ? srgb_rgb_to_linear(rgb) : rgb;
    return float4(converted * alpha, alpha);
}

float4 fs_main(MaterialVaryings input) : SV_Target0 {
    return light_edge(input.pixel_pos);
}
