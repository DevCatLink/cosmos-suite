// WaterDrop — WGSL, generated from https://github.com/gl-transitions/gl-transitions/blob/master/transitions/WaterDrop.glsl
// Author: Paweł Płóciennik
// License: MIT
// Description: A drop falls into the image like into still water: round ripples spread out from where it hits, bending the image with glints on their slopes, the incoming image shows up inside the leading ripple, and the water calms down
// Bindings and uniform layout: see the gl-transitions package README

struct Uniforms {
    progress: f32,
    ratio: f32,
    amplitude: f32,
    speed: f32,
    center: vec2<f32>,
    refraction: f32,
    highlight: f32,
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

fn getToColor(uv: ptr<function, vec2<f32>>) -> vec4<f32> {
    let _e40 = (*uv)[0u];
    let _e42 = (*uv)[1u];
    let _e45 = textureSampleLevel(_to, _sampler, vec2<f32>(_e40, (1f - _e42)), 0f);
    return _e45;
}

fn getFromColor(uv_1: ptr<function, vec2<f32>>) -> vec4<f32> {
    let _e40 = (*uv_1)[0u];
    let _e42 = (*uv_1)[1u];
    let _e45 = textureSampleLevel(_from, _sampler, vec2<f32>(_e40, (1f - _e42)), 0f);
    return _e45;
}

fn mirror(v: ptr<function, vec2<f32>>) -> vec2<f32> {
    let _e39 = (*v);
    let _e40 = vec2(2f);
    return (vec2(1f) - abs((vec2(1f) - (_e39 - (floor((_e39 / _e40)) * _e40)))));
}

fn wave(s: ptr<function, f32>, k: ptr<function, f32>, lambda: ptr<function, f32>, t: ptr<function, f32>) -> f32 {
    var env: f32;

    let _e43 = (*lambda);
    let _e45 = (*lambda);
    let _e47 = (*s);
    let _e49 = (*s);
    let _e51 = (*lambda);
    env = (smoothstep((-0.3f * _e43), (0.6f * _e45), _e47) * exp((-(_e49) / (3.5f * _e51))));
    let _e56 = env;
    let _e57 = (*k);
    let _e58 = (*s);
    let _e61 = uniforms.speed;
    let _e62 = (*t);
    return (_e56 * sin(((_e57 * _e58) + (_e61 * _e62))));
}

fn transition(uv_2: ptr<function, vec2<f32>>) -> vec4<f32> {
    var k_1: f32;
    var lambda_1: f32;
    var q: vec2<f32>;
    var r: f32;
    var dir: vec2<f32>;
    var local: vec2<f32>;
    var far: vec2<f32>;
    var R: f32;
    var edge: f32;
    var soft: f32;
    var t_1: f32;
    var e: f32;
    var front: f32;
    var s_1: f32;
    var calm: f32;
    var d: f32;
    var r0_: f32;
    var slope: f32;
    var param: f32;
    var param_1: f32;
    var param_2: f32;
    var param_3: f32;
    var param_4: f32;
    var param_5: f32;
    var param_6: f32;
    var param_7: f32;
    var offset: vec2<f32>;
    var ca: vec4<f32>;
    var param_8: vec2<f32>;
    var param_9: vec2<f32>;
    var cb: vec4<f32>;
    var param_10: vec2<f32>;
    var param_11: vec2<f32>;
    var m: f32;
    var c: vec4<f32>;
    var h: f32;
    var param_12: f32;
    var param_13: f32;
    var param_14: f32;
    var param_15: f32;
    var lit: f32;
    var glint: f32;
    var local_1: vec4<f32>;

    let _e83 = uniforms.amplitude;
    k_1 = (2f * max(_e83, 1f));
    let _e86 = k_1;
    lambda_1 = (6.2831855f / _e86);
    let _e88 = (*uv_2);
    let _e90 = uniforms.center;
    let _e93 = uniforms.ratio;
    q = ((_e88 - _e90) * vec2<f32>(_e93, 1f));
    let _e96 = q;
    r = length(_e96);
    let _e98 = r;
    if (_e98 > 0f) {
        let _e100 = q;
        let _e101 = r;
        local = (_e100 / vec2(_e101));
    } else {
        local = vec2<f32>(0f, 0f);
    }
    let _e104 = local;
    dir = _e104;
    let _e106 = uniforms.center;
    let _e108 = uniforms.center;
    let _e113 = uniforms.ratio;
    far = (max(_e106, (vec2(1f) - _e108)) * vec2<f32>(_e113, 1f));
    let _e116 = far;
    R = length(_e116);
    let _e118 = lambda_1;
    edge = (0.35f * _e118);
    let _e120 = lambda_1;
    soft = (0.1f * _e120);
    let _e123 = uniforms.progress;
    t_1 = _e123;
    let _e124 = t_1;
    let _e125 = t_1;
    let _e127 = t_1;
    e = mix(_e124, (1f - ((1f - _e125) * (1f - _e127))), 0.4f);
    let _e132 = lambda_1;
    let _e134 = R;
    let _e135 = edge;
    let _e137 = soft;
    let _e140 = e;
    front = mix((-0.3f * _e132), (((_e134 + _e135) + _e137) + 0.01f), _e140);
    let _e142 = front;
    let _e143 = r;
    s_1 = (_e142 - _e143);
    let _e145 = t_1;
    calm = (1f - smoothstep(0.55f, 1f, _e145));
    let _e148 = calm;
    let _e149 = calm;
    calm = (_e149 * _e148);
    let _e151 = lambda_1;
    d = (0.02f * _e151);
    let _e153 = r;
    let _e154 = d;
    r0_ = max((_e153 - _e154), 0f);
    let _e157 = calm;
    let _e158 = front;
    let _e159 = r;
    let _e161 = d;
    param = ((_e158 - _e159) - _e161);
    let _e163 = k_1;
    param_1 = _e163;
    let _e164 = lambda_1;
    param_2 = _e164;
    let _e165 = t_1;
    param_3 = _e165;
    let _e166 = wave((&param), (&param_1), (&param_2), (&param_3));
    let _e167 = front;
    let _e168 = r0_;
    param_4 = (_e167 - _e168);
    let _e170 = k_1;
    param_5 = _e170;
    let _e171 = lambda_1;
    param_6 = _e171;
    let _e172 = t_1;
    param_7 = _e172;
    let _e173 = wave((&param_4), (&param_5), (&param_6), (&param_7));
    let _e176 = r;
    let _e177 = d;
    let _e179 = r0_;
    let _e181 = k_1;
    slope = ((_e157 * (_e166 - _e173)) / (((_e176 + _e177) - _e179) * _e181));
    let _e184 = dir;
    let _e185 = slope;
    let _e188 = uniforms.refraction;
    let _e191 = uniforms.ratio;
    offset = (((_e184 * _e185) * _e188) / vec2<f32>(_e191, 1f));
    let _e194 = (*uv_2);
    let _e195 = offset;
    param_8 = (_e194 - _e195);
    let _e197 = mirror((&param_8));
    param_9 = _e197;
    let _e198 = getFromColor((&param_9));
    ca = _e198;
    let _e199 = (*uv_2);
    let _e200 = offset;
    param_10 = (_e199 - _e200);
    let _e202 = mirror((&param_10));
    param_11 = _e202;
    let _e203 = getToColor((&param_11));
    cb = _e203;
    let _e204 = edge;
    let _e205 = soft;
    let _e207 = edge;
    let _e208 = soft;
    let _e210 = s_1;
    m = smoothstep((_e204 - _e205), (_e207 + _e208), _e210);
    let _e212 = ca;
    let _e215 = ca[3u];
    let _e216 = (_e212.xyz * _e215);
    let _e218 = ca[3u];
    let _e223 = cb;
    let _e226 = cb[3u];
    let _e227 = (_e223.xyz * _e226);
    let _e229 = cb[3u];
    let _e234 = m;
    c = mix(vec4<f32>(_e216.x, _e216.y, _e216.z, _e218), vec4<f32>(_e227.x, _e227.y, _e227.z, _e229), vec4(_e234));
    let _e237 = calm;
    let _e238 = s_1;
    param_12 = _e238;
    let _e239 = k_1;
    param_13 = _e239;
    let _e240 = lambda_1;
    param_14 = _e240;
    let _e241 = t_1;
    param_15 = _e241;
    let _e242 = wave((&param_12), (&param_13), (&param_14), (&param_15));
    h = (_e237 * _e242);
    let _e244 = dir;
    let _e247 = slope;
    lit = (-(dot(_e244, vec2<f32>(-0.6f, 0.8f))) * _e247);
    let _e250 = uniforms.highlight;
    let _e251 = h;
    let _e253 = lit;
    let _e257 = lit;
    glint = (_e250 * (((0.2f * _e251) + (0.6f * smoothstep(0.2f, 0.9f, _e253))) - (0.3f * smoothstep(0.2f, 0.9f, -(_e257)))));
    let _e263 = c;
    let _e265 = glint;
    let _e267 = c[3u];
    let _e272 = c[3u];
    let _e275 = clamp((_e263.xyz + vec3((_e265 * _e267))), vec3(0f), vec3(_e272));
    c[0u] = _e275.x;
    c[1u] = _e275.y;
    c[2u] = _e275.z;
    let _e283 = c[3u];
    if (_e283 > 0f) {
        let _e285 = c;
        let _e288 = c[3u];
        let _e290 = (_e285.xyz / vec3(_e288));
        let _e292 = c[3u];
        local_1 = vec4<f32>(_e290.x, _e290.y, _e290.z, _e292);
    } else {
        local_1 = vec4<f32>(0f, 0f, 0f, 0f);
    }
    let _e297 = local_1;
    return _e297;
}

fn main_1() {
    var param_16: vec2<f32>;

    let _e39 = _uv_1;
    param_16 = _e39;
    let _e40 = transition((&param_16));
    _fragColor = _e40;
    return;
}

@fragment 
fn main(@location(0) _uv: vec2<f32>) -> @location(0) vec4<f32> {
    _uv_1 = _uv;
    main_1();
    let _e3 = _fragColor;
    return _e3;
}
