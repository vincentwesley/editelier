//! Hardened `.cube` LUT parser (D28): Adobe Cube 1.0 plus the Resolve dialect
//! (`LUT_1D/3D_INPUT_RANGE`, a 1D shaper followed by a 3D table), and a CPU reference
//! (1D linear, 3D tetrahedral) that the GPU path is tested against (A-COL-06).
//! Untrusted input: never panics, never indexes out of bounds, every limit checked before allocating.

use std::fmt;

/// Largest accepted file (D28 amends D20).
pub const CUBE_MAX_BYTES: usize = 64 * 1024 * 1024;
const MAX_LINE: usize = 1024;
const MAX_1D: usize = 65536;
const MAX_3D: usize = 129;
const MAX_TITLE: usize = 256;
const MAX_ABS: f32 = 1e4;

/// A 1D table: `size` RGB entries spanning `min..max` per channel.
#[derive(Clone, Debug, PartialEq)]
pub struct Lut1d {
    min: [f32; 3],
    max: [f32; 3],
    data: Vec<[f32; 3]>,
}

/// A 3D table: `size³` RGB entries, red fastest, then green, then blue.
#[derive(Clone, Debug, PartialEq)]
pub struct Lut3d {
    size: usize,
    min: [f32; 3],
    max: [f32; 3],
    data: Vec<[f32; 3]>,
}

/// A parsed `.cube` file. `shaper` is only set together with `lut3d` (Resolve dialect);
/// a 1D-only file sets `lut1d`.
#[derive(Clone, Debug, PartialEq)]
pub struct CubeLut {
    pub title: Option<String>,
    pub shaper: Option<Lut1d>,
    pub lut3d: Option<Lut3d>,
    pub lut1d: Option<Lut1d>,
}

/// Why a `.cube` file was refused. `Display` is safe to show users.
#[derive(Clone, Debug, PartialEq)]
pub enum CubeError {
    TooLarge {
        bytes: usize,
    },
    NotUtf8,
    LineTooLong {
        line: usize,
    },
    TitleTooLong {
        line: usize,
    },
    BadSize {
        line: usize,
        keyword: &'static str,
    },
    BadKeyword {
        line: usize,
        keyword: &'static str,
    },
    Duplicate {
        line: usize,
        keyword: &'static str,
    },
    Conflict {
        line: usize,
        why: &'static str,
    },
    DataBeforeSize {
        line: usize,
    },
    KeywordAfterData {
        line: usize,
    },
    BadRow {
        line: usize,
    },
    BadValue {
        line: usize,
    },
    BadDomain,
    NoTable,
    WrongCount {
        found: usize,
        n1: usize,
        n3: usize,
        expected: usize,
    },
}

/// `35937` -> `35,937`.
fn group(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

impl fmt::Display for CubeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        use CubeError::*;
        match self {
            TooLarge { bytes } => write!(
                f,
                "This LUT file is {} MB; Editelier opens .cube files up to 64 MB.",
                bytes.div_ceil(1024 * 1024)
            ),
            NotUtf8 => f.write_str("This LUT isn't a text .cube file (it isn't valid UTF-8 text)."),
            LineTooLong { line } => write!(
                f,
                "Line {line} of this LUT is longer than 1,024 characters."
            ),
            TitleTooLong { line } => {
                write!(
                    f,
                    "Line {line}: the LUT's TITLE is longer than 256 characters."
                )
            }
            BadSize { line, keyword } => {
                let range = if *keyword == "LUT_1D_SIZE" {
                    "2 to 65,536"
                } else {
                    "2 to 129"
                };
                write!(
                    f,
                    "Line {line}: {keyword} must be a whole number from {range}."
                )
            }
            BadKeyword { line, keyword } => {
                write!(f, "Line {line}: {keyword} has missing or invalid numbers.")
            }
            Duplicate { line, keyword } => {
                write!(f, "Line {line}: {keyword} appears more than once.")
            }
            Conflict { line, why } => write!(f, "Line {line}: {why}"),
            DataBeforeSize { line } => write!(
                f,
                "Line {line}: LUT values start before LUT_1D_SIZE or LUT_3D_SIZE says how many there are."
            ),
            KeywordAfterData { line } => {
                write!(
                    f,
                    "Line {line}: a header keyword appears after the LUT values started."
                )
            }
            BadRow { line } => write!(f, "Line {line}: expected three numbers (red, green, blue)."),
            BadValue { line } => write!(
                f,
                "Line {line}: a value is not a finite number between -10,000 and 10,000."
            ),
            BadDomain => {
                f.write_str("This LUT's input range has a minimum that isn't below its maximum.")
            }
            NoTable => {
                f.write_str("This file has no LUT_1D_SIZE or LUT_3D_SIZE, so it isn't a .cube LUT.")
            }
            WrongCount {
                found,
                n1,
                n3,
                expected,
            } => {
                write!(
                    f,
                    "This LUT has {} entries but its header says ",
                    group(*found)
                )?;
                let cube = format!("{n3}×{n3}×{n3}");
                match (*n1, *n3) {
                    (0, _) => write!(f, "{cube} = {}.", group(*expected)),
                    (_, 0) => write!(f, "{}.", group(*expected)),
                    _ => write!(
                        f,
                        "{} (shaper) + {cube} = {}.",
                        group(*n1),
                        group(*expected)
                    ),
                }
            }
        }
    }
}

