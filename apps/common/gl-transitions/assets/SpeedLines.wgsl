// SpeedLines — WGSL, generated from https://github.com/gl-transitions/gl-transitions/blob/master/transitions/SpeedLines.glsl
// Author: gre
// License: MIT
// Description: Comic-style speed lines shoot in from the edges of the frame toward a focus point as the outgoing image punches in; at the peak it cuts to the incoming image, which settles back as the lines retract to the edges
// Bindings and uniform layout: see the gl-transitions package README

struct Uniforms {
    progress: f32,
    ratio: f32,
    center: vec2<f32>,
    lineColor: vec4<f32>,
    density: f32,
    focus: f32,
    zoom: f32,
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

fn reachOf(h: ptr<function, f32>) -> f32 {
    var d: f32;
    var a: f32;
    var b: f32;

    let _e49 = (*h);
    d = (0.05f * _e49);
    let _e52 = uniforms.progress;
    let _e53 = d;
    a = (1f - clamp(((_e52 - _e53) / 0.4f), 0f, 1f));
    let _e59 = uniforms.progress;
    let _e61 = d;
    b = clamp((((_e59 - 0.5f) - _e61) / 0.4f), 0f, 1f);
    let _e65 = a;
    let _e66 = a;
    let _e68 = a;
    let _e71 = b;
    let _e72 = b;
    let _e74 = b;
    return ((1f - ((_e65 * _e66) * _e68)) * (1f - ((_e71 * _e72) * _e74)));
}

fn hash12(p: ptr<function, vec2<f32>>) -> f32 {
    var p3_: vec3<f32>;

    let _e47 = (*p);
    p3_ = fract((_e47.xyx * 0.1031f));
    let _e51 = p3_;
    let _e52 = p3_;
    let _e57 = p3_;
    p3_ = (_e57 + vec3(dot(_e51, (_e52.yzx + vec3(33.33f)))));
    let _e61 = p3_[0u];
    let _e63 = p3_[1u];
    let _e66 = p3_[2u];
    return fract(((_e61 + _e63) * _e66));
}

fn layer(a_1: ptr<function, f32>, e: ptr<function, f32>, r: ptr<function, f32>, n: ptr<function, f32>, seed: ptr<function, f32>, E: ptr<function, f32>) -> f32 {
    var cell: f32;
    var h1_: f32;
    var param: vec2<f32>;
    var h2_: f32;
    var param_1: vec2<f32>;
    var h3_: f32;
    var param_2: vec2<f32>;
    var on: f32;
    var h4_: f32;
    var param_3: vec2<f32>;
    var len: f32;
    var tipPeak: f32;
    var tip: f32;
    var param_4: f32;
    var t: f32;
    var cellWidth: f32;
    var offset: f32;
    var width: f32;
    var across: f32;

    let _e70 = (*a_1);
    let _e71 = (*n);
    let _e73 = floor((_e70 * _e71));
    let _e74 = (*n);
    cell = (_e73 - (floor((_e73 / _e74)) * _e74));
    let _e79 = cell;
    let _e80 = (*seed);
    param = vec2<f32>(_e79, _e80);
    let _e82 = hash12((&param));
    h1_ = _e82;
    let _e83 = cell;
    let _e84 = (*seed);
    param_1 = vec2<f32>(_e83, (_e84 + 7f));
    let _e87 = hash12((&param_1));
    h2_ = _e87;
    let _e88 = cell;
    let _e89 = (*seed);
    param_2 = vec2<f32>(_e88, (_e89 + 13f));
    let _e92 = hash12((&param_2));
    h3_ = _e92;
    let _e93 = h1_;
    on = step(0.22f, _e93);
    let _e95 = cell;
    let _e96 = (*seed);
    let _e99 = uniforms.progress;
    param_3 = vec2<f32>(_e95, ((_e96 + 50f) + floor((_e99 * 12f))));
    let _e104 = hash12((&param_3));
    h4_ = _e104;
    let _e105 = h2_;
    let _e107 = h2_;
    let _e110 = h4_;
    len = ((1f - ((0.85f * _e105) * _e107)) - (0.15f * _e110));
    let _e113 = (*E);
    let _e115 = uniforms.focus;
    let _e117 = len;
    tipPeak = (_e113 * (1f - ((1f - _e115) * (0.55f + (0.45f * _e117)))));
    let _e123 = (*E);
    let _e125 = tipPeak;
    let _e126 = h3_;
    param_4 = _e126;
    let _e127 = reachOf((&param_4));
    tip = mix((_e123 + 0.05f), _e125, _e127);
    let _e129 = (*e);
    let _e130 = tip;
    let _e132 = (*E);
    let _e133 = h2_;
    t = clamp(((_e129 - _e130) / max((_e132 * (0.2f + (0.5f * _e133))), 0.0001f)), 0f, 1f);
    let _e140 = (*r);
    let _e142 = (*n);
    cellWidth = ((6.2831855f * _e140) / _e142);
    let _e144 = h3_;
    offset = (0.3f + (0.4f * _e144));
    let _e147 = cellWidth;
    let _e148 = h1_;
    let _e152 = t;
    let _e155 = offset;
    let _e159 = cellWidth;
    width = min(((_e147 * (0.06f + (0.22f * _e148))) * sqrt(_e152)), (((0.5f - abs((_e155 - 0.5f))) * _e159) - 0.0012f));
    let _e163 = (*a_1);
    let _e164 = (*n);
    let _e167 = offset;
    let _e170 = cellWidth;
    across = (abs((fract((_e163 * _e164)) - _e167)) * _e170);
    let _e172 = on;
    let _e173 = width;
    let _e175 = width;
    let _e177 = across;
    let _e181 = tip;
    let _e182 = (*e);
    return ((_e172 * (1f - smoothstep((_e173 - 0.0012f), (_e175 + 0.0012f), _e177))) * step(_e181, _e182));
}

fn getToColor(uv: ptr<function, vec2<f32>>) -> vec4<f32> {
    let _e47 = (*uv)[0u];
    let _e49 = (*uv)[1u];
    let _e52 = textureSampleLevel(_to, _sampler, vec2<f32>(_e47, (1f - _e49)), 0f);
    return _e52;
}

fn getFromColor(uv_1: ptr<function, vec2<f32>>) -> vec4<f32> {
    let _e47 = (*uv_1)[0u];
    let _e49 = (*uv_1)[1u];
    let _e52 = textureSampleLevel(_from, _sampler, vec2<f32>(_e47, (1f - _e49)), 0f);
    return _e52;
}

fn transition(uv_2: ptr<function, vec2<f32>>) -> vec4<f32> {
    var p_1: f32;
    var asp: vec2<f32>;
    var d_1: vec2<f32>;
    var r_1: f32;
    var a_2: f32;
    var e_1: f32;
    var w: vec2<f32>;
    var room: vec2<f32>;
    var local: f32;
    var local_1: f32;
    var exits: vec2<f32>;
    var E_1: f32;
    var k: f32;
    var local_2: f32;
    var s: f32;
    var q: vec2<f32>;
    var c: vec4<f32>;
    var local_3: vec4<f32>;
    var param_5: vec2<f32>;
    var param_6: vec2<f32>;
    var n_1: f32;
    var l: f32;
    var param_7: f32;
    var param_8: f32;
    var param_9: f32;
    var param_10: f32;
    var param_11: f32;
    var param_12: f32;
    var param_13: f32;
    var param_14: f32;
    var param_15: f32;
    var param_16: f32;
    var param_17: f32;
    var param_18: f32;
    var pc: vec4<f32>;
    var local_4: vec4<f32>;

    let _e83 = uniforms.progress;
    p_1 = _e83;
    let _e85 = uniforms.ratio;
    asp = vec2<f32>(_e85, 1f);
    let _e87 = (*uv_2);
    let _e89 = uniforms.center;
    let _e91 = asp;
    d_1 = ((_e87 - _e89) * _e91);
    let _e93 = d_1;
    r_1 = length(_e93);
    let _e96 = d_1[1u];
    let _e98 = d_1[0u];
    a_2 = ((atan2(_e96, (_e98 + 0.000001f)) / 6.2831855f) + 0.5f);
    let _e103 = (*uv_2);
    let _e105 = uniforms.center;
    e_1 = length(((_e103 - _e105) * 2f));
    let _e109 = (*uv_2);
    let _e111 = uniforms.center;
    w = (_e109 - _e111);
    let _e114 = w[0u];
    if (_e114 > 0f) {
        let _e118 = uniforms.center[0u];
        local = (1f - _e118);
    } else {
        let _e122 = uniforms.center[0u];
        local = _e122;
    }
    let _e123 = local;
    let _e125 = w[1u];
    if (_e125 > 0f) {
        let _e129 = uniforms.center[1u];
        local_1 = (1f - _e129);
    } else {
        let _e133 = uniforms.center[1u];
        local_1 = _e133;
    }
    let _e134 = local_1;
    room = vec2<f32>(_e123, _e134);
    let _e136 = room;
    let _e137 = w;
    exits = (_e136 / max(abs(_e137), vec2<f32>(0.000001f, 0.000001f)));
    let _e141 = e_1;
    let _e143 = exits[0u];
    let _e145 = exits[1u];
    E_1 = (_e141 * min(_e143, _e145));
    let _e148 = p_1;
    if (_e148 < 0.5f) {
        let _e150 = p_1;
        local_2 = smoothstep(0f, 0.5f, _e150);
    } else {
        let _e152 = p_1;
        local_2 = (1f - smoothstep(0.5f, 1f, _e152));
    }
    let _e155 = local_2;
    k = _e155;
    let _e157 = uniforms.zoom;
    let _e158 = k;
    let _e160 = k;
    s = (1f - ((_e157 * _e158) * _e160));
    let _e164 = uniforms.center;
    let _e165 = (*uv_2);
    let _e167 = uniforms.center;
    let _e169 = s;
    q = (_e164 + ((_e165 - _e167) * _e169));
    let _e172 = p_1;
    if (_e172 < 0.5f) {
        let _e174 = q;
        param_5 = _e174;
        let _e175 = getFromColor((&param_5));
        local_3 = _e175;
    } else {
        let _e176 = q;
        param_6 = _e176;
        let _e177 = getToColor((&param_6));
        local_3 = _e177;
    }
    let _e178 = local_3;
    c = _e178;
    let _e180 = uniforms.density;
    n_1 = max(floor(_e180), 2f);
    let _e183 = a_2;
    param_7 = _e183;
    let _e184 = e_1;
    param_8 = _e184;
    let _e185 = r_1;
    param_9 = _e185;
    let _e186 = n_1;
    param_10 = _e186;
    param_11 = 1f;
    let _e187 = E_1;
    param_12 = _e187;
    let _e188 = layer((&param_7), (&param_8), (&param_9), (&param_10), (&param_11), (&param_12));
    l = _e188;
    let _e189 = l;
    let _e190 = a_2;
    let _e191 = n_1;
    param_13 = fract((_e190 + (0.5f / _e191)));
    let _e195 = e_1;
    param_14 = _e195;
    let _e196 = r_1;
    param_15 = _e196;
    let _e197 = n_1;
    param_16 = _e197;
    param_17 = 31f;
    let _e198 = E_1;
    param_18 = _e198;
    let _e199 = layer((&param_13), (&param_14), (&param_15), (&param_16), (&param_17), (&param_18));
    l = max(_e189, _e199);
    let _e203 = uniforms.lineColor[3u];
    let _e204 = l;
    l = (_e204 * _e203);
    let _e206 = c;
    let _e209 = c[3u];
    let _e210 = (_e206.xyz * _e209);
    let _e212 = c[3u];
    pc = vec4<f32>(_e210.x, _e210.y, _e210.z, _e212);
    let _e217 = pc;
    let _e218 = l;
    let _e222 = uniforms.lineColor;
    let _e223 = _e222.xyz;
    let _e228 = l;
    pc = ((_e217 * (1f - _e218)) + (vec4<f32>(_e223.x, _e223.y, _e223.z, 1f) * _e228));
    let _e232 = pc[3u];
    if (_e232 > 0f) {
        let _e234 = pc;
        let _e237 = pc[3u];
        let _e239 = (_e234.xyz / vec3(_e237));
        let _e241 = pc[3u];
        local_4 = vec4<f32>(_e239.x, _e239.y, _e239.z, _e241);
    } else {
        local_4 = vec4<f32>(0f, 0f, 0f, 0f);
    }
    let _e246 = local_4;
    return _e246;
}

fn main_1() {
    var param_19: vec2<f32>;

    let _e46 = _uv_1;
    param_19 = _e46;
    let _e47 = transition((&param_19));
    _fragColor = _e47;
    return;
}

@fragment 
fn main(@location(0) _uv: vec2<f32>) -> @location(0) vec4<f32> {
    _uv_1 = _uv;
    main_1();
    let _e3 = _fragColor;
    return _e3;
}
