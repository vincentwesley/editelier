// Video scopes (D28): waveform (luma), RGB parade, histogram (R, G, B, Y) and the Rec.709 Cb/Cr
// vectorscope of the display-linear canvas, accumulated as u32 counts in one storage buffer and
// drawn by a fragment pass. Constants (`W_MAX`, offsets, `KR`/`KB`, `TARGET_BOX`, `SKIN_RAD`) are
// prepended by `scopes.rs` so Rust and WGSL share one source. Maths and cell mapping follow the
// vendored `filmcraft-scopes` CPU reference (nearest-sample decimation, round-half-up cells).
// Split at `//#name` like shaders.wgsl: each module is the common part plus one section.

fn to_code(l: vec3<f32>) -> vec3<f32> {
    return pow(clamp(l, vec3<f32>(0.0), vec3<f32>(1.0)), vec3<f32>(1.0 / 2.4));
}

fn luma(c: vec3<f32>) -> f32 {
    return KR * c.r + (1.0 - KR - KB) * c.g + KB * c.b;
}

// (Cb, Cr) of R'G'B', normalised to -0.5..0.5.
fn chroma(c: vec3<f32>) -> vec2<f32> {
    let y = luma(c);
    return vec2<f32>((c.b - y) / (2.0 * (1.0 - KB)), (c.r - y) / (2.0 * (1.0 - KR)));
}

// Nearest-sample step that brings the frame to at most W_MAX x H_MAX (as the CPU reference).
fn steps(src: vec2<u32>) -> vec2<u32> {
    let m = vec2<u32>(W_MAX, H_MAX);
    return max((src + m - 1u) / m, vec2<u32>(1u));
}

//#compute
@group(0) @binding(0) var frame: texture_2d<f32>;
@group(0) @binding(1) var<storage, read_write> counts: array<atomic<u32>>;

var<workgroup> hist: array<atomic<u32>, 1024>;

// Value 0..1 -> level 0..255 (round half up, like f32::round on non-negative values).
fn level(v: f32) -> u32 {
    return min(u32(floor(clamp(v, 0.0, 1.0) * 255.0 + 0.5)), 255u);
}

@compute @workgroup_size(256) fn cs_clear(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x < TOTAL) {
        atomicStore(&counts[id.x], 0u);
    }
}

@compute @workgroup_size(16, 16) fn cs_accumulate(
    @builtin(global_invocation_id) gid: vec3<u32>,
    @builtin(local_invocation_index) li: u32,
) {
    for (var i = li; i < 1024u; i += 256u) {
        atomicStore(&hist[i], 0u);
    }
    workgroupBarrier();
    let src = textureDimensions(frame);
    let step = steps(src);
    let size = (src + step - 1u) / step;
    if (all(gid.xy == vec2<u32>(0u))) {
        atomicStore(&counts[META + 4u], size.x);
        atomicStore(&counts[META + 5u], size.y);
    }
    if (gid.x < size.x && gid.y < size.y) {
        let c = to_code(textureLoad(frame, vec2<i32>(gid.xy * step), 0).rgb);
        let lv = vec4<u32>(level(c.r), level(c.g), level(c.b), level(luma(c)));
        let plane = size.x * ROWS;
        let x = gid.x;
        atomicAdd(&counts[WAVE + lv.w * size.x + x], 1u);
        atomicAdd(&counts[PARADE + lv.x * size.x + x], 1u);
        atomicAdd(&counts[PARADE + plane + lv.y * size.x + x], 1u);
        atomicAdd(&counts[PARADE + 2u * plane + lv.z * size.x + x], 1u);
        atomicAdd(&hist[lv.x], 1u);
        atomicAdd(&hist[256u + lv.y], 1u);
        atomicAdd(&hist[512u + lv.z], 1u);
        atomicAdd(&hist[768u + lv.w], 1u);
        let cc = chroma(c);
        let n = f32(VSIZE - 1u);
        let f = vec2<f32>((cc.x / EXTENT * 0.5 + 0.5) * n, (0.5 - cc.y / EXTENT * 0.5) * n);
        if (all(f >= vec2<f32>(0.0)) && all(f <= vec2<f32>(n))) {
            let cell = vec2<u32>(floor(f + 0.5));
            atomicAdd(&counts[VEC + cell.y * VSIZE + cell.x], 1u);
        }
    }
    workgroupBarrier();
    for (var i = li; i < 1024u; i += 256u) {
        let v = atomicLoad(&hist[i]);
        if (v > 0u) {
            atomicAdd(&counts[HIST + i], v);
        }
    }
}

