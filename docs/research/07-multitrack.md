# R07: Multi-track editing (M3)

Research for PLAN M3: multiple video/audio tracks (magnetic main + free tracks), mixer with R128 meters and loudness-normalised export, transitions, keyframes with easing, speed change, journaled autosave + crash reopen, AV1 + Opus export. Read-only study of our code at the M2 tip (v0.2.0) plus external docs, checked 2026-11-29. Licence rule: MIT/Apache/BSD reuse with attribution; GPL/AGPL study only (D19).

## 0. Where we start (our code)

- **Model** (`crates/editelier-core/src/model.rs`): `Timeline { main: Arc<Vec<Clip>>, titles: Arc<Vec<TitleClip>>, music: Arc<Vec<MusicClip>>, project_grade }`. Main clips have no start (start = sum of earlier durations, L222-229), "Speed is fixed at 1.0 in M1" (L73). `layers_at(t)` (L252-303) emits at most **one** `Layer::Video`, then titles, then music with a 0..1 fade.
- **Undo** (`session.rs`): CoW `Arc<Project>` snapshots, drag coalescing by `(label, drag)`. Every edit is a serde `Command` (`command.rs`, `deny_unknown_fields`, tagged `cmd`).
- **File** (`file.rs`): `FORMAT_VERSION = 2`, reads 1..=2 with `#[serde(default)]` fields; `next_id` repaired from ids on load.
- **Render** (`crates/editelier-render/src/lib.rs`): `Renderer` holds **one** `clip: Option<Clip>` slot (L341); `compose()` (L1156-1209) draws black, the one graded clip fitted, then title quads, all with one premultiplied quad pipeline into the f16 canvas.
- **Decode** (`src-tauri/src/engine.rs` L279, `export.rs` L164): both take the first `Layer::Video` only.
- **Audio** (`src-tauri/src/mix.rs`): 48 kHz stereo f32; main clip audio at unity, music with gain + linear fades; `normalize()` = measure, gain, 4x oversampled lookahead true-peak limiter, iterate to 0.1 LU. Social target only in `crates/editelier-export/src/loudness.rs` (L8-10).
- **Autosave** (`src-tauri/src/commands.rs` L490-506, L1098): full project JSON via `write_atomic` every 3 s when dirty, to app data `autosave/<id>`. No journal, no recovery prompt.
- **FFmpeg helper** (`packaging/ffmpeg-build.md` L44-54): encoders `ffv1,opus,flac,png,...`; no AV1 encoder, no `libopus`, no `atempo` filter. Raw frames already pipe into the helper for the FFV1 test path (`crates/editelier-media/tests/cut_lossless.rs` L119-172).
- **Deps:** `rubato = "5.1.0"` (media crate, FFT resampler, `lib.rs` L437-490), `ebur128 = "0.1"` (export crate), wgpu 30.0.2.

## 1. Data model

