// Editelier render passes (D5, D20). Spaces:
//   source Y'CbCr / R'G'B'  --input transform-->  display-linear Rec.709 (BT.1886, gamma 2.4)
//   --inverse DRT (SDR) / inverse OETF-EOTF (HLG, PQ)-->  scene-linear Rec.709 (clip scene, f16)
//   --grade (Fix -> Look -> Film, D20/D24)-->  scene-linear  --DRT-->  display-linear (clip out)
//   --compositor (fit, titles)-->  canvas (display-linear, f16)  --output-->  Rec.709 code values.
// SDR sources keep their code values through a neutral grade (A-COL-01).
// The file is split at `//#name` markers; each module is the common part plus one section.

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

// ---- tone curve (DRT): clean-room invertible rational sigmoid on max(R,G,B), ratio-preserving.
// f(x) = x (1 + x / W^2) / (1 + x) maps scene [0, W] onto display [0, 1]; W = 8 (+3 stops).
const DRT_W2: f32 = 64.0;

fn drt_curve(x: f32) -> f32 {
    return x * (1.0 + x / DRT_W2) / (1.0 + x);
}

// Exact inverse, in the cancellation-free form.
fn drt_curve_inv(y: f32) -> f32 {
    let a = 1.0 - y;
    return 2.0 * y / (a + sqrt(a * a + 4.0 * y / DRT_W2));
}

fn scale_norm(c: vec3<f32>, f: f32) -> vec3<f32> {
    let n = max(c.r, max(c.g, c.b));
    if (n <= 0.0) {
        return c;
    }
    return c * (f / n);
}

// Oklab (Bjorn Ottosson's published matrices), from linear Rec.709.
fn cbrt3(v: vec3<f32>) -> vec3<f32> {
    return sign(v) * pow(abs(v), vec3<f32>(1.0 / 3.0));
}

fn to_oklab(c: vec3<f32>) -> vec3<f32> {
    let lms = cbrt3(vec3<f32>(
        dot(vec3<f32>(0.4122214708, 0.5363325363, 0.0514459929), c),
        dot(vec3<f32>(0.2119034982, 0.6806995451, 0.1073969566), c),
        dot(vec3<f32>(0.0883024619, 0.2817188376, 0.6299787005), c),
    ));
    return vec3<f32>(
        dot(vec3<f32>(0.2104542553, 0.7936177850, -0.0040720468), lms),
        dot(vec3<f32>(1.9779984951, -2.4285922050, 0.4505937099), lms),
        dot(vec3<f32>(0.0259040371, 0.7827717662, -0.8086757660), lms),
    );
}

fn from_oklab(lab: vec3<f32>) -> vec3<f32> {
    let l = vec3<f32>(
        dot(vec3<f32>(1.0, 0.3963377774, 0.2158037573), lab),
        dot(vec3<f32>(1.0, -0.1055613458, -0.0638541728), lab),
        dot(vec3<f32>(1.0, -0.0894841775, -1.2914855480), lab),
    );
    let lms = l * l * l;
    return vec3<f32>(
        dot(vec3<f32>(4.0767416621, -3.3077115913, 0.2309699292), lms),
        dot(vec3<f32>(-1.2684380046, 2.6097574011, -0.3413193965), lms),
        dot(vec3<f32>(-0.0041960863, -0.7034186147, 1.7076147010), lms),
    );
}

// Path to white: past a start norm n0, chroma is compressed toward the achromatic axis at
// constant Oklab hue (chroma scaled at fixed L, then max(R,G,B) restored), so bright saturated
// values bleach instead of clipping neon. Kept chroma 1 / (1 + k s^2), s = stops above n0.
// SDR starts at W: the inverse DRT never produces a scene norm above W, so a neutral SDR round
// trip stays exact (A-COL-01) and only grades that push past W bleach. HDR and log sources have no
// inverse to honour and start at their reference white (PTW_HDR_N0).
const PTW_K: f32 = 0.15;
const PTW_SDR_N0: f32 = 8.0;
const PTW_HDR_N0: f32 = 2.0;

// Oklab chroma times `a` at the same L and hue, then rescaled to the input's max(R,G,B).
fn chroma_scale(d: vec3<f32>, a: f32) -> vec3<f32> {
    let lab = to_oklab(d);
    return scale_norm(from_oklab(vec3<f32>(lab.x, lab.yz * a)), max(d.r, max(d.g, d.b)));
}

fn inverse_drt(display: vec3<f32>) -> vec3<f32> {
    let n = clamp(max(display.r, max(display.g, display.b)), 0.0, 1.0);
    return scale_norm(display, drt_curve_inv(n));
}

fn drt(scene: vec3<f32>, n0: f32) -> vec3<f32> {
    let n = max(scene.r, max(scene.g, scene.b));
    let d = scale_norm(scene, drt_curve(clamp(n, 0.0, 8.0)));
    if (n > n0) {
        let st = log2(n / n0);
        return chroma_scale(d, 1.0 / (1.0 + PTW_K * st * st));
    }
    return d;
}

// BT.1886 with Lw = 1, Lb = 0: code value <-> display light (sign-preserving on the way in).
fn to_display_linear(v: vec3<f32>) -> vec3<f32> {
    return sign(v) * pow(abs(v), vec3<f32>(2.4));
}

fn to_code(l: vec3<f32>) -> vec3<f32> {
    return pow(clamp(l, vec3<f32>(0.0), vec3<f32>(1.0)), vec3<f32>(1.0 / 2.4));
}

