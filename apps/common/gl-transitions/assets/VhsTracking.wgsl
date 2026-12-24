// VhsTracking — WGSL, generated from https://github.com/gl-transitions/gl-transitions/blob/master/transitions/VhsTracking.glsl
// Author: gre
// License: MIT
// Description: Tape-tracking bands of white snow roll down the frame, tearing the lines around them, with smeared color, wobbling lines, a jittering strip at the bottom and a dropout flash, as the incoming image is recorded over the outgoing one under the densest band
// Bindings and uniform layout: see the gl-transitions package README

struct Uniforms {
    progress: f32,
    ratio: f32,
    bands: i32,
    noise: f32,
    bleed: f32,
    wobble: f32,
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

fn luma(c: ptr<function, vec3<f32>>) -> f32 {
    let _e74 = (*c);
    return dot(_e74, vec3<f32>(0.299f, 0.587f, 0.114f));
}

fn getFromColor(uv: ptr<function, vec2<f32>>) -> vec4<f32> {
    let _e75 = (*uv)[0u];
    let _e77 = (*uv)[1u];
    let _e80 = textureSampleLevel(_from, _sampler, vec2<f32>(_e75, (1f - _e77)), 0f);
    return _e80;
}

fn getToColor(uv_1: ptr<function, vec2<f32>>) -> vec4<f32> {
    let _e75 = (*uv_1)[0u];
    let _e77 = (*uv_1)[1u];
    let _e80 = textureSampleLevel(_to, _sampler, vec2<f32>(_e75, (1f - _e77)), 0f);
    return _e80;
}

fn mirror(v: ptr<function, vec2<f32>>) -> vec2<f32> {
    let _e74 = (*v);
    let _e75 = vec2(2f);
    return (vec2(1f) - abs((vec2(1f) - (_e74 - (floor((_e74 / _e75)) * _e75)))));
}

fn tape(p: ptr<function, vec2<f32>>, fresh: ptr<function, bool>) -> vec4<f32> {
    var param: vec2<f32>;
    var c_1: vec4<f32>;
    var local: vec4<f32>;
    var param_1: vec2<f32>;
    var param_2: vec2<f32>;

    let _e80 = (*p);
    param = _e80;
    let _e81 = mirror((&param));
    (*p) = _e81;
    let _e82 = (*fresh);
    if _e82 {
        let _e83 = (*p);
        param_1 = _e83;
        let _e84 = getToColor((&param_1));
        local = _e84;
    } else {
        let _e85 = (*p);
        param_2 = _e85;
        let _e86 = getFromColor((&param_2));
        local = _e86;
    }
    let _e87 = local;
    c_1 = _e87;
    let _e88 = c_1;
    let _e91 = c_1[3u];
    let _e92 = (_e88.xyz * _e91);
    let _e94 = c_1[3u];
    return vec4<f32>(_e92.x, _e92.y, _e92.z, _e94);
}

fn bandDensity(y: ptr<function, f32>, c_2: ptr<function, f32>, w: ptr<function, f32>, jitter: ptr<function, f32>) -> f32 {
    var d: f32;

    let _e78 = (*y);
    let _e79 = (*c_2);
    let _e82 = (*w);
    let _e84 = (*jitter);
    d = ((abs((_e78 - _e79)) / _e82) + (0.35f * _e84));
    let _e87 = d;
    return (1f - smoothstep(0f, 1f, _e87));
}

fn hash12(v_1: ptr<function, vec2<f32>>) -> f32 {
    var v3_: vec3<f32>;

    let _e75 = (*v_1);
    v3_ = fract((_e75.xyx * 0.1031f));
    let _e79 = v3_;
    let _e80 = v3_;
    let _e85 = v3_;
    v3_ = (_e85 + vec3(dot(_e79, (_e80.yzx + vec3(33.33f)))));
    let _e89 = v3_[0u];
    let _e91 = v3_[1u];
    let _e94 = v3_[2u];
    return fract(((_e89 + _e91) * _e94));
}

fn transition(uv_2: ptr<function, vec2<f32>>) -> vec4<f32> {
    var h: f32;
    var env: f32;
    var f: f32;
    var flash: f32;
    var frame: f32;
    var line: f32;
    var jitter_1: f32;
    var param_3: vec2<f32>;
    var c0_: f32;
    var fresh_1: bool;
    var dens: f32;
    var param_4: f32;
    var param_5: f32;
    var param_6: f32;
    var param_7: f32;
    var tear: f32;
    var i: i32;
    var k: f32;
    var w_1: f32;
    var param_8: vec2<f32>;
    var speed: f32;
    var cy: f32;
    var param_9: vec2<f32>;
    var param_10: f32;
    var param_11: f32;
    var param_12: f32;
    var param_13: f32;
    var rowTear: f32;
    var param_14: vec2<f32>;
    var dx: f32;
    var strip: f32;
    var param_15: vec2<f32>;
    var q: vec2<f32>;
    var c_3: vec4<f32>;
    var param_16: vec2<f32>;
    var param_17: bool;
    var len: f32;
    var avg: vec4<f32>;
    var i_1: i32;
    var u: f32;
    var param_18: vec2<f32>;
    var param_19: bool;
    var chroma: vec3<f32>;
    var param_20: vec3<f32>;
    var rgb: vec3<f32>;
    var param_21: vec3<f32>;
    var param_22: vec3<f32>;
    var cell: vec2<f32>;
    var n: f32;
    var param_23: vec2<f32>;
    var amount: f32;
    var snow: f32;
    var local_1: f32;
    var param_24: vec2<f32>;
    var g: f32;
    var param_25: vec2<f32>;
    var local_2: f32;
    var dark: f32;
    var local_3: f32;
    var group: f32;
    var drop: f32;
    var param_26: vec2<f32>;
    var param_27: vec2<f32>;

    let _e138 = uniforms.progress;
    h = clamp((2.5f * (1f - abs(((2f * _e138) - 1f)))), 0f, 1f);
    let _e145 = h;
    let _e146 = h;
    let _e148 = h;
    env = ((_e145 * _e146) * (3f - (2f * _e148)));
    let _e153 = uniforms.progress;
    f = clamp((1f - (abs((_e153 - 0.5f)) / 0.04f)), 0f, 1f);
    let _e159 = f;
    let _e160 = f;
    let _e162 = f;
    flash = ((_e159 * _e160) * (3f - (2f * _e162)));
    let _e167 = uniforms.progress;
    frame = floor((_e167 * 40f));
    let _e171 = (*uv_2)[1u];
    line = floor((_e171 * 220f));
    let _e174 = line;
    let _e175 = frame;
    param_3 = vec2<f32>(_e174, (_e175 + 7f));
    let _e178 = hash12((&param_3));
    jitter_1 = (_e178 - 0.5f);
    let _e181 = uniforms.progress;
    c0_ = mix(1.132f, -0.132f, _e181);
    let _e184 = (*uv_2)[1u];
    let _e185 = c0_;
    let _e186 = jitter_1;
    fresh_1 = (_e184 > (_e185 + (0.088f * _e186)));
    let _e191 = (*uv_2)[1u];
    param_4 = _e191;
    let _e192 = c0_;
    param_5 = _e192;
    param_6 = 0.11f;
    let _e193 = jitter_1;
    param_7 = _e193;
    let _e194 = bandDensity((&param_4), (&param_5), (&param_6), (&param_7));
    dens = _e194;
    let _e196 = (*uv_2)[1u];
    let _e197 = c0_;
    tear = (1f - smoothstep(0f, 1f, (abs((_e196 - _e197)) / 0.275f)));
    i = 1i;
    loop {
        let _e203 = i;
        if (_e203 < 4i) {
            let _e205 = i;
            let _e207 = uniforms.bands;
            if (_e205 < _e207) {
                let _e209 = i;
                k = f32(_e209);
                let _e211 = k;
                param_8 = vec2<f32>(_e211, 3f);
                let _e213 = hash12((&param_8));
                w_1 = (0.11f * (0.35f + (0.2f * _e213)));
                let _e217 = k;
                speed = (1.3f + (0.9f * _e217));
                let _e220 = w_1;
                let _e222 = w_1;
                let _e225 = k;
                param_9 = vec2<f32>(_e225, 5f);
                let _e227 = hash12((&param_9));
                let _e228 = speed;
                let _e230 = uniforms.progress;
                cy = (-(_e220) + ((1f + (2f * _e222)) * fract((_e227 - (_e228 * _e230)))));
                let _e236 = dens;
                let _e238 = (*uv_2)[1u];
                param_10 = _e238;
                let _e239 = cy;
                param_11 = _e239;
                let _e240 = w_1;
                param_12 = _e240;
                let _e241 = jitter_1;
                param_13 = _e241;
                let _e242 = bandDensity((&param_10), (&param_11), (&param_12), (&param_13));
                dens = max(_e236, (0.6f * _e242));
                let _e245 = tear;
                let _e247 = (*uv_2)[1u];
                let _e248 = cy;
                let _e251 = w_1;
                tear = max(_e245, (0.5f * (1f - smoothstep(0f, 1f, (abs((_e247 - _e248)) / (2.5f * _e251))))));
            }
            continue;
        } else {
            break;
        }
        continuing {
            let _e258 = i;
            i = (_e258 + 1i);
        }
    }
    let _e260 = env;
    let _e261 = dens;
    dens = (_e261 * _e260);
    let _e263 = env;
    let _e264 = tear;
    tear = (_e264 * _e263);
    let _e267 = (*uv_2)[1u];
    let _e271 = frame;
    param_14 = vec2<f32>(floor(((_e267 * 220f) * 0.5f)), (_e271 + 31f));
    let _e274 = hash12((&param_14));
    rowTear = (_e274 - 0.5f);
    let _e277 = uniforms.wobble;
    let _e278 = env;
    let _e281 = (*uv_2)[1u];
    let _e284 = uniforms.progress;
    let _e289 = jitter_1;
    dx = ((_e277 * _e278) * ((0.006f * sin(((_e281 * 7f) + (_e284 * 23f)))) + (0.004f * _e289)));
    let _e294 = uniforms.noise;
    let _e297 = tear;
    let _e300 = rowTear;
    let _e302 = dx;
    dx = (_e302 + ((((0.3f + (0.7f * _e294)) * _e297) * 0.18f) * _e300));
    let _e304 = env;
    let _e306 = (*uv_2)[1u];
    strip = (_e304 * (1f - smoothstep(0f, 0.06f, _e306)));
    let _e310 = strip;
    let _e312 = (*uv_2)[1u];
    let _e318 = frame;
    param_15 = vec2<f32>(_e318, 41f);
    let _e320 = hash12((&param_15));
    let _e324 = dx;
    dx = (_e324 + ((_e310 * (0.03f + (0.06f * (1f - (_e312 / 0.06f))))) * (0.6f + (0.8f * _e320))));
    let _e327 = (*uv_2)[0u];
    let _e328 = dx;
    let _e331 = (*uv_2)[1u];
    q = vec2<f32>((_e327 + _e328), _e331);
    let _e333 = q;
    param_16 = _e333;
    let _e334 = fresh_1;
    param_17 = _e334;
    let _e335 = tape((&param_16), (&param_17));
    c_3 = _e335;
    let _e337 = c_3[3u];
    if (_e337 <= 0f) {
        return vec4<f32>(0f, 0f, 0f, 0f);
    }
    let _e340 = uniforms.bleed;
    let _e341 = dens;
    let _e345 = env;
    len = ((_e340 * (0.02f + (0.05f * _e341))) * _e345);
    let _e347 = c_3;
    avg = _e347;
    let _e348 = len;
    if (_e348 > 0f) {
        avg = vec4<f32>(0f, 0f, 0f, 0f);
        i_1 = 0i;
        loop {
            let _e350 = i_1;
            if (_e350 < 6i) {
                let _e352 = i_1;
                u = ((f32(_e352) + 0.5f) / 6f);
                let _e356 = q;
                let _e357 = len;
                let _e358 = u;
                param_18 = (_e356 - vec2<f32>((_e357 * (0.4f + _e358)), 0f));
                let _e363 = fresh_1;
                param_19 = _e363;
                let _e364 = tape((&param_18), (&param_19));
                let _e365 = avg;
                avg = (_e365 + _e364);
                continue;
            } else {
                break;
            }
            continuing {
                let _e367 = i_1;
                i_1 = (_e367 + 1i);
            }
        }
        let _e369 = avg;
        avg = (_e369 / vec4(6f));
    }
    let _e372 = avg;
    let _e374 = avg;
    param_20 = _e374.xyz;
    let _e376 = luma((&param_20));
    let _e380 = avg[3u];
    chroma = ((_e372.xyz - vec3(_e376)) / vec3(max(_e380, 0.00001f)));
    let _e384 = c_3;
    param_21 = _e384.xyz;
    let _e386 = luma((&param_21));
    let _e387 = chroma;
    let _e389 = c_3[3u];
    rgb = (vec3(_e386) + (_e387 * _e389));
    let _e393 = rgb;
    let _e394 = rgb;
    param_22 = _e394;
    let _e395 = luma((&param_22));
    let _e397 = dens;
    rgb = mix(_e393, vec3(_e395), vec3((0.6f * _e397)));
    let _e402 = (*uv_2)[0u];
    let _e406 = uniforms.ratio;
    let _e408 = jitter_1;
    let _e412 = line;
    cell = vec2<f32>(floor(((((_e402 * 220f) * 0.3f) * _e406) + (40f * _e408))), _e412);
    let _e414 = cell;
    let _e415 = frame;
    param_23 = (_e414 + (vec2<f32>(37f, 17f) * _e415));
    let _e418 = hash12((&param_23));
    n = _e418;
    let _e420 = uniforms.noise;
    let _e421 = dens;
    let _e423 = strip;
    let _e427 = flash;
    amount = clamp(((_e420 * max((1.3f * _e421), (0.8f * _e423))) + (0.35f * _e427)), 0f, 1f);
    let _e431 = amount;
    if (_e431 > 0f) {
        let _e433 = amount;
        let _e435 = amount;
        let _e438 = n;
        local_1 = smoothstep((1f - _e433), (1f - (0.6f * _e435)), _e438);
    } else {
        local_1 = 0f;
    }
    let _e440 = local_1;
    snow = _e440;
    let _e441 = cell;
    let _e443 = frame;
    param_24 = (_e441.yx + vec2(_e443));
    let _e446 = hash12((&param_24));
    let _e449 = snow;
    snow = (_e449 * (0.55f + (0.45f * _e446)));
    let _e452 = (*uv_2)[0u];
    let _e455 = uniforms.ratio;
    let _e458 = line;
    let _e460 = frame;
    param_25 = (vec2<f32>(floor(((_e452 * 220f) * _e455)), _e458) + (vec2<f32>(13f, 29f) * _e460));
    let _e463 = hash12((&param_25));
    g = _e463;
    let _e464 = snow;
    let _e465 = amount;
    if (_e465 > 0f) {
        let _e467 = amount;
        let _e470 = g;
        local_2 = (0.7f * smoothstep((1f - (0.4f * _e467)), 1f, _e470));
    } else {
        local_2 = 0f;
    }
    let _e473 = local_2;
    snow = max(_e464, _e473);
    let _e475 = g;
    let _e476 = amount;
    if (_e475 < (0.1f * _e476)) {
        let _e479 = amount;
        local_3 = min((10f * _e479), 1f);
    } else {
        local_3 = 0f;
    }
    let _e482 = local_3;
    dark = _e482;
    let _e484 = (*uv_2)[1u];
    group = floor(((_e484 * 220f) / 3f));
    let _e488 = flash;
    let _e491 = group;
    let _e493 = (*uv_2)[0u];
    let _e495 = group;
    let _e496 = frame;
    param_26 = vec2<f32>(_e495, _e496);
    let _e498 = hash12((&param_26));
    let _e502 = frame;
    param_27 = vec2<f32>(_e491, (floor(((_e493 * 6f) + (5f * _e498))) + (_e502 * 7f)));
    let _e506 = hash12((&param_27));
    drop = step((1f - (0.15f * _e488)), _e506);
    let _e508 = dark;
    let _e511 = rgb;
    rgb = (_e511 * (1f - (0.5f * _e508)));
    let _e513 = amount;
    let _e516 = snow;
    snow = (_e516 * min((10f * _e513), 1f));
    let _e518 = snow;
    let _e519 = drop;
    let _e521 = flash;
    let _e526 = c_3[3u];
    let _e527 = rgb;
    let _e531 = rgb;
    rgb = (_e531 + ((vec3(_e526) - _e527) * clamp(((_e518 + _e519) + (0.12f * _e521)), 0f, 1f)));
    let _e533 = rgb;
    let _e535 = c_3[3u];
    let _e540 = clamp((_e533 / vec3(_e535)), vec3(0f), vec3(1f));
    let _e542 = c_3[3u];
    return vec4<f32>(_e540.x, _e540.y, _e540.z, _e542);
}

fn main_1() {
    var param_28: vec2<f32>;

    let _e74 = _uv_1;
    param_28 = _e74;
    let _e75 = transition((&param_28));
    _fragColor = _e75;
    return;
}

@fragment 
fn main(@location(0) _uv: vec2<f32>) -> @location(0) vec4<f32> {
    _uv_1 = _uv;
    main_1();
    let _e3 = _fragColor;
    return _e3;
}