### Prior art (concepts only)
- **OTIO** (Apache-2.0): Timeline holds a top-level Stack of Tracks composited bottom to top; a Track is a sequence of Clip, Gap and Transition; Gap is transparent; a Transition blends two adjacent items with `in_offset`/`out_offset` and "does not make the track any shorter or longer"; offsets may not exceed the neighbours, and two transitions cannot sit back to back ([OTIO timeline structure](https://opentimelineio.readthedocs.io/en/latest/tutorials/otio-timeline-structure.html)). Speed is an effect, `LinearTimeWarp.time_scalar` (2.0 = double speed), which does not change the item duration ([OTIO serialized schema v0.16](https://github.com/AcademySoftwareFoundation/OpenTimelineIO/blob/v0.16.0/docs/tutorials/otio-serialized-schema.md)). Effect impact is "application specific" (structure page).
- **FilmCraft** (MIT/Apache): `Sequence { video_tracks, audio_tracks }`; `Track` has lock, sync lock, targeting, mute/solo/visible, items "sorted, never overlapping", plus `transitions: Vec<Transition>`; `TrackItem { start (sequence ticks), source_in (media ticks), duration, speed, link group, enabled }`; params are "constant value or keyframe track"; clip keyframes are in **media time** so trims never move them ([architecture.md §3](https://github.com/storytold/filmcraft/blob/2d1d1b6/docs/architecture.md)). No explicit gaps.
- **OpenCut** (MIT): per its docs, tracks are typed (video/audio/text), video tracks hold video + image elements and carry `isMain`, `muted`, `hidden` ([OpenCut timeline concepts](https://www.mintlify.com/OpenCut-app/OpenCut/concepts/timeline); source file not fetched, field names unverified).
- **Magnetic + connected clips** (concept): a magnetic primary storyline closes gaps and keeps connected clips in sync; a position mode suspends it ([Apple FCP guide](https://support.apple.com/guide/final-cut-pro/verb8fcfc133/12.0/mac/15.6)). R03 §3 already chose the hybrid: magnetic main + free tracks, attached items follow their anchor.

### Recommendation: format v3, extend, do not replace
Keep `main` as it is (implicit starts make ripple free, and A-CUT-01..07 already pass on it). Add free tracks whose items are **absolute** or **anchored** to a main clip; anchored starts resolve at query time, so a ripple edit on main rewrites nothing elsewhere (CoW stays one `Arc` per edited track).

```rust
pub struct Timeline {
    pub main: Arc<Vec<Clip>>,          // unchanged: magnetic, start = sum of durations
    pub main_mix: Strip,               // strip for main-track audio (v3)
    pub tracks: Arc<Vec<Arc<Track>>>,  // free tracks; video bottom to top, then audio
    pub master: Strip,                 // master gain only
    pub project_grade: Option<Grade>,
}
pub struct Track { id: Id, kind: TrackKind /* Video or Audio */, name: String,
                   items: Arc<Vec<Item>> /* sorted by resolved start, non-overlapping */,
                   hidden: bool, locked: bool, mix: Strip }
pub struct Item { id: Id, at: Place, body: Body }
pub enum Place { Abs(Tick), Anchor { clip: Id, offset: Tick } } // offset from the main clip start
pub enum Body { Clip(Clip), Title(TitleClip /* start moves into Item */), Audio(AudioClip) }
pub struct Clip { id, media, source_in, source_out, grade,   // as today, plus (serde default):
                  speed: Speed, anim: Anim, out: Option<Transition> /* main only: into next */,
                  audio: ClipAudio { gain_db: f32, mute: bool, fade_in: Tick, fade_out: Tick } }
pub struct Speed { num: u32, den: u32 /* rational, 1/1 default */, keep_pitch: bool, blend: bool }
pub struct Strip { gain_db: f32, pan: f32 /* -1..1 */, mute: bool, solo: bool }
```
- **Clip length** becomes `ceil_to_frame((source_out - source_in) * den / num)` in i128 ticks; everything that sums durations (`main_clips`, `duration`, the UI binary search) calls one `Clip::timeline_len()`.
- **Migration v2 to v3** (pure fn in `file.rs`, unit-tested): `titles` become one Video track "Titles" (`Place::Abs`), `music` one Audio track "Music" (`AudioClip` = today's `MusicClip` minus `start`); new fields default. v3 still reads v1/v2 and writes v3 only. UI lanes "titles/main/music" become "tracks above main / main / tracks below".
- **Anchors:** ripple delete of an anchor clip also deletes its anchored items in the same undo step (magnetic semantics; the UI names the count); Lift (Shift+Delete, R03) converts them to `Abs`. `Split` re-anchors items whose offset falls in the right half. Moving a main clip carries its anchored items.
- **Layers:** `layers_at(t)` returns all of them in z-order:
```rust
pub enum Layer<'a> {
    Video { clip: Id, media: Id, src: Tick, blend_next: Option<(Tick, f32)>, xf: Xf, opacity: f32 },
    Transition { a: VideoRef, b: VideoRef, kind: TransitionKind, progress: f32 },
    Title { title: &'a TitleClip, xf: Xf, opacity: f32 },
    Audio { clip: Id, media: Id, src: Tick, rate: (u32, u32), keep_pitch: bool, gain: f32, pan: f32, strip: Id },
}
```
  `Xf` = resolved position/scale/rotation (identity = today's `fit_rect`). Single-layer, identity-`Xf`, opacity-1 frames must take the M2 code path so A-COL-01 and every golden frame stay bit-identical.
- **Undo cost:** an edit on one free track clones `Vec<Arc<Track>>` (pointer copies) plus that track's `Arc<Vec<Item>>`; keyframe lists are `Arc<Vec<Key>>` inside `Param`, so a grade edit never copies keys.

## 2. Keyframes + easing

- **Representation:** per-parameter curves, FilmCraft's "constant or keyframe track" shape: `enum Param<T> { Fixed(T), Keys(Arc<Vec<Key<T>>>) }`, `Key { t: Tick /* media time */, v: T, ease: Ease /* segment to next key */ }`. Media time (as FilmCraft, §1) means trim and split never rewrite keys; keys outside `[source_in, source_out)` are kept but inactive.
- **Easing:** `enum Ease { Hold, Linear, In, Out, InOut, Bezier([f32; 4]) }`. Named presets use the CSS values: ease-in `(0.42,0,1,1)`, ease-out `(0,0,0.58,1)`, ease-in-out `(0.42,0,0.58,1)`; x control points must stay in [0,1] so the curve is a function of time; hold = a step ([CSS Easing 1](https://www.w3.org/TR/css-easing-1/)). Custom Bezier is in the model from day one; the UI ships presets first.
- **Evaluation:** at the frame's snapped tick (audio volume: per 64-sample block, linear within the block): binary-search the segment, `u = (t - k0.t) / (k1.t - k0.t)` in f64, solve Bezier x(s) = u (4 Newton steps, bisection fallback), lerp `v` by y(s). Pure core fn, deterministic, unit-tested against CSS reference points. Rotation lerps in degrees (no wrap), position in canvas units.
- **M3 animatable set:** position, scale, rotation, opacity (video, titles), volume (audio), optionally look strength. Keyframed speed (ramps) is out: constant speed only (§4).
- **UI conventions:** per-property diamond button in the inspector, "Add keyframe" Alt+K (R03 keymap table), diamonds on the selected clip in the timeline, right-click a diamond for Linear / Ease in / Ease out / Smooth / Hold with tiny curve icons; graph editor deferred. Bezier handles are the pro convention ([Adobe: Bezier interpolation](https://helpx.adobe.com/premiere/desktop/add-video-effects/control-effects-and-transitions-using-keyframes/control-effect-changes-using-bezier-keyframe-interpolation.html)); beginners pick by name, so presets come first.
- **Commands:** `set_key { item, param, t, value, ease }`, `delete_key`, `set_ease`, `set_param` (drag-coalesced like trims).

## 3. Transitions

- **Overlap vs boundary object:** OTIO models a transition as an object between two adjacent items that overlaps them using handles and leaves the track length unchanged (OTIO structure page). For a magnetic main track that is the right shape: store `Clip.out: Option<Transition { kind, duration, ease }>` on the outgoing clip, centred on the cut, taking `duration/2` of handle from each side. Track length and every frame outside the window stay identical, so frame-exact cuts survive.
- **Handles:** if a side lacks source handle, clamp the duration to the available handles (the UI shows the clamp; never silently freeze). Deleting or moving either clip drops the transition (one undo step). Free tracks: M3 uses opacity keyframes or per-item fade in/out; no item-to-item transitions there.
- **Kinds (M3):** Dissolve, Dip (to black or white), Wipe (angle, softness). `progress` at timeline frame k of N = `ease((k + 0.5) / N)`, so neither end frame is pure A or pure B and the sequence is symmetric.
- **GPU:** decode + grade both clips into two clip slots (grade before the compositor, D20), then one `fs_transition` pass reading both `out` textures (display-linear, premultiplied) into a scratch f16 texture that the compositor draws as one layer. Dissolve `mix(a, b, p)`; dip `p < 0.5 ? mix(a, c, 2p) : mix(c, b, 2p - 1)`; wipe `m = smoothstep(-s, s, dot(uv - 0.5, dir) - (p - 0.5) * span)`. Linear-light blending matches FilmCraft's linear compositor (R01 §3). A CPU reference fn backs golden parity tests (A-QUAL-03 thresholds).
- **Renderer change:** `clip: Option<Clip>` becomes `slots: Vec<Clip>` keyed by layer (preview cap 4 video layers on Iris Xe with proxies; measure); `compose(layers)` draws slot quads with `Xf` + opacity (one more uniform field on the quad pipeline), transition outputs, then titles.
- **Decode:** engine and export decode one frame per active video layer per timeline frame (decoders per media, already pooled in `Decoders`); a transition needs two decodes, frame blend one more.

## 4. Speed change

- **Model:** constant rational rate per clip (`Speed { num, den }`: 1/4, 1/2, 3/2, 2/1; custom 0.1x to 10x with `den <= 100`); reverse later. Rational keeps tick maths exact; OTIO `time_scalar` maps to `num/den` at M11.
- **Video frame selection:** source time at clip-local timeline tick d = `source_in + floor(d * num / den)`, then the existing D4 rule (CFR: snap to source frame; VFR: latest PTS <= t). Default **nearest** (sample-and-hold, frame-exact, cheap). Optional **frame blend** for slow motion: `blend_next = (next source frame, frac)` mixed in linear light in the compose pass (one extra decode). Optical flow is out of scope.
- **Frame-exact cuts:** clip timeline length is frame-snapped (`ceil_to_frame`); splits land on timeline frames and convert back to source time by the inverse rational (i128, no overflow at 254,016,000,000 ticks/s). A split of a sped clip gives two clips whose concatenated frames equal the unsplit clip (test).
- **Audio, varispeed (pitch follows speed):** **rubato** 5.1.0, MIT OR Apache-2.0 ([crates.io](https://crates.io/crates/rubato)). Our current `Fft` resampler is fixed-ratio; for arbitrary rates use `Async::new_sinc` (defaults: sinc length 256, BlackmanHarris2, cubic interpolation; Fft-level quality, more CPU); `Async::new_poly` is fast but has no anti-aliasing ([rubato docs](https://docs.rs/rubato/latest/rubato/)). `set_resample_ratio` (Adjustable trait) exists for ramps later (same page).
- **Audio, keep pitch (default on):** rubato does not time-stretch. Rubber Band is GPL in FFmpeg's own list (`librubberband` needs `--enable-gpl`, [FFmpeg LICENSE.md](https://github.com/FFmpeg/FFmpeg/blob/master/LICENSE.md)): excluded. FFmpeg's `atempo` filter is LGPL-2.1+ WSOLA, tempo 0.5 to 100 per instance (chain two for 0.25x) ([af_atempo.c](https://github.com/FFmpeg/FFmpeg/blob/master/libavfilter/af_atempo.c)). Add `atempo` to our helper's filter list and pre-render `(media, rate, keep_pitch)` into the existing audio cache in the background (like waveforms); playback and export read the same samples (preview = export) and the cpal callback stays cheap. Until the render lands, play varispeed via rubato.

## 5. Audio mixer + meters

- **Strips:** one per free track, one for main-track audio, one master: `gain_db` (-96..+12), `pan` (-1..1), `mute`, `solo`. Order per item: clip gain x fades x volume keys, then strip gain, pan, sum, master gain. Pan is constant-power (-3 dB at centre for mono; stereo sources use balance), the law FilmCraft uses ([architecture.md §5.1](https://github.com/storytold/filmcraft/blob/2d1d1b6/docs/architecture.md)). Solo: if any strip is soloed, the others are muted (no solo-safe or buses in M3).
- **Where:** `mix::mix` keeps its block shape, iterating `Layer::Audio` (or the tracks directly) instead of `main` + `music`; still 48 kHz stereo f32 (D6).
- **Meters:** `ebur128` 0.1.11, MIT ([crates.io](https://crates.io/crates/ebur128)). Live meters use only `Mode::M | Mode::S | Mode::SAMPLE_PEAK` (momentary, short-term, peak); the docs advise the fewest modes for speed; `TRUE_PEAK` and `I` are for export ([Mode docs](https://docs.rs/ebur128/latest/ebur128/struct.Mode.html)). Per strip: sample peak + RMS in the mix loop (cheap); master: ebur128 on a meter thread fed by a lock-free ring from the cpal callback (never measure inside the callback). Emit at ~30 Hz with the existing `playhead` event.
- **Export normalise:** existing two-pass `normalize()`, run on the master after the full multitrack mix; add the **Broadcast** target -23 LUFS / -1 dBTP next to Social (D6; [EBU R 128](https://tech.ebu.ch/publications/r128)).

## 6. Journaled autosave + crash reopen

- **Format:** `autosave/<doc>.journal`, JSON Lines. Line 1 header `{"journal":1,"format":3,"base":"<doc>.base.json","base_sha256":"..."}`; then one line per state change: `{"seq":n,"op":"do","cmd":{...}}`, `{"seq":n,"op":"undo"}`, `{"seq":n,"op":"redo"}`, each with a CRC-32 of its body; a final `{"op":"closed"}` on clean close. Commands are already pure, serde, frame-snapped and carry probed `meta` (no re-probe on replay), so replay through `Session::execute` / `undo` / `redo` rebuilds the **same project and the same undo history**.
- **Coalescing:** journal every command as executed (with its `drag` id); replay coalesces exactly as live. A 60 Hz strength drag writes ~60 short lines/s: fine for an append.
- **Durability cadence:** append each line at once (the OS buffer survives an app crash, not a power cut); `File::sync_data` (FlushFileBuffers on Windows) at most once per second while dirty, and always before export, close and window blur. Microsoft notes FlushFileBuffers after every write is inefficient ([FlushFileBuffers](https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-flushfilebuffers); [Rust sync_data](https://doc.rust-lang.org/std/fs/struct.File.html#method.sync_data)). Worst case after power loss: about 1 s of edits.
- **Compaction:** the existing 3 s autosave becomes the checkpoint: write the base snapshot atomically (existing `write_atomic`), then start a new journal whose header names it; delete the old journal after the rename. Force a checkpoint at ~10k lines.
- **Recovery:** on launch, a journal without `closed` means a crash. Load the base, replay lines until the first bad CRC, parse error or `execute` error (torn tail ignored), open the project, show one banner: "Recovered your edit from 14:02 (last change: Split). [Dismiss] [Open last saved instead]". Missing media goes to the existing relink flow. The journal is untrusted file input: size cap, strict serde (`deny_unknown_fields` already), same validation as live commands, path checks at the app layer; run `security-review` (CLAUDE.md file-input rule).
- **Prior art:** R03 lost-work section (journal every edit, reopen with a one-line banner); FilmCraft journals each executed command and saves atomically by temp file + rename ([architecture.md §4](https://github.com/storytold/filmcraft/blob/2d1d1b6/docs/architecture.md)).

## 7. AV1 + Opus export

- **Hardware on the test laptop: none.** Intel's oneVPL encode table for 11th-13th gen Core (Iris Xe; the i5-1335U is 13th gen) lists AVC, MPEG-2, MJPEG, HEVC and VP9, no AV1; AV1 encode is listed for Arc A-series ([Intel media capabilities](https://www.intel.com/content/www/us/en/docs/onevpl/developer-reference-media-intel-hardware/1-1/details.html)). Windows added D3D12 AV1 encode in Windows 11 24H2 for drivers that expose it ([Microsoft Learn](https://learn.microsoft.com/windows-hardware/drivers/display/video-encoding-d3d12-av1)); no Microsoft software AV1 encoder MFT was found. FFmpeg has an MF AV1 wrapper patch ([ffmpeg-devel 2024-10](https://ffmpeg.org/pipermail/ffmpeg-devel/2024-October/334433.html)) and QSV/NVENC AV1 sections in its docs ([ffmpeg-codecs](https://ffmpeg.org/ffmpeg-codecs.html)). AMD desktop (Jan 2027) AV1 via AMF/MF: verify on that machine.
- **Software encoders (licences):** SVT-AV1 is BSD-3-Clause-Clear + AOMedia Patent License 1.0 since v0.9 ([Debian copyright](https://metadata.ftp-master.debian.org/changelogs/main/s/svt-av1/testing_copyright), [PATENTS.md](https://aomedia.googlesource.com/aom/+show/HEAD/third_party/SVT-AV1/PATENTS.md)); presets 0-13, higher = faster ([FFmpeg AV1 wiki](https://trac.ffmpeg.org/wiki/Encode/AV1)); 4.0 shipped Jan 2026 ([Phoronix](https://phoronix.com/news/SVT-AV1-4.0)). rav1e 0.8.1 is BSD-2-Clause ([crates.io](https://crates.io/crates/rav1e)). libaom is BSD-2 + the AOM patent licence ([AOM licence](https://aomedia.org/license/)). None is on FFmpeg's GPL, version3 or nonfree lists ([FFmpeg LICENSE.md](https://github.com/FFmpeg/FFmpeg/blob/master/LICENSE.md)), so all fit our LGPL build; BtbN has build scripts for svtav1, aom, rav1e and libopus ([scripts.d](https://github.com/BtbN/FFmpeg-Builds/tree/master/scripts.d)).
- **Opus:** libopus is three-clause BSD with royalty-free patent grants from Xiph, Broadcom and Microsoft ([opus-codec.org/license](https://opus-codec.org/license/)). FFmpeg's native `opus` encoder "only implements the CELT part" and its quality "is usually worse and at best is equal to the libopus encoder" ([ffmpeg-codecs](https://ffmpeg.org/ffmpeg-codecs.html)), so build `--enable-libopus` and use it.
- **Container:** MP4. FFmpeg marked Opus-in-MP4 stable in 2020 ([ffmpeg-cvslog](https://lists.mplayerhq.hu/pipermail/ffmpeg-cvslog/2020-March/121363.html)); AV1 has an ISOBMFF binding ([AV1-ISOBMFF](https://aomediacodec.github.io/av1-isobmff/)). Same A-QUAL-07 rules (zero PTS, moov first, closed GOP, BT.709 limited). Optional `.mkv` later.
- **Patent stance:** AV1 is royalty-free under the AOM licence ([AOM statement](https://aomedia.org/press%20releases/the-alliance-for-open-media-statement/)); Sisvel runs an AV1 pool aimed at consumer devices ([Sisvel AV1](https://sisvel.com/licensing-programmes/audio-and-video-coding-decoding/video-coding-platform-av1)). We ship a software encoder library, not a device; record it in `docs/LEGAL-REVIEW.md` as residual risk, same posture as D3.
- **Recommendation:** add `--enable-libsvtav1 --enable-libopus`, encoders `libsvtav1,libopus` and filter `atempo` to our LGPL helper build (libraries static inside the LGPL DLLs, notices into `LICENSE.txt`, tarballs into the release source archive, rerun A-LEGAL-01). Export path: render NV12 on the GPU as today, pipe raw frames + f32le audio to `ffmpeg.exe` (as the FFV1 test path, `cut_lossless.rs`), `-c:v libsvtav1 -preset 8..10 -crf ~30 -g <2 s> -c:a libopus -b:a 160k`, mux MP4. Encoder enumeration later prefers a hardware AV1 MFT where present (AMD, Arc), else SVT-AV1. rav1e and aom are not needed. Set an AV1 A-PERF threshold after a measured laptop run (no published number found).

## 8. Step split (at most 2 builders in parallel)

| Step | Scope | Folders owned | Depends on |
|---|---|---|---|
| **S1 Core v3** | `Track/Item/Place/Strip/Speed/Anim/Param/Ease/Transition` types, v2 to v3 migration, `layers_at` for all layers (anchors, speed, keys, transition progress), commands (`add_track`, `place_item`, `move_item`, `trim_item`, `connect`, `lift`, `set_speed`, `set_key`, `set_transition`, `set_strip`, ...), A-CUT-06 fuzz over the new commands | `crates/editelier-core/` except `session.rs` | none; record D26 (model contract) first |
| **S5 AV1/Opus** | FFmpeg build flags (libsvtav1, libopus, atempo), `VideoCodec::Av1`, AV1/Opus presets + Broadcast loudness preset, helper-pipe encoder, A-QUAL-07 AV1 rows, THIRD_PARTY + LEGAL-REVIEW | `packaging/`, `crates/editelier-export/`, new `src-tauri/src/export_ffmpeg.rs` | none (parallel with S1) |
| **S2 Journal** | journal writer/reader, checkpoints, replay, recovery banner, torn-tail fuzz | `crates/editelier-core/src/session.rs`, new `src-tauri/src/journal.rs`, autosave part of `src-tauri/src/commands.rs`, banner in `ui/src/` | S1 merged (journals v3 commands) |
| **S3 Compose** | renderer slots, `Xf`/opacity quads, `fs_transition` (dissolve/dip/wipe), frame blend, CPU references + goldens; multi-layer decode in engine and export | `crates/editelier-render/`, `src-tauri/src/{engine.rs,export.rs,preview.rs}` | S1 (parallel with S2) |
| **S4 Mixer** | strips, pan, solo, `Layer::Audio` mix, rubato `Async` varispeed, atempo pre-render into the audio cache, meter thread + event | `src-tauri/src/{mix.rs,measure.rs,library.rs}`, `crates/editelier-media/` | S1, S5 (atempo in the build) |
| **S6 UI** | multi-track timeline (lanes above/below main, anchor links), inspector keyframes + ease menu, transition picker on cuts, speed dialog (Ctrl+R), mixer panel + meters | `ui/src/`, `src-tauri/src/api.rs` | S1; mixer panel after S4 API (parallel with S4, which stays out of `ui/`) |

Waves: (S1 + S5), then (S2 + S3), then (S4 + S6). Each step runs only the checks its folders touch; the milestone run comes last.

## 9. Proposed ACCEPTANCE rows

| Id | Check | Pass |
|---|---|---|
| A-CUT-08 | Multitrack + transitions: main 3 clips (F-cfr30 counter) + anchored V2 B-roll + free V3 + title track; dissolve and wipe on two cuts; then ripple delete clip 2 and undo | frames outside transition windows: decoded-stage framemd5 per layer = ffmpeg reference cut (100 %); single-layer frames bit-identical to the M2 path; adding a transition changes neither frame count nor track length; anchored items move by exactly the deleted ticks, free items by 0; transition frames vs CPU reference within A-QUAL-03 thresholds; progress at frame k = ease((k+0.5)/N) |
| A-CUT-09 | Speed: F-cfr30 counter + 1 kHz tone with sync pulses at 1/4, 1/2, 3/2, 2, 4x, nearest mode; split a 1/2x clip at 5 random frames | shown source frame at clip frame k = floor(k*r) for 100 % of frames; clip length = ceil(src_frames / r) frames; split halves concatenate to the unsplit frame list; audio samples = round(src_samples / r) +- 1; A/V pulse offset <= 1 ms at start and end of 60 s; keep-pitch tone 1 kHz +- 1 %, varispeed tone r kHz +- 1 % |
| A-QUAL-06 | Loudness (oracle ffmpeg `ebur128=peak=true`) on a 3-track mix (voice, music, main audio; one pan, one mute, one solo) | Social -14 +- 0.5 LUFS and Broadcast -23 +- 0.5 LUFS, TP <= -1.0 dBTP both; muted strip contributes exact zero; centre-panned mono -3.0 +- 0.1 dB per side; live momentary/short-term meter within +- 0.5 LU of oracle on a steady -20 LUFS tone |
| A-QUAL-07 (AV1 rows) | AV1 + Opus preset exports | ffprobe `av1` + `opus` 48 kHz stereo in MP4, zero-based PTS, moov first, BT.709 tags; A-QUAL-01 VMAF thresholds |
| A-UI-07 | Scripted 200-command session; `TerminateProcess` at 10 random points; relaunch | reopens with the banner shown once; project JSON = state after the last journal line synced before the kill (<= 1 s of edits lost); undo history replays to the same labels; a journal cut at every byte of its last line recovers the previous state and never panics |
| A-PERF-10 (new) | 1080p30 preview: 2 video layers + dissolve + title, proxies, 60 s | 0 dropped frames, render p95 <= 16 ms (A-PERF-01 rule) |

## Summary
1. Keep the magnetic `main: Arc<Vec<Clip>>` unchanged; add free `tracks` whose items are `Abs(start)` or `Anchor{clip, offset}` resolved at query time, so ripple stays free and CoW stays cheap.
2. Format v3: titles become a video track and music an audio track by a pure migration; v1/v2 still load.
3. `layers_at` returns every layer in z-order (video, transition, title, audio) with resolved transform, opacity, gain and pan; identity single-layer frames keep the M2 path bit-identical.
4. Keyframes: per-param `Fixed` or `Keys(Arc<Vec<Key>>)` in media time (trims never move keys), CSS cubic-Bezier presets (Linear, Ease in/out, Smooth, Hold).
5. Transitions: OTIO-style boundary objects on main cuts, centred, using handles, track length unchanged; one WGSL transition pass over two graded slots.
6. Speed: constant rational rate, nearest frame by default, optional frame blend; i128 tick maths keeps cuts exact.
7. Audio speed: rubato 5.1 `Async` sinc for varispeed; keep-pitch via FFmpeg LGPL `atempo` pre-rendered to the audio cache (Rubber Band is GPL, excluded).
8. Mixer: gain / pan (-3 dB) / mute / solo strips + master; ebur128 0.1.11 (MIT) M/S/peak meters on their own thread; Broadcast -23 LUFS / -1 dBTP added.
9. Journal: JSON Lines of do/undo/redo + CRC, sync at most 1 s apart, 3 s checkpoint compaction; replay rebuilds project and history; one-line recovery banner.
10. AV1: Iris Xe has no AV1 encode (Intel table); ship SVT-AV1 (BSD-3-Clear + AOM patent licence) and libopus (BSD-3) in our LGPL FFmpeg helper, MP4; hardware AV1 later.
11. Steps: (S1 core + S5 AV1/Opus), then (S2 journal + S3 compose), then (S4 mixer + S6 UI), disjoint folders.
12. Acceptance proposals: A-CUT-08 multitrack/transitions, A-CUT-09 speed, A-QUAL-06 broadcast + mixer, A-UI-07 kill and reopen, new A-PERF-10.
