// Splice compositor shaders. Premultiplied alpha throughout.
cbuffer CB : register(b0) { float4 c0, c1, c2, c3, c4, c5; };
Texture2D tex0 : register(t0);
SamplerState smp : register(s0);
struct VSOut { float4 pos : SV_Position; float2 uv : TEXCOORD0; };

VSOut vs_full(uint id : SV_VertexID) {
    VSOut o; float2 p = float2((id << 1) & 2, id & 2);
    o.uv = p; o.pos = float4(p * float2(2, -2) + float2(-1, 1), 0, 1); return o;
}

// c0 = centre px (xy), size px (zw); c1 = cos, sin, targetW, targetH
// c2 = crop l,t,r,b (display uv); c3 = uvMax xy, source rotation (quarter turns), flip flags
VSOut vs_quad(uint id : SV_VertexID) {
    float2 corner = float2(id & 1, id >> 1);
    float2 duv = lerp(c2.xy, 1 - c2.zw, corner);
    float2 local = (duv - 0.5) * c0.zw;
    float2 r = float2(local.x * c1.x - local.y * c1.y, local.x * c1.y + local.y * c1.x);
    float2 px = c0.xy + r;
    VSOut o; o.pos = float4(px.x / c1.z * 2 - 1, 1 - px.y / c1.w * 2, 0, 1);
    float2 u = duv; int fl = (int)c3.w;
    if (fl & 1) u.x = 1 - u.x;
    if (fl & 2) u.y = 1 - u.y;
    int rot = (int)c3.z; float2 s = u;
    if (rot == 1) s = float2(u.y, 1 - u.x);
    else if (rot == 2) s = float2(1 - u.x, 1 - u.y);
    else if (rot == 3) s = float2(1 - u.y, u.x);
    o.uv = s * c3.xy; return o;
}

// c4.x = force opaque (video), else pass through (titles / stills with alpha); c4.y = opacity
float4 ps_src(VSOut i) : SV_Target {
    float4 s = tex0.Sample(smp, i.uv);
    if (c4.x > 0.5) s.a = 1;
    return s * c4.y;
}

// Layer onto the program with an optional transition.
// c4 = (progress 0..1, opacity, transition id, is_out) ; c5.x = aspect (w/h)
float4 clip_sample(float2 uv) { return (any(uv < 0) || any(uv > 1)) ? float4(0, 0, 0, 0) : tex0.Sample(smp, uv); }
float4 ps_comp(VSOut i) : SV_Target {
    float p = saturate(c4.x); float op = c4.y; int k = (int)c4.z; bool isOut = c4.w > 0.5; float asp = c5.x;
    float e = p * p * (3 - 2 * p);
    float2 uv = i.uv; float mask = 1; float dip = 1; float white = 0;
    if (k == 0) op *= p;                                  // cross dissolve
    else if (k == 1) dip = e;                             // dip to black
    else if (k == 2) white = 1 - e;                       // dip to white
    else if (k >= 3 && k <= 6) {                          // slides
        float2 d = k == 3 ? float2(1, 0) : k == 4 ? float2(-1, 0) : k == 5 ? float2(0, 1) : float2(0, -1);
        if (isOut) d = -d;
        uv -= d * (1 - e);
    } else if (k == 7 || k == 8) {                        // wipes
        float x = k == 7 ? 1 - uv.x : uv.x;
        if (isOut) x = 1 - x;
        float s = 0.03; float edge = e * (1 + 2 * s) - s;
        mask = 1 - smoothstep(edge - s, edge + s, x);
    } else if (k == 9) {                                  // iris
        float d = length((uv - 0.5) * float2(asp, 1));
        float r = e * 0.5 * sqrt(asp * asp + 1) * 1.02;
        mask = 1 - smoothstep(r - 0.01, r + 0.01, d);
    } else if (k == 10) {                                 // zoom
        float s = lerp(isOut ? 0.6 : 1.6, 1, e);
        uv = (uv - 0.5) / s + 0.5; op *= p;
    } else if (k == 11) { op *= p;                        // blur dissolve (blur passes run before)
    } else if (k == 13) {                                 // pop (ease-out-back scale)
        float q = e - 1; float s = max(1 + 2.70158 * q * q * q + 1.70158 * q * q, 0.001);
        uv = (uv - 0.5) / s + 0.5; op *= saturate(p * 4);
    }
    float4 s = clip_sample(uv) * mask;
    float3 rgb = s.rgb * dip;
    rgb = lerp(rgb, s.aaa, white);
    return float4(rgb * op, s.a * op);
}

