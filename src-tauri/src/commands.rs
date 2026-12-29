//! Tauri commands per the UI contract (`ui/src/api/commands.ts`). Every path or value from the UI
//! is untrusted: paths are canonicalised, must exist and have an allowed extension; the only files
//! written are the chosen project/export paths and the app's own data and cache folders.

use crate::api::{self, ApiError, ApiResult, Imported, ProxyState, Snapshot, invalid};
use crate::engine::Engine;
use crate::export;
use crate::journal::{self, Journal};
use crate::library::{self, Decoders, Library, Proxy};
use editelier_core::{
    Command, Fix, Grade, Id, Library as GradeLibrary, MediaKind, Op, Project, ProjectInfo, Session,
    Settings, Tick,
};
use editelier_export::CancelToken;
use editelier_media::{Tools, cache, ffmpeg, needs_proxy, win};
use editelier_render::{BeforeAfter, Fonts, Gpu, Renderer};
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter, Manager, State};

pub struct Doc {
    pub id: u64,
    pub session: Session,
    pub path: Option<PathBuf>,
    pub dirty: bool,
    /// The project as last saved to (or read from) the user's file; for a new one, as it started.
    /// `None`: never (recovered after a crash).
    saved: Option<Arc<Project>>,
    /// Crash journal (D26); `None` if its folder couldn't be written (editing carries on).
    journal: Option<Journal>,
}

impl Doc {
    /// There are edits the user's own file doesn't have.
    fn unsaved(&self) -> bool {
        let p = self.session.project();
        self.saved
            .as_ref()
            .is_none_or(|s| !Arc::ptr_eq(s, p) && **s != **p)
    }

    /// Journal `op`, just applied; `before` is the history depth before it.
    fn log(&mut self, op: Op, before: (usize, usize)) {
        if let Some(j) = &mut self.journal
            && let Err(e) = j.record(&op, before, &self.session, self.path.as_deref())
        {
            eprintln!("journal: {e}");
        }
    }

    fn execute(&mut self, cmd: &Command) -> ApiResult<Option<Id>> {
        let before = self.session.depth();
        let id = self.session.execute(cmd)?;
        self.log(Op::Do { cmd: cmd.clone() }, before);
        Ok(id)
    }

    /// A fresh journal for the current path, replacing (and deleting) the old one.
    fn restart_journal(&mut self, data: &Path, dirty: bool) {
        if let Some(j) = self.journal.take() {
            j.close();
        }
        let dir = journal::dir_for(data, self.path.as_deref());
        self.journal = Journal::start(dir, &self.session, self.path.as_deref(), dirty)
            .map_err(|e| eprintln!("journal: {e}"))
            .ok();
    }
}

pub struct Dirs {
    pub cache: PathBuf,
    pub data: PathBuf,
    pub videos: Option<PathBuf>,
    pub documents: Option<PathBuf>,
}

/// Everything the commands share. One per app.
pub struct Core {
    pub doc: Mutex<Option<Doc>>,
    pub lib: Library,
    pub engine: Arc<Engine>,
    pub tools: Option<Tools>,
    pub dirs: Dirs,
    pub gpu: Option<Gpu>,
    /// Imported `.cube` LUTs (D28), `<data>/luts`.
    pub luts: crate::luts::LutStore,
    jobs: Mutex<HashMap<String, CancelToken>>,
    /// Look-strip renderer, built on first use.
    thumbs: Mutex<Option<Renderer>>,
    /// Bumped when the project is replaced: background work for the old one stops.
    generation: AtomicU64,
    counter: AtomicU64,
    /// The window's X was pressed and the "save your changes?" question is up.
    closing: AtomicBool,
}

/// Why closing has to ask first (`close-requested`).
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
pub struct CloseAsk {
    /// Edits that aren't in the user's project file.
    unsaved: bool,
    /// An export that would stop half-way.
    exporting: bool,
}

pub const PROJECT_EXT: &str = "editelier";
const PRESETS: [&str; 9] = [
    "youtube-1080",
    "youtube-4k",
    "tiktok",
    "instagram-reel",
    "instagram-45",
    "master",
    "youtube-av1",
    "master-av1",
    "broadcast",
];
const KEYMAPS: [&str; 3] = ["editelier", "premiere", "resolve"];

/// One speed-variant render at a time (two would write the same cache file).
static SPEEDS: Mutex<()> = Mutex::new(());

/// Renders the speed-changed audio `p` plays that isn't cached yet (blocking).
fn prepare_speeds(tools: &Tools, cache: &Path, lib: &Library, p: &Project) {
    let _one = SPEEDS.lock().unwrap_or_else(|e| e.into_inner());
    if let Err(e) = library::prepare_speeds(tools, cache, lib, p) {
        eprintln!("speed audio: {}", e.message);
    }
}

/// `\\?\C:\x` -> `C:\x` (canonicalize's verbatim form confuses Explorer and users).
pub fn plain(p: PathBuf) -> PathBuf {
    match p.to_str().and_then(|s| s.strip_prefix(r"\\?\")) {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => PathBuf::from(rest),
        _ => p,
    }
}

fn ext_is(p: &Path, want: &str) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case(want))
}

fn bad_path(raw: &str) -> bool {
    raw.is_empty() || raw.len() > 4096 || raw.contains('\0')
}

/// An existing directory, canonical.
fn existing_dir(p: &Path) -> ApiResult<PathBuf> {
    let d = std::fs::canonicalize(p).map_err(|_| invalid("That folder doesn't exist."))?;
    if !d.is_dir() {
        return Err(invalid("That is not a folder."));
    }
    Ok(plain(d))
}

