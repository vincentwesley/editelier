//! Crash journal (D26, A-UI-07). Each open project has an app-owned sidecar folder:
//! `<data>\journal\<hash of the project path>` for saved projects, `<data>\autosave\<time>-<pid>`
//! for untitled ones; never next to the user's file. It holds `lock` (our PID) and
//! `journal.jsonl`: line 1 is a checkpoint (the whole project), then one sealed [`Op`] per edit,
//! appended at once (survives a killed process) and `sync_data`'d by the tick loop at most 1 s
//! later. Autosave rewrites the file as a fresh checkpoint (compaction). A clean close deletes
//! the folder; a folder whose lock PID is dead at launch is a crash and gets replayed.
//!
//! The journal is untrusted input: size-capped, strict serde, CRC per line, replay stops at the
//! first bad line, and the only path it can carry must hash to its own folder name.

use editelier_core::{Op, Session, from_json, seal, to_json, unseal};
use serde::{Deserialize, Serialize};
use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

const JOURNAL: &str = "journal.jsonl";
const LOCK: &str = "lock";
const MAX_BYTES: u64 = 128 << 20;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Head {
    journal: u32,
    /// The user's project file, if saved.
    path: Option<String>,
    /// The checkpoint differs from the saved file (an autosave, or never saved).
    dirty: bool,
    /// The project JSON (`to_json`).
    project: String,
}

/// FNV-1a 64 of the lower-cased path: a stable, fixed-alphabet folder name.
fn hash(path: &Path) -> String {
    let h = path
        .to_string_lossy()
        .to_lowercase()
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3)
        });
    format!("{h:016x}")
}

/// The sidecar folder for a project at `path` (or a new untitled one).
pub fn dir_for(data: &Path, path: Option<&Path>) -> PathBuf {
    match path {
        Some(p) => data.join("journal").join(hash(p)),
        None => {
            let t = SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos());
            data.join("autosave")
                .join(format!("{t:x}-{:x}", std::process::id()))
        }
    }
}

pub struct Journal {
    dir: PathBuf,
    /// Open for appends; `None` only when a checkpoint failed and the old file couldn't be
    /// opened again (the next checkpoint tries afresh).
    file: Option<File>,
    unsynced: bool,
    /// Undo/redo depth at the checkpoint: history below it isn't in this journal.
    base: (usize, usize),
}

impl Journal {
    /// Take the folder for this process and write a first checkpoint.
    pub fn start(dir: PathBuf, s: &Session, path: Option<&Path>, dirty: bool) -> io::Result<Self> {
        std::fs::create_dir_all(&dir)?;
        std::fs::write(dir.join(LOCK), std::process::id().to_string())?;
        let file = Some(checkpoint_file(&dir, s, path, dirty)?);
        Ok(Journal {
            dir,
            file,
            unsynced: false,
            base: s.depth(),
        })
    }

    #[cfg(test)]
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Compaction: replace the journal by one checkpoint of `s`.
    pub fn checkpoint(&mut self, s: &Session, path: Option<&Path>, dirty: bool) -> io::Result<()> {
        // Closed first: not every Windows file system replaces a file that is open.
        self.file = None;
        self.file = match checkpoint_file(&self.dir, s, path, dirty) {
            Ok(f) => Some(f),
            Err(e) => {
                self.file = append(&self.dir.join(JOURNAL)).ok();
                return Err(e);
            }
        };
        self.unsynced = false;
        self.base = s.depth();
        Ok(())
    }

    /// Journal `op`, just applied to `s`; `before` is `s.depth()` before it. An undo or redo
    /// reaching history older than the checkpoint can't be replayed, so it checkpoints instead.
    pub fn record(
        &mut self,
        op: &Op,
        before: (usize, usize),
        s: &Session,
        path: Option<&Path>,
    ) -> io::Result<()> {
        let older = match op {
            Op::Do { .. } => {
                self.base.1 = 0; // a new edit clears redo
                false
            }
            Op::Undo => before.0 <= self.base.0,
            Op::Redo => before.1 <= self.base.1,
        };
        if older {
            return self.checkpoint(s, path, true);
        }
        let Some(f) = &mut self.file else {
            return self.checkpoint(s, path, true);
        };
        f.write_all(op.line().as_bytes())?;
        self.unsynced = true;
        Ok(())
    }

    /// Flush to disk if anything was appended since the last sync.
    pub fn sync(&mut self) -> io::Result<()> {
        if std::mem::take(&mut self.unsynced)
            && let Some(f) = &self.file
        {
            f.sync_data()?;
        }
        Ok(())
    }

