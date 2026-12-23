// Smooth motion: in-between frames from the movement between two source frames (own work, no model).
// Flow = displacement in frame units (uv) from one frame to the other; xy = flow, z = match error.
cbuffer CB : register(b0) { float4 p0, p1; }; // p0 = target size xy, 1/target size zw; p1 per pass
Texture2D t0 : register(t0); Texture2D t1 : register(t1); Texture2D t2 : register(t2);
Texture2D t3 : register(t3); Texture2D t4 : register(t4);
SamplerState smp : register(s0);
struct V { float4 pos : SV_Position; float2 uv : TEXCOORD0; };

V vs(uint id : SV_VertexID) {
    V o; float2 p = float2((id << 1) & 2, id & 2);
    o.uv = p; o.pos = float4(p * float2(2, -2) + float2(-1, 1), 0, 1); return o;
}
#define S(t, u) t.SampleLevel(smp, u, 0)

// Brightness of a source frame at flow size. p1.xy = used part of the texture
float4 ps_luma(V i) : SV_Target {
    float2 d = p0.zw * 0.25; float3 c = 0;
    c += S(t0, (i.uv + float2(-d.x, -d.y)) * p1.xy).rgb; c += S(t0, (i.uv + float2(d.x, -d.y)) * p1.xy).rgb;
    c += S(t0, (i.uv + float2(-d.x, d.y)) * p1.xy).rgb;  c += S(t0, (i.uv + float2(d.x, d.y)) * p1.xy).rgb;
    return float4(dot(c, float3(0.2126, 0.7152, 0.0722)) * 0.25, 0, 0, 1);
}
float4 ps_down(V i) : SV_Target {
    float2 d = p0.zw * 0.35;
    float l = S(t0, i.uv + float2(-d.x, -d.y)).x + S(t0, i.uv + float2(d.x, -d.y)).x + S(t0, i.uv + float2(-d.x, d.y)).x + S(t0, i.uv + d).x;
    return float4(l * 0.25, 0, 0, 1);
}
// brightness + slope per pixel
float4 ps_grad(V i) : SV_Target {
    float2 d = p0.zw;
    float l = S(t0, i.uv).x;
    float gx = S(t0, i.uv + float2(d.x, 0)).x - S(t0, i.uv - float2(d.x, 0)).x;
    float gy = S(t0, i.uv + float2(0, d.y)).x - S(t0, i.uv - float2(0, d.y)).x;
    return float4(l, gx * 0.5, gy * 0.5, 1);
}

// Difference of a patch around `u` in this frame (t0) and around `u + v` in the other (t1):
// brightness and slopes, so a change of light doesn't look like movement.
float cost(float2 u, float2 v) {
    float s = 0;
    [unroll] for (int y = -1; y <= 1; y++) [unroll] for (int x = -1; x <= 1; x++) {
        float2 q = u + float2(x, y) * p0.zw * 1.5;
        float3 d = abs(S(t0, q).xyz - S(t1, q + v).xyz);
        s += min(d.x * 0.5 + (d.y + d.z) * 1.5, 0.25);
    }
    return s / 9;
}
float outside(float2 u) { return any(u < 0) || any(u > 1) ? 0.02 : 0; }