/// A file name Windows accepts, no folders in it.
fn file_name_ok(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 255
        && !name.chars().any(|c| c < ' ' || r#"<>:"/\|?*"#.contains(c))
        && !name.ends_with(['.', ' '])
}

impl Core {
    pub fn new(dirs: Dirs, gpu: Option<Gpu>) -> Arc<Self> {
        let lib = Library::default();
        let engine = Engine::new(lib.clone());
        if let Some(i) = gpu
            .as_ref()
            .and_then(|g| editelier_render::Interop::new(g).ok())
        {
            let _ = engine.interop.set(i);
        }
        Arc::new(Core {
            doc: Mutex::new(None),
            engine,
            lib,
            tools: Tools::locate().map_err(|e| eprintln!("{e}")).ok(),
            luts: crate::luts::LutStore::new(dirs.data.join("luts")),
            dirs,
            gpu,
            jobs: Mutex::new(HashMap::new()),
            thumbs: Mutex::new(None),
            generation: AtomicU64::new(0),
            counter: AtomicU64::new(1),
            closing: AtomicBool::new(false),
        })
    }

    fn tools(&self) -> ApiResult<&Tools> {
        self.tools.as_ref().ok_or_else(|| {
            ApiError::new(
                "ffmpeg_missing",
                "The FFmpeg helper is missing from the Editelier folder. Reinstall Editelier.",
            )
        })
    }

    fn snap(&self, d: &Doc) -> Snapshot {
        let mut s = api::snapshot(&d.session, d.path.as_deref(), d.id, &self.lib);
        s.saved = !d.unsaved();
        s
    }

    fn with_doc<T>(&self, f: impl FnOnce(&mut Doc) -> ApiResult<T>) -> ApiResult<T> {
        let mut g = self.doc.lock().unwrap();
        let d = g
            .as_mut()
            .ok_or_else(|| ApiError::new("no_project", "No project is open."))?;
        f(d)
    }

    /// [`prepare_speeds`] for `p` on a background thread.
    fn speeds_later(&self, p: Arc<Project>) {
        let Some(tools) = self.tools.clone() else {
            return;
        };
        let (lib, cache) = (self.lib.clone(), self.dirs.cache.clone());
        std::thread::spawn(move || prepare_speeds(&tools, &cache, &lib, &p));
    }

    /// After an edit: playback sees the new project, autosave picks it up.
    fn changed(&self, d: &mut Doc) {
        d.dirty = true;
        library::sync_media_color(&self.lib, d.session.project());
        self.engine.set_project(d.session.project().clone());
    }

    pub(crate) fn replace_doc(&self, session: Session, path: Option<PathBuf>) -> Snapshot {
        self.install(session, path, false)
    }

    /// Make `session` the open project with a fresh journal; the old one closes cleanly.
    fn install(&self, session: Session, path: Option<PathBuf>, dirty: bool) -> Snapshot {
        // Stored LUTs are registered before the first frame renders; missing ones are reported
        // in the snapshot and render without.
        self.luts.ensure();
        self.generation.fetch_add(1, Ordering::Relaxed);
        let mut d = Doc {
            id: self.counter.fetch_add(1, Ordering::Relaxed),
            saved: (!dirty).then(|| session.project().clone()),
            session,
            path,
            dirty,
            journal: None,
        };
        self.close_journal();
        d.restart_journal(&self.dirs.data, dirty);
        library::sync_media_color(&self.lib, d.session.project());
        self.engine.set_project(d.session.project().clone());
        self.engine.seek(Tick::ZERO);
        let s = self.snap(&d);
        *self.doc.lock().unwrap() = Some(d);
        s
    }

    /// The window's X. `None`: close now. Otherwise the question to ask first; pressing X again
    /// while it is up closes anyway (a stuck page can't hold the app open), and
    /// [`quit`](Self::quit) then keeps the journal, so the edits come back at the next start.
    pub fn close_asks(&self) -> Option<CloseAsk> {
        let ask = CloseAsk {
            unsaved: self.doc.lock().unwrap().as_ref().is_some_and(Doc::unsaved),
            exporting: !self.jobs.lock().unwrap().is_empty(),
        };
        let again = self.closing.swap(true, Ordering::Relaxed);
        ((ask.unsaved || ask.exporting) && !again).then_some(ask)
    }

    /// The answer: `save` (then close), `discard` (close without the edits) or `cancel` (stay).
    /// `true` means the window may close now.
    pub fn close_answer(&self, answer: &str) -> ApiResult<bool> {
        let res = match answer {
            "save" => self.save(None).map(|_| true),
            "discard" => {
                if let Some(d) = self.doc.lock().unwrap().as_mut() {
                    d.saved = Some(d.session.project().clone());
                }
                Ok(true)
            }
            "cancel" => Ok(false),
            _ => Err(invalid("The answer is save, discard or cancel.")),
        };
        if !matches!(res, Ok(true)) {
            self.closing.store(false, Ordering::Relaxed);
        }
        res
    }

    /// App exit. Nothing unsaved: the journal goes. Edits nobody decided about (X pressed twice,
    /// Windows shutting down): it stays, and the next start brings them back.
    pub fn quit(&self) {
        // A running export removes its half-made file before the process ends.
        self.jobs.lock().unwrap().values().for_each(|c| c.cancel());
        for _ in 0..60 {
            if self.jobs.lock().unwrap().is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        if self.doc.lock().unwrap().as_ref().is_some_and(Doc::unsaved) {
            self.sync_journal();
        } else {
            self.close_journal();
        }
    }

    /// Clean close: the open project's journal goes, nothing to recover.
    pub fn close_journal(&self) {
        if let Some(j) = self
            .doc
            .lock()
            .unwrap()
            .as_mut()
            .and_then(|d| d.journal.take())
        {
            j.close();
        }
    }

    /// Flush the journal to disk (tick loop, at most 1 s after an edit).
    fn sync_journal(&self) {
        if let Some(Err(e)) = self
            .doc
            .lock()
            .unwrap()
            .as_mut()
            .and_then(|d| d.journal.as_mut())
            .map(Journal::sync)
        {
            eprintln!("journal: {e}");
        }
    }

    /// After an unclean shutdown: reopen the newest crashed project from its journal, marked
    /// unsaved. Returns the snapshot and when its last change was written.
    pub fn recover(self: &Arc<Self>, app: Option<&AppHandle>) -> Option<(Snapshot, String)> {
        let dir = journal::find_crashed(&self.dirs.data)?;
        let Some(r) = journal::recover(&dir) else {
            journal::discard(&self.dirs.data, &dir);
            return None;
        };
        let ids = self.load_library(r.session.project()).unwrap_or_default();
        let snap = self.install(r.session, r.path, true);
        // A titled project reuses its folder (its lock is ours now, so this leaves it alone);
        // an untitled one got a new folder and the old one goes.
        journal::discard(&self.dirs.data, &dir);
        self.background(app.cloned(), ids);
        Some((snap, iso(r.at)))
    }

    pub fn run_command(&self, name: &str, args: &Value) -> ApiResult<Snapshot> {
        self.with_doc(|d| {
            match name {
                "history.undo" => {
                    let before = d.session.depth();
                    d.session
                        .undo()
                        .ok_or_else(|| ApiError::new("nothing_to_undo", "Nothing to undo."))?;
                    d.log(Op::Undo, before);
                }
                "history.redo" => {
                    let before = d.session.depth();
                    d.session
                        .redo()
                        .ok_or_else(|| ApiError::new("nothing_to_redo", "Nothing to redo."))?;
                    d.log(Op::Redo, before);
                }
                _ => {
                    for c in api::translate(d.session.project(), name, args)? {
                        d.execute(&c)?;
                    }
                }
            }
            self.changed(d);
            if matches!(name, "speed.set" | "history.undo" | "history.redo") {
                self.speeds_later(d.session.project().clone());
            }
            Ok(self.snap(d))
        })
    }

    pub fn project_new(
        &self,
        name: &str,
        aspect: &str,
        preset: &str,
        keymap: &str,
    ) -> ApiResult<Snapshot> {
        let (width, height) =
            api::aspect_size(aspect).ok_or_else(|| invalid("Unknown canvas shape."))?;
        let name = name.trim();
        let mut p = Project::new(Settings {
            width,
            height,
            fps: editelier_core::FrameRate::FPS_29_97,
            ..Settings::default()
        });
        p.info = ProjectInfo {
            name: if name.is_empty() {
                "Untitled project".into()
            } else {
                name.chars().take(120).collect()
            },
            aspect: aspect.into(),
            export_preset: if PRESETS.contains(&preset) {
                preset
            } else {
                "master"
            }
            .into(),
            keymap: if KEYMAPS.contains(&keymap) {
                keymap
            } else {
                "editelier"
            }
            .into(),
        };
        self.lib.write().unwrap().clear();
        Ok(self.replace_doc(Session::new(p), None))
    }

    /// Probe + index + thumbnail now; audio and proxies in the background.
    pub fn import(
        self: &Arc<Self>,
        app: Option<&AppHandle>,
        paths: &[String],
    ) -> ApiResult<Imported> {
        if paths.is_empty() || paths.len() > 500 {
            return Err(invalid("Pick between 1 and 500 files to import."));
        }
        let tools = self.tools()?.clone();
        let mut loaded = Vec::new();
        // One file that can't be opened (a text file in a dropped folder's worth of clips) never
        // costs the others, and is named to the user.
        let mut failed: Vec<ApiError> = Vec::new();
        for (i, raw) in paths.iter().enumerate() {
            let name = Path::new(raw)
                .file_name()
                .map_or_else(|| raw.clone(), |n| n.to_string_lossy().into_owned());
            match library::check_media_path(raw)
                .and_then(|p| library::load(&tools, &self.dirs.cache, &plain(p)))
            {
                Ok(e) => loaded.push(e),
                Err(mut e) => {
                    if paths.len() > 1 && !e.message.contains(&name) {
                        e.message = format!("{name}: {}", e.message);
                    }
                    failed.push(e);
                }
            }
            if let Some(app) = app {
                let _ = app.emit(
                    "import-progress",
                    serde_json::json!({"done": i + 1, "total": paths.len(), "name": name}),
                );
            }
        }
        if loaded.is_empty() {
            return Err(failed
                .into_iter()
                .next_back()
                .unwrap_or_else(|| invalid("Nothing to import.")));
        }
        let (snap, ids) = self.with_doc(|d| {
            let mut ids = Vec::new();
            for e in loaded {
                let meta = library::meta_of(&e.probe, e.index.as_ref());
                let log = library::looks_apple_log(&e.probe);
                let id = d
                    .execute(&Command::AddMedia {
                        path: e.path.display().to_string(),
                        meta,
                    })?
                    .ok_or_else(|| invalid("no media id"))?;
                if log {
                    d.execute(&Command::SetAppleLog {
                        media: id,
                        on: true,
                    })?;
                }
                self.lib.write().unwrap().insert(id, Arc::new(e));
                ids.push(id);
            }
            self.changed(d);
            Ok((self.snap(d), ids))
        })?;
        self.background(app.cloned(), ids);
        Ok(Imported {
            snapshot: snap,
            failed: failed.into_iter().map(|e| e.message).collect(),
        })
    }

    /// Audio decode (+ waveform) and proxies for `ids`, one at a time, on a worker thread.
    fn background(self: &Arc<Self>, app: Option<AppHandle>, ids: Vec<Id>) {
        let me = self.clone();
        let generation = self.generation.load(Ordering::Relaxed);
        std::thread::spawn(move || {
            let Ok(tools) = me.tools().cloned() else {
                return;
            };
            let alive = || me.generation.load(Ordering::Relaxed) == generation;
            let emit = |id: Id, p: &Proxy| {
                if let Some(app) = &app {
                    let _ = app.emit(
                        "proxy-progress",
                        serde_json::json!({"media_id": id.to_string(), "proxy": ProxyState::from(p)}),
                    );
                }
            };
            for id in ids {
                let Some(e) = me.lib.read().unwrap().get(&id).cloned() else {
                    continue;
                };
                if !alive() {
                    return;
                }
                if !e.probe.audio.is_empty() {
                    match library::load_audio(&tools, &me.dirs.cache, &e) {
                        Ok(a) => {
                            library::update(&me.lib, id, |x| x.audio = Some(a));
                            if let Ok(p) = me.with_doc(|d| Ok(d.session.project().clone())) {
                                me.speeds_later(p);
                            }
                        }
                        Err(err) => eprintln!("audio {}: {}", e.path.display(), err.message),
                    }
                }
                let (Some(v), Some(ix)) = (e.probe.video.first(), e.index.as_ref()) else {
                    continue;
                };
                if !needs_proxy(v, ix) {
                    continue;
                }
                library::update(&me.lib, id, |x| x.proxy = Proxy::Building(0.0));
                emit(id, &Proxy::Building(0.0));
                let device = win::create_device().ok();
                let mut last = 0.0;
                let res = win::make_proxy(
                    &e.path,
                    v,
                    e.probe.duration_us.unwrap_or(1),
                    &me.dirs.cache,
                    device.as_ref(),
                    &mut |f| {
                        if f - last >= 0.05 {
                            last = f;
                            library::update(&me.lib, id, |x| x.proxy = Proxy::Building(f));
                            emit(id, &Proxy::Building(f));
                        }
                        alive()
                    },
                );
                let proxy = res.and_then(|path| {
                    let probe = editelier_media::probe(&tools, &path)?;
                    let pv = probe.video.first().cloned().ok_or_else(|| {
                        editelier_media::Error::Codec("proxy has no video".into())
                    })?;
                    let index = ffmpeg::index(&tools, &path, &pv, &me.dirs.cache)?;
                    Ok(Proxy::Ready {
                        path,
                        video: Box::new(pv),
                        index,
                    })
                });
                let proxy = match proxy {
                    Ok(p) => p,
                    Err(editelier_media::Error::Cancelled) => Proxy::None,
                    Err(err) => Proxy::Failed(err.to_string()),
                };
                library::update(&me.lib, id, |x| x.proxy = proxy.clone());
                emit(id, &proxy);
                me.engine.invalidate();
            }
        });
    }

    pub fn open(self: &Arc<Self>, app: Option<&AppHandle>, raw: &str) -> ApiResult<Snapshot> {
        if bad_path(raw) {
            return Err(invalid("That is not a file path."));
        }
        let path = std::fs::canonicalize(raw)
            .map(plain)
            .map_err(|_| ApiError::new("not_found", "That project file was moved or deleted."))?;
        let meta = std::fs::metadata(&path)?;
        if !ext_is(&path, PROJECT_EXT) || !meta.is_file() || meta.len() > 64 << 20 {
            return Err(invalid("That isn't an Editelier project file."));
        }
        let text = std::fs::read_to_string(&path)?;
        let p = editelier_core::from_json(&text)?;
        let ids = self.load_library(&p)?;
        let snap = self.replace_doc(Session::new(p), Some(path.clone()));
        self.add_recent(&path);
        self.background(app.cloned(), ids);
        Ok(snap)
    }

    /// Probe + index `p`'s media into the library (replacing it); returns the ids loaded.
    fn load_library(&self, p: &Project) -> ApiResult<Vec<Id>> {
        let tools = self.tools()?.clone();
        let mut entries = HashMap::new();
        for m in p.media.iter() {
            // Missing or unreadable media stays in the project; it just shows nothing.
            // Local disk only (never a share): see `check_project_media_path`.
            if let Ok(e) = library::check_project_media_path(&m.path)
                .and_then(|path| library::load(&tools, &self.dirs.cache, &plain(path)))
            {
                entries.insert(m.id, Arc::new(e));
            }
        }
        let ids: Vec<Id> = entries.keys().copied().collect();
        *self.lib.write().unwrap() = entries;
        Ok(ids)
    }

    pub fn save(&self, raw: Option<&str>) -> ApiResult<Snapshot> {
        let chosen = match raw {
            Some(r) => {
                if bad_path(r) {
                    return Err(invalid("That is not a file path."));
                }
                let p = Path::new(r);
                let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
                if !ext_is(p, PROJECT_EXT) || !file_name_ok(name) {
                    return Err(invalid("Project files end in .editelier."));
                }
                let parent = p.parent().ok_or_else(|| invalid("Pick a folder."))?;
                Some(existing_dir(parent)?.join(name))
            }
            None => None,
        };
        let (snap, path) = self.with_doc(|d| {
            let path = match chosen.or_else(|| d.path.clone()) {
                Some(p) => p,
                None => {
                    let docs = self
                        .dirs
                        .documents
                        .clone()
                        .ok_or_else(|| invalid("No Documents folder to save into."))?
                        .join("Editelier");
                    std::fs::create_dir_all(&docs)?;
                    let base: String = d
                        .session
                        .project()
                        .info
                        .name
                        .chars()
                        .filter(|c| file_name_ok(&c.to_string()))
                        .collect();
                    let base = if base.trim().is_empty() {
                        "Untitled".into()
                    } else {
                        base
                    };
                    unique(&docs, base.trim(), PROJECT_EXT)
                }
            };
            cache::write_atomic(
                &path,
                editelier_core::to_json(d.session.project()).as_bytes(),
            )?;
            d.path = Some(path.clone());
            d.dirty = false;
            d.saved = Some(d.session.project().clone());
            // Saved: the journal restarts clean (and moves to the new path's folder).
            d.restart_journal(&self.dirs.data, false);
            Ok((self.snap(d), path))
        })?;
        self.add_recent(&path);
        Ok(snap)
    }

    fn recent_file(&self) -> PathBuf {
        self.dirs.data.join("recent.json")
    }

    pub fn recent(&self) -> Vec<Recent> {
        let list: Vec<Recent> = std::fs::read(self.recent_file())
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        list.into_iter()
            .filter(|r| Path::new(&r.path).is_file())
            .collect()
    }

    fn add_recent(&self, path: &Path) {
        let name = std::fs::read_to_string(path)
            .ok()
            .and_then(|t| editelier_core::from_json(&t).ok())
            .map_or_else(|| "Untitled project".into(), |p| p.info.name.clone());
        let entry = Recent {
            name,
            path: path.display().to_string(),
            modified: iso_now(),
        };
        let mut list = self.recent();
        list.retain(|r| r.path != entry.path);
        list.insert(0, entry);
        list.truncate(10);
        if let Ok(json) = serde_json::to_vec_pretty(&list) {
            let _ = cache::write_atomic(&self.recent_file(), &json);
        }
    }

    /// Autosave when there are edits: a journal checkpoint in the app's sidecar folder
    /// (compaction), never over the user's file.
    pub fn autosave(&self) -> Option<String> {
        let mut g = self.doc.lock().unwrap();
        let d = g.as_mut().filter(|d| d.dirty)?;
        let path = d.path.clone();
        d.journal
            .as_mut()?
            .checkpoint(&d.session, path.as_deref(), true)
            .map_err(|e| eprintln!("autosave: {e}"))
            .ok()?;
        d.dirty = false;
        Some(iso_now())
    }

    /// Validates an export destination: `.mp4`, an existing folder (or one under the user's
    /// Videos folder, created), never overwriting.
    pub fn export_path(&self, raw: &str) -> ApiResult<PathBuf> {
        self.out_path(raw, &["mp4"], "Exports are .mp4 files with a plain name.")
    }

    /// [`export_path`](Self::export_path) for any of `exts` (the file keeps its extension).
    fn out_path(&self, raw: &str, exts: &[&str], why: &str) -> ApiResult<PathBuf> {
        if bad_path(raw) {
            return Err(invalid("That is not a file path."));
        }
        let p = Path::new(raw);
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let ext = exts
            .iter()
            .find(|e| ext_is(p, e))
            .filter(|_| file_name_ok(name))
            .ok_or_else(|| invalid(why))?;
        let parent = p.parent().unwrap_or(Path::new(""));
        let dir = if parent.is_absolute() {
            existing_dir(parent)?
        } else {
            // "Videos\..." from the UI's default folder: only below the user's Videos folder.
            let mut parts = parent.components();
            let videos = self
                .dirs
                .videos
                .clone()
                .ok_or_else(|| invalid("Pick a folder."))?;
            match parts.next() {
                Some(Component::Normal(first)) if first.eq_ignore_ascii_case("Videos") => {}
                _ => return Err(invalid("Pick a folder to export into.")),
            }
            let rest: PathBuf = parts
                .map(|c| match c {
                    Component::Normal(s) => Ok(s),
                    _ => Err(invalid("Pick a folder to export into.")),
                })
                .collect::<ApiResult<_>>()?;
            let d = videos.join(rest);
            std::fs::create_dir_all(&d)?;
            existing_dir(&d)?
        };
        let stem = Path::new(name)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Export");
        Ok(unique(&dir, stem, ext))
    }

    /// Still export (D27): the timeline frame at `at` (default: the playhead) at the project's
    /// canvas size, or with `clip` that clip's own picture (crop, straighten, pan/zoom and grade
    /// applied) at its framed resolution, up to the decode limit. Writes `.jpg` (quality 1..=100,
    /// default 92) or `.png`: upright sRGB with an embedded sRGB profile. Never overwrites;
    /// returns the path written.
    pub fn export_still(
        &self,
        raw: &str,
        at: Option<f64>,
        clip: Option<&str>,
        quality: Option<u32>,
    ) -> ApiResult<PathBuf> {
        let quality = jpeg_quality(quality)?;
        if at.is_some_and(|a| !a.is_finite()) {
            return Err(invalid("That is not a time."));
        }
        let path = self.out_path(raw, STILL_EXTS, STILL_WHY)?;
        let id = clip.map(clip_id).transpose()?;
        let p = self.engine.project();
        let (rgba, size) = self.render_still(&p, at, id, false)?;
        let bytes = editelier_media::still::encode(&rgba, size, still_format(&path, quality))?;
        cache::write_new(&path, &bytes)?;
        Ok(path)
    }

    /// Renders the timeline frame at `at` (default: the playhead) at the canvas size, or with
    /// `clip` that clip's picture at its framed resolution (`unframed`: crop, straighten and
    /// pan/zoom off, for the crop editor), as upright sRGB RGBA8. A clip's time is clamped into
    /// the clip (so a negative `at` means its first frame).
    fn render_still(
        &self,
        p: &Project,
        at: Option<f64>,
        clip: Option<Id>,
        unframed: bool,
    ) -> ApiResult<(Vec<u8>, (u32, u32))> {
        let gpu = self
            .gpu
            .clone()
            .ok_or_else(|| ApiError::new("no_gpu", "Exports need a DirectX 12 graphics card."))?;
        let tools = self.tools()?.clone();
        let fps = p.settings.fps;
        let gone = || ApiError::new("not_found", "That clip is gone.");
        let mut t = at.map_or_else(|| self.engine.position().0, |a| Tick(a as i64));
        if let Some(id) = clip {
            let c = p.clip(id).ok_or_else(gone)?;
            let start = p
                .start_of(id)
                .or_else(|| {
                    let (ti, ii) = p.find_item(id)?;
                    p.resolve(p.timeline.tracks[ti].items[ii].at)
                })
                .ok_or_else(gone)?;
            let last = start + c.len(fps) - fps.frame_duration();
            t = t.clamp(start, last.max(start));
        }
        let t = fps.snap(t.max(Tick::ZERO));
        let copy;
        let p = match clip {
            Some(id) if unframed => {
                let mut q = p.clone();
                Command::SetFraming {
                    id,
                    framing: Default::default(),
                    drag: None,
                }
                .apply(&mut q)
                .map_err(|_| gone())?;
                copy = q;
                &copy
            }
            _ => p,
        };
        let layers = p.layers_at(t);
        let lib = self.lib.read().unwrap().clone();
        let mut dec = Decoders::new(tools, None);
        let pics: Vec<_> =
            crate::engine::decode_pics(&mut dec, &layers, |m| lib.get(&m).cloned(), false)
                .into_iter()
                .collect::<ApiResult<_>>()?;
        let mut c = crate::engine::Composer::new(Renderer::new(&gpu, Fonts::bundled()));
        let size = match clip {
            None => {
                let size = (p.settings.width, p.settings.height);
                c.draw(p, t, &pics, size, 1.0).map_err(render_err)?;
                size
            }
            Some(id) => c
                .draw_clip(p, t, id, &pics)
                .map_err(render_err)?
                .ok_or_else(|| ApiError::new("media_offline", "That clip's media is offline."))?,
        };
        Ok((c.renderer.read_rgba8().map_err(render_err)?, size))
    }

    /// Carousel export (D27, PLAN M4): numbered 4:5 slides at 1080x1350 next to `raw`
    /// (`<name>-01.jpg`, ...; the path rules of [`export_still`](Self::export_still), and no
    /// slide is ever overwritten). `mode` `"stills"`: one slide per photo on the main track, in
    /// order (`slides` and `clip` absent). `"panorama"`: clip `clip`'s framed picture split into
    /// `slides` (2..=20) seamless slides. Returns the paths written.
    pub fn export_carousel(
        &self,
        raw: &str,
        mode: &str,
        slides: Option<u32>,
        clip: Option<&str>,
        quality: Option<u32>,
    ) -> ApiResult<Vec<PathBuf>> {
        use editelier_media::carousel::{self, MAX_SLIDES, SLIDE};
        let quality = jpeg_quality(quality)?;
        let base = self.out_path(raw, STILL_EXTS, STILL_WHY)?;
        let p = self.engine.project();
        let first = Some(-1.0);
        let pictures: Vec<Vec<u8>> = match (mode, slides, clip) {
            ("stills", None, None) => {
                let ids: Vec<Id> = p
                    .timeline
                    .main
                    .iter()
                    .filter(|c| {
                        p.media
                            .iter()
                            .any(|m| m.id == c.media && m.meta.kind == MediaKind::Image)
                    })
                    .map(|c| c.id)
                    .collect();
                if ids.is_empty() {
                    return Err(invalid("Put some photos on the timeline first."));
                }
                if ids.len() > MAX_SLIDES as usize {
                    return Err(invalid("A carousel takes at most 20 photos."));
                }
                ids.into_iter()
                    .map(|id| {
                        let (rgba, size) = self.render_still(&p, first, Some(id), false)?;
                        Ok(carousel::photo_slide(&rgba, size)?)
                    })
                    .collect::<ApiResult<_>>()?
            }
            ("panorama", Some(n), Some(c)) if (2..=MAX_SLIDES).contains(&n) => {
                let (rgba, size) = self.render_still(&p, first, Some(clip_id(c)?), false)?;
                carousel::panorama(&rgba, size, n)?
            }
            ("panorama", ..) => {
                return Err(invalid("A panorama needs a photo and 2 to 20 slides."));
            }
            _ => {
                return Err(invalid(
                    "A carousel is made from the timeline's photos or from one panorama.",
                ));
            }
        };
        let format = still_format(&base, quality);
        let dir = base.parent().unwrap_or(Path::new(""));
        let ext = base.extension().and_then(|e| e.to_str()).unwrap_or("jpg");
        // The name as typed (out_path validated it), not its "(2)" variant: only the slides
        // must be free.
        let stem = Path::new(raw)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Carousel");
        // The first free numbered set: "<stem>-01", else "<stem> (2)-01", ...
        let paths = (1..=999)
            .map(|k| {
                let stem = if k == 1 {
                    stem.to_string()
                } else {
                    format!("{stem} ({k})")
                };
                (1..=pictures.len())
                    .map(|i| dir.join(format!("{stem}-{i:02}.{ext}")))
                    .collect::<Vec<_>>()
            })
            .find(|set| set.iter().all(|f| !f.exists()))
            .ok_or_else(|| {
                invalid("That folder is full of carousels with this name; pick another name.")
            })?;
        // All slides or none: a failure part-way removes the slides already written.
        for (i, (rgba, path)) in pictures.iter().zip(&paths).enumerate() {
            let r = editelier_media::still::encode(rgba, SLIDE, format)
                .and_then(|bytes| cache::write_new(path, &bytes));
            if let Err(e) = r {
                for done in &paths[..i] {
                    let _ = std::fs::remove_file(done);
                }
                return Err(e.into());
            }
        }
        Ok(paths)
    }

    /// The crop editor's picture: clip `clip`'s graded frame at `at` without its crop, straighten
    /// or pan/zoom, scaled to fit 1280x1280, as a PNG data URL with the upright source size.
    pub fn framing_source(&self, clip: &str, at: Option<f64>) -> ApiResult<FramingSource> {
        if at.is_some_and(|a| !a.is_finite()) {
            return Err(invalid("That is not a time."));
        }
        let id = clip_id(clip)?;
        let p = self.engine.project();
        let (rgba, (w, h)) = self.render_still(&p, at, Some(id), true)?;
        let s = (1280.0 / f64::from(w.max(h))).min(1.0);
        let px = |v: u32| ((f64::from(v) * s).round() as u32).max(1);
        let fit = (px(w), px(h));
        let small = editelier_media::carousel::scale(rgba, (w, h), fit)?;
        Ok(FramingSource {
            url: png_data_url(fit, &small)?,
            width: w,
            height: h,
        })
    }

    pub fn export_start(
        self: &Arc<Self>,
        app: Option<AppHandle>,
        preset: &str,
        raw_path: &str,
        range: Option<(f64, f64)>,
    ) -> ApiResult<String> {
        let path = self.export_path(raw_path)?;
        let gpu = self.gpu.clone().ok_or_else(|| {
            ApiError::new("no_gpu", "Exporting needs a DirectX 12 graphics card.")
        })?;
        let tools = self.tools()?.clone();
        let project = self.with_doc(|d| Ok(d.session.project().clone()))?;
        if project.timeline.main.is_empty() && project.titles().is_empty() {
            return Err(ApiError::new(
                "empty_timeline",
                "Add a clip to the timeline before exporting.",
            ));
        }
        let preset = export::preset_for(preset, &project)?;
        let end = project.duration();
        let fps = project.settings.fps;
        let (a, b) = range.unwrap_or((0.0, f64::MAX));
        let clamp = |v: f64| Tick(v.clamp(0.0, end.0 as f64) as i64);
        let (start, stop) = (fps.snap(clamp(a)), fps.snap_nearest(clamp(b)));
        if stop <= start {
            return Err(invalid("The export range is empty."));
        }
        let job_id = format!("job{}", self.counter.fetch_add(1, Ordering::Relaxed));
        let cancel = CancelToken::default();
        self.jobs
            .lock()
            .unwrap()
            .insert(job_id.clone(), cancel.clone());
        let mut job = export::Job {
            media: HashMap::new(),
            project,
            preset,
            path: path.clone(),
            range: (start, stop),
            cancel,
        };
        let (me, id) = (self.clone(), job_id.clone());
        std::thread::spawn(move || {
            // Speed-changed sound is rendered before the mix reads it (preview = export).
            prepare_speeds(&tools, &me.dirs.cache, &me.lib, &job.project);
            job.media = me.lib.read().unwrap().clone();
            let mut pct = -1i32;
            let res = export::run(job, tools, &gpu, |f| {
                let now = (f * 100.0) as i32;
                if now != pct {
                    pct = now;
                    if let Some(app) = &app {
                        let _ = app.emit(
                            "export-progress",
                            serde_json::json!({"job": id, "progress": now}),
                        );
                    }
                }
            });
            me.jobs.lock().unwrap().remove(&id);
            if let Some(app) = &app {
                let _ = match res {
                    Ok(done) => {
                        eprintln!(
                            "export: {} frames in {:.1} s with {}",
                            done.frames, done.seconds, done.encoder
                        );
                        app.emit(
                            "export-done",
                            serde_json::json!({"job": id, "path": path.display().to_string()}),
                        )
                    }
                    Err(e) => app.emit("export-failed", serde_json::json!({"job": id, "error": e})),
                };
            }
        });
        Ok(job_id)
    }

    pub fn export_cancel(&self, job: &str) {
        if let Some(c) = self.jobs.lock().unwrap().get(job) {
            c.cancel();
        }
    }

    /// Main-track clip `clip`'s frame at timeline time `at` (default: the playhead, kept inside
    /// the clip), uploaded to the look-strip renderer with the clip's grade set; runs `f` on it.
    fn with_clip_frame<T>(
        &self,
        clip: &str,
        at: Option<f64>,
        f: impl FnOnce(&mut Renderer, &Grade) -> ApiResult<T>,
    ) -> ApiResult<T> {
        let gone = || ApiError::new("not_found", "That clip is gone.");
        let id: Id = clip.parse().map_err(|_| gone())?;
        if at.is_some_and(|a| !a.is_finite()) {
            return Err(invalid("That is not a time."));
        }
        let gpu = self
            .gpu
            .clone()
            .ok_or_else(|| ApiError::new("no_gpu", "Looks need a DirectX 12 graphics card."))?;
        let tools = self.tools()?.clone();
        let p = self.engine.project();
        let (start, c) = p.main_clips().find(|(_, c)| c.id == id).ok_or_else(gone)?;
        let last = start + c.len(p.settings.fps) - p.settings.fps.frame_duration();
        let want = at.map_or_else(|| self.engine.position().0, |a| Tick(a as i64));
        let t = p.settings.fps.snap(want.clamp(start, last.max(start)));
        let layers = p.layers_at(t);
        let (media, st) = layers
            .iter()
            .find_map(|l| match l {
                editelier_core::Layer::Video {
                    media, source_time, ..
                } => Some((*media, *source_time)),
                _ => None,
            })
            .ok_or_else(gone)?;
        let e = self
            .lib
            .read()
            .unwrap()
            .get(&media)
            .cloned()
            .ok_or_else(|| ApiError::new("media_offline", "That clip's media is offline."))?;
        // ponytail: a fresh decoder per call (MF decoders aren't Send); keep one on a worker
        // thread if the strip refresh gets slow.
        let frame = Decoders::new(tools, None).decode(&e, st, true)?;
        let mut cached = self.thumbs.lock().unwrap();
        let r = cached.get_or_insert_with(|| Renderer::new(&gpu, Fonts::bundled()));
        let base = p.grade_of(id).cloned().unwrap_or_default();
        r.set_grade(
            &base.resolve(GradeLibrary::builtin()),
            p.settings.fps.frame_at(t).max(0) as u64,
        );
        r.upload(&frame.source()).map_err(render_err)?;
        f(r, &base)
    }

    /// The clip's frame (see `with_clip_frame`) under each built-in look at the clip's strength,
    /// fix and skin protect, then with no look (the None tile): 13 PNG data URLs of [`THUMB`]
    /// size, strip order then None.
    pub fn grade_thumbnails(&self, clip: &str, at: Option<f64>) -> ApiResult<Vec<String>> {
        self.with_clip_frame(clip, at, |r, base| {
            let lib = GradeLibrary::builtin();
            let grades: Vec<_> = lib
                .looks()
                .iter()
                .map(|l| Some(l.id.clone()))
                .chain([None])
                .map(|look| {
                    Grade {
                        look,
                        film: None,
                        ..base.clone()
                    }
                    .resolve(lib)
                })
                .collect();
            r.render_thumbnails(&grades, THUMB)
                .map_err(render_err)?
                .iter()
                .map(|rgba| png_data_url(THUMB, rgba))
                .collect()
        })
    }

    /// Auto Fix (R06 §4.2) of main-track clip `clip`'s frame at `at` (default: the playhead).
    /// Only computes; the UI stores it with `grade.set` parts `fix` (one undo step).
    pub fn grade_auto_fix(&self, clip: &str, at: Option<f64>) -> ApiResult<Fix> {
        self.with_clip_frame(clip, at, |r, _| r.auto_fix().map_err(render_err))
    }

    /// Preview-only skin-protect overlay ("show protected area").
    pub fn show_skin_mask(&self, on: bool) {
        self.engine.skin_view.store(on, Ordering::Relaxed);
    }

    /// Viewer scope overlay (D28): `off` or one of [`crate::preview::SCOPE_NAMES`].
    pub fn show_scope(&self, kind: &str) -> ApiResult<()> {
        let code = crate::preview::scope_code(kind).ok_or_else(|| {
            invalid("Scopes are off, waveform, parade, histogram or vectorscope.")
        })?;
        self.engine.scope.store(code, Ordering::Relaxed);
        Ok(())
    }

    /// Viewer before/after (D24): `off`, `full` (hold the backslash key) or `split` at `x`
    /// (0..=1 of the width, default the middle).
    pub fn before_after(&self, mode: &str, x: Option<f64>) -> ApiResult<()> {
        let b = match (mode, x) {
            ("off", None) => BeforeAfter::Off,
            ("full", None) => BeforeAfter::Full,
            ("split", x) => {
                let x = x.unwrap_or(0.5);
                if !(0.0..=1.0).contains(&x) {
                    return Err(invalid("The split must be between 0 and 1."));
                }
                BeforeAfter::SplitAt(x as f32)
            }
            _ => return Err(invalid("Before/after is off, full or split.")),
        };
        *self.engine.bypass.lock().unwrap() = b;
        Ok(())
    }
}

/// Look thumbnail size (D24 strip).
pub const THUMB: (u32, u32) = (192, 108);

fn render_err(e: editelier_render::RenderError) -> ApiError {
    ApiError::new("render", e.to_string())
}

fn png_data_url((w, h): (u32, u32), rgba: &[u8]) -> ApiResult<String> {
    use base64::Engine as _;
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()
        .and_then(|mut wr| wr.write_image_data(rgba))
        .map_err(|e| ApiError::new("render", e.to_string()))?;
    Ok(format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(out)
    ))
}

/// A built-in look for the UI strip.
#[derive(Serialize)]
pub struct LookInfo {
    id: String,
    name: String,
    blurb: String,
    /// The look's skin-protect floor, if it has one.
    skin_protect_min: Option<f32>,
}

pub fn looks() -> Vec<LookInfo> {
    GradeLibrary::builtin()
        .looks()
        .iter()
        .map(|l| LookInfo {
            id: l.id.clone(),
            name: l.name.clone(),
            blurb: l.blurb.clone(),
            skin_protect_min: l.skin_protect_min,
        })
        .collect()
}

/// `dir/stem.ext`, or `dir/stem (2).ext` and so on when taken.
const STILL_EXTS: &[&str] = &["jpg", "jpeg", "png"];
const STILL_WHY: &str = "Stills are .jpg or .png files with a plain name.";

/// JPEG quality 1..=100, default 92.
fn jpeg_quality(q: Option<u32>) -> ApiResult<u8> {
    match q {
        Some(q) if !(1..=100).contains(&q) => Err(invalid("JPEG quality is 1 to 100.")),
        q => Ok(q.map_or(92, |q| q as u8)),
    }
}

fn still_format(path: &Path, quality: u8) -> editelier_media::still::Encode {
    use editelier_media::still::Encode;
    if ext_is(path, "png") {
        Encode::Png
    } else {
        Encode::Jpeg(quality)
    }
}

fn clip_id(raw: &str) -> ApiResult<Id> {
    raw.parse()
        .map_err(|_| ApiError::new("not_found", "That clip is gone."))
}

/// The crop editor's picture ([`Core::framing_source`]).
#[derive(Serialize)]
pub struct FramingSource {
    url: String,
    /// Upright source size in pixels (the crop's parent).
    width: u32,
    height: u32,
}

fn unique(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    let mut p = dir.join(format!("{stem}.{ext}"));
    let mut n = 2;
    while p.exists() {
        p = dir.join(format!("{stem} ({n}).{ext}"));
        n += 1;
    }
    p
}

impl From<std::io::Error> for ApiError {
    fn from(e: std::io::Error) -> Self {
        if e.raw_os_error() == Some(112) {
            return ApiError::new("disk_full", "The disk is full.");
        }
        ApiError::new("io_error", e.to_string())
    }
}

#[derive(Serialize, serde::Deserialize, Clone)]
pub struct Recent {
    name: String,
    path: String,
    modified: String,
}

fn iso_now() -> String {
    iso(std::time::SystemTime::now())
}

/// UTC as ISO 8601 (no date crate: days-from-civil inverse).
fn iso(t: std::time::SystemTime) -> String {
    let secs = t
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + (m <= 2) as i64;
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem / 60 % 60,
        rem % 60
    )
}

