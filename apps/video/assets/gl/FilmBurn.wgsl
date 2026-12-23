// FilmBurn — WGSL, generated from https://github.com/gl-transitions/gl-transitions/blob/master/transitions/FilmBurn.glsl
// Author: Anastasia Dunbar
// License: MIT
// Description: Glowing film-burn light leaks wash over the image and reveal the incoming one
// Bindings and uniform layout: see the gl-transitions package README

struct Uniforms {
    progress: f32,
    ratio: f32,
    Seed: f32,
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
    let _e53 = (*uv)[0u];
    let _e55 = (*uv)[1u];
    let _e58 = textureSampleLevel(_to, _sampler, vec2<f32>(_e53, (1f - _e55)), 0f);
    return _e58;
}

fn getFromColor(uv_1: ptr<function, vec2<f32>>) -> vec4<f32> {
    let _e53 = (*uv_1)[0u];
    let _e55 = (*uv_1)[1u];
    let _e58 = textureSampleLevel(_from, _sampler, vec2<f32>(_e53, (1f - _e55)), 0f);
    return _e58;
}

fn rand_u0028_vf2_u003b(co: ptr<function, vec2<f32>>) -> f32 {
    let _e52 = (*co);
    return fract((sin(dot(_e52, vec2<f32>(12.9898f, 78.233f))) * 43758.547f));
}

fn sigmoid(x: ptr<function, f32>, a: ptr<function, f32>) -> f32 {
    var b: f32;

    let _e54 = (*x);
    let _e56 = (*a);
    b = (pow((_e54 * 2f), _e56) / 2f);
    let _e59 = (*x);
    if (_e59 > 0.5f) {
        let _e61 = (*x);
        let _e64 = (*a);
        b = (1f - (pow((2f - (_e61 * 2f)), _e64) / 2f));
    }
    let _e68 = b;
    return _e68;
}

fn apow(a_1: ptr<function, f32>, b_1: ptr<function, f32>) -> f32 {
    let _e53 = (*a_1);
    let _e55 = (*b_1);
    let _e57 = (*b_1);
    return (pow(abs(_e53), _e55) * sign(_e57));
}

fn pow3(a_2: ptr<function, vec3<f32>>, b_2: ptr<function, vec3<f32>>) -> vec3<f32> {
    var param: f32;
    var param_1: f32;
    var param_2: f32;
    var param_3: f32;
    var param_4: f32;
    var param_5: f32;

    let _e60 = (*a_2)[0u];
    param = _e60;
    let _e62 = (*b_2)[0u];
    param_1 = _e62;
    let _e63 = apow((&param), (&param_1));
    let _e65 = (*a_2)[1u];
    param_2 = _e65;
    let _e67 = (*b_2)[1u];
    param_3 = _e67;
    let _e68 = apow((&param_2), (&param_3));
    let _e70 = (*a_2)[2u];
    param_4 = _e70;
    let _e72 = (*b_2)[2u];
    param_5 = _e72;
    let _e73 = apow((&param_4), (&param_5));
    return vec3<f32>(_e63, _e68, _e73);
}

fn ease(x_1: ptr<function, f32>) -> f32 {
    var local: f32;

    let _e53 = (*x_1);
    if (_e53 > 0.5f) {
        let _e55 = (*x_1);
        let _e58 = (*x_1);
        local = (1f - ((2f * (1f - _e55)) * (1f - _e58)));
    } else {
        let _e62 = (*x_1);
        let _e64 = (*x_1);
        local = ((2f * _e62) * _e64);
    }
    let _e66 = local;
    return _e66;
}

fn bilinear(v: ptr<function, vec4<f32>>, co_1: ptr<function, vec2<f32>>) -> f32 {
    var x_2: f32;
    var param_6: f32;
    var param_7: f32;

    let _e57 = (*co_1)[0u];
    param_6 = fract(_e57);
    let _e59 = ease((&param_6));
    x_2 = _e59;
    let _e61 = (*v)[0u];
    let _e63 = (*v)[1u];
    let _e64 = x_2;
    let _e67 = (*v)[2u];
    let _e69 = (*v)[3u];
    let _e70 = x_2;
    let _e73 = (*co_1)[1u];
    param_7 = fract(_e73);
    let _e75 = ease((&param_7));
    return mix(mix(_e61, _e63, _e64), mix(_e67, _e69, _e70), _e75);
}

fn random(co_2: ptr<function, vec2<f32>>, k: ptr<function, f32>) -> f32 {
    let _e53 = (*co_2);
    let _e56 = (*k);
    let _e60 = uniforms.Seed;
    return fract((sin(dot((_e53 + vec2(10f)), vec2<f32>((12.9898f + (_e56 * 0.5f)), (78.233f + _e60)))) * 43758.547f));
}

