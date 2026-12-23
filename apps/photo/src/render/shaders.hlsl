// Cosmos Photo GPU pipeline (Shader Model 4/5, compiled at runtime by d3dcompiler_47).
//
// Spaces: T = pixels of the render target being drawn (a view region, the histogram
// thumbnail or an export band), S = pixels of the source photo (EXIF-oriented, uncropped).
// Every pass gets the affine map T -> S, so the same shaders render the screen preview, the
// histogram and full-size export bands, and strokes/masks stay glued to the photo.
//
// Colour: the source texture holds linear camera RGB (raw: white-balanced "as shot";
// other files: linear sRGB). Develop converts to linear sRGB, tones it and writes
// display-encoded sRGB floats (may exceed 0..1). Layers and blend modes work on those,
// like Affinity/Photoshop in an sRGB document.

//@@ common
// ---------------------------------------------------------------------------------------------
// shared

struct VO { float4 pos : SV_Position; float2 uv : TEXCOORD0; };

// Fullscreen triangle.
VO vs_full(uint id : SV_VertexID) {
    VO o;
    float2 p = float2((id << 1) & 2, id & 2);
    o.uv = p;
    o.pos = float4(p * float2(2, -2) + float2(-1, 1), 0, 1);
    return o;
}

SamplerState smp_lin : register(s0);   // trilinear, clamp
SamplerState smp_pt  : register(s1);   // point, clamp

static const float3 LUMA = float3(0.2126, 0.7152, 0.0722);

float srgb_enc1(float x) {
    float a = abs(x);
    float e = a <= 0.0031308 ? a * 12.92 : 1.055 * pow(a, 1.0 / 2.4) - 0.055;
    return x < 0 ? -e : e;
}
float srgb_dec1(float x) {
    float a = abs(x);
    float d = a <= 0.04045 ? a / 12.92 : pow((a + 0.055) / 1.055, 2.4);
    return x < 0 ? -d : d;
}
float3 srgb_enc(float3 c) { return float3(srgb_enc1(c.r), srgb_enc1(c.g), srgb_enc1(c.b)); }
float3 srgb_dec(float3 c) { return float3(srgb_dec1(c.r), srgb_dec1(c.g), srgb_dec1(c.b)); }

float hash12(float2 p) {
    float3 p3 = frac(float3(p.xyx) * 0.1031);
    p3 += dot(p3, p3.yzx + 33.33);
    return frac((p3.x + p3.y) * p3.z);
}

//@@ import
// ---------------------------------------------------------------------------------------------
// import: raw CFA -> linear camera RGB (Malvar-He-Cutler demosaic), or 8/16-bit sRGB -> linear

cbuffer ImportCB : register(b0) {
    float4 im_map0;     // raw x = dot(map0.xy, out px) + map0.z   (integer orientation map)
    float4 im_map1;     // raw y = dot(map1.xy, out px) + map1.z
    float4 im_origin;   // xy: crop origin in the mosaic, zw: mosaic size - 1
    float4 im_color;    // CFA colour (0 R, 1 G, 2 B) of the 2x2 cells (x&1)+(y&1)*2, relative to crop origin
    float4 im_black;    // black level per cell (0..1 of the 16-bit range)
    float4 im_mul;      // per cell: white balance / (white - black)
};

Texture2D<float> t_raw : register(t0);
Texture2D<float4> t_rgb : register(t1);

float raw_at(int2 p) {
    // mirror at the edges by whole pixels so the Bayer colour of the neighbour stays right
    int2 zw = int2(im_origin.zw);
    int2 q = abs(p);
    q = min(q, 2 * zw - q);
    int cell = (q.x & 1) + (q.y & 1) * 2;
    float v = t_raw.Load(int3(q + int2(im_origin.xy), 0));
    return (v - im_black[cell]) * im_mul[cell];
}
int color_at(int2 p) { return (int)im_color[(p.x & 1) + (p.y & 1) * 2]; }

