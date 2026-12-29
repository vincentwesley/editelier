//! The UI contract (`ui/src/api/types.ts`): snapshot shapes, error codes, and the translation of
//! the UI's named edits into core commands. Ids travel as strings; core ids are numbers.

use crate::library::{Library, Proxy};
use editelier_core::{
    Anim, Body, Command, Ease, Error as CoreError, FrameRate, Framing, Grade, GradeParts, Id,
    LutRef, MediaKind, NewItem, Place, Project, Prop, Session, Speed, Strip, TICKS_PER_SECOND,
    Tick, TitleClip, TitleStyle, TrackKind, Transition,
};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

/// Error shape the UI expects from every command: `code` picks the friendly message.
#[derive(Debug, Clone, Serialize)]
pub struct ApiError {
    pub code: String,
    pub message: String,
}

impl ApiError {
    pub fn new(code: &str, message: impl Into<String>) -> Self {
        ApiError {
            code: code.into(),
            message: message.into(),
        }
    }
}

impl From<CoreError> for ApiError {
    fn from(e: CoreError) -> Self {
        let code = match e {
            CoreError::NotFound(_) => "not_found",
            CoreError::Invalid(_) => "invalid",
            _ => "invalid_project",
        };
        ApiError::new(code, e.to_string())
    }
}

impl From<editelier_media::Error> for ApiError {
    fn from(e: editelier_media::Error) -> Self {
        let msg = e.to_string();
        let code = match &e {
            editelier_media::Error::Unsupported(m) if m.contains("HEVC") => {
                "hevc_extension_missing"
            }
            editelier_media::Error::Unsupported(_) => "unsupported_codec",
            editelier_media::Error::Io(io) if io.kind() == std::io::ErrorKind::NotFound => {
                "media_offline"
            }
            editelier_media::Error::Cancelled => "cancelled",
            _ => "media_error",
        };
        ApiError::new(code, msg)
    }
}

pub type ApiResult<T> = Result<T, ApiError>;

pub fn invalid(msg: &str) -> ApiError {
    ApiError::new("invalid", msg)
}

// ---- snapshot ----

#[derive(Serialize)]
pub struct Rational {
    num: i64,
    den: i64,
}

impl From<FrameRate> for Rational {
    fn from(f: FrameRate) -> Self {
        Rational {
            num: f.num,
            den: f.den,
        }
    }
}

#[derive(Serialize)]
struct Canvas {
    aspect: String,
    width: u32,
    height: u32,
    frame_rate: Rational,
}

#[derive(Serialize)]
struct Probe {
    duration: i64,
    width: u32,
    height: u32,
    frame_rate: Rational,
    is_vfr: bool,
    has_video: bool,
    has_audio: bool,
    codec: String,
}

#[derive(Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ProxyState {
    None,
    Building { progress: f32 },
    Ready,
    Failed { error: String },
}

impl From<&Proxy> for ProxyState {
    fn from(p: &Proxy) -> Self {
        match p {
            Proxy::None => ProxyState::None,
            Proxy::Building(f) => ProxyState::Building {
                progress: (f * 100.0).round(),
            },
            Proxy::Ready { .. } => ProxyState::Ready,
            Proxy::Failed(e) => ProxyState::Failed { error: e.clone() },
        }
    }
}

#[derive(Serialize)]
struct MediaOut {
    id: String,
    path: String,
    name: String,
    kind: &'static str,
    probe: Probe,
    proxy: ProxyState,
    thumbnail: Option<String>,
    /// Missing, unreadable or not on a local drive: shown as offline, nothing renders.
    offline: bool,
    /// Decoded as Apple Log (detected on import or set in the Inspector).
    apple_log: bool,
    /// Camera LUT (input, D28) by store hash and name.
    input_lut: Option<LutRef>,
}

#[derive(Serialize)]
struct ClipOut {
    id: String,
    media_id: String,
    source_in: i64,
    source_out: i64,
    /// The clip's own grade (D24; neutral = follows `project_grade`).
    grade: Grade,
    /// Timeline length (speed applied).
    duration: i64,
    speed: Speed,
    /// Keys in source time: media time at clip offset `d` = `source_in + floor(d * num / den)`.
    anim: Anim,
    /// The transition into the next clip.
    out: Option<Transition>,
    /// Crop, straighten and pan/zoom (D27).
    framing: Framing,
}

/// A free-track item. Media time at item offset `d` = `key_base + floor(d * num / den)`.
#[derive(Serialize)]
struct ItemOut {
    id: String,
    kind: &'static str,
    start: i64,
    duration: i64,
    /// The main clip it is connected to (moves with it), or null.
    anchor: Option<String>,
    media_id: Option<String>,
    source_in: i64,
    source_out: i64,
    speed: Speed,
    key_base: i64,
    anim: Anim,
    text: Option<String>,
    /// Video clips only: crop, straighten and pan/zoom (D27); null for titles and sounds.
    framing: Option<Framing>,
}

#[derive(Serialize)]
struct TrackOut {
    id: String,
    kind: TrackKind,
    name: String,
    mix: Strip,
    locked: bool,
    items: Vec<ItemOut>,
}

#[derive(Serialize)]
struct StyleOut {
    font: String,
    size: f32,
    color: String,
    position: &'static str,
}

#[derive(Serialize)]
struct TitleOut {
    id: String,
    start: i64,
    duration: i64,
    text: String,
    style: StyleOut,
}

#[derive(Serialize)]
struct MusicOut {
    id: String,
    media_id: String,
    start: i64,
    source_in: i64,
    source_out: i64,
    gain_db: f32,
    fade_in: i64,
    fade_out: i64,
}

#[derive(Serialize)]
struct TimelineOut {
    main: Vec<ClipOut>,
    titles: Vec<TitleOut>,
    music: Vec<MusicOut>,
    /// Free tracks: video tracks draw above main in this order, then audio tracks.
    tracks: Vec<TrackOut>,
    main_mix: Strip,
    master_gain_db: f32,
    project_grade: Option<Grade>,
}

#[derive(Serialize)]
struct ProjectOut {
    id: String,
    name: String,
    path: Option<String>,
    canvas: Canvas,
    export_preset: String,
    keymap: String,
    media: Vec<MediaOut>,
    timeline: TimelineOut,
    /// Names of LUTs the project uses that aren't in the LUT store: those grades render
    /// without them (the UI says which).
    missing_luts: Vec<String>,
}

/// The project after an import, and what each file that couldn't be imported said.
#[derive(Serialize)]
pub struct Imported {
    #[serde(flatten)]
    pub snapshot: Snapshot,
    pub failed: Vec<String>,
}

#[derive(Serialize)]
pub struct Snapshot {
    /// The user's project file has every edit (set by the shell, which knows the file).
    pub saved: bool,
    project: ProjectOut,
    undo_label: Option<&'static str>,
    redo_label: Option<&'static str>,
}