// Display uv -> stored uv for EXIF orientation `o`.
fn orient_uv(d: vec2<f32>, o: u32) -> vec2<f32> {
    switch o {
        case 2u: { return vec2<f32>(1.0 - d.x, d.y); }
        case 3u: { return 1.0 - d; }
        case 4u: { return vec2<f32>(d.x, 1.0 - d.y); }
        case 5u: { return d.yx; }
        case 6u: { return vec2<f32>(d.y, 1.0 - d.x); }
        case 7u: { return 1.0 - d.yx; }
        case 8u: { return vec2<f32>(1.0 - d.y, d.x); }
        default: { return d; }
    }
}

@vertex fn vs_full(@builtin(vertex_index) i: u32) -> VsOut {
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    var o: VsOut;
    o.pos = vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
    o.uv = vec2<f32>(p.x, 1.0 - p.y);
    return o;
}

//#clip
struct ClipU {
    // Y'CbCr -> R'G'B' matrix coefficients.
    kr: f32,
    kb: f32,
    // Sample -> code value on the 8-bit scale (255 for 8-bit, 65535/256 for P010).
    code_scale: f32,
    // 0 = limited range, 1 = full range.
    full_range: f32,
    // 0 = Y'CbCr planes (a = Y, b = CbCr), 1 = R'G'B'A texture (a, straight alpha).
    mode: u32,
    // 0 = SDR (BT.1886 + inverse DRT), 1 = HLG, 2 = PQ, 3 = Apple Log (BT.2020 primaries).
    transfer: u32,
    // 1 = the media's input LUT (camera log -> Rec.709, D28) runs on the code values first; its
    // output is SDR display (transfer is 0 then).
    input_lut: u32,
    _pad2: u32,
};

@group(0) @binding(0) var tex_a: texture_2d<f32>;
@group(0) @binding(1) var tex_b: texture_2d<f32>;
@group(0) @binding(2) var samp: sampler;
@group(0) @binding(3) var<uniform> clip_u: ClipU;
// Input LUT (lut.wgsl layout); dummies when clip_u.input_lut is 0 (never read then).
@group(0) @binding(4) var in_lut_cube: texture_3d<f32>;
@group(0) @binding(5) var in_lut_info: texture_2d<f32>;

// HLG inverse OETF (BT.2100): signal -> scene light, 1 = peak.
fn hlg_inv_oetf(v: vec3<f32>) -> vec3<f32> {
    let a = 0.17883277;
    let b = 0.28466892;
    let c = 0.55991073;
    let lo = v * v / 3.0;
    let hi = (exp((v - c) / a) + b) / 12.0;
    return select(hi, lo, v <= vec3<f32>(0.5));
}

// PQ EOTF (ST 2084): signal -> display light, 1 = 10000 cd/m2.
fn pq_eotf(v: vec3<f32>) -> vec3<f32> {
    let p = pow(v, vec3<f32>(1.0 / 78.84375));
    return pow(max(p - 0.8359375, vec3<f32>(0.0)) / (18.8515625 - 18.6875 * p), vec3<f32>(1.0 / 0.1593017578125));
}

// Apple Log inverse (Apple Log Profile White Paper, 2023): signal -> scene light, 0.18 = mid grey.
fn apple_log_inv(p: vec3<f32>) -> vec3<f32> {
    let r0 = -0.05641088;
    let rt = 0.01;
    let c = 47.28711236;
    let b = 0.00964052;
    let g = 0.08550479;
    let beta = 0.69336945;
    let pt = c * (rt - r0) * (rt - r0);
    let hi = exp2((p - beta) / g) - b;
    let lo = sqrt(max(p, vec3<f32>(0.0)) / c) + r0;
    return select(lo, hi, p >= vec3<f32>(pt));
}

// Linear BT.2020 -> linear Rec.709 primaries (HDR and log sources).
fn bt2020_to_709(c: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(
        dot(vec3<f32>(1.6605, -0.5876, -0.0728), c),
        dot(vec3<f32>(-0.1246, 1.1329, -0.0083), c),
        dot(vec3<f32>(-0.0182, -0.1006, 1.1187), c),
    );
}

fn ycbcr_to_rgb(y: f32, cb: f32, cr: f32) -> vec3<f32> {
    let kr = clip_u.kr;
    let kb = clip_u.kb;
    let kg = 1.0 - kr - kb;
    let r = y + 2.0 * (1.0 - kr) * cr;
    let b = y + 2.0 * (1.0 - kb) * cb;
    let g = (y - kr * r - kb * b) / kg;
    return vec3<f32>(r, g, b);
}

// Float stills (D27) are scene-linear Rec.709 already: kept as they are, headroom above 1
// included, negatives clipped.
fn linear_still_in(c: vec3<f32>) -> vec3<f32> {
    return max(c, vec3<f32>(0.0));
}

// Input pass, at source size: source -> input transform -> scene-linear, straight alpha.
@fragment fn fs_clip(in: VsOut) -> @location(0) vec4<f32> {
    return clip_scene(in);
}

struct ClipOut {
    @location(0) scene: vec4<f32>,
    @location(1) out: vec4<f32>,
};

// Neutral grade fused into the input pass (no second full-res pass): the scene as fs_clip, plus
// what fs_grade makes of it with no flags (DRT of the f16-rounded scene, premultiplied).
@fragment fn fs_clip_neutral(in: VsOut) -> ClipOut {
    let s = clip_scene(in);
    let q = f16_round(s);
    let n0 = select(PTW_HDR_N0, PTW_SDR_N0, clip_u.transfer == 0u);
    return ClipOut(s, vec4<f32>(drt(q.rgb, n0) * q.a, q.a));
}