float4 ps_demosaic(VO i) : SV_Target {
    float2 o = floor(i.pos.xy);
    int2 p = int2(dot(im_map0.xy, o) + im_map0.z, dot(im_map1.xy, o) + im_map1.z);
    float C = raw_at(p);
    float N = raw_at(p + int2(0, -1)), S = raw_at(p + int2(0, 1)), W = raw_at(p + int2(-1, 0)), E = raw_at(p + int2(1, 0));
    float N2 = raw_at(p + int2(0, -2)), S2 = raw_at(p + int2(0, 2)), W2 = raw_at(p + int2(-2, 0)), E2 = raw_at(p + int2(2, 0));
    float NW = raw_at(p + int2(-1, -1)), NE = raw_at(p + int2(1, -1)), SW = raw_at(p + int2(-1, 1)), SE = raw_at(p + int2(1, 1));
    float ring2 = N2 + S2 + W2 + E2;
    float diag = NW + NE + SW + SE;
    // Malvar, He & Cutler 2004 gradient-corrected bilinear kernels (/8)
    float g_at_rb = (4 * C + 2 * (N + S + W + E) - ring2) / 8;
    float rb_at_br = (6 * C + 2 * diag - 1.5 * ring2) / 8;
    float horiz = (5 * C + 4 * (W + E) - (W2 + E2) - diag + 0.5 * (N2 + S2)) / 8; // colour of the left/right neighbours
    float vert = (5 * C + 4 * (N + S) - (N2 + S2) - diag + 0.5 * (W2 + E2)) / 8;  // colour of the up/down neighbours
    int c = color_at(p);
    float3 rgb;
    if (c == 0) rgb = float3(C, g_at_rb, rb_at_br);
    else if (c == 2) rgb = float3(rb_at_br, g_at_rb, C);
    else if (color_at(p + int2(1, 0)) == 0) rgb = float3(horiz, C, vert);
    else rgb = float3(vert, C, horiz);
    // clip at the sensor's saturation (after white balance) so blown highlights stay neutral
    return float4(clamp(rgb, 0.0, 1.0), 1);
}

float4 ps_linearize(VO i) : SV_Target {
    float2 o = floor(i.pos.xy);
    int2 p = int2(dot(im_map0.xy, o) + im_map0.z, dot(im_map1.xy, o) + im_map1.z);
    float4 c = t_rgb.Load(int3(p, 0));
    return float4(srgb_dec(c.rgb), 1);
}

//@@ tone
// ---------------------------------------------------------------------------------------------
// tone: point operations shared by Develop and adjustment layers

cbuffer DevCB : register(b0) {
    float4 d_m0;        // T -> S row 0 (xyz), w: mip LOD of one T pixel in the source
    float4 d_m1;        // T -> S row 1 (xyz), w: S pixels per T pixel
    float4 d_src;       // source size, 1/size
    float4 d_lens0;     // optical centre (S px), radius norm (S px), auto-scale
    float4 d_lens1;     // ptlens a, b, c, vignetting correction
    float4 d_lens2;     // tca scale red, blue, manual distortion, retouch map on
    float4 d_mat0;      // camera -> linear sRGB incl. white balance and exposure
    float4 d_mat1;
    float4 d_mat2;
    float4 d_luma;      // xyz: luminance row of that matrix, w: raw base look on
    float4 d_tone0;     // shadows, highlights, whites, blacks (-1..1)
    float4 d_tone1;     // contrast, vibrance, saturation, clarity
    float4 d_det0;      // nr luma, nr chroma, sharpen amount, sharpen radius
    float4 d_det1;      // sharpen masking, lod tone base, lod clarity base, base contrast
    float4 d_fx0;       // vignette amount, midpoint, roundness, grain amount
    float4 d_fx1;       // grain size (out px), out size (px), curve on
    float4 d_o0;        // T -> output px row 0
    float4 d_o1;        // T -> output px row 1
    float4 d_hsl[8];    // per colour band: hue shift (deg), saturation, luminance
    float4 d_flags;     // x: develop pass (1) / adjustment (0), y: colour mixer in use
};