    /// Clean close: nothing to recover.
    pub fn close(self) {
        drop(self.file);
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Write `journal.jsonl` as one checkpoint line (temp + fsync + rename), open it for appends.
fn checkpoint_file(dir: &Path, s: &Session, path: Option<&Path>, dirty: bool) -> io::Result<File> {
    let head = Head {
        journal: 1,
        path: path.map(|p| p.display().to_string()),
        dirty,
        project: to_json(s.project()),
    };
    let line = seal(&serde_json::to_string(&head).map_err(io::Error::other)?);
    let (file, tmp) = (dir.join(JOURNAL), dir.join("journal.part"));
    let mut f = File::create(&tmp)?;
    f.write_all(line.as_bytes())?;
    f.sync_all()?;
    drop(f);
    std::fs::rename(&tmp, &file)?;
    append(&file)
}

fn append(file: &Path) -> io::Result<File> {
    OpenOptions::new().append(true).open(file)
}

pub struct Recovered {
    pub session: Session,
    pub path: Option<PathBuf>,
    /// When the journal was last written.
    pub at: SystemTime,
}

fn alive(pid: u32) -> bool {
    use windows::Win32::Foundation::{CloseHandle, STILL_ACTIVE};
    use windows::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    if pid == std::process::id() {
        return true;
    }
    // SAFETY: plain query handle, closed below.
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return false;
        };
        let mut code = 0u32;
        let ok = GetExitCodeProcess(h, &mut code).is_ok();
        let _ = CloseHandle(h);
        ok && code == STILL_ACTIVE.0 as u32
    }
}

/// A program with the same file name as this one runs as `pid`. Windows reuses numbers: after a
/// power cut another program often has the crashed app's, and its edits would never be offered.
fn ours(pid: u32) -> bool {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{
        OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
        QueryFullProcessImageNameW,
    };
    if !alive(pid) {
        return false;
    }
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    // SAFETY: plain query handle, closed below; `len` is the buffer's size.
    let read = unsafe {
        let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return false;
        };
        let r = QueryFullProcessImageNameW(
            h,
            PROCESS_NAME_WIN32,
            windows::core::PWSTR(buf.as_mut_ptr()),
            &mut len,
        );
        let _ = CloseHandle(h);
        r.is_ok()
    };
    // Can't tell: treat it as ours, so a running app's journal is never taken.
    if !read {
        return true;
    }
    let path = String::from_utf16_lossy(&buf[..len as usize]);
    let name = |p: &Path| {
        p.file_name()
            .map(|n| n.to_string_lossy().to_ascii_lowercase())
    };
    std::env::current_exe().map_or(true, |me| name(&me) == name(Path::new(&path)))
}

/// Not a link, junction or other reparse point (a folder or file in its own right).
pub(crate) fn plain_meta(p: &Path) -> Option<std::fs::Metadata> {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    std::fs::symlink_metadata(p)
        .ok()
        .filter(|m| m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0)
}

/// Exactly the names [`dir_for`] makes: 16 hex under `journal`, `<hex>-<hex>` under `autosave`.
fn name_ok(kind: &str, name: &str) -> bool {
    let hex = |s: &str| !s.is_empty() && s.len() <= 32 && s.bytes().all(|b| b.is_ascii_hexdigit());
    match kind {
        "journal" => name.len() == 16 && hex(name),
        "autosave" => name.split_once('-').is_some_and(|(a, b)| hex(a) && hex(b)),
        _ => false,
    }
}

/// `dir` is a sidecar of a crashed app: a real folder with a generated name, directly in a real
/// `journal`/`autosave` folder of the real `data` folder, holding a real `lock` file whose PID
/// isn't running. Only such folders are ever replayed or deleted.
fn crashed(data: &Path, dir: &Path) -> bool {
    let (Some(parent), Some(name)) = (dir.parent(), dir.file_name().and_then(|n| n.to_str()))
    else {
        return false;
    };
    let Some(kind) = parent.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    let real_dir = |p: &Path| plain_meta(p).is_some_and(|m| m.is_dir());
    if !(name_ok(kind, name) && real_dir(data) && real_dir(parent) && real_dir(dir)) {
        return false;
    }
    let (Ok(root), Ok(canon)) = (std::fs::canonicalize(data), std::fs::canonicalize(dir)) else {
        return false;
    };
    if canon != root.join(kind).join(name) {
        return false;
    }
    let lock = dir.join(LOCK);
    plain_meta(&lock).is_some_and(|m| m.is_file() && m.len() <= 32)
        && std::fs::read_to_string(&lock)
            .ok()
            .and_then(|p| p.trim().parse().ok())
            .is_some_and(|pid| !ours(pid))
}