// What the grade reads back from the f16 scene texture.
fn f16_round(s: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(unpack2x16float(pack2x16float(s.rg)), unpack2x16float(pack2x16float(s.ba)));
}

fn clip_scene(in: VsOut) -> vec4<f32> {
    let a = textureSample(tex_a, samp, in.uv);
    let b = textureSample(tex_b, samp, in.uv);
    var code = a.rgb;
    var alpha = a.a;
    if (clip_u.mode == 0u) {
        let s = clip_u.code_scale;
        let yc = a.r * s;
        let cc = b.rg * s;
        alpha = 1.0;
        if (clip_u.full_range > 0.5) {
            code = ycbcr_to_rgb(yc / 255.0, (cc.r - 128.0) / 255.0, (cc.g - 128.0) / 255.0);
        } else {
            code = ycbcr_to_rgb((yc - 16.0) / 219.0, (cc.r - 128.0) / 224.0, (cc.g - 128.0) / 224.0);
        }
    }
    if (clip_u.input_lut != 0u) {
        code = clamp(lut_apply(in_lut_cube, in_lut_info, code), vec3<f32>(0.0), vec3<f32>(1.0));
    }
    var scene: vec3<f32>;
    if (clip_u.transfer == 1u) {
        // HLG reference white (75 % signal, BT.2408) -> 1.
        scene = max(bt2020_to_709(hlg_inv_oetf(max(code, vec3<f32>(0.0)))), vec3<f32>(0.0)) / 0.26502;
    } else if (clip_u.transfer == 2u) {
        // PQ reference white 203 cd/m2 (BT.2408) -> 1.
        scene = max(bt2020_to_709(pq_eotf(clamp(code, vec3<f32>(0.0), vec3<f32>(1.0)))), vec3<f32>(0.0)) * (10000.0 / 203.0);
    } else if (clip_u.transfer == 3u) {
        scene = max(bt2020_to_709(apple_log_inv(code)), vec3<f32>(0.0));
    } else if (clip_u.transfer == 4u) {
        scene = linear_still_in(code);
    } else {
        scene = inverse_drt(to_display_linear(code));
    }
    return vec4<f32>(scene, alpha);
}

//#quad
struct QuadU {
    // NDC rect: x0, y0 (bottom), x1, y1 (top).
    rect: vec4<f32>,
    // Premultiplied display-linear tint (titles).
    tint: vec4<f32>,
    // fs_quad: 0 = premultiplied RGBA texture (clips), 1 = coverage mask in .r (titles),
    // 2 = premultiplied RGBA times tint.a (clips with opacity).
    // fs_out: 1 = the target is an sRGB format (the hardware re-encodes, so pre-decode).
    mode: u32,
    // vs_quad: EXIF orientation code of the sampled texture (0/1 = as stored).
    orient: u32,
    _pad1: u32,
    _pad2: u32,
    // Layer transform: scale * (cos, -sin) of the clockwise rotation, offset (NDC).
    xf: vec4<f32>,
    // Pivot (NDC), canvas aspect w/h, 1 = apply xf (0 keeps the rect exactly).
    pivot: vec4<f32>,
    // Crop/straighten/pan-zoom (D27, `crop_uv`): display uv = crop_c.xy + crop_m (corner - 0.5)
    // with crop_m as rows (x, y; z, w); crop_c.z = 1 when on.
    crop_m: vec4<f32>,
    crop_c: vec4<f32>,
};

@group(0) @binding(0) var quad_tex: texture_2d<f32>;
@group(0) @binding(1) var quad_samp: sampler;
@group(0) @binding(2) var<uniform> quad_u: QuadU;

@vertex fn vs_quad(@builtin(vertex_index) i: u32) -> VsOut {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 0.0), vec2<f32>(0.0, 1.0),
        vec2<f32>(0.0, 1.0), vec2<f32>(1.0, 0.0), vec2<f32>(1.0, 1.0),
    );
    let c = corners[i];
    let r = quad_u.rect;
    var o: VsOut;
    // uv.y = 0 is the top edge (texture space).
    var p = vec2<f32>(mix(r.x, r.z, c.x), mix(r.w, r.y, c.y));
    if (quad_u.pivot.w > 0.5) {
        // Rotate and scale in square (canvas-pixel-proportional) units about the pivot.
        let asp = vec2<f32>(quad_u.pivot.z, 1.0);
        let d = (p - quad_u.pivot.xy) * asp;
        let m = quad_u.xf;
        p = vec2<f32>(m.x * d.x - m.y * d.y, m.y * d.x + m.x * d.y) / asp + quad_u.pivot.xy + m.zw;
    }
    o.pos = vec4<f32>(p, 0.0, 1.0);
    o.uv = orient_uv(crop_uv(c), quad_u.orient);
    return o;
}

// Display uv of quad corner `c` (0..1, y down): the whole picture, or the framed window.
fn crop_uv(c: vec2<f32>) -> vec2<f32> {
    if (quad_u.crop_c.z < 0.5) {
        return c;
    }
    let d = c - 0.5;
    let m = quad_u.crop_m;
    return quad_u.crop_c.xy + vec2<f32>(m.x * d.x + m.y * d.y, m.z * d.x + m.w * d.y);
}

@fragment fn fs_quad(in: VsOut) -> @location(0) vec4<f32> {
    let s = textureSample(quad_tex, quad_samp, in.uv);
    if (quad_u.mode == 1u) {
        return quad_u.tint * s.r;
    }
    if (quad_u.mode == 2u) {
        return s * quad_u.tint.a;
    }
    return s;
}

fn srgb_eotf(v: vec3<f32>) -> vec3<f32> {
    let lo = v / 12.92;
    let hi = pow((v + 0.055) / 1.055, vec3<f32>(2.4));
    return select(hi, lo, v <= vec3<f32>(0.04045));
}