Texture2D<float4> t_src : register(t0);    // source (camera linear, mipmapped)
Texture2D<float4> t_retouch : register(t1); // clone/heal offset map (premultiplied)
Texture2D<float4> t_curve : register(t2);   // 256x1 combined tone curves
Texture2D<float4> t_base : register(t3);    // adjustment layers: composite below

float3 hsv_from_rgb(float3 c) {
    float mx = max(c.r, max(c.g, c.b)), mn = min(c.r, min(c.g, c.b));
    float d = mx - mn;
    float h = 0;
    if (d > 1e-6) {
        if (mx == c.r) h = (c.g - c.b) / d;
        else if (mx == c.g) h = 2 + (c.b - c.r) / d;
        else h = 4 + (c.r - c.g) / d;
        h = frac(h / 6 + 1);
    }
    return float3(h, mx > 1e-6 ? d / mx : 0, mx);
}
float3 rgb_from_hsv(float3 c) {
    float3 k = saturate(abs(frac(c.x + float3(0, 2.0 / 3, 1.0 / 3)) * 6 - 3) - 1);
    return c.z * lerp(float3(1, 1, 1), k, c.y);
}

float contrast_curve(float x, float c) {
    // S-curve on display values: smoothstep for more contrast, its inverse for less; endpoints fixed
    float xc = saturate(x);
    float s = c >= 0 ? xc * xc * (3 - 2 * xc) : 0.5 - sin(asin(1 - 2 * xc) / 3);
    return lerp(xc, s, abs(c)) + (x - xc);
}

// lin: linear sRGB (already through the white balance / camera matrix).
// lb: local luminance base (blurred), lc: clarity base. Returns display-encoded sRGB.
float3 tone(float3 lin, float lb, float lc) {
    float L = max(dot(lin, LUMA), 1e-6);
    // shadows / highlights in stops, steered by the blurred base so local detail survives
    float eb = log2(max(lb, 1e-6) / 0.18);
    float stops = d_tone0.x * 1.6 * smoothstep(1.0, -4.5, eb) + d_tone0.y * 1.5 * smoothstep(-0.5, 2.6, eb);
    // clarity: boost the difference to a ~20 px blur, strongest in the midtones
    if (d_tone1.w != 0) {
        float e = log2(L / 0.18);
        float det = clamp(e - log2(max(lc, 1e-6) / 0.18), -2, 2);
        stops += d_tone1.w * 0.7 * det * (1 - smoothstep(1.5, 3.5, abs(e + 0.5)));
    }
    lin *= exp2(stops);
    L *= exp2(stops);
    // raw base look: gentle highlight shoulder so the extra raw headroom rolls off instead of clipping
    if (d_luma.w > 0) {
        float t = 0.72;
        float Lm = L > t ? t + (1 - t) * (1 - exp(-(L - t) / (1 - t))) * 1.06 : L;
        lin *= Lm / L;
    }
    // saturation & vibrance (vibrance boosts muted colours, protects skin)
    float Ln = max(dot(lin, LUMA), 1e-6);
    float3 hsv0 = hsv_from_rgb(max(lin, 0));
    float skin = 1 - 0.6 * exp(-pow((hsv0.x - 0.07) / 0.05, 2));
    float vib = d_tone1.y * (1 - hsv0.y) * (d_tone1.y > 0 ? skin : 1);
    lin = Ln + (lin - Ln) * max(0, (1 + d_tone1.z) * (1 + vib));

    float3 d = srgb_enc(lin);
    // whites / blacks / contrast on display values
    float base_c = d_det1.w;
    float3 dc = min(d, 1.25);
    d += d_tone0.z * 0.14 * dc * dc * dc * dc;
    float3 inv = saturate(1 - d);
    d += d_tone0.w * 0.12 * inv * inv * inv * inv;
    float cc = clamp(d_tone1.x + base_c, -1, 1);
    if (cc != 0) d = float3(contrast_curve(d.r, cc), contrast_curve(d.g, cc), contrast_curve(d.b, cc));

    // HSL per colour band (red, orange, yellow, green, aqua, blue, purple, magenta)
    float3 hsv = hsv_from_rgb(max(d, 0));
    if (d_flags.y > 0 && hsv.y > 1e-4) {
        static const float centres[8] = { 0, 30, 60, 120, 180, 225, 270, 315 };
        float h = hsv.x * 360;
        float dh = 0, ds = 0, dl = 0, wsum = 0;
        [unroll] for (int k = 0; k < 8; k++) {
            float prev = centres[(k + 7) % 8], next = centres[(k + 1) % 8];
            float c0 = centres[k];
            float dist = h - c0;
            dist = dist - 360 * round(dist / 360);
            float half_w = dist < 0 ? fmod(c0 - prev + 360, 360) : fmod(next - c0 + 360, 360);
            float w = saturate(1 - abs(dist) / max(half_w, 1));
            w = w * w * (3 - 2 * w);
            dh += w * d_hsl[k].x; ds += w * d_hsl[k].y; dl += w * d_hsl[k].z; wsum += w;
        }
        if (wsum > 0) { dh /= wsum; ds /= wsum; dl /= wsum; }
        float sat_w = smoothstep(0.0, 0.25, hsv.y);
        hsv.x = frac(hsv.x + dh / 360 + 1);
        hsv.y = saturate(hsv.y * (1 + ds));
        float3 shifted = rgb_from_hsv(hsv);
        shifted *= exp2(dl * 0.9 * sat_w);
        d = lerp(d, shifted, sat_w); // greys and near-greys are left alone
    }
    // tone curve LUT (master then per channel), linear extrapolation above 1
    if (d_fx1.w > 0) {
        float3 x = saturate(d) * (255.0 / 256.0) + 0.5 / 256.0;
        float3 over = d - saturate(d);
        d = float3(t_curve.SampleLevel(smp_lin, float2(x.r, 0.5), 0).r,
                   t_curve.SampleLevel(smp_lin, float2(x.g, 0.5), 0).g,
                   t_curve.SampleLevel(smp_lin, float2(x.b, 0.5), 0).b) + over;
    }
    return d;
}

