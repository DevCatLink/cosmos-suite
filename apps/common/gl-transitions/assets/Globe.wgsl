// Globe — WGSL, generated from https://github.com/gl-transitions/gl-transitions/blob/master/transitions/Globe.glsl
// Author: gre
// License: MIT
// Description: The outgoing image curls round into a shaded globe like a world map over a soft blurred backdrop; the globe spins half a turn to bring the incoming image round from its far side, which then unrolls flat to fill the frame
// Bindings and uniform layout: see the gl-transitions package README

struct Uniforms {
    progress: f32,
    ratio: f32,
    size: f32,
    shading: f32,
}

@group(0) @binding(2) 
var _from: texture_2d<f32>;
@group(0) @binding(1) 
var _sampler: sampler;
@group(0) @binding(3) 
var _to: texture_2d<f32>;
@group(0) @binding(0) 
var<uniform> uniforms: Uniforms;
var<private> _fragColor: vec4<f32>;
var<private> _uv_1: vec2<f32>;

fn getFromColor(uv: ptr<function, vec2<f32>>) -> vec4<f32> {
    let _e69 = (*uv)[0u];
    let _e71 = (*uv)[1u];
    let _e74 = textureSampleLevel(_from, _sampler, vec2<f32>(_e69, (1f - _e71)), 0f);
    return _e74;
}

fn getToColor(uv_1: ptr<function, vec2<f32>>) -> vec4<f32> {
    let _e69 = (*uv_1)[0u];
    let _e71 = (*uv_1)[1u];
    let _e74 = textureSampleLevel(_to, _sampler, vec2<f32>(_e69, (1f - _e71)), 0f);
    return _e74;
}

fn mirror(v: ptr<function, vec2<f32>>) -> vec2<f32> {
    let _e68 = (*v);
    let _e69 = vec2(2f);
    return (vec2(1f) - abs((vec2(1f) - (_e68 - (floor((_e68 / _e69)) * _e69)))));
}

fn backdrop(uv_2: ptr<function, vec2<f32>>, w: ptr<function, f32>, s: ptr<function, f32>) -> vec4<f32> {
    var q: vec2<f32>;
    var c: vec4<f32>;
    var g: vec2<f32>;
    var turn: mat2x2<f32>;
    var i: i32;
    var o: vec2<f32>;
    var x: vec4<f32>;
    var param: vec2<f32>;
    var param_1: vec2<f32>;
    var param_2: vec2<f32>;
    var param_3: vec2<f32>;

    let _e81 = (*uv_2);
    let _e84 = (*w);
    q = (vec2(0.5f) + ((_e81 - vec2(0.5f)) * (1f - (0.1f * _e84))));
    c = vec4<f32>(0f, 0f, 0f, 0f);
    g = vec2<f32>(1f, 0f);
    turn = mat2x2<f32>(vec2<f32>(-0.7373689f, 0.6754903f), vec2<f32>(-0.6754903f, -0.7373689f));
    i = 0i;
    loop {
        let _e90 = i;
        if (_e90 < 24i) {
            let _e92 = (*w);
            let _e94 = i;
            let _e100 = g;
            let _e103 = uniforms.ratio;
            o = ((_e100 * ((0.04f * _e92) * sqrt(((f32(_e94) + 0.5f) / 24f)))) * vec2<f32>((1f / _e103), 1f));
            let _e107 = q;
            let _e108 = o;
            param = (_e107 + _e108);
            let _e110 = mirror((&param));
            param_1 = _e110;
            let _e111 = getFromColor((&param_1));
            let _e112 = q;
            let _e113 = o;
            param_2 = (_e112 + _e113);
            let _e115 = mirror((&param_2));
            param_3 = _e115;
            let _e116 = getToColor((&param_3));
            let _e117 = (*s);
            x = mix(_e111, _e116, vec4(_e117));
            let _e120 = x;
            let _e123 = x[3u];
            let _e124 = (_e120.xyz * _e123);
            let _e126 = x[3u];
            let _e131 = c;
            c = (_e131 + vec4<f32>(_e124.x, _e124.y, _e124.z, _e126));
            let _e133 = turn;
            let _e134 = g;
            g = (_e133 * _e134);
            continue;
        } else {
            break;
        }
        continuing {
            let _e136 = i;
            i = (_e136 + 1i);
        }
    }
    let _e138 = c;
    let _e141 = c[3u];
    let _e145 = (*w);
    let _e148 = ((_e138.xyz / vec3(max(_e141, 0.000001f))) * (1f - (0.4f * _e145)));
    let _e150 = c[3u];
    return vec4<f32>(_e148.x, _e148.y, _e148.z, (_e150 / 24f));
}

