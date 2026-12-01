//! `.editelier-look` files on disk (D28 U3). Paths come only from the native dialogs; the file
//! read is hostile (size before reading, core's strict parse, an embedded LUT goes through the
//! LUT store's own import). Errors are plain words, never paths.

use crate::api::{ApiError, ApiResult};
use crate::luts::LutStore;
use editelier_core::{
    Error as CoreError, Grade, LOOK_EXT, LOOK_LUT_MAX_BYTES, LookFile, look_name,
};
use editelier_media::cache;
use serde::Serialize;
use std::io::Read;
use std::path::{Path, PathBuf};

/// What `look_import` hands the UI: a validated grade whose LUT (if any) is in the store.
#[derive(Debug, Serialize)]
pub struct LoadedLook {
    pub name: String,
    pub grade: Grade,
}

fn bad_look(e: CoreError) -> ApiError {
    let msg = match e {
        CoreError::Invalid(why) => {
            let mut c = why.chars();
            c.next()
                .map(|f| format!("{}{}.", f.to_uppercase(), c.as_str()))
                .unwrap_or_default()
        }
        _ => "This look file is damaged.".into(),
    };
    ApiError::new("bad_look", msg)
}

fn has_ext(p: &Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case(LOOK_EXT))
}

fn not_local() -> ApiError {
    ApiError::new("invalid", "Pick a place on this PC's drives.")
}

/// A safe default file name for the save dialog (no extension).
pub fn file_stem(name: &str) -> String {
    let s: String = look_name(name)
        .chars()
        .filter(|c| !matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'))
        .take(80)
        .collect();
    match s.trim().trim_end_matches('.') {
        "" => "Look".into(),
        s => s.into(),
    }
}

/// Write `grade` as a look file at `picked` (from the save dialog, which already asked before
/// replacing). A creative LUT is embedded from the store.
pub fn export(luts: &LutStore, grade: Grade, picked: &Path) -> ApiResult<()> {
    crate::library::local_disk(&picked.to_string_lossy()).map_err(|_| not_local())?;
    let mut path = PathBuf::from(picked);
    if !has_ext(&path) {
        path.as_mut_os_string().push(format!(".{LOOK_EXT}"));
        // The dialog only confirmed the name without the ending: never replace this one silently.
        if path.exists() {
            return Err(ApiError::new(
                "exists",
                "A file with that name is already there; pick another name.",
            ));
        }
    }
    let name = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let cube = grade
        .lut
        .as_ref()
        .map(|l| luts.cube_text(&l.file.hash))
        .transpose()?;
    let json = LookFile {
        name: look_name(&name),
        grade,
        cube,
    }
    .to_json()
    .map_err(bad_look)?;
    cache::write_atomic(&path, json.as_bytes())
        .map_err(|_| ApiError::new("io", "Couldn't save the look there. Try another folder."))
}

/// Read the look file at `picked` (from the open dialog). Its LUT, if any, is added to the store
/// and the returned grade points at the store's copy.
pub fn import(luts: &LutStore, picked: &Path) -> ApiResult<LoadedLook> {
    crate::library::local_disk(&picked.to_string_lossy()).map_err(|_| not_local())?;
    if !has_ext(picked) {
        return Err(ApiError::new("invalid", "Pick an .editelier-look file."));
    }
    let unreadable = || ApiError::new("invalid", "That look file can't be read.");
    let meta = std::fs::metadata(picked).map_err(|_| unreadable())?;
    let too_large = || ApiError::new("bad_look", "This look file is too large.");
    if !meta.is_file() {
        return Err(unreadable());
    }
    if meta.len() > LOOK_LUT_MAX_BYTES as u64 {
        return Err(too_large());
    }
    let mut bytes = Vec::new();
    std::fs::File::open(picked)
        .map_err(|_| unreadable())?
        .take(LOOK_LUT_MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| unreadable())?;
    let mut look = LookFile::from_json(&bytes).map_err(bad_look)?;
    if let (Some(lut), Some(cube)) = (look.grade.lut.as_mut(), &look.cube) {
        let info = luts.add(cube.as_bytes(), lut.file.name.clone())?;
        lut.file.hash = info.hash;
        lut.file.name = info.name;
    }
    Ok(LoadedLook {
        name: look.name,
        grade: look.grade,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use editelier_core::{GradeLut, LutRef};

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join("editelier-look-test").join(name);
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn cube_file(dir: &Path) -> PathBuf {
        let mut s = String::from("LUT_3D_SIZE 2\n");
        for i in 0..8 {
            let v = |b: u32| if i & b != 0 { 1.0 } else { 0.0 };
            s.push_str(&format!("{} {} {}\n", v(1), v(2), v(4) * 0.25));
        }
        let p = dir.join("Warm.cube");
        std::fs::write(&p, s).unwrap();
        p
    }

    #[test]
    fn export_then_import_restores_the_grade_and_its_lut() {
        let base = tmp("roundtrip");
        let luts = LutStore::new(base.join("data").join("luts"));
        let info = luts
            .import(&cube_file(&base).display().to_string())
            .unwrap();
        let grade = Grade {
            look: Some("golden-hour".into()),
            strength: 0.6,
            lut: Some(Box::new(GradeLut {
                file: LutRef {
                    hash: info.hash.clone(),
                    name: info.name.clone(),
                },
                strength: 0.7,
            })),
            ..Grade::default()
        };
        export(&luts, grade.clone(), &base.join("My look")).unwrap();
        let file = base.join("My look.editelier-look");
        assert!(file.is_file());
        // Without the ending, an existing file is never replaced.
        assert_eq!(
            export(&luts, grade.clone(), &base.join("My look"))
                .unwrap_err()
                .code,
            "exists"
        );
        // A fresh store (another PC) gets the LUT from the file itself.
        let other = LutStore::new(base.join("other").join("luts"));
        let back = import(&other, &file).unwrap();
        assert_eq!((back.name.as_str(), &back.grade), ("My look", &grade));
        assert_eq!(other.list().len(), 1);
    }

    #[test]
    fn hostile_files_are_refused_in_plain_words() {
        let base = tmp("hostile");
        let luts = LutStore::new(base.join("data").join("luts"));
        let bad = base.join("bad.editelier-look");
        std::fs::write(&bad, r#"{"format":"editelier-look","version":9}"#).unwrap();
        let big = base.join("big.editelier-look");
        std::fs::File::create(&big)
            .unwrap()
            .set_len(LOOK_LUT_MAX_BYTES as u64 + 1)
            .unwrap();
        let txt = base.join("a.txt");
        std::fs::write(&txt, "{}").unwrap();
        for p in [&bad, &big, &txt, &base.join("gone.editelier-look")] {
            let e = import(&luts, p).unwrap_err();
            assert!(
                !e.message.contains(&*base.to_string_lossy()),
                "{}",
                e.message
            );
        }
        assert!(
            import(&luts, &bad)
                .unwrap_err()
                .message
                .starts_with("This look was saved by a newer")
        );
        assert!(import(&luts, Path::new(r"\\host\share\a.editelier-look")).is_err());
        assert_eq!(file_stem("a:b/c?\u{1}.."), "abc");
        assert_eq!(file_stem("  "), "Look");
    }
}
