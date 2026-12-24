// Wormhole — WGSL, generated from https://github.com/gl-transitions/gl-transitions/blob/master/transitions/Wormhole.glsl
// Author: gre
// License: MIT
// Description: A small glass-like sphere opens in the outgoing picture and bends the scene around it, with the incoming world visible inside; the camera falls through its mouth and comes out into the incoming picture
// Bindings and uniform layout: see the gl-transitions package README

struct Uniforms {
    progress: f32,
    ratio: f32,
    swirl: f32,
    ring: f32,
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
    let _e50 = (*uv)[0u];
    let _e52 = (*uv)[1u];
    let _e55 = textureSampleLevel(_from, _sampler, vec2<f32>(_e50, (1f - _e52)), 0f);
    return _e55;
}

fn getToColor(uv_1: ptr<function, vec2<f32>>) -> vec4<f32> {
    let _e50 = (*uv_1)[0u];
    let _e52 = (*uv_1)[1u];
    let _e55 = textureSampleLevel(_to, _sampler, vec2<f32>(_e50, (1f - _e52)), 0f);
    return _e55;
}

fn mirrored(v: ptr<function, vec2<f32>>) -> vec2<f32> {
    let _e49 = (*v);
    let _e50 = vec2(2f);
    return (vec2(1f) - abs((vec2(1f) - (_e49 - (floor((_e49 / _e50)) * _e50)))));
}

fn skyRadius(th: ptr<function, f32>) -> f32 {
    var k: f32;
    var local: f32;

    let _e51 = (*th);
    k = (1.2f * max((_e51 - 1.4f), 0f));
    let _e55 = (*th);
    if (_e55 < 1.4f) {
        let _e57 = (*th);
        local = tan((0.5f * _e57));
    } else {
        let _e60 = k;
        let _e62 = k;
        local = (0.8422884f + ((0.7f * _e60) / (1f + _e62)));
    }
    let _e66 = local;
    return _e66;
}