/// Friendly undo labels for core command names.
pub fn label(name: &'static str) -> &'static str {
    match name {
        "add_media" => "Import media",
        "insert_clip" => "Add clip",
        "trim_start" | "trim_end" => "Trim",
        "split" | "split_title" | "split_music" => "Split",
        "join" => "Join clips",
        "ripple_delete" | "delete_title" | "delete_music" => "Delete",
        "move_clip" => "Move clip",
        "add_title" => "Add title",
        "edit_title" => "Edit title",
        "add_music" => "Add music",
        "edit_music" => "Move music",
        "set_music_gain" => "Music volume and fades",
        "rename" => "Rename project",
        "set_canvas" => "Change canvas",
        "set_grade" => "Grade",
        "set_project_grade" => "Project look",
        "apply_grade_to_all" => "Apply grade to all",
        "set_apple_log" => "Source is Apple Log",
        "set_input_lut" => "Camera LUT",
        "add_track" => "Add track",
        "remove_track" => "Remove track",
        "move_track" => "Move track",
        "set_track_lock" => "Track lock",
        "add_item" => "Add clip",
        "move_item" => "Move clip",
        "trim_item" => "Trim",
        "remove_item" => "Delete",
        "anchor_item" => "Link to main clip",
        "unanchor_item" => "Unlink from main clip",
        "set_param" => "Transform",
        "set_key" => "Keyframe",
        "remove_key" => "Remove keyframe",
        "set_ease" => "Keyframe easing",
        "set_transition" => "Transition",
        "set_speed" => "Speed",
        "set_track_mix" => "Mixer",
        "set_master_gain" => "Master volume",
        "set_framing" => "Crop and straighten",
        other => other,
    }
}

const POSITIONS: [(&str, f32); 3] = [("top", 0.15), ("center", 0.5), ("lower-third", 0.82)];

fn position_name(p: [f32; 2]) -> &'static str {
    POSITIONS
        .iter()
        .min_by(|a, b| (a.1 - p[1]).abs().total_cmp(&(b.1 - p[1]).abs()))
        .map_or("center", |x| x.0)
}

fn hex(c: [u8; 4]) -> String {
    format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
}

fn parse_hex(s: &str) -> Option<[u8; 4]> {
    let s = s.strip_prefix('#')?;
    if s.len() != 6 || !s.is_ascii() {
        return None;
    }
    let b = |i: usize| u8::from_str_radix(&s[i..i + 2], 16).ok();
    Some([b(0)?, b(2)?, b(4)?, 255])
}

/// Names of the LUTs `p` references (media input LUTs, clip and project grades) that no
/// renderer has: not in the LUT store, so they render without.
fn missing_luts(p: &Project) -> Vec<String> {
    let tl = &p.timeline;
    let free = tl
        .tracks
        .iter()
        .flat_map(|t| t.items.iter())
        .filter_map(|i| match &i.body {
            Body::Clip(c) => Some(c),
            _ => None,
        });
    let grades = tl
        .main
        .iter()
        .chain(free)
        .map(|c| &c.grade)
        .chain(tl.project_grade.as_ref());
    let mut out: Vec<String> = p
        .media
        .iter()
        .filter_map(|m| m.input_lut.as_ref())
        .chain(grades.filter_map(|g| g.lut.as_deref().map(|l| &l.file)))
        .filter(|r| {
            editelier_render::LutId::from_hex(&r.hash)
                .is_none_or(|id| editelier_render::registered_lut(id).is_none())
        })
        .map(|r| r.name.clone())
        .collect();
    out.sort();
    out.dedup();
    out
}

pub fn snapshot(
    session: &Session,
    path: Option<&std::path::Path>,
    doc_id: u64,
    lib: &Library,
) -> Snapshot {
    let p = session.project();
    let lib = lib.read().unwrap();
    let media = p
        .media
        .iter()
        .map(|m| {
            let e = lib.get(&m.id);
            let v = e.and_then(|e| e.probe.video.first());
            let img = e.and_then(|e| e.probe.image.as_ref());
            let (width, height) = v
                .map(|v| v.display_size())
                .or(img.map(|i| (i.width, i.height)))
                .unwrap_or((0, 0));
            let codec = v
                .map(|v| v.codec.clone())
                .or(img.map(|i| i.format.clone()))
                .or(e.and_then(|e| e.probe.audio.first().map(|a| a.codec.clone())))
                .unwrap_or_default();
            let name = std::path::Path::new(&m.path)
                .file_name()
                .map_or(m.path.clone(), |n| n.to_string_lossy().into_owned());
            MediaOut {
                id: m.id.to_string(),
                path: m.path.clone(),
                name,
                kind: match m.meta.kind {
                    MediaKind::Video => "video",
                    MediaKind::Audio => "audio",
                    MediaKind::Image => "image",
                },
                probe: Probe {
                    duration: m.meta.duration.0,
                    width,
                    height,
                    frame_rate: m.meta.fps.unwrap_or(p.settings.fps).into(),
                    is_vfr: m.meta.is_vfr,
                    has_video: m.meta.kind != MediaKind::Audio,
                    has_audio: m.meta.has_audio,
                    codec,
                },
                proxy: e.map_or(ProxyState::None, |e| (&e.proxy).into()),
                thumbnail: e.and_then(|e| e.thumb.as_deref()).map(asset_url),
                offline: e.is_none(),
                apple_log: m.apple_log,
                input_lut: m.input_lut.clone(),
            }
        })
        .collect();
    let t = &p.timeline;
    Snapshot {
        saved: true,
        project: ProjectOut {
            id: doc_id.to_string(),
            name: p.info.name.clone(),
            path: path.map(|p| p.display().to_string()),
            canvas: Canvas {
                aspect: p.info.aspect.clone(),
                width: p.settings.width,
                height: p.settings.height,
                frame_rate: p.settings.fps.into(),
            },
            export_preset: p.info.export_preset.clone(),
            keymap: p.info.keymap.clone(),
            missing_luts: missing_luts(p),
            media,
            timeline: TimelineOut {
                main: t
                    .main
                    .iter()
                    .map(|c| ClipOut {
                        id: c.id.to_string(),
                        media_id: c.media.to_string(),
                        source_in: c.source_in.0,
                        source_out: c.source_out.0,
                        grade: c.grade.clone(),
                        duration: c.len(p.settings.fps).0,
                        speed: c.speed,
                        anim: c.anim.clone(),
                        out: c.out,
                        framing: c.framing,
                    })
                    .collect(),
                tracks: t
                    .tracks
                    .iter()
                    .map(|tr| TrackOut {
                        id: tr.id.to_string(),
                        kind: tr.kind,
                        name: tr.name.clone(),
                        mix: tr.mix,
                        locked: tr.locked,
                        items: tr.items.iter().filter_map(|i| item_out(p, i)).collect(),
                    })
                    .collect(),
                main_mix: t.main_mix,
                master_gain_db: t.master_gain_db,
                titles: p
                    .titles()
                    .iter()
                    .map(|c| TitleOut {
                        id: c.id.to_string(),
                        start: c.start.0,
                        duration: c.duration.0,
                        text: c.text.clone(),
                        style: StyleOut {
                            font: c.style.font.clone(),
                            size: c.style.size,
                            color: hex(c.style.color),
                            position: position_name(c.position),
                        },
                    })
                    .collect(),
                music: p
                    .music()
                    .iter()
                    .map(|c| MusicOut {
                        id: c.id.to_string(),
                        media_id: c.media.to_string(),
                        start: c.start.0,
                        source_in: c.source_in.0,
                        source_out: c.source_out.0,
                        gain_db: c.gain_db,
                        fade_in: c.fade_in.0,
                        fade_out: c.fade_out.0,
                    })
                    .collect(),
                project_grade: t.project_grade.clone(),
            },
        },
        undo_label: session.undo_label().map(label),
        redo_label: session.redo_label().map(label),
    }
}

