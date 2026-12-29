//! Project model and read-only queries. Collections are `Arc`'d so a project clone is cheap and an
//! edit copies only the collection it touches (copy-on-write undo snapshots).
//!
//! Format v3 (D26, R07 §1): the magnetic `main` track is unchanged (start = sum of earlier
//! lengths); free `tracks` hold items placed at an absolute time or anchored to a main clip, so a
//! ripple edit on main moves anchored items without rewriting anything.

use crate::{Anim, Ease, Framing, Grade, LutRef, Prop, Xf};
use craft_time::{FrameRate, Tick};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// Stable id for media, clips, titles, audio items and tracks; unique within a project, never
/// reused.
pub type Id = u64;

pub(crate) fn is_default<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    pub width: u32,
    pub height: u32,
    pub fps: FrameRate,
    pub sample_rate: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            width: 1920,
            height: 1080,
            fps: FrameRate::FPS_30,
            sample_rate: 48_000,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaKind {
    Video,
    Audio,
    Image,
}

/// What the media layer's probe found. `fps` is the nominal rate (`None` for audio and stills).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaMeta {
    pub kind: MediaKind,
    pub duration: Tick,
    pub fps: Option<FrameRate>,
    pub is_vfr: bool,
    pub has_audio: bool,
}

/// A media pool entry. `path` is stored as given; the app layer validates it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaRef {
    pub id: Id,
    pub path: String,
    pub meta: MediaMeta,
    /// The source is Apple Log (detected on import or set by the user): decoded with the Apple
    /// Log curve and BT.2020 primaries into scene-linear. Absent = false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub apple_log: bool,
    /// Input LUT (camera log to Rec.709, D28), applied before the SDR inverse. Absent = none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_lut: Option<LutRef>,
}

impl MediaRef {
    /// Latest usable source time: stills have no end, everything else stops at its duration.
    pub fn end(&self) -> Tick {
        if self.meta.kind == MediaKind::Image {
            Tick::MAX
        } else {
            self.meta.duration
        }
    }

    fn audible(&self) -> bool {
        self.meta.has_audio && self.meta.kind != MediaKind::Image
    }
}

/// Constant playback rate `num/den` (2/1 = twice as fast). Integer maths keeps cuts exact: clip
/// timeline offset `d` shows source `source_in + floor(d * num / den)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Speed {
    pub num: u32,
    pub den: u32,
    /// Keep the audio pitch when not 1/1 (time-stretch) instead of varispeed.
    pub keep_pitch: bool,
}

impl Default for Speed {
    fn default() -> Self {
        Speed {
            num: 1,
            den: 1,
            keep_pitch: true,
        }
    }
}

impl Speed {
    /// Source offset for clip-local timeline offset `d` (floored, also for negative `d`).
    pub fn to_source(self, d: Tick) -> Tick {
        if self.num == self.den {
            d
        } else {
            d.mul_ratio(self.num.into(), self.den.into())
        }
    }

    /// Timeline length of a source span: `span * den / num` rounded up to a whole timeline frame.
    /// At 1/1 too: a clip cut while it ran at another speed has a cut between two frames, and
    /// back at 1/1 it must not push everything after it off the frame grid.
    pub fn timeline_len(self, span: Tick, fps: FrameRate) -> Tick {
        let (n, d) = (i128::from(self.num), i128::from(self.den));
        let exact = -((-(i128::from(span.0) * d)).div_euclid(n));
        let exact = Tick(exact.clamp(0, i128::from(Tick::MAX.0)) as i64);
        if fps.snap(exact) == exact {
            exact
        } else {
            fps.tick_of(fps.frame_at(exact) + 1)
        }
    }
}

