//! `.editelier-look` files (D28 U3): a shareable grade preset. Small versioned JSON
//! `{"format":"editelier-look","version":1,"name":..,"grade":{..},"cube":..}` holding a whole
//! grade; a creative LUT travels as its `.cube` text so the file is self-contained (input LUTs
//! are per media, not part of a look). Treat every file as hostile: size first, format and
//! version before anything else, then the same grade checks a project load runs.

use crate::{CUBE_MAX_BYTES, Error, Grade, parse_cube};
use serde::{Deserialize, Serialize};

pub const LOOK_FORMAT: &str = "editelier-look";
pub const LOOK_VERSION: u32 = 1;
/// The file extension (no dot).
pub const LOOK_EXT: &str = "editelier-look";
/// A look file without an embedded LUT.
pub const LOOK_MAX_BYTES: usize = 1 << 20;
/// With one: a [`CUBE_MAX_BYTES`] cube after JSON escaping, plus the grade.
pub const LOOK_LUT_MAX_BYTES: usize = 70 << 20;

/// A parsed, validated look file.
#[derive(Clone, Debug, PartialEq)]
pub struct LookFile {
    /// Display name: no control characters, at most 120 chars, never empty.
    pub name: String,
    pub grade: Grade,
    /// The creative LUT's `.cube` text, present exactly when `grade.lut` is.
    pub cube: Option<String>,
}

#[derive(Serialize)]
struct Out<'a> {
    format: &'static str,
    version: u32,
    name: &'a str,
    grade: &'a Grade,
    #[serde(skip_serializing_if = "Option::is_none")]
    cube: Option<&'a str>,
}

#[derive(Deserialize)]
struct Header {
    format: String,
    version: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct In {
    #[allow(dead_code)]
    format: String,
    #[allow(dead_code)]
    version: u64,
    name: String,
    grade: Grade,
    #[serde(default)]
    cube: Option<String>,
}

/// `raw` without control characters, trimmed, at most 120 chars; "Look" when nothing is left.
pub fn look_name(raw: &str) -> String {
    let name: String = raw.chars().filter(|c| !c.is_control()).take(120).collect();
    match name.trim() {
        "" => "Look".into(),
        n => n.into(),
    }
}

impl LookFile {
    /// Every value in range, a known look id, and the LUT and its `.cube` text together.
    fn check(&self) -> Result<(), Error> {
        self.grade.validate()?;
        match (&self.grade.lut, &self.cube) {
            (None, None) => Ok(()),
            (Some(_), Some(c)) if c.len() <= CUBE_MAX_BYTES && parse_cube(c.as_bytes()).is_ok() => {
                Ok(())
            }
            (Some(_), Some(_)) => Err(Error::Invalid("the LUT inside this look isn't valid")),
            _ => Err(Error::Invalid("this look file isn't valid")),
        }
    }

    /// The file's bytes; refuses a grade a load would refuse.
    pub fn to_json(&self) -> Result<String, Error> {
        self.check()?;
        serde_json::to_string_pretty(&Out {
            format: LOOK_FORMAT,
            version: LOOK_VERSION,
            name: &look_name(&self.name),
            grade: &self.grade,
            cube: self.cube.as_deref(),
        })
        .map_err(|e| Error::Json(e.to_string()))
    }