fn corners(co_3: ptr<function, vec2<f32>>, k_1: ptr<function, f32>) -> vec4<f32> {
    var c: vec2<f32>;
    var param_8: vec2<f32>;
    var param_9: f32;
    var param_10: vec2<f32>;
    var param_11: f32;
    var param_12: vec2<f32>;
    var param_13: f32;
    var param_14: vec2<f32>;
    var param_15: f32;

    let _e62 = (*co_3);
    c = floor(_e62);
    let _e64 = c;
    param_8 = _e64;
    let _e65 = (*k_1);
    param_9 = _e65;
    let _e66 = random((&param_8), (&param_9));
    let _e67 = c;
    param_10 = (_e67 + vec2<f32>(1f, 0f));
    let _e69 = (*k_1);
    param_11 = _e69;
    let _e70 = random((&param_10), (&param_11));
    let _e71 = c;
    param_12 = (_e71 + vec2<f32>(0f, 1f));
    let _e73 = (*k_1);
    param_13 = _e73;
    let _e74 = random((&param_12), (&param_13));
    let _e75 = c;
    param_14 = (_e75 + vec2<f32>(1f, 1f));
    let _e77 = (*k_1);
    param_15 = _e77;
    let _e78 = random((&param_14), (&param_15));
    return vec4<f32>(_e66, _e70, _e74, _e78);
}

fn smooth_random(co_4: ptr<function, vec2<f32>>, shft: ptr<function, f32>) -> f32 {
    var param_16: vec2<f32>;
    var param_17: f32;
    var param_18: vec2<f32>;
    var param_19: f32;
    var param_20: f32;
    var param_21: vec4<f32>;
    var param_22: vec2<f32>;

    let _e60 = (*shft);
    let _e62 = (*co_4);
    param_16 = _e62;
    param_17 = floor(_e60);
    let _e63 = corners((&param_16), (&param_17));
    let _e64 = (*shft);
    let _e67 = (*co_4);
    param_18 = _e67;
    param_19 = floor((_e64 + 1f));
    let _e68 = corners((&param_18), (&param_19));
    let _e69 = (*shft);
    param_20 = fract(_e69);
    let _e71 = ease((&param_20));
    param_21 = mix(_e63, _e68, vec4(_e71));
    let _e74 = (*co_4);
    param_22 = _e74;
    let _e75 = bilinear((&param_21), (&param_22));
    return _e75;
}

fn rand_u0028_f1_u003b(co_5: ptr<function, f32>) -> f32 {
    let _e52 = (*co_5);
    let _e55 = uniforms.Seed;
    return fract((sin(((_e52 * 24.9898f) + _e55)) * 43758.547f));
}