impl std::error::Error for CubeError {}

/// Position of `v` in `0..=n-1` cells: (cell index, fraction). NaN maps to cell 0.
fn locate(v: f32, min: f32, max: f32, n: usize) -> (usize, f32) {
    let last = (n - 1) as f32;
    let t = ((v - min) / (max - min)).clamp(0.0, 1.0) * last;
    let t = if t.is_nan() { 0.0 } else { t };
    let i = (t as usize).min(n - 2);
    (i, t - i as f32)
}

impl Lut1d {
    pub fn size(&self) -> usize {
        self.data.len()
    }
    pub fn domain(&self) -> ([f32; 3], [f32; 3]) {
        (self.min, self.max)
    }
    pub fn data(&self) -> &[[f32; 3]] {
        &self.data
    }
    /// Per-channel linear interpolation; inputs outside the domain clamp to its ends.
    pub fn apply(&self, rgb: [f32; 3]) -> [f32; 3] {
        let n = self.data.len();
        [0, 1, 2].map(|c| {
            let (i, f) = locate(rgb[c], self.min[c], self.max[c], n);
            match (self.data.get(i), self.data.get(i + 1)) {
                (Some(a), Some(b)) => a[c] + (b[c] - a[c]) * f,
                _ => rgb[c],
            }
        })
    }
}

impl Lut3d {
    pub fn size(&self) -> usize {
        self.size
    }
    pub fn domain(&self) -> ([f32; 3], [f32; 3]) {
        (self.min, self.max)
    }
    pub fn data(&self) -> &[[f32; 3]] {
        &self.data
    }
    fn at(&self, r: usize, g: usize, b: usize) -> [f32; 3] {
        let n = self.size;
        self.data
            .get(r + g * n + b * n * n)
            .copied()
            .unwrap_or([0.0; 3])
    }
    /// Tetrahedral interpolation (exact on linear tables); inputs outside the domain clamp.
    pub fn apply(&self, rgb: [f32; 3]) -> [f32; 3] {
        let n = self.size;
        let (r, fr) = locate(rgb[0], self.min[0], self.max[0], n);
        let (g, fg) = locate(rgb[1], self.min[1], self.max[1], n);
        let (b, fb) = locate(rgb[2], self.min[2], self.max[2], n);
        let c000 = self.at(r, g, b);
        let c111 = self.at(r + 1, g + 1, b + 1);
        // Walk the cube's diagonal along the axes in order of decreasing fraction.
        let (p1, p2, f1, f2, f3) = if fr > fg {
            if fg > fb {
                (self.at(r + 1, g, b), self.at(r + 1, g + 1, b), fr, fg, fb)
            } else if fr > fb {
                (self.at(r + 1, g, b), self.at(r + 1, g, b + 1), fr, fb, fg)
            } else {
                (self.at(r, g, b + 1), self.at(r + 1, g, b + 1), fb, fr, fg)
            }
        } else if fb > fg {
            (self.at(r, g, b + 1), self.at(r, g + 1, b + 1), fb, fg, fr)
        } else if fb > fr {
            (self.at(r, g + 1, b), self.at(r, g + 1, b + 1), fg, fb, fr)
        } else {
            (self.at(r, g + 1, b), self.at(r + 1, g + 1, b), fg, fr, fb)
        };
        [0, 1, 2].map(|c| {
            c000[c] + f1 * (p1[c] - c000[c]) + f2 * (p2[c] - p1[c]) + f3 * (c111[c] - p2[c])
        })
    }
}