// Output: canvas -> Rec.709 code values (preview surface or RGBA8 readback).
@fragment fn fs_out(in: VsOut) -> @location(0) vec4<f32> {
    var code = to_code(textureSample(quad_tex, quad_samp, in.uv).rgb);
    if (quad_u.mode == 1u) {
        code = srgb_eotf(code);
    }
    return vec4<f32>(code, 1.0);
}

//#nv12
// Canvas -> NV12, BT.709 limited range, 4 bytes per u32. One invocation = a 4x2 pixel block:
// two luma words and one CbCr word (two chroma pairs, 2x2 box in code-value space).
struct Nv12U {
    width: u32,
    height: u32,
    // Bytes per output row (>= width; 256-aligned for texture copies).
    pitch: u32,
    _pad1: u32,
};

@group(0) @binding(0) var nv_src: texture_2d<f32>;
@group(0) @binding(1) var<storage, read_write> nv_out: array<u32>;
@group(0) @binding(2) var<uniform> nv_u: Nv12U;

fn code_at(x: u32, y: u32) -> vec3<f32> {
    return to_code(textureLoad(nv_src, vec2<u32>(x, y), 0).rgb);
}

fn luma(c: vec3<f32>) -> f32 {
    return 0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b;
}

fn byte(v: f32) -> u32 {
    return u32(clamp(floor(v + 0.5), 0.0, 255.0));
}

@compute @workgroup_size(8, 8) fn cs_nv12(@builtin(global_invocation_id) id: vec3<u32>) {
    let w = nv_u.width;
    let h = nv_u.height;
    if (id.x * 4u >= w || id.y * 2u >= h) {
        return;
    }
    let x0 = id.x * 4u;
    let y0 = id.y * 2u;
    for (var row = 0u; row < 2u; row++) {
        var word = 0u;
        for (var i = 0u; i < 4u; i++) {
            let y = byte(16.0 + 219.0 * luma(code_at(x0 + i, y0 + row)));
            word = word | (y << (8u * i));
        }
        nv_out[((y0 + row) * nv_u.pitch + x0) / 4u] = word;
    }
    var uv_word = 0u;
    for (var pair = 0u; pair < 2u; pair++) {
        let x = x0 + pair * 2u;
        let c = (code_at(x, y0) + code_at(x + 1u, y0) + code_at(x, y0 + 1u) + code_at(x + 1u, y0 + 1u)) * 0.25;
        let yl = luma(c);
        let cb = byte(128.0 + (c.b - yl) / 1.8556 * 224.0);
        let cr = byte(128.0 + (c.r - yl) / 1.5748 * 224.0);
        uv_word = uv_word | (cb << (16u * pair)) | (cr << (16u * pair + 8u));
    }
    nv_out[(nv_u.pitch * (h + id.y) + x0) / 4u] = uv_word;
}

//#grade
// Per-clip grade, one fused pass (D20, D24, D28): scene-linear -> Fix -> wheels -> Look -> Film ->
// DRT -> (creative LUT) -> RGB/luma curves -> output code-value ops -> display-linear,
// premultiplied. Built from a core `ResolvedGrade` (grade.rs).
struct GradeU {
    // Fix: 2^EV x white balance (CAT02 von Kries), rows.
    m0: vec4<f32>,
    m1: vec4<f32>,
    m2: vec4<f32>,
    // contrast, pivot (ACEScct), toe, shoulder.
    tone: vec4<f32>,
    // sat, vibrance, skin protect, halation threshold (scene-linear luminance).
    col: vec4<f32>,
    // Oklab a/b offsets: shadows (xy), highlights (zw).
    split: vec4<f32>,
    // split balance, display aspect, path-to-white start norm (PTW_*_N0), -.
    split2: vec4<f32>,
    // mono weights (rgb), -.
    mixw: vec4<f32>,
    // black lift rgb, white cap (output code values, 0..1).
    lift: vec4<f32>,
    // halation, bloom, grain, grain size (output pixels).
    film: vec4<f32>,
    // vignette, matte aspect, creative LUT strength, before/after split (display x; left of it
    // is the source).
    film2: vec4<f32>,
    // Wheels (D28): ASC CDL slope, offset, power on u = (ACEScct - CCT_BLACK) / CCT_SPAN, then
    // the log wheels' ACEScct offsets (shadow, mid, high). .w: the same for luminance (each
    // wheel's ring, its Rec.709-weighted mean), which the result's luma is held to.
    w_slope: vec4<f32>,
    w_offset: vec4<f32>,
    w_power: vec4<f32>,
    w_shadow: vec4<f32>,
    w_mid: vec4<f32>,
    w_high: vec4<f32>,
    // flag bits, frame index, inverse orientation code, -.
    flags: vec4<u32>,
};

const F_FIX: u32 = 1u;
const F_LOOK: u32 = 2u;
const F_GLOW: u32 = 4u;
const F_VIGNETTE: u32 = 8u;
const F_LIFT: u32 = 16u;
const F_GRAIN: u32 = 32u;
const F_MATTE: u32 = 64u;
const F_MONO: u32 = 128u;
const F_SKIN_VIEW: u32 = 256u;
const F_WHEELS: u32 = 512u;
const F_TONE: u32 = 1024u;
const F_HUE: u32 = 2048u;
const F_LUT: u32 = 4096u;

