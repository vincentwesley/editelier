//! Grade curves for the GPU (D28): the look's and the grade's curves composed, baked through core
//! [`Curve::bake`] and packed into one small `Rgba16Float` texture (`g_curves` in shaders.wgsl),
//! cached by [`key`] so it is uploaded when the curves change, never per frame.
//!
//! Rows, [`WIDTH`] texels each: 0 = tone r, g, b, luma (x = code value i / 1023); 1 = lum-vs-sat in
//! .r (x = Oklab L i / 1023); 2 = hue vs hue/sat/lum in .rgb over the first 360 texels (x = i
//! degrees; the shader wraps).

use editelier_core::{Curve, CurveKind, Curves, HUE_LUT_LEN, LUT_LEN, ResolvedGrade};
use std::hash::{DefaultHasher, Hash, Hasher};

pub(crate) const WIDTH: u32 = LUT_LEN as u32;
pub(crate) const ROWS: u32 = 3;

fn tone(c: &Curves) -> [&Curve; 4] {
    [&c.r, &c.g, &c.b, &c.luma]
}

fn colour(c: &Curves) -> [&Curve; 4] {
    [&c.hue_hue, &c.hue_sat, &c.hue_lum, &c.lum_sat]
}

/// Which curve stages `g` needs: (RGB/luma tone curves, OKLCh hue/lum curves). Neither = no
/// texture and no lookups (a neutral grade stays bit-identical, A-COL-01).
pub(crate) fn active(g: &ResolvedGrade) -> (bool, bool) {
    let any = |part: fn(&Curves) -> [&Curve; 4]| {
        [&g.look.curves, &g.curves]
            .iter()
            .any(|c| part(c).iter().any(|c| !c.is_neutral()))
    };
    (any(tone), any(colour))
}

/// Cache key of the baked texture: every point of both curve sets, bit for bit.
pub(crate) fn key(g: &ResolvedGrade) -> u64 {
    let mut h = DefaultHasher::new();
    for set in [&g.look.curves, &g.curves] {
        for (_, c) in set.each() {
            (c.flat, c.points.len()).hash(&mut h);
            c.points
                .iter()
                .for_each(|p| (p[0].to_bits(), p[1].to_bits()).hash(&mut h));
        }
    }
    h.finish()
}

/// Two curves of one kind sampled together: the look's, then the grade's, joined by `join`.
fn joined(k: CurveKind, n: usize, a: &Curve, b: &Curve, join: fn(f32, f32) -> f32) -> Vec<f32> {
    a.bake(k, n)
        .into_iter()
        .zip(b.bake(k, n))
        .map(|(x, y)| join(x, y))
        .collect()
}

/// The texture's texels as little-endian f16 RGBA, row by row.
pub(crate) fn bake(g: &ResolvedGrade) -> Vec<u8> {
    use CurveKind::*;
    let (l, o) = (&g.look.curves, &g.curves);
    let w = WIDTH as usize;
    let mut px = vec![0.0f32; w * ROWS as usize * 4];
    // Tone: the grade's curve applied to the look's output.
    for (ch, (a, b)) in tone(l).into_iter().zip(tone(o)).enumerate() {
        for (i, y) in a.bake(Tone, LUT_LEN).into_iter().enumerate() {
            px[i * 4 + ch] = b.eval(Tone, y);
        }
    }
    for (i, v) in joined(LumSat, LUT_LEN, &l.lum_sat, &o.lum_sat, |x, y| x * y)
        .into_iter()
        .enumerate()
    {
        px[(w + i) * 4] = v;
    }
    // Shifts add, multipliers multiply.
    let hue = [
        joined(HueShift, HUE_LUT_LEN, &l.hue_hue, &o.hue_hue, |x, y| x + y),
        joined(HueSat, HUE_LUT_LEN, &l.hue_sat, &o.hue_sat, |x, y| x * y),
        joined(HueLum, HUE_LUT_LEN, &l.hue_lum, &o.hue_lum, |x, y| x + y),
    ];
    for (ch, row) in hue.iter().enumerate() {
        for (i, v) in row.iter().enumerate() {
            px[(2 * w + i) * 4 + ch] = *v;
        }
    }
    px.into_iter()
        .flat_map(|v| f32_to_f16(v).to_le_bytes())
        .collect()
}

