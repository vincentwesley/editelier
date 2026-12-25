//! Colour grade model (D24): what a clip's grade is, the built-in look library, look strength and
//! the resolved parameters the renderer draws with. Field units and ranges: `looks/README.md`.

use crate::model::is_default;
use crate::{Curves, Error, Id, Project};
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
pub(crate) fn lerp(a: f32, b: f32, t: f32) -> f32 {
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

/// Centres of the 8 M2 hue bands, OKLCh degrees.
pub const BAND_HUES: [f32; 8] = [30.0, 60.0, 100.0, 140.0, 200.0, 260.0, 300.0, 330.0];

/// One of the 8 M2 hue bands (centres [`BAND_HUES`]). Read from look files only: a look's bands
/// load as hue-curve points ([`Curves::from_bands`]).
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
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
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
    /// Hue/lum curves (and, for later looks, tone curves). M2 looks' `bands` load into these.
    pub curves: Curves,
    /// Legacy input only: [`Look::parse`] turns it into `curves` and clears it.
    #[serde(skip_serializing)]
    pub bands: Option<[Band; 8]>,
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
            curves: Curves::default(),
            bands: None,
            mix: None,
        }
    }
}

impl LookParams {
    /// Legacy `bands` moved into hue curves. Fails if a file sets both, or a band is out of range.
    fn migrated(mut self) -> Result<LookParams, Error> {
        let Some(bands) = self.bands.take() else {
            return Ok(self);
        };
        let c = &self.curves;
        if !(c.hue_hue.is_neutral() && c.hue_sat.is_neutral() && c.hue_lum.is_neutral()) {
            return Err(Error::Invalid("a look sets both bands and hue curves"));
        }
        let ok = bands.iter().all(|b| {
            (-45.0..=45.0).contains(&b.hue_shift) && GAIN.contains(&b.sat) && UNIT.contains(&b.lum)
        });
        if !ok {
            return Err(Error::Invalid("a look value is out of range"));
        }
        (
            self.curves.hue_hue,
            self.curves.hue_sat,
            self.curves.hue_lum,
        ) = Curves::from_bands(&bands);
        Ok(self)
    }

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
            curves: self.curves.at(s),
            bands: None,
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
            curves: self.curves.fitted(),
            bands: None,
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
    /// Grain stops at the look's own amount: pushed past it, dim footage drowned in noise.
    fn at(&self, strength: f32) -> Film {
        let s = fit(strength, STRENGTH, 1.0);
        Film {
            halation: self.halation * s,
            bloom: self.bloom * s,
            grain: self.grain * s.min(1.0),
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

/// Colour wheels (D28), each an `[r, g, b]` delta in the Look's ACEScct stage; all-zero is
/// neutral. Lift/gamma/gain/offset map onto ASC CDL ([`Wheels::cdl`]); shadow/mid/high are log
/// offsets weighted by smooth range masks (renderer). The UI builds each from a puck and a ring
/// ([`wheel_rgb`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Wheels {
    /// `x + lift·(1 − x)`, −1..=1.
    pub lift: [f32; 3],
    /// Power `2^−gamma`, −1..=1 (positive brightens the mids).
    pub gamma: [f32; 3],
    /// Slope `2^gain` from black, −2..=2.
    pub gain: [f32; 3],
    /// Added in ACEScct (= a linear multiply), −1..=1.
    pub offset: [f32; 3],
    pub shadow: [f32; 3],
    pub mid: [f32; 3],
    pub high: [f32; 3],
}

/// ASC CDL per channel: `max(x·slope + offset, 0)^power` (no CDL saturation, D28).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cdl {
    pub slope: [f32; 3],
    pub offset: [f32; 3],
    pub power: [f32; 3],
}

impl Cdl {
    pub fn apply(&self, rgb: [f32; 3]) -> [f32; 3] {
        std::array::from_fn(|k| {
            (rgb[k] * self.slope[k] + self.offset[k])
                .max(0.0)
                .powf(self.power[k])
        })
    }
}

impl Wheels {
    pub fn is_neutral(&self) -> bool {
        *self == Wheels::default()
    }

    pub fn check(&self) -> Result<(), Error> {
        let within = |w: [f32; 3], r: f32| w.iter().all(|v| (-r..=r).contains(v));
        let ok = within(self.lift, 1.0)
            && within(self.gamma, 1.0)
            && within(self.gain, 2.0)
            && [self.offset, self.shadow, self.mid, self.high]
                .iter()
                .all(|w| within(*w, 1.0));
        if ok {
            Ok(())
        } else {
            Err(Error::Invalid("a wheel value is out of range"))
        }
    }