// ---- Tauri command wrappers ----

type Res<T> = Result<T, ApiError>;

fn core(state: &State<'_, crate::AppState>) -> Arc<Core> {
    state.core.clone()
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Res<T> + Send + 'static) -> Res<T> {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| ApiError::new("internal", e.to_string()))?
}

#[tauri::command]
pub async fn run_command(
    state: State<'_, crate::AppState>,
    name: String,
    args: Value,
) -> Res<Snapshot> {
    let c = core(&state);
    blocking(move || c.run_command(&name, &args)).await
}

#[tauri::command]
pub async fn project_new(
    state: State<'_, crate::AppState>,
    name: String,
    aspect: String,
    export_preset: String,
    keymap: String,
) -> Res<Snapshot> {
    core(&state).project_new(&name, &aspect, &export_preset, &keymap)
}

#[tauri::command]
pub async fn project_open(
    state: State<'_, crate::AppState>,
    app: AppHandle,
    path: String,
) -> Res<Snapshot> {
    let c = core(&state);
    blocking(move || c.open(Some(&app), &path)).await
}

#[tauri::command]
pub async fn project_save(
    state: State<'_, crate::AppState>,
    path: Option<String>,
) -> Res<Snapshot> {
    let c = core(&state);
    blocking(move || c.save(path.as_deref())).await
}