/// A video clip: on the magnetic main track its timeline start is the sum of the clips before it;
/// on a free video track an [`Item`] places it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Clip {
    pub id: Id,
    pub media: Id,
    pub source_in: Tick,
    pub source_out: Tick,
    /// Absent in version 1 files: neutral.
    #[serde(default)]
    pub grade: Grade,
    #[serde(default, skip_serializing_if = "is_default")]
    pub speed: Speed,
    /// Keys in source time.
    #[serde(default, skip_serializing_if = "Anim::is_empty")]
    pub anim: Anim,
    /// Main track only: the transition into the next clip, centred on the cut.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub out: Option<Transition>,
    /// Crop, straighten and pan/zoom (format v4); absent = the whole picture.
    #[serde(default, skip_serializing_if = "Framing::is_identity")]
    pub framing: Framing,
}

impl Clip {
    pub fn new(id: Id, media: Id, source_in: Tick, source_out: Tick) -> Self {
        Clip {
            id,
            media,
            source_in,
            source_out,
            grade: Grade::default(),
            speed: Speed::default(),
            anim: Anim::default(),
            out: None,
            framing: Framing::default(),
        }
    }

    /// Source span (`source_out - source_in`); equals the timeline length at 1/1 speed.
    pub fn duration(&self) -> Tick {
        self.source_out - self.source_in
    }

    /// Timeline length, speed applied.
    pub fn len(&self, fps: FrameRate) -> Tick {
        self.speed.timeline_len(self.duration(), fps)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransitionKind {
    Dissolve,
    DipBlack,
    DipWhite,
    /// The incoming clip wipes in from the left edge.
    WipeLeft,
    WipeRight,
}

/// A transition on a main-track cut: centred on it, using source handles on both sides, never
/// changing the track length (R07 §3). `duration` is whole frames, at most half of either clip.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Transition {
    pub kind: TransitionKind,
    pub duration: Tick,
    #[serde(default)]
    pub ease: Ease,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TitleStyle {
    pub font: String,
    /// Font size in canvas pixels.
    pub size: f32,
    /// Straight RGBA.
    pub color: [u8; 4],
}

impl Default for TitleStyle {
    fn default() -> Self {
        TitleStyle {
            font: "Space Grotesk".into(),
            size: 96.0,
            color: [255, 255, 255, 255],
        }
    }
}

/// A placed title as the renderer and shell see it (resolved `start`); built by
/// [`Project::titles`] and carried by [`Layer::Title`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TitleClip {
    pub id: Id,
    pub start: Tick,
    pub duration: Tick,
    pub text: String,
    pub style: TitleStyle,
    /// Anchor centre in canvas units, 0..1 on each axis.
    pub position: [f32; 2],
}

/// A placed audio item as the shell sees it (resolved `start`); built by [`Project::music`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MusicClip {
    pub id: Id,
    pub media: Id,
    pub start: Tick,
    pub source_in: Tick,
    pub source_out: Tick,
    pub gain_db: f32,
    pub fade_in: Tick,
    pub fade_out: Tick,
}

impl MusicClip {
    pub fn duration(&self) -> Tick {
        self.source_out - self.source_in
    }
}

/// A title on a video track.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Title {
    pub id: Id,
    pub duration: Tick,
    pub text: String,
    pub style: TitleStyle,
    pub position: [f32; 2],
    /// Key time at the title's start (keys are in title time, so trims never move them).
    #[serde(default, skip_serializing_if = "is_default")]
    pub key_in: Tick,
    #[serde(default, skip_serializing_if = "Anim::is_empty")]
    pub anim: Anim,
}

/// A sound on an audio track (music, voice, effects).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AudioClip {
    pub id: Id,
    pub media: Id,
    pub source_in: Tick,
    pub source_out: Tick,
    pub gain_db: f32,
    /// Timeline ticks.
    pub fade_in: Tick,
    pub fade_out: Tick,
    #[serde(default, skip_serializing_if = "is_default")]
    pub speed: Speed,
    #[serde(default, skip_serializing_if = "Anim::is_empty")]
    pub anim: Anim,
}