/// `http://asset.localhost/<encoded path>`: what Tauri's `convertFileSrc` makes on Windows.
pub fn asset_url(path: &std::path::Path) -> String {
    let s = path.to_string_lossy();
    let mut out = String::from("http://asset.localhost/");
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// A free-track item as the UI sees it; `None` while its anchor clip is gone.
fn item_out(p: &Project, i: &editelier_core::Item) -> Option<ItemOut> {
    let start = p.resolve(i.at)?;
    let (kind, media, si, so, speed, key_base, anim, text) = match &i.body {
        Body::Clip(c) => (
            "clip",
            Some(c.media),
            c.source_in,
            c.source_out,
            c.speed,
            c.source_in,
            &c.anim,
            None,
        ),
        Body::Audio(a) => (
            "audio",
            Some(a.media),
            a.source_in,
            a.source_out,
            a.speed,
            a.source_in,
            &a.anim,
            None,
        ),
        Body::Title(t) => (
            "title",
            None,
            Tick::ZERO,
            t.duration,
            Speed::default(),
            t.key_in,
            &t.anim,
            Some(t.text.clone()),
        ),
    };
    Some(ItemOut {
        id: i.id().to_string(),
        kind,
        start: start.0,
        duration: i.len(p.settings.fps).0,
        anchor: match i.at {
            Place::Anchor { clip, .. } => Some(clip.to_string()),
            Place::Abs(_) => None,
        },
        media_id: media.map(|m| m.to_string()),
        source_in: si.0,
        source_out: so.0,
        speed,
        key_base: key_base.0,
        anim: anim.clone(),
        text,
        framing: match &i.body {
            Body::Clip(c) => Some(c.framing),
            _ => None,
        },
    })
}

/// Live meters for the mixer panel: master and each strip (`track` null = main track).
pub fn meters() -> Value {
    let m = crate::mix::meters();
    json!({
        "master": m.master,
        "strips": m.strips.iter().map(|(id, l)| json!({"track": id.map(|i| i.to_string()), "level": l})).collect::<Vec<_>>(),
    })
}

// ---- edits ----

/// Aspect id -> canvas size, as `ui/src/model.ts` ASPECTS.
pub fn aspect_size(aspect: &str) -> Option<(u32, u32)> {
    Some(match aspect {
        "16:9" => (1920, 1080),
        "9:16" => (1080, 1920),
        "1:1" => (1080, 1080),
        "4:5" => (1080, 1350),
        _ => return None,
    })
}

pub const FONTS: [&str; 3] = ["Space Grotesk", "Inter", "JetBrains Mono"];

fn id_of(v: &Value, key: &str) -> ApiResult<Id> {
    v.get(key)
        .and_then(Value::as_str)
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| ApiError::new("not_found", "That item is no longer in the project."))
}

fn ticks(v: &Value, key: &str) -> ApiResult<Tick> {
    opt_ticks(v, key)?.ok_or_else(|| invalid("a time is missing"))
}

fn opt_ticks(v: &Value, key: &str) -> ApiResult<Option<Tick>> {
    match v.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(x) => x
            .as_f64()
            .filter(|f| f.is_finite() && f.abs() < 1e18)
            .map(|f| Some(Tick(f.round() as i64)))
            .ok_or_else(|| invalid("times must be numbers")),
    }
}

fn drag(v: &Value) -> ApiResult<Option<u64>> {
    match v.get("drag") {
        None | Some(Value::Null) => Ok(None),
        Some(x) => x
            .as_u64()
            .map(Some)
            .ok_or_else(|| invalid("drag is a gesture number")),
    }
}

/// A grade from the UI; ranges (strength 0..=1.5, skin protect 0..=1, look id) are checked by
/// the core command.
fn grade(v: &Value) -> ApiResult<Grade> {
    serde_json::from_value(v.clone()).map_err(|_| invalid("That grade isn't valid."))
}

fn text(v: &Value, key: &str) -> ApiResult<Option<String>> {
    match v.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.chars().take(500).collect())),
        _ => Err(invalid("text must be a string")),
    }
}

fn gone() -> ApiError {
    ApiError::new("not_found", "That item is no longer in the project.")
}

fn opt_id(v: &Value, key: &str) -> ApiResult<Option<Id>> {
    match v.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(_) => id_of(v, key).map(Some),
    }
}

fn opt_index(v: &Value) -> ApiResult<Option<usize>> {
    match v.get("index") {
        None | Some(Value::Null) => Ok(None),
        Some(x) => x
            .as_u64()
            .filter(|i| *i <= 10_000)
            .map(|i| Some(i as usize))
            .ok_or_else(|| invalid("index is a position number")),
    }
}

/// A finite number (ranges are checked by the core command).
fn value(v: &Value, key: &str) -> ApiResult<f32> {
    v.get(key)
        .and_then(Value::as_f64)
        .filter(|f| f.is_finite() && f.abs() < 1e9)
        .map(|f| f as f32)
        .ok_or_else(|| invalid("values must be numbers"))
}

/// A typed field (strict: core types deny unknown fields and variants).
fn de<T: DeserializeOwned>(v: &Value, key: &str, msg: &str) -> ApiResult<T> {
    serde_json::from_value(v.get(key).cloned().unwrap_or(Value::Null)).map_err(|_| invalid(msg))
}

/// Connected to the main clip under `t` when there is one, else absolute.
fn anchored_at(p: &Project, t: Tick) -> Place {
    match p.clip_at(p.settings.fps.snap_nearest(t)) {
        Some((_, s, c)) => Place::Anchor {
            clip: c.id,
            offset: t - s,
        },
        None => Place::Abs(t),
    }
}

