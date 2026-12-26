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

float rounded_rect_sdf(float2 position, float2 half_size, float4 radii) {
    float radius = min(selected_radius(position, radii), min(half_size.x, half_size.y));
    float2 q = abs(position) - half_size + radius;
    return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - radius;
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

float4 light_edge(float2 pixel) {
    float2 half_size = material.bounds.zw * 0.5;
    float2 position = pixel - material.bounds.xy - half_size;
    float radius = min(selected_radius(position, material.radii), min(half_size.x, half_size.y));
    float2 q = abs(position) - half_size + float2(radius, radius);
    float2 outer = max(q, float2(0.0, 0.0));
    // Smooth only the lighting normal across straight/curved joins. Keep
    // the exact SDF for coverage; limiting the blend to flat spans preserves circles.
    float2 blend = min(float2(material.detail.w, material.detail.w), max(half_size - float2(radius, radius), float2(0.0, 0.0)));
    float2 join = max(blend - abs(q), float2(0.0, 0.0));
    float2 lighting_outer = outer + join * join / max(4.0 * blend, float2(0.0001, 0.0001));
    float2 outward = q.x > q.y ? float2(1.0, 0.0) : float2(0.0, 1.0);
    if (dot(lighting_outer, lighting_outer) > 0.0) outward = normalize(lighting_outer);
    outward *= sign(position);
    float distance = length(outer) + min(max(q.x, q.y), 0.0) - radius;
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
