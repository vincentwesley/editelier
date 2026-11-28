//! Colour grade model (D24): what a clip's grade is, the built-in look library, look strength and
//! the resolved parameters the renderer draws with. Field units and ranges: `looks/README.md`.

use crate::{Error, Id, Project};
use serde::{Deserialize, Serialize};
use std::ops::RangeInclusive;
use std::sync::OnceLock;

/// ACEScct code value of 18 % grey, the default contrast pivot.
pub const PIVOT_GREY: f32 = 0.413_588;

type R = RangeInclusive<f32>;
const EV: R = -3.0..=3.0;
const UNIT: R = -1.0..=1.0;
const AMOUNT: R = 0.0..=1.0;
const GAIN: R = 0.0..=2.0;
const HUE: R = 0.0..=360.0;
const STRENGTH: R = 0.0..=1.5;

/// `v` clamped into `r`; non-finite values fall back to `identity`.
fn fit(v: f32, r: R, identity: f32) -> f32 {
    if v.is_finite() {
        v.clamp(*r.start(), *r.end())
    } else {
        identity
    }
}

/// Exact at both ends: `t == 0` gives `a`, `t == 1` gives `b`.
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a * (1.0 - t) + b * t
}

/// Per-clip correction applied before the look: exposure in EV, white balance −1..1.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Fix {
    pub exposure: f32,
    pub temp: f32,
    pub tint: f32,
}

impl Fix {
    fn fitted(&self) -> Fix {
        Fix {
            exposure: fit(self.exposure, EV, 0.0),
            temp: fit(self.temp, UNIT, 0.0),
            tint: fit(self.tint, UNIT, 0.0),
        }
    }
}

/// Split toning: OKLCh hue + amount for shadows and highlights, and where they cross over.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Split {
    pub sh_hue: f32,
    pub sh_amt: f32,
    pub hi_hue: f32,
    pub hi_amt: f32,
    pub balance: f32,
}

/// One of the 8 hue bands (centres 30, 60, 100, 140, 200, 260, 300, 330° OKLCh).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Band {
    pub hue_shift: f32,
    pub sat: f32,
    pub lum: f32,
}

impl Default for Band {
    fn default() -> Self {
        Band {
            hue_shift: 0.0,
            sat: 1.0,
            lum: 0.0,
        }
    }
}

/// A look's tone and colour parameters (R06 §6.1). `Default` is identity.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LookParams {
    pub exposure: f32,
    pub temp: f32,
    pub tint: f32,
    pub contrast: f32,
    pub pivot: f32,
    pub toe: f32,
    pub shoulder: f32,
    /// Output code values (0–255 scale) per channel, after the DRT.
    pub black_lift: [f32; 3],
    /// Output code value (0–255 scale), after the DRT.
    pub white_cap: f32,
    pub sat: f32,
    pub vibrance: f32,
    pub split: Split,
    pub bands: [Band; 8],
    /// Mono luminance weights; `None` = the renderer's default luma.
    pub mix: Option<[f32; 3]>,
}

impl Default for LookParams {
    fn default() -> Self {
        LookParams {
            exposure: 0.0,
            temp: 0.0,
            tint: 0.0,
            contrast: 1.0,
            pivot: PIVOT_GREY,
            toe: 0.0,
            shoulder: 0.0,
            black_lift: [0.0; 3],
            white_cap: 255.0,
            sat: 1.0,
            vibrance: 0.0,
            split: Split::default(),
            bands: [Band::default(); 8],
            mix: None,
        }
    }
}

impl LookParams {
    /// The look at `strength` (0..=1.5): every parameter lerped from identity, extrapolated past
    /// 1.0 and clamped to its range. 0 is identity and 1 the look, exactly. Hues and `mix` are kept
    /// for any strength above 0 (their amounts carry the strength).
    pub fn at(&self, strength: f32) -> LookParams {
        let s = fit(strength, STRENGTH, 1.0);
        let i = LookParams::default();
        let m = |a: f32, b: f32| lerp(a, b, s);
        let keep = |v: f32| if s > 0.0 { v } else { 0.0 };
        let (is, ls) = (i.split, self.split);
        LookParams {
            exposure: m(i.exposure, self.exposure),
            temp: m(i.temp, self.temp),
            tint: m(i.tint, self.tint),
            contrast: m(i.contrast, self.contrast),
            pivot: m(i.pivot, self.pivot),
            toe: m(i.toe, self.toe),
            shoulder: m(i.shoulder, self.shoulder),
            black_lift: std::array::from_fn(|k| m(i.black_lift[k], self.black_lift[k])),
            white_cap: m(i.white_cap, self.white_cap),
            sat: m(i.sat, self.sat),
            vibrance: m(i.vibrance, self.vibrance),
            split: Split {
                sh_hue: keep(ls.sh_hue),
                sh_amt: m(is.sh_amt, ls.sh_amt),
                hi_hue: keep(ls.hi_hue),
                hi_amt: m(is.hi_amt, ls.hi_amt),
                balance: m(is.balance, ls.balance),
            },
            bands: std::array::from_fn(|k| {
                let (a, b) = (i.bands[k], self.bands[k]);
                Band {
                    hue_shift: m(a.hue_shift, b.hue_shift),
                    sat: m(a.sat, b.sat),
                    lum: m(a.lum, b.lum),
                }
            }),
            mix: self.mix.filter(|_| s > 0.0),
        }
        .fitted()
    }

