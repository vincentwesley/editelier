//! Crop, straighten and slow pan/zoom of a clip's picture (D27): part of the clip transform. The
//! compositor shows [`Framing::window`] of the upright picture, fitted into the canvas, then
//! applies the layer transform ([`crate::Xf`]) on top. Works on any video clip; stills use it most.

use crate::{Ease, Error};
use serde::{Deserialize, Serialize};
use std::ops::RangeInclusive;

/// Crop aspect preset. `Free` keeps the crop rectangle as drawn; the others take the largest
/// rectangle of that shape centred in it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Aspect {
    #[default]
    #[serde(rename = "free")]
    Free,
    #[serde(rename = "1:1")]
    Square,
    #[serde(rename = "4:5")]
    Portrait,
    #[serde(rename = "9:16")]
    Vertical,
    #[serde(rename = "16:9")]
    Wide,
}

impl Aspect {
    /// Width over height, `None` for free.
    pub fn ratio(self) -> Option<f64> {
        match self {
            Aspect::Free => None,
            Aspect::Square => Some(1.0),
            Aspect::Portrait => Some(4.0 / 5.0),
            Aspect::Vertical => Some(9.0 / 16.0),
            Aspect::Wide => Some(16.0 / 9.0),
        }
    }
}

/// `[x, y, w, h]`, top-left origin, in 0..1 of the parent (the straightened picture for a crop,
/// the crop for a pan/zoom window).
pub type Rect = [f32; 4];

/// The whole parent.
pub const FULL: Rect = [0.0, 0.0, 1.0, 1.0];

/// Straighten range in degrees (positive turns the picture clockwise).
pub const ANGLE_RANGE: RangeInclusive<f32> = -45.0..=45.0;

/// Smallest crop or pan/zoom side, as a fraction of its parent.
pub const MIN_SIDE: f32 = 0.02;

/// Slow pan/zoom (Ken Burns): the shown window moves from `from` to `to` (both inside the crop)
/// over the clip, eased.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanZoom {
    pub from: Rect,
    pub to: Rect,
    #[serde(default = "smooth")]
    pub ease: Ease,
}

fn smooth() -> Ease {
    Ease::InOut
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Framing {
    /// In the straightened picture.
    pub crop: Rect,
    pub aspect: Aspect,
    /// Straighten, degrees clockwise.
    pub angle: f32,
    pub pan: Option<PanZoom>,
}

impl Default for Framing {
    fn default() -> Self {
        Framing {
            crop: FULL,
            aspect: Aspect::Free,
            angle: 0.0,
            pan: None,
        }
    }
}

/// What a clip shows at one moment, in upright source pixels: the window centre and size and
/// the straighten angle (degrees clockwise). Window point `d` (pixels from its centre, y down)
/// samples the source at `center + R(-angle) d`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Window {
    pub center: [f64; 2],
    pub size: [f64; 2],
    pub angle: f64,
}

impl Window {
    /// Whole-pixel size the window is shown at (still export, compositor fit), at least 1x1.
    pub fn pixels(&self) -> (u32, u32) {
        let px = |v: f64| (v.round() as u32).max(1);
        (px(self.size[0]), px(self.size[1]))
    }
}

fn rect_ok(r: &Rect) -> bool {
    r.iter().all(|v| v.is_finite())
        && r[0] >= 0.0
        && r[1] >= 0.0
        && r[2] >= MIN_SIDE
        && r[3] >= MIN_SIDE
        && r[0] + r[2] <= 1.0 + 1e-4
        && r[1] + r[3] <= 1.0 + 1e-4
}

impl Framing {
    pub fn is_identity(&self) -> bool {
        *self == Framing::default()
    }

    pub fn validate(&self) -> Result<(), Error> {
        if !rect_ok(&self.crop) {
            return Err(Error::Invalid(
                "the crop must lie inside the picture and be at least 2 % of it on each side",
            ));
        }
        if !ANGLE_RANGE.contains(&self.angle) {
            return Err(Error::Invalid(
                "straighten must be between -45 and 45 degrees",
            ));
        }
        if let Some(p) = &self.pan {
            if !rect_ok(&p.from) || !rect_ok(&p.to) {
                return Err(Error::Invalid(
                    "pan and zoom windows must lie inside the crop and be at least 2 % of it",
                ));
            }
            p.ease.validate()?;
        }
        Ok(())
    }

