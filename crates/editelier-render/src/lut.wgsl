// ---- .cube LUTs (D28): manual tetrahedral sampling, no sampler. Appended to the common part of
// shaders.wgsl; the textures are passed in, so the clip (input LUT) and grade (creative LUT)
// passes share these with their own bindings. CPU reference: editelier_core::Lut3d::apply.
//   cube: Rgba32Float 3D, n^3 entries, x = red index (fastest), y = green, z = blue.
//   info: Rgba32Float 2D, LUT_INFO_W wide. Row 0: texel 0 = shaper min (a = shaper size, 0 =
//         none), 1 = shaper max, 2 = 3D min, 3 = 3D max. Rows 1.. = the shaper's entries,
//         LUT_INFO_W per row.
const LUT_INFO_W: u32 = 4096u;

// Cell position of v in a table of n entries over lo..hi: (t, cell index), t in 0..n-1.
// Outside the domain clamps; NaN maps to 0 (as the CPU reference).
fn lut_pos(v: vec3<f32>, lo: vec3<f32>, hi: vec3<f32>, n: u32) -> vec3<f32> {
    let last = f32(n - 1u);
    let t = clamp((v - lo) / (hi - lo), vec3<f32>(0.0), vec3<f32>(1.0)) * last;
    return select(t, vec3<f32>(0.0), t != t);
}

fn lut_shaper_at(info: texture_2d<f32>, i: u32) -> vec3<f32> {
    return textureLoad(info, vec2<u32>(i % LUT_INFO_W, 1u + i / LUT_INFO_W), 0).rgb;
}

// The 1D shaper, linear per channel (identity when the LUT has none).
fn lut_shaper(info: texture_2d<f32>, c: vec3<f32>) -> vec3<f32> {
    let head = textureLoad(info, vec2<u32>(0u, 0u), 0);
    let n = u32(head.a);
    if (n < 2u) {
        return c;
    }
    let t = lut_pos(c, head.rgb, textureLoad(info, vec2<u32>(1u, 0u), 0).rgb, n);
    let i = min(vec3<u32>(t), vec3<u32>(n - 2u));
    let f = t - vec3<f32>(i);
    var out: vec3<f32>;
    for (var k = 0u; k < 3u; k++) {
        let a = lut_shaper_at(info, i[k])[k];
        let b = lut_shaper_at(info, i[k] + 1u)[k];
        out[k] = a + (b - a) * f[k];
    }
    return out;
}

// Tetrahedral interpolation: four textureLoads along the cell diagonal, axes taken in order of
// decreasing fraction (exact on linear tables).
fn lut_3d(cube: texture_3d<f32>, info: texture_2d<f32>, c: vec3<f32>) -> vec3<f32> {
    let n = textureDimensions(cube).x;
    let lo = textureLoad(info, vec2<u32>(2u, 0u), 0).rgb;
    let hi = textureLoad(info, vec2<u32>(3u, 0u), 0).rgb;
    let t = lut_pos(c, lo, hi, n);
    let i = min(vec3<u32>(t), vec3<u32>(n - 2u));
    let f = t - vec3<f32>(i);
    var o1: vec3<u32>;
    var o2: vec3<u32>;
    var w: vec3<f32>;
    if (f.r > f.g) {
        if (f.g > f.b) {
            o1 = vec3<u32>(1u, 0u, 0u); o2 = vec3<u32>(1u, 1u, 0u); w = f.rgb;
        } else if (f.r > f.b) {
            o1 = vec3<u32>(1u, 0u, 0u); o2 = vec3<u32>(1u, 0u, 1u); w = f.rbg;
        } else {
            o1 = vec3<u32>(0u, 0u, 1u); o2 = vec3<u32>(1u, 0u, 1u); w = f.brg;
        }
    } else if (f.b > f.g) {
        o1 = vec3<u32>(0u, 0u, 1u); o2 = vec3<u32>(0u, 1u, 1u); w = f.bgr;
    } else if (f.b > f.r) {
        o1 = vec3<u32>(0u, 1u, 0u); o2 = vec3<u32>(0u, 1u, 1u); w = f.gbr;
    } else {
        o1 = vec3<u32>(0u, 1u, 0u); o2 = vec3<u32>(1u, 1u, 0u); w = f.grb;
    }
    let c000 = textureLoad(cube, i, 0).rgb;
    let c1 = textureLoad(cube, i + o1, 0).rgb;
    let c2 = textureLoad(cube, i + o2, 0).rgb;
    let c111 = textureLoad(cube, i + 1u, 0).rgb;
    return c000 + w.x * (c1 - c000) + w.y * (c2 - c1) + w.z * (c111 - c2);
}

// Shaper -> 3D (a 1D-only file is uploaded as its shaper plus an identity cube).
fn lut_apply(cube: texture_3d<f32>, info: texture_2d<f32>, c: vec3<f32>) -> vec3<f32> {
    return lut_3d(cube, info, lut_shaper(info, c));
}
