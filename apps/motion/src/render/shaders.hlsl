// Splice Motion compositor shaders. Premultiplied alpha everywhere.
// One constant buffer layout for all passes: C[0..15].
cbuffer CB : register(b0) { float4 C[16]; };
Texture2D tex0 : register(t0);
Texture2D tex1 : register(t1);
Texture2D tex2 : register(t2);
SamplerState smp : register(s0);

struct VSOut { float4 pos : SV_Position; float2 uv : TEXCOORD0; float2 lp : TEXCOORD1; };

static const float3 LUMA = float3(0.2126, 0.7152, 0.0722);
float3 unp(float4 c) { return c.a > 1e-4 ? c.rgb / c.a : float3(0, 0, 0); }

// ------------------------------------------------------------------ geometry
VSOut vs_full(uint id : SV_VertexID) {
    VSOut o; float2 p = float2((id << 1) & 2, id & 2);
    o.uv = p; o.lp = p; o.pos = float4(p * float2(2, -2) + float2(-1, 1), 0, 1); return o;
}

// Layer quad. C0 = (a, b, c, d) and C1 = (tx, ty, targetW, targetH): layer space -> target pixels.
// C2 = drawn rect in layer units (expanded by ~1 px for edge antialiasing), C6 = true rect,
// C3 = source uv rect, C4.x = source rotation (quarter turns, video), C4.y = force opaque.
VSOut vs_quad(uint id : SV_VertexID) {
    float2 k = float2(id & 1, id >> 1);
    float2 lp = lerp(C[2].xy, C[2].zw, k);
    float2 px = float2(C[0].x * lp.x + C[0].z * lp.y + C[1].x, C[0].y * lp.x + C[0].w * lp.y + C[1].y);
    VSOut o;
    o.pos = float4(px.x / C[1].z * 2 - 1, 1 - px.y / C[1].w * 2, 0, 1);
    float2 u = (lp - C[6].xy) / max(C[6].zw - C[6].xy, 1e-6);
    int rot = (int)C[4].x; float2 s = u;
    if (rot == 1) s = float2(u.y, 1 - u.x);
    else if (rot == 2) s = float2(1 - u.x, 1 - u.y);
    else if (rot == 3) s = float2(1 - u.y, u.x);
    o.uv = lerp(C[3].xy, C[3].zw, s);
    o.lp = lp;
    return o;
}

// analytic edge coverage: smooth edges on rotated/scaled quads without MSAA
float cover(float2 lp) {
    float2 fw = max(fwidth(lp), 1e-5);
    float2 d = min(lp - C[6].xy, C[6].zw - lp) / fw;
    return saturate(min(d.x, d.y) + 0.5);
}

float4 ps_tex(VSOut i) : SV_Target {
    float4 s = tex0.Sample(smp, clamp(i.uv, min(C[3].xy, C[3].zw), max(C[3].xy, C[3].zw)));
    if (C[4].y > 0.5) s.a = 1;
    return s * cover(i.lp);
}

float4 ps_solid(VSOut i) : SV_Target { return float4(C[5].rgb * C[5].a, C[5].a) * cover(i.lp); }

// ------------------------------------------------------------------ full-frame passes
// copy with opacity (C0.x)
float4 ps_copy(VSOut i) : SV_Target { return tex0.Sample(smp, i.uv) * C[0].x; }

float3 hard_light(float3 s, float3 d) { return s <= 0.5 ? d * 2 * s : 1 - (1 - d) * (1 - (2 * s - 1)); }
float3 soft_light(float3 s, float3 d) {
    float3 dd = d <= 0.25 ? ((16 * d - 12) * d + 4) * d : sqrt(d);
    return s <= 0.5 ? d - (1 - 2 * s) * d * (1 - d) : d + (2 * s - 1) * (dd - d);
}
float3 blendf(int m, float3 s, float3 d) {
    [branch] switch (m) {
        case 2: return s * d;
        case 3: return s + d - s * d;
        case 4: return hard_light(d, s);
        case 5: return soft_light(s, d);
        case 6: return hard_light(s, d);
        case 7: return min(s, d);
        case 8: return max(s, d);
        case 9: return abs(s - d);
        case 10: return d <= 0 ? 0 : (s >= 1 ? 1 : min(1, d / (1 - s)));
        case 11: return d >= 1 ? 1 : (s <= 0 ? 0 : 1 - min(1, (1 - d) / s));
        default: return s;
    }
}