fn lat(s_1: ptr<function, f32>) -> f32 {
    var s2_: f32;
    var local: f32;

    let _e70 = (*s_1);
    let _e71 = (*s_1);
    s2_ = (_e70 * _e71);
    let _e73 = (*s_1);
    if (abs(_e73) < 0.25f) {
        let _e76 = (*s_1);
        let _e77 = s2_;
        let _e78 = s2_;
        let _e79 = s2_;
        local = (_e76 * (1f + (_e77 * (0.16666667f + (_e78 * (0.075f + (_e79 * 0.0446429f)))))));
    } else {
        let _e87 = (*s_1);
        local = asin(clamp(_e87, -1f, 1f));
    }
    let _e90 = local;
    return _e90;
}

fn arc(y: ptr<function, f32>, x_1: ptr<function, f32>) -> f32 {
    var q_1: f32;
    var q2_: f32;
    var local_1: f32;

    let _e72 = (*y);
    let _e73 = (*x_1);
    q_1 = (_e72 / max(_e73, 0.0000001f));
    let _e76 = q_1;
    let _e77 = q_1;
    q2_ = (_e76 * _e77);
    let _e79 = q_1;
    if (abs(_e79) < 0.25f) {
        let _e82 = q_1;
        let _e83 = q2_;
        let _e84 = q2_;
        let _e85 = q2_;
        local_1 = (_e82 * (1f - (_e83 * (0.33333334f - (_e84 * (0.2f - (_e85 / 7f)))))));
    } else {
        let _e93 = (*y);
        let _e94 = (*x_1);
        local_1 = atan2(_e93, max(_e94, 0.0000001f));
    }
    let _e97 = local_1;
    return _e97;
}