/// The answer to `close-requested`; closes the window unless it is `cancel` or saving failed.
#[tauri::command]
pub async fn close_answer(
    state: State<'_, crate::AppState>,
    app: AppHandle,
    answer: String,
) -> Res<()> {
    let c = core(&state);
    if blocking(move || c.close_answer(&answer)).await? {
        app.exit(0);
    }
    Ok(())
}

#[tauri::command]
pub async fn recent_projects(state: State<'_, crate::AppState>) -> Res<Vec<Recent>> {
    Ok(core(&state).recent())
}

#[derive(Serialize)]
pub struct Recovered {
    snapshot: Snapshot,
    /// ISO 8601 UTC of the last journalled change.
    at: String,
}

/// Called once by the UI at launch: the project recovered after a crash, if any.
#[tauri::command]
pub async fn project_recover(
    state: State<'_, crate::AppState>,
    app: AppHandle,
) -> Res<Option<Recovered>> {
    let c = core(&state);
    blocking(move || {
        Ok(c.recover(Some(&app))
            .map(|(snapshot, at)| Recovered { snapshot, at }))
    })
    .await
}

#[tauri::command]
pub async fn import_media(
    state: State<'_, crate::AppState>,
    app: AppHandle,
    paths: Vec<String>,
) -> Res<Imported> {
    let c = core(&state);
    blocking(move || c.import(Some(&app), &paths)).await
}