// ---------------------------------------------------------------------------------------------
// develop: geometry, lens, retouch, noise reduction, sharpening, then tone, vignette, grain

float2 lens_map(float2 s) {
    float2 v = s - d_lens0.xy;
    float r = length(v) / d_lens0.z * d_lens0.w;
    float a = d_lens1.x, b = d_lens1.y, c = d_lens1.z;
    float f = a * r * r * r + b * r * r + c * r + 1 - a - b - c;
    f *= 1 + d_lens2.z * r * r;
    return d_lens0.xy + v * d_lens0.w * f;
}

float3 src_at(float2 s, float lod) { return t_src.SampleLevel(smp_lin, s * d_src.zw, lod).rgb; }
float lum_cam(float3 c) { return max(dot(c, d_luma.xyz), 1e-6); }

// Noise-reduced, sharpened camera RGB around source pixel s (centre-pixel spacing = one T pixel).
float3 fetch(float2 s) {
    float lod = d_m0.w;
    float unit = max(d_m1.w, 1.0);
    float3 c = src_at(s, lod);
    if (d_lens2.x != 1 || d_lens2.y != 1) {
        // lateral chromatic aberration: red and blue planes are scaled around the optical centre
        c.r = src_at(d_lens0.xy + (s - d_lens0.xy) * d_lens2.x, lod).r;
        c.b = src_at(d_lens0.xy + (s - d_lens0.xy) * d_lens2.y, lod).b;
    }
    float nr = d_det0.x, nrc = d_det0.y, sh = d_det0.z;
    if (nr <= 0 && sh <= 0 && nrc <= 0) return c;
    float Yc = lum_cam(c);
    float3 outc = c;
    float Y = Yc;
    float ysum = Yc, wsum = 1, blur = Yc * 4, bw = 4;
    if (nr > 0 || sh > 0) {
        // 3x3 bilateral on luminance; the same taps give the unsharp-mask blur
        float sigma = (0.004 + 0.06 * nr) * sqrt(Yc + 0.01);
        [unroll] for (int y = -1; y <= 1; y++) {
            [unroll] for (int x = -1; x <= 1; x++) {
                if (x == 0 && y == 0) continue;
                float Yn = lum_cam(src_at(s + float2(x, y) * unit, lod));
                float sw = (x == 0 || y == 0) ? 2 : 1;
                blur += Yn * sw; bw += sw;
                float dy = (Yn - Yc) / sigma;
                float w = sw * exp(-0.5 * dy * dy) * (nr > 0 ? 1 : 0);
                ysum += Yn * w; wsum += w;
            }
        }
        Y = lerp(Yc, ysum / wsum, saturate(nr * 1.5));
    }
    if (sh > 0) {
        float r = d_det0.w;
        float2 o = float2(r, 0) * unit;
        float Yr = (lum_cam(src_at(s + o.xy, lod)) + lum_cam(src_at(s - o.xy, lod)) + lum_cam(src_at(s + o.yx, lod)) + lum_cam(src_at(s - o.yx, lod))) * 0.25;
        float b3 = blur / bw;
        float base = lerp(b3, Yr, saturate(r - 1));
        float detail = Y - base;
        // masking: only sharpen where there is an edge (0 = everywhere)
        float edge = abs(detail) / (Y + 0.02);
        float m = smoothstep(d_det1.x * 0.08, d_det1.x * 0.08 + 0.02, edge);
        // weaker when the view is zoomed out (the mip already removed that detail)
        float atten = 1.0 / max(1.0, d_m1.w);
        Y = max(0, Y + detail * sh * 2.0 * m * atten);
    }
    outc = c * (Y / Yc);
    if (nrc > 0) {
        // chroma noise: take colour ratios from a coarser mip level
        float3 cc = src_at(s, lod + 1 + 2 * nrc);
        float Ycc = lum_cam(cc);
        outc = lerp(outc, cc * (Y / Ycc), saturate(nrc * 1.2));
    }
    return outc;
}

