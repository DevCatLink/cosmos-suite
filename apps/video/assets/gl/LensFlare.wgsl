// LensFlare — WGSL, generated from https://github.com/gl-transitions/gl-transitions/blob/master/transitions/LensFlare.glsl
// Author: gre
// License: MIT
// Description: A bright light sweeps across the frame and flares the lens: a long thin horizontal streak, a glowing core and a trail of colored ghost reflections; at its peak the incoming image spreads out from the light under its glare
// Bindings and uniform layout: see the gl-transitions package README

struct Uniforms {
    progress: f32,
    ratio: f32,
    angle: f32,
    height: f32,
    intensity: f32,
    color: vec3<f32>,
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

fn highlight(c: ptr<function, vec4<f32>>) -> vec3<f32> {
    var lum: f32;

    let _e69 = (*c);
    lum = dot(_e69.xyz, vec3<f32>(0.2126f, 0.7152f, 0.0722f));
    let _e72 = (*c);
    let _e74 = lum;
    return (_e72.xyz * smoothstep(0.55f, 0.95f, _e74));
}

fn mirror(v: ptr<function, vec2<f32>>) -> vec2<f32> {
    let _e68 = (*v);
    let _e69 = vec2(2f);
    return (vec2(1f) - abs((vec2(1f) - (_e68 - (floor((_e68 / _e69)) * _e69)))));
}

fn getToColor(uv: ptr<function, vec2<f32>>) -> vec4<f32> {
    let _e69 = (*uv)[0u];
    let _e71 = (*uv)[1u];
    let _e74 = textureSampleLevel(_to, _sampler, vec2<f32>(_e69, (1f - _e71)), 0f);
    return _e74;
}

fn premultiplied(c_1: ptr<function, vec4<f32>>) -> vec4<f32> {
    let _e68 = (*c_1);
    let _e71 = (*c_1)[3u];
    let _e72 = (_e68.xyz * _e71);
    let _e74 = (*c_1)[3u];
    return vec4<f32>(_e72.x, _e72.y, _e72.z, _e74);
}

fn getFromColor(uv_1: ptr<function, vec2<f32>>) -> vec4<f32> {
    let _e69 = (*uv_1)[0u];
    let _e71 = (*uv_1)[1u];
    let _e74 = textureSampleLevel(_from, _sampler, vec2<f32>(_e69, (1f - _e71)), 0f);
    return _e74;
}

fn frame(st: ptr<function, vec2<f32>>, m: ptr<function, f32>) -> vec4<f32> {
    var param: vec2<f32>;
    var param_1: vec4<f32>;
    var param_2: vec2<f32>;
    var param_3: vec4<f32>;
    var param_4: vec2<f32>;
    var param_5: vec4<f32>;
    var param_6: vec2<f32>;
    var param_7: vec4<f32>;

    let _e77 = (*m);
    if (_e77 <= 0f) {
        let _e79 = (*st);
        param = _e79;
        let _e80 = getFromColor((&param));
        param_1 = _e80;
        let _e81 = premultiplied((&param_1));
        return _e81;
    }
    let _e82 = (*m);
    if (_e82 >= 1f) {
        let _e84 = (*st);
        param_2 = _e84;
        let _e85 = getToColor((&param_2));
        param_3 = _e85;
        let _e86 = premultiplied((&param_3));
        return _e86;
    }
    let _e87 = (*st);
    param_4 = _e87;
    let _e88 = getFromColor((&param_4));
    param_5 = _e88;
    let _e89 = premultiplied((&param_5));
    let _e90 = (*st);
    param_6 = _e90;
    let _e91 = getToColor((&param_6));
    param_7 = _e91;
    let _e92 = premultiplied((&param_7));
    let _e93 = (*m);
    return mix(_e89, _e92, vec4(_e93));
}

fn transition(uv_2: ptr<function, vec2<f32>>) -> vec4<f32> {
    var p: f32;
    var env: f32;
    var peak: f32;
    var aspect: vec2<f32>;
    var q: vec2<f32>;
    var r: f32;
    var dir: vec2<f32>;
    var normal: vec2<f32>;
    var t: f32;
    var travel: f32;
    var along: f32;
    var src: vec2<f32>;
    var d: vec2<f32>;
    var dist: f32;
    var k: f32;
    var cut: f32;
    var s: f32;
    var soft: f32;
    var reach: f32;
    var front: f32;
    var m_1: f32;
    var base: vec4<f32>;
    var param_8: vec2<f32>;
    var param_9: f32;
    var ax: f32;
    var ay: f32;
    var thin: f32;
    var wide: f32;
    var tint: vec3<f32>;
    var streak: vec3<f32>;
    var core: vec3<f32>;
    var ghosts: vec3<f32>;
    var i: i32;
    var fi: f32;
    var f: f32;
    var g: vec2<f32>;
    var size: f32;
    var gd: f32;
    var disc: f32;
    var hue: vec3<f32>;
    var bloom: vec3<f32>;
    var radius: f32;
    var i_1: i32;
    var fi_1: f32;
    var a: f32;
    var rr: f32;
    var o: vec2<f32>;
    var param_10: vec2<f32>;
    var param_11: vec2<f32>;
    var param_12: f32;
    var param_13: vec4<f32>;
    var glare: vec3<f32>;
    var light: vec3<f32>;
    var c_2: vec3<f32>;

    let _e123 = uniforms.progress;
    p = _e123;
    let _e124 = p;
    let _e126 = p;
    env = ((4f * _e124) * (1f - _e126));
    let _e129 = env;
    peak = pow(_e129, 24f);
    let _e132 = uniforms.ratio;
    aspect = vec2<f32>(_e132, 1f);
    let _e134 = (*uv_2);
    let _e137 = aspect;
    q = ((_e134 - vec2(0.5f)) * _e137);
    let _e140 = uniforms.angle;
    r = radians(_e140);
    let _e142 = r;
    let _e144 = r;
    dir = vec2<f32>(cos(_e142), -(sin(_e144)));
    let _e149 = dir[1u];
    let _e152 = dir[0u];
    normal = vec2<f32>(-(_e149), _e152);
    let _e154 = p;
    t = (_e154 - 0.5f);
    let _e157 = dir[0u];
    let _e160 = uniforms.ratio;
    let _e163 = dir[1u];
    travel = ((0.5f * ((abs(_e157) * _e160) + abs(_e163))) + 0.3f);
    let _e168 = travel;
    let _e169 = t;
    let _e172 = t;
    let _e174 = t;
    along = ((_e168 * (2f * _e169)) * (0.55f + ((1.8f * _e172) * _e174)));
    let _e178 = dir;
    let _e179 = along;
    let _e181 = normal;
    let _e183 = uniforms.height;
    src = ((_e178 * _e179) + (_e181 * _e183));
    let _e186 = q;
    let _e187 = src;
    d = (_e186 - _e187);
    let _e189 = d;
    dist = length(_e189);
    let _e192 = uniforms.intensity;
    let _e193 = env;
    k = (_e192 * _e193);
    let _e196 = uniforms.intensity;
    cut = mix(0.2f, 0.06f, clamp(_e196, 0f, 1f));
    let _e199 = p;
    let _e201 = cut;
    let _e203 = cut;
    s = clamp((((_e199 - 0.5f) + _e201) / (2f * _e203)), 0f, 1f);
    soft = 0.3f;
    let _e207 = aspect;
    let _e210 = src;
    let _e213 = soft;
    reach = (((0.5f * length(_e207)) + length(_e210)) + _e213);
    let _e215 = s;
    let _e216 = reach;
    let _e217 = soft;
    front = (_e215 * (_e216 + _e217));
    let _e220 = front;
    let _e221 = front;
    let _e222 = soft;
    let _e224 = dist;
    m_1 = smoothstep(_e220, (_e221 - _e222), _e224);
    let _e226 = (*uv_2);
    param_8 = _e226;
    let _e227 = m_1;
    param_9 = _e227;
    let _e228 = frame((&param_8), (&param_9));
    base = _e228;
    let _e230 = d[0u];
    ax = abs(_e230);
    let _e233 = d[1u];
    ay = abs(_e233);
    let _e235 = ay;
    let _e239 = ax;
    thin = (exp((-(_e235) * 140f)) * exp((-(_e239) * 0.7f)));
    let _e244 = ay;
    let _e248 = ax;
    wide = (exp((-(_e244) * 30f)) * exp((-(_e248) * 1.6f)));
    let _e254 = uniforms.color;
    tint = _e254;
    let _e255 = thin;
    let _e256 = tint;
    let _e257 = ax;
    let _e262 = wide;
    let _e264 = tint;
    streak = (((mix(vec3<f32>(1f, 1f, 1f), _e256, vec3(smoothstep(0f, 0.3f, _e257))) * _e255) + (_e264 * (0.5f * _e262))) * 3f);
    let _e268 = dist;
    let _e270 = dist;
    let _e276 = tint;
    let _e279 = dist;
    core = (((vec3<f32>(1f, 0.97f, 0.92f) * exp(((-(_e268) * _e270) * 600f))) * 3f) + ((mix(vec3<f32>(1f, 1f, 1f), _e276, vec3(0.5f)) * exp((-(_e279) * 7f))) * 0.6f));
    ghosts = vec3<f32>(0f, 0f, 0f);
    i = 0i;
    loop {
        let _e286 = i;
        if (_e286 < 6i) {
            let _e288 = i;
            fi = f32(_e288);
            let _e290 = fi;
            let _e293 = fi;
            f = ((-0.45f + (0.42f * _e290)) + (0.08f * sin((_e293 * 2.3f))));
            let _e298 = src;
            let _e300 = f;
            g = (-(_e298) * _e300);
            let _e302 = fi;
            size = (0.025f + (0.06f * fract(((_e302 * 0.618f) + 0.2f))));
            let _e308 = q;
            let _e309 = g;
            let _e312 = size;
            gd = (length((_e308 - _e309)) / _e312);
            let _e314 = gd;
            let _e316 = gd;
            disc = (smoothstep(1f, 0.8f, _e314) * (0.35f + (0.65f * smoothstep(0.4f, 0.95f, _e316))));
            let _e321 = tint;
            let _e322 = fi;
            hue = mix(_e321, vec3<f32>(1f, 0.65f, 0.35f), vec3(fract((_e322 * 0.53f))));
            let _e327 = hue;
            let _e328 = fi;
            hue = mix(_e327, vec3<f32>(0.5f, 1f, 0.6f), vec3((step(4.5f, _e328) * 0.6f)));
            let _e333 = disc;
            let _e334 = hue;
            let _e337 = ghosts;
            ghosts = (_e337 + ((_e334 * _e333) * 0.45f));
            continue;
        } else {
            break;
        }
        continuing {
            let _e339 = i;
            i = (_e339 + 1i);
        }
    }
    bloom = vec3<f32>(0f, 0f, 0f);
    let _e341 = peak;
    if (_e341 > 0.001f) {
        let _e343 = env;
        radius = (0.06f * _e343);
        i_1 = 0i;
        loop {
            let _e345 = i_1;
            if (_e345 < 12i) {
                let _e347 = i_1;
                fi_1 = f32(_e347);
                let _e349 = fi_1;
                a = (_e349 * 2.39996f);
                let _e351 = radius;
                let _e352 = fi_1;
                rr = (_e351 * sqrt(((_e352 + 0.5f) / 12f)));
                let _e357 = a;
                let _e359 = a;
                let _e362 = rr;
                let _e364 = aspect;
                o = ((vec2<f32>(cos(_e357), sin(_e359)) * _e362) / _e364);
                let _e366 = (*uv_2);
                let _e367 = o;
                param_10 = (_e366 + _e367);
                let _e369 = mirror((&param_10));
                param_11 = _e369;
                let _e370 = m_1;
                param_12 = _e370;
                let _e371 = frame((&param_11), (&param_12));
                param_13 = _e371;
                let _e372 = highlight((&param_13));
                let _e373 = bloom;
                bloom = (_e373 + _e372);
                continue;
            } else {
                break;
            }
            continuing {
                let _e375 = i_1;
                i_1 = (_e375 + 1i);
            }
        }
        let _e377 = bloom;
        bloom = (_e377 / vec3(12f));
    }
    let _e380 = tint;
    let _e383 = peak;
    let _e385 = dist;
    glare = ((mix(vec3<f32>(1f, 1f, 1f), _e380, vec3(0.5f)) * _e383) * (0.45f + (2.2f * exp((-(_e385) * 3f)))));
    let _e392 = k;
    let _e393 = streak;
    let _e394 = core;
    let _e396 = ghosts;
    let _e400 = uniforms.intensity;
    let _e401 = bloom;
    let _e403 = peak;
    let _e405 = glare;
    light = ((((_e393 + _e394) + _e396) * _e392) + ((((_e401 * 2.5f) * _e403) + _e405) * _e400));
    let _e409 = light;
    light = (vec3(1f) - exp(-(_e409)));
    let _e414 = base;
    let _e416 = light;
    let _e418 = base[3u];
    let _e421 = base;
    let _e423 = light;
    c_2 = ((_e414.xyz + (_e416 * _e418)) - (_e421.xyz * _e423));
    let _e427 = base[3u];
    if (_e427 <= 0f) {
        return vec4<f32>(0f, 0f, 0f, 0f);
    }
    let _e429 = c_2;
    let _e431 = base[3u];
    let _e436 = clamp((_e429 / vec3(_e431)), vec3(0f), vec3(1f));
    let _e438 = base[3u];
    return vec4<f32>(_e436.x, _e436.y, _e436.z, _e438);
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
