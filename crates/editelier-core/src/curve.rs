//! Grading curves (D28): RGB + luma tone curves and the OKLCh hue/lum curves, evaluated with
//! Fritsch–Carlson monotone cubics (periodic for hue) and baked to 1D LUTs for the renderer.

use crate::{BAND_HUES, Band, Error};
use serde::{Deserialize, Serialize};

/// Most points a curve may have.
pub const MAX_POINTS: usize = 32;
/// Entries of a baked tone / lum-vs-sat curve (x = i / (n − 1)).
pub const LUT_LEN: usize = 1024;
/// Entries of a baked hue curve (x = i degrees, repeats).
pub const HUE_LUT_LEN: usize = 360;

/// What a curve maps, which sets its domain, value range and identity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CurveKind {
    /// R, G, B or luma, display-referred: x and y in 0..=1, identity y = x.
    Tone,
    /// Hue vs hue: x OKLCh degrees 0..360 (periodic), y a shift in degrees −180..=180.
    HueShift,
    /// Hue vs saturation: x degrees (periodic), y a chroma multiplier 0..=2.
    HueSat,
    /// Hue vs luminance: x degrees (periodic), y −1..=1 (weighted by chroma, like the M2 bands).
    HueLum,
    /// Luminance vs saturation: x OKLab L 0..=1, y a chroma multiplier 0..=2.
    LumSat,
}

impl CurveKind {
    pub fn periodic(self) -> bool {
        matches!(self, Self::HueShift | Self::HueSat | Self::HueLum)
    }

    /// Domain length: 360 degrees for hue, 1 otherwise.
    fn span(self) -> f32 {
        if self.periodic() { 360.0 } else { 1.0 }
    }

    fn y_range(self) -> (f32, f32) {
        match self {
            Self::Tone => (0.0, 1.0),
            Self::HueShift => (-180.0, 180.0),
            Self::HueSat | Self::LumSat => (0.0, 2.0),
            Self::HueLum => (-1.0, 1.0),
        }
    }

    /// The value that changes nothing at `x`.
    pub fn identity(self, x: f32) -> f32 {
        match self {
            Self::Tone => x,
            Self::HueShift | Self::HueLum => 0.0,
            Self::HueSat | Self::LumSat => 1.0,
        }
    }
}

fn not(b: &bool) -> bool {
    !*b
}

/// Control points `[x, y]`, x strictly increasing. Empty = neutral (the renderer skips it).
/// Outside the first/last point a non-periodic curve holds the end value.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Curve {
    pub points: Vec<[f32; 2]>,
    /// Zero slope at every point (smoothstep between neighbours): how the M2 hue bands blended,
    /// kept so migrated looks render identically. Still monotone between points.
    #[serde(skip_serializing_if = "not")]
    pub flat: bool,
}

impl Curve {
    pub fn is_neutral(&self) -> bool {
        self.points.is_empty()
    }

    /// Strict check: at most [`MAX_POINTS`], finite, x inside the domain (hue 0..360) and
    /// strictly increasing by at least 1/1000 of it, y inside the kind's range.
    pub fn check(&self, kind: CurveKind) -> Result<(), Error> {
        let span = kind.span();
        let (lo, hi) = kind.y_range();
        if self.points.len() > MAX_POINTS {
            return Err(Error::Invalid("a curve has at most 32 points"));
        }
        let x_ok = |x: f32| x >= 0.0 && (x < span || (!kind.periodic() && x == span));
        if !self
            .points
            .iter()
            .all(|&[x, y]| x_ok(x) && (lo..=hi).contains(&y))
        {
            return Err(Error::Invalid("a curve point is out of range"));
        }
        if !self
            .points
            .windows(2)
            .all(|w| w[1][0] - w[0][0] >= span * 1e-3)
        {
            return Err(Error::Invalid("curve points must be in order and apart"));
        }
        Ok(())
    }

    /// y clamped into the kind's range (strength extrapolation can push it out).
    pub(crate) fn fitted(&self, kind: CurveKind) -> Curve {
        let (lo, hi) = kind.y_range();
        Curve {
            points: self
                .points
                .iter()
                .map(|&[x, y]| [x, y.clamp(lo, hi)])
                .collect(),
            flat: self.flat,
        }
    }