impl CubeLut {
    /// Shaper → 3D, or the single 1D or 3D table.
    pub fn apply(&self, rgb: [f32; 3]) -> [f32; 3] {
        let mut v = rgb;
        if let Some(s) = &self.shaper {
            v = s.apply(v);
        }
        if let Some(t) = &self.lut3d {
            v = t.apply(v);
        }
        if let Some(t) = &self.lut1d {
            v = t.apply(v);
        }
        v
    }
}

fn num(s: &str, line: usize) -> Result<f32, CubeError> {
    let v: f32 = s.parse().map_err(|_| CubeError::BadRow { line })?;
    if v.is_finite() && v.abs() <= MAX_ABS {
        Ok(v)
    } else {
        Err(CubeError::BadValue { line })
    }
}

/// Exactly `N` numbers or `BadKeyword`.
fn nums<const N: usize>(
    rest: &[&str],
    line: usize,
    keyword: &'static str,
) -> Result<[f32; N], CubeError> {
    let bad = CubeError::BadKeyword { line, keyword };
    if rest.len() != N {
        return Err(bad);
    }
    let mut out = [0.0; N];
    for (o, s) in out.iter_mut().zip(rest) {
        *o = num(s, line).map_err(|_| bad.clone())?;
    }
    Ok(out)
}

fn set<T>(slot: &mut Option<T>, v: T, line: usize, keyword: &'static str) -> Result<(), CubeError> {
    if slot.is_some() {
        return Err(CubeError::Duplicate { line, keyword });
    }
    *slot = Some(v);
    Ok(())
}

fn size(rest: &[&str], line: usize, keyword: &'static str, max: usize) -> Result<usize, CubeError> {
    match rest {
        [s] => s
            .parse::<usize>()
            .ok()
            .filter(|n| (2..=max).contains(n))
            .ok_or(CubeError::BadSize { line, keyword }),
        _ => Err(CubeError::BadSize { line, keyword }),
    }
}