// Smallest level: try every movement in reach
float4 ps_search(V i) : SV_Target {
    float2 best = 0; float bc = cost(i.uv, 0) - 0.002;
    [loop] for (int y = -4; y <= 4; y++) [loop] for (int x = -4; x <= 4; x++) {
        float2 v = float2(x, y) * p0.zw;
        float c = cost(i.uv, v) + 0.0004 * length(float2(x, y)) + outside(i.uv + v);
        if (c < bc) { bc = c; best = v; }
    }
    return float4(best, bc, 1);
}
// Start of a level: the best of the coarser level's movements nearby (t2, p1.xy = its pixel size)
float4 ps_prop(V i) : SV_Target {
    float2 best = S(t2, i.uv).xy; float bc = cost(i.uv, best) - 0.001;
    static const float2 O[8] = { float2(-1, 0), float2(1, 0), float2(0, -1), float2(0, 1), float2(-2, -2), float2(2, -2), float2(-2, 2), float2(2, 2) };
    [loop] for (int k = 0; k < 8; k++) {
        float2 v = S(t2, i.uv + O[k] * p1.xy).xy;
        float c = cost(i.uv, v) + outside(i.uv + v);
        if (c < bc) { bc = c; best = v; }
    }
    float c0 = cost(i.uv, 0);
    if (c0 < bc) { bc = c0; best = 0; }
    // second smallest level: also search again, for small things that move far
    int n = (int)p1.z;
    [loop] for (int y = -n; y <= n; y++) [loop] for (int x = -n; x <= n; x++) {
        float2 v = float2(x, y) * p1.w * p0.zw;
        float c = cost(i.uv, v) + 0.012 + outside(i.uv + v);
        if (c < bc) { bc = c; best = v; }
    }
    return float4(best, bc, 1);
}
// One refinement step (Lucas-Kanade, both frames' slopes, robust weights)
float4 ps_lk(V i) : SV_Target {
    float2 v = S(t2, i.uv).xy;
    float3 h = 0; float2 b = 0; float2 sg = 0; float sd = 0, sw = 0;
    [loop] for (int y = -R; y <= R; y++) [loop] for (int x = -R; x <= R; x++) {
        float2 q = i.uv + float2(x, y) * p0.zw;
        float3 a = S(t0, q).xyz, c = S(t1, q + v).xyz;
        float2 g = (a.yz + c.yz) * 0.5; float d = c.x - a.x;
        float w = exp(-(x * x + y * y) / (float)(R * R + 1)) / (1 + d * d * 200);
        h += w * float3(g.x * g.x, g.x * g.y, g.y * g.y); b += w * g * d;
        sg += w * g; sd += w * d; sw += w;
    }
    // half of the constant brightness difference is not movement
    h -= 0.5 * float3(sg.x * sg.x, sg.x * sg.y, sg.y * sg.y) / sw; b -= 0.5 * sg * sd / sw;
    h.xz += 2e-4 * sw + 1e-7;
    float2 dv = -float2(h.z * b.x - h.y * b.y, h.x * b.y - h.y * b.x) / max(h.x * h.z - h.y * h.y, 1e-12);
    float2 n = v + clamp(dv, -1.5, 1.5) * p0.zw;
    float c0 = cost(i.uv, v), c1 = cost(i.uv, n) + outside(i.uv + n);
    return c1 < c0 ? float4(n, c1, 1) : float4(v, c0, 1);
}
// Smooth inside a surface, keep the edge between surfaces (weights: brightness and match error)
float4 ps_smooth(V i) : SV_Target {
    float4 m = S(t2, i.uv); float l = S(t0, i.uv).x;
    float3 s = 0; float sw = 0;
    [loop] for (int y = -2; y <= 2; y++) [loop] for (int x = -2; x <= 2; x++) {
        float2 q = i.uv + float2(x, y) * p0.zw;
        float4 f = S(t2, q); float d = (S(t0, q).x - l) * 12;
        float2 e = (f.xy - m.xy) * p0.xy;
        float w = exp(-d * d - (x * x + y * y) * 0.15 - f.z * 60) / (1 + dot(e, e) * 0.25) + 1e-6;
        s += f.xyz * w; sw += w;
    }
    return float4(s / sw, 1);
}
// Is this a cut? One pixel: x = share of points whose movement there and back doesn't match, y = mean match error.
// t0/t1 = flow A to B / B to A, p1.xy = their size
float4 ps_stat(V i) : SV_Target {
    float n = 0, e = 0;
    [loop] for (int y = 0; y < 24; y++) [loop] for (int x = 0; x < 24; x++) {
        float2 u = (float2(x, y) + 0.5) / 24;
        float3 f = S(t0, u).xyz; float2 d = (f.xy + S(t1, u + f.xy).xy) * p1.xy;
        n += dot(d, d) > 4 ? 1 : 0; e += f.z;
    }
    return float4(n / 576, e / 576, 0, 1);
}