// Largest bin per histogram channel (bars are drawn relative to it). One workgroup.
@compute @workgroup_size(256) fn cs_hist_max(@builtin(local_invocation_index) li: u32) {
    for (var t = 0u; t < 4u; t++) {
        atomicMax(&counts[META + t], atomicLoad(&counts[HIST + t * 256u + li]));
    }
}

//#draw
struct DrawU {
    // 0 waveform, 1 parade, 2 histogram, 3 vectorscope.
    kind: u32,
    // 1 when the target is an sRGB format (the hardware encodes; we write decoded values).
    srgb: u32,
    _pad: vec2<u32>,
};

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@group(0) @binding(0) var<storage, read> counts: array<u32>;
@group(0) @binding(1) var<uniform> u: DrawU;

// House colours as code values: dark background, mint accent, dim graticule.
const BG = vec3<f32>(0.067, 0.082, 0.055);
const MINT = vec3<f32>(0.310, 0.878, 0.627);
const GRID = vec3<f32>(0.26, 0.33, 0.28);
const RED = vec3<f32>(0.91, 0.44, 0.42);
const GREEN = vec3<f32>(0.31, 0.88, 0.63);
const BLUE = vec3<f32>(0.44, 0.61, 0.94);

@vertex fn vs_scope(@builtin(vertex_index) i: u32) -> VsOut {
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    var o: VsOut;
    o.pos = vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
    o.uv = vec2<f32>(p.x, 1.0 - p.y);
    return o;
}

// Log-mapped glow: sparse cells stay visible next to flat areas (a "full" cell = `reference`).
fn glow(count: u32, reference: f32) -> f32 {
    if (count == 0u) {
        return 0.0;
    }
    let r = log(1.0 + max(reference, 1.0));
    return clamp(0.12 + 0.88 * log(1.0 + f32(count)) / r, 0.0, 1.0);
}

// 1 on a horizontal line at height `v` (0 bottom .. 1 top), about 1 px wide.
fn hline(uv: vec2<f32>, v: f32, px: f32) -> f32 {
    return select(0.0, 1.0, abs((1.0 - uv.y) - v) * px < 0.75);
}

fn levels(uv: vec2<f32>, h_px: f32) -> f32 {
    var g = 0.0;
    for (var k = 0; k <= 4; k++) {
        g = max(g, hline(uv, f32(k) * 0.25, h_px));
    }
    return g;
}

fn srgb_eotf(v: vec3<f32>) -> vec3<f32> {
    let lo = v / 12.92;
    let hi = pow((v + 0.055) / 1.055, vec3<f32>(2.4));
    return select(hi, lo, v <= vec3<f32>(0.04045));
}

// Distance (px) from `p` to the outline of the square box centred on `c` with half-size `h`.
fn box_edge(p: vec2<f32>, c: vec2<f32>, h: f32) -> f32 {
    let d = abs(p - c) - vec2<f32>(h);
    return abs(max(d.x, d.y));
}

