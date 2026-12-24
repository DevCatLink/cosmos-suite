// BurnThrough — WGSL, generated from https://github.com/gl-transitions/gl-transitions/blob/master/transitions/BurnThrough.glsl
// Author: liubailin2020@gmail.com
// License: MIT
// Description: The outgoing image burns away in noisy, glowing patches
// Bindings and uniform layout: see the gl-transitions package README

struct Uniforms {
    progress: f32,
    ratio: f32,
    burnColor: vec3<f32>,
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

fn random(st: ptr<function, vec2<f32>>) -> f32 {
    let _e29 = (*st);
    return fract((sin(dot(_e29, vec2<f32>(12.9898f, 78.233f))) * 43758.547f));
}

fn noise(st_1: ptr<function, vec2<f32>>) -> f32 {
    var i: vec2<f32>;
    var f: vec2<f32>;
    var a: f32;
    var param: vec2<f32>;
    var b: f32;
    var param_1: vec2<f32>;
    var c: f32;
    var param_2: vec2<f32>;
    var d: f32;
    var param_3: vec2<f32>;
    var u: vec2<f32>;

    let _e40 = (*st_1);
    i = floor(_e40);
    let _e42 = (*st_1);
    f = fract(_e42);
    let _e44 = i;
    param = _e44;
    let _e45 = random((&param));
    a = _e45;
    let _e46 = i;
    param_1 = (_e46 + vec2<f32>(1f, 0f));
    let _e48 = random((&param_1));
    b = _e48;
    let _e49 = i;
    param_2 = (_e49 + vec2<f32>(0f, 1f));
    let _e51 = random((&param_2));
    c = _e51;
    let _e52 = i;
    param_3 = (_e52 + vec2<f32>(1f, 1f));
    let _e54 = random((&param_3));
    d = _e54;
    let _e55 = f;
    let _e56 = f;
    let _e58 = f;
    u = ((_e55 * _e56) * (vec2(3f) - (_e58 * 2f)));
    let _e63 = a;
    let _e64 = b;
    let _e66 = u[0u];
    let _e68 = c;
    let _e69 = a;
    let _e72 = u[1u];
    let _e75 = u[0u];
    let _e79 = d;
    let _e80 = b;
    let _e83 = u[0u];
    let _e86 = u[1u];
    return ((mix(_e63, _e64, _e66) + (((_e68 - _e69) * _e72) * (1f - _e75))) + (((_e79 - _e80) * _e83) * _e86));
}

fn fbm(st_2: ptr<function, vec2<f32>>) -> f32 {
    var value: f32;
    var amplitude: f32;
    var i_1: i32;
    var param_4: vec2<f32>;

    value = 0f;
    amplitude = 0.5f;
    i_1 = 0i;
    loop {
        let _e33 = i_1;
        if (_e33 < 4i) {
            let _e35 = amplitude;
            let _e36 = (*st_2);
            param_4 = _e36;
            let _e37 = noise((&param_4));
            let _e39 = value;
            value = (_e39 + (_e35 * _e37));
            let _e41 = (*st_2);
            (*st_2) = (_e41 * 2f);
            let _e43 = amplitude;
            amplitude = (_e43 * 0.5f);
            continue;
        } else {
            break;
        }
        continuing {
            let _e45 = i_1;
            i_1 = (_e45 + 1i);
        }
    }
    let _e47 = value;
    return _e47;
}

fn getToColor(uv: ptr<function, vec2<f32>>) -> vec4<f32> {
    let _e30 = (*uv)[0u];
    let _e32 = (*uv)[1u];
    let _e35 = textureSampleLevel(_to, _sampler, vec2<f32>(_e30, (1f - _e32)), 0f);
    return _e35;
}

fn getFromColor(uv_1: ptr<function, vec2<f32>>) -> vec4<f32> {
    let _e30 = (*uv_1)[0u];
    let _e32 = (*uv_1)[1u];
    let _e35 = textureSampleLevel(_from, _sampler, vec2<f32>(_e30, (1f - _e32)), 0f);
    return _e35;
}

fn transition(uv_2: ptr<function, vec2<f32>>) -> vec4<f32> {
    var from_: vec4<f32>;
    var param_5: vec2<f32>;
    var to: vec4<f32>;
    var param_6: vec2<f32>;
    var n: f32;
    var param_7: vec2<f32>;
    var e: f32;
    var l: f32;
    var edge: f32;

    let _e38 = (*uv_2);
    param_5 = _e38;
    let _e39 = getFromColor((&param_5));
    from_ = _e39;
    let _e40 = (*uv_2);
    param_6 = _e40;
    let _e41 = getToColor((&param_6));
    to = _e41;
    let _e42 = (*uv_2);
    param_7 = (_e42 * 4f);
    let _e44 = fbm((&param_7));
    n = _e44;
    let _e46 = uniforms.progress;
    e = ((_e46 * 1.05f) - 0.05f);
    let _e49 = e;
    let _e50 = e;
    let _e52 = n;
    l = smoothstep(_e49, (_e50 + 0.05f), _e52);
    let _e54 = l;
    let _e56 = l;
    edge = (((1f - _e54) * _e56) * 5f);
    let _e59 = to;
    let _e60 = from_;
    let _e61 = l;
    let _e65 = uniforms.burnColor;
    let _e70 = edge;
    return (mix(_e59, _e60, vec4(_e61)) + (vec4<f32>(_e65.x, _e65.y, _e65.z, 0f) * _e70));
}

fn main_1() {
    var param_8: vec2<f32>;

    let _e29 = _uv_1;
    param_8 = _e29;
    let _e30 = transition((&param_8));
    _fragColor = _e30;
    return;
}

@fragment 
fn main(@location(0) _uv: vec2<f32>) -> @location(0) vec4<f32> {
    _uv_1 = _uv;
    main_1();
    let _e3 = _fragColor;
    return _e3;
}