fn dialog(app: &AppHandle) -> tauri_plugin_dialog::FileDialogBuilder<tauri::Wry> {
    use tauri_plugin_dialog::DialogExt;
    let d = app.dialog().file();
    match app.get_webview_window("main") {
        Some(w) => d.set_parent(&w),
        None => d,
    }
}

#[tauri::command]
pub async fn dialog_open_media(app: AppHandle) -> Res<Option<Vec<String>>> {
    blocking(move || {
        let files = dialog(&app)
            .add_filter("Video, audio and photos", library::MEDIA_EXTS)
            .blocking_pick_files();
        Ok(files.map(|v| v.iter().map(|f| f.to_string()).collect()))
    })
    .await
}

#[tauri::command]
pub async fn dialog_open_lut(app: AppHandle) -> Res<Option<String>> {
    blocking(move || {
        let file = dialog(&app)
            .add_filter("LUT (.cube)", &["cube"])
            .blocking_pick_file();
        Ok(file.map(|f| f.to_string()))
    })
    .await
}

#[tauri::command]
pub async fn lut_import(
    state: State<'_, crate::AppState>,
    path: String,
) -> Res<crate::luts::LutInfo> {
    let c = core(&state);
    blocking(move || c.luts.import(&path)).await
}

#[tauri::command]
pub async fn lut_list(state: State<'_, crate::AppState>) -> Res<Vec<crate::luts::LutInfo>> {
    let c = core(&state);
    blocking(move || Ok(c.luts.list())).await
}