fn transition(uv_3: ptr<function, vec2<f32>>) -> vec4<f32> {
    var p: f32;
    var w_1: f32;
    var spin: f32;
    var r1_: f32;
    var wc: f32;
    var R: f32;
    var ax: f32;
    var a: f32;
    var closed: f32;
    var L: f32;
    var ay: f32;
    var sc: vec2<f32>;
    var d: vec3<f32>;
    var b: f32;
    var cc: f32;
    var disc: f32;
    var t: f32;
    var h: vec3<f32>;
    var n: vec3<f32>;
    var cs: f32;
    var sn: f32;
    var m: vec3<f32>;
    var back: bool;
    var lon: f32;
    var local_2: f32;
    var param_4: f32;
    var param_5: f32;
    var param_6: f32;
    var param_7: f32;
    var tuv: vec2<f32>;
    var param_8: f32;
    var rs: f32;
    var ds: f32;
    var aa: f32;
    var e: vec2<f32>;
    var cov: f32;
    var bg: vec4<f32>;
    var local_3: vec4<f32>;
    var param_9: vec2<f32>;
    var param_10: f32;
    var param_11: f32;
    var shadow: f32;
    var col: vec4<f32>;
    var local_4: vec4<f32>;
    var param_12: vec2<f32>;
    var param_13: vec2<f32>;
    var diff: f32;
    var k: f32;
    var seam: f32;
    var spec: f32;
    var o_1: vec4<f32>;

    let _e120 = uniforms.progress;
    p = _e120;
    let _e121 = p;
    let _e123 = p;
    w_1 = min(smoothstep(0f, 0.48f, _e121), (1f - smoothstep(0.52f, 1f, _e123)));
    let _e127 = p;
    spin = smoothstep(0.2f, 0.8f, _e127);
    let _e130 = uniforms.size;
    let _e132 = uniforms.ratio;
    r1_ = (_e130 * min(_e132, 1f));
    let _e135 = w_1;
    wc = max(_e135, 0.0001f);
    let _e137 = r1_;
    let _e138 = wc;
    R = (_e137 / _e138);
    let _e141 = uniforms.ratio;
    let _e142 = r1_;
    let _e145 = w_1;
    ax = mix(1f, (_e141 / (3.1415927f * _e142)), _e145);
    let _e147 = spin;
    a = (3.1415927f * _e147);
    let _e149 = a;
    let _e150 = a;
    closed = smoothstep(0f, 0.6f, min(_e149, (3.1415927f - _e150)));
    let _e155 = uniforms.ratio;
    let _e157 = wc;
    let _e159 = r1_;
    let _e160 = ax;
    let _e163 = closed;
    L = mix((((0.5f * _e155) * _e157) / (_e159 * _e160)), 1.5707964f, _e163);
    let _e165 = r1_;
    let _e168 = w_1;
    ay = mix(1f, (1f / (3.1415927f * _e165)), _e168);
    let _e170 = (*uv_3);
    let _e174 = uniforms.ratio;
    sc = ((_e170 - vec2(0.5f)) * vec2<f32>(_e174, 1f));
    let _e177 = sc;
    d = normalize(vec3<f32>(_e177.x, _e177.y, 2f));
    let _e182 = R;
    let _e186 = d[2u];
    b = (-((2f + _e182)) * _e186);
    let _e188 = R;
    cc = (4f + (4f * _e188));
    let _e191 = b;
    let _e192 = b;
    let _e194 = cc;
    disc = max(((_e191 * _e192) - _e194), 0f);
    let _e197 = cc;
    let _e198 = b;
    let _e200 = disc;
    t = (_e197 / (-(_e198) + sqrt(_e200)));
    let _e204 = d;
    let _e205 = t;
    h = (_e204 * _e205);
    let _e207 = h;
    let _e208 = _e207.xy;
    let _e210 = h[2u];
    let _e212 = R;
    let _e217 = R;
    n = (vec3<f32>(_e208.x, _e208.y, ((_e210 - 2f) - _e212)) / vec3(_e217));
    let _e220 = a;
    cs = cos(_e220);
    let _e222 = a;
    sn = sin(_e222);
    let _e224 = cs;
    let _e226 = n[0u];
    let _e228 = sn;
    let _e230 = n[2u];
    let _e234 = n[1u];
    let _e235 = sn;
    let _e238 = n[0u];
    let _e240 = cs;
    let _e242 = n[2u];
    m = vec3<f32>(((_e224 * _e226) + (_e228 * _e230)), _e234, ((-(_e235) * _e238) + (_e240 * _e242)));
    let _e247 = m[2u];
    back = (_e247 > 0f);
    let _e249 = back;
    if _e249 {
        let _e251 = m[0u];
        param_4 = _e251;
        let _e253 = m[2u];
        param_5 = _e253;
        let _e254 = arc((&param_4), (&param_5));
        local_2 = -(_e254);
    } else {
        let _e257 = m[2u];
        let _e260 = m[0u];
        param_6 = _e260;
        param_7 = -(_e257);
        let _e261 = arc((&param_6), (&param_7));
        local_2 = _e261;
    }
    let _e262 = local_2;
    lon = _e262;
    let _e263 = lon;
    let _e265 = L;
    let _e267 = R;
    let _e269 = m[1u];
    param_8 = _e269;
    let _e270 = lat((&param_8));
    let _e272 = ay;
    tuv = (vec2<f32>(((0.5f * _e263) / _e265), ((_e267 * _e270) * _e272)) + vec2(0.5f));
    let _e277 = R;
    let _e279 = cc;
    rs = ((2f * _e277) / sqrt(_e279));
    let _e282 = sc;
    ds = length(_e282);
    let _e284 = w_1;
    aa = ((0.003f * min(1f, (20f * _e284))) + 0.000001f);
    let _e289 = tuv;
    let _e290 = tuv;
    let _e295 = uniforms.ratio;
    let _e298 = closed;
    let _e299 = aa;
    e = ((min(_e289, (vec2(1f) - _e290)) * vec2<f32>(_e295, 1f)) + vec2<f32>((_e298 * _e299), 0f));
    let _e304 = e[0u];
    let _e306 = e[1u];
    let _e308 = aa;
    let _e312 = rs;
    let _e313 = ds;
    let _e315 = aa;
    cov = (clamp((0.5f + (min(_e304, _e306) / _e308)), 0f, 1f) * clamp((0.5f + ((_e312 - _e313) / _e315)), 0f, 1f));
    let _e320 = cov;
    if (_e320 < 1f) {
        let _e322 = (*uv_3);
        param_9 = _e322;
        let _e323 = w_1;
        param_10 = _e323;
        let _e324 = spin;
        param_11 = _e324;
        let _e325 = backdrop((&param_9), (&param_10), (&param_11));
        local_3 = _e325;
    } else {
        local_3 = vec4<f32>(0f, 0f, 0f, 0f);
    }
    let _e326 = local_3;
    bg = _e326;
    let _e327 = rs;
    let _e329 = rs;
    let _e331 = sc;
    let _e332 = rs;
    shadow = (1f - smoothstep((0.85f * _e327), (1.3f * _e329), length((_e331 - (vec2<f32>(0.03f, -0.05f) * _e332)))));
    let _e338 = w_1;
    let _e340 = shadow;
    let _e343 = bg;
    let _e345 = (_e343.xyz * (1f - ((0.45f * _e338) * _e340)));
    bg[0u] = _e345.x;
    bg[1u] = _e345.y;
    bg[2u] = _e345.z;
    let _e352 = back;
    if _e352 {
        let _e353 = tuv;
        param_12 = clamp(_e353, vec2(0f), vec2(1f));
        let _e357 = getToColor((&param_12));
        local_4 = _e357;
    } else {
        let _e358 = tuv;
        param_13 = clamp(_e358, vec2(0f), vec2(1f));
        let _e362 = getFromColor((&param_13));
        local_4 = _e362;
    }
    let _e363 = local_4;
    col = _e363;
    let _e364 = n;
    diff = (max(dot(_e364, vec3<f32>(-0.4499775f, 0.499975f, -0.739963f)), 0f) / 0.739963f);
    let _e369 = uniforms.shading;
    let _e370 = w_1;
    k = (_e369 * _e370);
    let _e372 = k;
    let _e375 = m[2u];
    seam = (1f - ((0.6f * _e372) * (1f - smoothstep(0f, 0.03f, abs(_e375)))));
    let _e381 = n;
    let _e383 = d;
    spec = pow(max(dot(reflect(vec3<f32>(0.4499775f, -0.499975f, 0.739963f), _e381), -(_e383)), 0f), 30f);
    let _e388 = col;
    let _e390 = diff;
    let _e393 = k;
    let _e396 = seam;
    let _e398 = k;
    let _e400 = spec;
    let _e403 = (((_e388.xyz * mix(1f, (0.2f + (0.85f * _e390)), _e393)) * _e396) + vec3(((0.3f * _e398) * _e400)));
    col[0u] = _e403.x;
    col[1u] = _e403.y;
    col[2u] = _e403.z;
    let _e410 = bg;
    let _e413 = bg[3u];
    let _e414 = (_e410.xyz * _e413);
    let _e416 = bg[3u];
    let _e421 = col;
    let _e424 = col[3u];
    let _e425 = (_e421.xyz * _e424);
    let _e427 = col[3u];
    let _e432 = cov;
    o_1 = mix(vec4<f32>(_e414.x, _e414.y, _e414.z, _e416), vec4<f32>(_e425.x, _e425.y, _e425.z, _e427), vec4(_e432));
    let _e435 = o_1;
    let _e438 = o_1[3u];
    let _e441 = (_e435.xyz / vec3(max(_e438, 0.000001f)));
    let _e443 = o_1[3u];
    return vec4<f32>(_e441.x, _e441.y, _e441.z, _e443);
}

fn main_1() {
    var param_14: vec2<f32>;

    let _e68 = _uv_1;
    param_14 = _e68;
    let _e69 = transition((&param_14));
    _fragColor = _e69;
    return;
}

@fragment 
fn main(@location(0) _uv: vec2<f32>) -> @location(0) vec4<f32> {
    _uv_1 = _uv;
    main_1();
    let _e3 = _fragColor;
    return _e3;
}