/// Translate one UI edit into the core commands that make it (each one undo step; almost always
/// exactly one).
pub fn translate(p: &Project, name: &str, a: &Value) -> ApiResult<Vec<Command>> {
    let tl = &p.timeline;
    let frame = p.settings.fps.frame_duration();
    let main_at = |at: Tick| p.clip_at(p.settings.fps.snap_nearest(at));
    Ok(match name {
        "project.rename" => vec![Command::Rename {
            name: text(a, "name")?.unwrap_or_default(),
        }],
        "project.set_canvas" => {
            let aspect = text(a, "aspect")?.unwrap_or_default();
            let (width, height) = aspect_size(&aspect).ok_or_else(|| invalid("unknown aspect"))?;
            vec![Command::SetCanvas {
                aspect,
                width,
                height,
            }]
        }
        "timeline.append" | "timeline.insert" => {
            let media = id_of(a, "media_id")?;
            let m = p
                .media(media)
                .ok_or_else(|| ApiError::new("not_found", "That media is gone."))?;
            let end = if m.meta.kind == MediaKind::Image {
                Tick(5 * TICKS_PER_SECOND)
            } else {
                m.meta.duration
            };
            if m.meta.kind == MediaKind::Audio {
                vec![Command::AddMusic {
                    media,
                    start: Tick::ZERO,
                    source_in: Tick::ZERO,
                    source_out: end,
                }]
            } else {
                let index = (name == "timeline.insert")
                    .then(|| a.get("index").and_then(Value::as_u64))
                    .flatten()
                    .map(|i| (i as usize).min(tl.main.len()));
                vec![Command::InsertClip {
                    media,
                    source_in: Tick::ZERO,
                    source_out: p.settings.fps.snap(end),
                    index,
                }]
            }
        }
        "clip.split" => {
            let at = ticks(a, "at")?;
            match a
                .get("clip_id")
                .and_then(Value::as_str)
                .and_then(|s| s.parse::<Id>().ok())
            {
                Some(id) if p.titles().iter().any(|t| t.id == id) => {
                    vec![Command::SplitTitle { id, at }]
                }
                Some(id) if p.music().iter().any(|m| m.id == id) => {
                    vec![Command::SplitMusic { id, at }]
                }
                _ => vec![Command::Split { at }],
            }
        }
        "clip.trim" => {
            let id = id_of(a, "clip_id")?;
            let delta = p.settings.fps.snap_nearest(ticks(a, "delta")?);
            let inn = a.get("edge").and_then(Value::as_str) == Some("in");
            if let Some(c) = tl.main.iter().find(|c| c.id == id) {
                // `delta` is time on the timeline; a sped-up clip uses up its source faster.
                let delta = c.speed.to_source(delta);
                if inn {
                    vec![Command::TrimStart {
                        id,
                        source_in: c.source_in + delta,
                        drag: None,
                    }]
                } else {
                    vec![Command::TrimEnd {
                        id,
                        source_out: c.source_out + delta,
                        drag: None,
                    }]
                }
            } else if let Some(c) = p.music().iter().find(|c| c.id == id) {
                if inn {
                    // Music keeps its place: the start moves with the in point (never before 0).
                    let lo = (c.source_in - c.start).max(Tick::ZERO);
                    let v = (c.source_in + delta).clamp(lo, c.source_out - frame);
                    vec![Command::EditMusic {
                        id,
                        start: Some(c.start + (v - c.source_in)),
                        source_in: Some(v),
                        source_out: None,
                    }]
                } else {
                    vec![Command::EditMusic {
                        id,
                        start: None,
                        source_in: None,
                        source_out: Some((c.source_out + delta).max(c.source_in + frame)),
                    }]
                }
            } else if let Some(t) = p.titles().iter().find(|t| t.id == id) {
                let (start, duration) = if inn {
                    let v = delta.clamp(-t.start, t.duration - frame);
                    (t.start + v, t.duration - v)
                } else {
                    (t.start, (t.duration + delta).max(frame))
                };
                vec![edit_title(
                    id,
                    Some(start),
                    Some(duration),
                    None,
                    None,
                    None,
                )]
            } else {
                return Err(ApiError::new("not_found", "That clip is gone."));
            }
        }
        "clip.ripple_trim" => {
            let at = ticks(a, "at")?;
            let (_, start, c) = main_at(at)
                .ok_or_else(|| invalid("Move the playhead inside a clip to trim it."))?;
            let at = p.settings.fps.snap_nearest(at);
            if at == start {
                return Err(invalid("Move the playhead inside a clip to trim it."));
            }
            if a.get("edge").and_then(Value::as_str) == Some("start") {
                vec![Command::TrimStart {
                    id: c.id,
                    source_in: c.source_in + c.speed.to_source(at - start),
                    drag: None,
                }]
            } else {
                vec![Command::TrimEnd {
                    id: c.id,
                    source_out: c.source_in + c.speed.to_source(at - start),
                    drag: None,
                }]
            }
        }
        "clip.delete" => {
            let id = id_of(a, "clip_id")?;
            if tl.main.iter().any(|c| c.id == id) {
                vec![Command::RippleDelete { id }]
            } else if p.titles().iter().any(|c| c.id == id) {
                vec![Command::DeleteTitle { id }]
            } else if p.music().iter().any(|c| c.id == id) {
                vec![Command::DeleteMusic { id }]
            } else if p.find_item(id).is_some() {
                vec![Command::RemoveItem { id }]
            } else {
                return Err(ApiError::new("not_found", "That clip is gone."));
            }
        }
        "clip.move" => {
            let id = id_of(a, "clip_id")?;
            let i = tl
                .main
                .iter()
                .position(|c| c.id == id)
                .ok_or_else(|| ApiError::new("not_found", "That clip is gone."))?;
            let want = a.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
            // The UI's index counts the moved clip's old slot.
            let index = if want > i { want - 1 } else { want };
            vec![Command::MoveClip {
                id,
                index: index.min(tl.main.len().saturating_sub(1)),
            }]
        }
        "title.add" => vec![Command::AddTitle {
            start: ticks(a, "start")?.max(Tick::ZERO),
            duration: ticks(a, "duration")?,
            text: text(a, "text")?.unwrap_or_default(),
            style: Some(TitleStyle {
                font: "Space Grotesk".into(),
                size: 72.0,
                color: [255, 255, 255, 255],
            }),
            position: Some([0.5, 0.82]),
        }],
        "title.update" => {
            let id = id_of(a, "id")?;
            let t = p
                .titles()
                .into_iter()
                .find(|t| t.id == id)
                .ok_or_else(|| ApiError::new("not_found", "That title is gone."))?;
            let (style, position) = match a.get("style") {
                Some(s @ Value::Object(_)) => style_patch(&t, s)?,
                _ => (None, None),
            };
            let start = opt_ticks(a, "start")?.map(|s| s.max(Tick::ZERO));
            vec![edit_title(
                id,
                start,
                None,
                text(a, "text")?,
                style,
                position,
            )]
        }
        "music.add" => {
            let media = id_of(a, "media_id")?;
            let m = p
                .media(media)
                .ok_or_else(|| ApiError::new("not_found", "That media is gone."))?;
            if !m.meta.has_audio || m.meta.kind == MediaKind::Image {
                return Err(ApiError::new(
                    "no_audio",
                    "That file has no sound to use as music.",
                ));
            }
            vec![Command::AddMusic {
                media,
                start: ticks(a, "start")?.max(Tick::ZERO),
                source_in: Tick::ZERO,
                source_out: m.meta.duration,
            }]
        }
        "music.update" => {
            let id = id_of(a, "id")?;
            let c = p
                .music()
                .into_iter()
                .find(|c| c.id == id)
                .ok_or_else(|| ApiError::new("not_found", "That music is gone."))?;
            let mut out = Vec::new();
            if let Some(start) = opt_ticks(a, "start")? {
                out.push(Command::EditMusic {
                    id,
                    start: Some(start.max(Tick::ZERO)),
                    source_in: None,
                    source_out: None,
                });
            }
            let gain = a.get("gain_db").and_then(Value::as_f64);
            let (fi, fo) = (opt_ticks(a, "fade_in")?, opt_ticks(a, "fade_out")?);
            if gain.is_some() || fi.is_some() || fo.is_some() {
                let len = p.find_item(id).map_or(c.duration(), |(ti, ii)| {
                    tl.tracks[ti].items[ii].len(p.settings.fps)
                });
                let fade_in = fi.unwrap_or(c.fade_in).clamp(Tick::ZERO, len);
                let fade_out = fo.unwrap_or(c.fade_out).clamp(Tick::ZERO, len - fade_in);
                out.push(Command::SetMusicGain {
                    id,
                    gain_db: gain.map_or(c.gain_db, |g| g.clamp(-60.0, 12.0) as f32),
                    fade_in,
                    fade_out,
                    drag: drag(a)?,
                });
            }
            out
        }
        "grade.set" => {
            let clips = a
                .get("clip_ids")
                .and_then(Value::as_array)
                .filter(|c| c.len() <= 10_000)
                .ok_or_else(|| invalid("pick clips to grade"))?
                .iter()
                .map(|c| c.as_str().and_then(|s| s.parse().ok()))
                .collect::<Option<Vec<Id>>>()
                .ok_or_else(|| ApiError::new("not_found", "That clip is gone."))?;
            let parts = match a.get("parts") {
                None | Some(Value::Null) => GradeParts::All,
                Some(p) => serde_json::from_value(p.clone())
                    .map_err(|_| invalid("parts is all, fix, look, film, wheels, curves or lut"))?,
            };
            vec![Command::SetGrade {
                clips,
                grade: grade(a.get("grade").unwrap_or(&Value::Null))?,
                parts,
                drag: drag(a)?,
            }]
        }
        "grade.set_project" => vec![Command::SetProjectGrade {
            grade: match a.get("grade") {
                None | Some(Value::Null) => None,
                Some(g) => Some(grade(g)?),
            },
            drag: drag(a)?,
        }],
        "grade.apply_to_all" => vec![Command::ApplyGradeToAll {
            from: id_of(a, "from")?,
        }],
        "media.set_apple_log" => vec![Command::SetAppleLog {
            media: id_of(a, "media_id")?,
            on: a
                .get("on")
                .and_then(Value::as_bool)
                .ok_or_else(|| invalid("on is true or false"))?,
        }],
        "media.set_input_lut" => vec![Command::SetInputLut {
            media: id_of(a, "media_id")?,
            lut: match a.get("lut") {
                None | Some(Value::Null) => None,
                Some(v) => {
                    let r: LutRef = serde_json::from_value(v.clone())
                        .map_err(|_| invalid("lut is {hash, name} or null"))?;
                    r.check()?;
                    Some(r)
                }
            },
        }],
        "track.add" => vec![Command::AddTrack {
            kind: de(a, "kind", "kind is video or audio")?,
            name: text(a, "name")?,
            index: opt_index(a)?,
        }],
        "track.remove" => vec![Command::RemoveTrack {
            id: id_of(a, "track_id")?,
        }],
        "track.move" => vec![Command::MoveTrack {
            id: id_of(a, "track_id")?,
            index: opt_index(a)?.ok_or_else(|| invalid("index is missing"))?,
        }],
        "track.set_lock" => vec![Command::SetTrackLock {
            id: id_of(a, "track_id")?,
            locked: a
                .get("locked")
                .and_then(Value::as_bool)
                .ok_or_else(|| invalid("locked is true or false"))?,
        }],
        "item.add" => {
            let media = id_of(a, "media_id")?;
            let m = p
                .media(media)
                .ok_or_else(|| ApiError::new("not_found", "That media is gone."))?;
            let end = if m.meta.kind == MediaKind::Image {
                Tick(5 * TICKS_PER_SECOND)
            } else {
                p.settings.fps.snap(m.meta.duration)
            };
            let start = ticks(a, "start")?.max(Tick::ZERO);
            // Connected by default to the main clip under its start (moves with it).
            let link = a.get("anchor").and_then(Value::as_bool).unwrap_or(true);
            vec![Command::AddItem {
                track: id_of(a, "track_id")?,
                at: if link {
                    anchored_at(p, start)
                } else {
                    Place::Abs(start)
                },
                item: NewItem::Media {
                    media,
                    source_in: Tick::ZERO,
                    source_out: end,
                },
            }]
        }
        "item.move" => {
            let id = id_of(a, "item_id")?;
            let (ti, ii) = p.find_item(id).ok_or_else(gone)?;
            let start = ticks(a, "start")?.max(Tick::ZERO);
            let at = match tl.tracks[ti].items[ii].at {
                Place::Anchor { clip, .. } => Place::Anchor {
                    clip,
                    offset: start - p.start_of(clip).ok_or_else(gone)?,
                },
                Place::Abs(_) => Place::Abs(start),
            };
            vec![Command::MoveItem {
                id,
                track: opt_id(a, "track_id")?,
                at,
                drag: drag(a)?,
            }]
        }
        "item.trim" => vec![Command::TrimItem {
            id: id_of(a, "item_id")?,
            edge: de(a, "edge", "edge is start or end")?,
            to: ticks(a, "to")?,
            drag: drag(a)?,
        }],
        "item.remove" => vec![Command::RemoveItem {
            id: id_of(a, "item_id")?,
        }],
        "item.anchor" => {
            let id = id_of(a, "item_id")?;
            let clip = match opt_id(a, "clip_id")? {
                Some(c) => c,
                None => {
                    let start = p
                        .find_item(id)
                        .and_then(|(ti, ii)| p.resolve(tl.tracks[ti].items[ii].at))
                        .ok_or_else(gone)?;
                    match anchored_at(p, start) {
                        Place::Anchor { clip, .. } => clip,
                        Place::Abs(_) => {
                            return Err(invalid(
                                "There is no main clip under this item to link it to.",
                            ));
                        }
                    }
                }
            };
            vec![Command::AnchorItem { id, clip }]
        }
        "item.unanchor" => vec![Command::UnanchorItem {
            id: id_of(a, "item_id")?,
        }],
        "param.set" => vec![Command::SetParam {
            target: id_of(a, "target")?,
            prop: de(a, "prop", "unknown property")?,
            v: value(a, "v")?,
            drag: drag(a)?,
        }],
        "key.set" => vec![Command::SetKey {
            target: id_of(a, "target")?,
            prop: de(a, "prop", "unknown property")?,
            t: ticks(a, "t")?,
            v: value(a, "v")?,
            ease: match a.get("ease") {
                None | Some(Value::Null) => None,
                Some(_) => Some(de(a, "ease", "unknown easing")?),
            },
            drag: drag(a)?,
        }],
        "key.remove" => vec![Command::RemoveKey {
            target: id_of(a, "target")?,
            prop: de(a, "prop", "unknown property")?,
            t: ticks(a, "t")?,
        }],
        "key.ease" => vec![Command::SetEase {
            target: id_of(a, "target")?,
            prop: de::<Prop>(a, "prop", "unknown property")?,
            t: ticks(a, "t")?,
            ease: de::<Ease>(a, "ease", "unknown easing")?,
        }],
        "transition.set" => vec![Command::SetTransition {
            clip: id_of(a, "clip_id")?,
            transition: match a.get("transition") {
                None | Some(Value::Null) => None,
                Some(_) => Some(de::<Transition>(
                    a,
                    "transition",
                    "That transition isn't valid.",
                )?),
            },
            drag: drag(a)?,
        }],
        "speed.set" => {
            let part = |k: &str| {
                a.get(k)
                    .and_then(Value::as_u64)
                    .and_then(|v| u32::try_from(v).ok())
                    .ok_or_else(|| invalid("speed is a whole-number ratio"))
            };
            vec![Command::SetSpeed {
                id: id_of(a, "id")?,
                num: part("num")?,
                den: part("den")?,
                keep_pitch: a
                    .get("keep_pitch")
                    .and_then(Value::as_bool)
                    .ok_or_else(|| invalid("keep_pitch is true or false"))?,
            }]
        }
        "mix.set" => vec![Command::SetTrackMix {
            track: opt_id(a, "track_id")?,
            mix: de::<Strip>(a, "mix", "That mixer setting isn't valid.")?,
            drag: drag(a)?,
        }],
        "framing.set" => {
            let framing: Framing = de(a, "framing", "That crop isn't valid.")?;
            let p = &framing.pan;
            let nums = framing
                .crop
                .iter()
                .chain(p.iter().flat_map(|p| p.from.iter().chain(&p.to)))
                .chain([&framing.angle]);
            if !nums.into_iter().all(|v| v.is_finite()) {
                return Err(invalid("crop values must be numbers"));
            }
            vec![Command::SetFraming {
                id: id_of(a, "clip_id")?,
                framing,
                drag: drag(a)?,
            }]
        }
        "mix.master" => vec![Command::SetMasterGain {
            gain_db: value(a, "gain_db")?,
            drag: drag(a)?,
        }],
        other => {
            return Err(ApiError::new(
                "unknown_command",
                format!("Unknown command {other}."),
            ));
        }
    })
}