/// Removes a LUT from the store. Projects using it keep the reference and report it missing;
/// returns the open project's snapshot, if one is open.
#[tauri::command]
pub async fn lut_remove(state: State<'_, crate::AppState>, hash: String) -> Res<Option<Snapshot>> {
    let c = core(&state);
    blocking(move || {
        c.luts.remove(&hash)?;
        // The open project (if any) re-renders without it: cached frames re-upload.
        c.engine.invalidate();
        Ok(c.with_doc(|d| Ok(c.snap(d))).ok())
    })
    .await
}

/// "Save look…": the native save dialog (which confirms any replace), then the look file.
/// `grade` and `name` are untrusted; resolves false when the user cancels.
#[tauri::command]
pub async fn look_export(
    state: State<'_, crate::AppState>,
    app: AppHandle,
    grade: editelier_core::Grade,
    name: String,
) -> Res<bool> {
    let c = core(&state);
    blocking(move || {
        let path = match test_look_path() {
            Some(p) => p,
            None => {
                let Some(path) = dialog(&app)
                    .add_filter("Editelier look", &[editelier_core::LOOK_EXT])
                    .set_file_name(format!(
                        "{}.{}",
                        crate::lookfile::file_stem(&name),
                        editelier_core::LOOK_EXT
                    ))
                    .blocking_save_file()
                else {
                    return Ok(false);
                };
                path.into_path()
                    .map_err(|_| invalid("Pick a place on this PC's drives."))?
            }
        };
        crate::lookfile::export(&c.luts, grade, &path)?;
        Ok(true)
    })
    .await
}

/// "Load look…": the native open dialog, then the validated grade (null when cancelled).
#[tauri::command]
pub async fn look_import(
    state: State<'_, crate::AppState>,
    app: AppHandle,
) -> Res<Option<crate::lookfile::LoadedLook>> {
    let c = core(&state);
    blocking(move || {
        let path = match test_look_path() {
            Some(p) => p,
            None => {
                let Some(path) = dialog(&app)
                    .add_filter("Editelier look", &[editelier_core::LOOK_EXT])
                    .blocking_pick_file()
                else {
                    return Ok(None);
                };
                path.into_path()
                    .map_err(|_| invalid("Pick a place on this PC's drives."))?
            }
        };
        crate::lookfile::import(&c.luts, &path).map(Some)
    })
    .await
}

#[tauri::command]
pub async fn dialog_open_project(app: AppHandle) -> Res<Option<String>> {
    blocking(move || {
        let f = dialog(&app)
            .add_filter("Editelier project", &[PROJECT_EXT])
            .blocking_pick_file();
        Ok(f.map(|f| f.to_string()))
    })
    .await
}

#[tauri::command]
pub async fn dialog_pick_folder(app: AppHandle) -> Res<Option<String>> {
    if let Some(dir) = test_export_dir() {
        return Ok(Some(dir));
    }
    blocking(move || Ok(dialog(&app).blocking_pick_folder().map(|f| f.to_string()))).await
}

/// E2E hook (D7): the native folder picker can't be automated, so debug + `agent` builds run
/// with `EDITELIER_AGENT=1` answer it with `EDITELIER_TEST_EXPORT_DIR`. Compiled out of every
/// other build; the chosen folder still goes through `export_start`'s path checks.
fn test_export_dir() -> Option<String> {
    #[cfg(all(feature = "agent", debug_assertions))]
    if std::env::var("EDITELIER_AGENT").as_deref() == Ok("1") {
        return std::env::var("EDITELIER_TEST_EXPORT_DIR")
            .ok()
            .filter(|d| !d.is_empty());
    }
    None
}

/// E2E hook (D7), same gate: "Save look…" / "Load look…" use `e2e.editelier-look` in
/// `EDITELIER_TEST_EXPORT_DIR` instead of the native dialogs (still through `lookfile`'s checks).
fn test_look_path() -> Option<PathBuf> {
    test_export_dir().map(|d| PathBuf::from(d).join(format!("e2e.{}", editelier_core::LOOK_EXT)))
}

/// E2E hook (D7), same gate: `EDITELIER_TEST_DATA_DIR` replaces the app's local data folder so
/// tests (crash journals, recent list) never touch the user's own.
pub fn test_data_dir() -> Option<PathBuf> {
    #[cfg(all(feature = "agent", debug_assertions))]
    if std::env::var("EDITELIER_AGENT").as_deref() == Ok("1") {
        return std::env::var_os("EDITELIER_TEST_DATA_DIR")
            .filter(|d| !d.is_empty())
            .map(PathBuf::from);
    }
    None
}

#[derive(Serialize)]
pub struct EncoderLabel {
    label: String,
    hardware: bool,
}

#[tauri::command]
pub async fn export_encoder() -> Res<EncoderLabel> {
    blocking(|| {
        let list = editelier_export::win::enumerate_encoders(editelier_export::VideoCodec::H264)
            .map_err(|e| ApiError::new("export_failed", e.to_string()))?;
        let first = list
            .first()
            .ok_or_else(|| ApiError::new("no_encoder", "No H.264 encoder found."))?;
        let vendor = match first.vendor {
            editelier_export::Vendor::Intel => "Intel Quick Sync",
            editelier_export::Vendor::Amd => "AMD",
            editelier_export::Vendor::Nvidia => "NVIDIA",
            editelier_export::Vendor::OtherHardware => "graphics card",
            editelier_export::Vendor::Software => "Windows software encoder",
        };
        let kind = if first.hardware {
            "hardware"
        } else {
            "software"
        };
        Ok(EncoderLabel {
            label: format!("Auto: {vendor} ({kind})"),
            hardware: first.hardware,
        })
    })
    .await
}

#[derive(serde::Deserialize)]
pub struct Range {
    start: f64,
    end: f64,
}

#[tauri::command]
pub async fn export_start(
    state: State<'_, crate::AppState>,
    app: AppHandle,
    preset: String,
    path: String,
    range: Option<Range>,
) -> Res<String> {
    let c = core(&state);
    blocking(move || c.export_start(Some(app), &preset, &path, range.map(|r| (r.start, r.end))))
        .await
}

#[tauri::command]
pub async fn export_cancel(state: State<'_, crate::AppState>, job: String) -> Res<()> {
    core(&state).export_cancel(&job);
    Ok(())
}

#[tauri::command]
pub async fn reveal_path(path: String) -> Res<()> {
    if bad_path(&path) {
        return Err(invalid("That is not a file path."));
    }
    let p = std::fs::canonicalize(&path)
        .map(plain)
        .map_err(|_| ApiError::new("not_found", "That file was moved or deleted."))?;
    let mut cmd = std::process::Command::new("explorer.exe");
    if p.is_file() {
        cmd.arg(format!("/select,{}", p.display()));
    } else {
        cmd.arg(&p);
    }
    cmd.spawn()?;
    Ok(())
}

#[tauri::command]
pub async fn looks_list() -> Res<Vec<LookInfo>> {
    Ok(looks())
}

#[tauri::command]
pub async fn grade_thumbnails(
    state: State<'_, crate::AppState>,
    clip: String,
    at: Option<f64>,
) -> Res<Vec<String>> {
    let c = core(&state);
    blocking(move || c.grade_thumbnails(&clip, at)).await
}

#[tauri::command]
pub async fn grade_auto_fix(
    state: State<'_, crate::AppState>,
    clip: String,
    at: Option<f64>,
) -> Res<Fix> {
    let c = core(&state);
    blocking(move || c.grade_auto_fix(&clip, at)).await
}

/// Still export (D27, "Save photo"); returns the path written.
#[tauri::command]
pub async fn export_still(
    state: State<'_, crate::AppState>,
    path: String,
    at: Option<f64>,
    clip: Option<String>,
    quality: Option<u32>,
) -> Res<String> {
    let c = core(&state);
    blocking(move || {
        c.export_still(&path, at, clip.as_deref(), quality)
            .map(|p| p.display().to_string())
    })
    .await
}

/// Carousel export (D27); returns the slide paths written.
#[tauri::command]
pub async fn export_carousel(
    state: State<'_, crate::AppState>,
    path: String,
    mode: String,
    slides: Option<u32>,
    clip: Option<String>,
    quality: Option<u32>,
) -> Res<Vec<String>> {
    let c = core(&state);
    blocking(move || {
        c.export_carousel(&path, &mode, slides, clip.as_deref(), quality)
            .map(|v| v.iter().map(|p| p.display().to_string()).collect())
    })
    .await
}

/// The crop editor's unframed picture of a clip (D27).
#[tauri::command]
pub async fn framing_source(
    state: State<'_, crate::AppState>,
    clip: String,
    at: Option<f64>,
) -> Res<FramingSource> {
    let c = core(&state);
    blocking(move || c.framing_source(&clip, at)).await
}

#[tauri::command]
pub async fn preview_show_skin_mask(state: State<'_, crate::AppState>, on: bool) -> Res<()> {
    core(&state).show_skin_mask(on);
    Ok(())
}

#[tauri::command]
pub async fn preview_scope(state: State<'_, crate::AppState>, kind: String) -> Res<()> {
    core(&state).show_scope(&kind)
}

#[tauri::command]
pub async fn preview_before_after(
    state: State<'_, crate::AppState>,
    mode: String,
    x: Option<f64>,
) -> Res<()> {
    core(&state).before_after(&mode, x)
}

#[tauri::command]
pub async fn transport_play(state: State<'_, crate::AppState>, rate: f64) -> Res<()> {
    if !rate.is_finite() || rate.abs() > 8.0 {
        return Err(invalid("Playback speed must be between -8 and 8."));
    }
    core(&state).engine.play(rate);
    Ok(())
}

