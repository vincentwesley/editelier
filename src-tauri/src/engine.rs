//! Playback: transport + clock, a decode-ahead thread and audio output.
//!
//! The clock is the audio device (cpal/WASAPI sample count) while playing at 1× with audio on
//! the timeline, otherwise a monotonic timer × rate. The decode thread walks the timeline ahead
//! of the clock (core `layers_at`), decodes frames (proxies when ready) and parks them in a small
//! ring keyed by timeline frame; the preview thread shows the ring's frame for the clock time.
//! J/K/L: any rate in [-8, 8]; reverse and fast rates decode per frame (they may step).
//!
//! Every video layer of a frame (D26) is decoded by its own decoder ([`decode_pics`]) and drawn
//! by [`Composer`], which preview, export and the agent frame hash share.

use crate::api::ApiResult;
use crate::library::{Decoders, Library, MediaEntry, OwnedFrame};
use crate::mix;
use editelier_core::{Id, Layer, Project, Tick, Xf};
use editelier_media::Tools;
use editelier_render::{BeforeAfter, Draw, Interop, RenderError, Renderer, neutral_grade};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU8, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};

/// One decoded video source of a timeline frame.
#[derive(Clone)]
pub struct Pic {
    pub clip: Id,
    pub media: Id,
    pub frame: Arc<OwnedFrame>,
}

/// What to show at one timeline frame: a picture per video source of its layers (sources that
/// failed to decode are missing). Empty = black under the titles.
pub type Shown = Vec<Pic>;

/// Video sources of `layers` in draw order (a transition gives two): (clip, media, source time).
pub fn video_sources(layers: &[Layer]) -> Vec<(Id, Id, Tick)> {
    let mut v = Vec::new();
    for l in layers {
        match l {
            Layer::Video {
                clip,
                media,
                source_time,
                ..
            } => v.push((*clip, *media, *source_time)),
            Layer::Transition { a, b, .. } => {
                v.extend([a, b].map(|r| (r.clip, r.media, r.source_time)));
            }
            _ => {}
        }
    }
    v
}

/// Decodes every video source of `layers`, one decoder per clip (a transition between two
/// clips of the same file keeps both decoders streaming). Sources whose media is not in
/// `media` are skipped; each decode error is returned in place.
pub fn decode_pics(
    dec: &mut Decoders,
    layers: &[Layer],
    media: impl Fn(Id) -> Option<Arc<MediaEntry>>,
    proxy: bool,
) -> Vec<ApiResult<Pic>> {
    let sources = video_sources(layers);
    dec.begin_frame(&sources.iter().map(|s| s.0).collect::<Vec<_>>());
    sources
        .into_iter()
        .filter_map(|(clip, m, st)| {
            let e = media(m)?;
            Some(dec.decode_for(Some(clip), &e, st, proxy).map(|frame| Pic {
                clip,
                media: m,
                frame,
            }))
        })
        .collect()
}

/// Draws timeline frames into its renderer's canvas from decoded [`Pic`]s: one clip slot per
/// video source, each with its own grade (D24), composited with transforms, opacity and
/// transitions, titles on top ungraded (D20). Remembers what each slot holds, so a picture is
/// uploaded once however many frames show it.
pub struct Composer {
    pub renderer: Renderer,
    shown: Vec<Option<(Id, (i64, bool))>>,
}

/// What [`Composer::draw`] uploaded.
#[derive(Default)]
pub struct Drawn {
    pub uploads: u32,
    pub upload: Duration,
}

impl Composer {
    pub fn new(renderer: Renderer) -> Self {
        Composer {
            renderer,
            shown: Vec::new(),
        }
    }