fn trace(rs: ptr<function, f32>, dir: ptr<function, vec2<f32>>, A: ptr<function, f32>, field: ptr<function, f32>) -> vec4<f32> {
    var asp: vec2<f32>;
    var b: f32;
    var l0_: f32;
    var al: f32;
    var L: f32;
    var m2_: f32;
    var through: bool;
    var crit: bool;
    var x0_: f32;
    var x1_: f32;
    var psi: f32;
    var w: f32;
    var phi: f32;
    var i: i32;
    var x: f32;
    var s: f32;
    var h: f32;
    var l: f32;
    var local_1: f32;
    var local_2: f32;
    var other: bool;
    var th_1: f32;
    var local_3: f32;
    var bend: f32;
    var a: f32;
    var e: vec2<f32>;
    var q: vec2<f32>;
    var param: f32;
    var k_1: vec2<f32>;
    var st: vec2<f32>;
    var param_1: vec2<f32>;
    var c: vec4<f32>;
    var local_4: vec4<f32>;
    var param_2: vec2<f32>;
    var param_3: vec2<f32>;
    var off: f32;
    var edge: f32;
    var phi_165_: bool;

    let _e90 = uniforms.ratio;
    asp = vec2<f32>(_e90, 1f);
    let _e92 = (*A);
    b = max(sin(_e92), 0f);
    let _e95 = (*A);
    l0_ = cos(_e95);
    let _e97 = (*rs);
    let _e98 = (*field);
    al = (2f * atan((_e97 / (2f * _e98))));
    let _e103 = al;
    L = sin(_e103);
    let _e105 = L;
    let _e106 = b;
    let _e108 = L;
    let _e109 = b;
    m2_ = ((_e105 - _e106) * (_e108 + _e109));
    let _e112 = m2_;
    through = (_e112 < 0f);
    let _e114 = l0_;
    let _e115 = (_e114 < 0f);
    phi_165_ = _e115;
    if _e115 {
        let _e116 = m2_;
        let _e118 = b;
        let _e120 = b;
        phi_165_ = (abs(_e116) < ((0.3f * _e118) * _e120));
    }
    let _e124 = phi_165_;
    crit = _e124;
    x0_ = 0f;
    x1_ = 1f;
    let _e125 = crit;
    if !(_e125) {
        let _e127 = through;
        if _e127 {
            x0_ = -1.5707964f;
            let _e128 = l0_;
            let _e129 = m2_;
            x1_ = atan2(_e128, sqrt(-(_e129)));
        } else {
            let _e133 = m2_;
            let _e135 = l0_;
            psi = asin(clamp((sqrt(_e133) / max(abs(_e135), 0.0001f)), 0f, 1f));
            let _e141 = l0_;
            let _e143 = psi;
            x0_ = select(0f, _e143, (_e141 > 0f));
            let _e145 = l0_;
            let _e147 = psi;
            x1_ = select(_e147, 3.1415927f, (_e145 > 0f));
        }
    }
    let _e149 = x1_;
    let _e150 = x0_;
    w = ((_e149 - _e150) / 16f);
    phi = 0f;
    i = 0i;
    loop {
        let _e153 = i;
        if (_e153 < 16i) {
            let _e155 = x0_;
            let _e156 = i;
            let _e159 = w;
            x = (_e155 + ((f32(_e156) + 0.5f) * _e159));
            let _e162 = x;
            s = sin(_e162);
            let _e164 = x;
            h = (1f - _e164);
            let _e166 = x;
            let _e167 = l0_;
            let _e168 = h;
            l = (_e166 - (_e167 * _e168));
            let _e171 = crit;
            if _e171 {
                let _e172 = L;
                let _e173 = l;
                let _e174 = l;
                let _e176 = b;
                let _e177 = b;
                let _e179 = h;
                let _e181 = h;
                let _e184 = l;
                let _e185 = l;
                let _e187 = m2_;
                let _e188 = h;
                let _e190 = h;
                local_1 = (_e172 / sqrt(max((((_e173 * _e174) + (((_e176 * _e177) * _e179) * _e181)) * ((_e184 * _e185) - ((_e187 * _e188) * _e190))), 0.000000001f)));
            } else {
                let _e197 = L;
                let _e198 = through;
                if _e198 {
                    let _e199 = b;
                    let _e200 = b;
                    let _e202 = L;
                    let _e203 = L;
                    let _e205 = s;
                    let _e207 = s;
                    local_2 = ((_e199 * _e200) - (((_e202 * _e203) * _e205) * _e207));
                } else {
                    let _e210 = m2_;
                    let _e211 = b;
                    let _e212 = b;
                    let _e214 = s;
                    let _e216 = s;
                    local_2 = (_e210 + (((_e211 * _e212) * _e214) * _e216));
                }
                let _e219 = local_2;
                let _e220 = b;
                let _e222 = b;
                local_1 = (_e197 / sqrt(max(_e219, (((0.02f * _e220) * _e222) + 0.000000001f))));
            }
            let _e228 = local_1;
            let _e229 = phi;
            phi = (_e229 + _e228);
            continue;
        } else {
            break;
        }
        continuing {
            let _e231 = i;
            i = (_e231 + 1i);
        }
    }
    let _e233 = w;
    let _e234 = phi;
    phi = (_e234 * _e233);
    let _e236 = through;
    let _e237 = l0_;
    other = (_e236 || (_e237 < 0f));
    let _e240 = other;
    if _e240 {
        let _e241 = phi;
        local_3 = _e241;
    } else {
        let _e242 = phi;
        local_3 = (3.1415927f - _e242);
    }
    let _e244 = local_3;
    th_1 = _e244;
    let _e245 = th_1;
    let _e246 = al;
    bend = (_e245 - _e246);
    let _e249 = uniforms.swirl;
    let _e251 = bend;
    let _e253 = bend;
    a = (((_e249 * 2f) * _e251) / (1f + abs(_e253)));
    let _e257 = a;
    let _e259 = a;
    let _e261 = a;
    let _e264 = a;
    let _e269 = (*dir);
    e = (mat2x2<f32>(vec2<f32>(cos(_e257), sin(_e259)), vec2<f32>(-(sin(_e261)), cos(_e264))) * _e269);
    let _e271 = e;
    let _e272 = th_1;
    let _e275 = th_1;
    param = abs(_e275);
    let _e277 = skyRadius((&param));
    let _e280 = (*field);
    q = ((((_e271 * sign(_e272)) * _e277) * 2f) * _e280);
    let _e282 = other;
    if _e282 {
        let _e283 = asp;
        let _e286 = (*A);
        k_1 = ((vec2(1.8f) / _e283) * (1f - smoothstep(0.7f, 2.7f, _e286)));
        let _e290 = q;
        let _e291 = q;
        let _e293 = k_1;
        let _e295 = k_1;
        let _e300 = q;
        q = (_e300 / sqrt((vec2(1f) + (((_e290 * _e291) * _e293) * _e295))));
    }
    let _e302 = q;
    let _e303 = asp;
    param_1 = (vec2(0.5f) + (_e302 / _e303));
    let _e307 = mirrored((&param_1));
    st = _e307;
    let _e308 = other;
    if _e308 {
        let _e309 = st;
        param_2 = _e309;
        let _e310 = getToColor((&param_2));
        local_4 = _e310;
    } else {
        let _e311 = st;
        param_3 = _e311;
        let _e312 = getFromColor((&param_3));
        local_4 = _e312;
    }
    let _e313 = local_4;
    c = _e313;
    let _e314 = L;
    let _e315 = b;
    let _e317 = b;
    off = ((_e314 - _e315) / (0.03f + (0.1f * _e317)));
    let _e321 = b;
    let _e323 = l0_;
    edge = (smoothstep(0f, 0.12f, _e321) * smoothstep(0f, 0.3f, _e323));
    let _e326 = edge;
    let _e328 = off;
    let _e334 = through;
    let _e338 = c;
    let _e340 = (_e338.xyz * (1f - (((0.35f * _e326) * exp((-(abs(_e328)) * 0.6f))) * select(0.6f, 1f, _e334))));
    c[0u] = _e340.x;
    c[1u] = _e340.y;
    c[2u] = _e340.z;
    let _e347 = c;
    let _e350 = uniforms.ring;
    let _e351 = edge;
    let _e353 = c;
    let _e359 = off;
    let _e361 = off;
    let _e368 = min((_e347.xyz + (((vec3(0.25f) + (_e353.xyz * 0.75f)) * (_e350 * _e351)) * exp(((-(_e359) * _e361) * 5f)))), vec3(1f));
    c[0u] = _e368.x;
    c[1u] = _e368.y;
    c[2u] = _e368.z;
    let _e375 = c;
    let _e378 = c[3u];
    let _e379 = (_e375.xyz * _e378);
    let _e381 = c[3u];
    return vec4<f32>(_e379.x, _e379.y, _e379.z, _e381);
}

