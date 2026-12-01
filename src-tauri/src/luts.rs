//! The LUT store (D28): imported `.cube` files, copied into the app's data folder as
//! `luts/<sha256>.cube` and listed in `luts/index.json`. Projects reference LUTs by hash (core
//! `LutRef`), never by path. Treat everything as hostile: the picked file (size before reading,
//! strict parse), and the store itself on load (index size and shape, each copy re-hashed and
//! re-parsed, links and junctions never followed). Files are only ever created new, never
//! overwritten, and only removed by validated hash from the real store folder.

use crate::api::{ApiError, ApiResult, invalid};
use crate::journal::plain_meta;
use editelier_core::{CUBE_MAX_BYTES, CubeError, CubeLut, LutRef, parse_cube};
use editelier_media::cache;
use editelier_render::{LutId, register_lut, unregister_lut};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const INDEX: &str = "index.json";
const INDEX_MAX_BYTES: u64 = 1 << 20;
const MAX_LUTS: usize = 500;

/// What a LUT looks made for (a hint for the UI; both kinds work in both places).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LutKind {
    /// Camera log -> Rec.709: a shaper, a domain other than 0..1, or "log" in its name.
    Input,
    /// Display-referred 0..1: fits after the look as a creative LUT (or as an input LUT).
    CreativeCapable,
}

/// One stored LUT, as `lut_import` / `lut_list` return it and the index keeps it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LutInfo {
    /// Lowercase hex SHA-256 of the file (its store name and project reference).
    pub hash: String,
    pub name: String,
    pub kind: LutKind,
    /// Table size: the 3D edge (e.g. 33), or the 1D length for a 1D-only file.
    pub size: u32,
    /// File size in bytes.
    pub bytes: u64,
}

impl LutInfo {
    fn valid(&self) -> bool {
        LutRef {
            hash: self.hash.clone(),
            name: self.name.clone(),
        }
        .check()
        .is_ok()
            && self.size >= 2
            && self.bytes <= CUBE_MAX_BYTES as u64
    }
}

pub struct LutStore {
    dir: PathBuf,
    /// Loaded on first use (`None` until then); every listed LUT is registered with the renderer.
    index: Mutex<Option<Vec<LutInfo>>>,
}

fn sha256(bytes: &[u8]) -> LutId {
    LutId(Sha256::digest(bytes).into())
}

/// At most [`CUBE_MAX_BYTES`] from `p` (`None` if longer: it grew after the size check).
fn read_capped(p: &Path) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    std::fs::File::open(p)
        .ok()?
        .take(CUBE_MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() <= CUBE_MAX_BYTES).then_some(bytes)
}

/// A display name from the file name: no control characters or slashes, at most 120 chars.
fn display_name(path: &Path) -> String {
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let name: String = stem
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, '/' | '\\'))
        .take(120)
        .collect();
    match name.trim() {
        "" => "LUT".into(),
        n => n.into(),
    }
}

fn kind_of(lut: &CubeLut, name: &str) -> LutKind {
    let unit = |(lo, hi): ([f32; 3], [f32; 3])| lo == [0.0; 3] && hi == [1.0; 3];
    if lut.shaper.is_some()
        || lut.lut3d.as_ref().is_some_and(|t| !unit(t.domain()))
        || lut.lut1d.as_ref().is_some_and(|t| !unit(t.domain()))
        || name.to_lowercase().contains("log")
    {
        LutKind::Input
    } else {
        LutKind::CreativeCapable
    }
}

impl LutStore {
    pub fn new(dir: PathBuf) -> Self {
        LutStore {
            dir,
            index: Mutex::new(None),
        }
    }

    /// The store folder and its parent are real folders (not links or junctions).
    fn real_dir(&self) -> bool {
        let dir = |p: &Path| plain_meta(p).is_some_and(|m| m.is_dir());
        dir(&self.dir) && self.dir.parent().is_some_and(dir)
    }

    fn file(&self, id: LutId) -> PathBuf {
        self.dir.join(format!("{}.cube", id.to_hex()))
    }