// Movement at time p1.x between the frames. t0/t1 = slopes of A/B, t2/t3 = flow A to B / B to A.
// Out: xy = movement A to B through this pixel, z/w = how visible it is in A / B
float2 agree(float2 u, float2 v, float t) {
    float2 a = u - t * v, b = u + (1 - t) * v;
    float2 ea = (S(t2, a).xy - v) * p0.xy, eb = (S(t3, b).xy + v) * p0.xy;
    float2 r = float2(dot(ea, ea), dot(eb, eb)) / (1 + 0.02 * dot(v * p0.xy, v * p0.xy));
    r = exp(-r * 0.7);
    if (any(a < 0) || any(a > 1)) r.x = 0;
    if (any(b < 0) || any(b > 1)) r.y = 0;
    return r;
}
float score(float2 u, float2 v, float t) {
    float s = 0;
    [unroll] for (int y = -1; y <= 1; y++) [unroll] for (int x = -1; x <= 1; x++) {
        float2 q = u + float2(x, y) * p0.zw;
        float3 d = abs(S(t0, q - t * v).xyz - S(t1, q + (1 - t) * v).xyz);
        s += min(d.x + d.y + d.z, 0.3);
    }
    float2 g = agree(u, v, t);
    return s / 9 + 0.05 * (1 - max(g.x, g.y)) + 0.02 * (1 - min(g.x, g.y));
}
float4 ps_mid(V i) : SV_Target {
    static const float2 O[5] = { float2(0, 0), float2(-1, -1), float2(1, -1), float2(-1, 1), float2(1, 1) };
    float t = p1.x; float2 best = 0; float bc = score(i.uv, 0, t);
    [loop] for (int k = 0; k < 5; k++) {
        float2 o = O[k] * p0.zw * p1.y;
        float2 v = S(t2, i.uv + o).xy;
        v = S(t2, i.uv - t * v).xy; v = S(t2, i.uv - t * v).xy;
        float c = score(i.uv, v, t);
        if (c < bc) { bc = c; best = v; }
        v = -S(t3, i.uv + o).xy;
        v = -S(t3, i.uv + (1 - t) * v).xy; v = -S(t3, i.uv + (1 - t) * v).xy;
        c = score(i.uv, v, t);
        if (c < bc) { bc = c; best = v; }
    }
    return float4(best, agree(i.uv, best, t));
}

// Sharp (Catmull-Rom) sample of `tex`, whose used part is p1.zw
float3 sharp(Texture2D tex, float2 u) {
    float2 full; tex.GetDimensions(full.x, full.y);
    float2 used = full * p1.zw;
    float2 p = clamp(u, 0, 1) * used; float2 c = floor(p - 0.5) + 0.5; float2 f = p - c;
    float2 w0 = f * (-0.5 + f * (1 - 0.5 * f)), w1 = 1 + f * f * (-2.5 + 1.5 * f);
    float2 w2 = f * (0.5 + f * (2 - 1.5 * f)), w3 = f * f * (-0.5 + 0.5 * f);
    float2 w12 = w1 + w2; float2 hi = used - 0.5;
    float2 u0 = clamp(c - 1, 0.5, hi) / full, u12 = clamp(c + w2 / w12, 0.5, hi) / full, u3 = clamp(c + 2, 0.5, hi) / full;
    float3 s = S(tex, float2(u12.x, u12.y)).rgb * w12.x * w12.y;
    s += S(tex, float2(u12.x, u0.y)).rgb * w12.x * w0.y; s += S(tex, float2(u12.x, u3.y)).rgb * w12.x * w3.y;
    s += S(tex, float2(u0.x, u12.y)).rgb * w0.x * w12.y; s += S(tex, float2(u3.x, u12.y)).rgb * w3.x * w12.y;
    float k = w12.x * w12.y + w12.x * (w0.y + w3.y) + (w0.x + w3.x) * w12.y;
    return saturate(s / k);
}
// The in-between frame. t0/t1 = frames A/B, t2 = ps_mid, t3 = ps_stat; p1.x = time
float4 ps_warp(V i) : SV_Target {
    float t = p1.x;
    float2 cut = S(t3, float2(0.5, 0.5)).xy;
    if (cut.x > 0.5 && cut.y > 0.012) return float4(t <= 0.5 ? S(t0, i.uv * p1.zw).rgb : S(t1, i.uv * p1.zw).rgb, 1); // a cut
    float4 m = S(t2, i.uv);
    float3 a = sharp(t0, i.uv - t * m.xy), b = sharp(t1, i.uv + (1 - t) * m.xy);
    float2 w = float2(1 - t, t) * (m.zw * m.zw + 0.01);
    return float4((a * w.x + b * w.y) / (w.x + w.y), 1);
}
