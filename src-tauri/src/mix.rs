//! Timeline audio mix at 48 kHz stereo f32 (D6, R07 §5): every sound on the main track and the
//! free tracks, read in ranges from the disk audio cache (speed variants included), through
//! per-item gain (clip gain, fades, volume keys, transition crossfades), per-strip gain,
//! balance pan, mute and solo, then master gain once. Shared by playback and export,
//! plus the live meters (own thread) and the export loudness normaliser (gain + true-peak
//! limiter).

use crate::library::{self, AudioPcm, MediaEntry};
use editelier_core::{Anim, Body, Id, Project, Prop, Speed, Strip, TICKS_PER_SECOND, Tick};
use editelier_export::{ExportError, LoudnessTarget, loudness};
use std::collections::HashMap;
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Arc, LazyLock, Mutex};

pub const RATE: i64 = 48_000;
const TICKS_PER_SAMPLE: i64 = TICKS_PER_SECOND / RATE;
/// Volume keys and crossfades are evaluated once per block and interpolated linearly within.
const BLOCK: i64 = 64;

pub fn sample_of(t: Tick) -> i64 {
    t.0.div_euclid(TICKS_PER_SAMPLE)
}

pub fn tick_of(sample: i64) -> Tick {
    Tick(sample * TICKS_PER_SAMPLE)
}

fn db(v: f32) -> f32 {
    10f32.powf(v / 20.0)
}

/// Where an item's sound is read from, in speed-variant frames (1/1: source frames).
enum Src<'a> {
    Pcm(&'a AudioPcm),
    /// The variant isn't rendered yet: linear-interpolated varispeed of the plain decode.
    // ponytail: no anti-aliasing and no keep-pitch; only until `library::prepare_speeds` ran.
    Vari(&'a AudioPcm, i64, i64),
}

impl Src<'_> {
    fn read(&self, from: i64, out: &mut [f32]) {
        let (a, num, den) = match *self {
            Src::Pcm(a) => return a.read(from, out),
            Src::Vari(a, n, d) => (a, n, d),
        };
        let n = (out.len() / 2) as i64;
        let lo = (from * num).div_euclid(den);
        let hi = ((from + n) * num).div_euclid(den) + 2;
        let mut buf = vec![0f32; (hi - lo) as usize * 2];
        a.read(lo, &mut buf);
        for k in 0..n {
            let pos = (from + k) * num;
            let (i, f) = (
                (pos.div_euclid(den) - lo) as usize * 2,
                pos.rem_euclid(den) as f32 / den as f32,
            );
            for c in 0..2 {
                out[k as usize * 2 + c] = buf[i + c] * (1.0 - f) + buf[i + 2 + c] * f;
            }
        }
    }
}

/// The source of `e`'s sound at speed `s`, and the variant frame of source time `source_in`.
fn source(e: &MediaEntry, s: Speed, source_in: Tick) -> Option<(Src<'_>, i64)> {
    let base = e.audio.as_deref()?;
    let s0 = sample_of(source_in);
    Some(match library::speed_key(s) {
        None => (Src::Pcm(base), s0),
        Some(k) => {
            let (num, den) = (i64::from(k.0), i64::from(k.1));
            let v0 = (i128::from(s0) * i128::from(den)).div_euclid(i128::from(num)) as i64;
            match e.speeds.get(&k) {
                Some(v) => (Src::Pcm(v), v0),
                None => (Src::Vari(base, num, den), v0),
            }
        }
    })
}

/// Add `src` (from frame `src_at`) into `out` (stereo, timeline sample `out_at`) over timeline
/// samples `[from, to)`, scaled by `gain(k)` (sampled every [`BLOCK`] samples, linear between).
fn add(
    out: &mut [f32],
    out_at: i64,
    src: &Src,
    src_at: i64,
    (from, to): (i64, i64),
    gain: impl Fn(i64) -> f32,
) {
    let n = (out.len() / 2) as i64;
    let lo = from.max(out_at);
    let hi = to.min(out_at + n);
    if hi <= lo {
        return;
    }
    let mut buf = vec![0f32; (hi - lo) as usize * 2];
    src.read(src_at + (lo - from), &mut buf);
    let mut b = lo;
    while b < hi {
        let e = (b + BLOCK).min(hi);
        let (g0, g1) = (gain(b), gain(e));
        for k in b..e {
            let g = g0 + (g1 - g0) * ((k - b) as f32 / (e - b) as f32);
            let (i, o) = ((k - lo) as usize * 2, (k - out_at) as usize * 2);
            out[o] += buf[i] * g;
            out[o + 1] += buf[i + 1] * g;
        }
        b = e;
    }
}

/// Volume keys (dB, source time) of an item starting at timeline sample `s0`.
fn volume(anim: &Anim, speed: Speed, source_in: Tick, s0: i64, k: i64) -> f32 {
    if !anim.0.contains_key(&Prop::Volume) {
        return 0.0;
    }
    anim.at(Prop::Volume, source_in + speed.to_source(tick_of(k - s0)))
}