    /// Every y lerped from identity by `s` (0 = neutral, 1 = this curve).
    pub(crate) fn at(&self, kind: CurveKind, s: f32) -> Curve {
        if s <= 0.0 {
            return Curve::default();
        }
        Curve {
            points: (self.points.iter())
                .map(|&[x, y]| [x, crate::grade::lerp(kind.identity(x), y, s)])
                .collect(),
            flat: self.flat,
        }
    }

    /// Slopes at each point: Fritsch–Carlson (no overshoot), or zero when `flat`.
    fn slopes(&self, periodic: bool) -> Vec<f32> {
        let p = &self.points;
        let n = p.len();
        if self.flat || n < 2 {
            return vec![0.0; n];
        }
        // Secant k runs from point k to k + 1 (the last one wraps when periodic).
        let segs = if periodic { n } else { n - 1 };
        let d: Vec<f32> = (0..segs)
            .map(|k| {
                let (a, b) = (p[k], p[(k + 1) % n]);
                let dx = if k + 1 == n {
                    b[0] + 360.0 - a[0]
                } else {
                    b[0] - a[0]
                };
                (b[1] - a[1]) / dx
            })
            .collect();
        let mut m: Vec<f32> = (0..n)
            .map(|k| {
                let (before, after) = match (k, periodic) {
                    (0, false) => return d[0],
                    (k, false) if k == n - 1 => return d[n - 2],
                    (0, true) => (d[n - 1], d[0]),
                    (k, _) => (d[k - 1], d[k]),
                };
                if before * after > 0.0 {
                    (before + after) / 2.0
                } else {
                    0.0
                }
            })
            .collect();
        for (k, &dk) in d.iter().enumerate() {
            let j = (k + 1) % n;
            if dk == 0.0 {
                (m[k], m[j]) = (0.0, 0.0);
                continue;
            }
            let (a, b) = (m[k] / dk, m[j] / dk);
            let r = a * a + b * b;
            if r > 9.0 {
                let t = 3.0 / r.sqrt();
                (m[k], m[j]) = (t * a * dk, t * b * dk);
            }
        }
        m
    }

    /// The curve at `x` (hue in degrees, wrapped). Neutral curves return the kind's identity.
    pub fn eval(&self, kind: CurveKind, x: f32) -> f32 {
        self.evaluator(kind)(x)
    }

    /// `n` samples for a 1D LUT: x = i / (n − 1) over 0..1, or i·360/n degrees for hue.
    pub fn bake(&self, kind: CurveKind, n: usize) -> Vec<f32> {
        let f = self.evaluator(kind);
        // Divide per sample (not i × step) so samples land exactly on i/(n-1): the last one is
        // exactly 1.0 and a neutral curve bakes to the identity bit for bit.
        let (span, div) = if kind.periodic() {
            (360.0, n.max(1) as f32)
        } else {
            (1.0, n.saturating_sub(1).max(1) as f32)
        };
        (0..n).map(|i| f(i as f32 * span / div)).collect()
    }

    /// Slopes worked out once, then a cheap per-sample closure.
    fn evaluator(&self, kind: CurveKind) -> impl Fn(f32) -> f32 + '_ {
        let periodic = kind.periodic();
        let m = self.slopes(periodic);
        move |x: f32| {
            let p = &self.points;
            let n = p.len();
            match n {
                0 => return kind.identity(x),
                1 => return p[0][1],
                _ => {}
            }
            let (k, x) = if periodic {
                let h = x.rem_euclid(360.0);
                if h < p[0][0] {
                    (n - 1, h + 360.0)
                } else {
                    (p.iter().rposition(|q| q[0] <= h).unwrap_or(0), h)
                }
            } else if x <= p[0][0] {
                return p[0][1];
            } else if x >= p[n - 1][0] {
                return p[n - 1][1];
            } else {
                (p.iter().rposition(|q| q[0] <= x).unwrap_or(0), x)
            };
            let j = (k + 1) % n;
            let x1 = if j == 0 { p[0][0] + 360.0 } else { p[j][0] };
            let (x0, y0, y1) = (p[k][0], p[k][1], p[j][1]);
            let h = x1 - x0;
            let t = ((x - x0) / h).clamp(0.0, 1.0);
            if self.flat {
                // WGSL `mix(y0, y1, smoothstep(0, 1, t))`, as the M2 band shader did.
                let s = t * t * (3.0 - 2.0 * t);
                return y0 * (1.0 - s) + y1 * s;
            }
            let (t2, t3) = (t * t, t * t * t);
            (2.0 * t3 - 3.0 * t2 + 1.0) * y0
                + (t3 - 2.0 * t2 + t) * h * m[k]
                + (-2.0 * t3 + 3.0 * t2) * y1
                + (t3 - t2) * h * m[j]
        }
    }
}

