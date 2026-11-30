//! The grade uniform (D24): a core [`ResolvedGrade`] packed into the WGSL `GradeU` block, with
//! the white-balance matrix worked out here on the CPU. Only enabled ops get a flag bit, so a
//! neutral grade runs exactly the M1 maths (A-COL-01).

use editelier_core::{Curves, Fix, LookParams, ResolvedGrade, Wheels, wheel_puck};

/// Before/after view of the grade (D24): `Full` shows the source, `SplitAt(x)` shows the source
/// left of display x (0..1) and the grade right of it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum BeforeAfter {
    #[default]
    Off,
    Full,
    SplitAt(f32),
}

const F_FIX: u32 = 1;
const F_LOOK: u32 = 2;
pub(crate) const F_GLOW: u32 = 4;
const F_VIGNETTE: u32 = 8;
const F_LIFT: u32 = 16;
pub(crate) const F_GRAIN: u32 = 32;
const F_MATTE: u32 = 64;
const F_MONO: u32 = 128;
const F_SKIN_VIEW: u32 = 256;
const F_WHEELS: u32 = 512;
const F_TONE: u32 = 1024;
const F_HUE: u32 = 2048;
pub(crate) const F_LUT: u32 = 4096;

/// ACEScct span from scene black to the DRT's scene white (W = 8): `CCT_SPAN` in shaders.wgsl.
const CCT_SPAN: f32 = 0.653_121_9;

/// Oklab chroma of a split-tone amount of 1.
const SPLIT_CHROMA: f32 = 0.1;

pub(crate) type M3 = [[f32; 3]; 3];

fn mul(a: &M3, b: &M3) -> M3 {
    std::array::from_fn(|i| std::array::from_fn(|j| (0..3).map(|k| a[i][k] * b[k][j]).sum()))
}

pub(crate) fn apply(m: &M3, v: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|i| (0..3).map(|k| m[i][k] * v[k]).sum())
}

const RGB_TO_XYZ: M3 = [
    [0.412_456_4, 0.357_576_1, 0.180_437_5],
    [0.212_672_9, 0.715_152_2, 0.072_175],
    [0.019_333_9, 0.119_192, 0.950_304_1],
];
const XYZ_TO_RGB: M3 = [
    [3.240_454_2, -1.537_138_5, -0.498_531_4],
    [-0.969_266, 1.876_010_8, 0.041_556],
    [0.055_643_4, -0.204_025_9, 1.057_225_2],
];
const CAT02: M3 = [
    [0.7328, 0.4296, -0.1624],
    [-0.7036, 1.6975, 0.0061],
    [0.0030, 0.0136, 0.9834],
];
const CAT02_INV: M3 = [
    [1.096_124, -0.278_869, 0.182_745],
    [0.454_369, 0.473_533, 0.072_098],
    [-0.009_628, -0.005_698, 1.015_326],
];

/// CIE daylight locus chromaticity at `t` kelvin (4000..25000).
fn daylight_xy(t: f64) -> (f64, f64) {
    let t = t.clamp(4000.0, 25000.0);
    let x = if t <= 7000.0 {
        -4.6070e9 / t.powi(3) + 2.9678e6 / t.powi(2) + 0.09911e3 / t + 0.244063
    } else {
        -2.0064e9 / t.powi(3) + 1.9018e6 / t.powi(2) + 0.24748e3 / t + 0.237040
    };
    (x, -3.0 * x * x + 2.87 * x - 0.275)
}

/// Mireds per unit of `temp` (positive = warmer, 1 ≈ 3950 K light rendered from D65).
const TEMP_MIRED: f64 = 100.0;
/// CIE 1960 v per unit of `tint` (positive = magenta).
const TINT_V: f64 = 0.02;