    /// Parse and validate a look file's bytes. Never panics; errors are plain words.
    pub fn from_json(bytes: &[u8]) -> Result<LookFile, Error> {
        let damaged = |_| Error::Invalid("this look file is damaged");
        if bytes.len() > LOOK_LUT_MAX_BYTES {
            return Err(Error::Invalid("this look file is too large"));
        }
        let h: Header = serde_json::from_slice(bytes).map_err(damaged)?;
        if h.format != LOOK_FORMAT || h.version == 0 {
            return Err(Error::Invalid("this isn't an Editelier look file"));
        }
        if h.version > u64::from(LOOK_VERSION) {
            return Err(Error::Invalid(
                "this look was saved by a newer Editelier; update Editelier to open it",
            ));
        }
        let f: In = serde_json::from_slice(bytes).map_err(damaged)?;
        if f.cube.is_none() && bytes.len() > LOOK_MAX_BYTES {
            return Err(Error::Invalid("this look file is too large"));
        }
        let look = LookFile {
            name: look_name(&f.name),
            grade: f.grade,
            cube: f.cube,
        };
        look.check()?;
        Ok(look)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{GradeLut, LutRef, Wheels};

    fn cube() -> String {
        let mut s = String::from("LUT_3D_SIZE 2\n");
        for i in 0..8 {
            let v = |b: u32| if i & b != 0 { 1.0 } else { 0.0 };
            s.push_str(&format!("{} {} {}\n", v(1), v(2), v(4)));
        }
        s
    }

    fn with_lut() -> LookFile {
        LookFile {
            name: "Teal\u{7}  night".into(),
            grade: Grade {
                look: Some("neon-night".into()),
                strength: 0.8,
                wheels: Box::new(Wheels {
                    lift: [0.1, 0.0, -0.1],
                    ..Wheels::default()
                }),
                lut: Some(Box::new(GradeLut {
                    file: LutRef {
                        hash: "a".repeat(64),
                        name: "Teal".into(),
                    },
                    strength: 0.5,
                })),
                ..Grade::default()
            },
            cube: Some(cube()),
        }
    }

    fn json(v: serde_json::Value) -> Vec<u8> {
        v.to_string().into_bytes()
    }

    #[test]
    fn round_trips_with_and_without_a_lut() {
        let a = with_lut();
        let back = LookFile::from_json(a.to_json().unwrap().as_bytes()).unwrap();
        assert_eq!(back.name, "Teal  night");
        assert_eq!((back.grade, back.cube), (a.grade, a.cube));
        let plain = LookFile {
            name: "Plain".into(),
            grade: Grade::default(),
            cube: None,
        };
        let s = plain.to_json().unwrap();
        assert!(!s.contains("cube"));
        assert_eq!(LookFile::from_json(s.as_bytes()).unwrap(), plain);
    }

    #[test]
    fn oversize_is_refused() {
        let big = vec![b' '; LOOK_LUT_MAX_BYTES + 1];
        assert!(LookFile::from_json(&big).is_err());
        // Over 1 MB with no LUT: padded with whitespace after valid JSON.
        let mut s = LookFile {
            name: "x".into(),
            grade: Grade::default(),
            cube: None,
        }
        .to_json()
        .unwrap()
        .into_bytes();
        s.resize(LOOK_MAX_BYTES + 1, b' ');
        assert_eq!(
            LookFile::from_json(&s).unwrap_err(),
            Error::Invalid("this look file is too large")
        );
    }

    #[test]
    fn unknown_format_version_or_fields_are_refused() {
        let base =
            serde_json::json!({"format": LOOK_FORMAT, "version": 1, "name": "a", "grade": {}});
        assert!(LookFile::from_json(&json(base.clone())).is_ok());
        for (k, v) in [
            ("format", serde_json::json!("editelier-project")),
            ("version", serde_json::json!(2)),
            ("version", serde_json::json!(0)),
            ("version", serde_json::json!(-1)),
            ("extra", serde_json::json!(1)),
            ("path", serde_json::json!("C:/x.cube")),
        ] {
            let mut b = base.clone();
            b[k] = v;
            assert!(LookFile::from_json(&json(b)).is_err(), "{k}");
        }
        let mut b = base.clone();
        b["grade"]["shell"] = serde_json::json!(1);
        assert!(LookFile::from_json(&json(b)).is_err());
        for bad in [&b""[..], b"null", b"[]", b"{", &[0xff, 0xfe]] {
            assert!(LookFile::from_json(bad).is_err());
        }
    }

    #[test]
    fn out_of_range_values_are_refused() {
        let base =
            serde_json::json!({"format": LOOK_FORMAT, "version": 1, "name": "a", "grade": {}});
        for (k, v) in [
            ("strength", serde_json::json!(9.0)),
            ("skin_protect", serde_json::json!(-1.0)),
            ("fix", serde_json::json!({"exposure": 1e30})),
            ("look", serde_json::json!("no-such-look")),
            ("wheels", serde_json::json!({"gain": [5.0, 0.0, 0.0]})),
            (
                "curves",
                serde_json::json!({"luma": {"points": [[2.0, 0.5]]}}),
            ),
        ] {
            let mut b = base.clone();
            b["grade"][k] = v;
            assert!(LookFile::from_json(&json(b)).is_err(), "{k}");
        }
        let mut long = base.clone();
        long["name"] = serde_json::json!("n".repeat(500));
        assert_eq!(
            LookFile::from_json(&json(long))
                .unwrap()
                .name
                .chars()
                .count(),
            120
        );
        let mut empty = base;
        empty["name"] = serde_json::json!("\u{0}\n ");
        assert_eq!(LookFile::from_json(&json(empty)).unwrap().name, "Look");
    }

    #[test]
    fn embedded_lut_must_be_valid_and_paired() {
        let good =
            serde_json::from_str::<serde_json::Value>(&with_lut().to_json().unwrap()).unwrap();
        let mut bad = good.clone();
        bad["cube"] = serde_json::json!("LUT_3D_SIZE 2\n0 0 0\n");
        assert_eq!(
            LookFile::from_json(&json(bad)).unwrap_err(),
            Error::Invalid("the LUT inside this look isn't valid")
        );
        let mut no_cube = good.clone();
        no_cube.as_object_mut().unwrap().remove("cube");
        assert!(LookFile::from_json(&json(no_cube)).is_err());
        let mut no_lut = good.clone();
        no_lut["grade"].as_object_mut().unwrap().remove("lut");
        assert!(LookFile::from_json(&json(no_lut)).is_err());
        let mut bad_ref = good;
        bad_ref["grade"]["lut"]["file"]["hash"] = serde_json::json!("../x");
        assert!(LookFile::from_json(&json(bad_ref)).is_err());
        // Export refuses the same mismatch.
        let mut a = with_lut();
        a.cube = None;
        assert!(a.to_json().is_err());
    }

    /// Stand-in for `fuzz/look` where cargo-fuzz can't run (no nightly): random byte edits of a
    /// valid file and deeply nested JSON never panic, and whatever parses writes back out.
    #[test]
    fn mini_fuzz_never_panics() {
        let base = with_lut().to_json().unwrap().into_bytes();
        let alphabet = b"{}[]\":,0123456789.-eE ntrufalsx\\\xff\xc3";
        let mut seed = 0x1007_u64;
        let mut below = |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n.max(1) as u64) as usize
        };
        for _ in 0..20_000 {
            let mut b = base.clone();
            for _ in 0..1 + below(4) {
                let at = below(b.len() + 1);
                match below(4) {
                    0 if at < b.len() => b[at] ^= 1 << below(8),
                    1 => b.truncate(at),
                    2 => b.insert(at, alphabet[below(alphabet.len())]),
                    _ if at < b.len() => {
                        b.remove(at);
                    }
                    _ => {}
                }
            }
            if let Ok(look) = LookFile::from_json(&b) {
                assert!(look.to_json().is_ok());
            }
        }
        let deep = format!("{}{}", "[".repeat(100_000), "]".repeat(100_000));
        assert!(LookFile::from_json(deep.as_bytes()).is_err());
    }
}
