# Security review, 2026-12 (whole app, M5 test round)

Scope: every Tauri command in `main.rs` `generate_handler!` and `commands.rs` (incl. `lut_*`,
`dialog_open_lut`, `media.set_input_lut`, `export_still`, `export_carousel`, `framing_source`,
`preview_scope`, `look_export`, `look_import`), all parsers of untrusted bytes (`.cube`,
`.editelier-look`, project v1-v5, photos/EXIF/ICC/WIC, journal, LUT store index, FFmpeg
probe/index output), every process spawn and FFmpeg argument list, asset scope, CSP,
capabilities, the debug agent channel and test env vars, the UI's DOM sinks, and dependencies.
Threat model: every opened file is hostile; the webview runs only bundled code but its IPC
inputs are treated as untrusted.

## Findings

| # | Finding | Severity | Status |
|---|---|---|---|
| 1 | **Project load accepted values no command can set.** `check_loaded` only checked grades, framing and LUT refs. A crafted `.editelier` with `speed {num: 0}` panicked (`div_euclid(0)` in `Speed::timeline_len`) on the first length query: open failed with a poisoned project lock and the playback/render threads could die. A canvas of 4e9 x 1 or 0 px reached the still/carousel renderer (GPU allocation failure, panic); a 0/0 or 1e6 fps, gains or keyframed volume of 1e30 dB, a pan of 9, unordered keyframes, a negative transition, a 60 MB title and `next_id = u64::MAX` (overflow on the next id) all loaded. v1/v2 titles and music were migrated *after* the check, so never checked. | Medium | Fixed: `check_loaded` (core `grade.rs`) now checks canvas (2..=8192), fps (1..=240), speeds (the `SetSpeed` rule, now shared `check_speed`), gains/pans/master, keyframes (`Anim::validate`: values in range, eases valid, sorted, non-empty), titles (`check_title_look`, <= 500 chars as the IPC caps), transitions (`check_transition`) and the id counter; runs after migration. Tests: `project_load_refuses_values_no_command_can_set`, `project_mini_fuzz_never_panics` (core). |
| 2 | Live playback wrote the mix to the device unclamped: a NaN/inf or +1e30 sample (any gain path) went straight to WASAPI. | Low | Fixed: `speaker_safe` in the cpal callback (non-finite -> 0, clamp to full scale). Test `speaker_output_is_finite_and_full_scale_at_most`. |
| 3 | Export overwrite race: the AV1 helper ran with `-y` and the MF sink writer overwrites; both delete the output on failure. A file that appeared between `unique()` and the encoder opening could be overwritten, then deleted on error. | Low | Fixed: `claim_output` creates the output `create_new` before either encoder starts (they write over their own empty file; cleanup only removes what the export made; a failed start removes the claim). Tests: `claim_output_never_takes_an_existing_file`, `av1_cancel_and_error_remove_partial_files` (missing folder / taken name refused up front, helper error still surfaces). |
| 4 | `Rational::rescale` / `pts_at_ticks` / `pts_at_micros` overflowed i128/i64 on a hostile time base (e.g. `9223372036854775807/1` from ffprobe): panic in debug builds, silent wrap in release. | Low | Fixed: saturating maths, clamped to i64. Test in `rational_parse_and_rescale`. |
| 5 | `EDITELIER_FFMPEG_DIR` took priority over the helper shipped beside the exe in release builds, so an environment variable could swap in another (e.g. GPL) FFmpeg. | Low | Fixed: release builds look beside the exe first; debug keeps the env var first (tests, `xtask accept`). Not unit-testable in a debug test build; covered by reading `Tools::locate`. |
| 6 | CSP lacked `object-src`, `base-uri`, `form-action` (the last two aren't covered by `default-src`). | Low | Fixed in `tauri.conf.json` and the mirrored meta tag in `ui/index.html`: `object-src 'none'; base-uri 'none'; form-action 'none'`. `xtask` connect-src check unaffected. |
| 7 | npm dev tooling advisories (`cross-spawn` critical, `minimatch` moderate via eslint/typescript-eslint) in `ui/` and `site/`. Dev-only: `npm audit --omit=dev` was already clean. | Low (dev only) | Fixed: `npm audit fix` (lockfiles only, no major bumps); `npm audit` now 0 in both. |
| 8 | UI-supplied paths (import, open, save as, export folder, `reveal_path`) are not tied to a native-dialog result. | Low | Accepted: each is validated in Rust (no NUL, <= 4096, canonicalised, must exist, allowed extension, plain file name, existing folder or under Videos, create-new, never overwrite). The worst a compromised webview could do is write an inert `.mp4/.jpg/.png/.editelier` into an existing folder or reveal/open the user's own files; the webview loads only bundled code under a strict CSP with `textContent`-only DOM (no `innerHTML`/`eval`/`new Function`/`document.write` anywhere in `ui/src` or `site/`). Project-file media paths are local-disk only (no `\\host` touch). Upgrade path: remember dialog-returned paths and require them. |
| 9 | Some error messages echo the user's own path back (e.g. "C:\x.mp4 was moved or deleted"). | Info | Accepted: shown only to the same user in the app; no internals (stack traces, OS paths of the app) are returned. Look/LUT errors carry no paths. |
| 10 | The asset protocol also allows the whole canonical cache folder (not just `*.thumb.bmp`). | Info | Accepted: the folder holds only app-made derivatives (thumbs, proxies, audio, indexes) of media the user imported; needed for redirected profiles/MSIX. |
| 11 | LUT store loads up to 500 LUTs of up to 64 MB each at start. | Info | Accepted: only LUTs the user imported; each copy is re-hashed and re-parsed, links/junctions refused. |
| 12 | `cargo audit`: no vulnerabilities. Warnings: `ttf-parser` unmaintained (parses only the bundled fonts), `chrono`, `proc-macro-error` (build-time), `glib` unsound (Linux GTK only, not in the Windows build). | Info | Accepted; revisit when cosmic-text/tauri move off them. |

## Confirmed sound (no change)

- Agent channel: `mod agent` is `cfg(all(feature = "agent", debug_assertions))` and a release
  build with the feature is a `compile_error!`; `EDITELIER_TEST_EXPORT_DIR` / `_DATA_DIR` are read
  only under the same cfg and `EDITELIER_AGENT=1`. `--measure` / `EDITELIER_MEASURE_*` only run a
  local playback bench; `EDITELIER_AUDIO=null` only mutes.
- Capabilities: `core:event:default` only; dialogs are opened from Rust, the dialog plugin has no
  webview permissions. No updater, HTTP client or shell plugin; external links go through the
  https allow-list to `explorer.exe` (argument, no shell); navigation off the app origin is denied.
- FFmpeg: argument vectors (no shell); `-protocol_whitelist file` / `file,pipe` before every
  input; shipped build is `--disable-network --disable-everything` with file/pipe protocols and
  only mov/matroska/wav/w64/ogg/flac/mp3/aac/mpegts/avi/image2/png/jpeg/raw demuxers (no
  HLS/concat); paths are canonical absolute `C:\...` so never parsed as options.
- `.cube`: 64 MB / 1024-char line / 129³ / 65536 caps before allocation, checked size maths,
  finite values only, no indexing panics (existing 10k-iteration mini-fuzz). `.editelier-look`:
  size before read, format/version first, strict serde, grade + embedded cube re-checked
  (new 20k-iteration mini-fuzz incl. 100k-deep nesting).
- Photos: `image::Limits` (16384 px side, 2 GB alloc) plus 200 MP and 1 GB file caps checked from
  the header, decoder panics caught; WIC checks size before `CopyPixels`; EXIF/PNG `eXIf` reads are
  bounds-checked (1 MB chunk cap); ICC through moxcms on validated profiles only.
- Journal: 128 MB cap, CRC per line, strict serde, replay through validated commands, the path must
  hash to its folder; LUT index: 1 MB cap, strict fields, links refused.
- Exports and stills: `.mp4/.jpg/.png`, plain names, existing folder or under Videos, `unique()` +
  create-new writes; carousels all-or-nothing.

## Not done / notes

- cargo-fuzz needs a nightly toolchain (not installed; repo pins 1.100.0 stable), so the `fuzz/`
  targets weren't run; the loop-based mini-fuzz tests above stand in for `cube` and `look`.
- `cargo deny check advisories licenses bans` with the new minimal `deny.toml` (permissive
  licences only, Windows target): `advisories ok, bans ok, licenses ok`. No GPL/AGPL crate in the
  shipped graph. `npm audit --omit=dev`: 0 in `ui/` and `site/`.
- Pre-existing test failures seen while running touched suites (not caused by this pass):
  `curve::tests::neutral_is_identity_and_ends_hold` (f32 last-bit equality) and
  `multitrack::v1_and_v2_files_migrate_to_tracks_and_save_as_v3` (still asserts `"version": 4`).