/// Linear Rec.709 white balance: adapts D65 white to the warmer/cooler, greener/more magenta
/// white of `temp`/`tint` with a CAT02 von Kries scale. Identity at (0, 0).
pub(crate) fn white_balance(temp: f32, tint: f32) -> M3 {
    if temp == 0.0 && tint == 0.0 {
        return [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    }
    let d65 = 1e6 / 6504.0;
    let (x0, y0) = daylight_xy(6504.0);
    let (x1, y1) = daylight_xy(1e6 / (d65 + TEMP_MIRED * temp as f64));
    let w = apply(&RGB_TO_XYZ, [1.0; 3]);
    let (wx, wy) = (
        w[0] as f64 / (w[0] + w[1] + w[2]) as f64,
        w[1] as f64 / (w[0] + w[1] + w[2]) as f64,
    );
    let (x, y) = (wx + x1 - x0, wy + y1 - y0);
    // Tint along CIE 1960 v.
    let den = -2.0 * x + 12.0 * y + 3.0;
    let (u, v) = (4.0 * x / den, 6.0 * y / den - TINT_V * tint as f64);
    let den = 2.0 * u - 8.0 * v + 4.0;
    let (x, y) = (3.0 * u / den, 2.0 * v / den);
    let target = [(x / y) as f32, 1.0, ((1.0 - x - y) / y) as f32];
    let (ls, lt) = (apply(&CAT02, w), apply(&CAT02, target));
    let scale: M3 =
        std::array::from_fn(|i| std::array::from_fn(|j| if i == j { lt[i] / ls[i] } else { 0.0 }));
    mul(
        &XYZ_TO_RGB,
        &mul(&CAT02_INV, &mul(&scale, &mul(&CAT02, &RGB_TO_XYZ))),
    )
}

/// Where the grade is drawn: per-draw values that are not part of the grade itself.
#[derive(Clone, Copy)]
pub(crate) struct Target {
    pub frame: u64,
    pub hdr: bool,
    /// Inverse EXIF orientation code (stored uv -> display uv).
    pub orient_inv: u32,
    /// Displayed width / height.
    pub aspect: f32,
    pub split: BeforeAfter,
    /// Overlay the skin-protect mask (preview only).
    pub skin_view: bool,
    /// The grade's creative LUT is loaded (bound); a missing one renders without it.
    pub lut: bool,
}

/// The packed `GradeU` bytes and its flag bits.
pub(crate) fn uniform(g: &ResolvedGrade, t: &Target) -> (Vec<u8>, u32) {
    let (look, film) = (&g.look, &g.film);
    let mut flags = 0;
    let fix = Fix {
        exposure: g.fix.exposure + look.exposure,
        temp: (g.fix.temp + look.temp).clamp(-1.0, 1.0),
        tint: (g.fix.tint + look.tint).clamp(-1.0, 1.0),
    };
    if fix != Fix::default() {
        flags |= F_FIX;
    }
    let gain = fix.exposure.exp2();
    let m = white_balance(fix.temp, fix.tint).map(|r| r.map(|v| v * gain));
    let tone_and_colour = LookParams {
        exposure: 0.0,
        temp: 0.0,
        tint: 0.0,
        black_lift: [0.0; 3],
        white_cap: 255.0,
        curves: Curves::default(),
        ..look.clone()
    };
    let (tone_curves, hue_curves) = crate::curves::active(g);
    let lut_strength = g.lut.as_ref().map_or(0.0, |l| l.strength);
    if tone_and_colour != LookParams::default() || hue_curves {
        flags |= F_LOOK;
    }
    let mut mixw = [0.0; 3];
    if let Some(w) = look.mix {
        let sum: f32 = w.iter().sum();
        if sum > 0.0 {
            mixw = w.map(|v| v / sum);
            flags |= F_MONO;
        }
    }
    if look.black_lift != [0.0; 3] || look.white_cap != 255.0 {
        flags |= F_LIFT;
    }
    for (on, bit) in [
        (film.halation > 0.0 || film.bloom > 0.0, F_GLOW),
        (film.vignette > 0.0, F_VIGNETTE),
        (film.grain > 0.0, F_GRAIN),
        (film.matte.is_some(), F_MATTE),
        (t.skin_view, F_SKIN_VIEW),
        (!g.wheels.is_neutral(), F_WHEELS),
        (tone_curves, F_TONE),
        (hue_curves, F_HUE),
        (t.lut && lut_strength > 0.0, F_LUT),
    ] {
        if on {
            flags |= bit;
        }
    }
    let tone = |hue: f32, amt: f32| {
        let r = hue.to_radians();
        [r.cos() * amt * SPLIT_CHROMA, r.sin() * amt * SPLIT_CHROMA]
    };
    let sp = look.split;
    let [sa, sb] = tone(sp.sh_hue, sp.sh_amt);
    let [ha, hb] = tone(sp.hi_hue, sp.hi_amt);
    let split = match t.split {
        BeforeAfter::Off => -1.0,
        BeforeAfter::Full => 2.0,
        BeforeAfter::SplitAt(x) if x.is_finite() => x.clamp(0.0, 1.0),
        BeforeAfter::SplitAt(_) => -1.0,
    };
    let mut f: Vec<f32> = Vec::with_capacity(80);
    for r in m {
        f.extend([r[0], r[1], r[2], 0.0]);
    }
    f.extend([look.contrast, look.pivot, look.toe, look.shoulder]);
    f.extend([
        look.sat,
        look.vibrance,
        g.skin_protect,
        if t.hdr { 2.0 } else { 0.9 },
    ]);
    f.extend([sa, sb, ha, hb]);
    // Path-to-white start norm: PTW_SDR_N0 / PTW_HDR_N0 in shaders.wgsl.
    f.extend([sp.balance, t.aspect, if t.hdr { 2.0 } else { 8.0 }, 0.0]);
    f.extend([mixw[0], mixw[1], mixw[2], 0.0]);
    let lift = look.black_lift.map(|v| v / 255.0);
    f.extend([lift[0], lift[1], lift[2], look.white_cap / 255.0]);
    f.extend([film.halation, film.bloom, film.grain, film.grain_size]);
    f.extend([
        film.vignette,
        film.matte.unwrap_or(0.0),
        lut_strength,
        split,
    ]);
    f.extend(wheel_rows(&g.wheels));
    let mut bytes = super::floats(&f);
    bytes.extend(super::words(&[flags, t.frame as u32, t.orient_inv, 0]));
    (bytes, flags)
}

/// The wheels' `w_*` rows: the CDL (offset rescaled so it stays an ACEScct add, i.e. a linear
/// multiply) and the log wheels, each with its ring (Rec.709-weighted mean) in .w.
fn wheel_rows(w: &Wheels) -> Vec<f32> {
    let ring = |v: [f32; 3]| [wheel_puck(v).2; 3];
    let rings = Wheels {
        lift: ring(w.lift),
        gamma: ring(w.gamma),
        gain: ring(w.gain),
        offset: ring(w.offset),
        shadow: ring(w.shadow),
        mid: ring(w.mid),
        high: ring(w.high),
    };
    let cdl = |w: &Wheels| {
        Wheels {
            offset: w.offset.map(|v| v / CCT_SPAN),
            ..*w
        }
        .cdl()
    };
    let (c, r) = (cdl(w), cdl(&rings));
    let row = |v: [f32; 3], ring: f32| [v[0], v[1], v[2], ring];
    [
        row(c.slope, r.slope[0]),
        row(c.offset, r.offset[0]),
        row(c.power, r.power[0]),
        row(w.shadow, rings.shadow[0]),
        row(w.mid, rings.mid[0]),
        row(w.high, rings.high[0]),
    ]
    .concat()
}

/// Blend constant of each upsample step: how much of the wider level carries up (the radius).
/// 0.3 at radius 1 keeps the glow mostly in the 1/2 and 1/4 levels: a fringe, not a haze.
pub(crate) fn glow_spread(g: &ResolvedGrade) -> f32 {
    (0.3 * g.film.halation_radius).clamp(0.05, 0.85)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn white_balance_is_identity_at_zero_and_warms_with_temp() {
        let id = white_balance(0.0, 0.0);
        assert_eq!(apply(&id, [0.3, 0.5, 0.7]), [0.3, 0.5, 0.7]);
        let warm = apply(&white_balance(0.25, 0.0), [1.0; 3]);
        assert!(warm[0] > 1.0 && warm[2] < 1.0, "{warm:?}");
        let tiny = apply(&white_balance(1e-6, 0.0), [1.0; 3]);
        assert!(tiny.iter().all(|v| (v - 1.0).abs() < 1e-4), "{tiny:?}");
        let magenta = apply(&white_balance(0.0, 0.5), [1.0; 3]);
        assert!(
            magenta[1] < magenta[0] && magenta[1] < magenta[2],
            "{magenta:?}"
        );
    }

    #[test]
    fn neutral_grade_sets_no_flags() {
        let g = editelier_core::Grade::default().resolve(editelier_core::Library::builtin());
        let t = Target {
            frame: 0,
            hdr: false,
            orient_inv: 1,
            aspect: 1.0,
            split: BeforeAfter::Off,
            skin_view: false,
            lut: false,
        };
        let (bytes, flags) = uniform(&g, &t);
        assert_eq!((bytes.len(), flags), (288, 0));

        // Wheels and curves each switch on only their own stage.
        let mut w = g.clone();
        w.wheels.offset = [0.1; 3];
        let (bytes, flags) = uniform(&w, &t);
        assert_eq!(flags, F_WHEELS);
        // w_offset (floats 48..52) is in CDL units: an ACEScct add of 0.1 on rgb and the ring.
        let at = |i: usize| f32::from_le_bytes(bytes[i * 4..i * 4 + 4].try_into().unwrap());
        assert!((48..52).all(|i| (at(i) * CCT_SPAN - 0.1).abs() < 1e-6));
        let mut c = g.clone();
        c.curves.luma.points = vec![[0.0, 0.05], [1.0, 1.0]];
        assert_eq!(uniform(&c, &t).1, F_TONE);
        c.curves.luma.points.clear();
        c.curves.hue_sat.points = vec![[30.0, 1.2]];
        assert_eq!(uniform(&c, &t).1, F_HUE | F_LOOK);

        // A creative LUT runs only when loaded and above 0 %.
        let mut l = g.clone();
        l.lut = Some(editelier_core::GradeLut {
            file: editelier_core::LutRef {
                hash: "a".repeat(64),
                name: "Film".into(),
            },
            strength: 0.0,
        });
        let loaded = Target { lut: true, ..t };
        assert_eq!(uniform(&l, &loaded).1, 0, "0 % is no LUT");
        l.lut.as_mut().unwrap().strength = 0.5;
        assert_eq!(uniform(&l, &t).1, 0, "a missing LUT is skipped");
        assert_eq!(uniform(&l, &loaded).1, F_LUT);
    }
}
