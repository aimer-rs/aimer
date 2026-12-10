// Hand-authored HLSL for underline, strike-through, dotted, dashed and wavy runs.
struct TextViewport { float2 resolution; float surface_is_srgb; float _pad; };
ConstantBuffer<TextViewport> viewport : register(b0, space0);
struct DecorationVertexIn {
    float2 pos : TEXCOORD0; float2 size : TEXCOORD1; float4 color : TEXCOORD2;
    float4 clip_rect : TEXCOORD3; float4 clip_radius : TEXCOORD4; float4 params : TEXCOORD5;
};
struct DecorationVaryings {
    float4 position : SV_Position; float2 uv : TEXCOORD0; float4 color : TEXCOORD1;
    float2 pixel_pos : TEXCOORD2; float4 clip_rect : TEXCOORD3;
    float4 clip_radius : TEXCOORD4; float4 params : TEXCOORD5; float2 size : TEXCOORD6;
};
DecorationVaryings vs_main(uint vertex_id : SV_VertexID, DecorationVertexIn inst) {
    static const float2 corners[6] = {float2(0,0),float2(1,0),float2(0,1),
                                      float2(1,0),float2(1,1),float2(0,1)};
    float2 corner=corners[vertex_id]; float2 pixel=inst.pos+corner*inst.size;
    DecorationVaryings output;
    output.position=float4(pixel.x/viewport.resolution.x*2.0-1.0,
                           1.0-pixel.y/viewport.resolution.y*2.0,0.0,1.0);
    output.uv=corner; output.color=inst.color; output.pixel_pos=pixel;
    output.clip_rect=inst.clip_rect; output.clip_radius=inst.clip_radius;
    output.params=inst.params; output.size=inst.size; return output;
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

float sdf_rounded_rect(float2 p,float2 h,float4 r){
    if ((r.x < 0.0 || r.y < 0.0 || r.z < 0.0 || r.w < 0.0)
        && (r.x != r.y || r.x != r.z || r.x != r.w)) {
        return uneven_distance(p, h, r);
    }
    float qrad=p.x<0.0?(p.y<0.0?r.x:r.w):(p.y<0.0?r.y:r.z);
    return corner_distance(p, h, qrad);
}
float clip_alpha(float2 p,float4 rect,float4 radii){
    float coverage=1.0;
    if(rect.z>=0.0){
        if(rect.z<=0.01||rect.w<=0.01)coverage=0.0;
        else if(any(radii != 0.0)){float2 h=rect.zw*0.5;coverage=1.0-smoothstep(-0.5,0.5,
            sdf_rounded_rect(p-rect.xy-h,h,radii));}
        else {float2 hi=rect.xy+rect.zw;
            coverage=smoothstep(-0.5,0.5,p.x-rect.x)*smoothstep(-0.5,0.5,hi.x-p.x)
                *smoothstep(-0.5,0.5,p.y-rect.y)*smoothstep(-0.5,0.5,hi.y-p.y);}
    }
    return coverage;
}
float srgb_to_linear(float c){return c<=0.04045?c/12.92:pow(max((c+0.055)/1.055,0.0),2.4);}
float linear_to_srgb(float c){return c<=0.0031308?c*12.92:1.055*pow(max(c,0.0),1.0/2.4)-0.055;}
float stroke(float distance,float half_width){return 1.0-smoothstep(-0.5,0.5,distance-half_width);}
float4 fs_main(DecorationVaryings input) : SV_Target0 {
    float style=input.params.x;float thickness=max(input.params.y,0.5);
    float period=max(input.params.z,1.0);float band=max(input.params.w,thickness);
    float px=input.uv.x*input.size.x,py=input.uv.y*input.size.y;
    float center=band*0.5,half_width=thickness*0.5,coverage=0.0;
    if(style<0.5) coverage=stroke(abs(py-center),half_width);
    else if(style<1.5) coverage=max(stroke(abs(py-half_width),half_width),
                                    stroke(abs(py-(band-half_width)),half_width));
    else if(style<2.5){float line_coverage=stroke(abs(py-center),half_width);
        float phase=px-period*floor(px/period);
        coverage=line_coverage*stroke(abs(phase-period*0.5),period*0.25);}
    else if(style<3.5){float line_coverage=stroke(abs(py-center),half_width);
        float phase=px-period*floor(px/period);coverage=line_coverage*step(phase,period*0.6);}
    else {float amplitude=max((band-thickness)*0.5,0.0);
        float wave=center+amplitude*sin(px*6.2831853/period);
        coverage=stroke(abs(py-wave),half_width);}
    coverage*=clip_alpha(input.pixel_pos,input.clip_rect,input.clip_radius);
    float alpha=input.color.a*coverage;float3 rgb=input.color.rgb;
    if(viewport.surface_is_srgb<1.5)rgb=float3(srgb_to_linear(rgb.r),srgb_to_linear(rgb.g),srgb_to_linear(rgb.b));
    float4 result=float4(rgb*alpha,alpha);
    if(viewport.surface_is_srgb<0.5&&alpha>0.00001)result.rgb=float3(linear_to_srgb(rgb.r),linear_to_srgb(rgb.g),linear_to_srgb(rgb.b))*alpha;
    return result;
}