    fn fitted(&self) -> LookParams {
        let i = LookParams::default();
        let sp = self.split;
        LookParams {
            exposure: fit(self.exposure, EV, 0.0),
            temp: fit(self.temp, UNIT, 0.0),
            tint: fit(self.tint, UNIT, 0.0),
            contrast: fit(self.contrast, 0.25..=2.5, 1.0),
            pivot: fit(self.pivot, AMOUNT, i.pivot),
            toe: fit(self.toe, UNIT, 0.0),
            shoulder: fit(self.shoulder, UNIT, 0.0),
            black_lift: self.black_lift.map(|v| fit(v, 0.0..=64.0, 0.0)),
            white_cap: fit(self.white_cap, 128.0..=255.0, 255.0),
            sat: fit(self.sat, GAIN, 1.0),
            vibrance: fit(self.vibrance, UNIT, 0.0),
            split: Split {
                sh_hue: fit(sp.sh_hue, HUE, 0.0),
                sh_amt: fit(sp.sh_amt, AMOUNT, 0.0),
                hi_hue: fit(sp.hi_hue, HUE, 0.0),
                hi_amt: fit(sp.hi_amt, AMOUNT, 0.0),
                balance: fit(sp.balance, UNIT, 0.0),
            },
            bands: self.bands.map(|b| Band {
                hue_shift: fit(b.hue_shift, -45.0..=45.0, 0.0),
                sat: fit(b.sat, GAIN, 1.0),
                lum: fit(b.lum, UNIT, 0.0),
            }),
            mix: self.mix.map(|m| m.map(|v| fit(v, AMOUNT, 0.0))),
        }
    }
}

/// Film layer (R06 §4.3). `Default` is off.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Film {
    pub halation: f32,
    /// Relative blur radius, 1 = "mid".
    pub halation_radius: f32,
    pub bloom: f32,
    pub grain: f32,
    /// Grain size in output pixels.
    pub grain_size: f32,
    pub vignette: f32,
    /// Letterbox bar aspect ratio (e.g. 2.39); `None` = no bars.
    pub matte: Option<f32>,
}

impl Default for Film {
    fn default() -> Self {
        Film {
            halation: 0.0,
            halation_radius: 1.0,
            bloom: 0.0,
            grain: 0.0,
            grain_size: 1.0,
            vignette: 0.0,
            matte: None,
        }
    }
}

impl Film {
    /// A look's film at `strength`: amounts scale from off; radius, size and matte are kept above 0.
    fn at(&self, strength: f32) -> Film {
        let s = fit(strength, STRENGTH, 1.0);
        Film {
            halation: self.halation * s,
            bloom: self.bloom * s,
            grain: self.grain * s,
            vignette: self.vignette * s,
            ..if s > 0.0 { *self } else { Film::default() }
        }
        .fitted()
    }

    fn fitted(&self) -> Film {
        Film {
            halation: fit(self.halation, AMOUNT, 0.0),
            halation_radius: fit(self.halation_radius, 0.25..=4.0, 1.0),
            bloom: fit(self.bloom, AMOUNT, 0.0),
            grain: fit(self.grain, AMOUNT, 0.0),
            grain_size: fit(self.grain_size, 0.5..=4.0, 1.0),
            vignette: fit(self.vignette, AMOUNT, 0.0),
            matte: self
                .matte
                .and_then(|a| a.is_finite().then(|| a.clamp(1.0, 3.0))),
        }
    }
}

/// A built-in (or later imported) look: MIT JSON in `looks/`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Look {
    /// Kebab-case, stable; what `Grade.look` stores.
    pub id: String,
    pub name: String,
    pub blurb: String,
    pub version: u32,
    /// Floor for the grade's skin protect while this look is applied (0..=1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skin_protect_min: Option<f32>,
    pub params: LookParams,
    pub film: Film,
}