@fragment fn fs_scope(in: VsOut) -> @location(0) vec4<f32> {
    // Rect size in pixels from the uv derivatives (uniform control flow here).
    let px = vec2<f32>(1.0 / max(abs(dpdx(in.uv.x)), 1e-6), 1.0 / max(abs(dpdy(in.uv.y)), 1e-6));
    let w = max(counts[META + 4u], 1u);
    let h = max(counts[META + 5u], 1u);
    var col = BG;
    if (u.kind == 0u || u.kind == 1u) {
        // Waveform (luma, mint) or parade (R, G, B side by side with a 2 % gap).
        var x = in.uv.x;
        var base = WAVE;
        var tint = MINT;
        if (u.kind == 1u) {
            let t = min(u32(in.uv.x * 3.0), 2u);
            x = fract(in.uv.x * 3.0) * 1.02 - 0.01;
            base = PARADE + t * w * ROWS;
            tint = select(select(BLUE, GREEN, t == 1u), RED, t == 0u);
        }
        col = mix(col, GRID, levels(in.uv, px.y));
        if (x >= 0.0 && x < 1.0) {
            let cx = min(u32(x * f32(w)), w - 1u);
            let row = min(u32((1.0 - in.uv.y) * f32(ROWS)), ROWS - 1u);
            col += tint * glow(counts[base + row * w + cx], f32(h) * 0.5);
        }
    } else if (u.kind == 2u) {
        // Histogram: R, G, B bars added (overlaps read white), luma as a mint outline on top.
        let bin = min(u32(in.uv.x * 256.0), 255u);
        let y = 1.0 - in.uv.y;
        col = mix(col, GRID, levels(in.uv, px.y) * 0.5);
        let tints = array<vec3<f32>, 3>(RED, GREEN, BLUE);
        for (var t = 0u; t < 3u; t++) {
            let v = f32(counts[HIST + t * 256u + bin]) / f32(max(counts[META + t], 1u));
            if (y <= v) {
                col += tints[t] * 0.45;
            }
        }
        let v = f32(counts[HIST + 768u + bin]) / f32(max(counts[META + 3u], 1u));
        if (abs(y - v) * px.y < 1.0) {
            col = MINT;
        }
    } else {
        // Vectorscope in the largest centred square; +Cb right, +Cr up.
        let s = min(px.x, px.y);
        let q = (in.uv - 0.5) * px / s + 0.5;
        if (all(q >= vec2<f32>(0.0)) && all(q < vec2<f32>(1.0))) {
            // Plane coordinates in Cb/Cr units and pixels per unit.
            let p = vec2<f32>((q.x - 0.5) * 2.0 * EXTENT, (0.5 - q.y) * 2.0 * EXTENT);
            let ppu = s / (2.0 * EXTENT);
            var g = 0.0;
            // Centre cross.
            if (length(p) * ppu < 6.0) {
                g = max(g, select(0.0, 1.0, min(abs(p.x), abs(p.y)) * ppu < 0.6));
            }
            // Skin-tone line from the centre to the edge.
            let dir = vec2<f32>(cos(SKIN_RAD), sin(SKIN_RAD));
            let along = dot(p, dir);
            if (along > 0.0) {
                let off = abs(p.x * dir.y - p.y * dir.x);
                g = max(g, select(0.0, 0.8, off * ppu < 0.6));
            }
            // Colour targets at 75 % and 100 % (R, Mg, B, Cy, G, Yl).
            let bars = array<vec3<f32>, 6>(
                vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(1.0, 0.0, 1.0), vec3<f32>(0.0, 0.0, 1.0),
                vec3<f32>(0.0, 1.0, 1.0), vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(1.0, 1.0, 0.0),
            );
            for (var k = 0u; k < 6u; k++) {
                let full = chroma(bars[k]);
                g = max(g, select(0.0, 1.0, box_edge(p, full, TARGET_BOX) * ppu < 0.6));
                g = max(g, select(0.0, 0.6, box_edge(p, full * 0.75, TARGET_BOX * 0.5) * ppu < 0.6));
            }
            col = mix(col, GRID, g);
            let cell = min(vec2<u32>(q * f32(VSIZE)), vec2<u32>(VSIZE - 1u));
            col += MINT * glow(counts[VEC + cell.y * VSIZE + cell.x], f32(w * h) / 64.0);
        }
    }
    col = clamp(col, vec3<f32>(0.0), vec3<f32>(1.0));
    if (u.srgb == 1u) {
        col = srgb_eotf(col);
    }
    return vec4<f32>(col, 1.0);
}