// blend layer (t0) onto the accumulation (t1). C0 = (mode, opacity)
float4 ps_blend(VSOut i) : SV_Target {
    float4 s = tex0.Sample(smp, i.uv) * C[0].y;
    float4 d = tex1.Sample(smp, i.uv);
    int m = (int)C[0].x;
    float a = s.a + d.a - s.a * d.a;
    if (m == 1) return float4(min(s.rgb + d.rgb, 1), a); // add
    float3 B = blendf(m, unp(s), unp(d));
    return float4(s.rgb * (1 - d.a) + d.rgb * (1 - s.a) + s.a * d.a * B, a);
}

// multiply a layer (t0) by a matte / mask (t1). C0.x: 1 alpha, 2 alpha inverted, 3 luma, 4 luma inverted
float4 ps_matte(VSOut i) : SV_Target {
    float4 l = tex0.Sample(smp, i.uv);
    float4 m = tex1.Sample(smp, i.uv);
    int k = (int)C[0].x;
    float v = (k >= 3) ? dot(m.rgb, LUMA) : m.a;
    if (k == 2 || k == 4) v = 1 - v;
    return l * saturate(v);
}

// combine a new mask (t1) into the accumulated mask (t0). C0 = (mode, inverted, opacity)
float4 ps_maskmix(VSOut i) : SV_Target {
    float acc = tex0.Sample(smp, i.uv).a;
    float m = tex1.Sample(smp, i.uv).a;
    if (C[0].y > 0.5) m = 1 - m;
    m *= C[0].z;
    int k = (int)C[0].x; float r = acc;
    if (k == 1) r = min(1, acc + m);
    else if (k == 2) r = acc * (1 - m);
    else if (k == 3) r = acc * m;
    else if (k == 4) r = abs(acc - m);
    else if (k == 5) r = max(acc, m);
    else if (k == 6) r = min(acc, m);
    return r.xxxx;
}

// adjustment layer: blend processed (t0) over original (t1) through coverage (t2). C0.x = opacity
float4 ps_adjmix(VSOut i) : SV_Target {
    float4 p = tex0.Sample(smp, i.uv), o = tex1.Sample(smp, i.uv);
    return lerp(o, p, saturate(tex2.Sample(smp, i.uv).a * C[0].x));
}

// ------------------------------------------------------------------ effects
// C0..C7 = parameters (one float4 each), C8 = (type, W, H, time), C9 = (render scale, seed, fps, 0)
// C10.xy = pass direction, C11 = pass extras
#define P(n) C[n]
float2 texel() { return 1.0 / C[8].yz; }
float pxs(float v) { return v * C[9].x; } // composition pixels -> render pixels

float hash12(float2 p) { float3 p3 = frac(float3(p.xyx) * 0.1031); p3 += dot(p3, p3.yzx + 33.33); return frac((p3.x + p3.y) * p3.z); }
float vnoise(float2 p) {
    float2 i = floor(p), f = frac(p); float2 u = f * f * (3 - 2 * f);
    return lerp(lerp(hash12(i), hash12(i + float2(1, 0)), u.x), lerp(hash12(i + float2(0, 1)), hash12(i + float2(1, 1)), u.x), u.y);
}
float fbm(float2 p, int oct) {
    float s = 0, a = 0.5, n = 0;
    [loop] for (int k = 0; k < oct; k++) { s += a * vnoise(p); n += a; p = p * 2.03 + 17.1; a *= 0.5; }
    return s / max(n, 1e-4);
}