fn edit_title(
    id: Id,
    start: Option<Tick>,
    duration: Option<Tick>,
    text: Option<String>,
    style: Option<TitleStyle>,
    position: Option<[f32; 2]>,
) -> Command {
    Command::EditTitle {
        id,
        start,
        duration,
        text,
        style,
        position,
    }
}

fn style_patch(t: &TitleClip, s: &Value) -> ApiResult<(Option<TitleStyle>, Option<[f32; 2]>)> {
    let mut style = t.style.clone();
    if let Some(f) = s.get("font").and_then(Value::as_str) {
        style.font = FONTS
            .iter()
            .find(|x| **x == f)
            .ok_or_else(|| invalid("unknown font"))?
            .to_string();
    }
    if let Some(sz) = s.get("size").and_then(Value::as_f64) {
        style.size = (sz as f32).clamp(8.0, 600.0);
    }
    if let Some(c) = s.get("color").and_then(Value::as_str) {
        style.color = parse_hex(c).ok_or_else(|| invalid("colours look like #rrggbb"))?;
    }
    let position = match s.get("position").and_then(Value::as_str) {
        Some(name) => Some(
            POSITIONS
                .iter()
                .find(|x| x.0 == name)
                .map(|x| [0.5, x.1])
                .ok_or_else(|| invalid("unknown title position"))?,
        ),
        None => None,
    };
    Ok((Some(style), position))
}

