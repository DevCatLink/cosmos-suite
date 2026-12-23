// GlitchMemories — WGSL, generated from https://github.com/gl-transitions/gl-transitions/blob/master/transitions/GlitchMemories.glsl
// Author: Gunnar Roth
// License: MIT
// Description: A crossfade with glitchy, color-shifted blocks
// Bindings and uniform layout: see the gl-transitions package README

struct Uniforms {
    progress: f32,
    ratio: f32,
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
    let _e26 = (*uv)[0u];
    let _e28 = (*uv)[1u];
    let _e31 = textureSampleLevel(_to, _sampler, vec2<f32>(_e26, (1f - _e28)), 0f);
    return _e31;
}

fn getFromColor(uv_1: ptr<function, vec2<f32>>) -> vec4<f32> {
    let _e26 = (*uv_1)[0u];
    let _e28 = (*uv_1)[1u];
    let _e31 = textureSampleLevel(_from, _sampler, vec2<f32>(_e26, (1f - _e28)), 0f);
    return _e31;
}

fn transition(p: ptr<function, vec2<f32>>) -> vec4<f32> {
    var block: vec2<f32>;
    var uv_noise: vec2<f32>;
    var dist: vec2<f32>;
    var red: vec2<f32>;
    var green: vec2<f32>;
    var blue: vec2<f32>;
    var center: vec4<f32>;
    var param: vec2<f32>;
    var param_1: vec2<f32>;
    var param_2: vec2<f32>;
    var param_3: vec2<f32>;
    var param_4: vec2<f32>;
    var param_5: vec2<f32>;

    let _e38 = (*p);
    block = floor((_e38 / vec2<f32>(16f, 16f)));
    let _e41 = block;
    uv_noise = (_e41 / vec2<f32>(64f, 64f));
    let _e44 = uniforms.progress;
    let _e49 = uv_noise;
    uv_noise = (_e49 + (floor((vec2(_e44) * vec2<f32>(1200f, 3500f))) / vec2<f32>(64f, 64f)));
    let _e51 = uv_noise;
    let _e57 = uniforms.progress;
    let _e61 = uniforms.progress;
    dist = ((((fract(_e51) - vec2(0.5f)) * 0.3f) * (1f - _e57)) * smoothstep(0f, 0.05f, _e61));
    let _e64 = (*p);
    let _e65 = dist;
    red = (_e64 + (_e65 * 0.2f));
    let _e68 = (*p);
    let _e69 = dist;
    green = (_e68 + (_e69 * 0.3f));
    let _e72 = (*p);
    let _e73 = dist;
    blue = (_e72 + (_e73 * 0.5f));
    let _e76 = green;
    param = _e76;
    let _e77 = getFromColor((&param));
    let _e78 = green;
    param_1 = _e78;
    let _e79 = getToColor((&param_1));
    let _e81 = uniforms.progress;
    center = mix(_e77, _e79, vec4(_e81));
    let _e84 = red;
    param_2 = _e84;
    let _e85 = getFromColor((&param_2));
    let _e86 = red;
    param_3 = _e86;
    let _e87 = getToColor((&param_3));
    let _e89 = uniforms.progress;
    let _e94 = center[1u];
    let _e95 = blue;
    param_4 = _e95;
    let _e96 = getFromColor((&param_4));
    let _e97 = blue;
    param_5 = _e97;
    let _e98 = getToColor((&param_5));
    let _e100 = uniforms.progress;
    let _e105 = center[3u];
    return vec4<f32>(mix(_e85, _e87, vec4(_e89)).x, _e94, mix(_e96, _e98, vec4(_e100)).z, _e105);
}

fn main_1() {
    var param_6: vec2<f32>;

    let _e25 = _uv_1;
    param_6 = _e25;
    let _e26 = transition((&param_6));
    _fragColor = _e26;
    return;
}

@fragment 
fn main(@location(0) _uv: vec2<f32>) -> @location(0) vec4<f32> {
    _uv_1 = _uv;
    main_1();
    let _e3 = _fragColor;
    return _e3;
}