/// Every curve a grade (or a look) can set. `Default` is neutral.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Curves {
    pub r: Curve,
    pub g: Curve,
    pub b: Curve,
    pub luma: Curve,
    pub hue_hue: Curve,
    pub hue_sat: Curve,
    pub hue_lum: Curve,
    pub lum_sat: Curve,
}

impl Curves {
    pub fn is_neutral(&self) -> bool {
        self.each().iter().all(|(_, c)| c.is_neutral())
    }

    /// Each curve with its kind, in field order.
    pub fn each(&self) -> [(CurveKind, &Curve); 8] {
        use CurveKind::*;
        [
            (Tone, &self.r),
            (Tone, &self.g),
            (Tone, &self.b),
            (Tone, &self.luma),
            (HueShift, &self.hue_hue),
            (HueSat, &self.hue_sat),
            (HueLum, &self.hue_lum),
            (LumSat, &self.lum_sat),
        ]
    }

    fn map(&self, f: impl Fn(CurveKind, &Curve) -> Curve) -> Curves {
        let [r, g, b, luma, hue_hue, hue_sat, hue_lum, lum_sat] = self.each().map(|(k, c)| f(k, c));
        Curves {
            r,
            g,
            b,
            luma,
            hue_hue,
            hue_sat,
            hue_lum,
            lum_sat,
        }
    }

    /// The M2 hue bands as hue-vs-hue/sat/lum curves: one flat point per band centre, so the
    /// curves equal the old smoothstep blend between neighbouring bands. An all-identity set of
    /// band values stays a neutral (empty) curve.
    pub fn from_bands(bands: &[Band; 8]) -> (Curve, Curve, Curve) {
        let curve = |kind: CurveKind, v: &dyn Fn(&Band) -> f32| {
            let points: Vec<[f32; 2]> = BAND_HUES
                .iter()
                .zip(bands)
                .map(|(&h, b)| [h, v(b)])
                .collect();
            if points.iter().all(|&[x, y]| y == kind.identity(x)) {
                Curve::default()
            } else {
                Curve { points, flat: true }
            }
        };
        (
            curve(CurveKind::HueShift, &|b| b.hue_shift),
            curve(CurveKind::HueSat, &|b| b.sat),
            curve(CurveKind::HueLum, &|b| b.lum),
        )
    }

    pub fn check(&self) -> Result<(), Error> {
        self.each().iter().try_for_each(|(k, c)| c.check(*k))
    }

    pub(crate) fn fitted(&self) -> Curves {
        self.map(|k, c| c.fitted(k))
    }