    /// Our copy of `id`: a plain file in the real store folder whose bytes hash to `id`.
    fn read_own(&self, id: LutId) -> Option<Vec<u8>> {
        let p = self.file(id);
        let m = plain_meta(&p)?;
        if !self.real_dir() || !m.is_file() || m.len() > CUBE_MAX_BYTES as u64 {
            return None;
        }
        read_capped(&p).filter(|b| sha256(b) == id)
    }

    /// The index on disk, keeping only entries whose copy is intact (registered as they load).
    /// A missing, oversized or malformed index is an empty store; nothing is deleted.
    fn load(&self) -> Vec<LutInfo> {
        let path = self.dir.join(INDEX);
        let ok = self.real_dir()
            && plain_meta(&path).is_some_and(|m| m.is_file() && m.len() <= INDEX_MAX_BYTES);
        let entries: Vec<LutInfo> = ok
            .then(|| std::fs::read(&path).ok())
            .flatten()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let mut out: Vec<LutInfo> = Vec::new();
        for e in entries.into_iter().take(MAX_LUTS) {
            let Some(id) = LutId::from_hex(&e.hash).filter(|_| e.valid()) else {
                continue;
            };
            if out.iter().any(|o| o.hash == e.hash) {
                continue;
            }
            match self.read_own(id).map(|b| parse_cube(&b)) {
                Some(Ok(lut)) => {
                    register_lut(id, Arc::new(lut));
                    out.push(e);
                }
                _ => eprintln!("luts: {} is missing or damaged; skipped", e.hash),
            }
        }
        out
    }

    fn with_index<T>(&self, f: impl FnOnce(&mut Vec<LutInfo>) -> T) -> T {
        let mut g = self.index.lock().unwrap_or_else(|e| e.into_inner());
        f(g.get_or_insert_with(|| self.load()))
    }

    fn save(&self, index: &[LutInfo]) -> ApiResult<()> {
        if !self.real_dir() {
            return Err(not_plain());
        }
        let json = serde_json::to_vec_pretty(index).map_err(|e| invalid(&e.to_string()))?;
        cache::write_atomic(&self.dir.join(INDEX), &json)
            .map_err(|e| ApiError::new("io", format!("Couldn't save the LUT list: {e}")))
    }

    /// Loads the store (once) so every stored LUT is registered before a project renders.
    pub fn ensure(&self) {
        self.with_index(|_| ());
    }

    pub fn list(&self) -> Vec<LutInfo> {
        self.with_index(|i| i.clone())
    }