/// Equal-power crossfade weight at `k` inside window `[f, t)`: rising `sin`, falling `cos`.
fn xfade(k: i64, (f, t): (i64, i64), rising: bool) -> f32 {
    if k < f || k >= t || t <= f {
        return if (k < f) == rising { 0.0 } else { 1.0 };
    }
    let u = (k - f) as f32 / (t - f) as f32 * std::f32::consts::FRAC_PI_2;
    if rising { u.sin() } else { u.cos() }
}

/// Main-track sound: each clip at its speed, crossfading through transitions on its cuts.
fn mix_main(p: &Project, lib: &HashMap<Id, Arc<MediaEntry>>, at: i64, out: &mut [f32]) {
    let fps = p.settings.fps;
    let end = at + (out.len() / 2) as i64;
    let window = |i: usize| {
        p.transition_window(i)
            .map(|(f, t, _)| (sample_of(f), sample_of(t)))
    };
    for (i, (start, c)) in p.main_clips().enumerate() {
        let (s0, s1) = (sample_of(start), sample_of(start + c.len(fps)));
        let pre = i.checked_sub(1).and_then(window);
        let post = window(i);
        let lo = pre.map_or(s0, |w| w.0);
        let hi = post.map_or(s1, |w| w.1);
        if hi <= at || lo >= end {
            continue;
        }
        let Some((src, v0)) = lib
            .get(&c.media)
            .and_then(|e| source(e, c.speed, c.source_in))
        else {
            continue;
        };
        let gain = |k: i64| {
            let x =
                pre.map_or(1.0, |w| xfade(k, w, true)) * post.map_or(1.0, |w| xfade(k, w, false));
            x * db(volume(&c.anim, c.speed, c.source_in, s0, k))
        };
        add(out, at, &src, v0 - (s0 - lo), (lo, hi), gain);
    }
}

/// One free track's sound: clip sound on video tracks, sound items on audio tracks.
fn mix_track(
    p: &Project,
    lib: &HashMap<Id, Arc<MediaEntry>>,
    tr: &editelier_core::Track,
    at: i64,
    out: &mut [f32],
) {
    let fps = p.settings.fps;
    let end = at + (out.len() / 2) as i64;
    for item in tr.items.iter() {
        let Some(start) = p.resolve(item.at) else {
            continue;
        };
        let (s0, s1) = (sample_of(start), sample_of(start + item.len(fps)));
        if s1 <= at || s0 >= end {
            continue;
        }
        match &item.body {
            Body::Clip(c) => {
                let Some((src, v0)) = lib
                    .get(&c.media)
                    .and_then(|e| source(e, c.speed, c.source_in))
                else {
                    continue;
                };
                let gain = |k| db(volume(&c.anim, c.speed, c.source_in, s0, k));
                add(out, at, &src, v0, (s0, s1), gain);
            }
            Body::Audio(a) => {
                let Some((src, v0)) = lib
                    .get(&a.media)
                    .and_then(|e| source(e, a.speed, a.source_in))
                else {
                    continue;
                };
                let (fi, fo) = (sample_of(a.fade_in), sample_of(a.fade_out));
                let gain = |k: i64| {
                    let (el, rem) = (k - s0, s1 - k);
                    let up = if el < fi { el as f32 / fi as f32 } else { 1.0 };
                    let down = if rem < fo {
                        rem as f32 / fo as f32
                    } else {
                        1.0
                    };
                    up.min(down) * db(a.gain_db + volume(&a.anim, a.speed, a.source_in, s0, k))
                };
                add(out, at, &src, v0, (s0, s1), gain);
            }
            Body::Title(_) => {}
        }
    }
}

/// Balance pan gains (left, right): unity on both sides at centre, panning fades only the
/// opposite side, linearly to silence at ±1.
fn balance(pan: f32) -> (f32, f32) {
    let p = pan.clamp(-1.0, 1.0);
    ((1.0 - p).min(1.0), (1.0 + p).min(1.0))
}

/// Strip gain and balance pan, summed into `out`.
fn strip_into(buf: &mut [f32], s: &Strip, out: &mut [f32]) {
    let g = db(s.gain_db);
    let (l, r) = balance(s.pan);
    let (l, r) = (l * g, r * g);
    let (bs, os) = (buf.as_chunks_mut::<2>().0, out.as_chunks_mut::<2>().0);
    for (b, o) in bs.iter_mut().zip(os) {
        b[0] *= l;
        b[1] *= r;
        o[0] += b[0];
        o[1] += b[1];
    }
}

/// [`mix`], handing each strip's post-fader signal (`None` = main track) to `tap`.
pub fn mix_with(
    p: &Project,
    lib: &HashMap<Id, Arc<MediaEntry>>,
    at: i64,
    out: &mut [f32],
    tap: &mut dyn FnMut(Option<Id>, &[f32]),
) {
    out.fill(0.0);
    let tl = &p.timeline;
    let solo = tl.main_mix.solo || tl.tracks.iter().any(|t| t.mix.solo);
    let live = |s: &Strip| !s.mute && (!solo || s.solo);
    let mut buf = vec![0f32; out.len()];
    if live(&tl.main_mix) {
        mix_main(p, lib, at, &mut buf);
        strip_into(&mut buf, &tl.main_mix, out);
    }
    tap(None, &buf);
    for tr in tl.tracks.iter() {
        buf.fill(0.0);
        if live(&tr.mix) {
            mix_track(p, lib, tr, at, &mut buf);
            strip_into(&mut buf, &tr.mix, out);
        }
        tap(Some(tr.id), &buf);
    }
    let m = db(tl.master_gain_db);
    if m != 1.0 {
        out.iter_mut().for_each(|s| *s *= m);
    }
}