#[cfg(test)]
mod tests {
    use super::*;
    use editelier_core::{MediaMeta, Settings};
    use serde_json::json;

    fn session() -> Session {
        let mut s = Session::new(Project::new(Settings::default()));
        s.execute(&Command::AddMedia {
            path: "a.mp4".into(),
            meta: MediaMeta {
                kind: MediaKind::Video,
                duration: Tick(10 * TICKS_PER_SECOND),
                fps: Some(FrameRate::FPS_30),
                is_vfr: false,
                has_audio: true,
            },
        })
        .unwrap();
        s
    }

    fn run(s: &mut Session, name: &str, a: Value) {
        for c in translate(s.project(), name, &a).unwrap() {
            s.execute(&c).unwrap();
        }
    }

    #[test]
    fn ui_edits_map_to_core() {
        let mut s = session();
        run(&mut s, "timeline.append", json!({"media_id": "1"}));
        run(&mut s, "timeline.append", json!({"media_id": "1"}));
        let sec = TICKS_PER_SECOND;
        run(&mut s, "clip.split", json!({"at": 3 * sec}));
        assert_eq!(s.project().timeline.main.len(), 3);
        let last = s.project().timeline.main[2].id.to_string();
        run(&mut s, "clip.move", json!({"clip_id": last, "index": 0}));
        run(
            &mut s,
            "title.add",
            json!({"start": 0, "duration": 2 * sec, "text": "Hi"}),
        );
        let t = s.project().titles()[0].id.to_string();
        run(
            &mut s,
            "title.update",
            json!({"id": t, "style": {"position": "top", "color": "#ff0000", "font": "Inter"}}),
        );
        let title = &s.project().titles()[0];
        assert_eq!(
            (title.position, title.style.color),
            ([0.5, 0.15], [255, 0, 0, 255])
        );
        run(
            &mut s,
            "clip.trim",
            json!({"clip_id": t, "edge": "in", "delta": sec}),
        );
        assert_eq!(s.project().titles()[0].start, Tick(sec));
        run(
            &mut s,
            "clip.split",
            json!({"at": sec + sec / 2, "clip_id": t}),
        );
        assert_eq!(s.project().titles().len(), 2);
        run(&mut s, "music.add", json!({"media_id": "1", "start": sec}));
        let m = s.project().music()[0].id.to_string();
        run(
            &mut s,
            "music.update",
            json!({"id": m, "gain_db": -6, "fade_in": sec, "fade_out": 99 * sec}),
        );
        let mc = &s.project().music()[0];
        assert_eq!(
            (mc.gain_db, mc.fade_in, mc.fade_out),
            (-6.0, Tick(sec), Tick(9 * sec))
        );
        // One slider gesture is one undo step.
        let steps = s.depth().0;
        for g in [-5, -4, -3] {
            run(
                &mut s,
                "music.update",
                json!({"id": m, "gain_db": g, "drag": 7}),
            );
        }
        assert_eq!(s.depth().0, steps + 1);
        s.undo();
        assert_eq!(s.project().music()[0].gain_db, -6.0);
        run(&mut s, "project.set_canvas", json!({"aspect": "9:16"}));
        assert_eq!(s.project().settings.width, 1080);
        assert!(translate(s.project(), "format.disk", &json!({})).is_err());
        assert!(translate(s.project(), "clip.delete", &json!({"clip_id": "x"})).is_err());
        let lib = Library::default();
        let snap = serde_json::to_value(snapshot(&s, None, 1, &lib)).unwrap();
        assert_eq!(snap["project"]["canvas"]["aspect"], "9:16");
        assert_eq!(
            snap["project"]["timeline"]["titles"][0]["style"]["position"],
            "top"
        );
        assert_eq!(snap["undo_label"], "Change canvas");
    }