fn transition(uv_2: ptr<function, vec2<f32>>) -> vec4<f32> {
    var p: f32;
    var A_1: f32;
    var asp_1: vec2<f32>;
    var field_1: f32;
    var d: vec2<f32>;
    var rs_1: f32;
    var dir_1: vec2<f32>;
    var local_5: vec2<f32>;
    var rim: f32;
    var dr: f32;
    var c_1: vec4<f32>;
    var param_4: f32;
    var param_5: vec2<f32>;
    var param_6: f32;
    var param_7: f32;
    var local_6: vec2<f32>;
    var param_8: f32;
    var param_9: vec2<f32>;
    var param_10: f32;
    var param_11: f32;
    var param_12: f32;
    var param_13: vec2<f32>;
    var param_14: f32;
    var param_15: f32;
    var local_7: vec4<f32>;

    let _e75 = uniforms.progress;
    p = _e75;
    let _e76 = p;
    let _e78 = p;
    let _e80 = p;
    A_1 = (((3.1415927f * _e76) * _e78) * (2f - _e80));
    let _e84 = uniforms.ratio;
    asp_1 = vec2<f32>(_e84, 1f);
    let _e86 = asp_1;
    field_1 = (0.3f * length(_e86));
    let _e89 = (*uv_2);
    let _e92 = asp_1;
    d = ((_e89 - vec2(0.5f)) * _e92);
    let _e94 = d;
    rs_1 = max(length(_e94), 0.0001f);
    let _e97 = d;
    if (length(_e97) > 0.00001f) {
        let _e100 = d;
        local_5 = normalize(_e100);
    } else {
        local_5 = vec2<f32>(1f, 0f);
    }
    let _e102 = local_5;
    dir_1 = _e102;
    let _e103 = field_1;
    let _e105 = A_1;
    rim = ((2f * _e103) * tan((0.5f * min(_e105, 1.6f))));
    let _e110 = rs_1;
    let _e111 = rim;
    let _e115 = rim;
    let _e121 = A_1;
    let _e124 = A_1;
    dr = (((0.0014f * exp((-(abs((_e110 - _e111))) / (0.02f + (0.06f * _e115))))) * smoothstep(0f, 0.15f, _e121)) * (1f - smoothstep(1.4f, 1.6f, _e124)));
    let _e128 = rs_1;
    param_4 = _e128;
    let _e129 = dir_1;
    param_5 = _e129;
    let _e130 = A_1;
    param_6 = _e130;
    let _e131 = field_1;
    param_7 = _e131;
    let _e132 = trace((&param_4), (&param_5), (&param_6), (&param_7));
    c_1 = _e132;
    let _e133 = dr;
    if (_e133 > 0.0001f) {
        let _e135 = rs_1;
        let _e136 = dr;
        let _e140 = rs_1;
        let _e141 = dr;
        if (_e140 < _e141) {
            let _e143 = dir_1;
            local_6 = -(_e143);
        } else {
            let _e145 = dir_1;
            local_6 = _e145;
        }
        param_8 = max(abs((_e135 - _e136)), 0.0001f);
        let _e146 = local_6;
        param_9 = _e146;
        let _e147 = A_1;
        param_10 = _e147;
        let _e148 = field_1;
        param_11 = _e148;
        let _e149 = trace((&param_8), (&param_9), (&param_10), (&param_11));
        let _e150 = rs_1;
        let _e151 = dr;
        param_12 = (_e150 + _e151);
        let _e153 = dir_1;
        param_13 = _e153;
        let _e154 = A_1;
        param_14 = _e154;
        let _e155 = field_1;
        param_15 = _e155;
        let _e156 = trace((&param_12), (&param_13), (&param_14), (&param_15));
        let _e158 = c_1;
        c_1 = (_e158 + (_e149 + _e156));
        let _e160 = c_1;
        c_1 = (_e160 / vec4(3f));
    }
    let _e164 = c_1[3u];
    if (_e164 > 0f) {
        let _e166 = c_1;
        let _e169 = c_1[3u];
        let _e171 = (_e166.xyz / vec3(_e169));
        let _e173 = c_1[3u];
        local_7 = vec4<f32>(_e171.x, _e171.y, _e171.z, _e173);
    } else {
        local_7 = vec4<f32>(0f, 0f, 0f, 0f);
    }
    let _e178 = local_7;
    return _e178;
}

fn main_1() {
    var param_16: vec2<f32>;

    let _e49 = _uv_1;
    param_16 = _e49;
    let _e50 = transition((&param_16));
    _fragColor = _e50;
    return;
}

@fragment 
fn main(@location(0) _uv: vec2<f32>) -> @location(0) vec4<f32> {
    _uv_1 = _uv;
    main_1();
    let _e3 = _fragColor;
    return _e3;
}