    /// Import the `.cube` file at `raw` (from the native dialog via the webview: untrusted).
    /// Importing the same bytes again returns the stored entry; nothing is ever overwritten.
    pub fn import(&self, raw: &str) -> ApiResult<LutInfo> {
        crate::library::local_disk(raw)?;
        let picked = Path::new(raw);
        if !picked
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("cube"))
        {
            return Err(invalid("Pick a .cube LUT file."));
        }
        let path = std::fs::canonicalize(picked)
            .map_err(|_| invalid("That LUT file was moved or deleted."))?;
        let meta = std::fs::metadata(&path).map_err(|_| invalid("That LUT file can't be read."))?;
        if !meta.is_file() {
            return Err(invalid("That is not a file."));
        }
        let too_large = |bytes: usize| bad_lut(CubeError::TooLarge { bytes });
        if meta.len() > CUBE_MAX_BYTES as u64 {
            return Err(too_large(usize::try_from(meta.len()).unwrap_or(usize::MAX)));
        }
        let bytes = read_capped(&path).ok_or_else(|| too_large(CUBE_MAX_BYTES + 1))?;
        self.add(&bytes, display_name(&path))
    }

    /// Store `.cube` `bytes` (untrusted: parsed and capped here) under `name` (already clean).
    /// The same bytes again return the stored entry; nothing is ever overwritten.
    pub fn add(&self, bytes: &[u8], name: String) -> ApiResult<LutInfo> {
        let lut = parse_cube(bytes).map_err(bad_lut)?;
        let id = sha256(bytes);
        let size = lut
            .lut3d
            .as_ref()
            .map(|t| t.size())
            .or(lut.lut1d.as_ref().map(|t| t.size()))
            .unwrap_or(0);
        let info = LutInfo {
            hash: id.to_hex(),
            kind: kind_of(&lut, &name),
            name,
            size: u32::try_from(size).unwrap_or(0),
            bytes: bytes.len() as u64,
        };
        self.with_index(|index| {
            if let Some(e) = index.iter().find(|e| e.hash == info.hash) {
                return Ok(e.clone());
            }
            if index.len() >= MAX_LUTS {
                return Err(invalid(
                    "You have 500 LUTs; remove some before adding more.",
                ));
            }
            std::fs::create_dir_all(&self.dir)
                .map_err(|e| ApiError::new("io", format!("Couldn't make the LUT folder: {e}")))?;
            if !self.real_dir() {
                return Err(not_plain());
            }
            match cache::write_new(&self.file(id), bytes) {
                Ok(()) => {}
                // A copy is already there (an earlier import whose index write failed): keep it
                // only if it is exactly these bytes.
                Err(_) if self.read_own(id).is_some() => {}
                Err(e) => {
                    return Err(ApiError::new(
                        "io",
                        format!("Couldn't store the LUT (an unexpected file is in the way): {e}"),
                    ));
                }
            }
            register_lut(id, Arc::new(lut));
            index.push(info.clone());
            self.save(index)?;
            Ok(info)
        })
    }

    /// The `.cube` text of stored LUT `hash` (for a look file), re-hashed on read.
    pub fn cube_text(&self, hash: &str) -> ApiResult<String> {
        let gone = || ApiError::new("not_found", "That LUT isn't in your LUTs any more.");
        let id = LutId::from_hex(hash).ok_or_else(gone)?;
        if !self.with_index(|i| i.iter().any(|e| e.hash == hash)) {
            return Err(gone());
        }
        let bytes = self.read_own(id).ok_or_else(gone)?;
        String::from_utf8(bytes).map_err(|_| bad_lut(CubeError::NotUtf8))
    }

    /// Remove LUT `hash` from the store: from the index, the renderers, and its copy (only a
    /// plain file in the real store folder; links and junctions are left alone).
    pub fn remove(&self, hash: &str) -> ApiResult<()> {
        let id = LutId::from_hex(hash).ok_or_else(|| invalid("That isn't a LUT id."))?;
        self.with_index(|index| {
            let before = index.len();
            index.retain(|e| e.hash != hash);
            if index.len() == before {
                return Err(ApiError::new("not_found", "That LUT isn't in your LUTs."));
            }
            self.save(index)?;
            unregister_lut(id);
            let p = self.file(id);
            if self.real_dir() && plain_meta(&p).is_some_and(|m| m.is_file()) {
                let _ = std::fs::remove_file(&p);
            }
            Ok(())
        })
    }
}

fn bad_lut(e: CubeError) -> ApiError {
    ApiError::new("bad_lut", e.to_string())
}