#[tauri::command]
pub async fn transport_seek(state: State<'_, crate::AppState>, ticks: f64) -> Res<()> {
    if !ticks.is_finite() {
        return Err(invalid("That is not a time."));
    }
    core(&state).engine.seek(Tick(ticks.max(0.0) as i64));
    Ok(())
}

/// Live mixer meters (master + each strip), updated ~15 times a second while playing.
#[tauri::command]
pub async fn mixer_meters() -> Res<Value> {
    Ok(api::meters())
}

/// Emits `playhead` at ~30 Hz while playing (and once when it stops) and autosaves every 3 s.
pub fn tick_loop(app: AppHandle, c: Arc<Core>) {
    std::thread::spawn(move || {
        let mut last = (Tick(-1), false);
        let mut n = 0u64;
        while !c.engine.stopped() {
            std::thread::sleep(std::time::Duration::from_millis(33));
            let now = c.engine.position();
            if now != last && (now.1 || last.1 || now.0 != last.0) {
                let _ = app.emit(
                    "playhead",
                    serde_json::json!({"ticks": now.0 .0, "playing": now.1}),
                );
                last = now;
            }
            n += 1;
            if n.is_multiple_of(15) {
                c.sync_journal(); // edits reach the disk within 0.5 s
            }
            if n.is_multiple_of(90)
                && let Some(at) = c.autosave()
            {
                let _ = app.emit("autosaved", serde_json::json!({"at": at}));
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_export_dir_only_in_debug_agent_builds() {
        // SAFETY: no other test reads these variables.
        unsafe {
            std::env::set_var("EDITELIER_AGENT", "1");
            std::env::set_var("EDITELIER_TEST_EXPORT_DIR", r"C:\e2e");
        }
        let want = cfg!(all(feature = "agent", debug_assertions)).then(|| r"C:\e2e".to_string());
        assert_eq!(test_export_dir(), want);
        unsafe { std::env::set_var("EDITELIER_AGENT", "0") };
        assert_eq!(test_export_dir(), None);
    }

    fn core() -> Arc<Core> {
        let tmp = std::env::temp_dir().join("editelier-commands-test");
        std::fs::create_dir_all(&tmp).unwrap();
        Core::new(
            Dirs {
                cache: tmp.join("cache"),
                data: tmp.join("data"),
                videos: Some(tmp.join("videos")),
                documents: Some(tmp.join("docs")),
            },
            None,
        )
    }

    #[test]
    fn export_paths_are_confined() {
        let c = core();
        assert!(c.export_path("Videos\\out.mp4").is_ok());
        assert!(c.export_path("Videos\\Editelier\\out.mp4").is_ok());
        assert!(c.export_path("Videos\\..\\evil.mp4").is_err());
        assert!(c.export_path("..\\evil.mp4").is_err());
        assert!(c.export_path("C:\\nowhere-at-all\\x.mp4").is_err());
        assert!(c.export_path("Videos\\out.exe").is_err());
        assert!(c.export_path("Videos\\a:b.mp4").is_err());
        let dir = std::env::temp_dir();
        let p = c.export_path(&format!("{}\\x.mp4", dir.display())).unwrap();
        assert!(
            p.ends_with("x.mp4") || p.file_name().unwrap().to_str().unwrap().starts_with("x (")
        );
    }

    /// Files that can't be opened don't cost the others, and each one is named.
    #[test]
    fn a_mixed_import_keeps_what_opens_and_names_the_rest() {
        use editelier_media::still::{self, Encode};
        let tmp = std::env::temp_dir().join("editelier-mixed-import");
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let c = Core::new(
            Dirs {
                cache: tmp.join("cache"),
                data: tmp.join("data"),
                videos: None,
                documents: None,
            },
            None,
        );
        if c.tools.is_none() {
            return eprintln!("SKIP: no FFmpeg helper");
        }
        c.project_new("Mixed", "16:9", "master", "editelier")
            .unwrap();
        let photo = tmp.join("photo.png");
        std::fs::write(
            &photo,
            still::encode(&[90; 30 * 20 * 4], (30, 20), Encode::Png).unwrap(),
        )
        .unwrap();
        let (text, cut) = (tmp.join("notes.txt"), tmp.join("cut.png"));
        std::fs::write(&text, "hello").unwrap();
        std::fs::write(&cut, [0x89, b'P', b'N', b'G']).unwrap();
        let mixed = [&text, &photo, &cut].map(|p| p.display().to_string());
        let r = c.import(None, &mixed).unwrap();
        assert_eq!(c.engine.project().media.len(), 1);
        assert_eq!(r.failed.len(), 2, "{:?}", r.failed);
        assert!(r.failed[0].contains("notes.txt"), "{:?}", r.failed);
        assert!(r.failed[1].contains("cut.png"), "{:?}", r.failed);
    }

    /// A-IMPORT-04 export: a framed still exports at its crop resolution, the timeline frame at
    /// the canvas size; both are upright sRGB-tagged files; bad paths and qualities are refused.
    #[test]
    fn still_export_writes_framed_srgb_photos() {
        use editelier_media::still::{self, Encode};
        let Ok(gpu) = Gpu::headless() else {
            return eprintln!("SKIP: no GPU");
        };
        let tmp = std::env::temp_dir().join("editelier-still-export");
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let c = Core::new(
            Dirs {
                cache: tmp.join("cache"),
                data: tmp.join("data"),
                videos: Some(tmp.join("videos")),
                documents: Some(tmp.join("docs")),
            },
            Some(gpu),
        );
        if c.tools.is_none() {
            return eprintln!("SKIP: no FFmpeg helper");
        }
        let rgba: Vec<u8> = (0..300 * 200)
            .flat_map(|i| [(i % 300) as u8, 90, 200, 255])
            .collect();
        let photo = tmp.join("photo.png");
        std::fs::write(
            &photo,
            still::encode(&rgba, (300, 200), Encode::Png).unwrap(),
        )
        .unwrap();
        c.project_new("Stills", "16:9", "master", "editelier")
            .unwrap();
        c.import(None, &[photo.display().to_string()]).unwrap();
        let p = c.engine.project();
        let media = p.media[0].id.to_string();
        c.run_command("timeline.append", &serde_json::json!({ "media_id": media }))
            .unwrap();
        let clip = c.engine.project().timeline.main[0].id.to_string();
        let f = serde_json::json!({"aspect": "1:1", "angle": 5.0});
        c.run_command(
            "framing.set",
            &serde_json::json!({"clip_id": clip, "framing": f}),
        )
        .unwrap();
        let want = c.engine.project().timeline.main[0]
            .framing
            .window(0.0, (300, 200))
            .pixels();
        let out = |name: &str| tmp.join(name).display().to_string();
        let a = c
            .export_still(&out("a.png"), Some(0.0), Some(&clip), None)
            .unwrap();
        let s = still::decode(&a, 8192).unwrap();
        assert_eq!((s.frame.width, s.frame.height), want);
        assert_eq!((s.orientation, want.0), (1, want.1), "square, upright");
        let b = c
            .export_still(&out("b.jpg"), Some(0.0), None, Some(80))
            .unwrap();
        let s = still::decode(&b, 8192).unwrap();
        let p = c.engine.project();
        assert_eq!(
            (s.frame.width, s.frame.height),
            (p.settings.width, p.settings.height)
        );
        let again = c
            .export_still(&out("a.png"), None, Some(&clip), None)
            .unwrap();
        assert_ne!(again, a, "never overwrites");
        for (path, q, id) in [
            (out("x.exe"), None, None),
            (out("x.jpg"), Some(0), None),
            (out("x.jpg"), Some(101), None),
            (out("x.png"), None, Some("999")),
            (r"C:\nowhere-at-all\x.png".to_string(), None, None),
        ] {
            assert!(
                c.export_still(&path, Some(0.0), id, q).is_err(),
                "{path} {q:?} {id:?}"
            );
        }
        assert!(
            c.export_still(&out("x.png"), Some(f64::NAN), None, None)
                .is_err()
        );
    }

    /// A-QUAL-08 / A-UI-08 (shell part): a panorama still splits into numbered 1080x1350 PNG
    /// slides; the timeline's photos make one slide each; a second run never overwrites; bad
    /// modes, counts and paths are refused. The crop editor's picture ignores the framing.
    #[test]
    fn carousel_export_numbers_slides_and_never_overwrites() {
        use editelier_media::still::{self, Encode};
        let Ok(gpu) = Gpu::headless() else {
            return eprintln!("SKIP: no GPU");
        };
        let tmp = std::env::temp_dir().join("editelier-carousel-export");
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let c = Core::new(
            Dirs {
                cache: tmp.join("cache"),
                data: tmp.join("data"),
                videos: Some(tmp.join("videos")),
                documents: Some(tmp.join("docs")),
            },
            Some(gpu),
        );
        if c.tools.is_none() {
            return eprintln!("SKIP: no FFmpeg helper");
        }
        let (w, h) = (1200, 500);
        let rgba: Vec<u8> = (0..w * h)
            .flat_map(|i| [(i % w % 256) as u8, (i / w % 256) as u8, 128, 255])
            .collect();
        let pano = tmp.join("pano.png");
        std::fs::write(&pano, still::encode(&rgba, (w, h), Encode::Png).unwrap()).unwrap();
        c.project_new("Carousel", "4:5", "master", "editelier")
            .unwrap();
        c.import(None, &[pano.display().to_string()]).unwrap();
        let media = c.engine.project().media[0].id.to_string();
        for _ in 0..2 {
            c.run_command("timeline.append", &serde_json::json!({ "media_id": media }))
                .unwrap();
        }
        let clip = c.engine.project().timeline.main[0].id.to_string();
        let out = |name: &str| tmp.join(name).display().to_string();
        let a = c
            .export_carousel(&out("pano.png"), "panorama", Some(3), Some(&clip), None)
            .unwrap();
        let names: Vec<_> = a
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["pano-01.png", "pano-02.png", "pano-03.png"]);
        for p in &a {
            let s = still::decode(p, 8192).unwrap();
            assert_eq!((s.frame.width, s.frame.height), (1080, 1350));
        }
        let b = c
            .export_carousel(&out("pano.png"), "panorama", Some(3), Some(&clip), None)
            .unwrap();
        assert!(
            b.iter().all(|p| !a.contains(p) && p.exists()),
            "never overwrites"
        );
        let s = c
            .export_carousel(&out("set.jpg"), "stills", None, None, Some(80))
            .unwrap();
        assert_eq!(s.len(), 2, "one slide per photo");
        for (path, mode, n, id, q) in [
            (out("x.png"), "panorama", Some(1), Some(clip.as_str()), None),
            (
                out("x.png"),
                "panorama",
                Some(21),
                Some(clip.as_str()),
                None,
            ),
            (out("x.png"), "panorama", Some(3), None, None),
            (out("x.png"), "panorama", Some(3), Some("999"), None),
            (out("x.png"), "stills", Some(3), None, None),
            (out("x.png"), "reel", None, None, None),
            (out("x.jpg"), "stills", None, None, Some(0)),
            (out("x.gif"), "stills", None, None, None),
            (
                r"C:\nowhere-at-all\x.png".to_string(),
                "stills",
                None,
                None,
                None,
            ),
        ] {
            assert!(
                c.export_carousel(&path, mode, n, id, q).is_err(),
                "{path} {mode} {n:?} {id:?} {q:?}"
            );
        }
        c.run_command(
            "framing.set",
            &serde_json::json!({"clip_id": clip, "framing": {"aspect": "4:5"}}),
        )
        .unwrap();
        let f = c.framing_source(&clip, None).unwrap();
        assert_eq!((f.width, f.height), (w, h), "unframed source size");
        assert!(f.url.starts_with("data:image/png;base64,"));
        assert!(c.framing_source("999", None).is_err());
        assert!(c.framing_source(&clip, Some(f64::INFINITY)).is_err());
    }

    #[test]
    fn project_round_trip_and_bad_inputs() {
        let c = core();
        assert_eq!(
            c.run_command("history.undo", &Value::Null)
                .err()
                .unwrap()
                .code,
            "no_project"
        );
        assert!(c.project_new("Trip", "21:9", "x", "y").is_err());
        let s =
            serde_json::to_value(c.project_new("Trip", "9:16", "evil", "vim").unwrap()).unwrap();
        assert_eq!(s["project"]["export_preset"], "master");
        assert_eq!(s["project"]["keymap"], "editelier");
        c.run_command("project.rename", &serde_json::json!({"name": "Holiday"}))
            .unwrap();
        assert!(c.save(Some("C:\\x\\..\\..\\evil.exe")).is_err());
        let file = std::env::temp_dir()
            .join("editelier-commands-test")
            .join("t.editelier");
        let _ = std::fs::remove_file(&file);
        c.save(Some(file.to_str().unwrap())).unwrap();
        assert!(c.open(None, "C:\\Windows\\win.ini").is_err());
        if c.tools.is_none() {
            return eprintln!("SKIP open: no FFmpeg helper");
        }
        let s = serde_json::to_value(c.open(None, file.to_str().unwrap()).unwrap()).unwrap();
        assert_eq!(s["project"]["name"], "Holiday");
        assert!(c.recent().iter().any(|r| r.path.ends_with("t.editelier")));
        assert!(iso_now().ends_with('Z') && iso_now().len() == 20);
    }

    /// The window's X: edits the project file doesn't have are never dropped without a word.
    #[test]
    fn closing_asks_about_unsaved_edits_and_loses_none() {
        let tmp = std::env::temp_dir().join("editelier-close-test");
        let _ = std::fs::remove_dir_all(&tmp);
        let dirs = || Dirs {
            cache: tmp.join("cache"),
            data: tmp.join("data"),
            videos: None,
            documents: Some(tmp.join("docs")),
        };
        let rename = |c: &Core, n: &str| {
            c.run_command("project.rename", &serde_json::json!({ "name": n }))
                .unwrap()
        };
        let journals = || {
            ["autosave", "journal"]
                .iter()
                .filter_map(|k| std::fs::read_dir(tmp.join("data").join(k)).ok())
                .flatten()
                .count()
        };
        let ask = CloseAsk {
            unsaved: true,
            exporting: false,
        };

        // No project, or an untouched new one: closes at once and leaves nothing behind.
        let c = Core::new(dirs(), None);
        assert_eq!(c.close_asks(), None);
        let c = Core::new(dirs(), None);
        assert!(
            c.project_new("Trip", "16:9", "master", "editelier")
                .unwrap()
                .saved
        );
        assert_eq!(c.close_asks(), None);
        c.quit();
        assert_eq!(journals(), 0);

        // An edit: asks, also after the autosave (which only the app itself can read back).
        let c = Core::new(dirs(), None);
        c.project_new("Trip", "16:9", "master", "editelier")
            .unwrap();
        assert!(!rename(&c, "One").saved);
        assert!(c.autosave().is_some());
        assert_eq!(c.close_asks(), Some(ask));
        assert!(!c.close_answer("cancel").unwrap());
        // Undone back to where it started: nothing to save.
        assert!(c.run_command("history.undo", &Value::Null).unwrap().saved);
        assert!(!c.run_command("history.redo", &Value::Null).unwrap().saved);
        assert!(c.close_answer("maybe").is_err());
        assert_eq!(c.close_asks(), Some(ask));
        assert!(c.close_answer("save").unwrap());
        c.quit();
        assert_eq!(journals(), 0);
        let file = tmp.join("docs").join("Editelier").join("One.editelier");
        let saved = || editelier_core::from_json(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(saved().info.name, "One");

        // Don't save: the edit goes, the file stays as it was.
        let c = Core::new(dirs(), None);
        c.install(Session::new(saved()), Some(file.clone()), false);
        rename(&c, "Two");
        assert_eq!(c.close_asks(), Some(ask));
        assert!(c.close_answer("discard").unwrap());
        c.quit();
        assert_eq!((saved().info.name.as_str(), journals()), ("One", 0));

        // Saving fails: the window stays, and the question can come up again.
        let c = Core::new(dirs(), None);
        c.install(Session::new(saved()), Some(file.join("x.editelier")), false);
        rename(&c, "Three");
        assert_eq!(c.close_asks(), Some(ask));
        assert!(c.close_answer("save").is_err());
        assert_eq!(c.close_asks(), Some(ask));
        // X again while it asks: closes, but the journal stays for the next start.
        assert_eq!(c.close_asks(), None);
        c.quit();
        assert_eq!(journals(), 1);
        let dir = std::fs::read_dir(tmp.join("data").join("journal"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let back = journal::recover(&dir).unwrap();
        assert_eq!(back.session.project().info.name, "Three");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn killed_app_recovers_its_journal_once() {
        let tmp = std::env::temp_dir().join("editelier-recover-test");
        let _ = std::fs::remove_dir_all(&tmp);
        let dirs = || Dirs {
            cache: tmp.join("cache"),
            data: tmp.join("data"),
            videos: None,
            documents: Some(tmp.join("docs")),
        };
        let a = Core::new(dirs(), None);
        a.project_new("Trip", "16:9", "master", "editelier")
            .unwrap();
        for n in ["One", "Two", "Three"] {
            a.run_command("project.rename", &serde_json::json!({ "name": n }))
                .unwrap();
        }
        assert!(a.autosave().is_some()); // checkpoint, then more edits after it
        a.run_command("project.rename", &serde_json::json!({"name": "Four"}))
            .unwrap();
        a.run_command("history.undo", &Value::Null).unwrap();
        a.sync_journal();
        let want = editelier_core::to_json(
            a.with_doc(|d| Ok(d.session.project().clone()))
                .unwrap()
                .as_ref(),
        );
        // Kill: no clean close; the lock's PID is now a dead process.
        let dir = a
            .with_doc(|d| Ok(d.journal.as_ref().unwrap().dir().to_path_buf()))
            .unwrap();
        drop(a);
        std::fs::write(dir.join("lock"), "4294967295").unwrap();

        let b = Core::new(dirs(), None);
        let (snap, at) = b.recover(None).expect("recovered");
        assert!(at.ends_with('Z'));
        let s = serde_json::to_value(snap).unwrap();
        assert_eq!(s["project"]["name"], "Three");
        assert_eq!(s["redo_label"], "Rename project");
        b.with_doc(|d| {
            assert!(d.dirty);
            assert_eq!(editelier_core::to_json(d.session.project()), want);
            Ok(())
        })
        .unwrap();
        assert!(!dir.exists(), "old untitled sidecar removed");
        // Its new journal is live (ours): nothing more to recover; a clean close removes it.
        assert!(b.recover(None).is_none());
        b.close_journal();
        assert!(journal::find_crashed(&tmp.join("data")).is_none());
        assert_eq!(
            std::fs::read_dir(tmp.join("data").join("autosave"))
                .unwrap()
                .count(),
            0
        );
    }

    #[test]
    fn project_with_share_media_opens_offline() {
        use editelier_core::{MediaKind, MediaMeta, MediaRef};
        let c = core();
        if c.tools.is_none() {
            return eprintln!("SKIP: no FFmpeg helper");
        }
        let mut p = Project::new(Settings::default());
        // TEST-NET address: a filesystem call on it would stall for seconds, not fail fast.
        p.media = Arc::new(vec![MediaRef {
            id: "1".parse().unwrap(),
            path: r"\\192.0.2.1@SSL\share\a.mp4".into(),
            meta: MediaMeta {
                kind: MediaKind::Video,
                duration: Tick(1),
                fps: None,
                is_vfr: false,
                has_audio: false,
            },
            apple_log: false,
            input_lut: None,
        }]);
        let file = std::env::temp_dir()
            .join("editelier-commands-test")
            .join("unc.editelier");
        std::fs::write(&file, editelier_core::to_json(&p)).unwrap();
        let t = std::time::Instant::now();
        let s = serde_json::to_value(c.open(None, file.to_str().unwrap()).unwrap()).unwrap();
        assert!(t.elapsed().as_millis() < 1000, "touched the share");
        assert_eq!(s["project"]["media"][0]["offline"], true);
    }
}