float4 ps_develop(VO i) : SV_Target {
    float2 t = i.pos.xy;
    float2 s0 = float2(dot(d_m0.xyz, float3(t, 1)), dot(d_m1.xyz, float3(t, 1)));
    float2 s = lens_map(s0);
    if (any(s < 0) || any(s > d_src.xy)) return float4(0, 0, 0, 1);
    float3 cam = fetch(s);
    float lb_cam = lum_cam(src_at(s, d_det1.y));
    float lc_cam = lum_cam(src_at(s, d_det1.z));
    if (d_lens2.w > 0) {
        // clone / heal: the map holds (offset.xy, heal LOD) premultiplied by its coverage
        float4 r = t_retouch.Load(int3(t, 0));
        if (r.a > 0.002) {
            float3 off = r.xyz / r.a;
            float2 s2 = s + off.xy;
            float3 c2 = fetch(s2);
            if (off.z > 0) {
                float3 lo_dst = src_at(s, off.z) + 1e-4;
                float3 lo_src = src_at(s2, off.z) + 1e-4;
                c2 *= lo_dst / lo_src;
            }
            cam = lerp(cam, c2, saturate(r.a));
            lb_cam = lerp(lb_cam, lum_cam(src_at(s2, d_det1.y)), saturate(r.a) * (off.z > 0 ? 0 : 1));
            lc_cam = lerp(lc_cam, lum_cam(src_at(s2, d_det1.z)), saturate(r.a) * (off.z > 0 ? 0 : 1));
        }
    }
    // lens vignetting correction (radial gain)
    float rn = length(s - d_lens0.xy) / length(d_src.xy * 0.5);
    float vg = 1 + d_lens1.w * rn * rn * (1 + rn * rn);
    cam *= vg; lb_cam *= vg; lc_cam *= vg;

    float3 lin = float3(dot(d_mat0.xyz, cam), dot(d_mat1.xyz, cam), dot(d_mat2.xyz, cam));
    float lb = lb_cam, lc = lc_cam; // lum_cam already uses the matrix' luminance row
    float3 d = tone(lin, lb * 0.5 + dot(lin, LUMA) * 0.5, lc);

    float2 opx = float2(dot(d_o0.xyz, float3(t, 1)), dot(d_o1.xyz, float3(t, 1)));
    // post-crop vignette
    if (d_fx0.x != 0) {
        float2 q = (opx / d_fx1.yz - 0.5) * 2;
        float2 sc = float2(lerp(1, d_fx1.y / d_fx1.z, d_fx0.z), 1); // roundness 0: follows the frame, 1: circle
        q *= sc;
        float r = length(q) / length(sc);
        float v = smoothstep(d_fx0.y, 1.0, r);
        d = d_fx0.x < 0 ? d * (1 + d_fx0.x * v * 0.85) : lerp(d, 1, d_fx0.x * v * 0.8);
    }
    // film grain, fixed to output pixels so it matches between preview and export
    if (d_fx0.w > 0) {
        float2 g = floor(opx / max(d_fx1.x, 1));
        float n = hash12(g) + hash12(g + 17.3) - 1;
        float Ld = saturate(dot(d, LUMA));
        d += n * d_fx0.w * 0.12 * (0.35 + Ld * (1 - Ld) * 2.6);
    }
    return float4(d, 1);
}