@group(0) @binding(0) var g_src: texture_2d<f32>;
@group(0) @binding(1) var g_samp: sampler;
@group(0) @binding(2) var<uniform> gu: GradeU;
@group(0) @binding(3) var g_glow: texture_2d<f32>;
@group(0) @binding(4) var g_grain: texture_2d<f32>;
// Baked curves (curves.rs), Rgba16Float, CURVE_W wide: row 0 = tone r, g, b, luma (x = output
// code value), row 1 = lum-vs-sat in .x (x = Oklab L), row 2 = hue vs hue/sat/lum in .xyz over
// the first 360 texels (one per degree, wraps).
@group(0) @binding(5) var g_curves: texture_2d<f32>;
const CURVE_W: f32 = 1024.0;
// Creative LUT (lut.wgsl layout); dummies without F_LUT (never read then).
@group(0) @binding(6) var g_lut_cube: texture_3d<f32>;
@group(0) @binding(7) var g_lut_info: texture_2d<f32>;

fn fix(c: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(dot(gu.m0.xyz, c), dot(gu.m1.xyz, c), dot(gu.m2.xyz, c));
}

fn luma709(c: vec3<f32>) -> f32 {
    return dot(vec3<f32>(0.2126, 0.7152, 0.0722), c);
}

// ACEScct (Academy S-2016-001, Apache-2.0; see THIRD_PARTY_NOTICES.md): linear <-> log grading
// space. vec4: the tone curve runs on rgb and luminance in one go.
fn lin_to_cct(x: vec4<f32>) -> vec4<f32> {
    let lo = 10.5402377416545 * x + 0.0729055341958355;
    let hi = (log2(max(x, vec4<f32>(1e-10))) + 9.72) / 17.52;
    return select(hi, lo, x <= vec4<f32>(0.0078125));
}

fn cct_to_lin(y: vec4<f32>) -> vec4<f32> {
    let lo = (y - 0.0729055341958355) / 10.5402377416545;
    let hi = exp2(min(y, vec4<f32>(1.468)) * 17.52 - 9.72);
    return select(hi, lo, y <= vec4<f32>(0.155251141552511));
}

// Soft skin qualifier in OKLCh (R06 4.2): hue 55 +-25 deg feathered, chroma 0.02-0.15, not
// near black or far above white (scene-linear L). Above L 1.2 (bright SDR highlights, sunlit HDR
// skin) chroma is read relative to L: Oklab chroma grows with intensity, and the absolute gate
// left lit faces unprotected.
fn skin_mask(l: f32, ab: vec2<f32>) -> f32 {
    let c = length(ab);
    // Angle to hue 55 deg: (cos, sin) = (0.57357644, 0.81915204).
    let dh = degrees(acos(clamp(dot(ab, vec2<f32>(0.57357644, 0.81915204)) / max(c, 1e-6), -1.0, 1.0)));
    let wh = 1.0 - smoothstep(15.0, 35.0, dh);
    let cn = c * 1.2 / max(l, 1.2);
    let wc = smoothstep(0.01, 0.03, cn) * (1.0 - smoothstep(0.13, 0.18, cn));
    let wl = smoothstep(0.1, 0.25, l) * (1.0 - smoothstep(2.2, 3.0, l));
    return wh * wc * wl;
}

// A 0..1 curve row at x, hardware-filtered (texel i holds x = i / (CURVE_W - 1)).
fn curve_at(x: f32, row: f32) -> vec4<f32> {
    let u = (clamp(x, 0.0, 1.0) * (CURVE_W - 1.0) + 0.5) / CURVE_W;
    return textureSampleLevel(g_curves, g_samp, vec2<f32>(u, (row + 0.5) / 3.0), 0.0);
}

// Hue vs hue shift (deg), sat (x), lum at hue h (deg), lerped between whole degrees with wrap.
fn hue_curves(h: f32) -> vec3<f32> {
    let i = floor(h);
    let k = u32(max(i, 0.0)) % 360u;
    let a = textureLoad(g_curves, vec2<u32>(k, 2u), 0).xyz;
    let b = textureLoad(g_curves, vec2<u32>((k + 1u) % 360u, 2u), 0).xyz;
    return mix(a, b, h - i);
}

// RGB then luma curves on output code values (display-referred, after the DRT); luma moves all
// three channels by the same amount (Rec.709 Y').
fn tone_curves(code: vec3<f32>) -> vec3<f32> {
    let c = vec3<f32>(curve_at(code.r, 0.0).x, curve_at(code.g, 0.0).y, curve_at(code.b, 0.0).z);
    let y = luma709(c);
    return c + (curve_at(y, 0.0).w - y);
}

// Creative LUT (D28) on display code values after the DRT; its strength (film2.z) mixes in
// ACEScct of the linearised values (1 = the LUT exactly, 0 never gets here).
fn creative_lut(code: vec3<f32>) -> vec3<f32> {
    let graded = clamp(lut_apply(g_lut_cube, g_lut_info, code), vec3<f32>(0.0), vec3<f32>(1.0));
    let s = gu.film2.z;
    if (s == 1.0) {
        return graded;
    }
    let a = lin_to_cct(vec4<f32>(to_display_linear(code), 0.0));
    let b = lin_to_cct(vec4<f32>(to_display_linear(graded), 0.0));
    return to_code(cct_to_lin(mix(a, b, s)).rgb);
}

// Tone in ACEScct: contrast around the pivot, then toe (below) / shoulder (above) as
// d * e^(k s d), clamped where it would stop being monotonic.
fn tone(x: vec4<f32>) -> vec4<f32> {
    let p = gu.tone.y;
    var d = (lin_to_cct(x) - p) * gu.tone.x;
    let s = select(vec4<f32>(-gu.tone.z), vec4<f32>(gu.tone.w), d > vec4<f32>(0.0));
    d = d * exp(max(s * 1.5 * d, vec4<f32>(-0.9)));
    return max(cct_to_lin(p + d), vec4<f32>(0.0));
}