float3 unp(float4 c) { return c.a > 1e-4 ? c.rgb / c.a : float3(0, 0, 0); }
static const float3 LUMA = float3(0.2126, 0.7152, 0.0722);
float2 chroma(float3 c) { return float2(dot(c, float3(-0.169, -0.331, 0.5)), dot(c, float3(0.5, -0.419, -0.081))); }

// c0 = params, c1 = (type, texel w, texel h, time), c2.xy = blur direction, c3.rgb = key colour
float4 ps_fx(VSOut i) : SV_Target {
    int t = (int)c1.x; float2 tx = c1.yz; float4 p = c0;
    float4 s = tex0.Sample(smp, i.uv); float3 c = unp(s); float a = s.a;
    [branch] if (t == 0) {
        c *= exp2(p.x); c = (c - 0.5) * p.y + 0.5;
        float l = dot(c, LUMA); c = lerp(l.xxx, c, p.z); c += float3(p.w, p.w * 0.2, -p.w) * 0.12;
    } else if (t == 1) { c = lerp(c, dot(c, LUMA).xxx, p.x);
    } else if (t == 2) {
        float3 se = float3(dot(c, float3(.393, .769, .189)), dot(c, float3(.349, .686, .168)), dot(c, float3(.272, .534, .131)));
        c = lerp(c, se, p.x);
    } else if (t == 3) {
        float4 acc = 0; float ws = 0;
        [unroll] for (int k = -7; k <= 7; k++) { float w = exp(-k * k / 24.0); acc += tex0.Sample(smp, i.uv + c2.xy * tx * k * p.x / 7.0) * w; ws += w; }
        return acc / ws;
    } else if (t == 4) {
        float4 b = (tex0.Sample(smp, i.uv + float2(tx.x, 0)) + tex0.Sample(smp, i.uv - float2(tx.x, 0)) +
                    tex0.Sample(smp, i.uv + float2(0, tx.y)) + tex0.Sample(smp, i.uv - float2(0, tx.y))) * 0.25;
        return saturate(s + (s - b) * p.x);
    } else if (t == 5) {
        float v = smoothstep(0.75, 0.75 - p.y, length(i.uv - 0.5) * 1.35);
        c *= lerp(1, v, p.x);
    } else if (t == 6) {
        float3 acc = 0;
        [unroll] for (int y = -2; y <= 2; y++) [unroll] for (int x = -2; x <= 2; x++) {
            float4 q = tex0.Sample(smp, i.uv + float2(x, y) * tx * p.y * 3); acc += max(unp(q) - p.x, 0) * q.a; }
        c += acc / 25 * p.z * 3;
    } else if (t == 7) {
        float2 cell = max(p.x, 1) * tx; float2 uv = (floor(i.uv / cell) + 0.5) * cell;
        return tex0.Sample(smp, uv);
    } else if (t == 8) {
        float2 o = float2(p.x, 0) * tx;
        float4 r = tex0.Sample(smp, i.uv + o), b = tex0.Sample(smp, i.uv - o);
        c = float3(unp(r).r, c.g, unp(b).b); a = max(a, max(r.a, b.a));
    } else if (t == 9) {
        float n = frac(sin(dot(floor(i.uv / tx) + c1.w * 61.0, float2(12.9898, 78.233))) * 43758.5453);
        c += (n - 0.5) * p.x;
    } else if (t == 10) { c = lerp(c, 1 - c, p.x);
    } else if (t == 11) {
        float2 uv = i.uv; if (p.x > 0.5) uv.x = 1 - uv.x; if (p.y > 0.5) uv.y = 1 - uv.y;
        return tex0.Sample(smp, uv);
    } else if (t == 12) {
        // chroma key (green / blue screen) in chroma space; soft edge + spill suppression
        float d = distance(chroma(c), chroma(c3.rgb));
        float k = smoothstep(p.x, p.x + p.y + 1e-4, d);
        float spill = (1 - smoothstep(p.x, p.x + p.y + 0.25, d)) * p.z;
        c = lerp(c, dot(c, LUMA).xxx, saturate(spill));
        a *= k;
    } else if (t == 13) {
        // camera shake: smooth pseudo-random offset (+ slight zoom so edges never show)
        float tt = c1.w * p.y;
        float2 o = float2(sin(tt * 1.7) + sin(tt * 3.1 + 1.3) * 0.5, cos(tt * 1.3 + 0.7) + sin(tt * 2.7) * 0.5) * p.x * tx * 0.6;
        float z = 1.0 + p.x * 2.5 * max(tx.x, tx.y);
        return tex0.Sample(smp, (i.uv - 0.5) / z + 0.5 + o);
    } else if (t == 14) {
        // flash: sharp attack, quick decay, repeating
        float ph = frac(c1.w * p.y);
        c = lerp(c, 1.0, p.x * pow(1.0 - ph, 6.0)); a = 1;
    } else if (t == 15) {
        // zoom pulse on the beat
        float ph = frac(c1.w * p.y / 60.0);
        float z = 1.0 + p.x * pow(1.0 - ph, 4.0);
        return tex0.Sample(smp, (i.uv - 0.5) / z + 0.5);
    } else if (t == 16) {
        // cinematic bars for the target aspect (w/h)
        float frame = tx.y / tx.x;
        float hh = 0.5 * min(frame / max(p.x, 0.1), 1.0);
        if (abs(i.uv.y - 0.5) > hh) { c = 0; a = 1; }
    } else if (t == 17) {
        // light leak: warm additive blobs drifting across the frame
        float tt = c1.w * p.y;
        float2 c0p = float2(0.15 + 0.7 * frac(tt * 0.11), 0.2 + 0.25 * sin(tt * 0.7));
        float2 c1p = float2(0.9 - 0.6 * frac(tt * 0.07 + 0.4), 0.8 + 0.15 * cos(tt * 0.5));
        float l = exp(-dot(i.uv - c0p, i.uv - c0p) * 6.0) + 0.7 * exp(-dot(i.uv - c1p, i.uv - c1p) * 9.0);
        c += float3(1.0, 0.55, 0.22) * l * p.x;
    } else if (t == 18) {
        // VHS: chroma bleed, tracking wobble, scanlines and noise
        float tt = c1.w;
        float wob = sin(i.uv.y * 40.0 + tt * 6.0) * 0.0015 * p.x + step(0.985, frac(i.uv.y * 3.0 - tt * 0.4)) * 0.01 * p.x;
        float2 uv = i.uv + float2(wob, 0);
        float3 r = unp(tex0.Sample(smp, uv + float2(3.0 * tx.x * p.x, 0)));
        float3 b = unp(tex0.Sample(smp, uv - float2(3.0 * tx.x * p.x, 0)));
        float3 g = unp(tex0.Sample(smp, uv));
        c = float3(r.r, g.g, b.b);
        c *= 1.0 - 0.18 * p.x * step(0.5, frac(i.uv.y / tx.y * 0.5));
        float n = frac(sin(dot(floor(i.uv / tx) + tt * 37.0, float2(12.9898, 78.233))) * 43758.5453);
        c += (n - 0.5) * 0.08 * p.x; a = 1;
    }
    return float4(saturate(c) * a, a);
}