float4 sample_edge(float2 uv, bool repeat) {
    if (!repeat && (any(uv < 0) || any(uv > 1))) return 0;
    return tex0.SampleLevel(smp, uv, 0);
}

// separable gaussian (also used for directional blur): radius C11.x px, repeat edges C11.y
float4 blur1d(float2 uv) {
    float r = C[11].x; bool rep = C[11].y > 0.5;
    if (r < 0.5) return tex0.Sample(smp, uv);
    int n = (int)min(ceil(r), 32.0);
    float st = r / n; float4 acc = 0; float ws = 0;
    float2 d = C[10].xy * texel();
    [loop] for (int k = -n; k <= n; k++) {
        float x = k / (float)n; float w = exp(-x * x * 4.5);
        acc += sample_edge(uv + d * (k * st), rep) * w; ws += w;
    }
    return acc / ws;
}

float curve5(float x, float y1, float y2, float y3) {
    // Catmull-Rom through (0,0) (.25,y1) (.5,y2) (.75,y3) (1,1)
    float pts[7] = { -y1, 0, y1, y2, y3, 1, 2 - y3 };
    float f = saturate(x) * 4; int i = min((int)f, 3); float t = f - i;
    float p0 = pts[i], p1 = pts[i + 1], p2 = pts[i + 2], p3 = pts[i + 3];
    float t2 = t * t, t3 = t2 * t;
    return 0.5 * (2 * p1 + (-p0 + p2) * t + (2 * p0 - 5 * p1 + 4 * p2 - p3) * t2 + (-p0 + 3 * p1 - 3 * p2 + p3) * t3);
}

float3 hue_rotate(float3 c, float deg) {
    float a = radians(deg); float s = sin(a), k = cos(a);
    float3x3 m = float3x3(
        0.299 + 0.701 * k + 0.168 * s, 0.587 - 0.587 * k + 0.330 * s, 0.114 - 0.114 * k - 0.497 * s,
        0.299 - 0.299 * k - 0.328 * s, 0.587 + 0.413 * k + 0.035 * s, 0.114 - 0.114 * k + 0.292 * s,
        0.299 - 0.300 * k + 1.250 * s, 0.587 - 0.588 * k - 1.050 * s, 0.114 + 0.886 * k - 0.203 * s);
    return mul(m, c);
}
float2 chroma(float3 c) { return float2(dot(c, float3(-0.169, -0.331, 0.5)), dot(c, float3(0.5, -0.419, -0.081))); }