    /// Lift, gain and offset folded into one CDL: `(x(1 − l) + l)·2^g + o`, power `2^−gamma`.
    /// Neutral wheels give slope 1, offset 0, power 1 exactly.
    pub fn cdl(&self) -> Cdl {
        let (l, g) = (self.lift, self.gain.map(f32::exp2));
        Cdl {
            slope: std::array::from_fn(|i| (1.0 - l[i]) * g[i]),
            offset: std::array::from_fn(|i| l[i] * g[i] + self.offset[i]),
            power: self.gamma.map(|v| (-v).exp2()),
        }
    }
}

/// Rec.709 luma weights.
const KR: f32 = 0.2126;
const KB: f32 = 0.0722;
const KG: f32 = 1.0 - KR - KB;

/// A wheel puck `(x, y)` (x along Cb, y along Cr; the unit disc is the UI's full throw) as an
/// RGB delta with zero Rec.709 luma, plus the ring as an equal RGB delta.
pub fn wheel_rgb(x: f32, y: f32, ring: f32) -> [f32; 3] {
    let r = 2.0 * (1.0 - KR) * y;
    let b = 2.0 * (1.0 - KB) * x;
    let g = -(KR * r + KB * b) / KG;
    [r + ring, g + ring, b + ring]
}

/// Inverse of [`wheel_rgb`]: `(x, y, ring)` of a stored wheel, for drawing the puck.
pub fn wheel_puck(rgb: [f32; 3]) -> (f32, f32, f32) {
    let ring = KR * rgb[0] + KG * rgb[1] + KB * rgb[2];
    (
        (rgb[2] - ring) / (2.0 * (1.0 - KB)),
        (rgb[0] - ring) / (2.0 * (1.0 - KR)),
        ring,
    )
}

/// An imported LUT by content: lowercase hex SHA-256 of the `.cube` bytes (the app's LUT store
/// key) and a display name. Never a path: the webview can't point the app at files with it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LutRef {
    pub hash: String,
    pub name: String,
}

impl LutRef {
    pub fn check(&self) -> Result<(), Error> {
        let hash = self.hash.len() == 64
            && self
                .hash
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        let name = !self.name.trim().is_empty()
            && self.name.chars().count() <= 120
            && !self
                .name
                .chars()
                .any(|c| c.is_control() || matches!(c, '/' | '\\'));
        if hash && name {
            Ok(())
        } else {
            Err(Error::Invalid("that LUT reference isn't valid"))
        }
    }
}

/// A grade's creative LUT and how much of it to mix in (0..=1.5, in ACEScct).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GradeLut {
    pub file: LutRef,
    #[serde(default = "one")]
    pub strength: f32,
}

fn one() -> f32 {
    1.0
}