// Adjustment layer: the same tone operations on the composite below.
float4 adjust(float3 base_display) {
    float3 lin = srgb_dec(base_display);
    lin = float3(dot(d_mat0.xyz, lin), dot(d_mat1.xyz, lin), dot(d_mat2.xyz, lin));
    float L = max(dot(lin, LUMA), 1e-6);
    return float4(tone(lin, L, L), 1);
}

//@@ stamp
// ---------------------------------------------------------------------------------------------
// stamps: brush dabs and selection shapes, instanced quads in S space

cbuffer StampCB : register(b0) {
    float4 st_m0;      // T -> S row 0
    float4 st_m1;      // T -> S row 1
    float4 st_i0;      // S -> T row 0
    float4 st_i1;      // S -> T row 1
    float4 st_size;    // target size, 1/size
};

struct StampIn {
    float4 shape : TEXCOORD0;   // centre.xy, half size.xy (S px); gradient: from (full).xy, to (nothing).xy
    float4 prm : TEXCOORD1;     // angle (rad), kind (0 dab, 1 ellipse, 2 rect, 3 linear gradient), softness, invert
    float4 col : TEXCOORD2;     // value / colour / offset, w: strength
    float4 cshape : TEXCOORD3;  // clip shape centre, half size
    float4 cprm : TEXCOORD4;    // angle, kind (-1 none), feather, invert
};
struct StampVO {
    float4 pos : SV_Position;
    nointerpolation float4 shape : TEXCOORD0;
    nointerpolation float4 prm : TEXCOORD1;
    nointerpolation float4 col : TEXCOORD2;
    nointerpolation float4 cshape : TEXCOORD3;
    nointerpolation float4 cprm : TEXCOORD4;
};

StampVO vs_stamp(StampIn i, uint id : SV_VertexID) {
    StampVO o;
    float2 q = float2(id & 1, id >> 1) * 2 - 1;
    float2 clip_pos;
    if (i.prm.w > 0 || i.prm.y > 2.5) {
        clip_pos = q; // inverted shapes and linear gradients cover everything
    } else {
        float2 margin = i.prm.y > 0 ? i.prm.z * 0.5 : 0;
        // the soft edge of an ellipse is wider along its longer axis
        if (i.prm.y > 0.5 && i.prm.y < 1.5) margin *= i.shape.zw / max(min(i.shape.z, i.shape.w), 1e-3);
        float px = abs(st_m1.w); // S px per T px (anti-aliasing margin)
        float2 local = q * (i.shape.zw + margin + 2 * px);
        float ca = cos(i.prm.x), sa = sin(i.prm.x);
        float2 sp = i.shape.xy + float2(ca * local.x - sa * local.y, sa * local.x + ca * local.y);
        float2 tp = float2(dot(st_i0.xyz, float3(sp, 1)), dot(st_i1.xyz, float3(sp, 1)));
        clip_pos = tp * st_size.zw * float2(2, -2) + float2(-1, 1);
    }
    o.pos = float4(clip_pos, 0, 1);
    o.shape = i.shape; o.prm = i.prm; o.col = i.col; o.cshape = i.cshape; o.cprm = i.cprm;
    return o;
}

