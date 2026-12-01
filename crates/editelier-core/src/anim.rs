//! Keyframed parameters (D26, R07 §2): each animatable property is a fixed value or a list of keys
//! in media time (clips: source time; titles: title time), so trims and splits never move keys.

use crate::Error;
use craft_time::Tick;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::ops::RangeInclusive;
use std::sync::Arc;

/// What can be animated. `X`/`Y` are offsets in canvas units (1.0 = the canvas width/height),
/// `Rotation` is in degrees, `Volume` in dB on top of the clip gain.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Prop {
    Opacity,
    X,
    Y,
    Scale,
    Rotation,
    Volume,
}

impl Prop {
    pub fn default_value(self) -> f32 {
        match self {
            Prop::Opacity | Prop::Scale => 1.0,
            _ => 0.0,
        }
    }

    pub fn range(self) -> RangeInclusive<f32> {
        match self {
            Prop::Opacity => 0.0..=1.0,
            Prop::X | Prop::Y => -10.0..=10.0,
            Prop::Scale => 0.0..=20.0,
            Prop::Rotation => -3600.0..=3600.0,
            Prop::Volume => -96.0..=24.0,
        }
    }

    pub(crate) fn check(self, v: f32) -> Result<(), Error> {
        if self.range().contains(&v) {
            Ok(())
        } else {
            Err(Error::Invalid(
                "that value is out of range for the property",
            ))
        }
    }
}

/// How a segment eases from its key to the next. Presets are the CSS cubic-Bézier values; the UI
/// names them Linear, Ease in, Ease out, Smooth and Hold.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ease {
    /// Keep this key's value until the next key (a step).
    Hold,
    #[default]
    Linear,
    /// CSS ease-in (0.42, 0, 1, 1).
    In,
    /// CSS ease-out (0, 0, 0.58, 1).
    Out,
    /// CSS ease-in-out (0.42, 0, 0.58, 1), "Smooth" in the UI.
    InOut,
    /// Custom `[x1, y1, x2, y2]`; x1 and x2 in 0..=1 so the curve is a function of time.
    Bezier([f32; 4]),
}

impl Ease {
    /// Eased progress for linear progress `u` in 0..=1.
    pub fn apply(self, u: f64) -> f64 {
        let u = u.clamp(0.0, 1.0);
        let b = |x1: f64, y1: f64, x2: f64, y2: f64| bezier(x1, y1, x2, y2, u);
        match self {
            Ease::Hold => {
                if u >= 1.0 {
                    1.0
                } else {
                    0.0
                }
            }
            Ease::Linear => u,
            Ease::In => b(0.42, 0.0, 1.0, 1.0),
            Ease::Out => b(0.0, 0.0, 0.58, 1.0),
            Ease::InOut => b(0.42, 0.0, 0.58, 1.0),
            Ease::Bezier([x1, y1, x2, y2]) => b(x1.into(), y1.into(), x2.into(), y2.into()),
        }
    }

    pub(crate) fn validate(&self) -> Result<(), Error> {
        match self {
            Ease::Bezier(c)
                if !c.iter().all(|v| v.is_finite())
                    || !(0.0..=1.0).contains(&c[0])
                    || !(0.0..=1.0).contains(&c[2]) =>
            {
                Err(Error::Invalid(
                    "curve handles must be finite with x between 0 and 1",
                ))
            }
            _ => Ok(()),
        }
    }
}

