// RadialWipe — WGSL, generated from https://github.com/gl-transitions/gl-transitions/blob/master/transitions/RadialWipe.glsl
// Author: Xaychru
// License: MIT
// Description: A radial wipe that sweeps around the center like a clock hand
// Bindings and uniform layout: see the gl-transitions package README

struct Uniforms {
    progress: f32,
    ratio: f32,
    smoothness: f32,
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
    let _e17 = (*uv)[0u];
    let _e19 = (*uv)[1u];
    let _e22 = textureSampleLevel(_from, _sampler, vec2<f32>(_e17, (1f - _e19)), 0f);
    return _e22;
}

fn getToColor(uv_1: ptr<function, vec2<f32>>) -> vec4<f32> {
    let _e17 = (*uv_1)[0u];
    let _e19 = (*uv_1)[1u];
    let _e22 = textureSampleLevel(_to, _sampler, vec2<f32>(_e17, (1f - _e19)), 0f);
    return _e22;
}

fn transition(p: ptr<function, vec2<f32>>) -> vec4<f32> {
    var rp: vec2<f32>;
    var param: vec2<f32>;
    var param_1: vec2<f32>;

    let _e19 = (*p);
    rp = ((_e19 * 2f) - vec2(1f));
    let _e23 = (*p);
    param = _e23;
    let _e24 = getToColor((&param));
    let _e25 = (*p);
    param_1 = _e25;
    let _e26 = getFromColor((&param_1));
    let _e28 = uniforms.smoothness;
    let _e30 = rp[1u];
    let _e32 = rp[0u];
    let _e36 = uniforms.smoothness;
    let _e39 = uniforms.progress;
    let _e41 = uniforms.smoothness;
    return mix(_e24, _e26, vec4(smoothstep(0f, _e28, (((atan2(_e30, _e32) + 3.1415927f) + _e36) - (_e39 * (6.2831855f + _e41))))));
}

fn main_1() {
    var param_2: vec2<f32>;

    let _e16 = _uv_1;
    param_2 = _e16;
    let _e17 = transition((&param_2));
    _fragColor = _e17;
    return;
}

@fragment 
fn main(@location(0) _uv: vec2<f32>) -> @location(0) vec4<f32> {
    _uv_1 = _uv;
    main_1();
    let _e3 = _fragColor;
    return _e3;
}