impl Look {
    /// Parse and validate one look file; every value must already be inside its range.
    fn parse(json: &str) -> Result<Look, Error> {
        let l: Look = serde_json::from_str(json).map_err(|e| Error::Json(e.to_string()))?;
        let kebab = !l.id.is_empty()
            && l.id.split('-').all(|w| {
                !w.is_empty()
                    && w.bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
            });
        if !kebab || l.name.trim().is_empty() || l.blurb.trim().is_empty() {
            return Err(Error::Invalid(
                "a look needs a kebab-case id, a name and a blurb",
            ));
        }
        if l.params.fitted() != l.params
            || l.film.fitted() != l.film
            || l.skin_protect_min.is_some_and(|v| !AMOUNT.contains(&v))
        {
            return Err(Error::Invalid("a look value is out of range"));
        }
        Ok(l)
    }
}

const BUILTIN: [&str; 12] = [
    include_str!("../looks/sunlit-film.json"),
    include_str!("../looks/quiet-street.json"),
    include_str!("../looks/blue-hour-room.json"),
    include_str!("../looks/warm-close-up.json"),
    include_str!("../looks/clean-pop.json"),
    include_str!("../looks/golden-hour.json"),
    include_str!("../looks/teal-and-ember.json"),
    include_str!("../looks/faded-memory.json"),
    include_str!("../looks/print-classic.json"),
    include_str!("../looks/neon-night.json"),
    include_str!("../looks/silver.json"),
    include_str!("../looks/natural.json"),
];

/// The looks a grade can name.
#[derive(Clone, Debug, PartialEq)]
pub struct Library {
    looks: Vec<Look>,
}

impl Library {
    /// The 12 built-in looks, in strip order, parsed and validated once.
    pub fn builtin() -> &'static Library {
        static LIB: OnceLock<Library> = OnceLock::new();
        LIB.get_or_init(|| Library {
            looks: BUILTIN
                .iter()
                .map(|j| Look::parse(j).expect("built-in looks are valid (unit-tested)"))
                .collect(),
        })
    }

    pub fn looks(&self) -> &[Look] {
        &self.looks
    }

    pub fn get(&self, id: &str) -> Option<&Look> {
        self.looks.iter().find(|l| l.id == id)
    }
}

/// A clip's (or the project's) grade, stored in the project file. `Default` is neutral.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Grade {
    pub fix: Fix,
    /// Look id from the [`Library`]; `None` = no look.
    pub look: Option<String>,
    /// 0..=1.5.
    pub strength: f32,
    /// Film override; `None` = the look's film.
    pub film: Option<Film>,
    /// 0..=1.
    pub skin_protect: f32,
}

impl Default for Grade {
    fn default() -> Self {
        Grade {
            fix: Fix::default(),
            look: None,
            strength: 1.0,
            film: None,
            skin_protect: 0.7,
        }
    }
}

/// What the renderer draws with: strength already applied, every value in range.
#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedGrade {
    pub fix: Fix,
    pub look: LookParams,
    pub film: Film,
    pub skin_protect: f32,
}

impl Grade {
    /// Resolve against `lib`. An unknown look id (e.g. from a newer build) resolves to no look;
    /// out-of-range or non-finite values from a file are clamped, never passed on.
    pub fn resolve(&self, lib: &Library) -> ResolvedGrade {
        let look = self.look.as_deref().and_then(|id| lib.get(id));
        let s = fit(self.strength, STRENGTH, 1.0);
        let film = match (&self.film, look) {
            (Some(f), _) => f.fitted(),
            (None, Some(l)) => l.film.at(s),
            (None, None) => Film::default(),
        };
        ResolvedGrade {
            fix: self.fix.fitted(),
            look: look.map_or_else(LookParams::default, |l| l.params.at(s)),
            film,
            skin_protect: fit(self.skin_protect, AMOUNT, 0.7)
                .max(look.and_then(|l| l.skin_protect_min).unwrap_or(0.0)),
        }
    }

    /// Strict check for commands: every value in range, look id known.
    pub(crate) fn validate(&self) -> Result<(), Error> {
        let in_range = |v: f32, r: R| r.contains(&v);
        let ok = self.fix.fitted() == self.fix
            && in_range(self.strength, STRENGTH)
            && in_range(self.skin_protect, AMOUNT)
            && self.film.as_ref().is_none_or(|f| f.fitted() == *f);
        if !ok {
            return Err(Error::Invalid("a grade value is out of range"));
        }
        if let Some(id) = &self.look
            && Library::builtin().get(id).is_none()
        {
            return Err(Error::Invalid("unknown look"));
        }
        Ok(())
    }

