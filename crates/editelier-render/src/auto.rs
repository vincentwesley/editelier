//! Auto Fix (R06 §4.2): exposure and white balance estimated from a small scene-linear frame.
//! Exposure puts the log-average luminance on 18 % grey, without pushing the 99.5th percentile
//! past the DRT shoulder. White balance blends grey-world and white-patch estimates in linear,
//! then backs off any correction that would pull the frame's skin cluster off the skin line.

use crate::grade::{M3, apply, white_balance};
use editelier_core::Fix;

const GREY: f32 = 0.18;
/// Scene-linear level the 99.5th percentile may be brightened to: about 0.85 display on the
/// DRT (W = 8), so highlights keep detail instead of reaching the clip.
const SHOULDER: f32 = 4.0;
/// SDR white after the inverse DRT; anything this bright is treated as clipped for white balance.
const CLIPPED: f32 = 7.5;
/// Skin line in OKLCh hue degrees (the shader's skin qualifier centre).
const SKIN_HUE: f32 = 55.0;

fn luma(c: [f32; 3]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

/// OKLCh (L, C, hue degrees) of linear Rec.709 (Ottosson's matrices).
fn lch(c: [f32; 3]) -> [f32; 3] {
    let m = |r: [f32; 3]| (r[0] * c[0] + r[1] * c[1] + r[2] * c[2]).cbrt();
    let (l, mm, s) = (
        m([0.412_221_46, 0.536_332_55, 0.051_445_995]),
        m([0.211_903_5, 0.680_699_5, 0.107_396_96]),
        m([0.088_302_46, 0.281_718_85, 0.629_978_7]),
    );
    let lab = [
        0.210_454_26 * l + 0.793_617_8 * mm - 0.004_072_047 * s,
        1.977_998_5 * l - 2.428_592_2 * mm + 0.450_593_7 * s,
        0.025_904_037 * l + 0.782_771_77 * mm - 0.808_675_77 * s,
    ];
    let h = lab[2].atan2(lab[1]).to_degrees();
    [
        lab[0],
        lab[1].hypot(lab[2]),
        if h < 0.0 { h + 360.0 } else { h },
    ]
}

fn hue_off_line(h: f32) -> f32 {
    ((h - SKIN_HUE + 540.0) % 360.0 - 180.0).abs()
}

fn mean(px: impl Iterator<Item = [f32; 3]>) -> Option<[f32; 3]> {
    let (mut acc, mut n) = ([0f64; 3], 0usize);
    for c in px {
        for k in 0..3 {
            acc[k] += c[k] as f64;
        }
        n += 1;
    }
    (n > 0).then(|| acc.map(|v| (v / n as f64) as f32))
}

/// Grey chroma left after balancing `e` with `m`: squared log ratios to green.
fn cast(m: &M3, e: [f32; 3]) -> f32 {
    let v = apply(m, e).map(|x| x.max(1e-6).ln());
    (v[0] - v[1]).powi(2) + (v[2] - v[1]).powi(2)
}

/// temp/tint (−1..1) that turn illuminant `e` grey: coarse then fine grid search.
fn solve_wb(e: [f32; 3]) -> (f32, f32) {
    let mut best = (0.0f32, 0.0f32, cast(&white_balance(0.0, 0.0), e));
    for (step, span) in [(0.05f32, 20i32), (0.005, 10)] {
        let (c0, c1) = (best.0, best.1);
        for i in -span..=span {
            for j in -span..=span {
                let (t, ti) = (c0 + i as f32 * step, c1 + j as f32 * step);
                if t.abs() > 1.0 || ti.abs() > 1.0 {
                    continue;
                }
                let e2 = cast(&white_balance(t, ti), e);
                if e2 < best.2 {
                    best = (t, ti, e2);
                }
            }
        }
    }
    (best.0, best.1)
}

fn auto_wb(px: &[[f32; 3]]) -> (f32, f32) {
    let usable: Vec<[f32; 3]> = px
        .iter()
        .copied()
        .filter(|c| luma(*c) > 0.01 && c.iter().all(|v| *v < CLIPPED))
        .collect();
    let Some(grey_world) = mean(usable.iter().copied()) else {
        return (0.0, 0.0);
    };
    // White patch: the brightest 2 % of the usable pixels.
    let mut by_y: Vec<f32> = usable.iter().map(|c| luma(*c)).collect();
    let k = ((by_y.len() - 1) as f32 * 0.98) as usize;
    let cut = *by_y.select_nth_unstable_by(k, f32::total_cmp).1;
    let white = mean(usable.iter().copied().filter(|c| luma(*c) >= cut)).unwrap_or(grey_world);
    let norm = |c: [f32; 3]| c.map(|v| v.max(1e-6) / luma(c).max(1e-6));
    let (g, w) = (norm(grey_world), norm(white));
    let e: [f32; 3] = std::array::from_fn(|i| (g[i] * w[i]).sqrt());
    let (temp, tint) = solve_wb(e);
    // Skin sanity check: a clearly coloured skin cluster must stay skin (on the line, not grey).
    let skin: Vec<[f32; 3]> = usable
        .iter()
        .copied()
        .filter(|c| {
            let [l, ch, h] = lch(*c);
            (0.25..0.95).contains(&l) && (0.02..0.15).contains(&ch) && hue_off_line(h) <= 30.0
        })
        .collect();
    let Some(s) = mean(skin.iter().copied())
        .filter(|s| skin.len() * 50 >= usable.len() && lch(*s)[1] >= 0.04)
    else {
        return (temp, tint);
    };
    let keeps_skin = |t: f32, ti: f32| {
        let [_, c, h] = lch(apply(&white_balance(t, ti), s));
        c >= 0.02 && hue_off_line(h) <= 30.0
    };
    let mut k = 1.0;
    for _ in 0..5 {
        if keeps_skin(temp * k, tint * k) {
            return (temp * k, tint * k);
        }
        k *= 0.5;
    }
    (0.0, 0.0)
}

fn round2(v: f32) -> f32 {
    (v * 100.0).round() / 100.0
}

/// Auto Fix of a scene-linear Rec.709 frame (RGBA, straight alpha; e.g. a 256x144 downsample).
/// Transparent and non-finite pixels are ignored; an empty or black frame gives no change.
pub fn auto_fix(rgba: &[f32]) -> Fix {
    let px: Vec<[f32; 3]> = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| p[3] >= 0.5 && p[..3].iter().all(|v| v.is_finite()))
        .map(|p| [p[0].max(0.0), p[1].max(0.0), p[2].max(0.0)])
        .collect();
    if px.is_empty() {
        return Fix::default();
    }
    let (temp, tint) = auto_wb(&px);
    let m = white_balance(temp, tint);
    let mut y: Vec<f32> = px.iter().map(|c| luma(apply(&m, *c))).collect();
    let log_avg = (y.iter().map(|v| (*v as f64 + 1e-4).ln()).sum::<f64>() / y.len() as f64).exp();
    let k = ((y.len() - 1) as f32 * 0.995).round() as usize;
    let p995 = *y.select_nth_unstable_by(k, f32::total_cmp).1;
    let mut ev = 0.0;
    if p995 > 1e-3 {
        ev = (GREY as f64 / log_avg).log2() as f32;
        // Highlight guard: brighten only while the 99.5th percentile stays under the shoulder.
        if ev > 0.0 {
            ev = ev.min((SHOULDER / p995).log2().max(0.0));
        }
    }
    Fix {
        exposure: round2(ev.clamp(-3.0, 3.0)),
        temp: round2(temp),
        tint: round2(tint),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 256x144 frame of `f(x, y)` linear colours, opaque.
    fn frame(f: impl Fn(f32, f32) -> [f32; 3]) -> Vec<f32> {
        let mut v = Vec::new();
        for y in 0..144 {
            for x in 0..256 {
                let c = f(x as f32 / 255.0, y as f32 / 143.0);
                v.extend([c[0], c[1], c[2], 1.0]);
            }
        }
        v
    }

    /// Grey ramp around 18 % (log-average about mid-grey), scaled by `k`.
    fn grey(k: f32) -> impl Fn(f32, f32) -> [f32; 3] {
        move |x, y| [k * 0.18 * 2f32.powf(3.0 * (x - 0.5) + (y - 0.5)); 3]
    }

    #[test]
    fn neutral_mid_grey_needs_nothing() {
        let f = auto_fix(&frame(grey(1.0)));
        assert!(
            f.exposure.abs() <= 0.05 && f.temp.abs() <= 0.02 && f.tint.abs() <= 0.02,
            "{f:?}"
        );
    }

    #[test]
    fn underexposed_grey_gets_positive_ev() {
        let f = auto_fix(&frame(grey(0.25)));
        assert!((f.exposure - 2.0).abs() <= 0.1, "{f:?}");
        assert!(f.temp.abs() <= 0.02 && f.tint.abs() <= 0.02, "{f:?}");
    }

    #[test]
    fn highlight_guard_limits_brightening() {
        // Dark frame with 1 % bright highlights: the mean asks for more than the guard allows.
        let f = auto_fix(&frame(|x, _| if x > 0.99 { [3.0; 3] } else { [0.02; 3] }));
        assert!(
            f.exposure > 0.0 && f.exposure <= (SHOULDER / 3.0).log2() + 0.01,
            "{f:?}"
        );
    }

    #[test]
    fn warm_cast_gets_negative_temp_and_is_neutralised() {
        let warm = white_balance(0.3, 0.0);
        let g = grey(1.0);
        let px = frame(|x, y| apply(&warm, g(x, y)));
        let f = auto_fix(&px);
        assert!(f.temp < -0.2, "{f:?}");
        assert!(f.tint.abs() <= 0.05, "{f:?}");
        let back = apply(&white_balance(f.temp, f.tint), apply(&warm, [0.18; 3]));
        assert!(lch(back)[1] < 0.005, "{back:?}");
    }

    #[test]
    fn black_and_empty_frames_change_nothing() {
        assert_eq!(auto_fix(&frame(|_, _| [0.0; 3])), Fix::default());
        assert_eq!(auto_fix(&[]), Fix::default());
        assert_eq!(auto_fix(&[f32::NAN, 0.0, 0.0, 1.0]), Fix::default());
    }

    #[test]
    fn a_frame_of_skin_keeps_its_skin() {
        // Grey world alone would turn this close-up grey; the skin check keeps it on the line.
        let skin = [0.42, 0.25, 0.17];
        let [_, c0, h0] = lch(skin);
        assert!(
            c0 >= 0.04 && hue_off_line(h0) <= 30.0,
            "test colour is skin: {c0} {h0}"
        );
        let f = auto_fix(&frame(|x, y| skin.map(|v| v * (0.8 + 0.3 * x + 0.1 * y))));
        let [_, c, h] = lch(apply(&white_balance(f.temp, f.tint), skin));
        assert!(c >= 0.02 && hue_off_line(h) <= 30.0, "{f:?}: C {c} h {h}");
    }
}