    #[test]
    fn grade_edits_map_to_core_and_snapshot() {
        let mut s = session();
        run(&mut s, "timeline.append", json!({"media_id": "1"}));
        run(&mut s, "timeline.append", json!({"media_id": "1"}));
        let ids: Vec<String> = s
            .project()
            .timeline
            .main
            .iter()
            .map(|c| c.id.to_string())
            .collect();
        let g = json!({"look": "golden-hour", "strength": 0.5});
        run(
            &mut s,
            "grade.set",
            json!({"clip_ids": [ids[0]], "grade": g, "parts": "look", "drag": 4}),
        );
        run(
            &mut s,
            "grade.set",
            json!({"clip_ids": [ids[0]], "grade": {"look": "golden-hour", "strength": 0.8}, "parts": "look", "drag": 4}),
        );
        let c = &s.project().timeline.main[0];
        assert_eq!(
            (c.grade.look.as_deref(), c.grade.strength),
            (Some("golden-hour"), 0.8)
        );
        assert_eq!(s.undo_label(), Some("set_grade"));
        run(&mut s, "grade.apply_to_all", json!({"from": ids[0]}));
        assert_eq!(s.project().timeline.main[1].grade.strength, 0.8);
        run(
            &mut s,
            "grade.set_project",
            json!({"grade": {"look": "silver"}}),
        );
        for bad in [
            json!({"clip_ids": [ids[0]], "grade": {"strength": 1.6}}),
            json!({"clip_ids": [ids[0]], "grade": {"look": "nope"}}),
            json!({"clip_ids": [ids[0]], "grade": {"wheels": {"gain": [5, 0, 0]}}, "parts": "wheels"}),
            json!({"clip_ids": [ids[0]], "grade": {"curves": {"luma": {"points": [[0.9, 0.1], [0.1, 0.9]]}}}, "parts": "curves"}),
            json!({"clip_ids": [ids[0]], "grade": {"lut": {"file": {"hash": "C:/x.cube", "name": "x"}}}, "parts": "lut"}),
        ] {
            let cmds = translate(s.project(), "grade.set", &bad).unwrap();
            assert!(s.execute(&cmds[0]).is_err(), "{bad}");
        }
        for bad in [
            json!({"clip_ids": [ids[0]], "grade": {"evil": 1}}),
            json!({"clip_ids": [ids[0]], "grade": {"wheels": {"lift": "up"}}}),
            json!({"clip_ids": [ids[0]], "grade": {"lut": {"path": "C:/x.cube"}}}),
            json!({"clip_ids": "1", "grade": {}}),
            json!({"clip_ids": [ids[0]], "grade": {}, "parts": "everything"}),
            json!({"clip_ids": [ids[0]], "grade": {}, "drag": -1}),
        ] {
            assert!(translate(s.project(), "grade.set", &bad).is_err(), "{bad}");
        }
        let lib = Library::default();
        let snap = serde_json::to_value(snapshot(&s, None, 1, &lib)).unwrap();
        let tl = &snap["project"]["timeline"];
        assert_eq!(tl["main"][1]["grade"]["look"], "golden-hour");
        assert_eq!(tl["project_grade"]["look"], "silver");
        assert_eq!(snap["undo_label"], "Project look");
        run(
            &mut s,
            "media.set_apple_log",
            json!({"media_id": "1", "on": true}),
        );
        let snap = serde_json::to_value(snapshot(&s, None, 1, &lib)).unwrap();
        assert_eq!(snap["project"]["media"][0]["apple_log"], true);
        assert_eq!(snap["undo_label"], "Source is Apple Log");
        for bad in [json!({"media_id": "1"}), json!({"media_id": "1", "on": 1})] {
            assert!(translate(s.project(), "media.set_apple_log", &bad).is_err());
        }

        // Camera LUT: by hash + name only, undoable, reported missing (no store in this test).
        let hash = "ab".repeat(32);
        let lut = json!({"hash": hash, "name": "Cam Log to 709"});
        run(
            &mut s,
            "media.set_input_lut",
            json!({"media_id": "1", "lut": lut}),
        );
        let snap = serde_json::to_value(snapshot(&s, None, 1, &lib)).unwrap();
        assert_eq!(snap["project"]["media"][0]["input_lut"], lut);
        assert_eq!(snap["project"]["missing_luts"], json!(["Cam Log to 709"]));
        assert_eq!(snap["undo_label"], "Camera LUT");
        s.undo().unwrap();
        assert_eq!(s.project().media[0].input_lut, None);
        for bad in [
            json!({"media_id": "1", "lut": {"hash": "C:/x.cube", "name": "x"}}),
            json!({"media_id": "1", "lut": {"hash": hash.to_uppercase(), "name": "x"}}),
            json!({"media_id": "1", "lut": {"hash": hash, "name": "a/b"}}),
            json!({"media_id": "1", "lut": {"hash": hash, "name": "x", "path": "C:/x"}}),
            json!({"media_id": "1", "lut": "C:/x.cube"}),
            json!({"lut": null}),
        ] {
            assert!(
                translate(s.project(), "media.set_input_lut", &bad).is_err(),
                "{bad}"
            );
        }
        let clear = translate(
            s.project(),
            "media.set_input_lut",
            &json!({"media_id": "1"}),
        );
        assert!(clear.is_ok());
    }

    #[test]
    fn framing_edits_are_strict_and_undoable() {
        let mut s = session();
        run(&mut s, "timeline.append", json!({"media_id": "1"}));
        let id = s.project().timeline.main[0].id.to_string();
        let f = json!({"crop": [0.1, 0.0, 0.8, 1.0], "aspect": "4:5", "angle": -2.0,
            "pan": {"from": [0.0, 0.0, 1.0, 1.0], "to": [0.2, 0.2, 0.6, 0.6]}});
        run(
            &mut s,
            "framing.set",
            json!({"clip_id": id, "framing": f, "drag": 9}),
        );
        let fr = s.project().timeline.main[0].framing;
        assert_eq!(
            (fr.aspect, fr.angle),
            (editelier_core::Aspect::Portrait, -2.0)
        );
        assert_eq!(fr.pan.unwrap().ease, Ease::InOut);
        assert_eq!(label(s.undo_label().unwrap()), "Crop and straighten");
        for bad in [
            json!({"clip_id": id, "framing": {"angle": 1e40}}),
            json!({"clip_id": id, "framing": {"crop": [0, 0, 1]}}),
            json!({"clip_id": id, "framing": {"crop": [0, 0, 1, 1], "zoom": 2}}),
            json!({"clip_id": id, "framing": {"aspect": "3:2"}}),
            json!({"clip_id": id, "framing": "full"}),
            json!({"framing": {}}),
        ] {
            assert!(
                translate(s.project(), "framing.set", &bad).is_err(),
                "{bad}"
            );
        }
        // In range for JSON but not for the core command.
        let c = translate(
            s.project(),
            "framing.set",
            &json!({"clip_id": id, "framing": {"angle": 50}}),
        )
        .unwrap();
        assert!(s.execute(&c[0]).is_err());
        s.undo();
        assert!(s.project().timeline.main[0].framing.is_identity());
    }