// Half per channel (film-like, contrast adds saturation), half on luminance (ratio and hue
// preserving), so a contrasty look doesn't also push skin and reds far past its own sat. Near
// black the result keeps its luminance but takes the source's own colour: there contrast drops the
// weaker channels to 0 before the strongest, and a dark grey with a trace of red came out red.
fn toned(lin_in: vec3<f32>) -> vec3<f32> {
    let y_in = max(luma709(lin_in), 1e-6);
    let t = tone(vec4<f32>(lin_in, y_in));
    let m = mix(t.rgb, lin_in * (t.w / y_in), 0.5);
    if (t.w >= y_in) {
        return m;
    }
    return mix(lin_in * (luma709(m) / y_in), m, smoothstep(0.005, 0.03, y_in));
}

// The skin-protect mask of a linear colour.
fn skin_of(lin: vec3<f32>) -> f32 {
    let lab = to_oklab(lin);
    return skin_mask(lab.x, lab.yz);
}

// ACEScct of scene black (linear 0) and the span up to the DRT's scene white (W = 8): the CDL
// works on u = 0 at black, 1 at white, so lift holds white and gain holds black (core `Wheels`).
const CCT_BLACK: f32 = 0.0729055341958355;
const CCT_SPAN: f32 = 0.6531219;
// Log wheel range masks: below the tone stage's pivot (toe side) shadows, above (shoulder side)
// highlights, each fading to the mids over this much ACEScct (about 3.5 stops).
const LOG_RANGE: f32 = 0.2;

// Colour wheels (D28) in ACEScct, never skin-protected. The rgb result is rescaled to the luma
// the rings alone give (.w), so a puck moves colour, not Rec.709 luma.
fn wheels(lin: vec3<f32>) -> vec3<f32> {
    var c = lin_to_cct(vec4<f32>(lin, luma709(lin)));
    let u = max((c - CCT_BLACK) / CCT_SPAN * gu.w_slope + gu.w_offset, vec4<f32>(0.0));
    c = pow(u, gu.w_power) * CCT_SPAN + CCT_BLACK;
    let d = c.w - gu.tone.y;
    let wh = smoothstep(0.0, LOG_RANGE, d);
    let ws = smoothstep(0.0, LOG_RANGE, -d);
    c += gu.w_shadow * ws + gu.w_mid * (1.0 - ws - wh) + gu.w_high * wh;
    let t = cct_to_lin(max(c, vec4<f32>(CCT_BLACK)));
    let y = luma709(t.rgb);
    return select(t.rgb, t.rgb * (t.w / y), y > 1e-6);
}

fn look(lin_in: vec3<f32>) -> vec3<f32> {
    let lin = toned(lin_in);

    // Colour in OKLCh.
    let lab = to_oklab(lin);
    var l = lab.x;
    var c = length(lab.yz);
    var h = degrees(atan2(lab.z, lab.y));
    h = select(h, h + 360.0, h < 0.0);
    // Skin before the tone stage stays skin: contrast adds chroma, and a strong look pushed the lit
    // side of a face out of the mask and coloured it in full.
    var skin = skin_mask(l, lab.yz);
    if (gu.tone.x > 1.0) {
        skin = max(skin, skin_of(lin_in));
    }
    let keep = 1.0 - skin * gu.col.z;
    // Hue vs hue shift / sat / lum, and lum-vs-sat folded into the sat multiplier.
    var band = vec3<f32>(0.0, 1.0, 0.0);
    if ((gu.flags.x & F_HUE) != 0u) {
        band = hue_curves(h);
        band.y *= curve_at(l, 1.0).x;
    }
    l *= 1.0 + band.z * 0.6 * smoothstep(0.0, 0.15, c);
    h += band.x * keep;
    var gain = 1.0 + (gu.col.x * band.y - 1.0) * keep;
    if ((gu.flags.x & F_MONO) != 0u) {
        // A mono look's saturation is not a push to protect: skin goes grey with the rest.
        gain = gu.col.x * (1.0 + (band.y - 1.0) * keep);
        let lm = cbrt3(vec3<f32>(dot(gu.mixw.xyz, lin))).x;
        l = mix(lm, l, clamp(gu.col.x, 0.0, 1.0));
    }
    c *= max(gain, 0.0);
    c *= max(1.0 + gu.col.y * max(1.0 - c / 0.3, 0.0) * (1.0 - skin), 0.0);
    // Chroma boosts fade out near black, where a source's chroma is mostly noise and quantisation
    // steps: pushing it there makes coloured blotches.
    let c_in = length(lab.yz);
    c = select(c, mix(c_in, c, smoothstep(0.05, 0.16, l)), c > c_in);
    // Split tone: Oklab offsets weighted by luminance; balance moves the crossover.
    let x = 0.6 + 0.3 * gu.split2.x;
    let wh = smoothstep(x - 0.35, x + 0.35, l);
    let ws = (1.0 - wh) * smoothstep(0.0, 0.2, l);
    let hr = radians(h);
    // A tint on low-chroma skin turns its hue far more than a band shift does: protect it twice.
    let ab = c * vec2<f32>(cos(hr), sin(hr)) + (gu.split.xy * ws + gu.split.zw * wh) * keep * keep;
    var rgb = from_oklab(vec3<f32>(l, ab));
    // Out of gamut: pull toward the pixel's luminance until no channel is negative.
    let y = max(luma709(rgb), 0.0);
    let lo = min(rgb.r, min(rgb.g, rgb.b));
    if (lo < 0.0) {
        rgb = y + (rgb - y) * (y / max(y - lo, 1e-6));
    }
    return max(rgb, vec3<f32>(0.0));
}