/// f32 -> IEEE half, round to nearest even (overflow -> infinity, NaN kept).
pub(crate) fn f32_to_f16(v: f32) -> u16 {
    let b = v.to_bits();
    let sign = ((b >> 16) & 0x8000) as u16;
    let x = b & 0x7fff_ffff;
    if x > 0x7f80_0000 {
        return sign | 0x7e00;
    }
    // Half's biased exponent (f32 bias 127, half 15).
    let e = (x >> 23) as i32 - 112;
    if e >= 31 {
        return sign | 0x7c00;
    }
    if e < -10 {
        return sign;
    }
    let (m, shift) = if e <= 0 {
        // Subnormal: the implicit bit joins the mantissa, value = m * 2^-24.
        ((x & 0x7f_ffff) | 0x80_0000, (14 - e) as u32)
    } else {
        // Exponent and mantissa shift down together; a rounding carry bumps the exponent.
        (x - (112 << 23), 13)
    };
    let (q, rem, half) = (m >> shift, m & ((1 << shift) - 1), 1 << (shift - 1));
    sign | (q + u32::from(rem > half || (rem == half && q & 1 == 1))) as u16
}

#[cfg(test)]
mod tests {
    use super::*;
    use editelier_core::Grade;

    #[test]
    fn f16_encode_round_trips_every_finite_half() {
        for h in 0..=u16::MAX {
            let f = crate::f16_to_f32(h);
            if f.is_finite() {
                assert_eq!(f32_to_f16(f), h, "{h:#x}");
            }
        }
        assert_eq!(f32_to_f16(1.0 + 1.0 / 4096.0), 0x3c00, "ties to even");
        assert_eq!(
            f32_to_f16(1.0 + 3.0 / 2048.0),
            0x3c02,
            "1.5 ulp ties to even"
        );
        assert_eq!(f32_to_f16(1.0 + 3.0 / 4096.0), 0x3c01, "0.75 ulp rounds up");
        assert_eq!(f32_to_f16(70000.0), 0x7c00);
        assert_eq!(f32_to_f16(1e-9), 0);
        assert_eq!(f32_to_f16(f32::NAN) & 0x7e00, 0x7e00);
    }

    #[test]
    fn neutral_needs_nothing_and_curves_compose() {
        let lib = editelier_core::Library::builtin();
        let mut g = Grade::default().resolve(lib);
        assert_eq!(active(&g), (false, false));
        let k0 = key(&g);
        g.curves.luma.points = vec![[0.0, 0.1], [1.0, 0.9]];
        g.curves.hue_sat.points = vec![[30.0, 1.5]];
        assert_eq!(active(&g), (true, true));
        assert_ne!(key(&g), k0);
        let bytes = bake(&g);
        assert_eq!(bytes.len(), (WIDTH * ROWS * 8) as usize);
        let at = |i: usize| crate::f16_to_f32(u16::from_le_bytes([bytes[i * 2], bytes[i * 2 + 1]]));
        let w = WIDTH as usize;
        // Tone row: r/g/b identity, luma 0.1 -> 0.9 at the ends.
        // 0.1 isn't a half: compare with its f16 rounding.
        assert_eq!((at(0), at(3)), (0.0, crate::f16_to_f32(f32_to_f16(0.1))));
        assert!((at((w - 1) * 4) - 1.0).abs() < 1e-3 && (at((w - 1) * 4 + 3) - 0.9).abs() < 1e-3);
        // Lum-vs-sat neutral (1), hue sat 1.5 everywhere (one point), hue shift 0.
        assert_eq!(at(w * 4), 1.0);
        assert_eq!((at(2 * w * 4), at(2 * w * 4 + 1)), (0.0, 1.5));
        // A look's hue curves and the grade's multiply.
        let mut look = Grade {
            look: Some("teal-and-ember".into()),
            ..Grade::default()
        }
        .resolve(lib);
        let alone = bake(&look);
        look.curves.hue_sat.points = vec![[0.0, 2.0]];
        let both = bake(&look);
        let sat = |b: &[u8], i: usize| {
            let j = (2 * w + i) * 4 + 1;
            crate::f16_to_f32(u16::from_le_bytes([b[j * 2], b[j * 2 + 1]]))
        };
        for i in [0, 45, 200, 359] {
            assert_eq!(sat(&both, i), sat(&alone, i) * 2.0);
        }
    }
}