/// Mix the timeline into `out` (stereo interleaved), whose first frame is timeline sample `at`.
/// `out` is overwritten.
pub fn mix(p: &Project, lib: &HashMap<Id, Arc<MediaEntry>>, at: i64, out: &mut [f32]) {
    mix_with(p, lib, at, out, &mut |_, _| {});
}

/// One meter reading. LUFS and dBTP, floored at −120 (silence).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
pub struct Level {
    pub momentary: f64,
    pub short_term: f64,
    /// True peak over the last ~1/15 s.
    pub true_peak: f64,
}

const FLOOR: f64 = -120.0;

impl Default for Level {
    fn default() -> Self {
        Level {
            momentary: FLOOR,
            short_term: FLOOR,
            true_peak: FLOOR,
        }
    }
}

/// Meters for the mixer panel: master and each strip (`None` = main track), post-fader.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
pub struct MeterSnapshot {
    pub master: Level,
    pub strips: Vec<(Option<Id>, Level)>,
}

struct Block {
    at: i64,
    master: Vec<f32>,
    strips: Vec<(Option<Id>, Vec<f32>)>,
}

struct Meters {
    tx: SyncSender<Block>,
    snap: Arc<Mutex<MeterSnapshot>>,
}

/// Meter publish period: 1/15 s.
const PUBLISH: usize = (RATE / 15) as usize;

static METERS: LazyLock<Meters> = LazyLock::new(|| {
    let (tx, rx) = sync_channel(16);
    let snap = Arc::new(Mutex::new(MeterSnapshot::default()));
    let s = snap.clone();
    let _ = std::thread::Builder::new()
        .name("meters".into())
        .spawn(move || meter_loop(&rx, &s));
    Meters { tx, snap }
});

/// Meter thread: ebur128 M/S/true peak per strip and master; resets on a playhead jump.
fn meter_loop(rx: &Receiver<Block>, snap: &Mutex<MeterSnapshot>) {
    type Ch = (loudness::LiveMeter, f64);
    let mut meters: HashMap<Option<Option<Id>>, Ch> = HashMap::new();
    let (mut next, mut frames) = (i64::MIN, 0usize);
    let feed = |m: &mut HashMap<_, Ch>, key, s: &[f32]| {
        let (lm, peak) = m
            .entry(key)
            .or_insert_with(|| (loudness::LiveMeter::new().expect("valid meter"), f64::MIN));
        *peak = peak.max(lm.add(s));
    };
    while let Ok(b) = rx.recv() {
        // A seek (not a dropped block) restarts the loudness windows.
        if b.at < next || b.at > next + RATE {
            meters.values_mut().for_each(|(m, _)| m.reset());
        }
        next = b.at + (b.master.len() / 2) as i64;
        frames += b.master.len() / 2;
        feed(&mut meters, None, &b.master);
        for (id, s) in &b.strips {
            feed(&mut meters, Some(*id), s);
        }
        if frames < PUBLISH {
            continue;
        }
        frames = 0;
        let mut level = |key| {
            meters
                .get_mut(&key)
                .map_or_else(Level::default, |(m, peak)| {
                    let (mo, st) = m.loudness();
                    let l = Level {
                        momentary: mo.max(FLOOR),
                        short_term: st.max(FLOOR),
                        true_peak: peak.max(FLOOR),
                    };
                    *peak = f64::MIN;
                    l
                })
        };
        let s = MeterSnapshot {
            master: level(None),
            strips: b
                .strips
                .iter()
                .map(|(id, _)| (*id, level(Some(*id))))
                .collect(),
        };
        *snap.lock().unwrap() = s;
    }
}

#[allow(
    dead_code,
    reason = "called by the S6 shell wiring (engine.rs, api.rs)"
)]
/// Playback mix: [`mix`], plus a copy of every strip and the master to the meter thread (never
/// blocks: blocks are dropped while the meter thread is behind).
pub fn mix_live(p: &Project, lib: &HashMap<Id, Arc<MediaEntry>>, at: i64, out: &mut [f32]) {
    let mut strips = Vec::new();
    mix_with(p, lib, at, out, &mut |id, s| strips.push((id, s.to_vec())));
    let _ = METERS.tx.try_send(Block {
        at,
        master: out.to_vec(),
        strips,
    });
}

#[allow(
    dead_code,
    reason = "called by the S6 shell wiring (engine.rs, api.rs)"
)]
/// Latest meter reading (updated ~15 times a second while [`mix_live`] runs).
pub fn meters() -> MeterSnapshot {
    METERS.snap.lock().unwrap().clone()
}