/// The newest sidecar whose owner is gone (an unclean shutdown), if any.
pub fn find_crashed(data: &Path) -> Option<PathBuf> {
    ["journal", "autosave"]
        .iter()
        .map(|k| data.join(k))
        .filter(|root| plain_meta(root).is_some_and(|m| m.is_dir()))
        .filter_map(|root| std::fs::read_dir(root).ok())
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|d| crashed(data, d))
        .max_by_key(|d| {
            std::fs::metadata(d.join(JOURNAL))
                .and_then(|m| m.modified())
                .unwrap_or(SystemTime::UNIX_EPOCH)
        })
}

/// Delete a crashed sidecar, re-checking it is one first (never anything else).
pub fn discard(data: &Path, dir: &Path) {
    if crashed(data, dir) {
        let _ = std::fs::remove_dir_all(dir);
    }
}

/// Replay a crashed sidecar. `None` when there's nothing worth recovering (clean checkpoint,
/// unreadable or forged); the caller discards the folder either way once it has its own.
pub fn recover(dir: &Path) -> Option<Recovered> {
    let file = dir.join(JOURNAL);
    let meta = std::fs::symlink_metadata(&file).ok()?;
    if !meta.is_file() || meta.len() > MAX_BYTES {
        return None;
    }
    let bytes = std::fs::read(&file).ok()?;
    // A torn multi-byte tail must not lose the whole file: keep the valid UTF-8 prefix.
    let text = match std::str::from_utf8(&bytes) {
        Ok(t) => t,
        Err(e) => std::str::from_utf8(&bytes[..e.valid_up_to()]).ok()?,
    };
    let mut lines = text.split_inclusive('\n');
    let head: Head = serde_json::from_str(unseal(lines.next()?)?).ok()?;
    if head.journal != 1 {
        return None;
    }
    let path = head.path.map(PathBuf::from);
    let kind = dir.parent().and_then(Path::file_name)?;
    let named = dir.file_name()?.to_str()?;
    let ok = match &path {
        Some(p) => {
            kind == "journal"
                && named == hash(p)
                && p.is_absolute()
                && p.extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case(crate::commands::PROJECT_EXT))
        }
        None => kind == "autosave",
    };
    if !ok {
        return None;
    }
    let base = from_json(&head.project).ok()?;
    let (session, n) = Session::replay(base, lines);
    if n == 0 && !head.dirty {
        return None;
    }
    Some(Recovered {
        session,
        path,
        at: meta.modified().unwrap_or_else(|_| SystemTime::now()),
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use editelier_core::{Command, Project, Settings};

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir()
            .join("editelier-journal-test")
            .join(name);
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn rename(s: &mut Session, j: &mut Journal, name: &str) {
        let before = s.depth();
        let cmd = Command::Rename { name: name.into() };
        s.execute(&cmd).unwrap();
        j.record(&Op::Do { cmd }, before, s, None).unwrap();
    }

    fn undo(s: &mut Session, j: &mut Journal) {
        let before = s.depth();
        s.undo().unwrap();
        j.record(&Op::Undo, before, s, None).unwrap();
    }

    #[test]
    fn killed_session_recovers_with_history_and_compaction() {
        let data = tmp("kill");
        let mut s = Session::new(Project::new(Settings::default()));
        let mut j = Journal::start(dir_for(&data, None), &s, None, false).unwrap();
        let dir = j.dir().to_path_buf();
        // Nothing edited yet: a crash now has nothing to recover.
        assert!(recover(&dir).is_none());
        for n in ["a", "b", "c"] {
            rename(&mut s, &mut j, n);
        }
        j.checkpoint(&s, None, true).unwrap();
        let lines = || {
            std::fs::read_to_string(dir.join(JOURNAL))
                .unwrap()
                .lines()
                .count()
        };
        assert_eq!(lines(), 1, "compaction truncates");
        rename(&mut s, &mut j, "d");
        undo(&mut s, &mut j);
        assert_eq!(lines(), 3);
        // Undo below the checkpoint can't be journalled: it checkpoints instead.
        undo(&mut s, &mut j);
        assert_eq!(lines(), 1);
        rename(&mut s, &mut j, "e");
        j.sync().unwrap();
        // Simulated kill: the journal is dropped without close, the lock names a dead PID.
        drop(j);
        std::fs::write(dir.join(LOCK), "4294967295").unwrap();
        assert_eq!(find_crashed(&data), Some(dir.clone()));
        let r = recover(&dir).unwrap();
        assert_eq!(to_json(r.session.project()), to_json(s.project()));
        assert_eq!(r.session.project().info.name, "e");
        assert_eq!(r.session.depth(), (1, 0));
        // Our own live lock is never "crashed"; a clean close removes the folder.
        let j = Journal::start(dir.clone(), &r.session, None, true).unwrap();
        assert_eq!(find_crashed(&data), None);
        j.close();
        assert!(!dir.exists());
    }

    #[test]
    fn forged_or_torn_journals_never_panic_or_escape() {
        let data = tmp("forged");
        let s = Session::new(Project::new(Settings::default()));
        let evil = Path::new(r"C:\Windows\evil.editelier");
        // A path that doesn't hash to the folder is refused.
        let j = Journal::start(data.join("journal").join("0000"), &s, Some(evil), true).unwrap();
        assert!(recover(j.dir()).is_none());
        let good = Journal::start(dir_for(&data, Some(evil)), &s, Some(evil), true).unwrap();
        assert_eq!(recover(good.dir()).unwrap().path.as_deref(), Some(evil));
        // A path in an untitled sidecar is refused too.
        let j = Journal::start(dir_for(&data, None), &s, Some(evil), true).unwrap();
        assert!(recover(j.dir()).is_none());
        // Garbage of every length.
        let file = j.dir().join(JOURNAL);
        let full = std::fs::read(&file).unwrap();
        for cut in (0..full.len()).step_by(97) {
            std::fs::write(&file, &full[..cut]).unwrap();
            assert!(recover(j.dir()).is_none());
        }
        std::fs::write(&file, [0xff, 0xfe, b'\n', 0]).unwrap();
        assert!(recover(j.dir()).is_none());
    }

    /// A folder that looks crashed: generated name, dead-PID lock, a journal.
    fn bait(dir: &Path) {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join(LOCK), "4294967295").unwrap();
        std::fs::write(dir.join(JOURNAL), "x").unwrap();
    }

    pub(crate) fn junction(link: &Path, target: &Path) -> bool {
        std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()
            .is_ok_and(|o| o.status.success())
    }

    #[test]
    fn only_real_locked_generated_folders_are_crashed_or_deleted() {
        let data = tmp("only-real");
        // No lock, a live lock, a link-free but badly named folder: all left untouched.
        let lockless = data.join("autosave").join("abc-def");
        std::fs::create_dir_all(&lockless).unwrap();
        std::fs::write(lockless.join(JOURNAL), "x").unwrap();
        let odd = data.join("journal").join("Documents");
        bait(&odd);
        let live = data.join("journal").join("0123456789abcdef");
        bait(&live);
        std::fs::write(live.join(LOCK), std::process::id().to_string()).unwrap();
        assert_eq!(find_crashed(&data), None);
        for d in [&lockless, &odd, &live] {
            discard(&data, d);
            assert!(d.exists(), "{}", d.display());
        }
        // The real thing is found and deleted.
        let real = data.join("autosave").join("1a-2b");
        bait(&real);
        assert_eq!(find_crashed(&data), Some(real.clone()));
        discard(&data, &real);
        assert!(!real.exists());
    }

    /// After a restart another program can have the crashed app's process number.
    #[test]
    fn a_reused_process_number_does_not_hide_a_crash() {
        let data = tmp("reused");
        let dir = data.join("autosave").join("1a-2b");
        bait(&dir);
        let mut other = std::process::Command::new("cmd")
            .args(["/K", "echo off"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        std::fs::write(dir.join(LOCK), other.id().to_string()).unwrap();
        assert!(alive(other.id()) && !ours(other.id()));
        assert!(ours(std::process::id()));
        assert_eq!(find_crashed(&data), Some(dir));
        let _ = other.kill();
        let _ = other.wait();
    }

    #[test]
    fn junctions_never_lead_recovery_out_of_the_data_folder() {
        let base = tmp("junction");
        let (data, outside) = (base.join("data"), base.join("outside"));
        let victim = outside.join("fedcba9876543210");
        bait(&victim);
        std::fs::create_dir_all(data.join("autosave")).unwrap();
        // A junction as the `journal` root, and one as a sidecar folder.
        if !junction(&data.join("journal"), &outside)
            || !junction(&data.join("autosave").join("aa-bb"), &victim)
        {
            return eprintln!("SKIP: mklink /J unavailable");
        }
        assert_eq!(find_crashed(&data), None);
        discard(&data, &data.join("journal").join("fedcba9876543210"));
        discard(&data, &data.join("autosave").join("aa-bb"));
        assert!(victim.join(JOURNAL).exists(), "followed a junction");
        // A junction as the data folder itself.
        let alias = base.join("alias");
        if junction(&alias, &outside.join("..").join("data")) {
            bait(&data.join("autosave").join("cc-dd"));
            assert_eq!(find_crashed(&alias), None);
        }
    }
}