    #[test]
    fn multitrack_edits_map_to_core_and_snapshot() {
        let mut s = session();
        let sec = TICKS_PER_SECOND;
        run(&mut s, "timeline.append", json!({"media_id": "1"}));
        run(&mut s, "timeline.append", json!({"media_id": "1"}));
        run(&mut s, "track.add", json!({"kind": "video"}));
        let snap =
            |s: &Session| serde_json::to_value(snapshot(s, None, 1, &Library::default())).unwrap();
        let tr = snap(&s)["project"]["timeline"]["tracks"][0]["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let c2 = s.project().timeline.main[1].id.to_string();
        run(
            &mut s,
            "item.add",
            json!({"track_id": tr, "media_id": "1", "start": 11 * sec}),
        );
        let v = snap(&s);
        let item = &v["project"]["timeline"]["tracks"][0]["items"][0];
        assert_eq!(
            (item["anchor"].as_str(), item["kind"].as_str()),
            (Some(c2.as_str()), Some("clip"))
        );
        let iid = item["id"].as_str().unwrap().to_owned();
        let c1 = s.project().timeline.main[0].id.to_string();
        // Ripple: deleting clip 1 carries the connected item 10 s earlier.
        run(&mut s, "clip.delete", json!({"clip_id": c1}));
        assert_eq!(
            snap(&s)["project"]["timeline"]["tracks"][0]["items"][0]["start"],
            sec
        );
        run(
            &mut s,
            "param.set",
            json!({"target": iid, "prop": "opacity", "v": 0.5}),
        );
        run(
            &mut s,
            "key.set",
            json!({"target": iid, "prop": "x", "t": 0, "v": 0.25, "ease": "in_out"}),
        );
        run(
            &mut s,
            "key.ease",
            json!({"target": iid, "prop": "x", "t": 0, "ease": "hold"}),
        );
        let anim = &snap(&s)["project"]["timeline"]["tracks"][0]["items"][0]["anim"];
        assert_eq!(anim["opacity"]["fixed"], 0.5);
        assert_eq!(anim["x"]["keys"][0]["ease"], "hold");
        run(&mut s, "timeline.append", json!({"media_id": "1"}));
        let c = s.project().timeline.main[0].id.to_string();
        let next = s.project().timeline.main[1].id.to_string();
        // Handles for the transition: footage after clip 1's out and before clip 2's in.
        run(
            &mut s,
            "clip.trim",
            json!({"clip_id": c, "edge": "out", "delta": -2 * sec}),
        );
        run(
            &mut s,
            "clip.trim",
            json!({"clip_id": next, "edge": "in", "delta": 2 * sec}),
        );
        run(
            &mut s,
            "transition.set",
            json!({"clip_id": c, "transition": {"kind": "dissolve", "duration": sec}}),
        );
        run(
            &mut s,
            "speed.set",
            json!({"id": c, "num": 1, "den": 2, "keep_pitch": true}),
        );
        let main = &snap(&s)["project"]["timeline"]["main"][0];
        assert_eq!(
            (main["out"]["kind"].as_str(), main["duration"].as_i64()),
            (Some("dissolve"), Some(16 * sec))
        );
        run(
            &mut s,
            "mix.set",
            json!({"track_id": tr, "mix": {"gain_db": -6, "pan": 0.5, "mute": true}}),
        );
        run(&mut s, "mix.master", json!({"gain_db": -3}));
        let v = snap(&s);
        assert_eq!(v["project"]["timeline"]["tracks"][0]["locked"], false);
        run(
            &mut s,
            "track.set_lock",
            json!({"track_id": tr, "locked": true}),
        );
        let locked = snap(&s);
        assert_eq!(locked["project"]["timeline"]["tracks"][0]["locked"], true);
        assert_eq!(locked["undo_label"], "Track lock");
        s.undo();
        assert_eq!(v["project"]["timeline"]["tracks"][0]["mix"]["mute"], true);
        assert_eq!(v["project"]["timeline"]["master_gain_db"], -3.0);
        assert_eq!(v["undo_label"], "Master volume");
        for (name, bad) in [
            ("track.add", json!({"kind": "lasers"})),
            (
                "param.set",
                json!({"target": iid, "prop": "colour", "v": 1}),
            ),
            ("param.set", json!({"target": iid, "prop": "x", "v": "1"})),
            (
                "key.set",
                json!({"target": iid, "prop": "x", "t": 0, "v": 1, "ease": "bouncy"}),
            ),
            (
                "transition.set",
                json!({"clip_id": c, "transition": {"kind": "dissolve", "duration": sec, "evil": 1}}),
            ),
            (
                "speed.set",
                json!({"id": c, "num": -1, "den": 2, "keep_pitch": true}),
            ),
            ("speed.set", json!({"id": c, "num": 1, "den": 2})),
            (
                "mix.set",
                json!({"track_id": null, "mix": {"gain_db": 0, "evil": 1}}),
            ),
            ("item.move", json!({"item_id": "999", "start": 0})),
            ("track.move", json!({"track_id": tr})),
            ("track.set_lock", json!({"track_id": tr})),
            ("track.set_lock", json!({"track_id": tr, "locked": 1})),
        ] {
            assert!(translate(s.project(), name, &bad).is_err(), "{name} {bad}");
        }
        for (name, bad) in [
            (
                "speed.set",
                json!({"id": c, "num": 1, "den": 100, "keep_pitch": true}),
            ),
            ("mix.master", json!({"gain_db": 99})),
            (
                "param.set",
                json!({"target": iid, "prop": "opacity", "v": 2}),
            ),
        ] {
            let cmds = translate(s.project(), name, &bad).unwrap();
            assert!(s.execute(&cmds[0]).is_err(), "{name} {bad}");
        }
        run(&mut s, "item.unanchor", json!({"item_id": iid}));
        assert!(snap(&s)["project"]["timeline"]["tracks"][0]["items"][0]["anchor"].is_null());
        run(
            &mut s,
            "item.trim",
            json!({"item_id": iid, "edge": "end", "to": 3 * sec}),
        );
        run(&mut s, "item.remove", json!({"item_id": iid}));
        run(&mut s, "track.remove", json!({"track_id": tr}));
        assert!(s.project().timeline.tracks.is_empty());
    }

    /// Trims on a clip that isn't at normal speed: the edge lands where it was dropped, and
    /// "trim to the playhead" cuts at the playhead.
    #[test]
    fn trims_land_where_they_are_dropped_at_any_speed() {
        for (num, den) in [(2, 1), (1, 2), (3, 2), (1, 1)] {
            let (mut s, sec) = (session(), TICKS_PER_SECOND);
            run(&mut s, "timeline.append", json!({"media_id": "1"}));
            let id = s.project().timeline.main[0].id;
            let len = |s: &Session| s.project().timeline.main[0].len(s.project().settings.fps);
            run(
                &mut s,
                "speed.set",
                json!({"id": id.to_string(), "num": num, "den": den, "keep_pitch": true}),
            );
            let (whole, frame) = (len(&s), s.project().settings.fps.frame_duration());
            let near = |got: Tick, want: Tick| {
                assert!(
                    (got.0 - want.0).abs() <= frame.0,
                    "{num}/{den}: {} s, want {} s",
                    got.0 as f64 / sec as f64,
                    want.0 as f64 / sec as f64
                );
            };
            let trim = |s: &mut Session, edge: &str, d: i64| {
                run(
                    s,
                    "clip.trim",
                    json!({"clip_id": id.to_string(), "edge": edge, "delta": d}),
                )
            };
            trim(&mut s, "out", -sec);
            near(len(&s), whole - Tick(sec));
            trim(&mut s, "in", sec);
            near(len(&s), whole - Tick(2 * sec));
            let cut = Tick(sec);
            run(
                &mut s,
                "clip.ripple_trim",
                json!({"at": cut.0, "edge": "start"}),
            );
            near(len(&s), whole - Tick(3 * sec));
            run(
                &mut s,
                "clip.ripple_trim",
                json!({"at": cut.0, "edge": "end"}),
            );
            near(len(&s), cut);
        }
    }

    #[test]
    fn asset_urls_encode_paths() {
        assert_eq!(
            asset_url(std::path::Path::new(r"C:\a b\t.bmp")),
            "http://asset.localhost/C%3A%5Ca%20b%5Ct.bmp"
        );
    }
}