/// y of the CSS cubic Bézier (0,0)-(x1,y1)-(x2,y2)-(1,1) at x = `u`. x(s) is monotonic for x1, x2
/// in 0..=1, so bisection always converges; 48 halvings reach f64 precision, deterministically.
fn bezier(x1: f64, y1: f64, x2: f64, y2: f64, u: f64) -> f64 {
    let cubic = |p1: f64, p2: f64, s: f64| {
        let r = 1.0 - s;
        3.0 * r * r * s * p1 + 3.0 * r * s * s * p2 + s * s * s
    };
    let (mut lo, mut hi) = (0.0, 1.0);
    for _ in 0..48 {
        let mid = 0.5 * (lo + hi);
        if cubic(x1, x2, mid) < u {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    cubic(y1, y2, 0.5 * (lo + hi))
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Key {
    /// Media time.
    pub t: Tick,
    pub v: f32,
    /// Easing of the segment from this key to the next.
    #[serde(default)]
    pub ease: Ease,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Param {
    Fixed(f32),
    /// Sorted by `t`, never empty.
    Keys(Arc<Vec<Key>>),
}

impl Param {
    /// Value at media time `t`: held before the first key and after the last.
    pub fn at(&self, t: Tick) -> Option<f32> {
        let keys = match self {
            Param::Fixed(v) => return Some(*v),
            Param::Keys(k) => k,
        };
        let i = keys.partition_point(|k| k.t <= t);
        let (a, b) = match (i.checked_sub(1).and_then(|i| keys.get(i)), keys.get(i)) {
            (Some(a), Some(b)) => (a, b),
            (Some(k), None) | (None, Some(k)) => return Some(k.v),
            (None, None) => return None,
        };
        let u = (t - a.t).0 as f64 / (b.t - a.t).0 as f64;
        let e = a.ease.apply(u);
        Some((f64::from(a.v) + (f64::from(b.v) - f64::from(a.v)) * e) as f32)
    }
}

/// A clip's or title's animated properties; absent properties keep their default value.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Anim(pub BTreeMap<Prop, Param>);

impl Anim {
    /// Load-time check (hostile file): what `SetParam` / `SetKey` allow, keys sorted and unique.
    pub(crate) fn validate(&self) -> Result<(), Error> {
        for (prop, param) in &self.0 {
            match param {
                Param::Fixed(v) => prop.check(*v)?,
                Param::Keys(keys) => {
                    if keys.is_empty() || !keys.windows(2).all(|w| w[0].t < w[1].t) {
                        return Err(Error::Invalid("keyframes are missing or out of order"));
                    }
                    for k in keys.iter() {
                        prop.check(k.v)?;
                        k.ease.validate()?;
                    }
                }
            }
        }
        Ok(())
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn at(&self, prop: Prop, t: Tick) -> f32 {
        self.0
            .get(&prop)
            .and_then(|p| p.at(t))
            .unwrap_or(prop.default_value())
    }

    /// Resolved transform at media time `t`.
    pub fn xf(&self, t: Tick) -> Xf {
        Xf {
            x: self.at(Prop::X, t),
            y: self.at(Prop::Y, t),
            scale: self.at(Prop::Scale, t),
            rotation: self.at(Prop::Rotation, t),
        }
    }
}

/// Position offset (canvas units), uniform scale and rotation (degrees) on top of the layer's
/// default placement (clips: fitted; titles: their `position`).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Xf {
    pub x: f32,
    pub y: f32,
    pub scale: f32,
    pub rotation: f32,
}

impl Xf {
    pub const IDENTITY: Xf = Xf {
        x: 0.0,
        y: 0.0,
        scale: 1.0,
        rotation: 0.0,
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_hit_css_reference_points() {
        // Ends are exact; mid-points against the CSS curves (y at x = 0.5).
        for e in [Ease::Linear, Ease::In, Ease::Out, Ease::InOut] {
            assert!(e.apply(0.0).abs() < 1e-9 && (e.apply(1.0) - 1.0).abs() < 1e-9);
        }
        assert!((Ease::InOut.apply(0.5) - 0.5).abs() < 1e-9, "symmetric");
        assert!((Ease::In.apply(0.5) - 0.3153).abs() < 1e-3);
        assert!((Ease::Out.apply(0.5) - 0.6847).abs() < 1e-3);
        assert_eq!(Ease::Hold.apply(0.99), 0.0);
        assert!((Ease::Bezier([0.0, 0.0, 1.0, 1.0]).apply(0.25) - 0.25).abs() < 1e-9);
        assert!(Ease::Bezier([1.5, 0.0, 0.5, 1.0]).validate().is_err());
    }

    #[test]
    fn keys_interpolate_and_hold_outside() {
        let k = |t, v, ease| Key {
            t: Tick(t),
            v,
            ease,
        };
        let p = Param::Keys(Arc::new(vec![
            k(10, 0.0, Ease::Linear),
            k(20, 1.0, Ease::Hold),
            k(30, 0.0, Ease::Linear),
        ]));
        assert_eq!(p.at(Tick(0)), Some(0.0));
        assert_eq!(p.at(Tick(15)), Some(0.5));
        assert_eq!(p.at(Tick(25)), Some(1.0), "hold");
        assert_eq!(p.at(Tick(30)), Some(0.0));
        assert_eq!(p.at(Tick(99)), Some(0.0));
        assert_eq!(Param::Keys(Arc::new(vec![])).at(Tick(0)), None);
        let a = Anim::default();
        assert_eq!(a.xf(Tick(0)), Xf::IDENTITY);
        assert_eq!(a.at(Prop::Opacity, Tick(0)), 1.0);
    }
}
