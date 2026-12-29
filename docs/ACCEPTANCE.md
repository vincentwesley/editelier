# Acceptance checks

Every check is scriptable and has a stable id. Runner (planned, M1): `cargo xtask accept <id>`, `cargo xtask accept --milestone m1`, `cargo xtask accept --all`. Results go to `qa-output/accept/<id>.json` (gitignored). Oracle = the local ffmpeg/ffprobe build (GPL, with libvmaf; test-only, never shipped; version pinned in `xtask/README.md`). UI flows drive the app through WebdriverIO + `@wdio/tauri-service` (D8) and native state through the debug automation channel (D7).

Perf ids run on the reference laptop (i5-1335U / Iris Xe / 16 GB, plugged in, balanced power plan, release build). Milestone mapping: `docs/PLAN.md`. Ids for M2+ not listed here get thresholds when their milestone starts.

Fixtures: `F-*` are self-generated and committed (`test-media/synthetic/`); `C-*` are fetched corpus files (see Import corpus).

## Last run (M4+M5, 2026-12-01)

Big test round on main + the 2026-12 security pass (branch `m5-test-round`), reference laptop, run in groups (`CARGO_BUILD_JOBS=2`). `cargo test --workspace`: 232 pass, 0 fail, 5 ignored (benches + contact sheets). A-CUT, A-QUAL-01..10 and A-IMPORT ran just before the security pass was merged; the workspace tests, A-COL, A-PERF, A-MSIX, A-LEGAL and the UI specs ran after it.