// Soft-knee energy above the halation/bloom threshold.
fn glow_energy(l: f32) -> f32 {
    let t = gu.col.w;
    let k = 0.5 * t;
    let q = clamp(l - t + k, 0.0, 2.0 * k);
    return max(q * q / (4.0 * k), l - t);
}

// PCG3D hash -> [0, 1).
fn hash3(v0: vec3<u32>) -> vec3<f32> {
    var v = v0 * 1664525u + 1013904223u;
    v.x += v.y * v.z;
    v.y += v.z * v.x;
    v.z += v.x * v.y;
    v = v ^ (v >> vec3<u32>(16u));
    v.x += v.y * v.z;
    v.y += v.z * v.x;
    v.z += v.x * v.y;
    return vec3<f32>(v >> vec3<u32>(8u)) / 16777216.0;
}

// Grain cells, one texel each, hashed once per frame: x = shared (luminance) noise, yzw = per
// channel (shared part = the mean of three uniforms, per channel = each one's deviation from
// it), stored as n / 4 + 0.5 for Rgba8Unorm.
@fragment fn fs_grain(in: VsOut) -> @location(0) vec4<f32> {
    let a = hash3(vec3<u32>(vec2<u32>(in.pos.xy), gu.flags.y)) * 2.0 - 1.0;
    let m = (a.x + a.y + a.z) / 3.0;
    return vec4<f32>(m * 1.7, a - m) * 0.25 + 0.5;
}

// Value noise over the grain cells with smoothstep weights: one bilinear tap placed at the
// smoothstepped offset does the four-cell blend (hashing per output pixel was the film layer's
// biggest cost on Xe-LP).
fn grain_noise(px: vec2<f32>) -> vec4<f32> {
    let q = px / gu.film.w;
    let i = floor(q);
    let f = q - i;
    let u = f * f * (3.0 - 2.0 * f);
    let uv = (i + u + 0.5) / vec2<f32>(textureDimensions(g_grain));
    return (textureSampleLevel(g_grain, g_samp, uv, 0.0) - 0.5) * 4.0;
}

@fragment fn fs_grade(in: VsOut) -> @location(0) vec4<f32> {
    let src = textureSample(g_src, g_samp, in.uv);
    let glow = textureSample(g_glow, g_samp, in.uv);
    return grade_px(src, glow, in.uv, in.pos.xy);
}

// The grade of one scene-linear pixel (straight alpha) at clip uv / pixel position `pos`.
fn grade_px(src: vec4<f32>, glow: vec4<f32>, uv: vec2<f32>, pos: vec2<f32>) -> vec4<f32> {
    let f = gu.flags.x;
    let duv = orient_uv(uv, gu.flags.z);
    if (duv.x < gu.film2.w) {
        return vec4<f32>(drt(src.rgb, gu.split2.z) * src.a, src.a);
    }
    var lin = src.rgb;
    if ((f & F_FIX) != 0u) {
        lin = fix(lin);
    }
    let fixed = lin;
    if ((f & F_WHEELS) != 0u) {
        lin = wheels(lin);
    }
    let look_in = lin;
    if ((f & F_LOOK) != 0u) {
        lin = look(lin);
    }
    if ((f & F_GLOW) != 0u) {
        // Halation only outside the bright source (an edge effect), red -> orange as it builds.
        let inside = clamp(glow_energy(luma709(fixed)), 0.0, 1.0);
        // Saturating: an HDR sky or lamp has many times the energy of an SDR white, and an
        // unbounded mask painted faces near it solid red.
        let hal = glow.a / (1.0 + glow.a) * (1.0 - inside);
        let tint = mix(vec3<f32>(1.0, 0.16, 0.04), vec3<f32>(1.0, 0.45, 0.12), clamp(hal, 0.0, 1.0));
        lin += gu.film.x * 0.8 * hal * tint + gu.film.y * 0.6 * glow.rgb;
    }
    if ((f & F_VIGNETTE) != 0u) {
        let q = (duv - 0.5) * 2.0;
        let r2 = dot(q, q) * 0.5;
        lin *= exp2(-gu.film2.x * 2.5 * r2 * r2);
    }
    var out = drt(lin, gu.split2.z);
    if ((f & (F_LIFT | F_GRAIN | F_TONE | F_LUT)) != 0u) {
        var code = to_code(out);
        if ((f & F_LUT) != 0u) {
            code = creative_lut(code);
        }
        if ((f & F_TONE) != 0u) {
            code = tone_curves(code);
        }
        if ((f & F_LIFT) != 0u) {
            code = gu.lift.xyz + code * (gu.lift.w - gu.lift.xyz);
        }
        if ((f & F_GRAIN) != 0u) {
            // Luminance-weighted (peak in the mids), mostly shared across channels.
            let n = grain_noise(pos);
            let y = luma709(code);
            let amp = gu.film.z * 0.07 * (0.15 + 3.4 * y * (1.0 - y));
            code += amp * (n.x + 0.3 * n.yzw);
        }
        out = to_display_linear(clamp(code, vec3<f32>(0.0), vec3<f32>(1.0)));
    }
    if ((f & F_MATTE) != 0u) {
        let a = gu.split2.y;
        let m = gu.film2.y;
        let bar = select(abs(duv.x - 0.5) * 2.0 > m / a, abs(duv.y - 0.5) * 2.0 > a / m, m > a);
        if (bar) {
            out = vec3<f32>(0.0);
        }
    }
    if ((f & F_SKIN_VIEW) != 0u && gu.col.z > 0.0) {
        // "Show protected area" (preview only): lavender zebra over the masked pixels.
        // As look() masks it: after the tone stage, and before it when contrast is raised.
        var m = skin_of(look_in);
        if ((f & F_LOOK) != 0u) {
            m = max(select(0.0, m, gu.tone.x > 1.0), skin_of(toned(look_in)));
        }
        let stripe = select(0.0, 1.0, ((u32(pos.x + pos.y) / 4u) & 1u) == 0u);
        out = mix(out, vec3<f32>(0.37, 0.28, 0.73), m * (0.35 + 0.4 * stripe));
    }
    return vec4<f32>(out * src.a, src.a);
}