/// Normalise a stereo mix to `target` (D6): measure, gain, and when the gain would push the true
/// peak over the ceiling, a lookahead true-peak limiter. Re-measures and corrects until loudness
/// is within 0.1 LU and the true peak is under the ceiling (the limiter costs a little loudness).
pub fn normalize(buf: &mut [f32], target: LoudnessTarget) -> Result<(), ExportError> {
    let r = loudness::measure(buf, target)?;
    if !r.integrated_lufs.is_finite() {
        return Ok(()); // silence
    }
    if !r.needs_limiter {
        let g = loudness::db_to_linear(r.gain_db);
        buf.iter_mut().for_each(|s| *s *= g);
        return Ok(());
    }
    // ponytail: keeps a copy of the mix for the retries (export already holds it in memory).
    let orig = buf.to_vec();
    let (mut gain, mut ceiling) = (r.gain_db, target.true_peak_dbtp - 0.2);
    for _ in 0..6 {
        let g = loudness::db_to_linear(gain);
        buf.iter_mut().zip(&orig).for_each(|(o, s)| *o = s * g);
        limit(buf, loudness::db_to_linear(ceiling));
        let m = loudness::measure(buf, target)?;
        let (lu, over) = (
            target.target_lufs - m.integrated_lufs,
            m.true_peak_dbtp - target.true_peak_dbtp,
        );
        if lu.abs() < 0.1 && over <= 0.0 {
            break;
        }
        gain += lu;
        if over > 0.0 {
            ceiling -= over + 0.05;
        }
    }
    Ok(())
}

/// Lookahead (2 ms) true-peak limiter on stereo interleaved audio, offline: 4x-oversampled peak
/// detection, gain = sliding minimum of the needed gain over the lookahead, box-smoothed over
/// the same window (so it is fully down when the peak arrives), 50 ms exponential release.
fn limit(buf: &mut [f32], ceiling: f32) {
    const LOOK: usize = 96;
    let frames = buf.len() / 2;
    if frames == 0 {
        return;
    }
    let taps = sinc_taps();
    // Needed gain per frame from the 4x-interpolated peak between this frame and the next.
    let need: Vec<f32> = (0..frames)
        .map(|i| {
            let p = (0..2)
                .map(|c| true_peak_at(buf, i, c, &taps))
                .fold(0f32, f32::max);
            if p > ceiling { ceiling / p } else { 1.0 }
        })
        .collect();
    // Forward sliding minimum over [i, i + LOOK) (monotonic deque).
    let mut mins = vec![1f32; frames];
    let mut q: std::collections::VecDeque<usize> = std::collections::VecDeque::new();
    for j in (0..frames).rev() {
        while q.back().is_some_and(|&b| need[b] >= need[j]) {
            q.pop_back();
        }
        q.push_back(j);
        while q.front().is_some_and(|&f| f >= j + LOOK) {
            q.pop_front();
        }
        mins[j] = need[q[0]];
    }
    // Box average over (i - LOOK, i], then release.
    let rel = 1.0 - (-1.0f32 / (0.05 * RATE as f32)).exp();
    let (mut sum, mut env) = (0f64, 1f32);
    for i in 0..frames {
        sum += mins[i] as f64;
        if i >= LOOK {
            sum -= mins[i - LOOK] as f64;
        }
        // Before the start the window is padded with the first frame's gain.
        let pad = LOOK.saturating_sub(i + 1) as f64 * mins[0] as f64;
        let boxed = ((sum + pad) / LOOK as f64) as f32;
        env = boxed.min(env + (1.0 - env) * rel);
        buf[i * 2] *= env;
        buf[i * 2 + 1] *= env;
    }
}

const HALF: i64 = 8;

/// Hann-windowed sinc taps for the 1/4, 2/4 and 3/4 positions, for samples `i - 7 ..= i + 8`.
fn sinc_taps() -> [[f32; 16]; 3] {
    let mut t = [[0f32; 16]; 3];
    for (p, row) in t.iter_mut().enumerate() {
        let frac = (p + 1) as f32 / 4.0;
        for (n, w) in row.iter_mut().enumerate() {
            let d = std::f32::consts::PI * (frac - (n as i64 + 1 - HALF) as f32);
            *w = d.sin() / d * (0.5 + 0.5 * (d / HALF as f32).cos());
        }
    }
    t
}