fn not_plain() -> ApiError {
    ApiError::new(
        "invalid",
        "The LUT folder is a link or junction; Editelier won't write through it.",
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::journal::tests::junction;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join("editelier-luts-test").join(name);
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// A small valid 2³ LUT; `k` varies the bytes (and so the hash).
    fn cube(dir: &Path, file: &str, k: u32) -> String {
        let mut s = format!("TITLE \"t{k}\"\nLUT_3D_SIZE 2\n");
        for i in 0..8 {
            let v = |b: u32| if i & b != 0 { 1.0 } else { 0.0 };
            s.push_str(&format!("{} {} {}\n", v(1), v(2), v(4) * 0.5));
        }
        let p = dir.join(file);
        std::fs::write(&p, s).unwrap();
        p.display().to_string()
    }

    fn store(base: &Path) -> LutStore {
        LutStore::new(base.join("data").join("luts"))
    }

    #[test]
    fn import_stores_a_copy_once_and_never_overwrites() {
        let base = tmp("import");
        let src = cube(&base, "Teal Log.cube", 1);
        let s = store(&base);
        let a = s.import(&src).unwrap();
        assert_eq!(
            (a.name.as_str(), a.kind, a.size),
            ("Teal Log", LutKind::Input, 2)
        );
        assert!(
            LutRef {
                hash: a.hash.clone(),
                name: a.name.clone()
            }
            .check()
            .is_ok()
        );
        let copy = s.dir.join(format!("{}.cube", a.hash));
        let original = std::fs::read(&copy).unwrap();
        // Same bytes again: the same entry, the copy untouched.
        assert_eq!(s.import(&src).unwrap(), a);
        assert_eq!(std::fs::read(&copy).unwrap(), original);
        // A reload re-hashes the copy and registers it.
        let again = store(&base);
        assert_eq!(again.list(), vec![a.clone()]);
        // A planted file under another LUT's store name is never overwritten or trusted.
        let other = cube(&base, "Warm.cube", 2);
        let id = sha256(&std::fs::read(&other).unwrap()).to_hex();
        let planted = s.dir.join(format!("{id}.cube"));
        std::fs::write(&planted, "planted").unwrap();
        assert!(s.import(&other).is_err());
        assert_eq!(std::fs::read(&planted).unwrap(), b"planted");
        // A copy damaged on disk is skipped on load (not deleted).
        std::fs::write(&copy, "damaged").unwrap();
        assert!(store(&base).list().is_empty());
        assert!(copy.exists());
    }

    #[test]
    fn hostile_picks_are_refused() {
        let base = tmp("hostile");
        let s = store(&base);
        let txt = base.join("a.txt");
        std::fs::write(&txt, "LUT_3D_SIZE 2\n").unwrap();
        let big = base.join("big.cube");
        std::fs::File::create(&big)
            .unwrap()
            .set_len(CUBE_MAX_BYTES as u64 + 1)
            .unwrap();
        let bad = base.join("bad.cube");
        std::fs::write(&bad, "LUT_3D_SIZE 2\n0 0 0\n").unwrap();
        for raw in [
            txt.display().to_string(),
            big.display().to_string(),
            bad.display().to_string(),
            base.join("gone.cube").display().to_string(),
            r"\\host\share\a.cube".into(),
            "relative.cube".into(),
            String::new(),
        ] {
            assert!(s.import(&raw).is_err(), "{raw}");
        }
        assert_eq!(
            s.import(&big.display().to_string()).unwrap_err().code,
            "bad_lut"
        );
        assert!(s.list().is_empty());
    }

    #[test]
    fn remove_takes_only_a_valid_hash_from_our_store() {
        let base = tmp("remove");
        let s = store(&base);
        let a = s.import(&cube(&base, "a.cube", 3)).unwrap();
        for bad in [
            String::new(),
            "../index".into(),
            a.hash.to_uppercase(),
            format!("{}/..", &a.hash[..61]),
            format!("{}.cube", a.hash),
        ] {
            assert!(s.remove(&bad).is_err(), "{bad}");
        }
        assert_eq!(s.remove(&"0".repeat(64)).unwrap_err().code, "not_found");
        let id = LutId::from_hex(&a.hash).unwrap();
        assert!(editelier_render::registered_lut(id).is_some());
        s.remove(&a.hash).unwrap();
        assert!(s.list().is_empty() && editelier_render::registered_lut(id).is_none());
        assert!(!s.dir.join(format!("{}.cube", a.hash)).exists());
    }

    #[test]
    fn a_junction_store_is_refused() {
        let base = tmp("junction");
        let outside = base.join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::create_dir_all(base.join("data")).unwrap();
        let s = store(&base);
        if !junction(&s.dir, &outside) {
            return eprintln!("SKIP: mklink /J unavailable");
        }
        let src = cube(&base, "j.cube", 4);
        assert!(s.import(&src).is_err());
        assert_eq!(
            std::fs::read_dir(&outside).unwrap().count(),
            0,
            "wrote through"
        );
        // A victim file named like a store copy, behind the junction, is never read or deleted.
        let hash = sha256(&std::fs::read(&src).unwrap()).to_hex();
        let victim = outside.join(format!("{hash}.cube"));
        std::fs::copy(&src, &victim).unwrap();
        let entry = serde_json::json!([{"hash": hash, "name": "j", "kind": "creative-capable",
            "size": 2, "bytes": 1}]);
        std::fs::write(outside.join(INDEX), entry.to_string()).unwrap();
        let fresh = store(&base);
        assert!(fresh.list().is_empty());
        assert!(fresh.remove(&hash).is_err());
        assert!(victim.exists());
    }
}