// Glow pyramid (halation and bloom share it): prefilter (4x4 box) at 1/2, box down to 1/32, tent
// up with a blend constant (the radius), all scene-linear. rgb = bloom energy, a = halation mask.
@fragment fn fs_prefilter(in: VsOut) -> @location(0) vec4<f32> {
    let t = 1.0 / vec2<f32>(textureDimensions(g_src));
    var acc = vec4<f32>(0.0);
    for (var k = 0u; k < 4u; k++) {
        let o = vec2<f32>(f32(k & 1u), f32(k >> 1u)) * 2.0 - 1.0;
        let c = fix(textureSampleLevel(g_src, g_samp, in.uv + o * t, 0.0).rgb);
        let l = luma709(c);
        let e = glow_energy(l);
        acc += vec4<f32>(c * (e / max(l, 1e-4)), e);
    }
    return acc * 0.25;
}

@fragment fn fs_down(in: VsOut) -> @location(0) vec4<f32> {
    let t = 1.0 / vec2<f32>(textureDimensions(g_src));
    var acc = vec4<f32>(0.0);
    for (var k = 0u; k < 4u; k++) {
        let o = vec2<f32>(f32(k & 1u), f32(k >> 1u)) * 2.0 - 1.0;
        acc += textureSampleLevel(g_src, g_samp, in.uv + o * t, 0.0);
    }
    return acc * 0.25;
}

@fragment fn fs_up(in: VsOut) -> @location(0) vec4<f32> {
    let t = 1.0 / vec2<f32>(textureDimensions(g_src));
    var acc = vec4<f32>(0.0);
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let w = f32((2 - abs(x)) * (2 - abs(y)));
            acc += w * textureSampleLevel(g_src, g_samp, in.uv + vec2<f32>(f32(x), f32(y)) * t, 0.0);
        }
    }
    return acc / 16.0;
}

//#transition
// Two graded layers (canvas-size, display-linear, premultiplied) blended in linear light; the
// CPU reference is `transition_pixel` in lib.rs. Drawn over the canvas (premultiplied blend).
struct TransU {
    // 0 dissolve, 1 dip to black, 2 dip to white, 3 wipe from the left, 4 wipe from the right.
    kind: u32,
    progress: f32,
    // Wipe edge half-width in canvas widths.
    soft: f32,
    _pad: f32,
};

@group(0) @binding(0) var tr_a: texture_2d<f32>;
@group(0) @binding(1) var tr_b: texture_2d<f32>;
@group(0) @binding(2) var<uniform> tr_u: TransU;

@fragment fn fs_transition(in: VsOut) -> @location(0) vec4<f32> {
    let px = vec2<i32>(in.pos.xy);
    let a = textureLoad(tr_a, px, 0);
    let b = textureLoad(tr_b, px, 0);
    let p = tr_u.progress;
    let k = tr_u.kind;
    if (k == 1u || k == 2u) {
        let c = select(vec4<f32>(0.0, 0.0, 0.0, 1.0), vec4<f32>(1.0), k == 2u);
        if (p < 0.5) {
            return a * (1.0 - 2.0 * p) + c * (2.0 * p);
        }
        return c * (1.0 - (2.0 * p - 1.0)) + b * (2.0 * p - 1.0);
    }
    if (k == 3u || k == 4u) {
        let u = in.pos.x / f32(textureDimensions(tr_a).x);
        let x = select(u, 1.0 - u, k == 4u);
        let s = tr_u.soft;
        let e = p * (1.0 + 2.0 * s) - s;
        let t = clamp((x - (e - s)) / (2.0 * s), 0.0, 1.0);
        let m = 1.0 - t * t * (3.0 - 2.0 * t);
        return a * (1.0 - m) + b * m;
    }
    return a * (1.0 - p) + b * p;
}

//#clipgrade
// Built as clip + grade (grade bindings moved to group 1) + this: the input pass with a grade
// that needs no glow pyramid fused in (no second full-res pass). The scene as fs_clip, plus what
// fs_grade makes of it (from the f16-rounded scene, as the separate pass reads it).
@fragment fn fs_clip_graded(in: VsOut) -> ClipOut {
    let s = clip_scene(in);
    return ClipOut(s, grade_px(f16_round(s), vec4<f32>(0.0), in.uv, in.pos.xy));
}

//#lutprobe
// Tests only (A-COL-06): lut_apply on each texel of an Rgba32Float input, nothing else.
@group(0) @binding(0) var lp_in: texture_2d<f32>;
@group(0) @binding(1) var lp_cube: texture_3d<f32>;
@group(0) @binding(2) var lp_info: texture_2d<f32>;

@fragment fn fs_lut_probe(in: VsOut) -> @location(0) vec4<f32> {
    let c = textureLoad(lp_in, vec2<u32>(in.pos.xy), 0).rgb;
    return vec4<f32>(lut_apply(lp_cube, lp_info, c), 1.0);
}