impl GradeLut {
    pub fn check(&self) -> Result<(), Error> {
        self.file.check()?;
        if STRENGTH.contains(&self.strength) {
            Ok(())
        } else {
            Err(Error::Invalid("LUT strength is 0 to 150 %"))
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
        let mut l: Look = serde_json::from_str(json).map_err(|e| Error::Json(e.to_string()))?;
        l.params = l.params.migrated()?;
        l.params.curves.check()?;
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
    /// Absent before format 5: neutral. Boxed (with `curves` and `lut`) so clips stay small.
    #[serde(skip_serializing_if = "is_default")]
    pub wheels: Box<Wheels>,
    #[serde(skip_serializing_if = "is_default")]
    pub curves: Box<Curves>,
    /// Creative LUT, after the DRT (D28).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lut: Option<Box<GradeLut>>,
}

impl Default for Grade {
    fn default() -> Self {
        Grade {
            fix: Fix::default(),
            look: None,
            strength: 1.0,
            film: None,
            skin_protect: 0.7,
            wheels: Box::default(),
            curves: Box::default(),
            lut: None,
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
    /// The grade's own wheels and curves (the look's curves are in `look`).
    pub wheels: Wheels,
    pub curves: Curves,
    pub lut: Option<GradeLut>,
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
            // Project loads and commands already refused bad wheels, curves and LUTs.
            wheels: *self.wheels,
            curves: (*self.curves).clone(),
            lut: self.lut.as_deref().cloned(),
        }
    }

    /// Strict check for commands: every value in range, look id known.
    pub(crate) fn validate(&self) -> Result<(), Error> {
        self.check()?;
        if let Some(id) = &self.look
            && Library::builtin().get(id).is_none()
        {
            return Err(Error::Invalid("unknown look"));
        }
        Ok(())
    }

    /// Value checks only (project load): an unknown look id is allowed there and resolves to no
    /// look, so files from newer builds still open.
    pub(crate) fn check(&self) -> Result<(), Error> {
        let in_range = |v: f32, r: R| r.contains(&v);
        let ok = self.fix.fitted() == self.fix
            && in_range(self.strength, STRENGTH)
            && in_range(self.skin_protect, AMOUNT)
            && self.film.as_ref().is_none_or(|f| f.fitted() == *f)
            && self.look.as_ref().is_none_or(|id| id.len() <= 64);
        if !ok {
            return Err(Error::Invalid("a grade value is out of range"));
        }
        self.wheels.check()?;
        self.curves.check()?;
        self.lut.as_deref().map_or(Ok(()), GradeLut::check)
    }

    /// No look and nothing else set: such a clip takes the project grade (D24).
    fn follows_project(&self) -> bool {
        self.look.is_none()
            && self.fix == Fix::default()
            && self.wheels.is_neutral()
            && self.curves.is_neutral()
            && self.lut.is_none()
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
    Wheels,
    Curves,
    Lut,
}

impl Project {
    /// The grade clip `id` renders with: its own, or the project grade when the clip has no look
    /// and a neutral fix. Covers main and free-track clips; `None` when no clip has that id.
    pub fn grade_of(&self, id: Id) -> Option<&Grade> {
        let c = self.clip(id)?;
        Some(match &self.timeline.project_grade {
            Some(g) if c.grade.follows_project() => g,
            _ => &c.grade,
        })
    }

    /// Load-time check of everything a hostile file could set out of range (commands check the
    /// same on every edit): canvas and frame rate, speeds, gains and pans, keyframes, titles,
    /// transitions, grades, framing, input LUT references and the id counter.
    pub(crate) fn check_loaded(&self) -> Result<(), Error> {
        use crate::command::{GAIN_DB_RANGE, check_speed, check_title_look, check_transition};
        use crate::{Body, Strip};
        let s = &self.settings;
        let side = |v: u32| (2..=8192).contains(&v);
        let fps = s.fps.num > 0 && s.fps.den > 0 && (1.0..=240.0).contains(&s.fps.as_f64());
        if !side(s.width) || !side(s.height) || !fps {
            return Err(Error::Invalid(
                "the canvas size or frame rate is out of range",
            ));
        }
        if self.next_id >= u64::MAX / 2 {
            return Err(Error::Invalid("this project's ids are out of range"));
        }
        let gain = |g: f32| {
            GAIN_DB_RANGE
                .contains(&g)
                .then_some(())
                .ok_or(Error::Invalid("gain must be between -96 dB and +24 dB"))
        };
        let strip = |m: &Strip| {
            gain(m.gain_db)?;
            (-1.0..=1.0)
                .contains(&m.pan)
                .then_some(())
                .ok_or(Error::Invalid("pan must be between -1 and 1"))
        };
        for m in self.media.iter() {
            m.input_lut.as_ref().map_or(Ok(()), LutRef::check)?;
        }
        let tl = &self.timeline;
        gain(tl.master_gain_db)?;
        strip(&tl.main_mix)?;
        let clip = |c: &crate::Clip| {
            check_speed(c.speed.num, c.speed.den)?;
            c.anim.validate()?;
            c.grade.check()?;
            c.framing.validate()
        };
        for (i, c) in tl.main.iter().enumerate() {
            clip(c)?;
            c.out
                .as_ref()
                .map_or(Ok(()), |tr| check_transition(self, i, tr))?;
        }
        for t in tl.tracks.iter() {
            strip(&t.mix)?;
            for item in t.items.iter() {
                match &item.body {
                    Body::Clip(c) => clip(c)?,
                    Body::Title(t) => {
                        // The UI caps title text at 500 characters; no file needs more.
                        if t.text.chars().count() > 500 {
                            return Err(Error::Invalid("a title is longer than 500 characters"));
                        }
                        check_title_look(t)?;
                        t.anim.validate()?;
                    }
                    Body::Audio(a) => {
                        check_speed(a.speed.num, a.speed.den)?;
                        gain(a.gain_db)?;
                        a.anim.validate()?;
                    }
                }
            }
        }
        tl.project_grade.as_ref().map_or(Ok(()), Grade::check)
    }

    /// [`Project::grade_of`] resolved against `lib`.
    pub fn resolved_grade(&self, id: Id, lib: &Library) -> Option<ResolvedGrade> {
        self.grade_of(id).map(|g| g.resolve(lib))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::CurveKind;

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

    /// The M2 shader's `band_at` (shaders.wgsl), ported: smoothstep between neighbouring centres.
    fn band_at(bands: &[Band; 8], h: f32) -> [f32; 3] {
        let i = (0..8).rev().find(|&k| h >= BAND_HUES[k]).unwrap_or(7);
        let j = (i + 1) % 8;
        let h0 = BAND_HUES[i];
        let h1 = BAND_HUES[j] + if j == 0 { 360.0 } else { 0.0 };
        let hh = if h < h0 { h + 360.0 } else { h };
        let t = ((hh - h0) / (h1 - h0)).clamp(0.0, 1.0);
        let t = t * t * (3.0 - 2.0 * t);
        let v = |b: &Band| [b.hue_shift, b.sat, b.lum];
        let (a, b) = (v(&bands[i]), v(&bands[j]));
        std::array::from_fn(|k| a[k] * (1.0 - t) + b[k] * t)
    }

    #[test]
    fn bands_load_as_hue_curves_that_match_the_band_blend() {
        let mut seed = 0x2545_f491_4f6c_dd1d_u64;
        let mut unit = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 40) as f32 / (1u64 << 24) as f32
        };
        let mut sets: Vec<[Band; 8]> = BUILTIN
            .iter()
            .map(|j| serde_json::from_str::<Look>(j).unwrap().params.bands)
            .map(|b| b.unwrap_or_default())
            .collect();
        for _ in 0..50 {
            sets.push(std::array::from_fn(|_| Band {
                hue_shift: unit() * 90.0 - 45.0,
                sat: unit() * 2.0,
                lum: unit() * 2.0 - 1.0,
            }));
        }
        for bands in &sets {
            let (hh, hs, hl) = Curves::from_bands(bands);
            for i in 0..=1440 {
                let h = i as f32 * 0.25;
                let want = band_at(bands, h);
                let got = [
                    hh.eval(CurveKind::HueShift, h),
                    hs.eval(CurveKind::HueSat, h),
                    hl.eval(CurveKind::HueLum, h),
                ];
                for k in 0..3 {
                    let tol = 1e-5 * want[k].abs().max(1.0);
                    assert!((got[k] - want[k]).abs() <= tol, "{h}°: {got:?} vs {want:?}");
                }
            }
            // At the centres the curves give the band values exactly (the renderer samples there).
            for (b, h) in bands.iter().zip(BAND_HUES) {
                assert_eq!(hh.eval(CurveKind::HueShift, h), b.hue_shift);
                assert_eq!(hs.eval(CurveKind::HueSat, h), b.sat);
                assert_eq!(hl.eval(CurveKind::HueLum, h), b.lum);
            }
        }
        // Parsed looks carry curves, no bands; neutral bands stay neutral curves.
        for l in Library::builtin().looks() {
            assert_eq!(l.params.bands, None, "{}", l.id);
        }
        let silver = Library::builtin().get("silver").unwrap();
        assert!(silver.params.curves.is_neutral());
        assert!(
            !Library::builtin()
                .get("neon-night")
                .unwrap()
                .params
                .curves
                .hue_sat
                .is_neutral()
        );
        // A file setting both, or a band out of range, is refused.
        let both = r#"{"id":"x","name":"X","blurb":"x","version":1,"film":{},"params":{"bands":[{},{},{},{},{},{},{},{"sat":1.2}],"curves":{"hue_sat":{"points":[[10,1.1]]}}}}"#;
        assert!(Look::parse(both).is_err());
        let wild = r#"{"id":"x","name":"X","blurb":"x","version":1,"film":{},"params":{"bands":[{"hue_shift":90},{},{},{},{},{},{},{}]}}"#;
        assert!(Look::parse(wild).is_err());
        let curves = r#"{"id":"x","name":"X","blurb":"x","version":1,"film":{},"params":{"curves":{"hue_sat":{"points":[[10,1.1],[5,1.0]]}}}}"#;
        assert!(Look::parse(curves).is_err(), "unsorted look curve");
    }

    #[test]
    fn wheels_cdl_puck_and_validation() {
        let n = Wheels::default().cdl();
        assert_eq!((n.slope, n.offset, n.power), ([1.0; 3], [0.0; 3], [1.0; 3]));
        for x in [0.0, 0.18, 0.5, 1.0, 1.4] {
            assert_eq!(n.apply([x; 3]), [x; 3], "neutral wheels are identity");
        }
        // Lift moves black only, gain white only (from black), offset both.
        let w = Wheels {
            lift: [0.1; 3],
            ..Wheels::default()
        };
        let c = w.cdl();
        assert!(
            (c.apply([0.0; 3])[0] - 0.1).abs() < 1e-6 && (c.apply([1.0; 3])[0] - 1.0).abs() < 1e-6
        );
        let g = Wheels {
            gain: [1.0; 3],
            offset: [0.05; 3],
            ..Wheels::default()
        }
        .cdl();
        assert!((g.apply([0.5; 3])[0] - 1.05).abs() < 1e-6);
        assert!(
            (Wheels {
                gamma: [1.0; 3],
                ..Wheels::default()
            }
            .cdl()
            .apply([0.25; 3])[0]
                - 0.5)
                .abs()
                < 1e-6
        );
        // A puck moves no Rec.709 luma; the ring is an equal shift; puck → rgb → puck round-trips.
        for (x, y, ring) in [(0.3, -0.2, 0.0), (-0.7, 0.7, 0.1), (1.0, 0.0, -0.25)] {
            let rgb = wheel_rgb(x, y, ring);
            let luma = KR * rgb[0] + KG * rgb[1] + KB * rgb[2];
            assert!((luma - ring).abs() < 1e-6, "{rgb:?}");
            let (bx, by, br) = wheel_puck(rgb);
            assert!((bx - x).abs() < 1e-5 && (by - y).abs() < 1e-5 && (br - ring).abs() < 1e-6);
        }
        assert_eq!(wheel_rgb(0.0, 0.0, 0.2), [0.2; 3]);
        assert!(w.check().is_ok());
        for bad in [
            Wheels {
                lift: [1.5, 0.0, 0.0],
                ..Wheels::default()
            },
            Wheels {
                gain: [0.0, f32::NAN, 0.0],
                ..Wheels::default()
            },
            Wheels {
                high: [0.0, 0.0, f32::INFINITY],
                ..Wheels::default()
            },
        ] {
            assert!(bad.check().is_err());
            assert!(
                Grade {
                    wheels: Box::new(bad),
                    ..Grade::default()
                }
                .validate()
                .is_err()
            );
        }
    }

    #[test]
    fn lut_refs_are_hashes_and_names_never_paths() {
        let file = LutRef {
            hash: "ab".repeat(32),
            name: "Warm print.cube".into(),
        };
        let lut = GradeLut {
            file: file.clone(),
            strength: 0.8,
        };
        assert!(lut.check().is_ok());
        let grade = Grade {
            lut: Some(Box::new(lut.clone())),
            ..Grade::default()
        };
        assert!(grade.validate().is_ok());
        assert!(!grade.follows_project(), "a clip with its own LUT keeps it");
        assert_eq!(grade.resolve(Library::builtin()).lut, Some(lut));
        for (hash, name) in [
            ("AB".repeat(32), "x"),
            ("ab".repeat(31), "x"),
            ("zz".repeat(32), "x"),
            ("ab".repeat(32), ""),
            ("ab".repeat(32), "C:\\Users\\x\\a.cube"),
            ("ab".repeat(32), "../a.cube"),
            ("ab".repeat(32), "a\u{0}b"),
        ] {
            let r = LutRef {
                hash,
                name: name.into(),
            };
            assert!(r.check().is_err(), "{r:?}");
        }
        for strength in [-0.1, 1.6, f32::NAN] {
            assert!(
                GradeLut {
                    file: file.clone(),
                    strength
                }
                .check()
                .is_err()
            );
        }
        let json = r#"{"lut":{"file":{"hash":"x","name":"y"},"strength":1}}"#;
        let g: Grade = serde_json::from_str(json).unwrap();
        assert!(g.validate().is_err());
        let path = r#"{"lut":{"path":"C:/a.cube"}}"#;
        assert!(
            serde_json::from_str::<Grade>(path).is_err(),
            "unknown fields refused"
        );
    }

    #[test]
    fn neutral_parts_stay_out_of_files_and_bad_curves_are_refused() {
        let json = serde_json::to_string(&Grade::default()).unwrap();
        assert!(!json.contains("wheels") && !json.contains("curves") && !json.contains("lut"));
        let mut g = Grade::default();
        g.curves.luma.points = vec![[0.0, 0.1], [1.0, 0.9]];
        assert!(g.validate().is_ok());
        let back: Grade = serde_json::from_str(&serde_json::to_string(&g).unwrap()).unwrap();
        assert_eq!(back, g);
        g.curves.hue_sat.points = vec![[30.0, 3.0]];
        assert!(g.validate().is_err());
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