    /// Composes `p` at timeline time `t` from `pics` into a canvas of `size` (titles at
    /// `scale`). A single plain clip draws exactly as the single-clip renderer path.
    pub fn draw(
        &mut self,
        p: &Project,
        t: Tick,
        pics: &[Pic],
        size: (u32, u32),
        scale: f32,
    ) -> Result<Drawn, RenderError> {
        let layers = p.layers_at(t);
        let frame = p.settings.fps.frame_at(t).max(0) as u64;
        let mut done = Drawn::default();
        let mut draws = Vec::new();
        let mut slot = 0;
        for l in &layers {
            match l {
                Layer::Video {
                    clip,
                    source_time,
                    xf,
                    opacity,
                    ..
                } => {
                    if self.fill(slot, p, (*clip, *source_time), pics, frame, &mut done)? {
                        draws.push(Draw::Clip {
                            slot,
                            xf: *xf,
                            opacity: *opacity,
                        });
                    }
                    slot += 1;
                }
                Layer::Transition {
                    a,
                    b,
                    kind,
                    progress,
                } => {
                    let sa = self.fill(slot, p, (a.clip, a.source_time), pics, frame, &mut done)?;
                    let sb =
                        self.fill(slot + 1, p, (b.clip, b.source_time), pics, frame, &mut done)?;
                    draws.push(Draw::Transition {
                        a: sa.then_some((slot, a.xf, a.opacity)),
                        b: sb.then_some((slot + 1, b.xf, b.opacity)),
                        kind: *kind,
                        progress: *progress,
                    });
                    slot += 2;
                }
                Layer::Title { title, xf, opacity } => draws.push(Draw::Title {
                    title,
                    xf: *xf,
                    opacity: *opacity,
                }),
                Layer::Audio { .. } => {}
            }
        }
        self.renderer.compose_layers(size, &draws, scale);
        Ok(done)
    }

    /// Draws only clip `clip` at timeline time `t` (still export): its picture, grade and
    /// framing at its own framed resolution, no other layers or titles. Returns that size;
    /// `None` when the clip isn't shown at `t` or has no picture in `pics`.
    pub fn draw_clip(
        &mut self,
        p: &Project,
        t: Tick,
        clip: Id,
        pics: &[Pic],
    ) -> Result<Option<(u32, u32)>, RenderError> {
        let Some(st) = video_sources(&p.layers_at(t))
            .into_iter()
            .find(|s| s.0 == clip)
            .map(|s| s.2)
        else {
            return Ok(None);
        };
        let Some(pic) = pics.iter().find(|x| x.clip == clip) else {
            return Ok(None);
        };
        let f = &pic.frame;
        let upright = f.orient.size((f.width, f.height));
        let size = p
            .framing_at(clip, st)
            .map_or(upright, |(fr, u)| fr.window(u, upright).pixels());
        let frame = p.settings.fps.frame_at(t).max(0) as u64;
        if !self.fill(0, p, (clip, st), pics, frame, &mut Drawn::default())? {
            return Ok(None);
        }
        let only = Draw::Clip {
            slot: 0,
            xf: Xf::IDENTITY,
            opacity: 1.0,
        };
        self.renderer.compose_layers(size, &[only], 1.0);
        Ok(Some(size))
    }

    /// Puts clip `clip`'s picture, grade and framing at `source_time` into slot `i`; false when
    /// it has no picture.
    fn fill(
        &mut self,
        i: usize,
        p: &Project,
        (clip, source_time): (Id, Tick),
        pics: &[Pic],
        frame: u64,
        done: &mut Drawn,
    ) -> Result<bool, RenderError> {
        let lib = editelier_core::Library::builtin();
        // ponytail: free-track clips use their own grade (core `grade_of` is main-only, so they
        // never follow the project look); route through core once it resolves items.
        let grade = p
            .resolved_grade(clip, lib)
            .or_else(|| p.clip(clip).map(|c| c.grade.resolve(lib)))
            .unwrap_or_else(neutral_grade);
        self.renderer.set_slot_grade(i, &grade, frame);
        self.renderer
            .set_slot_framing(i, p.framing_at(clip, source_time));
        if self.shown.len() <= i {
            self.shown.resize(i + 1, None);
        }
        let Some(pic) = pics.iter().find(|x| x.clip == clip) else {
            self.renderer.clear_slot(i);
            self.shown[i] = None;
            return Ok(false);
        };
        let key = Some((pic.media, pic.frame.key));
        if self.shown[i] != key {
            let t = Instant::now();
            self.shown[i] = None;
            self.renderer.upload_to(i, &pic.frame.source())?;
            self.shown[i] = key;
            done.uploads += 1;
            done.upload += t.elapsed();
        }
        Ok(true)
    }
}