    /// No look and a neutral fix: such a clip takes the project grade (D24).
    fn follows_project(&self) -> bool {
        self.look.is_none() && self.fix == Fix::default()
    }
}

/// Which part of a grade `set_grade` copies.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GradeParts {
    #[default]
    All,
    Fix,
    /// Look id, strength and skin protect.
    Look,
    Film,
}

impl Project {
    /// The grade clip `id` renders with: its own, or the project grade when the clip has no look
    /// and a neutral fix. `None` when no main-track clip has that id.
    pub fn grade_of(&self, id: Id) -> Option<&Grade> {
        let c = self.timeline.main.iter().find(|c| c.id == id)?;
        Some(match &self.timeline.project_grade {
            Some(g) if c.grade.follows_project() => g,
            _ => &c.grade,
        })
    }

    /// [`Project::grade_of`] resolved against `lib`.
    pub fn resolved_grade(&self, id: Id, lib: &Library) -> Option<ResolvedGrade> {
        self.grade_of(id).map(|g| g.resolve(lib))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_builtin_looks_parse_with_unique_ids_in_range() {
        let lib = Library::builtin();
        assert_eq!(lib.looks().len(), 12);
        let mut ids: Vec<_> = lib.looks().iter().map(|l| l.id.as_str()).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), 12, "look ids are unique");
        for l in lib.looks() {
            assert_eq!(l.params.fitted(), l.params, "{} in range", l.id);
            assert_eq!(l.film.fitted(), l.film, "{} film in range", l.id);
            assert_ne!(l.params, LookParams::default(), "{} does something", l.id);
        }
        let names: Vec<_> = lib.looks().iter().map(|l| l.name.as_str()).collect();
        assert_eq!(names[0], "Sunlit Film");
        assert_eq!(names[11], "Natural");
        let teal = Grade {
            look: Some("teal-and-ember".into()),
            skin_protect: 0.2,
            ..Grade::default()
        };
        assert_eq!(teal.resolve(lib).skin_protect, 0.8, "look floor wins");
        let high = Grade {
            skin_protect: 0.9,
            ..teal
        };
        assert_eq!(high.resolve(lib).skin_protect, 0.9, "clip above floor kept");
    }

    #[test]
    fn strength_zero_is_identity_one_is_the_look_and_extrapolation_clamps() {
        for l in Library::builtin().looks() {
            assert_eq!(l.params.at(0.0), LookParams::default(), "{}", l.id);
            assert_eq!(l.params.at(1.0), l.params, "{}", l.id);
            assert_eq!(l.film.at(0.0), Film::default(), "{}", l.id);
            assert_eq!(l.film.at(1.0), l.film, "{}", l.id);
            let x = l.params.at(1.5);
            assert_eq!(x.fitted(), x, "{} at 150 % stays in range", l.id);
            assert_eq!(l.params.at(9.0), x, "{} strength clamps to 1.5", l.id);
        }
        let silver = Library::builtin().get("silver").unwrap();
        assert_eq!(
            silver.params.at(1.5).sat,
            0.0,
            "sat 0 extrapolates then clamps"
        );
        assert!((silver.params.at(0.5).contrast - 1.15).abs() < 1e-6);
        assert!((silver.params.at(1.5).contrast - 1.45).abs() < 1e-6);
    }

    #[test]
    fn resolve_neutral_unknown_and_bad_values() {
        let lib = Library::builtin();
        let neutral = Grade::default().resolve(lib);
        assert_eq!(neutral.look, LookParams::default());
        assert_eq!(neutral.film, Film::default());
        assert_eq!((neutral.fix, neutral.skin_protect), (Fix::default(), 0.7));
        let unknown = Grade {
            look: Some("from-the-future".into()),
            ..Grade::default()
        };
        assert_eq!(unknown.resolve(lib), neutral);
        assert!(unknown.validate().is_err());
        let bad = Grade {
            fix: Fix {
                exposure: f32::NAN,
                temp: 9.0,
                tint: 0.0,
            },
            look: Some("golden-hour".into()),
            strength: 0.0,
            ..Grade::default()
        };
        assert!(bad.validate().is_err());
        let r = bad.resolve(lib);
        assert_eq!((r.fix.exposure, r.fix.temp), (0.0, 1.0));
        assert_eq!((r.look, r.film), (LookParams::default(), Film::default()));
    }
}