    pub(crate) fn at(&self, s: f32) -> Curves {
        self.map(|k, c| c.at(k, s))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// xorshift64: deterministic "random" without a dependency.
    struct Rng(u64);
    impl Rng {
        fn unit(&mut self) -> f32 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 40) as f32 / (1u64 << 24) as f32
        }
    }

    fn random_curve(rng: &mut Rng, kind: CurveKind, sorted_y: bool) -> Curve {
        let n = 2 + (rng.unit() * 10.0) as usize;
        let span = kind.span();
        let mut xs: Vec<f32> = (0..n)
            .map(|i| (i as f32 + 0.2 + rng.unit() * 0.6) * span / n as f32)
            .collect();
        xs.dedup();
        let (lo, hi) = kind.y_range();
        let mut ys: Vec<f32> = xs.iter().map(|_| lo + (hi - lo) * rng.unit()).collect();
        if sorted_y {
            ys.sort_by(f32::total_cmp);
        }
        let c = Curve {
            points: xs.into_iter().zip(ys).map(|(x, y)| [x, y]).collect(),
            flat: rng.unit() < 0.2,
        };
        c.check(kind).unwrap();
        c
    }

    #[test]
    fn monotone_data_bakes_monotone_and_no_segment_overshoots() {
        let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
        for round in 0..400 {
            let kind = [CurveKind::Tone, CurveKind::LumSat, CurveKind::HueSat][round % 3];
            let c = random_curve(&mut rng, kind, round % 2 == 0);
            let lut = c.bake(kind, LUT_LEN);
            let p = &c.points;
            if round % 2 == 0 && !kind.periodic() {
                assert!(
                    lut.windows(2).all(|w| w[1] >= w[0] - 1e-6),
                    "monotone {c:?}"
                );
            }
            // Between any two neighbouring points the curve stays inside their values.
            let n = p.len();
            for k in 0..if kind.periodic() { n } else { n - 1 } {
                let (a, b) = (p[k], p[(k + 1) % n]);
                let x1 = if k + 1 == n { b[0] + 360.0 } else { b[0] };
                let (lo, hi) = (a[1].min(b[1]) - 1e-5, a[1].max(b[1]) + 1e-5);
                for i in 0..=64 {
                    let x = a[0] + (x1 - a[0]) * i as f32 / 64.0;
                    let y = c.eval(kind, x);
                    assert!((lo..=hi).contains(&y), "overshoot {y} at {x} in {c:?}");
                }
            }
            for &[x, y] in p {
                assert!(
                    (c.eval(kind, x) - y).abs() < 1e-5,
                    "passes through its points"
                );
            }
        }
    }

    #[test]
    fn neutral_is_identity_and_ends_hold() {
        for (kind, c) in Curves::default().each() {
            assert!(c.is_neutral());
            let lut = c.bake(
                kind,
                if kind.periodic() {
                    HUE_LUT_LEN
                } else {
                    LUT_LEN
                },
            );
            let n = lut.len();
            for (i, v) in lut.into_iter().enumerate() {
                let x = if kind.periodic() {
                    i as f32
                } else {
                    i as f32 / (n - 1) as f32
                };
                assert_eq!(v, kind.identity(x));
            }
        }
        // The identity line as points is identity too (both ends included).
        let line = Curve {
            points: vec![[0.0, 0.0], [0.5, 0.5], [1.0, 1.0]],
            flat: false,
        };
        for i in 0..=100 {
            let x = i as f32 / 100.0;
            assert!((line.eval(CurveKind::Tone, x) - x).abs() < 1e-6);
        }
        let mid = Curve {
            points: vec![[0.25, 0.1], [0.75, 0.9]],
            flat: false,
        };
        assert_eq!(mid.eval(CurveKind::Tone, 0.0), 0.1);
        assert_eq!(mid.eval(CurveKind::Tone, 1.0), 0.9);
    }

    #[test]
    fn periodic_curves_wrap_smoothly() {
        let c = Curve {
            points: vec![[20.0, 0.5], [120.0, 1.5], [300.0, 0.8]],
            flat: false,
        };
        let k = CurveKind::HueSat;
        for h in [0.0, 10.0, 20.0, 200.0, 310.0, 359.9] {
            assert!((c.eval(k, h) - c.eval(k, h + 360.0)).abs() < 1e-5);
            assert!((c.eval(k, h) - c.eval(k, h - 720.0)).abs() < 1e-5);
        }
        // Continuous across 360 → 0 and across the first point.
        assert!((c.eval(k, 359.999) - c.eval(k, 0.0)).abs() < 1e-3);
        assert!((c.eval(k, 19.999) - c.eval(k, 20.0)).abs() < 1e-3);
        let lut = c.bake(k, HUE_LUT_LEN);
        assert_eq!(lut.len(), 360);
        assert!((lut[0] - lut[359]).abs() < 0.05, "no seam at 0°");
        let one = Curve {
            points: vec![[90.0, 1.2]],
            flat: false,
        };
        assert_eq!(one.bake(k, 4), vec![1.2; 4]);
    }

    #[test]
    fn hostile_curves_are_refused() {
        let k = CurveKind::Tone;
        let bad = [
            vec![[0.5, 0.2], [0.4, 0.3]],
            vec![[0.5, 0.2], [0.5, 0.3]],
            vec![[0.1, f32::NAN]],
            vec![[f32::INFINITY, 0.2]],
            vec![[1.5, 0.2]],
            vec![[0.5, 1.2]],
            vec![[0.5, 0.2], [0.5001, 0.3]],
            (0..33).map(|i| [i as f32 / 40.0, 0.5]).collect(),
        ];
        for points in bad {
            assert!(
                Curve {
                    points,
                    flat: false
                }
                .check(k)
                .is_err()
            );
        }
        let hue = Curve {
            points: vec![[360.0, 0.0]],
            flat: false,
        };
        assert!(hue.check(CurveKind::HueShift).is_err(), "360° is 0°");
        assert!(hue.check(CurveKind::Tone).is_err());
        let max = Curve {
            points: (0..32).map(|i| [i as f32 / 31.0, 0.5]).collect(),
            flat: false,
        };
        assert!(max.check(k).is_ok());
    }
}