fn transition(p: ptr<function, vec2<f32>>) -> vec4<f32> {
    var f: vec3<f32>;
    var i: f32;
    var param_23: f32;
    var param_24: f32;
    var param_25: f32;
    var param_26: f32;
    var x_3: f32;
    var param_27: vec2<f32>;
    var param_28: f32;
    var param_29: vec4<f32>;
    var param_30: vec2<f32>;
    var sharp: f32;
    var param_31: f32;
    var param_32: vec2<f32>;
    var param_33: f32;
    var param_34: vec3<f32>;
    var param_35: vec3<f32>;
    var param_36: vec2<f32>;
    var param_37: f32;
    var bluramount: f32;
    var turned: f32;
    var param_38: f32;
    var param_39: f32;
    var blurred_image: vec4<f32>;
    var dir: vec2<f32>;
    var turn: vec2<f32>;
    var i_1: f32;
    var q: vec2<f32>;
    var param_40: vec2<f32>;
    var uv2_: vec2<f32>;
    var param_41: vec2<f32>;
    var param_42: vec2<f32>;

    f = vec3<f32>(0f, 0f, 0f);
    i = 0f;
    loop {
        let _e84 = i;
        if (_e84 < 13f) {
            let _e87 = (*p)[0u];
            let _e88 = i;
            param_23 = _e88;
            let _e89 = rand_u0028_f1_u003b((&param_23));
            let _e93 = uniforms.progress;
            let _e96 = i;
            param_24 = (_e96 + 1.43f);
            let _e98 = rand_u0028_f1_u003b((&param_24));
            let _e102 = (*p)[1u];
            let _e103 = i;
            param_25 = (_e103 + 4.4f);
            let _e105 = rand_u0028_f1_u003b((&param_25));
            let _e109 = uniforms.progress;
            let _e112 = i;
            param_26 = (_e112 + 2.4f);
            let _e114 = rand_u0028_f1_u003b((&param_26));
            let _e118 = f;
            f = (_e118 + vec3((sin(((((_e87 * _e89) * 6f) + (_e93 * 8f)) + _e98)) * sin(((((_e102 * _e105) * 6f) + (_e109 * 6f)) + _e114)))));
            let _e122 = (*p)[0u];
            let _e124 = uniforms.progress;
            let _e127 = i;
            param_27 = vec2((_e124 * 1.3f));
            param_28 = (_e127 + 1f);
            let _e129 = corners((&param_27), (&param_28));
            let _e131 = uniforms.progress;
            param_29 = _e129;
            param_30 = vec2((_e131 * 1.3f));
            let _e134 = bilinear((&param_29), (&param_30));
            x_3 = (_e122 - _e134);
            let _e136 = i;
            param_31 = _e136;
            let _e137 = rand_u0028_f1_u003b((&param_31));
            sharp = mix(20f, 70f, _e137);
            let _e139 = x_3;
            let _e141 = sharp;
            if ((abs(_e139) * _e141) < 1f) {
                let _e144 = x_3;
                let _e146 = (*p)[1u];
                let _e148 = uniforms.progress;
                let _e151 = i;
                param_32 = vec2((_e148 * 0.5f));
                param_33 = (_e151 + 6.25f);
                let _e153 = smooth_random((&param_32), (&param_33));
                let _e157 = sharp;
                let _e161 = f;
                f = (_e161 + vec3((1f - clamp((length(vec2<f32>(_e144, (_e146 - _e153))) * _e157), 0f, 1f))));
            }
            continue;
        } else {
            break;
        }
        continuing {
            let _e164 = i;
            i = (_e164 + 1f);
        }
    }
    let _e166 = f;
    f = (_e166 + vec3(4f));
    let _e169 = f;
    f = (_e169 / vec3(11f));
    let _e172 = f;
    let _e175 = uniforms.progress;
    param_34 = (_e172 * vec3<f32>(1f, 0.7f, 0.6f));
    param_35 = vec3<f32>(1f, (2f - sin((_e175 * 3.1415927f))), 1.3f);
    let _e180 = pow3((&param_34), (&param_35));
    f = _e180;
    let _e182 = uniforms.progress;
    let _e185 = f;
    f = (_e185 * sin((_e182 * 3.1415927f)));
    let _e187 = (*p);
    (*p) = (_e187 - vec2(0.5f));
    let _e191 = uniforms.progress;
    param_36 = vec2((_e191 * 5f));
    param_37 = 6.3f;
    let _e194 = smooth_random((&param_36), (&param_37));
    let _e196 = uniforms.progress;
    let _e202 = (*p);
    (*p) = (_e202 * (1f + ((_e194 * sin((_e196 * 3.1415927f))) * 0.05f)));
    let _e204 = (*p);
    (*p) = (_e204 + vec2(0.5f));
    let _e208 = uniforms.progress;
    bluramount = (sin((_e208 * 3.1415927f)) * 0.03f);
    let _e213 = uniforms.progress;
    param_38 = _e213;
    param_39 = 10f;
    let _e214 = sigmoid((&param_38), (&param_39));
    turned = _e214;
    blurred_image = vec4<f32>(0f, 0f, 0f, 0f);
    dir = vec2<f32>(1f, 0f);
    turn = vec2<f32>(-0.55621266f, -0.83104f);
    i_1 = 0f;
    loop {
        let _e215 = i_1;
        if (_e215 < 50f) {
            let _e217 = dir;
            let _e218 = i_1;
            let _e220 = (*p)[0u];
            let _e222 = (*p)[1u];
            param_40 = vec2<f32>(_e218, (_e220 + _e222));
            let _e225 = rand_u0028_vf2_u003b((&param_40));
            let _e226 = bluramount;
            q = (_e217 * (_e225 + _e226));
            let _e229 = (*p);
            let _e230 = q;
            let _e231 = bluramount;
            uv2_ = (_e229 + (_e230 * _e231));
            let _e234 = uv2_;
            param_41 = _e234;
            let _e235 = getFromColor((&param_41));
            let _e236 = uv2_;
            param_42 = _e236;
            let _e237 = getToColor((&param_42));
            let _e238 = turned;
            let _e241 = blurred_image;
            blurred_image = (_e241 + mix(_e235, _e237, vec4(_e238)));
            let _e244 = dir[0u];
            let _e246 = turn[0u];
            let _e249 = dir[1u];
            let _e251 = turn[1u];
            let _e255 = dir[0u];
            let _e257 = turn[1u];
            let _e260 = dir[1u];
            let _e262 = turn[0u];
            dir = vec2<f32>(((_e244 * _e246) - (_e249 * _e251)), ((_e255 * _e257) + (_e260 * _e262)));
            continue;
        } else {
            break;
        }
        continuing {
            let _e266 = i_1;
            i_1 = (_e266 + 1f);
        }
    }
    let _e268 = blurred_image;
    blurred_image = (_e268 / vec4(50f));
    let _e271 = blurred_image;
    let _e272 = f;
    return (_e271 + vec4<f32>(_e272.x, _e272.y, _e272.z, 0f));
}

fn main_1() {
    var param_43: vec2<f32>;

    let _e52 = _uv_1;
    param_43 = _e52;
    let _e53 = transition((&param_43));
    _fragColor = _e53;
    return;
}

@fragment 
fn main(@location(0) _uv: vec2<f32>) -> @location(0) vec4<f32> {
    _uv_1 = _uv;
    main_1();
    let _e3 = _fragColor;
    return _e3;
}