struct Transport {
    playing: bool,
    rate: f64,
    anchor: Tick,
    anchor_at: Instant,
    audio_clock: bool,
}

#[derive(Default)]
pub struct DecodeStats {
    pub decode_ms: Vec<f64>,
}

pub struct Engine {
    project: RwLock<Arc<Project>>,
    pub lib: Library,
    pub use_proxies: AtomicBool,
    transport: Mutex<Transport>,
    /// Next timeline sample the audio device will be handed.
    audio_cursor: Arc<AtomicI64>,
    audio_running: Arc<AtomicBool>,
    audio_live: AtomicBool,
    ring: Mutex<BTreeMap<i64, Shown>>,
    wake: Condvar,
    stop: AtomicBool,
    pub stats: Mutex<DecodeStats>,
    /// Zero-copy decode into the preview's GPU; set once before the decode loop starts.
    pub interop: OnceLock<Interop>,
    /// Viewer before/after (D24); read by the preview thread every frame.
    pub bypass: Mutex<BeforeAfter>,
    /// Viewer "show protected area" overlay (preview only, never export).
    pub skin_view: AtomicBool,
    /// Viewer scope overlay: 0 off, else 1 + the index in `ScopeKind::ALL` (preview only).
    pub scope: AtomicU8,
}

/// Same decoded pictures at every timeline frame: settings, media, the main track's clips
/// (id, media, in, out, speed, transition) and every free-track clip with its place are equal.
/// Grades, transforms, titles and audio don't change what is decoded.
fn same_pictures(a: &Project, b: &Project) -> bool {
    use editelier_core::Body;
    let main = |p: &Project| {
        p.timeline
            .main
            .iter()
            .map(|c| (c.id, c.media, c.source_in, c.source_out, c.speed, c.out))
            .collect::<Vec<_>>()
    };
    let items = |p: &Project| {
        p.timeline
            .tracks
            .iter()
            .flat_map(|t| t.items.iter())
            .filter_map(|i| match &i.body {
                Body::Clip(c) => Some((i.at, c.id, c.media, c.source_in, c.source_out, c.speed)),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    a.settings == b.settings && a.media == b.media && main(a) == main(b) && items(a) == items(b)
}

const RING: usize = 12;

impl Engine {
    pub fn new(lib: Library) -> Arc<Self> {
        Arc::new(Engine {
            project: RwLock::new(Arc::new(Project::default())),
            lib,
            use_proxies: AtomicBool::new(true),
            transport: Mutex::new(Transport {
                playing: false,
                rate: 0.0,
                anchor: Tick::ZERO,
                anchor_at: Instant::now(),
                audio_clock: false,
            }),
            audio_cursor: Arc::new(AtomicI64::new(0)),
            audio_running: Arc::new(AtomicBool::new(false)),
            audio_live: AtomicBool::new(false),
            ring: Mutex::new(BTreeMap::new()),
            wake: Condvar::new(),
            stop: AtomicBool::new(false),
            stats: Mutex::new(DecodeStats::default()),
            interop: OnceLock::new(),
            bypass: Mutex::new(BeforeAfter::Off),
            skin_view: AtomicBool::new(false),
            scope: AtomicU8::new(0),
        })
    }

    pub fn project(&self) -> Arc<Project> {
        self.project.read().unwrap().clone()
    }

    /// A new project state (edit, undo, open): cached frames are stale.
    /// Frames stay cached when only grades, titles or music changed: the ring holds decoded
    /// source pictures and the grade is applied at render time (D24).
    pub fn set_project(&self, p: Arc<Project>) {
        let old = std::mem::replace(&mut *self.project.write().unwrap(), p.clone());
        if !same_pictures(&old, &p) {
            self.invalidate();
        }
    }

    /// Media changed (proxy ready, audio loaded): drop cached frames.
    pub fn invalidate(&self) {
        self.ring.lock().unwrap().clear();
        self.wake.notify_all();
    }

    fn has_audio(&self, p: &Project) -> bool {
        let lib = self.lib.read().unwrap();
        let with_audio = |m: &Id| lib.get(m).is_some_and(|e| e.audio.is_some());
        !p.music().is_empty() || p.timeline.main.iter().any(|c| with_audio(&c.media))
    }

    fn pos(&self, t: &Transport) -> Tick {
        if !t.playing {
            return t.anchor;
        }
        if t.audio_clock {
            return mix::tick_of(self.audio_cursor.load(Ordering::Relaxed));
        }
        let dt = t.anchor_at.elapsed().as_secs_f64() * t.rate;
        t.anchor + Tick::from_seconds_f64(dt)
    }

    /// Clock time, clamped to the timeline; stops playback at either end.
    pub fn position(&self) -> (Tick, bool) {
        let mut t = self.transport.lock().unwrap();
        let end = self.project().duration();
        let p = self.pos(&t);
        if t.playing && (p >= end || p <= Tick::ZERO && t.rate < 0.0) {
            let p = p.clamp(Tick::ZERO, end);
            self.halt(&mut t, p);
            return (p, false);
        }
        (p.clamp(Tick::ZERO, end.max(Tick::ZERO)), t.playing)
    }

    fn halt(&self, t: &mut Transport, at: Tick) {
        t.playing = false;
        t.rate = 0.0;
        t.anchor = at;
        self.audio_running.store(false, Ordering::Relaxed);
    }

    pub fn play(&self, rate: f64) {
        let p = self.project();
        let has_audio = self.has_audio(&p);
        let mut t = self.transport.lock().unwrap();
        let now = self.pos(&t).clamp(Tick::ZERO, p.duration());
        if rate == 0.0 {
            self.halt(&mut t, now);
        } else {
            // Play from the start again when parked at the end.
            let now = if rate > 0.0 && now >= p.duration() {
                Tick::ZERO
            } else {
                now
            };
            t.playing = true;
            t.rate = rate;
            t.anchor = now;
            t.anchor_at = Instant::now();
            t.audio_clock = rate == 1.0 && has_audio && self.audio_live.load(Ordering::Relaxed);
            self.audio_cursor
                .store(mix::sample_of(now), Ordering::Relaxed);
            self.audio_running.store(t.audio_clock, Ordering::Relaxed);
        }
        drop(t);
        self.wake.notify_all();
    }

    pub fn seek(&self, to: Tick) {
        let end = self.project().duration();
        let mut t = self.transport.lock().unwrap();
        let to = to.clamp(Tick::ZERO, end.max(Tick::ZERO));
        t.anchor = to;
        t.anchor_at = Instant::now();
        self.audio_cursor
            .store(mix::sample_of(to), Ordering::Relaxed);
        drop(t);
        self.wake.notify_all();
    }

    pub fn rate(&self) -> f64 {
        self.transport.lock().unwrap().rate
    }

    /// The frame to show now: the ring's frame at the clock (or the closest earlier one in play
    /// order while the decoder catches up). `None` when nothing is decoded yet.
    pub fn display(&self) -> (Tick, Option<(i64, Shown)>) {
        let (t, _) = self.position();
        let p = self.project();
        let f = p.settings.fps.frame_at(t);
        let ring = self.ring.lock().unwrap();
        let hit = ring.get(&f).map(|s| (f, s.clone())).or_else(|| {
            if self.rate() < 0.0 {
                ring.range(f..).next().map(|(k, s)| (*k, s.clone()))
            } else {
                ring.range(..f).next_back().map(|(k, s)| (*k, s.clone()))
            }
        });
        (t, hit)
    }

    pub fn shutdown(&self) {
        self.stop.store(true, Ordering::Relaxed);
        self.audio_running.store(false, Ordering::Relaxed);
        self.wake.notify_all();
    }

    pub fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    /// Next frame to decode: the clock frame, then up to RING-1 ahead in play order.
    fn next_wanted(&self) -> Option<(Arc<Project>, i64)> {
        let (t, playing) = self.position();
        let p = self.project();
        let fps = p.settings.fps;
        let last = fps.frame_at(p.duration() - Tick(1)).max(0);
        let f0 = fps.frame_at(t);
        let rate = self.rate();
        let step = if rate < 0.0 { -1 } else { 1 } * (rate.abs().round() as i64).max(1);
        let ahead = if playing { RING as i64 - 2 } else { 1 };
        let mut ring = self.ring.lock().unwrap();
        // Drop frames the clock has passed.
        ring.retain(|k, _| if step > 0 { *k >= f0 - 1 } else { *k <= f0 + 1 });
        while ring.len() > RING {
            let far = if step > 0 {
                *ring.keys().next_back().unwrap()
            } else {
                *ring.keys().next().unwrap()
            };
            ring.remove(&far);
        }
        (0..ahead)
            .map(|i| f0 + i * step)
            .take_while(|f| (0..=last).contains(f))
            .find(|f| !ring.contains_key(f))
            .map(|f| (p.clone(), f))
    }

    /// Decode-ahead loop; run on its own thread.
    pub fn decode_loop(self: Arc<Self>, tools: Tools) {
        let mut dec = match self.interop.get() {
            Some(i) => Decoders::zero_copy(tools, i.clone()),
            None => Decoders::new(tools, crate::library::decode_device()),
        };
        while !self.stopped() {
            let Some((p, f)) = self.next_wanted() else {
                let ring = self.ring.lock().unwrap();
                let _ = self.wake.wait_timeout(ring, Duration::from_millis(4));
                continue;
            };
            let layers = p.layers_at(p.settings.fps.tick_of(f));
            let started = Instant::now();
            let proxy = self.use_proxies.load(Ordering::Relaxed);
            let media = |m: Id| self.lib.read().unwrap().get(&m).cloned();
            let shown: Shown = decode_pics(&mut dec, &layers, media, proxy)
                .into_iter()
                .filter_map(|r| r.map_err(|e| eprintln!("decode: {}", e.message)).ok())
                .collect();
            self.stats
                .lock()
                .unwrap()
                .decode_ms
                .push(started.elapsed().as_secs_f64() * 1e3);
            // Only keep it if nothing changed meanwhile (edit, undo).
            if Arc::ptr_eq(&p, &self.project()) {
                self.ring.lock().unwrap().insert(f, shown);
            }
        }
    }

    /// Silent sink with the device's timing: mixes 10 ms blocks at real-time pace into a scratch
    /// buffer and drops them, so the audio clock and mix cost stay realistic with no sound.
    fn null_sink(&self) {
        self.audio_live.store(true, Ordering::Relaxed);
        let mut buf = vec![0f32; (mix::RATE as usize / 100) * 2];
        let start = Instant::now();
        let mut blocks = 0u64;
        while !self.stopped() {
            if self.audio_running.load(Ordering::Relaxed) {
                let at = self.audio_cursor.load(Ordering::Relaxed);
                if let (Ok(p), Ok(lib)) = (self.project.try_read(), self.lib.try_read()) {
                    mix::mix_live(&p, &lib, at, &mut buf);
                }
                self.audio_cursor
                    .fetch_add((buf.len() / 2) as i64, Ordering::Relaxed);
            }
            blocks += 1;
            let due = start + Duration::from_millis(10 * blocks);
            std::thread::sleep(due.saturating_duration_since(Instant::now()));
        }
        self.audio_live.store(false, Ordering::Relaxed);
    }

    /// Audio output on the default device (48 kHz stereo f32; WASAPI converts), or the silent
    /// [`null_sink`](Self::null_sink) when `null` (tests, `--measure`, `EDITELIER_AUDIO=null`).
    /// Returns when the engine stops. Without a device playback runs on the timer clock.
    pub fn audio_loop(self: Arc<Self>, null: bool) {
        if null {
            eprintln!("audio: null sink (silent)");
            return self.null_sink();
        }
        use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
        let host = cpal::default_host();
        let Some(device) = host.default_output_device() else {
            eprintln!("audio: no output device; using the timer clock");
            return;
        };
        let config = cpal::StreamConfig {
            channels: 2,
            sample_rate: mix::RATE as u32,
            buffer_size: cpal::BufferSize::Default,
        };
        let (cursor, running, me) = (
            self.audio_cursor.clone(),
            self.audio_running.clone(),
            self.clone(),
        );
        let stream = device.build_output_stream(
            config,
            move |data: &mut [f32], _: &cpal::OutputCallbackInfo| {
                if !running.load(Ordering::Relaxed) {
                    data.fill(0.0);
                    return;
                }
                let at = cursor.load(Ordering::Relaxed);
                match (me.project.try_read(), me.lib.try_read()) {
                    (Ok(p), Ok(lib)) => mix::mix_live(&p, &lib, at, data),
                    _ => data.fill(0.0),
                }
                speaker_safe(data);
                cursor.fetch_add((data.len() / 2) as i64, Ordering::Relaxed);
            },
            |e| eprintln!("audio: {e}"),
            None,
        );
        let stream = match stream.and_then(|s| s.play().map(|()| s)) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("audio: {e}; using the timer clock");
                return;
            }
        };
        self.audio_live.store(true, Ordering::Relaxed);
        while !self.stopped() {
            std::thread::sleep(Duration::from_millis(100));
        }
        self.audio_live.store(false, Ordering::Relaxed);
        drop(stream);
    }
}

/// Last line of defence before the speakers: NaN or infinite samples go silent and everything
/// else stays within full scale, whatever the project's gains say.
fn speaker_safe(data: &mut [f32]) {
    for s in data {
        *s = if s.is_finite() {
            s.clamp(-1.0, 1.0)
        } else {
            0.0
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use editelier_core::{
        Command, FrameRate, Grade, GradeParts, MediaKind, MediaMeta, Session, Settings,
        TICKS_PER_SECOND,
    };

    #[test]
    fn speaker_output_is_finite_and_full_scale_at_most() {
        let mut d = [0.5, -0.25, 3.0, -1e30, f32::NAN, f32::INFINITY];
        speaker_safe(&mut d);
        assert_eq!(d, [0.5, -0.25, 1.0, -1.0, 0.0, 0.0]);
    }

    #[test]
    fn grade_edits_keep_decoded_frames() {
        let mut s = Session::new(Project::new(Settings::default()));
        let media = s
            .execute(&Command::AddMedia {
                path: "a.mp4".into(),
                meta: MediaMeta {
                    kind: MediaKind::Video,
                    duration: Tick(10 * TICKS_PER_SECOND),
                    fps: Some(FrameRate::FPS_30),
                    is_vfr: false,
                    has_audio: false,
                },
            })
            .unwrap()
            .unwrap();
        let clip = s
            .execute(&Command::InsertClip {
                media,
                source_in: Tick::ZERO,
                source_out: Tick(5 * TICKS_PER_SECOND),
                index: None,
            })
            .unwrap()
            .unwrap();
        let e = Engine::new(Library::default());
        e.set_project(s.project().clone());
        let cached = |e: &Engine| e.ring.lock().unwrap().len();
        e.ring.lock().unwrap().insert(0, Vec::new());
        let grade = Grade {
            look: Some("golden-hour".into()),
            strength: 0.6,
            ..Grade::default()
        };
        s.execute(&Command::SetGrade {
            clips: vec![clip],
            grade: grade.clone(),
            parts: GradeParts::All,
            drag: Some(1),
        })
        .unwrap();
        s.execute(&Command::SetProjectGrade {
            grade: Some(grade),
            drag: None,
        })
        .unwrap();
        s.execute(&Command::ApplyGradeToAll { from: clip }).unwrap();
        e.set_project(s.project().clone());
        assert_eq!(cached(&e), 1, "grade edits keep the cache");
        assert_eq!(
            e.project().timeline.main[0].grade.look.as_deref(),
            Some("golden-hour")
        );
        s.execute(&Command::TrimEnd {
            id: clip,
            source_out: Tick(4 * TICKS_PER_SECOND),
            drag: None,
        })
        .unwrap();
        e.set_project(s.project().clone());
        assert_eq!(cached(&e), 0, "a trim drops cached frames");
    }
}