// Coverage of a shape at S position s (0..1). kind 0 = round dab with hardness, 1 ellipse, 2 rect, 3 linear gradient.
float coverage(float2 s, float4 shape, float angle, float kind, float soft, float aa) {
    if (kind > 2.5) {
        float2 g = shape.zw - shape.xy;
        return 1 - smoothstep(0, 1, dot(s - shape.xy, g) / max(dot(g, g), 1e-6));
    }
    float2 v = s - shape.xy;
    float ca = cos(angle), sa = sin(angle);
    float2 l = float2(ca * v.x + sa * v.y, -sa * v.x + ca * v.y);
    if (kind < 0.5) {
        float r = max(shape.z, 1e-3);
        float d = length(l) / r;
        float h = min(soft, 1 - aa / r);
        return 1 - smoothstep(h, 1, d);
    }
    float sdf;
    if (kind < 1.5) {
        float2 h = max(shape.zw, 1e-3);
        sdf = (length(l / h) - 1) * min(h.x, h.y);
    } else {
        float2 dd = abs(l) - shape.zw;
        sdf = length(max(dd, 0)) + min(max(dd.x, dd.y), 0);
    }
    float f = max(soft, aa);
    return 1 - smoothstep(-f * 0.5, f * 0.5, sdf);
}

float4 ps_stamp(StampVO i) : SV_Target {
    float2 s = float2(dot(st_m0.xyz, float3(i.pos.xy, 1)), dot(st_m1.xyz, float3(i.pos.xy, 1)));
    float aa = abs(st_m1.w);
    float a = coverage(s, i.shape, i.prm.x, i.prm.y, i.prm.z, aa);
    if (i.prm.w > 0) a = 1 - a;
    if (i.cprm.y >= 0) {
        float c = coverage(s, i.cshape, i.cprm.x, i.cprm.y, i.cprm.z, aa);
        a *= i.cprm.w > 0 ? 1 - c : c;
    }
    a *= i.col.w;
    if (a <= 0) discard;
    return float4(i.col.rgb * a, a);
}

//@@ layer
// ---------------------------------------------------------------------------------------------
// layers: blend a layer over the composite

cbuffer LayerCB : register(b1) {
    float4 ly_p;        // kind (0 T-space texture, 1 placed image, 2 adjustment, 3 text), blend mode, opacity, mask on
    float4 ly_img0;     // T -> image uv row 0
    float4 ly_img1;     // T -> image uv row 1
    float4 ly_misc;     // x: show the mask as a red overlay, y: mask inverted, z: text mip level
    float4 ly_col;      // text colour
};

Texture2D<float4> t_layer : register(t4);
Texture2D<float> t_mask : register(t5);

float3 set_lum(float3 c, float l) {
    float d = l - dot(c, LUMA);
    c += d;
    float L = dot(c, LUMA);
    float n = min(c.r, min(c.g, c.b)), x = max(c.r, max(c.g, c.b));
    if (n < 0) c = L + (c - L) * L / max(L - n, 1e-6);
    if (x > 1) c = L + (c - L) * (1 - L) / max(x - L, 1e-6);
    return c;
}
float sat_of(float3 c) { return max(c.r, max(c.g, c.b)) - min(c.r, min(c.g, c.b)); }
float3 set_sat(float3 c, float s) {
    float mx = max(c.r, max(c.g, c.b)), mn = min(c.r, min(c.g, c.b));
    return mx > mn ? (c - mn) * s / (mx - mn) : float3(0, 0, 0);
}
float soft_light1(float b, float s) {
    float d = b <= 0.25 ? ((16 * b - 12) * b + 4) * b : sqrt(b);
    return s <= 0.5 ? b - (1 - 2 * s) * b * (1 - b) : b + (2 * s - 1) * (d - b);
}