/// Largest |x| of channel `c` over [i, i + 1] at 4x oversampling.
fn true_peak_at(buf: &[f32], i: usize, c: usize, taps: &[[f32; 16]; 3]) -> f32 {
    let frames = (buf.len() / 2) as i64;
    let x = |k: i64| {
        if (0..frames).contains(&k) {
            buf[k as usize * 2 + c]
        } else {
            0.0
        }
    };
    let i = i as i64;
    let mut peak = x(i).abs().max(x(i + 1).abs());
    for row in taps {
        let v: f32 = (0..16).map(|n| x(i + n + 1 - HALF) * row[n as usize]).sum();
        peak = peak.max(v.abs());
    }
    peak
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::{MediaEntry, Proxy};
    use editelier_core::{
        Command, FrameRate, Layer, MediaKind, MediaMeta, NewItem, Place, Session, Settings,
        TrackKind, Transition, TransitionKind,
    };

    /// An on-disk audio cache file holding `samples` (stereo interleaved).
    pub(crate) fn pcm(name: &str, samples: &[f32]) -> AudioPcm {
        AudioPcm::open(&pcm_file(name, samples)).unwrap()
    }

    fn pcm_file(name: &str, samples: &[f32]) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join("editelier-mix-tests");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!("{name}.pcm"));
        let bytes: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
        std::fs::write(&path, bytes).unwrap();
        path
    }

    fn entry(a: AudioPcm) -> MediaEntry {
        MediaEntry {
            path: "m.wav".into(),
            probe: editelier_media::ProbeInfo {
                path: "m.wav".into(),
                kind: editelier_media::MediaKind::Audio,
                container: String::new(),
                duration_us: None,
                video: vec![],
                audio: vec![],
                image: None,
            },
            index: None,
            color: editelier_render::SourceColor::from_tags(None, None, 1080),
            thumb: None,
            proxy: Proxy::None,
            audio: Some(Arc::new(a)),
            speeds: HashMap::new(),
        }
    }

    const FPS: FrameRate = FrameRate::FPS_30;
    const SEC: i64 = TICKS_PER_SECOND;

    fn session() -> Session {
        Session::new(Project::new(Settings {
            fps: FPS,
            ..Settings::default()
        }))
    }

    fn ok(s: &mut Session, c: Command) -> Option<Id> {
        s.execute(&c).unwrap()
    }

    fn media(s: &mut Session, kind: MediaKind, secs: i64) -> Id {
        let meta = MediaMeta {
            kind,
            duration: Tick(secs * SEC),
            fps: (kind == MediaKind::Video).then_some(FPS),
            is_vfr: false,
            has_audio: true,
        };
        ok(
            s,
            Command::AddMedia {
                path: format!("m{}.wav", s.project().next_id),
                meta,
            },
        )
        .unwrap()
    }

    fn audio_track(s: &mut Session, m: Id, secs: i64) -> Id {
        let tr = ok(
            s,
            Command::AddTrack {
                kind: TrackKind::Audio,
                name: None,
                index: None,
            },
        )
        .unwrap();
        ok(
            s,
            Command::AddItem {
                track: tr,
                at: Place::Abs(Tick::ZERO),
                item: NewItem::Media {
                    media: m,
                    source_in: Tick::ZERO,
                    source_out: Tick(secs * SEC),
                },
            },
        );
        tr
    }

    fn set_mix(s: &mut Session, track: Option<Id>, pan: f32, mute: bool, solo: bool) {
        let mix = Strip {
            gain_db: 0.0,
            pan,
            mute,
            solo,
        };
        ok(
            s,
            Command::SetTrackMix {
                track,
                mix,
                drag: None,
            },
        );
    }

    fn constant(name: &str, (l, r): (f32, f32), secs: usize) -> AudioPcm {
        pcm(name, &[l, r].repeat(48_000 * secs))
    }

    fn check_normalized(buf: &[f32]) {
        let m = loudness::measure(buf, loudness::SOCIAL).unwrap();
        eprintln!("normalized: {m:?}");
        assert!((m.integrated_lufs + 14.0).abs() <= 0.5, "{m:?}");
        assert!(m.true_peak_dbtp <= -1.0, "{m:?}");
    }

    #[test]
    fn limiter_holds_the_ceiling() {
        // Decaying 3 kHz bursts at 4x the ceiling, the first one at sample 0.
        let mut buf: Vec<f32> = (0..48_000)
            .flat_map(|i| {
                let t = i as f32 / 48_000.0;
                let s =
                    2.0 * (-200.0 * (t % 0.5)).exp() * (t * 3000.0 * std::f32::consts::TAU).sin();
                [s, s]
            })
            .collect();
        limit(&mut buf, 0.5);
        let peak = buf.iter().fold(0f32, |a, b| a.max(b.abs()));
        assert!(peak <= 0.5, "{peak}");
    }

    #[test]
    fn limiter_reaches_target_on_peaky_audio() {
        // Quiet bed plus full-scale clicks: plain gain to -14 LUFS would clip by several dB.
        let mut buf: Vec<f32> = (0..48_000 * 6)
            .flat_map(|i| {
                let t = i as f32 / 48_000.0;
                let click = (-200.0 * (t % 0.5)).exp() * (t * 3000.0 * std::f32::consts::TAU).sin();
                let s = 0.05 * (t * 220.0 * std::f32::consts::TAU).sin() + 0.95 * click;
                [s, s]
            })
            .collect();
        let before = loudness::measure(&buf, loudness::SOCIAL).unwrap();
        assert!(before.needs_limiter, "{before:?}");
        normalize(&mut buf, loudness::SOCIAL).unwrap();
        check_normalized(&buf);
    }

    #[test]
    fn loud_peaky_fixture_normalizes() {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../test-media/loud_peaky_44k.wav");
        let Ok(tools) = editelier_media::Tools::locate() else {
            return eprintln!("SKIP: no FFmpeg helper");
        };
        if !p.is_file() {
            return eprintln!(
                "SKIP: {} missing; run scripts/make-test-media.ps1",
                p.display()
            );
        }
        let info = editelier_media::probe(&tools, &p).unwrap();
        let a = editelier_media::win::decode_audio(&tools, &p, &info.audio[0]).unwrap();
        assert_eq!((a.sample_rate, a.channels), (48_000, 2));
        let mut buf = a.samples;
        assert!(
            loudness::measure(&buf, loudness::SOCIAL)
                .unwrap()
                .needs_limiter
        );
        normalize(&mut buf, loudness::SOCIAL).unwrap();
        check_normalized(&buf);
    }

    #[test]
    fn music_gain_and_fades() {
        let mut s = session();
        let sec = Tick(SEC);
        let id = media(&mut s, MediaKind::Audio, 4);
        let m = ok(
            &mut s,
            Command::AddMusic {
                media: id,
                start: sec,
                source_in: Tick::ZERO,
                source_out: Tick(sec.0 * 2),
            },
        )
        .unwrap();
        ok(
            &mut s,
            Command::SetMusicGain {
                id: m,
                gain_db: -6.0206,
                fade_in: sec,
                fade_out: Tick::ZERO,
                drag: None,
            },
        );
        ok(
            &mut s,
            Command::SetMasterGain {
                gain_db: 6.0206,
                drag: None,
            },
        );
        let lib = HashMap::from([(id, Arc::new(entry(constant("gain", (1.0, 1.0), 4))))]);
        let mut out = vec![0.0; 48_000 * 4 * 2];
        mix(s.project(), &lib, 0, &mut out);
        // Centre pan is unity; master +6 dB undoes the clip's -6 dB, applied once.
        assert_eq!(out[0], 0.0); // before the clip
        let at = |sample: usize| out[sample * 2];
        assert!((at(48_000 + 24_000) - 0.5).abs() < 1e-3); // half way up the fade
        assert!((at(48_000 * 2 + 10) - 1.0).abs() < 1e-3);
        assert_eq!(at(48_000 * 3 + 1), 0.0); // after the clip
    }

    #[test]
    fn pan_law_mute_and_solo() {
        let mut s = session();
        let m = media(&mut s, MediaKind::Audio, 2);
        let a = audio_track(&mut s, m, 1);
        let b = audio_track(&mut s, m, 1);
        let lib = HashMap::from([(m, Arc::new(entry(constant("pan", (1.0, 1.0), 2))))]);
        let run = |s: &Session| {
            let mut out = vec![0f32; 4800 * 2];
            let mut taps: HashMap<Option<Id>, Vec<f32>> = HashMap::new();
            mix_with(s.project(), &lib, 0, &mut out, &mut |id, x| {
                taps.insert(id, x.to_vec());
            });
            (out, taps)
        };
        // Muted strip: exact zero; centre pan is unity on both sides.
        set_mix(&mut s, Some(b), 0.0, true, false);
        let (out, taps) = run(&s);
        assert!(taps[&Some(b)].iter().all(|&x| x == 0.0));
        assert!(out.iter().all(|&x| (x - 1.0).abs() < 1e-6), "{}", out[0]);

        // Hard left.
        set_mix(&mut s, Some(a), -1.0, false, false);
        let (out, _) = run(&s);
        assert!(
            (out[0] - 1.0).abs() < 1e-6 && out[1].abs() < 1e-6,
            "{out:?}"
        );

        // Solo b (unmuted): a is silent, b alone at centre.
        set_mix(&mut s, Some(b), 0.0, false, true);
        let (out, taps) = run(&s);
        assert!(taps[&Some(a)].iter().all(|&x| x == 0.0));
        assert!((out[0] - 1.0).abs() < 1e-6 && (out[1] - 1.0).abs() < 1e-6);
    }

    #[test]
    fn balance_law_centre_left_right() {
        assert_eq!(balance(0.0), (1.0, 1.0));
        assert_eq!(balance(-1.0), (1.0, 0.0));
        assert_eq!(balance(1.0), (0.0, 1.0));
        assert_eq!(balance(0.5), (0.5, 1.0));
    }

    #[test]
    fn transition_crossfade_is_equal_power() {
        let mut s = session();
        let (ma, mb) = (
            media(&mut s, MediaKind::Video, 10),
            media(&mut s, MediaKind::Video, 10),
        );
        let f = |n| FPS.tick_of(n);
        let a = ok(
            &mut s,
            Command::InsertClip {
                media: ma,
                source_in: f(0),
                source_out: f(60),
                index: None,
            },
        )
        .unwrap();
        ok(
            &mut s,
            Command::InsertClip {
                media: mb,
                source_in: f(60),
                source_out: f(120),
                index: None,
            },
        );
        ok(
            &mut s,
            Command::SetTransition {
                clip: a,
                transition: Some(Transition {
                    kind: TransitionKind::Dissolve,
                    duration: f(10),
                    ease: Default::default(),
                }),
                drag: None,
            },
        );
        // Outgoing sound is left only, incoming right only.
        let lib = HashMap::from([
            (ma, Arc::new(entry(constant("xa", (1.0, 0.0), 10)))),
            (mb, Arc::new(entry(constant("xb", (0.0, 1.0), 10)))),
        ]);
        let mut out = vec![0f32; 48_000 * 4 * 2];
        mix(s.project(), &lib, 0, &mut out);
        let (from, to) = (96_000 - 8_000, 96_000 + 8_000);
        let at = |k: usize| (out[k * 2], out[k * 2 + 1]);
        assert_eq!(at(from - 1), (1.0, 0.0));
        assert_eq!(at(to), (0.0, 1.0));
        for k in (from..to).step_by(97) {
            let (l, r) = at(k);
            assert!((l * l + r * r - 1.0).abs() < 4e-3, "{k}: {l} {r}");
        }
        let (l, r) = at(96_000);
        assert!((l - r).abs() < 2e-3, "equal at the cut: {l} {r}");
    }

    /// First timeline sample within 50 ms of `k` where the left channel passes 0.05.
    fn onset_near(out: &[f32], k: i64) -> Option<i64> {
        (k - 2400..k + 2400)
            .filter(|&i| i >= 0 && (i as usize) < out.len() / 2)
            .find(|&i| out[i as usize * 2].abs() > 0.05)
    }

    #[test]
    fn speed_keeps_av_sync_over_60s_at_1_5x() {
        // At num/den (1.5x and 0.75x): a 90 s source with a 10 ms 1 kHz sync pulse every
        // num/den s, so the pulses start on each timeline second.
        let tools = editelier_media::Tools::locate().ok();
        for (num, den) in [(3u32, 2u32), (3, 4)] {
            let (n, d) = (i64::from(num), i64::from(den));
            let mut src = vec![0f32; 48_000 * 90 * 2];
            for m in 0..60 {
                let at = (m * 48_000 * n / d) as usize;
                for i in 0..480 {
                    let x = 0.5 * (i as f32 * 1000.0 * std::f32::consts::TAU / 48_000.0).sin();
                    src[(at + i) * 2] = x;
                    src[(at + i) * 2 + 1] = x;
                }
            }
            let file = pcm_file(&format!("pulses{num}-{den}"), &src);
            drop(src);
            let mut s = session();
            let id = media(&mut s, MediaKind::Video, 90);
            let c = ok(
                &mut s,
                Command::InsertClip {
                    media: id,
                    source_in: Tick::ZERO,
                    source_out: Tick(60 * SEC * n / d),
                    index: None,
                },
            )
            .unwrap();
            for keep_pitch in [false, true] {
                ok(
                    &mut s,
                    Command::SetSpeed {
                        id: c,
                        num,
                        den,
                        keep_pitch,
                    },
                );
                let p = s.project();
                assert_eq!(p.duration(), Tick(60 * SEC));
                let mut e = entry(AudioPcm::open(&file).unwrap());
                let mut variants = vec![("fallback", e.clone())];
                if keep_pitch && tools.is_none() {
                    eprintln!("SKIP keep-pitch: no FFmpeg helper");
                } else {
                    let dst = file.with_extension(format!("x{num}-{den}{keep_pitch}.pcm"));
                    let t = tools.clone().unwrap_or_else(|| {
                        editelier_media::Tools::in_dir(std::path::Path::new("."))
                    });
                    editelier_media::speed_pcm(&t, &file, &dst, (num, den), keep_pitch).unwrap();
                    let v = AudioPcm::open(&dst).unwrap();
                    let want = 48_000 * 90 * d / n;
                    assert!((v.frames - want).abs() <= 1, "{}", v.frames);
                    e.speeds.insert((num, den, keep_pitch), Arc::new(v));
                    variants.push(("rendered", e));
                }
                for (what, e) in variants {
                    if what == "fallback" && keep_pitch {
                        continue; // the fallback is varispeed only
                    }
                    let lib = HashMap::from([(id, Arc::new(e))]);
                    let mut out = vec![0f32; 48_000 * 60 * 2];
                    mix(p, &lib, 0, &mut out);
                    // A-CUT-09: every pulse <= 1 ms for varispeed. Keep-pitch (atempo, WSOLA)
                    // is compensated to <= 1 ms on average over the 60 s; each onset keeps
                    // WSOLA's own jitter of about a quarter window (see ACCEPTANCE.md).
                    let tol = if keep_pitch { 720 } else { 48 };
                    let mut sum = 0;
                    for m in 0..60i64 {
                        let k = m * 48_000;
                        let got = onset_near(&out, k);
                        assert!(
                            got.is_some_and(|g| (g - k).abs() <= tol),
                            "{what} {num}/{den} keep_pitch={keep_pitch}: pulse {m} at {got:?}, want {k}"
                        );
                        sum += got.unwrap() - k;
                        // The picture shows the click's source frame, floor(k r), at the same time.
                        let v = p.layers_at(Tick(m * SEC));
                        assert!(
                            matches!(v[0], Layer::Video { source_time, .. } if source_time == Tick(m * 30 * n / d * (SEC / 30)))
                        );
                    }
                    let mean = sum as f64 / 60.0;
                    eprintln!("{what} {num}/{den} keep_pitch={keep_pitch}: mean {mean} samples");
                    assert!(mean.abs() <= 48.0, "{what} {num}/{den}: mean offset {mean}");
                }
            }
        }
    }

    /// Integrated loudness and true peak from the oracle ffmpeg (`ebur128=peak=true`).
    fn oracle_loudness(file: &std::path::Path) -> Option<(f64, f64)> {
        let exe = std::env::var("EDITELIER_ORACLE_FFMPEG").unwrap_or_else(|_| "ffmpeg".into());
        let out = std::process::Command::new(exe)
            .args(["-hide_banner", "-nostats", "-f", "f32le", "-ar", "48000"])
            .args(["-ac", "2", "-i"])
            .arg(file)
            .args(["-af", "ebur128=peak=true", "-f", "null", "-"])
            .output()
            .ok()?;
        let err = String::from_utf8_lossy(&out.stderr);
        let summary = &err[err.rfind("Summary:")?..];
        let num = |key: &str| -> Option<f64> {
            let at = summary.find(key)? + key.len();
            summary[at..].split_whitespace().next()?.parse().ok()
        };
        Some((num("I:")?, num("Peak:")?))
    }

    #[test]
    fn three_track_mix_exports_at_social_and_broadcast_loudness() {
        // Main clip sound (solo), voice (solo, panned), music (muted).
        let tone = |hz: f32, amp: f32, wobble: f32| -> Vec<f32> {
            (0..48_000 * 10)
                .flat_map(|i| {
                    let t = i as f32 / 48_000.0;
                    let env = 1.0 + wobble * (t * 3.0 * std::f32::consts::TAU).sin();
                    let x = amp * env * (t * hz * std::f32::consts::TAU).sin();
                    [x, x]
                })
                .collect()
        };
        let mut s = session();
        let (main, voice, music) = (
            media(&mut s, MediaKind::Video, 10),
            media(&mut s, MediaKind::Audio, 10),
            media(&mut s, MediaKind::Audio, 10),
        );
        ok(
            &mut s,
            Command::InsertClip {
                media: main,
                source_in: Tick::ZERO,
                source_out: Tick(10 * SEC),
                index: None,
            },
        );
        let tv = audio_track(&mut s, voice, 10);
        let tm = audio_track(&mut s, music, 10);
        set_mix(&mut s, None, 0.0, false, true);
        set_mix(&mut s, Some(tv), 0.4, false, true);
        set_mix(&mut s, Some(tm), 0.0, true, false);
        let lib = HashMap::from([
            (
                main,
                Arc::new(entry(pcm("l-main", &tone(1000.0, 0.05, 0.0)))),
            ),
            (
                voice,
                Arc::new(entry(pcm("l-voice", &tone(440.0, 0.1, 0.5)))),
            ),
            (
                music,
                Arc::new(entry(pcm("l-music", &tone(220.0, 0.9, 0.0)))),
            ),
        ]);
        let mut mixed = vec![0f32; 48_000 * 10 * 2];
        let mut music_tap = Vec::new();
        mix_with(s.project(), &lib, 0, &mut mixed, &mut |id, x| {
            if id == Some(tm) {
                music_tap = x.to_vec();
            }
        });
        assert!(music_tap.iter().all(|&x| x == 0.0), "muted strip is silent");
        for (name, target) in [
            ("social", loudness::SOCIAL),
            ("broadcast", loudness::BROADCAST),
        ] {
            let mut buf = mixed.clone();
            normalize(&mut buf, target).unwrap();
            let file = pcm_file(&format!("export-{name}"), &buf);
            let Some((i, tp)) = oracle_loudness(&file) else {
                return eprintln!("SKIP: no oracle ffmpeg with ebur128");
            };
            eprintln!("{name}: {i} LUFS, {tp} dBTP");
            assert!((i - target.target_lufs).abs() <= 0.5, "{name}: {i} LUFS");
            assert!(tp <= target.true_peak_dbtp, "{name}: {tp} dBTP");
        }
    }

    #[test]
    fn live_meters_publish_per_strip_and_master() {
        let mut s = session();
        let m = media(&mut s, MediaKind::Audio, 2);
        let tr = audio_track(&mut s, m, 2);
        let tone: Vec<f32> = (0..96_000)
            .flat_map(|i| {
                let x = 0.1 * (i as f32 * 1000.0 * std::f32::consts::TAU / 48_000.0).sin();
                [x, x]
            })
            .collect();
        let lib = HashMap::from([(m, Arc::new(entry(pcm("meter", &tone))))]);
        let mut out = vec![0f32; 960];
        for b in 0..100 {
            mix_live(s.project(), &lib, b * 480, &mut out);
        }
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let snap = loop {
            let snap = meters();
            if snap.master.momentary > FLOOR || std::time::Instant::now() > deadline {
                break snap;
            }
            std::thread::yield_now();
        };
        let strip = snap
            .strips
            .iter()
            .find(|(id, _)| *id == Some(tr))
            .unwrap()
            .1;
        assert!(snap.master.momentary > -40.0, "{snap:?}");
        assert!(
            (strip.momentary - snap.master.momentary).abs() < 0.1,
            "{snap:?}"
        );
        assert!(
            (snap.master.true_peak + 20.0).abs() < 0.5, // 0.1 peak, centre pan is unity
            "{snap:?}"
        );
    }
}
