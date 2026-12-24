// Shatter — WGSL, generated from https://github.com/gl-transitions/gl-transitions/blob/master/transitions/Shatter.glsl
// Author: lbl
// License: MIT
// Description: The outgoing image cracks like a pane of glass from an impact point, then its shards break loose from the impact outward, tumbling in 3D and falling away with gravity to reveal the incoming image behind
// Bindings and uniform layout: see the gl-transitions package README

struct Uniforms {
    progress: f32,
    ratio: f32,
    center: vec2<f32>,
    shards: f32,
    gravity: f32,
    seed: f32,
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

fn impact_u0028_() -> vec2<f32> {
    let _e99 = uniforms.center;
    let _e104 = uniforms.ratio;
    return (clamp(_e99, vec2(0f), vec2(1f)) * vec2<f32>(_e104, 1f));
}

fn flash(q: ptr<function, vec2<f32>>) -> f32 {
    var f: f32;
    var d: vec2<f32>;

    let _e102 = uniforms.progress;
    f = sin((3.1415927f * clamp((_e102 / 0.12f), 0f, 1f)));
    let _e107 = (*q);
    let _e108 = impact_u0028_();
    d = (_e107 - _e108);
    let _e110 = f;
    let _e112 = d;
    let _e113 = d;
    let _e117 = uniforms.progress;
    return ((0.6f * _e110) * exp((-(dot(_e112, _e113)) / (0.004f + (0.02f * _e117)))));
}

fn getToColor(uv: ptr<function, vec2<f32>>) -> vec4<f32> {
    let _e100 = (*uv)[0u];
    let _e102 = (*uv)[1u];
    let _e105 = textureSampleLevel(_to, _sampler, vec2<f32>(_e100, (1f - _e102)), 0f);
    return _e105;
}

fn side(q_1: ptr<function, vec2<f32>>, a: ptr<function, vec2<f32>>, b: ptr<function, vec2<f32>>) -> f32 {
    var d_1: vec2<f32>;

    let _e102 = (*b);
    let _e103 = (*a);
    d_1 = (_e102 - _e103);
    let _e106 = d_1[0u];
    let _e108 = (*q_1)[1u];
    let _e110 = (*a)[1u];
    let _e114 = d_1[1u];
    let _e116 = (*q_1)[0u];
    let _e118 = (*a)[0u];
    let _e122 = d_1;
    return (((_e106 * (_e108 - _e110)) - (_e114 * (_e116 - _e118))) / length(_e122));
}

fn triangleDist(q_2: ptr<function, vec2<f32>>, p0_: ptr<function, vec2<f32>>, p1_: ptr<function, vec2<f32>>, p2_: ptr<function, vec2<f32>>) -> f32 {
    var param: vec2<f32>;
    var param_1: vec2<f32>;
    var param_2: vec2<f32>;
    var param_3: vec2<f32>;
    var param_4: vec2<f32>;
    var param_5: vec2<f32>;
    var param_6: vec2<f32>;
    var param_7: vec2<f32>;
    var param_8: vec2<f32>;

    let _e111 = (*q_2);
    param = _e111;
    let _e112 = (*p0_);
    param_1 = _e112;
    let _e113 = (*p1_);
    param_2 = _e113;
    let _e114 = side((&param), (&param_1), (&param_2));
    let _e115 = (*q_2);
    param_3 = _e115;
    let _e116 = (*p1_);
    param_4 = _e116;
    let _e117 = (*p2_);
    param_5 = _e117;
    let _e118 = side((&param_3), (&param_4), (&param_5));
    let _e120 = (*q_2);
    param_6 = _e120;
    let _e121 = (*p2_);
    param_7 = _e121;
    let _e122 = (*p0_);
    param_8 = _e122;
    let _e123 = side((&param_6), (&param_7), (&param_8));
    return min(min(_e114, _e118), _e123);
}

fn rotate(v: ptr<function, vec3<f32>>, k: ptr<function, vec3<f32>>, c: ptr<function, f32>, s: ptr<function, f32>) -> vec3<f32> {
    let _e102 = (*v);
    let _e103 = (*c);
    let _e105 = (*k);
    let _e106 = (*v);
    let _e108 = (*s);
    let _e111 = (*k);
    let _e112 = (*k);
    let _e113 = (*v);
    let _e116 = (*c);
    return (((_e102 * _e103) + (cross(_e105, _e106) * _e108)) + ((_e111 * dot(_e112, _e113)) * (1f - _e116)));
}

fn getFromColor(uv_1: ptr<function, vec2<f32>>) -> vec4<f32> {
    let _e100 = (*uv_1)[0u];
    let _e102 = (*uv_1)[1u];
    let _e105 = textureSampleLevel(_from, _sampler, vec2<f32>(_e100, (1f - _e102)), 0f);
    return _e105;
}

fn releaseTime(mid: ptr<function, vec2<f32>>, dn: ptr<function, f32>, h: ptr<function, f32>, g: ptr<function, f32>, margin: ptr<function, f32>) -> f32 {
    var latest: f32;

    let _e105 = (*mid)[1u];
    let _e106 = (*margin);
    let _e109 = (*g);
    latest = max((0.98f - sqrt(((2f * (_e105 + _e106)) / _e109))), 0.04f);
    let _e114 = latest;
    let _e116 = (*dn);
    let _e119 = (*h);
    return (0.04f + ((_e114 - 0.04f) * ((0.8f * pow(_e116, 0.8f)) + (0.2f * _e119))));
}

fn hash32(p: ptr<function, vec2<f32>>) -> vec3<f32> {
    var p3_: vec3<f32>;

    let _e100 = (*p);
    p3_ = fract((_e100.xyx * vec3<f32>(0.1031f, 0.103f, 0.0973f)));
    let _e104 = p3_;
    let _e105 = p3_;
    let _e110 = p3_;
    p3_ = (_e110 + vec3(dot(_e104, (_e105.yxz + vec3(33.33f)))));
    let _e113 = p3_;
    let _e115 = p3_;
    let _e118 = p3_;
    return fract(((_e113.xxy + _e115.yzz) * _e118.zyx));
}

fn seedOffset_u0028_() -> vec2<f32> {
    let _e99 = uniforms.seed;
    return (vec2<f32>(37f, 17f) * floor(_e99));
}

fn diagonalUp(c_1: ptr<function, vec2<f32>>) -> bool {
    var param_9: vec2<f32>;

    let _e100 = (*c_1);
    let _e101 = seedOffset_u0028_();
    param_9 = ((_e100 + _e101) + vec2(0.5f));
    let _e105 = hash32((&param_9));
    return (_e105.z > 0.5f);
}

fn cellSize_u0028_() -> f32 {
    let _e99 = uniforms.shards;
    return (1f / clamp(_e99, 3f, 8f));
}

fn corner(p_1: ptr<function, vec2<f32>>) -> vec2<f32> {
    var param_10: vec2<f32>;

    let _e100 = (*p_1);
    let _e101 = (*p_1);
    let _e102 = seedOffset_u0028_();
    param_10 = (_e101 + _e102);
    let _e104 = hash32((&param_10));
    let _e111 = cellSize_u0028_();
    return ((_e100 + (((_e104.xy * 2f) - vec2(1f)) * 0.32f)) * _e111);
}

fn locate(q_3: ptr<function, vec2<f32>>) -> vec4<f32> {
    var c_2: vec2<f32>;
    var i: i32;
    var a_1: vec2<f32>;
    var param_11: vec2<f32>;
    var b_1: vec2<f32>;
    var param_12: vec2<f32>;
    var cc: vec2<f32>;
    var param_13: vec2<f32>;
    var d_2: vec2<f32>;
    var param_14: vec2<f32>;
    var param_15: vec2<f32>;
    var param_16: vec2<f32>;
    var param_17: vec2<f32>;
    var local: f32;
    var param_18: vec2<f32>;
    var param_19: vec2<f32>;
    var param_20: vec2<f32>;
    var param_21: vec2<f32>;
    var param_22: vec2<f32>;
    var param_23: vec2<f32>;
    var param_24: vec2<f32>;
    var param_25: vec2<f32>;
    var param_26: vec2<f32>;
    var param_27: vec2<f32>;
    var local_1: f32;
    var param_28: vec2<f32>;
    var param_29: vec2<f32>;
    var param_30: vec2<f32>;
    var param_31: vec2<f32>;
    var param_32: vec2<f32>;
    var param_33: vec2<f32>;
    var param_34: vec2<f32>;
    var up: bool;
    var param_35: vec2<f32>;
    var d0_: f32;
    var local_2: f32;
    var param_36: vec2<f32>;
    var param_37: vec2<f32>;
    var param_38: vec2<f32>;
    var param_39: vec2<f32>;
    var param_40: vec2<f32>;
    var param_41: vec2<f32>;
    var param_42: vec2<f32>;
    var param_43: vec2<f32>;
    var d1_: f32;
    var local_3: f32;
    var param_44: vec2<f32>;
    var param_45: vec2<f32>;
    var param_46: vec2<f32>;
    var param_47: vec2<f32>;
    var param_48: vec2<f32>;
    var param_49: vec2<f32>;
    var param_50: vec2<f32>;
    var param_51: vec2<f32>;

    let _e153 = (*q_3);
    let _e154 = cellSize_u0028_();
    c_2 = floor((_e153 / vec2(_e154)));
    i = 0i;
    loop {
        let _e158 = i;
        if (_e158 < 2i) {
            let _e160 = c_2;
            param_11 = _e160;
            let _e161 = corner((&param_11));
            a_1 = _e161;
            let _e162 = c_2;
            param_12 = (_e162 + vec2<f32>(1f, 0f));
            let _e164 = corner((&param_12));
            b_1 = _e164;
            let _e165 = c_2;
            param_13 = (_e165 + vec2(1f));
            let _e168 = corner((&param_13));
            cc = _e168;
            let _e169 = c_2;
            param_14 = (_e169 + vec2<f32>(0f, 1f));
            let _e171 = corner((&param_14));
            d_2 = _e171;
            let _e172 = (*q_3);
            param_15 = _e172;
            let _e173 = d_2;
            param_16 = _e173;
            let _e174 = a_1;
            param_17 = _e174;
            let _e175 = side((&param_15), (&param_16), (&param_17));
            if (_e175 < 0f) {
                local = -1f;
            } else {
                let _e177 = (*q_3);
                param_18 = _e177;
                let _e178 = b_1;
                param_19 = _e178;
                let _e179 = cc;
                param_20 = _e179;
                let _e180 = side((&param_18), (&param_19), (&param_20));
                local = select(0f, 1f, (_e180 < 0f));
            }
            let _e183 = local;
            let _e185 = c_2[0u];
            c_2[0u] = (_e185 + _e183);
            let _e188 = c_2;
            param_21 = _e188;
            let _e189 = corner((&param_21));
            a_1 = _e189;
            let _e190 = c_2;
            param_22 = (_e190 + vec2<f32>(1f, 0f));
            let _e192 = corner((&param_22));
            b_1 = _e192;
            let _e193 = c_2;
            param_23 = (_e193 + vec2(1f));
            let _e196 = corner((&param_23));
            cc = _e196;
            let _e197 = c_2;
            param_24 = (_e197 + vec2<f32>(0f, 1f));
            let _e199 = corner((&param_24));
            d_2 = _e199;
            let _e200 = (*q_3);
            param_25 = _e200;
            let _e201 = a_1;
            param_26 = _e201;
            let _e202 = b_1;
            param_27 = _e202;
            let _e203 = side((&param_25), (&param_26), (&param_27));
            if (_e203 < 0f) {
                local_1 = -1f;
            } else {
                let _e205 = (*q_3);
                param_28 = _e205;
                let _e206 = cc;
                param_29 = _e206;
                let _e207 = d_2;
                param_30 = _e207;
                let _e208 = side((&param_28), (&param_29), (&param_30));
                local_1 = select(0f, 1f, (_e208 < 0f));
            }
            let _e211 = local_1;
            let _e213 = c_2[1u];
            c_2[1u] = (_e213 + _e211);
            continue;
        } else {
            break;
        }
        continuing {
            let _e216 = i;
            i = (_e216 + 1i);
        }
    }
    let _e218 = c_2;
    param_31 = _e218;
    let _e219 = corner((&param_31));
    a_1 = _e219;
    let _e220 = c_2;
    param_32 = (_e220 + vec2<f32>(1f, 0f));
    let _e222 = corner((&param_32));
    b_1 = _e222;
    let _e223 = c_2;
    param_33 = (_e223 + vec2(1f));
    let _e226 = corner((&param_33));
    cc = _e226;
    let _e227 = c_2;
    param_34 = (_e227 + vec2<f32>(0f, 1f));
    let _e229 = corner((&param_34));
    d_2 = _e229;
    let _e230 = c_2;
    param_35 = _e230;
    let _e231 = diagonalUp((&param_35));
    up = _e231;
    let _e232 = up;
    if _e232 {
        let _e233 = (*q_3);
        param_36 = _e233;
        let _e234 = a_1;
        param_37 = _e234;
        let _e235 = b_1;
        param_38 = _e235;
        let _e236 = cc;
        param_39 = _e236;
        let _e237 = triangleDist((&param_36), (&param_37), (&param_38), (&param_39));
        local_2 = _e237;
    } else {
        let _e238 = (*q_3);
        param_40 = _e238;
        let _e239 = a_1;
        param_41 = _e239;
        let _e240 = b_1;
        param_42 = _e240;
        let _e241 = d_2;
        param_43 = _e241;
        let _e242 = triangleDist((&param_40), (&param_41), (&param_42), (&param_43));
        local_2 = _e242;
    }
    let _e243 = local_2;
    d0_ = _e243;
    let _e244 = up;
    if _e244 {
        let _e245 = (*q_3);
        param_44 = _e245;
        let _e246 = a_1;
        param_45 = _e246;
        let _e247 = cc;
        param_46 = _e247;
        let _e248 = d_2;
        param_47 = _e248;
        let _e249 = triangleDist((&param_44), (&param_45), (&param_46), (&param_47));
        local_3 = _e249;
    } else {
        let _e250 = (*q_3);
        param_48 = _e250;
        let _e251 = b_1;
        param_49 = _e251;
        let _e252 = cc;
        param_50 = _e252;
        let _e253 = d_2;
        param_51 = _e253;
        let _e254 = triangleDist((&param_48), (&param_49), (&param_50), (&param_51));
        local_3 = _e254;
    }
    let _e255 = local_3;
    d1_ = _e255;
    let _e256 = c_2;
    let _e257 = d1_;
    let _e258 = d0_;
    let _e261 = d0_;
    let _e262 = d1_;
    return vec4<f32>(_e256.x, _e256.y, select(0f, 1f, (_e257 > _e258)), abs(max(_e261, _e262)));
}

fn fallMargin_u0028_() -> f32 {
    let _e98 = cellSize_u0028_();
    return (0.1f + (1.5f * _e98));
}

fn reach_u0028_() -> f32 {
    var c_3: vec2<f32>;

    let _e99 = impact_u0028_();
    c_3 = _e99;
    let _e100 = c_3;
    let _e102 = uniforms.ratio;
    let _e104 = c_3;
    return length(max(_e100, (vec2<f32>(_e102, 1f) - _e104)));
}

fn transition(uv_2: ptr<function, vec2<f32>>) -> vec4<f32> {
    var s_1: f32;
    var a_2: vec2<f32>;
    var eye: vec3<f32>;
    var ray: vec3<f32>;
    var light: vec3<f32>;
    var halfway: vec3<f32>;
    var g_1: f32;
    var imp: vec2<f32>;
    var rch: f32;
    var margin_1: f32;
    var crackTime: f32;
    var pane: vec4<f32>;
    var paneDepth: f32;
    var here: vec4<f32>;
    var param_52: vec2<f32>;
    var hc: vec2<f32>;
    var ha: vec2<f32>;
    var param_53: vec2<f32>;
    var hb: vec2<f32>;
    var param_54: vec2<f32>;
    var hcc: vec2<f32>;
    var param_55: vec2<f32>;
    var hd: vec2<f32>;
    var param_56: vec2<f32>;
    var hup: bool;
    var param_57: vec2<f32>;
    var hcenter: vec2<f32>;
    var local_4: vec2<f32>;
    var local_5: vec2<f32>;
    var local_6: vec2<f32>;
    var hh: vec3<f32>;
    var param_58: vec2<f32>;
    var param_59: vec2<f32>;
    var param_60: f32;
    var param_61: f32;
    var param_62: f32;
    var param_63: f32;
    var col: vec4<f32>;
    var param_64: vec2<f32>;
    var crack: f32;
    var tilt: f32;
    var n: vec3<f32>;
    var param_65: vec3<f32>;
    var param_66: vec3<f32>;
    var param_67: f32;
    var param_68: f32;
    var line: f32;
    var t1_: f32;
    var t2_: f32;
    var c1_: vec4<f32>;
    var c2_: vec4<f32>;
    var a1_: f32;
    var a2_: f32;
    var shadow: f32;
    var look: vec2<f32>;
    var g0_: vec2<f32>;
    var rows: f32;
    var j0_: f32;
    var highest: f32;
    var raySq: f32;
    var ci: i32;
    var cd: vec2<f32>;
    var param_69: vec2<f32>;
    var ccc: vec2<f32>;
    var param_70: vec2<f32>;
    var ri: i32;
    var c_4: vec2<f32>;
    var ca: vec2<f32>;
    var cb: vec2<f32>;
    var param_71: vec2<f32>;
    var param_72: vec2<f32>;
    var up_1: bool;
    var param_73: vec2<f32>;
    var k_1: i32;
    var p0_1: vec2<f32>;
    var p1_1: vec2<f32>;
    var p2_1: vec2<f32>;
    var mid_1: vec2<f32>;
    var h1_: vec3<f32>;
    var param_74: vec2<f32>;
    var away: vec2<f32>;
    var dist: f32;
    var dn_1: f32;
    var e: f32;
    var param_75: vec2<f32>;
    var param_76: f32;
    var param_77: f32;
    var param_78: f32;
    var param_79: f32;
    var d0_1: vec2<f32>;
    var d1_1: vec2<f32>;
    var d2_: vec2<f32>;
    var size2_: f32;
    var near: f32;
    var vel: vec3<f32>;
    var pos: vec3<f32>;
    var missed: vec3<f32>;
    var unlit: vec3<f32>;
    var seen: bool;
    var lit: bool;
    var h2_: vec3<f32>;
    var param_80: vec2<f32>;
    var axis: vec3<f32>;
    var angle: f32;
    var cs: f32;
    var sn: f32;
    var n_1: vec3<f32>;
    var param_81: vec3<f32>;
    var param_82: vec3<f32>;
    var param_83: f32;
    var param_84: f32;
    var rel: f32;
    var den: f32;
    var t: f32;
    var q_4: vec2<f32>;
    var param_85: vec3<f32>;
    var param_86: vec3<f32>;
    var param_87: f32;
    var param_88: f32;
    var border: f32;
    var inside: f32;
    var param_89: vec2<f32>;
    var param_90: vec2<f32>;
    var param_91: vec2<f32>;
    var param_92: vec2<f32>;
    var ed: f32;
    var nf: vec3<f32>;
    var local_7: vec3<f32>;
    var col_1: vec4<f32>;
    var param_93: vec2<f32>;
    var glint: f32;
    var line_1: f32;
    var bevel: f32;
    var cover: f32;
    var lden: f32;
    var ts: f32;
    var qs: vec2<f32>;
    var param_94: vec3<f32>;
    var param_95: vec3<f32>;
    var param_96: f32;
    var param_97: f32;
    var eds: f32;
    var param_98: vec2<f32>;
    var param_99: vec2<f32>;
    var param_100: vec2<f32>;
    var param_101: vec2<f32>;
    var back: vec4<f32>;
    var param_102: vec2<f32>;
    var color: vec4<f32>;
    var param_103: vec2<f32>;
    var phi_989_: bool;

    let _e249 = cellSize_u0028_();
    s_1 = _e249;
    let _e251 = (*uv_2)[0u];
    let _e253 = uniforms.ratio;
    let _e256 = (*uv_2)[1u];
    a_2 = vec2<f32>((_e251 * _e253), _e256);
    let _e259 = uniforms.ratio;
    eye = vec3<f32>((0.5f * _e259), 0.5f, -2.5f);
    let _e262 = a_2;
    let _e266 = eye;
    ray = (vec3<f32>(_e262.x, _e262.y, 0f) - _e266);
    light = vec3<f32>(-0.29319772f, 0.46073928f, -0.8377078f);
    let _e268 = light;
    let _e269 = ray;
    halfway = normalize((_e268 - normalize(_e269)));
    let _e274 = uniforms.gravity;
    g_1 = (12f * clamp(_e274, 0.5f, 3f));
    let _e277 = impact_u0028_();
    imp = _e277;
    let _e278 = reach_u0028_();
    rch = _e278;
    let _e279 = fallMargin_u0028_();
    margin_1 = _e279;
    let _e280 = margin_1;
    let _e283 = g_1;
    crackTime = clamp((0.6f * (0.94f - sqrt(((2f * (1f + _e280)) / _e283)))), 0.05f, 0.22f);
    pane = vec4<f32>(0f, 0f, 0f, 0f);
    paneDepth = 1000000000f;
    let _e289 = a_2;
    param_52 = _e289;
    let _e290 = locate((&param_52));
    here = _e290;
    let _e291 = here;
    hc = _e291.xy;
    let _e293 = hc;
    param_53 = _e293;
    let _e294 = corner((&param_53));
    ha = _e294;
    let _e295 = hc;
    param_54 = (_e295 + vec2<f32>(1f, 0f));
    let _e297 = corner((&param_54));
    hb = _e297;
    let _e298 = hc;
    param_55 = (_e298 + vec2(1f));
    let _e301 = corner((&param_55));
    hcc = _e301;
    let _e302 = hc;
    param_56 = (_e302 + vec2<f32>(0f, 1f));
    let _e304 = corner((&param_56));
    hd = _e304;
    let _e305 = hc;
    param_57 = _e305;
    let _e306 = diagonalUp((&param_57));
    hup = _e306;
    let _e308 = here[2u];
    if (_e308 < 0.5f) {
        let _e310 = hup;
        if _e310 {
            let _e311 = ha;
            let _e312 = hb;
            let _e314 = hcc;
            local_5 = ((_e311 + _e312) + _e314);
        } else {
            let _e316 = ha;
            let _e317 = hb;
            let _e319 = hd;
            local_5 = ((_e316 + _e317) + _e319);
        }
        let _e321 = local_5;
        local_4 = _e321;
    } else {
        let _e322 = hup;
        if _e322 {
            let _e323 = ha;
            let _e324 = hcc;
            let _e326 = hd;
            local_6 = ((_e323 + _e324) + _e326);
        } else {
            let _e328 = hb;
            let _e329 = hcc;
            let _e331 = hd;
            local_6 = ((_e328 + _e329) + _e331);
        }
        let _e333 = local_6;
        local_4 = _e333;
    }
    let _e334 = local_4;
    hcenter = _e334;
    let _e335 = hc;
    let _e337 = here[2u];
    let _e341 = seedOffset_u0028_();
    param_58 = ((_e335 + (vec2<f32>(0.31f, 0.57f) * (_e337 + 1f))) + _e341);
    let _e343 = hash32((&param_58));
    hh = _e343;
    let _e344 = hcenter;
    hcenter = (_e344 / vec2(3f));
    let _e348 = uniforms.progress;
    let _e349 = hcenter;
    let _e350 = imp;
    let _e353 = rch;
    let _e356 = hcenter;
    param_59 = _e356;
    param_60 = clamp((length((_e349 - _e350)) / _e353), 0f, 1f);
    let _e358 = hh[0u];
    param_61 = _e358;
    let _e359 = g_1;
    param_62 = _e359;
    let _e360 = margin_1;
    param_63 = _e360;
    let _e361 = releaseTime((&param_59), (&param_60), (&param_61), (&param_62), (&param_63));
    if (_e348 < _e361) {
        let _e363 = (*uv_2);
        param_64 = _e363;
        let _e364 = getFromColor((&param_64));
        col = _e364;
        let _e366 = uniforms.progress;
        let _e367 = crackTime;
        let _e368 = a_2;
        let _e369 = imp;
        let _e373 = rch;
        crack = clamp(((_e366 - ((_e367 * length((_e368 - _e369))) / _e373)) / 0.03f), 0f, 1f);
        let _e378 = crack;
        let _e381 = hh[0u];
        tilt = ((0.06f * _e378) * (_e381 - 0.5f));
        let _e384 = hh;
        let _e387 = (_e384.yz - vec2(0.5f));
        let _e394 = tilt;
        let _e396 = tilt;
        param_65 = vec3<f32>(0f, 0f, -1f);
        param_66 = normalize((vec3<f32>(_e387.x, _e387.y, 0f) + vec3(0.0001f)));
        param_67 = cos(_e394);
        param_68 = sin(_e396);
        let _e398 = rotate((&param_65), (&param_66), (&param_67), (&param_68));
        n = _e398;
        let _e399 = n;
        let _e400 = light;
        let _e403 = light[2u];
        let _e407 = col;
        let _e409 = (_e407.xyz * (1f + (1.2f * (dot(_e399, _e400) + _e403))));
        col[0u] = _e409.x;
        col[1u] = _e409.y;
        col[2u] = _e409.z;
        let _e416 = crack;
        let _e418 = n;
        let _e419 = halfway;
        let _e425 = col[3u];
        let _e427 = col;
        let _e430 = (_e427.xyz + vec3((((_e416 * 0.35f) * pow(max(dot(_e418, _e419), 0f), 400f)) * _e425)));
        col[0u] = _e430.x;
        col[1u] = _e430.y;
        col[2u] = _e430.z;
        let _e437 = crack;
        let _e439 = here[3u];
        line = (_e437 * (1f - smoothstep(0f, 0.0025f, _e439)));
        let _e443 = col;
        let _e446 = col[3u];
        let _e448 = line;
        let _e451 = mix(_e443.xyz, (vec3<f32>(0.95f, 0.98f, 1f) * _e446), vec3((0.85f * _e448)));
        col[0u] = _e451.x;
        col[1u] = _e451.y;
        col[2u] = _e451.z;
        let _e458 = col;
        pane = _e458;
        paneDepth = 1f;
    }
    t1_ = 1000000000f;
    t2_ = 1000000000f;
    c1_ = vec4<f32>(0f, 0f, 0f, 0f);
    c2_ = vec4<f32>(0f, 0f, 0f, 0f);
    a1_ = 0f;
    a2_ = 0f;
    shadow = 0f;
    let _e459 = a_2;
    let _e461 = uniforms.progress;
    let _e463 = a_2;
    let _e464 = imp;
    let _e467 = rch;
    let _e471 = a_2;
    let _e472 = eye;
    let _e477 = uniforms.progress;
    look = ((_e459 - (((_e463 - _e464) * (0.06f * _e461)) / vec2(_e467))) - (((_e471 - _e472.xy) * 0.06f) * _e477));
    let _e480 = look;
    let _e481 = s_1;
    g0_ = (floor((_e480 / vec2(_e481))) - vec2(1f));
    let _e487 = s_1;
    rows = ceil((1f / _e487));
    let _e491 = g0_[1u];
    j0_ = max(_e491, -1f);
    let _e494 = g0_[1u];
    let _e495 = g_1;
    let _e498 = uniforms.progress;
    let _e501 = uniforms.progress;
    let _e504 = uniforms.progress;
    let _e507 = s_1;
    highest = (_e494 + min(10.5f, (4f + (((((0.5f * _e495) * _e498) * _e501) + (0.25f * _e504)) / _e507))));
    let _e512 = ray;
    let _e513 = ray;
    raySq = dot(_e512, _e513);
    ci = 0i;
    loop {
        let _e515 = ci;
        if (_e515 < 3i) {
            let _e518 = g0_[0u];
            let _e519 = ci;
            let _e522 = j0_;
            param_69 = vec2<f32>((_e518 + f32(_e519)), _e522);
            let _e524 = corner((&param_69));
            cd = _e524;
            let _e526 = g0_[0u];
            let _e527 = ci;
            let _e531 = j0_;
            param_70 = vec2<f32>(((_e526 + f32(_e527)) + 1f), _e531);
            let _e533 = corner((&param_70));
            ccc = _e533;
            ri = 0i;
            loop {
                let _e534 = ri;
                if (_e534 < 11i) {
                    let _e537 = g0_[0u];
                    let _e538 = ci;
                    let _e541 = j0_;
                    let _e542 = ri;
                    c_4 = vec2<f32>((_e537 + f32(_e538)), (_e541 + f32(_e542)));
                    let _e547 = c_4[1u];
                    let _e548 = rows;
                    let _e549 = (_e547 > _e548);
                    phi_989_ = _e549;
                    if !(_e549) {
                        let _e552 = c_4[1u];
                        let _e553 = highest;
                        phi_989_ = (_e552 > _e553);
                    }
                    let _e556 = phi_989_;
                    if _e556 {
                        break;
                    }
                    let _e557 = cd;
                    ca = _e557;
                    let _e558 = ccc;
                    cb = _e558;
                    let _e559 = c_4;
                    param_71 = (_e559 + vec2<f32>(0f, 1f));
                    let _e561 = corner((&param_71));
                    cd = _e561;
                    let _e562 = c_4;
                    param_72 = (_e562 + vec2(1f));
                    let _e565 = corner((&param_72));
                    ccc = _e565;
                    let _e566 = c_4;
                    param_73 = _e566;
                    let _e567 = diagonalUp((&param_73));
                    up_1 = _e567;
                    k_1 = 0i;
                    loop {
                        let _e568 = k_1;
                        if (_e568 < 2i) {
                            let _e570 = k_1;
                            let _e572 = up_1;
                            let _e575 = cb;
                            let _e576 = ca;
                            p0_1 = select(_e576, _e575, vec2(((_e570 == 1i) && !(_e572))));
                            let _e579 = k_1;
                            let _e581 = cb;
                            let _e582 = ccc;
                            p1_1 = select(_e582, _e581, vec2((_e579 == 0i)));
                            let _e585 = k_1;
                            let _e587 = up_1;
                            let _e589 = ccc;
                            let _e590 = cd;
                            p2_1 = select(_e590, _e589, vec2(((_e585 == 0i) && _e587)));
                            let _e593 = p0_1;
                            let _e594 = p1_1;
                            let _e596 = p2_1;
                            mid_1 = (((_e593 + _e594) + _e596) / vec2(3f));
                            let _e600 = c_4;
                            let _e601 = k_1;
                            let _e606 = seedOffset_u0028_();
                            param_74 = ((_e600 + (vec2<f32>(0.31f, 0.57f) * f32((_e601 + 1i)))) + _e606);
                            let _e608 = hash32((&param_74));
                            h1_ = _e608;
                            let _e609 = mid_1;
                            let _e610 = imp;
                            away = (_e609 - _e610);
                            let _e612 = away;
                            dist = length(_e612);
                            let _e614 = dist;
                            let _e615 = rch;
                            dn_1 = clamp((_e614 / _e615), 0f, 1f);
                            let _e619 = uniforms.progress;
                            let _e620 = mid_1;
                            param_75 = _e620;
                            let _e621 = dn_1;
                            param_76 = _e621;
                            let _e623 = h1_[0u];
                            param_77 = _e623;
                            let _e624 = g_1;
                            param_78 = _e624;
                            let _e625 = margin_1;
                            param_79 = _e625;
                            let _e626 = releaseTime((&param_75), (&param_76), (&param_77), (&param_78), (&param_79));
                            e = (_e619 - _e626);
                            let _e628 = e;
                            if (_e628 <= 0f) {
                                continue;
                            }
                            let _e630 = p0_1;
                            let _e631 = mid_1;
                            d0_1 = (_e630 - _e631);
                            let _e633 = p1_1;
                            let _e634 = mid_1;
                            d1_1 = (_e633 - _e634);
                            let _e636 = p2_1;
                            let _e637 = mid_1;
                            d2_ = (_e636 - _e637);
                            let _e639 = d0_1;
                            let _e640 = d0_1;
                            let _e642 = d1_1;
                            let _e643 = d1_1;
                            let _e645 = d2_;
                            let _e646 = d2_;
                            size2_ = max(dot(_e639, _e640), max(dot(_e642, _e643), dot(_e645, _e646)));
                            let _e651 = mid_1[1u];
                            let _e652 = g_1;
                            let _e654 = e;
                            let _e656 = e;
                            let _e660 = a_2[1u];
                            let _e663 = size2_;
                            let _e666 = e;
                            if (abs(((_e651 - (((0.5f * _e652) * _e654) * _e656)) - _e660)) > ((1.25f * sqrt(_e663)) + (0.36f * _e666))) {
                                continue;
                            }
                            let _e670 = dn_1;
                            near = (1f - _e670);
                            let _e672 = away;
                            let _e673 = dist;
                            let _e678 = h1_[1u];
                            let _e682 = near;
                            let _e684 = (((_e672 / vec2(max(_e673, 0.001f))) * (0.03f + (0.08f * _e678))) * (0.4f + _e682));
                            let _e685 = near;
                            let _e688 = h1_[2u];
                            vel = vec3<f32>(_e684.x, _e684.y, -((0.05f + ((0.2f * _e685) * _e688))));
                            let _e695 = mid_1;
                            let _e699 = vel;
                            let _e700 = e;
                            let _e703 = g_1;
                            let _e705 = e;
                            let _e707 = e;
                            pos = ((vec3<f32>(_e695.x, _e695.y, 0f) + (_e699 * _e700)) - vec3<f32>(0f, (((0.5f * _e703) * _e705) * _e707), 0f));
                            let _e712 = pos[1u];
                            let _e713 = s_1;
                            if ((_e712 + (1.5f * _e713)) < -0.05f) {
                                continue;
                            }
                            let _e717 = pos;
                            let _e718 = eye;
                            let _e720 = ray;
                            missed = cross((_e717 - _e718), _e720);
                            let _e722 = pos;
                            let _e723 = a_2;
                            let _e728 = light;
                            unlit = cross((_e722 - vec3<f32>(_e723.x, _e723.y, 0f)), _e728);
                            let _e730 = missed;
                            let _e731 = missed;
                            let _e733 = size2_;
                            let _e734 = raySq;
                            seen = (dot(_e730, _e731) < (_e733 * _e734));
                            let _e737 = unlit;
                            let _e738 = unlit;
                            let _e740 = size2_;
                            lit = (dot(_e737, _e738) < _e740);
                            let _e742 = seen;
                            let _e744 = lit;
                            if (!(_e742) && !(_e744)) {
                                continue;
                            }
                            let _e747 = c_4;
                            let _e748 = k_1;
                            let _e753 = seedOffset_u0028_();
                            param_80 = ((_e747 + (vec2<f32>(0.73f, 0.19f) * f32((_e748 + 1i)))) + _e753);
                            let _e755 = hash32((&param_80));
                            h2_ = _e755;
                            let _e757 = h2_[0u];
                            let _e760 = h2_[1u];
                            let _e763 = h2_[2u];
                            axis = normalize((vec3<f32>((_e757 - 0.5f), (_e760 - 0.5f), (0.3f * (_e763 - 0.5f))) + vec3(0.0001f)));
                            let _e771 = h2_[2u];
                            let _e775 = h2_[0u];
                            let _e779 = e;
                            angle = (((3f + (5f * _e771)) * select(1f, -1f, (_e775 < 0.5f))) * _e779);
                            let _e781 = angle;
                            cs = cos(_e781);
                            let _e783 = angle;
                            sn = sin(_e783);
                            param_81 = vec3<f32>(0f, 0f, -1f);
                            let _e785 = axis;
                            param_82 = _e785;
                            let _e786 = cs;
                            param_83 = _e786;
                            let _e787 = sn;
                            param_84 = _e787;
                            let _e788 = rotate((&param_81), (&param_82), (&param_83), (&param_84));
                            n_1 = _e788;
                            let _e789 = e;
                            rel = smoothstep(0f, 0.04f, _e789);
                            let _e791 = ray;
                            let _e792 = n_1;
                            den = dot(_e791, _e792);
                            let _e794 = pos;
                            let _e795 = eye;
                            let _e797 = n_1;
                            let _e799 = den;
                            let _e802 = den;
                            t = (dot((_e794 - _e795), _e797) / select(0.0001f, _e802, (abs(_e799) > 0.0001f)));
                            let _e805 = seen;
                            let _e806 = t;
                            let _e809 = t;
                            let _e810 = t2_;
                            let _e813 = t;
                            let _e814 = paneDepth;
                            if (((_e805 && (_e806 > 0f)) && (_e809 < _e810)) && (_e813 < _e814)) {
                                let _e817 = mid_1;
                                let _e818 = eye;
                                let _e819 = t;
                                let _e820 = ray;
                                let _e823 = pos;
                                let _e825 = sn;
                                param_85 = ((_e818 + (_e820 * _e819)) - _e823);
                                let _e827 = axis;
                                param_86 = _e827;
                                let _e828 = cs;
                                param_87 = _e828;
                                param_88 = -(_e825);
                                let _e829 = rotate((&param_85), (&param_86), (&param_87), (&param_88));
                                q_4 = (_e817 + _e829.xy);
                                let _e833 = q_4[0u];
                                let _e835 = uniforms.ratio;
                                let _e837 = q_4[0u];
                                let _e841 = q_4[1u];
                                let _e843 = q_4[1u];
                                border = min(min(_e833, (_e835 - _e837)), min(_e841, (1f - _e843)));
                                let _e847 = q_4;
                                param_89 = _e847;
                                let _e848 = p0_1;
                                param_90 = _e848;
                                let _e849 = p1_1;
                                param_91 = _e849;
                                let _e850 = p2_1;
                                param_92 = _e850;
                                let _e851 = triangleDist((&param_89), (&param_90), (&param_91), (&param_92));
                                inside = _e851;
                                let _e852 = inside;
                                let _e853 = border;
                                ed = min(_e852, _e853);
                                let _e855 = ed;
                                if (_e855 > 0f) {
                                    let _e857 = den;
                                    if (_e857 > 0f) {
                                        let _e859 = n_1;
                                        local_7 = -(_e859);
                                    } else {
                                        let _e861 = n_1;
                                        local_7 = _e861;
                                    }
                                    let _e862 = local_7;
                                    nf = _e862;
                                    let _e864 = q_4[0u];
                                    let _e866 = uniforms.ratio;
                                    let _e869 = q_4[1u];
                                    param_93 = vec2<f32>((_e864 / _e866), _e869);
                                    let _e871 = getFromColor((&param_93));
                                    col_1 = _e871;
                                    let _e872 = nf;
                                    let _e873 = light;
                                    let _e876 = light[2u];
                                    let _e880 = rel;
                                    let _e882 = col_1;
                                    let _e884 = (_e882.xyz * mix(1f, clamp((dot(_e872, _e873) / -(_e876)), 0.45f, 1.1f), _e880));
                                    col_1[0u] = _e884.x;
                                    col_1[1u] = _e884.y;
                                    col_1[2u] = _e884.z;
                                    let _e891 = nf;
                                    let _e892 = halfway;
                                    glint = max(dot(_e891, _e892), 0f);
                                    let _e895 = rel;
                                    let _e897 = glint;
                                    let _e901 = col_1[3u];
                                    let _e903 = col_1;
                                    let _e906 = (_e903.xyz + vec3((((_e895 * 0.3f) * pow(_e897, 60f)) * _e901)));
                                    col_1[0u] = _e906.x;
                                    col_1[1u] = _e906.y;
                                    col_1[2u] = _e906.z;
                                    let _e913 = inside;
                                    let _e917 = rel;
                                    line_1 = ((0.85f * (1f - smoothstep(0f, 0.0025f, _e913))) * (1f - _e917));
                                    let _e920 = rel;
                                    let _e922 = ed;
                                    let _e926 = glint;
                                    bevel = (((0.8f * _e920) * (1f - smoothstep(0f, 0.006f, _e922))) * (0.3f + (0.7f * pow(_e926, 6f))));
                                    let _e931 = col_1;
                                    let _e934 = col_1[3u];
                                    let _e936 = line_1;
                                    let _e937 = bevel;
                                    let _e940 = mix(_e931.xyz, (vec3<f32>(0.92f, 0.97f, 0.97f) * _e934), vec3(max(_e936, _e937)));
                                    col_1[0u] = _e940.x;
                                    col_1[1u] = _e940.y;
                                    col_1[2u] = _e940.z;
                                    let _e947 = ed;
                                    let _e949 = rel;
                                    cover = mix(1f, smoothstep(0f, 0.0024f, _e947), _e949);
                                    let _e951 = t;
                                    let _e952 = t1_;
                                    if (_e951 < _e952) {
                                        let _e954 = t1_;
                                        t2_ = _e954;
                                        let _e955 = c1_;
                                        c2_ = _e955;
                                        let _e956 = a1_;
                                        a2_ = _e956;
                                        let _e957 = t;
                                        t1_ = _e957;
                                        let _e958 = col_1;
                                        c1_ = _e958;
                                        let _e959 = cover;
                                        a1_ = _e959;
                                    } else {
                                        let _e960 = t;
                                        t2_ = _e960;
                                        let _e961 = col_1;
                                        c2_ = _e961;
                                        let _e962 = cover;
                                        a2_ = _e962;
                                    }
                                }
                            }
                            let _e963 = light;
                            let _e964 = n_1;
                            lden = dot(_e963, _e964);
                            let _e966 = pos;
                            let _e967 = a_2;
                            let _e972 = n_1;
                            let _e974 = lden;
                            let _e977 = lden;
                            ts = (dot((_e966 - vec3<f32>(_e967.x, _e967.y, 0f)), _e972) / select(0.0001f, _e977, (abs(_e974) > 0.0001f)));
                            let _e980 = lit;
                            let _e981 = ts;
                            if (_e980 && (_e981 > 0f)) {
                                let _e984 = mid_1;
                                let _e985 = a_2;
                                let _e989 = ts;
                                let _e990 = light;
                                let _e993 = pos;
                                let _e995 = sn;
                                param_94 = ((vec3<f32>(_e985.x, _e985.y, 0f) + (_e990 * _e989)) - _e993);
                                let _e997 = axis;
                                param_95 = _e997;
                                let _e998 = cs;
                                param_96 = _e998;
                                param_97 = -(_e995);
                                let _e999 = rotate((&param_94), (&param_95), (&param_96), (&param_97));
                                qs = (_e984 + _e999.xy);
                                let _e1002 = qs;
                                param_98 = _e1002;
                                let _e1003 = p0_1;
                                param_99 = _e1003;
                                let _e1004 = p1_1;
                                param_100 = _e1004;
                                let _e1005 = p2_1;
                                param_101 = _e1005;
                                let _e1006 = triangleDist((&param_98), (&param_99), (&param_100), (&param_101));
                                let _e1008 = qs[0u];
                                let _e1010 = uniforms.ratio;
                                let _e1012 = qs[0u];
                                let _e1016 = qs[1u];
                                let _e1018 = qs[1u];
                                eds = min(_e1006, min(min(_e1008, (_e1010 - _e1012)), min(_e1016, (1f - _e1018))));
                                let _e1023 = eds;
                                if (_e1023 > 0f) {
                                    let _e1025 = shadow;
                                    let _e1026 = rel;
                                    let _e1027 = ts;
                                    let _e1030 = eds;
                                    let _e1034 = ts;
                                    shadow = max(_e1025, (((_e1026 * smoothstep(0f, (0.004f + (0.08f * _e1027)), _e1030)) * 0.45f) * (1f - smoothstep(0.1f, 0.9f, _e1034))));
                                }
                            }
                            continue;
                        } else {
                            break;
                        }
                        continuing {
                            let _e1039 = k_1;
                            k_1 = (_e1039 + 1i);
                        }
                    }
                    continue;
                } else {
                    break;
                }
                continuing {
                    let _e1041 = ri;
                    ri = (_e1041 + 1i);
                }
            }
            continue;
        } else {
            break;
        }
        continuing {
            let _e1043 = ci;
            ci = (_e1043 + 1i);
        }
    }
    let _e1045 = (*uv_2);
    param_102 = _e1045;
    let _e1046 = getToColor((&param_102));
    back = _e1046;
    let _e1047 = shadow;
    let _e1049 = back;
    let _e1051 = (_e1049.xyz * (1f - _e1047));
    back[0u] = _e1051.x;
    back[1u] = _e1051.y;
    back[2u] = _e1051.z;
    let _e1058 = shadow;
    let _e1060 = pane;
    let _e1062 = (_e1060.xyz * (1f - _e1058));
    pane[0u] = _e1062.x;
    pane[1u] = _e1062.y;
    pane[2u] = _e1062.z;
    let _e1069 = paneDepth;
    if (_e1069 == 1f) {
        let _e1071 = pane;
        back = _e1071;
    }
    let _e1072 = c1_;
    let _e1073 = a1_;
    let _e1075 = c2_;
    let _e1076 = a2_;
    let _e1077 = a1_;
    let _e1082 = back;
    let _e1083 = a1_;
    let _e1085 = a2_;
    color = (((_e1072 * _e1073) + (_e1075 * min(_e1076, (1f - _e1077)))) + (_e1082 * max(((1f - _e1083) - _e1085), 0f)));
    let _e1090 = a_2;
    param_103 = _e1090;
    let _e1091 = flash((&param_103));
    let _e1093 = color[3u];
    let _e1095 = color;
    let _e1098 = (_e1095.xyz + vec3((_e1091 * _e1093)));
    color[0u] = _e1098.x;
    color[1u] = _e1098.y;
    color[2u] = _e1098.z;
    let _e1105 = color;
    return _e1105;
}

fn main_1() {
    var param_104: vec2<f32>;

    let _e99 = _uv_1;
    param_104 = _e99;
    let _e100 = transition((&param_104));
    _fragColor = _e100;
    return;
}

@fragment 
fn main(@location(0) _uv: vec2<f32>) -> @location(0) vec4<f32> {
    _uv_1 = _uv;
    main_1();
    let _e3 = _fragColor;
    return _e3;
}