float3 blend(float3 b, float3 s, int mode) {
    float3 bc = saturate(b), sc = saturate(s);
    switch (mode) {
    case 1: return b * s;
    case 2: return 1 - (1 - bc) * (1 - sc);
    case 3: return lerp(2 * bc * sc, 1 - 2 * (1 - bc) * (1 - sc), step(0.5, bc));
    case 4: return float3(soft_light1(bc.r, sc.r), soft_light1(bc.g, sc.g), soft_light1(bc.b, sc.b));
    case 5: return lerp(2 * bc * sc, 1 - 2 * (1 - bc) * (1 - sc), step(0.5, sc));
    case 6: return min(b, s);
    case 7: return max(b, s);
    case 8: return min(1, bc / max(1 - sc, 1e-4));
    case 9: return 1 - min(1, (1 - bc) / max(sc, 1e-4));
    case 10: return abs(b - s);
    case 11: return b + s;
    case 12: return set_lum(set_sat(sc, sat_of(bc)), dot(bc, LUMA));
    case 13: return set_lum(set_sat(bc, sat_of(sc)), dot(bc, LUMA));
    case 14: return set_lum(sc, dot(bc, LUMA));
    case 15: return set_lum(bc, dot(sc, LUMA));
    default: return s;
    }
}

float4 ps_layer(VO i) : SV_Target {
    int2 t = int2(i.pos.xy);
    float3 b = t_base.Load(int3(t, 0)).rgb;
    float4 l;
    if (ly_p.x < 0.5) {
        l = t_layer.Load(int3(t, 0));
        l.rgb = l.a > 1e-5 ? l.rgb / l.a : 0;
    } else if (ly_p.x < 1.5) {
        float2 uv = float2(dot(ly_img0.xyz, float3(i.pos.xy, 1)), dot(ly_img1.xyz, float3(i.pos.xy, 1)));
        l = t_layer.SampleLevel(smp_lin, uv, 0);
        if (any(uv < 0) || any(uv > 1)) l = 0; // placed images have straight alpha
    } else if (ly_p.x > 2.5) {
        float2 uv = float2(dot(ly_img0.xyz, float3(i.pos.xy, 1)), dot(ly_img1.xyz, float3(i.pos.xy, 1)));
        l = float4(ly_col.rgb, all(uv >= 0) && all(uv <= 1) ? t_layer.SampleLevel(smp_lin, uv, ly_misc.z).r : 0);
    } else {
        l = adjust(b);
    }
    float m = ly_p.w > 0 ? t_mask.Load(int3(t, 0)) : 1;
    if (ly_misc.y > 0) m = 1 - m;
    if (ly_misc.x > 0) return float4(lerp(b, float3(1, 0.15, 0.15), (1 - m) * 0.55), 1);
    float a = saturate(l.a * ly_p.z * m);
    return float4(lerp(b, blend(b, l.rgb, (int)ly_p.y), a), 1);
}

//@@ output
// ---------------------------------------------------------------------------------------------
// output: composite -> screen (before/after split, clipping warnings) or export (dither)

cbuffer OutCB : register(b0) {
    float4 out_p;   // x: split position in T px (<0 off), y: clipping warnings, z: export dither, w: 16-bit export
};
Texture2D<float4> t_after : register(t0);
Texture2D<float4> t_before : register(t1);

float4 ps_output(VO i) : SV_Target {
    int2 t = int2(i.pos.xy);
    float3 c = (out_p.x >= 0 && i.pos.x < out_p.x) ? t_before.Load(int3(t, 0)).rgb : t_after.Load(int3(t, 0)).rgb;
    if (out_p.y > 0) {
        if (max(c.r, max(c.g, c.b)) >= 0.999) c = float3(1, 0.12, 0.12);
        else if (max(c.r, max(c.g, c.b)) <= 0.002) c = float3(0.15, 0.4, 1);
    }
    if (out_p.z > 0) {
        // triangular dither for 8-bit export (no banding in skies)
        float n = hash12(i.pos.xy) + hash12(i.pos.xy + 31.7) - 1;
        c += n / 255.0;
    }
    return float4(saturate(c), 1);
}