/// Parses a `.cube` file's bytes. See the module docs for the accepted dialects and limits.
pub fn parse_cube(bytes: &[u8]) -> Result<CubeLut, CubeError> {
    if bytes.len() > CUBE_MAX_BYTES {
        return Err(CubeError::TooLarge { bytes: bytes.len() });
    }
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let text = std::str::from_utf8(bytes).map_err(|_| CubeError::NotUtf8)?;

    let mut title = None;
    let (mut n1, mut n3) = (None, None);
    let (mut dmin, mut dmax) = (None, None);
    let (mut range1, mut range3) = (None, None);
    let mut first_data = None;
    let mut expected = 0;
    let mut data: Vec<[f32; 3]> = Vec::new();
    let mut found = 0;

    for (i, raw) in text.split('\n').enumerate() {
        let line = i + 1;
        let raw = raw.strip_suffix('\r').unwrap_or(raw);
        if raw.len() > MAX_LINE {
            return Err(CubeError::LineTooLong { line });
        }
        let body = raw.trim();
        if body.is_empty() || body.starts_with('#') {
            continue;
        }
        let toks: Vec<&str> = body.split_ascii_whitespace().collect();
        let Some((&key, rest)) = toks.split_first() else {
            continue;
        };
        let is_data = key.starts_with(|c: char| c.is_ascii_digit() || "+-.".contains(c))
            || key.eq_ignore_ascii_case("nan")
            || key.eq_ignore_ascii_case("inf");
        if is_data {
            if first_data.is_none() {
                // End of header: validate it once, then size the table.
                if n1.is_none() && n3.is_none() {
                    return Err(CubeError::DataBeforeSize { line });
                }
                if (dmin.is_some() || dmax.is_some()) && (range1.is_some() || range3.is_some()) {
                    return Err(CubeError::Conflict {
                        line,
                        why: "DOMAIN_MIN/MAX can't be mixed with LUT_*_INPUT_RANGE.",
                    });
                }
                if (dmin.is_some() || dmax.is_some()) && n1.is_some() && n3.is_some() {
                    return Err(CubeError::Conflict {
                        line,
                        why: "a shaper + 3D LUT needs LUT_1D_INPUT_RANGE / LUT_3D_INPUT_RANGE, not DOMAIN_MIN/MAX.",
                    });
                }
                if (range1.is_some() && n1.is_none()) || (range3.is_some() && n3.is_none()) {
                    return Err(CubeError::Conflict {
                        line,
                        why: "an INPUT_RANGE is given for a table this LUT doesn't have.",
                    });
                }
                let cube = match n3 {
                    Some(n) => usize::checked_mul(n, n)
                        .and_then(|s| s.checked_mul(n))
                        .ok_or(CubeError::BadSize {
                            line,
                            keyword: "LUT_3D_SIZE",
                        })?,
                    None => 0,
                };
                expected = cube
                    .checked_add(n1.unwrap_or(0))
                    .ok_or(CubeError::BadSize {
                        line,
                        keyword: "LUT_3D_SIZE",
                    })?;
                // Each row needs >= 6 bytes ("0 0 0\n"), so a short file can't force a big reservation.
                data.reserve(expected.min(text.len() / 6 + 1));
                first_data = Some(line);
            }
            let [r, g, b] = toks[..] else {
                return Err(CubeError::BadRow { line });
            };
            let rgb = [num(r, line)?, num(g, line)?, num(b, line)?];
            found += 1;
            if data.len() < expected {
                data.push(rgb);
            }
            continue;
        }
        if first_data.is_some() {
            return Err(CubeError::KeywordAfterData { line });
        }
        match key {
            "TITLE" => {
                let t = body.strip_prefix("TITLE").unwrap_or_default().trim();
                let t = t
                    .strip_prefix('"')
                    .and_then(|t| t.strip_suffix('"'))
                    .unwrap_or(t);
                if t.chars().count() > MAX_TITLE {
                    return Err(CubeError::TitleTooLong { line });
                }
                // Control characters never reach the UI.
                let t = t.chars().filter(|c| !c.is_control()).collect();
                set(&mut title, t, line, "TITLE")?;
            }
            "LUT_1D_SIZE" => set(
                &mut n1,
                size(rest, line, "LUT_1D_SIZE", MAX_1D)?,
                line,
                "LUT_1D_SIZE",
            )?,
            "LUT_3D_SIZE" => set(
                &mut n3,
                size(rest, line, "LUT_3D_SIZE", MAX_3D)?,
                line,
                "LUT_3D_SIZE",
            )?,
            "DOMAIN_MIN" => set(
                &mut dmin,
                nums::<3>(rest, line, "DOMAIN_MIN")?,
                line,
                "DOMAIN_MIN",
            )?,
            "DOMAIN_MAX" => set(
                &mut dmax,
                nums::<3>(rest, line, "DOMAIN_MAX")?,
                line,
                "DOMAIN_MAX",
            )?,
            "LUT_1D_INPUT_RANGE" => set(
                &mut range1,
                nums::<2>(rest, line, "LUT_1D_INPUT_RANGE")?,
                line,
                "LUT_1D_INPUT_RANGE",
            )?,
            "LUT_3D_INPUT_RANGE" => set(
                &mut range3,
                nums::<2>(rest, line, "LUT_3D_INPUT_RANGE")?,
                line,
                "LUT_3D_INPUT_RANGE",
            )?,
            // ponytail: other keywords (e.g. vendor extras) are skipped, as most readers do;
            // reject them here if a dialect turns out to change the data's meaning.
            _ => {}
        }
    }

    if first_data.is_none() {
        // Header only (or nothing): a declared size with zero rows is a count error.
        if n1.is_none() && n3.is_none() {
            return Err(CubeError::NoTable);
        }
        // Sizes are already capped (129³ + 65536); saturating keeps this obviously overflow-free.
        let cube = n3.map_or(0, |n| n.saturating_mul(n).saturating_mul(n));
        expected = cube.saturating_add(n1.unwrap_or(0));
    }
    let (a, b) = (n1.unwrap_or(0), n3.unwrap_or(0));
    if found != expected {
        return Err(CubeError::WrongCount {
            found,
            n1: a,
            n3: b,
            expected,
        });
    }

    let span = |r: Option<[f32; 2]>| r.map(|[lo, hi]| ([lo; 3], [hi; 3]));
    let dom = (dmin.unwrap_or([0.0; 3]), dmax.unwrap_or([1.0; 3]));
    let (min1, max1) = span(range1).unwrap_or(dom);
    let (min3, max3) = span(range3).unwrap_or(dom);
    for (lo, hi) in [(min1, max1), (min3, max3)] {
        if (0..3).any(|c| lo[c] >= hi[c]) {
            return Err(CubeError::BadDomain);
        }
    }
    // found == expected == a + b³ here, so data.len() >= a and split_off can't panic.
    let d3 = data.split_off(a.min(data.len()));
    let t1 = (a > 0).then_some(Lut1d {
        min: min1,
        max: max1,
        data,
    });
    let t3 = (b > 0).then_some(Lut3d {
        size: b,
        min: min3,
        max: max3,
        data: d3,
    });
    let (shaper, lut1d) = if t3.is_some() { (t1, None) } else { (None, t1) };
    Ok(CubeLut {
        title,
        shaper,
        lut3d: t3,
        lut1d,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// xorshift64*: tiny deterministic RNG for tests.
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
        }
        fn f(&mut self) -> f32 {
            (self.next() >> 40) as f32 / (1u64 << 24) as f32
        }
        fn below(&mut self, n: usize) -> usize {
            (self.next() % n as u64) as usize
        }
    }

    fn rows(out: &mut String, rows: &[[f32; 3]]) {
        for [r, g, b] in rows {
            out.push_str(&format!("{r} {g} {b}\n"));
        }
    }

    fn identity3(n: usize) -> Vec<[f32; 3]> {
        let s = (n - 1) as f32;
        (0..n * n * n)
            .map(|i| {
                [
                    (i % n) as f32 / s,
                    (i / n % n) as f32 / s,
                    (i / n / n) as f32 / s,
                ]
            })
            .collect()
    }

    fn file3(n: usize, data: &[[f32; 3]], header: &str) -> String {
        let mut s = format!("TITLE \"t\"\n{header}LUT_3D_SIZE {n}\n");
        rows(&mut s, data);
        s
    }

    fn err(text: &str) -> CubeError {
        parse_cube(text.as_bytes()).expect_err("should be rejected")
    }

    #[test]
    fn identity_luts_round_trip_within_1_over_1023() {
        let mut rng = Rng(0x00C0_FFEE);
        for n in [2, 17, 33, 65] {
            let lut = parse_cube(file3(n, &identity3(n), "").as_bytes()).unwrap();
            assert_eq!(lut.title.as_deref(), Some("t"));
            assert_eq!(lut.lut3d.as_ref().unwrap().size(), n);
            for _ in 0..2000 {
                let x = [rng.f(), rng.f(), rng.f()];
                let y = lut.apply(x);
                for c in 0..3 {
                    assert!((y[c] - x[c]).abs() <= 1.0 / 1023.0, "n={n} {x:?} -> {y:?}");
                }
            }
        }
    }

    #[test]
    fn one_d_only_files_parse_and_interpolate() {
        let mut s = String::from("# comment\r\n\r\nLUT_1D_SIZE 3\r\nDOMAIN_MAX 2 2 2\r\n");
        rows(&mut s, &[[0.0; 3], [0.5, 0.25, 1.0], [1.0; 3]]);
        let lut = parse_cube(format!("\u{FEFF}{}", s.replace('\n', "\r\n")).as_bytes()).unwrap();
        assert!(lut.lut3d.is_none() && lut.shaper.is_none());
        assert_eq!(lut.apply([0.5, 1.0, 3.0]), [0.25, 0.25, 1.0]);
    }

    #[test]
    fn tetrahedral_matches_table_at_lattice_points_on_random_luts() {
        let mut rng = Rng(42);
        for _ in 0..30 {
            let n = 2 + rng.below(8);
            let data: Vec<[f32; 3]> = (0..n * n * n)
                .map(|_| [rng.f(), rng.f() * 4.0 - 2.0, rng.f()])
                .collect();
            let lut = parse_cube(file3(n, &data, "").as_bytes()).unwrap();
            let t = lut.lut3d.as_ref().unwrap();
            assert_eq!(t.data(), &data[..]);
            for _ in 0..20 {
                let (r, g, b) = (rng.below(n), rng.below(n), rng.below(n));
                let s = (n - 1) as f32;
                let y = t.apply([r as f32 / s, g as f32 / s, b as f32 / s]);
                let want = data[r + g * n + b * n * n];
                for c in 0..3 {
                    assert!((y[c] - want[c]).abs() < 1e-5);
                }
            }
        }
    }

    #[test]
    fn shaper_then_3d_equals_manual_composition() {
        let mut rng = Rng(7);
        let shaper: Vec<[f32; 3]> = (0..16).map(|i| [(i as f32 / 15.0).sqrt(); 3]).collect();
        let cube: Vec<[f32; 3]> = (0..125).map(|_| [rng.f(), rng.f(), rng.f()]).collect();
        let mut both = String::from("LUT_1D_SIZE 16\nLUT_1D_INPUT_RANGE 0 4\nLUT_3D_SIZE 5\n");
        rows(&mut both, &shaper);
        rows(&mut both, &cube);
        let lut = parse_cube(both.as_bytes()).unwrap();
        assert!(lut.lut1d.is_none());

        let mut one = String::from("LUT_1D_SIZE 16\nDOMAIN_MAX 4 4 4\n");
        rows(&mut one, &shaper);
        let one = parse_cube(one.as_bytes()).unwrap().lut1d.unwrap();
        let three = parse_cube(file3(5, &cube, "").as_bytes())
            .unwrap()
            .lut3d
            .unwrap();
        for _ in 0..500 {
            let x = [rng.f() * 4.0, rng.f() * 4.0, rng.f() * 4.0];
            assert_eq!(lut.apply(x), three.apply(one.apply(x)));
        }
    }

    #[test]
    fn adobe_and_resolve_dialects_agree() {
        let data = identity3(3);
        let adobe =
            parse_cube(file3(3, &data, "DOMAIN_MIN -1 -1 -1\nDOMAIN_MAX 2 2 2\n").as_bytes())
                .unwrap();
        let resolve = parse_cube(file3(3, &data, "LUT_3D_INPUT_RANGE -1 2\n").as_bytes()).unwrap();
        assert_eq!(adobe, resolve);
        assert_eq!(adobe.lut3d.unwrap().domain(), ([-1.0; 3], [2.0; 3]));
    }

    #[test]
    fn malformed_files_are_rejected_in_plain_language() {
        use CubeError::*;
        let ok = file3(2, &identity3(2), "");
        assert!(matches!(err("LUT_3D_SIZE 1\n0 0 0\n"), BadSize { .. }));
        assert!(matches!(err("LUT_3D_SIZE 130\n"), BadSize { .. }));
        assert!(matches!(err("LUT_3D_SIZE 2.5\n"), BadSize { .. }));
        assert!(matches!(err("LUT_1D_SIZE 65537\n"), BadSize { .. }));
        assert!(matches!(err("LUT_3D_SIZE -3\n"), BadSize { .. }));
        // Wrong entry count: missing, extra, truncated mid-row, header only.
        let mut missing = file3(33, &identity3(33), "");
        missing.truncate(missing.trim_end().rfind('\n').unwrap() + 1);
        let e = err(&missing);
        assert_eq!(
            e.to_string(),
            "This LUT has 35,936 entries but its header says 33×33×33 = 35,937."
        );
        assert!(matches!(
            err(&format!("{ok}0 0 0\n")),
            WrongCount { found: 9, .. }
        ));
        assert!(matches!(err(&ok[..ok.len() - 3]), BadRow { .. }));
        assert!(matches!(
            err("LUT_3D_SIZE 2\n"),
            WrongCount { found: 0, .. }
        ));
        // NaN / Inf / out of range values.
        for bad in ["nan", "NaN", "inf", "-inf", "1e5", "-10001", "1e39"] {
            assert!(
                matches!(
                    err(&ok.replacen("1 1 1", &format!("1 {bad} 1"), 1)),
                    BadValue { .. }
                ),
                "{bad}"
            );
        }
        assert!(matches!(
            err(&ok.replacen("1 1 1", "1 x 1", 1)),
            BadRow { .. }
        ));
        assert!(matches!(
            err(&ok.replacen("1 1 1", "1 1", 1)),
            BadRow { .. }
        ));
        // Out-of-domain / bad domain.
        assert_eq!(
            err(&file3(
                2,
                &identity3(2),
                "DOMAIN_MIN 0 1 0\nDOMAIN_MAX 1 1 1\n"
            )),
            BadDomain
        );
        assert_eq!(
            err(&file3(2, &identity3(2), "LUT_3D_INPUT_RANGE 1 0\n")),
            BadDomain
        );
        assert!(matches!(
            err(&file3(2, &identity3(2), "DOMAIN_MIN 0 0\n")),
            BadKeyword { .. }
        ));
        assert!(matches!(
            err(&file3(2, &identity3(2), "DOMAIN_MAX 1 inf 1\n")),
            BadKeyword { .. }
        ));
        // Header state machine.
        assert!(matches!(
            err(&file3(2, &identity3(2), "LUT_3D_SIZE 2\n")),
            Duplicate { .. }
        ));
        assert!(matches!(
            err(&file3(2, &identity3(2), "TITLE \"x\"\n")),
            Duplicate { .. }
        ));
        assert!(matches!(
            err(&file3(
                2,
                &identity3(2),
                "DOMAIN_MAX 1 1 1\nDOMAIN_MAX 1 1 1\n"
            )),
            Duplicate { .. }
        ));
        assert!(matches!(
            err(&file3(
                2,
                &identity3(2),
                "DOMAIN_MAX 2 2 2\nLUT_3D_INPUT_RANGE 0 2\n"
            )),
            Conflict { .. }
        ));
        assert!(matches!(
            err(&file3(2, &identity3(2), "LUT_1D_INPUT_RANGE 0 2\n")),
            Conflict { .. }
        ));
        assert!(matches!(
            err("0 0 0\nLUT_3D_SIZE 2\n"),
            DataBeforeSize { line: 1 }
        ));
        assert!(matches!(
            err(&format!("{ok}LUT_1D_SIZE 2\n")),
            KeywordAfterData { .. }
        ));
        assert_eq!(err("# just a comment\n"), NoTable);
        assert_eq!(err(""), NoTable);
        // Encoding, line length, file size.
        assert_eq!(parse_cube(b"LUT_3D_SIZE 2\n\xff\xfe 0 0\n"), Err(NotUtf8));
        assert!(matches!(
            err(&format!("# {}\n{ok}", "x".repeat(1100))),
            LineTooLong { line: 1 }
        ));
        let long_title = format!("TITLE \"{}\"\n{ok}", "a".repeat(MAX_TITLE + 1));
        assert!(matches!(err(&long_title), TitleTooLong { line: 1 }));
        let ctl = parse_cube(format!("TITLE \"a\u{7}b\"\n{}", &ok[10..]).as_bytes()).unwrap();
        assert_eq!(ctl.title.as_deref(), Some("ab"));
        let huge = vec![0u8; CUBE_MAX_BYTES + 1]; // zeroed alloc: cheap, never touched
        assert!(matches!(parse_cube(&huge), Err(TooLarge { .. })));
        assert!(parse_cube(&huge[..CUBE_MAX_BYTES]).is_err());
        // Every error has a user-facing sentence.
        assert!(err("LUT_3D_SIZE 1\n").to_string().contains("from 2 to 129"));
    }

    #[test]
    fn mini_fuzz_never_panics() {
        let mut base =
            String::from("TITLE \"fuzz\"\nLUT_1D_SIZE 3\nLUT_1D_INPUT_RANGE 0 1\nLUT_3D_SIZE 2\n");
        rows(&mut base, &[[0.0; 3], [0.5; 3], [1.0; 3]]);
        rows(&mut base, &identity3(2));
        let base = base.into_bytes();
        assert!(parse_cube(&base).is_ok());
        let alphabet = b"0123456789 .-+eE\n\r#\"TLUDINAX_\xff\xc3";
        let mut rng = Rng(0xF022);
        for _ in 0..10_000 {
            let mut b = base.clone();
            for _ in 0..1 + rng.below(4) {
                let at = rng.below(b.len() + 1);
                match rng.below(4) {
                    0 if at < b.len() => b[at] ^= 1 << rng.below(8),
                    1 => b.truncate(at),
                    2 => b.insert(at, alphabet[rng.below(alphabet.len())]),
                    _ if at < b.len() => {
                        b.remove(at);
                    }
                    _ => {}
                }
            }
            if let Ok(lut) = parse_cube(&b) {
                let _ = lut.apply([rng.f(), f32::NAN, -5.0]);
            }
        }
    }
}