float4 ps_fx(VSOut i) : SV_Target {
    int t = (int)C[8].x; float2 uv = i.uv; float2 tx = texel();
    float2 px = uv * C[8].yz; float time = C[8].w;
    float4 s = tex0.Sample(smp, uv); float3 c = unp(s); float a = s.a;
    [branch] switch (t) {
    case 100: return blur1d(uv);
    case 101: { // glow bright pass: P0 threshold %, P3 colour, P4 use colour
        float l = dot(c, LUMA); float th = P(0).x / 100.0;
        float k = saturate((l - th) / max(1 - th, 1e-3));
        float3 g = (P(4).x > 0.5 ? P(3).rgb * l : c) * k;
        return float4(g * a, k * a);
    }
    case 102: { // glow combine: t1 = blurred glow, P2 intensity
        float4 g = tex1.Sample(smp, uv) * P(2).x;
        return float4(s.rgb + g.rgb, max(a, saturate(g.a)));
    }
    case 103: { // drop shadow: offset alpha in shadow colour. P0 colour, P1 opacity, P2 direction, P3 distance
        float ang = radians(P(2).x); float2 off = float2(sin(ang), -cos(ang)) * pxs(P(3).x) * tx;
        float sa = tex0.Sample(smp, uv - off).a * P(1).x / 100.0;
        return float4(P(0).rgb * sa, sa);
    }
    case 104: { // shadow combine: t1 blurred shadow; P5 shadow only
        float4 sh = tex1.Sample(smp, uv);
        if (P(5).x > 0.5) return sh * (1 - a);
        return s + sh * (1 - a);
    }
    case 5: { // levels
        float ib = P(0).x / 100, iw = max(P(1).x / 100, ib + 1e-3), g = max(P(2).x, 0.01), ob = P(3).x / 100, ow = P(4).x / 100;
        c = saturate((c - ib) / (iw - ib)); c = pow(c, 1 / g); c = lerp(ob, ow, c); break;
    }
    case 6: { // curves lite
        float y1 = 0.25 + P(0).x / 200, y2 = 0.5 + P(1).x / 200, y3 = 0.75 + P(2).x / 200;
        c = float3(curve5(c.r, y1, y2, y3), curve5(c.g, y1, y2, y3), curve5(c.b, y1, y2, y3)); break;
    }
    case 7: { // hue / saturation / lightness
        c = hue_rotate(c, P(0).x);
        float l = dot(c, LUMA); c = lerp(l.xxx, c, 1 + P(1).x / 100);
        float L = P(2).x / 100; c = L >= 0 ? lerp(c, 1, L) : c * (1 + L); break;
    }
    case 8: { // colour correct (Splice)
        c *= exp2(P(0).x); c = (c - 0.5) * P(1).x + 0.5;
        float l = dot(c, LUMA); c = lerp(l.xxx, c, P(2).x); c += float3(P(3).x, P(3).x * 0.2, -P(3).x) * 0.12; break;
    }
    case 9: c = lerp(c, dot(c, LUMA).xxx, P(0).x / 100); break;
    case 10: {
        float3 se = float3(dot(c, float3(.393, .769, .189)), dot(c, float3(.349, .686, .168)), dot(c, float3(.272, .534, .131)));
        c = lerp(c, se, P(0).x / 100); break;
    }
    case 11: c = lerp(c, lerp(P(0).rgb, P(1).rgb, dot(c, LUMA)), P(2).x / 100); break;
    case 12: c = lerp(1 - c, c, P(0).x / 100); break;
    case 13: { // fill
        if (P(2).x > 0.5) { a = 1 - a; c = P(0).rgb; }
        else c = lerp(c, P(0).rgb, P(1).x / 100);
        break;
    }
    case 14: { // gradient ramp (points in composition pixels)
        float2 p0 = P(0).xy * C[9].x, p1 = P(2).xy * C[9].x; float2 d = p1 - p0;
        float k = P(4).x > 0.5 ? length(px - p0) / max(length(d), 1e-3) : dot(px - p0, d) / max(dot(d, d), 1e-3);
        float3 g = lerp(P(1).rgb, P(3).rgb, saturate(k));
        c = lerp(g, c, P(5).x / 100); break;
    }
    case 15: { // noise / grain
        float seed = P(2).x > 0.5 ? floor(time * C[9].z) : 0;
        float2 cell = floor(px / max(pxs(P(3).x), 1));
        float n = hash12(cell + seed * 13.7) - 0.5;
        float3 nc = P(1).x > 0.5 ? float3(n, hash12(cell + seed * 7.1 + 3.3) - 0.5, hash12(cell + seed * 5.9 + 9.1) - 0.5) : n.xxx;
        c += nc * P(0).x / 100; break;
    }
    case 16: { // chromatic aberration
        float2 dir = P(2).x > 0.5 ? (uv - 0.5) * 2 : float2(cos(radians(P(1).x)), sin(radians(P(1).x)));
        float2 o = dir * pxs(P(0).x) * tx;
        float4 r = tex0.Sample(smp, uv + o), b = tex0.Sample(smp, uv - o);
        c = float3(unp(r).r, c.g, unp(b).b); a = max(a, max(r.a, b.a)); break;
    }
    case 17: { // glitch: random block offsets + RGB split, re-rolled `speed` times a second
        float seed = floor(time * max(P(2).x, 0.001));
        float bs = max(pxs(P(1).x), 2);
        float row = floor(px.y / bs);
        float r = hash12(float2(row, seed));
        float amt = P(0).x / 100;
        float shift = (r > 1 - amt * 0.6) ? (hash12(float2(row * 3.1, seed + 1)) - 0.5) * 0.25 * amt : 0;
        float2 u2 = uv + float2(shift, 0);
        float2 o = float2(pxs(P(3).x) * tx.x * amt * (hash12(float2(seed, 5)) - 0.2), 0);
        float4 cr = tex0.Sample(smp, u2 + o), cg = tex0.Sample(smp, u2), cb = tex0.Sample(smp, u2 - o);
        c = float3(unp(cr).r, unp(cg).g, unp(cb).b); a = max(cg.a, max(cr.a, cb.a)); break;
    }
    case 18: { // wave warp
        float th = radians(P(2).x); float2 T = float2(sin(th), -cos(th)); float2 N = float2(cos(th), sin(th));
        float ph = dot(px, T) / max(pxs(P(1).x), 1) * 6.2831853 - time * P(3).x * 6.2831853 + radians(P(4).x);
        float2 u2 = uv + N * sin(ph) * pxs(P(0).x) * tx;
        float4 w = tex0.Sample(smp, u2); return w;
    }
    case 19: { // turbulent displace
        float evo = P(2).x / 360 + (P(4).x > 0.5 ? time * 0.5 : 0);
        float2 q = px / max(pxs(P(1).x), 1); int oct = (int)clamp(P(3).x, 1, 6);
        float2 d = float2(fbm(q + float2(evo, 0), oct), fbm(q + float2(5.2, 1.3 + evo), oct)) - 0.5;
        return tex0.Sample(smp, uv + d * pxs(P(0).x) * tx);
    }
    case 20: { // sharpen
        float4 b = (tex0.Sample(smp, uv + float2(tx.x, 0)) + tex0.Sample(smp, uv - float2(tx.x, 0)) +
                    tex0.Sample(smp, uv + float2(0, tx.y)) + tex0.Sample(smp, uv - float2(0, tx.y))) * 0.25;
        return saturate(s + (s - b) * P(0).x);
    }
    case 21: { // vignette
        float asp = C[8].y / C[8].z;
        float v = smoothstep(0.75, 0.75 - P(1).x / 100, length((uv - 0.5) * float2(asp, 1) / max(asp, 1)) * 1.35);
        c *= lerp(1, v, P(0).x / 100); break;
    }
    case 22: { // mosaic
        float2 cell = max(pxs(P(0).x), 1) * tx; return tex0.Sample(smp, (floor(uv / cell) + 0.5) * cell);
    }
    case 23: { float2 u2 = uv; if (P(0).x > 0.5 && u2.x > 0.5) u2.x = 1 - u2.x; if (P(1).x > 0.5 && u2.y > 0.5) u2.y = 1 - u2.y; return tex0.Sample(smp, u2); }
    case 24: { // chroma key with soft edge and spill suppression
        float d = distance(chroma(c), chroma(P(0).rgb));
        float k = smoothstep(P(1).x, P(1).x + P(2).x + 1e-4, d);
        float spill = (1 - smoothstep(P(1).x, P(1).x + P(2).x + 0.25, d)) * P(3).x / 100;
        c = lerp(c, dot(c, LUMA).xxx, saturate(spill)); a *= k; break;
    }
    case 110: { // transparency grid under the frame (viewer only)
        float2 q = floor(px / C[11].x); float chk = fmod(q.x + q.y, 2) < 1 ? 0.42 : 0.30;
        return float4(s.rgb + chk * (1 - a), 1);
    }
    default: break;
    }
    return float4(saturate(c) * a, a);
}