| Id | Result | Number / note |
|---|---|---|
| A-CUT-01..09 | pass | same partials as M3 |
| A-QUAL-01/02/03/06/07 | pass | same partials as M3 |
| A-QUAL-08 | pass | carousel slicing, numbering, never-overwrite |
| A-QUAL-10 | pass | GPU scopes vs `filmcraft-scopes` ±1 count / ±1 px |
| A-IMPORT-01/02/04 | pass (partial) | local corpus; no HEIC/AVIF or CC0 camera photos |
| A-COL-01, 04 | pass | |
| A-COL-02, 03 | pass (partial) | synthetic charts |
| A-COL-05 | pass | Sunlit Film 100 % + film p95 4.63 ms (budget 5; was 3.36 at M2, now with wheels/curves/LUT hooks) |
| A-COL-06 | pass (partial) | malformed corpus, 10k mini fuzz, GPU tetrahedral vs CPU; 10-min cargo-fuzz not run |
| A-COL-07, 08 | pass (partial) | synthetic charts |
| A-PERF-01 | pass | 1080p30 29.5 fps (60 s); first run hot after a release build 28.7 (marginal, re-run cool) |
| A-PERF-02 | pass | 4K60 via proxy 40.2–54.2 fps (≥ 30; was 59.7 at M2, varies with heat) |
| A-PERF-03/04 | pass | export 1080p 2.82×, graded 2.47×; 4K 1.47×, graded 1.13–1.15× |
| A-PERF-10 | pass | 2 layers + dissolve 30.0 fps |
| A-PERF-11 | pass | scopes compute p95 0.48 ms (budget 1) |
| A-UI-01..08 + Advanced | 36 pass | per spec file: welcome 3, flows 9, looks 1, multitrack 7, walkthrough 3, photos 1, advanced 1, recovery 11 (10 kills) |
| A-MSIX-01 | pass | except "version bumped" (0.3.1) |
| A-MSIX-02..04 | pass | dev cert trusted; packaged `--measure` ran every phase (its fps verdict is A-PERF's); removed, no leftovers |
| A-LEGAL-01, 04, 05 | pass | 01 on the packaged layout; 04 release exe has no `editelier-automation` |
| Look contact sheets | ok | real footage (`qa-output/looks`): skin natural at 100 %, no neon; fixed 2026-12-24 (`docs/images/look-polish-before-after.png`): Sunlit Film 150 % turned the lit side of the low-light dinner close-up orange with heavy grain; Clean Pop / Teal & Ember went faintly red near black. Reference tests `dim_skin_keeps_its_colour_at_150` (worst skin saturation x1.91 to x1.50 of the source) and `near_black_gains_no_red` (red ahead of the other channels by up to 13 code values, now 6; the source has 4) |

Fixed in this round: `Curve::bake` sampled at `i × step` (last sample could miss 1.0) → exact `i / (n-1)`; stale tests (format v5, f16 tie case, 0.1 in f16, still duration on 29.97 fps, bench export path now that exports never overwrite); xtask packaging and A-LEGAL-04 honour `CARGO_TARGET_DIR`; A-MSIX-03 no longer fails on the bench's fps verdict. New: `e2e-app/test/advanced.spec.mjs` (wheel puck, curve point, every scope, `.editelier-look` save/load via a debug + agent-only dialog hook).

## Last run (v0.3.1 colour pass, 2026-11-30)

A-COL-01..05, A-QUAL-01/02/03/07, A-CUT-01/08, A-PERF-03/04 (1080p 3.00×, graded 2.55–2.67×; 4K 1.47×, graded 1.03–1.10×), A-MSIX-01, A-LEGAL-01/04 pass; UI specs flows 9, looks 1, welcome 3 pass.

## Last run (M3, 2026-11-30, v0.3.0)

M3 exit = M2 ids + A-CUT-08/09, A-PERF-10, A-UI-07, run on the M3 code in groups (`--milestone m3`).

| Group | Result | Notes |
|---|---|---|
| A-CUT-01..09, A-QUAL-01/02/03/06/07 | 14 pass | 08 partial (model + GPU goldens, no full multi-track framemd5); 09 partial (audio: count, pitch, mean A/V ≤ 1 ms, per-onset ≤ 15 ms from atempo's window); QUAL-06 Social + Broadcast |
| A-IMPORT-01/02, A-LEGAL-01/04/05, A-COL-01..05 | 10 pass | same partials as M2 |
| A-PERF-01..04, 10 | 5 pass | export 1080p 3.48×, 4K 1.59× realtime (QSV; first run under heat 2.28×/1.49×); 2 layers + dissolve 60 s ≥ 29.5 fps |
| A-UI-01..07 | 7 specs pass | per spec file: welcome 3, flows 9, looks 1, multitrack 7, walkthrough 3, recovery 11 (10 kills) |
| A-MSIX-02..04 | blocked | dev cert not trusted |

## Last run (M2, 2026-11-28/29, v0.2.0)

M2 exit = A-COL-01..05 + M1 ids still green, all run on the M2 code in groups.

| Group | Result | Notes |
|---|---|---|
| A-COL-01..05 | 5 pass (02, 03, 05 partial: synthetic charts/frame) | heaviest look (Sunlit Film 100 % + film) 3.36 ms p95 at 1080p, budget 5 |
| A-CUT, A-QUAL-01/02/03/06/07, A-IMPORT-01/02, A-LEGAL-01/04/05, A-MSIX-01 | 18 pass | same partials as M1 |
| A-PERF-01..04 | 4 pass | after the regression fix: neutral export at v0.1.0 speed (re-measured under the same load), 4K proxy 59.7 fps; a 100 % look about doubles export time |
| A-UI-01..06 | 6 pass | run per spec file (`npx wdio run wdio.conf.mjs --spec …`); the whole suite now exceeds 10 min |
| A-MSIX-02..04 | blocked | dev cert not trusted |

## Last run (M1, 2026-11-28, reference laptop, own LGPL FFmpeg 8.1.3)

Run in groups (`CARGO_BUILD_JOBS=2`; a single full run nearly exhausted 16 GB). "Partial" = the runner checks part of the row; the gap is named.

| Group | Result | Notes |
|---|---|---|
| A-CUT-01..07 | 7 pass (03, 05 partial) | 03: audio sample count not checked; 05: synthetic VFR only |
| A-QUAL-01, 02, 03, 06, 07 | 5 pass (03, 06 partial) | 03: title golden only; 06: gain maths, no ebur128 oracle |
| A-QUAL-04, 05 | not automated | 05 needs HDR tone-mapping (M2) |
| A-PERF-01..04 | 4 pass (01, 02 partial) | preview 1080p 30.0/30 fps, 4K60 proxy 59.9/60; export 1080p 4.02×, 4K 1.85× realtime (QSV); 01 has no PresentMon drop count, 02 no HEVC source |
| A-PERF-05..07 | not automated | |
| A-UI-01..06 | 6 pass (02, 04, 05 partial) | 02: no ripple/fade/checkpoint hashes; 04: no menu/History in M1; 05: no settings dialog in M1 |
| A-COL-01 | pass | |
| A-IMPORT-01, 02 | pass (partial) | local corpus only (owner footage pending) |
| A-IMPORT-03 | not automated | |
| A-MSIX-01 | pass | except "version bumped" |
| A-MSIX-02..04 | blocked | dev cert not trusted (owner step, NEEDS-VIN) |
| A-MSIX-05 | not automated | |
| A-LEGAL-01, 04, 05 | pass (05 partial) | 05: naming scan manual (legal review 2026-11-28) |
| A-LEGAL-02, 03 | not automated | manual scan clean in the 2026-11-28 legal review |

## A-CUT: frame exactness and editing

Method: per timeline frame, the debug command `render_frame_hash --stage decoded` returns the MD5 of the decoded source planes (NV12/P010, before colour conversion) and is compared to `ffmpeg -i <ref> -pix_fmt nv12 -f framemd5` of an ffmpeg-made reference cut. Exports use the test-only lossless profile (FFV1/MKV, debug builds) for framemd5; MP4 exports are checked by `ffprobe -count_frames` frame count and PTS list.

| Id | Check | Pass |
|---|---|---|
| A-CUT-01 | Trim in/out on F-cfr30-longgop (GOP 250) at 20 random frame pairs | framemd5 identical; frame count exact |
| A-CUT-02 | Split at frame N on F-bframes-editlist (2 B-frames, `elst`, AAC priming) | both halves framemd5-identical to reference; no duplicated/dropped frame at the seam |
| A-CUT-03 | Join two clips from different files (same format) | framemd5 identical across the join; audio sample count = sum of parts ± 0 |
| A-CUT-04 | Ripple delete a middle segment | downstream frames shift by exactly the deleted length; framemd5 identical |
| A-CUT-05 | VFR: F-vfr-screen (PTS jitter) + C-phone-vfr on a 30p timeline | timeline frame t = latest source frame with PTS ≤ t (index check); CFR export A/V offset ≤ 5 ms at start and end of a 10 min fixture |
| A-CUT-06 | Undo/redo: seeded random sequence of 500 commands | undo all → project JSON byte-equal to initial; redo all → byte-equal to final; no panic |
| A-CUT-08 (M3) | Multi-track: ripple on main, anchored items, transitions | frames outside transitions framemd5-identical to the reference; anchored items shift by exactly the deleted length; transition frames meet A-QUAL-03 thresholds vs a CPU reference |
| A-CUT-09 (M3) | Speed change (rational rate r) | clip frame k shows source floor(k·r); audio sample count ±1; A/V offset ≤ 1 ms over 60 s; pitch within ±1 % |
| A-CUT-07 | Seek accuracy: 20 random seeks per fixture (CFR, VFR, B-frames, edit list, HEVC 10-bit, HLG) | returned PTS = `ffprobe -show_frames` PTS for 100% of seeks |

A-CUT-09 notes (keep-pitch, 2026-11-30): varispeed meets ≤ 1 ms on every pulse. Root cause of the old 8–30 ms early audio: in digital silence `atempo`'s cross-correlation is all zero, so its search takes the window edge and runs W/2 (1024 samples) ahead, W/(2·tempo) early in output. `ffmpeg::atempo` dithers at −140 dBFS, warms up on 0.25 s of silence and trims the fitted steady offset (`atempo_offset`). Measured on the 60 s pulse test: mean offset −0.3 ms at 1.5x, +0.07 ms at 0.75x (asserted ≤ 1 ms). Each onset keeps WSOLA's per-fragment jitter (about ±W/4, asserted ≤ 15 ms), inherent to `atempo`'s fixed 2048-sample window and well inside lip-sync tolerance (ITU-R BT.1359: early > 45 ms).

A-CUT-09, every speed (2026-12-24, `editelier-media` `tests/speed_timing.rs`, FFmpeg 6.1.1 on Linux, 120 clicks a speed). Two fixes: one `atempo` stage above 2x jumps over parts of the sound (17 of 40 clicks were gone at 4x), so it is chained in steps of 2; and the offset fit was up to 5 ms out near and above 2x.

| Speed | Worst click | Mean | Clicks kept |
|---|---|---|---|
| 1/4 | 40.3 ms | −0.2 ms | 120 of 120 |
| 1/2 | 15.2 ms | +0.1 ms | 120 of 120 |
| 3/4 | 10.9 ms | −0.4 ms | 120 of 120 |
| 5/4 | 10.9 ms | −0.2 ms | 120 of 120 |
| 3/2 | 10.4 ms | −0.8 ms | 120 of 120 |
| 2 | 10.0 ms | +0.2 ms | 119 of 120 |
| 5/2 | 13.0 ms | −0.4 ms | 120 of 120 |
| 4 | 10.3 ms | 0.0 ms | 117 of 120 |

Below half speed two stages follow each other and the second stretches the first one's jitter, so 1/4x stays near 40 ms, inside the lip-sync limit. Halving the window would bring it under 20 ms, but it ruins music (a chord goes from −12 dB of junk to −2 dB), so it stays as it is.

A-CUT-08 frames (2026-12-24, `editelier-media` `tests/multitrack_frames.rs`): three main clips with a dissolve and a wipe, a clip tied to the third one, a clip at a fixed time and a title, 120 frames; then a ripple delete and an undo. Every decoded frame of every layer equals plain ffmpeg's own cut, byte for byte (stricter than framemd5). Both tests run in CI's Linux job.

## A-QUAL: output quality and conformance

| Id | Check | Pass |
|---|---|---|
| A-QUAL-01 | 1080p "High" preset export vs lossless render of the same timeline (`libvmaf`, `vmaf_v0.6.1`, `float_ssim`) | VMAF mean ≥ 93, 1st-percentile ≥ 85, SSIM ≥ 0.97; mean drop vs stored baseline ≤ 2 |
| A-QUAL-02 | Same at 4K | same thresholds |
| A-QUAL-03 | Golden frames (offscreen render, fixed seed/resolution): title, fades, scaling, 16:9/9:16 canvas | per-pixel max Δ ≤ 2/255 on ≥ 99.9% of pixels and SSIM ≥ 0.995 per frame; failure writes actual + ×8 diff |
| A-QUAL-04 | Colour conversion (CPU reference): F-tags-{601,709}×{limited,full} | max Δ ≤ 1 code value per channel vs expected RGB |
| A-QUAL-05 | HDR HLG + PQ fixtures tone-mapped to SDR | golden thresholds of A-QUAL-03; output tagged BT.709 |
| A-QUAL-06 | Loudness normalise (oracle: ffmpeg `ebur128=peak=true`) | Social: −14 ± 0.5 LUFS, TP ≤ −1.0 dBTP; Broadcast (M3): −23 ± 0.5 LUFS, TP ≤ −1.0 dBTP |
| A-QUAL-07 | Export conformance per preset (ffprobe JSON) | resolution/fps/codec/profile per preset file; zero-based PTS; no `elst`; `moov` before `mdat`; closed GOP; AAC-LC 48 kHz stereo; `color_primaries/transfer/space = bt709`, `color_range = tv` |
| A-QUAL-08 (M4, D27) | Carousel slice exactness: one wide picture split into N consecutive 4:5 slides (1080×1350) | concatenating the slides side by side reproduces the source panorama region pixel-exactly before encoding, and again after lossless PNG encode + decode (N = 2, 3, 5); no gaps or overlaps for any width multiple; region = largest centred 4N:5 rect. Runner: media `carousel::` unit tests + app `carousel_export_numbers_slides_and_never_overwrites` (GPU, skips itself without one) |
| A-QUAL-10 (M5, D28) | Scopes accuracy: GPU waveform (luma), RGB parade, histogram (R, G, B, Y) and Rec.709 vectorscope vs the vendored `filmcraft-scopes` CPU reference on the same nearest-sample 480 × 270 grid (1080p and an odd 1000 × 700 noise frame with flat patches); neutral grey ramp; pure red | totals equal; every waveform/parade/histogram cell within ±1 count, raw or normalised to 0..255 by the CPU max; every vectorscope point within ±1 px of a CPU point; the ramp's luma waveform is one cell per column on row = code value (a straight diagonal) and all at the vectorscope centre; 100 % red lands inside the red target box (±`TARGET_BOX`). Runner: render `--test scopes` `scopes_match_cpu_reference`, `scopes_grey_ramp_waveform_is_a_diagonal`, `scopes_pure_red_lands_in_the_red_target_box` (GPU, SKIP flagged) |

## A-PERF: budgets (reference laptop)

Measured by the headless bench (`cargo xtask accept` drives playback offscreen via `tracing` timings; PresentMon for on-screen drops).

| Id | Check | Pass |
|---|---|---|
| A-PERF-01 | 1080p30 H.264 timeline (3 cuts + title + music) playback, 60 s | 0 dropped frames (PresentMon `MsBetweenDisplayChange`), render p95 ≤ 16 ms |
| A-PERF-02 | 4K30 and 4K60 HEVC sources via proxy | ≥ 30 fps sustained over 60 s |
| A-PERF-03 | 1080p30 export, 60 s timeline, "High" | ≥ 2× realtime (≤ 30 s wall) |
| A-PERF-04 | 4K30 export on QSV, 60 s timeline | ≥ 0.75× realtime (≤ 80 s wall) |
| A-PERF-05 | Cold start to interactive Welcome | < 2 s |
| A-PERF-06 | Import probe per file (corpus mean) | < 300 ms/file; first thumbnail visible < 1 s |
| A-PERF-10 (M3) | 2 video layers + dissolve, 1080p30 playback 60 s | ≥ 29.5 fps, no drops |
| A-PERF-11 (M5, D28) | Scopes compute (clear + accumulate all four + histogram max) on a 1080p frame decimated to 480 × 270, GPU timestamps, 50 timed updates, `--release` | ≤ 1 ms p95 on Iris Xe (runner: render `--test scopes` `scopes_cost_480x270`; any SKIP = fail; draw passes not timed) |
| A-PERF-07 | Scrub to frame | ≤ 100 ms within keyframe interval / ≤ 250 ms long GOP (originals), p95 |

## A-UI: flows (WebdriverIO + automation channel)

| Id | Check | Pass |
|---|---|---|
| A-UI-01 | First run: "What are you making?" → Short | canvas 1080×1920, export preset TikTok/Short selected |
| A-UI-02 | Golden flow: import 2 clips → split → ripple delete → title → music + fade → export 1080p YouTube | file exists, passes A-QUAL-07; frame hashes at 5 checkpoints match expected |
| A-UI-03 | "Coming from" Premiere-style, then Resolve-style | split key changes (Ctrl+K / Ctrl+B); `?` overlay lists the active map |
| A-UI-04 | Undo/redo via menu, keys and History | state after each matches A-CUT-06 expectation |
| A-UI-05 | axe on Welcome, editor, export, About, settings, dark + light | 0 serious/critical |
| A-UI-06 | About dialog | credits card, logo + artist credit, FFmpeg LGPLv2.1 notice with ffmpeg.org, licence and source-archive links |
| A-UI-07 (M3) | Kill process mid-edit at 10 random points, relaunch | reopens with a one-line banner; ≤ 1 s of edits lost; a torn last journal line never panics |
| A-UI-08 (M4, D27) | Photo flow: import a still → crop 4:5 → apply a look → Save photo → carousel export of 3 slides | still in the bin with a thumbnail, 5 s on the timeline; framing `4:5` in the snapshot; crop editor shows the unframed picture; saved photo is 1080×1350 PNG; `<name>-01..03.png` written, each 1080×1350, nothing overwritten. Runner: `e2e-app/test/photos.spec.mjs` (synthetic 3240×1350 panorama) |

## A-COL: colour and looks (D20)

Method: offscreen render through the full grade pipeline (input transform → Fix → Look → Film → DRT), fixed seed and resolution, compared like A-QUAL-03 unless stated. Test images: the fixed open set `C-colour` (CC0/CC BY photos + owner-shot street, interior and face clips, no copyrighted reference frames) plus committed synthetic charts (`F-chart-grey`, `F-chart-skin`: grey ramp, colour patches, skin-tone patches along the I-line). Film grain is seeded by frame index.

| Id | Check | Pass |
|---|---|---|
| A-COL-01 (M1) | Neutral grade on SDR (8-bit 709 limited + full, sRGB still) round-trip through inverse DRT → DRT | max Δ ≤ 1/255 per channel on 100 % of pixels vs the source |
| A-COL-02 (M2) | Each built-in look at 100 % on every `C-colour` image + charts | golden frames (A-QUAL-03 thresholds); failure writes actual + ×8 diff |
| A-COL-03 (M2) | Strength 0 % and 100 % per look | 0 % = A-COL-01 identity; 100 % = the A-COL-02 golden; 150 % renders finite (no NaN/Inf), clamped |
| A-COL-04 (M2) | Skin protect on, each look at 100 % on `F-chart-skin` | every skin patch's hue within ±15° of the skin line (OKLCh, measured from the chart); protection off shows the look's raw shift (sanity) |
| A-COL-05 (M2) | Grade cost: 100 % look incl. film layer, GPU timestamps, A-PERF conditions | ≤ 5 ms/frame 1080p p95 on Iris Xe |
| A-COL-02..04 status (m2-wire, 2026-11-28) | Goldens regenerated for Sunlit Film (exposure 0.4), Warm Close-up (white cap 200) and Teal & Ember (skin protect floor 0.8) | wired end to end: preview, export (CPU and zero-copy) and agent `frame_hash` draw each clip's resolved grade; `export_applies_look_deterministically` (src-tauri) checks a look changes the export and two exports match |
| A-COL-02..04 status (colour-tune, 2026-11-30) | Goldens regenerated (`UPDATE_GOLDEN=1`) for every look but Natural after the real-footage retune and three small shader fixes (near-black chroma boost fade, L-relative skin mask, saturating halation) | see `docs/research/09-look-tuning.md`; contact sheets via the ignored `look_contact_sheets` test on `cargo xtask fetch-media --real` |
| A-COL-01..05 runner (m2-accept) | `cargo xtask accept A-COL-0n`, also in `--milestone m2` (M1 ids + A-COL-01..05) | 01 `neutral_grade_round_trips_*`; 02 `look_golden_frames`, partial: synthetic charts (no `C-colour` photos until owner footage exists); 03 `strength_zero_is_identity_and_150_stays_finite`, partial: synthetic charts, 100 % checked via the 02 golden; 04 `skin_protect_keeps_skin_on_the_line` on `F-chart-skin`; 05 `grade_cost_1080p` in `--release`, partial: synthetic 1080p frame, verdict parses the Sunlit Film 100 % p95 and requires ≤ 5 ms (any SKIP = fail). 01..04 follow the SKIP-passes convention but the verdict flags `[SKIPPED, not verified]` |
| M3 runner (m3-accept) | `cargo xtask accept <id>`, also in `--milestone m3` (M2 ids + A-CUT-08, A-CUT-09, A-PERF-10, A-UI-07; A-QUAL-06 Social + Broadcast is in the M1 range) | A-CUT-08 partial: core `multitrack` `anchored_items_follow_ripple_edits_and_absolute_items_never_move` + `transitions_sit_on_cuts_use_handles_and_keep_length`, render `pip_golden_frame` + `transitions_match_cpu_reference` (GPU, SKIP flagged); no framemd5 of a whole multi-track export. A-PERF-10 partial: `--measure` phase "1080p30 2 layers" (dissolve on every cut + PiP) at `EDITELIER_MEASURE_SECS=60`, uploaded fps ≥ 29.5; no PresentMon drop count. A-UI-07: `e2e-app/test/recovery.spec.mjs` with `EDITELIER_E2E_KILLS=10` (xtask sets it for every e2e run); the torn-last-line case is covered by the `journal` unit tests |
| A-COL-06 (M5) | `.cube` parser: fuzz (cargo-fuzz, 10 min at milestone) + malformed corpus (bad size, wrong entry count, NaN/Inf, out-of-domain, > 64 MB, truncated, non-UTF-8) | no panic or OOM; every malformed file rejected with a plain-language error; valid LUTs match a CPU tetrahedral reference within 1/1023 |
| A-COL-07 (M5, D28) | Colour wheels in the Look's ACEScct stage (CDL lift/gamma/gain/offset + shadow/mid/high log wheels), on the synthetic chart | neutral wheels and curves bit-identical to the neutral grade (A-COL-01 holds); offset +0.1 equals exposure 0.1 × 17.52 EV within 1e-4 (one f16 canvas step allowed on ≤ 3 % of values) where all channels are in the log segment; a puck at the full valid throw of each wheel, 8 directions, changes no pixel's Rec.709 luma by more than 0.5 %; fused input pass equals the separate grade pass within one f16 step. Runner: `neutral_wheels_and_curves_are_bit_identical`, `log_offset_equals_a_linear_multiply`, `wheel_puck_keeps_rec709_luma`, `fused_wheels_and_curves_match_the_grade_pass` (GPU) |
| A-COL-08 (M5, D28) | Curves: RGB/luma display-referred, hue-vs-hue/sat/lum and lum-vs-sat in OKLCh, baked to 1D LUT textures | core curves monotone with zero overshoot (`curve::` unit tests); a luma S-curve on the grey ramp matches the CPU curve within 2 codes and stays monotone; looks migrated from bands match their A-COL-02 goldens. Runner: core `curve::`, `tone_curve_matches_cpu_and_stays_monotone`, `look_golden_frames` (GPU) |

A-COL-06 notes: `cargo xtask accept A-COL-06` runs `editelier-core`'s `cube::` unit tests (malformed corpus, identity 2³/17³/33³/65³, dialects, shaper + 3D, 10,000-mutation mini fuzz). The cargo-fuzz target lives in `fuzz/` (own workspace, not built by `cargo build --workspace`); at milestones run `cargo install cargo-fuzz` once, then `cargo +nightly fuzz run cube -- -max_total_time=600` from the repo root. Partial until the GPU tetrahedral sampling is compared against the CPU reference.

## A-IMPORT: corpus

Every corpus file: probe succeeds, thumbnail + waveform produced, VFR flag correct, proxy decision correct, nothing panics; unsupported files show a plain-language error with a fix (for example a Store link for HEVC).

| Id | Scope |
|---|---|
| A-IMPORT-01 | Video corpus (table below) |
| A-IMPORT-02 | Audio corpus |
| A-IMPORT-03 | Stills + RAW in M1: graceful (still as image clip or clear error); full support M4/M9 |
| A-IMPORT-04 (M4), A-IMPORT-05 (M9) | Stills and RAW fully supported |

A-IMPORT-04 (M4, D27) runner: `cargo xtask accept A-IMPORT-04`, partial. media `still::` unit tests (8/16-bit + float decode, EXIF orientation + camera fields, ICC → sRGB, downscale, malformed corpus: truncated JPEG, PNG declaring 100000², bad EXIF, bad ICC, non-images; still export encode) and `stills_corpus` (JPEG/PNG/16-bit PNG/16-bit TIFF/WebP/27 MP JPEG, EXIF orientation 1..8 + PNG `eXIf`); core `v3_projects_load_and_still_framing_is_undoable` (format v4 migration, crop/straighten/pan-zoom undo + validation); app `still_export_writes_framed_srgb_photos` (framed clip and timeline frame to PNG/JPEG, sRGB-tagged, upright, path/quality refusals); render `half_float_stills_enter_the_grade_path` + `photo_crop_straighten_golden` (GPU, SKIP flagged). Not covered: HEIC/AVIF (need the Store extensions; WIC path with the D23-style message), CC0 camera photos.

M4 runner: `cargo xtask accept --milestone m4` = the M3 ids + A-IMPORT-04, A-QUAL-08, A-UI-08 (wave 2 not yet run: the owner batches the M4 test round).

| Corpus id | Content | Source |
|---|---|---|
| C-phone-hevc | Phone HEVC 10-bit HLG, 4K | owner-shot, no people (NEEDS-VIN) |
| C-phone-vfr | Phone H.264 VFR 1080p | owner-shot |
| C-screen-vfr | Screen recording VFR | self-made (Game Bar / ffmpeg gdigrab) |
| C-4k60 | 4K60 H.264 + HEVC | Blender open movie (CC BY), transcoded locally |
| C-audio | MP3, WAV, AAC/M4A, FLAC, Opus | self-generated `sine` + Blender soundtrack excerpts (CC BY) |
| C-stills | JPEG (EXIF orientations), PNG (alpha), HEIC | self-made + CC0 |
| C-raw | 3–5 RAWs (Canon CR3, Sony ARW, Nikon NEF, DNG) | raw.pixls.us, CC0 checked per file |

Fetched via `cargo xtask fetch-media` from `test-media/MANIFEST.json` (URL, SHA-256, licence, attribution). Never Pexels (D15).

## A-MSIX: packaging

| Id | Check | Pass |
|---|---|---|
| A-MSIX-01 | Manifest lint | `runFullTrust` present; no `broadFileSystemAccess`; `MinVersion` 10.0.22000; file associations present; version bumped |
| A-MSIX-02 | `Add-AppxPackage` with dev cert | installs, exit 0 |
| A-MSIX-03 | Launch from Start (package identity), automation ping, open sample project | responds < 5 s; no writes to install dir |
| A-MSIX-04 | `Remove-AppxPackage` | package gone; no leftovers under `%LOCALAPPDATA%\Packages\<family>` |
| A-MSIX-05 | `dumpbin /dependents` on exe + DLLs | no undeclared runtime dependency (VCRuntime only if a `PackageDependency` is declared) |

## A-LEGAL

| Id | Check | Pass |
|---|---|---|
| A-LEGAL-01 | Shipped FFmpeg: `-buildconf`, `-decoders`, `-encoders` | no `--enable-gpl`/`--enable-nonfree`; no software `h264`, `hevc`, `aac`, `aac_fixed` codecs; `BUILD-FFMPEG.txt` matches |
| A-LEGAL-02 | `cargo deny check licenses` + npm licence scan | only allow-listed licences (MIT, Apache-2.0, BSD-2/3, ISC, Zlib, Unicode, OFL for fonts, MPL-2.0 unmodified); no GPL/AGPL; no statically linked LGPL |
| A-LEGAL-03 | Package file list vs `THIRD_PARTY_NOTICES.md` | every bundled third-party file listed with licence; LGPL text + FFmpeg source link present |
| A-LEGAL-04 | Release exe | 0 matches for `editelier-automation` (automation channel absent) |
| A-LEGAL-05 | Network + naming | no HTTP client crate in `cargo tree` of release; CSP `connect-src` has no remote hosts; "Premiere/DaVinci/Resolve/CapCut" appear only in the keymap names file and docs |
| A-LEGAL-06 (M6+) | Model files | SHA-256 matches manifest; licence file shipped; listed in notices |