impl AudioClip {
    pub fn len(&self, fps: FrameRate) -> Tick {
        self.speed
            .timeline_len(self.source_out - self.source_in, fps)
    }
}

/// Where a free-track item starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Place {
    Abs(Tick),
    /// `offset` from the start of main clip `clip`; follows it through ripple edits.
    Anchor {
        clip: Id,
        offset: Tick,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Body {
    Clip(Clip),
    Title(Title),
    Audio(AudioClip),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub at: Place,
    pub body: Body,
}

impl Item {
    pub fn id(&self) -> Id {
        match &self.body {
            Body::Clip(c) => c.id,
            Body::Title(t) => t.id,
            Body::Audio(a) => a.id,
        }
    }

    pub fn len(&self, fps: FrameRate) -> Tick {
        match &self.body {
            Body::Clip(c) => c.len(fps),
            Body::Title(t) => t.duration,
            Body::Audio(a) => a.len(fps),
        }
    }

    pub fn anim_mut(&mut self) -> &mut Anim {
        match &mut self.body {
            Body::Clip(c) => &mut c.anim,
            Body::Title(t) => &mut t.anim,
            Body::Audio(a) => &mut a.anim,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrackKind {
    /// Clips and titles, composited above main in track order.
    Video,
    Audio,
}

/// Mixer strip: gain in dB, pan −1 (left) ..1, mute, solo. If any strip is soloed, the unsoloed
/// ones are silent.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Strip {
    pub gain_db: f32,
    pub pan: f32,
    pub mute: bool,
    pub solo: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Track {
    pub id: Id,
    pub kind: TrackKind,
    pub name: String,
    /// In insertion order; may overlap (anchored items follow main), drawn in this order.
    pub items: Arc<Vec<Item>>,
    #[serde(default)]
    pub mix: Strip,
    /// Locked in the editor (format v6): its items can be selected but not moved, trimmed, split,
    /// deleted or dropped on. A guard for hands, so the editor enforces it, not the commands.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub locked: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Timeline {
    pub main: Arc<Vec<Clip>>,
    /// Strip for main-track audio.
    #[serde(default)]
    pub main_mix: Strip,
    /// Free tracks; video tracks draw above main bottom to top in this order.
    #[serde(default)]
    pub tracks: Arc<Vec<Track>>,
    #[serde(default)]
    pub master_gain_db: f32,
    /// Project look (D24), used by clips with no look and a neutral fix. Absent in version 1.
    #[serde(default)]
    pub project_grade: Option<Grade>,
}

/// App-level project facts the shell shows and saves: display name, canvas aspect id, chosen
/// export preset id and keymap id. Free-form strings; the shell validates them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectInfo {
    pub name: String,
    pub aspect: String,
    pub export_preset: String,
    pub keymap: String,
}

impl Default for ProjectInfo {
    fn default() -> Self {
        ProjectInfo {
            name: "Untitled project".into(),
            aspect: "16:9".into(),
            export_preset: "youtube-1080".into(),
            keymap: "editelier".into(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Project {
    #[serde(default)]
    pub info: ProjectInfo,
    pub settings: Settings,
    pub media: Arc<Vec<MediaRef>>,
    pub timeline: Timeline,
    /// Next id to hand out.
    pub next_id: Id,
}

/// One video source in a [`Layer`].
#[derive(Clone, Debug, PartialEq)]
pub struct VideoRef {
    pub clip: Id,
    pub media: Id,
    pub source_time: Tick,
    pub xf: Xf,
    pub opacity: f32,
}

/// One thing to draw or mix at a timeline time. Video layers come bottom to top (main, then free
/// video tracks in order, titles where their track sits), then audio.
#[derive(Clone, Debug, PartialEq)]
pub enum Layer {
    /// `source_time` is on the source's frame grid for CFR media; for VFR it's the raw source time
    /// and the media layer shows the latest frame with PTS ≤ it (D4). Identity `xf` and opacity 1
    /// mean "draw as M2 did".
    Video {
        clip: Id,
        media: Id,
        source_time: Tick,
        xf: Xf,
        opacity: f32,
    },
    /// Main-track cut inside a transition window: `a` outgoing, `b` incoming, eased `progress`
    /// in 0..1 (never exactly 0 or 1).
    Transition {
        a: VideoRef,
        b: VideoRef,
        kind: TransitionKind,
        progress: f32,
    },
    Title {
        title: TitleClip,
        xf: Xf,
        opacity: f32,
    },
    /// `gain` is linear: clip gain × fades × volume keys × strip gain, 0 when muted or another
    /// strip is soloed; master gain is applied by the mixer. `strip` is the track (None = main).
    Audio {
        clip: Id,
        media: Id,
        source_time: Tick,
        rate: (u32, u32),
        keep_pitch: bool,
        gain: f32,
        pan: f32,
        strip: Option<Id>,
    },
}

fn db(v: f32) -> f32 {
    10f32.powf(v / 20.0)
}

impl Project {
    pub fn new(settings: Settings) -> Self {
        Project {
            settings,
            next_id: 1,
            ..Default::default()
        }
    }

    pub(crate) fn alloc_id(&mut self) -> Id {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    pub fn media(&self, id: Id) -> Option<&MediaRef> {
        self.media.iter().find(|m| m.id == id)
    }

    /// Main-track clips with their timeline start.
    pub fn main_clips(&self) -> impl Iterator<Item = (Tick, &Clip)> {
        let fps = self.settings.fps;
        self.timeline.main.iter().scan(Tick::ZERO, move |start, c| {
            let s = *start;
            *start = s + c.len(fps);
            Some((s, c))
        })
    }

    /// The main-track clip under `t` (half-open), with its index and timeline start.
    pub fn clip_at(&self, t: Tick) -> Option<(usize, Tick, &Clip)> {
        let fps = self.settings.fps;
        self.main_clips()
            .enumerate()
            .find(|(_, (s, c))| t >= *s && t < *s + c.len(fps))
            .map(|(i, (s, c))| (i, s, c))
    }

    /// Timeline start of main clip `id`.
    pub fn start_of(&self, id: Id) -> Option<Tick> {
        self.main_clips().find(|(_, c)| c.id == id).map(|(s, _)| s)
    }

    /// Timeline start of a free-track item; `None` if its anchor clip is gone.
    // ponytail: linear scan of main per anchored item; cache starts if tracks get long.
    pub fn resolve(&self, at: Place) -> Option<Tick> {
        match at {
            Place::Abs(t) => Some(t),
            Place::Anchor { clip, offset } => self.start_of(clip).map(|s| s + offset),
        }
    }

    /// Track index and item index of item `id`.
    pub fn find_item(&self, id: Id) -> Option<(usize, usize)> {
        self.timeline
            .tracks
            .iter()
            .enumerate()
            .find_map(|(ti, t)| t.items.iter().position(|i| i.id() == id).map(|ii| (ti, ii)))
    }

    /// A video clip by id, on main or a free track.
    pub fn clip(&self, id: Id) -> Option<&Clip> {
        self.timeline.main.iter().find(|c| c.id == id).or_else(|| {
            let (ti, ii) = self.find_item(id)?;
            match &self.timeline.tracks[ti].items[ii].body {
                Body::Clip(c) => Some(c),
                _ => None,
            }
        })
    }

    /// Framing of video clip `id` and its pan/zoom progress (0 on the first frame, 1 on the last)
    /// at `source_time`; `None` when the clip shows its whole picture.
    pub fn framing_at(&self, id: Id, source_time: Tick) -> Option<(Framing, f64)> {
        let c = self.clip(id).filter(|c| !c.framing.is_identity())?;
        let span = (c.duration() - self.settings.fps.frame_duration()).0;
        let u = if span > 0 {
            (source_time - c.source_in).0 as f64 / span as f64
        } else {
            0.0
        };
        Some((c.framing, u.clamp(0.0, 1.0)))
    }

    /// Free-track items with their resolved start, track by track.
    pub fn items(&self) -> impl Iterator<Item = (&Track, Tick, &Item)> {
        self.timeline.tracks.iter().flat_map(move |tr| {
            tr.items
                .iter()
                .filter_map(move |i| Some((tr, self.resolve(i.at)?, i)))
        })
    }

    /// End of the last thing on any track.
    pub fn duration(&self) -> Tick {
        let fps = self.settings.fps;
        let main = self
            .timeline
            .main
            .iter()
            .fold(Tick::ZERO, |acc, c| acc + c.len(fps));
        self.items()
            .map(|(_, s, i)| s + i.len(fps))
            .fold(main, Tick::max)
    }

    /// Every title on every track, resolved (compatibility view of the v2 `titles` list).
    pub fn titles(&self) -> Vec<TitleClip> {
        self.items()
            .filter_map(|(_, start, i)| match &i.body {
                Body::Title(t) => Some(title_view(t, start)),
                _ => None,
            })
            .collect()
    }

    /// Every audio-track item, resolved (compatibility view of the v2 `music` list).
    pub fn music(&self) -> Vec<MusicClip> {
        self.items()
            .filter_map(|(_, start, i)| match &i.body {
                Body::Audio(a) => Some(MusicClip {
                    id: a.id,
                    media: a.media,
                    start,
                    source_in: a.source_in,
                    source_out: a.source_out,
                    gain_db: a.gain_db,
                    fade_in: a.fade_in,
                    fade_out: a.fade_out,
                }),
                _ => None,
            })
            .collect()
    }

    /// The transition window `[from, to)` of the cut after main clip index `i`, with its frame
    /// count. The window takes `n / 2` frames before the cut and the rest after it.
    pub fn transition_window(&self, i: usize) -> Option<(Tick, Tick, i64)> {
        let fps = self.settings.fps;
        let (start, c) = self.main_clips().nth(i)?;
        let tr = c.out?;
        self.timeline.main.get(i + 1)?;
        let cut = start + c.len(fps);
        let n = fps.frame_at(tr.duration).max(1);
        let f = fps.frame_duration();
        Some((cut - f * (n / 2), cut + f * (n - n / 2), n))
    }

    fn video_ref(&self, c: &Clip, local: Tick) -> VideoRef {
        let raw = c.source_in + c.speed.to_source(local);
        let source_time = match self.media(c.media).map(|m| &m.meta) {
            Some(MediaMeta {
                kind: MediaKind::Video,
                fps: Some(fps),
                is_vfr: false,
                ..
            }) => fps.snap(raw),
            _ => raw,
        };
        VideoRef {
            clip: c.id,
            media: c.media,
            source_time,
            xf: c.anim.xf(raw),
            opacity: c.anim.at(Prop::Opacity, raw),
        }
    }

    fn audio_layer(&self, c: &Clip, local: Tick, gain: f32, pan: f32, strip: Option<Id>) -> Layer {
        let raw = c.source_in + c.speed.to_source(local);
        Layer::Audio {
            clip: c.id,
            media: c.media,
            source_time: raw,
            rate: (c.speed.num, c.speed.den),
            keep_pitch: c.speed.keep_pitch,
            gain: gain * db(c.anim.at(Prop::Volume, raw)),
            pan,
            strip,
        }
    }

    /// What to render and mix at `t`, which is first snapped down to the timeline frame
    /// containing it.
    pub fn layers_at(&self, t: Tick) -> Vec<Layer> {
        let fps = self.settings.fps;
        let t = fps.snap(t);
        let tl = &self.timeline;
        let mut out = Vec::new();
        let solo = tl.main_mix.solo || tl.tracks.iter().any(|t| t.mix.solo);
        let strip_gain = |s: &Strip| {
            if s.mute || (solo && !s.solo) {
                0.0
            } else {
                db(s.gain_db)
            }
        };

        // Main: a transition window, else the clip under t.
        let main: Vec<(Tick, &Clip)> = self.main_clips().collect();
        let window = (0..main.len()).find_map(|i| {
            let (from, to, n) = self.transition_window(i)?;
            let tr = main[i].1.out?;
            (t >= from && t < to).then_some((i, from, n, tr))
        });
        if let Some((i, from, n, tr)) = window {
            let ((sa, a), (sb, b)) = (main[i], main[i + 1]);
            let k = (t - from).0 / fps.frame_duration().0.max(1);
            let u = (k as f64 + 0.5) / n as f64;
            out.push(Layer::Transition {
                a: self.video_ref(a, t - sa),
                b: self.video_ref(b, t - sb),
                kind: tr.kind,
                progress: tr.ease.apply(u) as f32,
            });
        } else if let Some((_, start, c)) = self.clip_at(t) {
            let v = self.video_ref(c, t - start);
            out.push(Layer::Video {
                clip: v.clip,
                media: v.media,
                source_time: v.source_time,
                xf: v.xf,
                opacity: v.opacity,
            });
        }

        let active: Vec<(&Track, Tick, &Item)> = self
            .items()
            .filter(|(_, s, i)| t >= *s && t < *s + i.len(fps))
            .collect();
        for (_, start, item) in active.iter().filter(|(tr, ..)| tr.kind == TrackKind::Video) {
            let local = t - *start;
            match &item.body {
                Body::Clip(c) => {
                    let v = self.video_ref(c, local);
                    out.push(Layer::Video {
                        clip: v.clip,
                        media: v.media,
                        source_time: v.source_time,
                        xf: v.xf,
                        opacity: v.opacity,
                    });
                }
                Body::Title(x) => {
                    let kt = x.key_in + local;
                    out.push(Layer::Title {
                        title: title_view(x, *start),
                        xf: x.anim.xf(kt),
                        opacity: x.anim.at(Prop::Opacity, kt),
                    });
                }
                Body::Audio(_) => {}
            }
        }

        // Audio: main clip sound (cut-based), sound of free video clips, audio items.
        if let Some((_, start, c)) = self.clip_at(t)
            && self.media(c.media).is_some_and(MediaRef::audible)
        {
            let g = strip_gain(&tl.main_mix);
            out.push(self.audio_layer(c, t - start, g, tl.main_mix.pan, None));
        }
        for (tr, start, item) in active {
            let (g, pan, strip) = (strip_gain(&tr.mix), tr.mix.pan, Some(tr.id));
            let local = t - start;
            match &item.body {
                Body::Clip(c) if self.media(c.media).is_some_and(MediaRef::audible) => {
                    out.push(self.audio_layer(c, local, g, pan, strip));
                }
                Body::Audio(a) => {
                    let len = item.len(fps);
                    let ramp = |part: Tick, l: Tick| {
                        if l > Tick::ZERO && part < l {
                            (part.0 as f64 / l.0 as f64) as f32
                        } else {
                            1.0
                        }
                    };
                    let fade = ramp(local, a.fade_in).min(ramp(len - local, a.fade_out));
                    let raw = a.source_in + a.speed.to_source(local);
                    out.push(Layer::Audio {
                        clip: a.id,
                        media: a.media,
                        source_time: raw,
                        rate: (a.speed.num, a.speed.den),
                        keep_pitch: a.speed.keep_pitch,
                        gain: g * fade * db(a.gain_db + a.anim.at(Prop::Volume, raw)),
                        pan,
                        strip,
                    });
                }
                _ => {}
            }
        }
        out
    }
}

fn title_view(t: &Title, start: Tick) -> TitleClip {
    TitleClip {
        id: t.id,
        start,
        duration: t.duration,
        text: t.text.clone(),
        style: t.style.clone(),
        position: t.position,
    }
}