    /// The window at pan/zoom progress `u` (0..1 over the clip) of an upright `src`-sized
    /// picture. With a straighten angle the window shrinks about its centre until it lies inside
    /// the picture (no empty corners).
    pub fn window(&self, u: f64, src: (u32, u32)) -> Window {
        let (w, h) = (f64::from(src.0.max(1)), f64::from(src.1.max(1)));
        let c = self.crop.map(f64::from);
        let (mut cx, mut cy) = ((c[0] + c[2] / 2.0) * w, (c[1] + c[3] / 2.0) * h);
        let (mut cw, mut ch) = (c[2] * w, c[3] * h);
        if let Some(r) = self.aspect.ratio() {
            if cw / ch > r {
                cw = ch * r;
            } else {
                ch = cw / r;
            }
        }
        if let Some(p) = &self.pan {
            let e = p.ease.apply(u.clamp(0.0, 1.0));
            let r: [f64; 4] =
                std::array::from_fn(|i| f64::from(p.from[i]) + f64::from(p.to[i] - p.from[i]) * e);
            cx += (r[0] + r[2] / 2.0 - 0.5) * cw;
            cy += (r[1] + r[3] / 2.0 - 0.5) * ch;
            cw *= r[2];
            ch *= r[3];
        }
        let angle = f64::from(self.angle);
        let (sin, cos) = (-angle).to_radians().sin_cos();
        // Straightened picture -> source: rotate about the picture centre by -angle (y down).
        let rot = |x: f64, y: f64| (cos * x - sin * y, sin * x + cos * y);
        let (dx, dy) = rot(cx - w / 2.0, cy - h / 2.0);
        let (sx, sy) = ((w / 2.0 + dx).clamp(0.0, w), (h / 2.0 + dy).clamp(0.0, h));
        let mut s: f64 = 1.0;
        for (kx, ky) in [(1.0, 1.0), (1.0, -1.0), (-1.0, 1.0), (-1.0, -1.0)] {
            let (vx, vy) = rot(kx * cw / 2.0, ky * ch / 2.0);
            for (v, p, lim) in [(vx, sx, w), (vy, sy, h)] {
                if v > 1e-9 {
                    s = s.min((lim - p) / v);
                } else if v < -1e-9 {
                    s = s.min(p / -v);
                }
            }
        }
        let s = s.max(1e-3);
        Window {
            center: [sx, sy],
            size: [cw * s, ch * s],
            angle,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: [f64; 2], b: [f64; 2]) -> bool {
        (a[0] - b[0]).abs() < 1e-6 && (a[1] - b[1]).abs() < 1e-6
    }

    #[test]
    fn identity_shows_the_whole_picture() {
        let w = Framing::default().window(0.3, (400, 300));
        assert!(close(w.center, [200.0, 150.0]) && close(w.size, [400.0, 300.0]));
        assert_eq!(w.angle, 0.0);
    }

    #[test]
    fn aspect_presets_take_the_largest_centred_rect() {
        let f = |aspect| Framing {
            aspect,
            ..Default::default()
        };
        let w = f(Aspect::Square).window(0.0, (400, 300));
        assert!(close(w.size, [300.0, 300.0]) && close(w.center, [200.0, 150.0]));
        let w = f(Aspect::Portrait).window(0.0, (400, 300));
        assert!(close(w.size, [240.0, 300.0]));
        let w = f(Aspect::Vertical).window(0.0, (1920, 1080));
        assert!(close(w.size, [607.5, 1080.0]));
        let w = f(Aspect::Wide).window(0.0, (1000, 1000));
        assert!(close(w.size, [1000.0, 562.5]));
    }

    #[test]
    fn pan_zoom_moves_inside_the_crop_eased() {
        let f = Framing {
            crop: [0.5, 0.0, 0.5, 1.0],
            pan: Some(PanZoom {
                from: FULL,
                to: [0.5, 0.5, 0.5, 0.5],
                ease: Ease::Linear,
            }),
            ..Default::default()
        };
        let a = f.window(0.0, (400, 200));
        assert!(close(a.center, [300.0, 100.0]) && close(a.size, [200.0, 200.0]));
        let b = f.window(1.0, (400, 200));
        assert!(close(b.center, [350.0, 150.0]) && close(b.size, [100.0, 100.0]));
        let m = f.window(0.5, (400, 200));
        assert!(close(m.size, [150.0, 150.0]));
    }

    #[test]
    fn straighten_shrinks_the_window_inside_the_picture() {
        let f = Framing {
            angle: 10.0,
            ..Default::default()
        };
        let w = f.window(0.0, (400, 300));
        assert!(close(w.center, [200.0, 150.0]));
        assert!(w.size[0] < 400.0 && (w.size[0] / w.size[1] - 4.0 / 3.0).abs() < 1e-9);
        // Every corner maps inside the source.
        let (s, c) = (-10f64).to_radians().sin_cos();
        for (kx, ky) in [(1.0, 1.0), (1.0, -1.0), (-1.0, 1.0), (-1.0, -1.0)] {
            let (x, y) = (kx * w.size[0] / 2.0, ky * w.size[1] / 2.0);
            let (px, py) = (200.0 + c * x - s * y, 150.0 + s * x + c * y);
            assert!((-1e-6..=400.0 + 1e-6).contains(&px) && (-1e-6..=300.0 + 1e-6).contains(&py));
        }
    }

    #[test]
    fn validation_rejects_bad_numbers() {
        let ok = Framing::default();
        assert!(ok.validate().is_ok());
        for bad in [
            Framing {
                crop: [0.5, 0.0, 0.6, 1.0],
                ..ok
            },
            Framing {
                crop: [f32::NAN, 0.0, 1.0, 1.0],
                ..ok
            },
            Framing {
                crop: [0.0, 0.0, 0.001, 1.0],
                ..ok
            },
            Framing { angle: 46.0, ..ok },
            Framing {
                angle: f32::INFINITY,
                ..ok
            },
            Framing {
                pan: Some(PanZoom {
                    from: FULL,
                    to: [0.0, 0.0, 2.0, 1.0],
                    ease: Ease::Linear,
                }),
                ..ok
            },
            Framing {
                pan: Some(PanZoom {
                    from: FULL,
                    to: FULL,
                    ease: Ease::Bezier([2.0, 0.0, 1.0, 1.0]),
                }),
                ..ok
            },
        ] {
            assert!(bad.validate().is_err(), "{bad:?}");
        }
        let j: Framing = serde_json::from_str(r#"{"aspect":"4:5","angle":2.5}"#).unwrap();
        assert_eq!((j.aspect, j.crop), (Aspect::Portrait, FULL));
        assert!(serde_json::from_str::<Framing>(r#"{"aspect":"3:2"}"#).is_err());
        assert!(serde_json::from_str::<Framing>(r#"{"zoom":2}"#).is_err());
    }
}
