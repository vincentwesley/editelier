# Next session

## Status
- Status: Building
- Updated: 2026-12-30
- 30 Dec (builder, Inbox 611): bug hunt with unusual pictures and long editing sessions; 15 faults fixed, each with a test. Lost work: closing the window dropped unsaved edits (now asks, D29); a recovered project could be replaced by a quick click on Start; a crash was missed when another program had the old process number. Pictures: CMYK (print) JPEGs with a profile came out almost black, grey profiles were ignored, a HEIC named `.jpg` gave a wrong error, `.jfif` wasn't accepted, pictures Windows decodes (HEIC, AVIF, BMP, GIF) ignored their colour profile (iPhone photos are Display P3). Editing: trims on sped-up or slowed clips went the wrong length, a split made at another speed left clips between frames back at 1x, a title over 500 letters made a file that wouldn't open, undo kept everything for ever, some files failing in a big import was never said. `long_random_sessions_always_save_reopen_and_recover` plays random edits, saves, reopens and recovers after every few (more: `EDITELIER_FUZZ_ROUNDS=60 EDITELIER_FUZZ_EDITS=1500`).
- **The Windows tests run without a PC** (30 Dec): build with `CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc cargo test --target x86_64-pc-windows-gnu -p editelier --no-run` (apt `mingw-w64`), put `WebView2Loader.dll` (in the build folder) beside the test exe, run it with Wine 9 in Docker (Playwright's noble image + apt `wine64`; run `wineboot -i; wineserver -w` once first, or Windows' picture decoder is missing). 50 of 51 pass; `a_junction_store_is_refused` fails there because Wine has no real junctions. Tests that need a GPU, FFmpeg or `test-media/` skip.
- Not checked on a real PC yet: the closing question in the real window (tested in Rust and in the page), and an iPhone HEIC's colours (tested with a TIFF through the same Windows decoder).
- 28 Dec (builder, weekly security sweep): new advisories in the parsers behind the SVG cleaner (`domutils`, `css-select`, `css-what`, all through `svgo`). They only run while building, on our own pictures; `overrides` in package.json take the patched versions until svgo does, and the built site is the same. Drop the three overrides once `npm ls css-what` shows 8.1 or newer without them
- 27 Dec (builder, Inbox 390): odd recordings, tried on made-up files through the FFmpeg helper path (VP9, AV1, Opus). Two real faults fixed, each with a test in `crates/editelier-media/tests/odd_files.rs`: **a recording whose sound starts before its picture showed the wrong, earlier frame** (`frame_at` now seeks on the file's own clock), and **speech on the centre channel of a 5.1 file was lost** (only the first two channels were kept; `stereo_gains` / `to_stereo` fold all of them in; the sound cache of such a file is made again). Also covered and fine: a piece cut from a longer recording, uneven frame times, no sound, upright phone clips, an hour-long file, 4K, sound only, an empty file. Not testable here: H.264, HEVC and AAC (Media Foundation, Windows only). Noted, not changed: exporting an hour keeps the whole sound mix in memory (about 1.4 GB).
- This session (24-25 Dec, builder; all in draft #18): track lock is saved with the project (file format 6), sliders edit while they move (one drag = one undo), speeds above 2x keep short sounds, a frame-exact test of a multi-track edit (A-CUT-08) and a sound-timing test (A-CUT-09), look polish (Sunlit Film's orange faces and red near-black, `docs/images/look-polish-before-after.png`), WebdriverIO 10.2 + tauri-service 2.0, `docs/RELEASE.md`, `docs/DEMO-VIDEO.md`, landing page checked. New Linux CI job `frames-sound-colour` runs the FFmpeg, colour, look and scope tests (Mesa's software Vulkan driver); locally on Linux: `apt install ffmpeg mesa-vulkan-drivers`, then `EDITELIER_FFMPEG_DIR=/usr/bin EDITELIER_ORACLE_FFMPEG=/usr/bin/ffmpeg cargo test -p editelier-core -p editelier-media -p editelier-render`. Also (25 Dec): the README opens with the live link, the stage and a picture. Dependabot now follows house's preset (monthly, one group, a week's wait after a release). The colour tests share one graphics device: one device per test crashed the Linux Vulkan loader on GitHub's runner (42 of 52 runs here in Ubuntu 26.04; 0 of 28 after).
- Next step: after #18 is merged, on the PC: `cargo xtask accept A-COL-05 A-UI-01` (the look pass costs about 6 % more on the software driver, and its budget was near: 4.63 of 5 ms; the e2e suite moved to WebdriverIO 10 and only its calls were tried here, against the UI in Chrome). Then auto captions (M6).
- Waiting on Vin: merge draft #18; on the PC, check the video preview still sits in its box now that #14 (withGlobalTauri off) is merged; store steps in `docs/NEEDS-VIN.md` (trademark checks, Partner Center account).

## Before anything
1. Read `CLAUDE.md`, then this file, then `docs/HANDOVER.md`. Use `docs/DECISIONS.md` (D1–D22), `docs/PLAN.md`, `docs/ACCEPTANCE.md` as reference. Owner steps: `docs/NEEDS-VIN.md`.
2. `git status` + `git worktree list`: leftover worktrees under `.claude/worktrees/` are stale agent copies; remove them (`git worktree remove --force --force <path>`, then `git worktree prune`) once their branch is merged.
3. Node 24 (fnm), Rust 1.100 pinned (`rust-toolchain.toml`), VS 2022 Build Tools, tauri-cli 2.12.6, tauri-driver 2.1.0, winapp 0.8.0 are installed on the laptop. Dev FFmpeg (LGPLv3 BtbN, dev only): `scripts/fetch-ffmpeg.ps1` → `third_party/ffmpeg/`. Test media: `cargo xtask fetch-media` (runs `scripts/make-test-media.ps1`; uses the local GPL ffmpeg as generator/oracle only).

## Owner's goal (don't lose this)
Easy, really good colour-graded cinematic video AND photos (vibrant, film-like, Eyes-of-Leo style): one-tap Looks with a strength slider, skin protect, film layer, then pro depth. Colour is the centre (D20, `docs/research/06-colour-grading.md`). Photos share the video pipeline; no retouch/healing/library (D21). Each project has its own logo; the Vin's Atelier logo is only in the credits sign-off (D22, root CLAUDE.md §2).

## How to work here
- **Never `rm -rf` a worktree folder.** Builders junction `third_party/`/`test-media/` into worktrees; `rm -rf` follows the junction and wipes the main checkout's copy (happened 2026-12-01: `third_party/` lost, restored from the v0.3.1 release assets). Use `git worktree remove --force --force`; if it fails, remove junctions first with `cmd /c rmdir <junction>` (no /s), then retry.
- **Disk:** each extra builder target dir (`target-m4`, `target-tr`, …) grows to 1–12 GB. Delete it (`cmd /c rmdir /s /q target-xx`) as soon as that builder's branch is merged; keep only `target/`. If `target/` passes ~25 GB, delete `target/debug/incremental`. (2026-12-04: 59 GB → ~20 GB.)
- Orchestrate only; all subagents on Opus (D17). Dispatch builders with `isolation: worktree`, each told to `git reset --hard main` first, a branch name, allowed folders, exact checks, "no push". Run the Agent tool from inside the repo (cwd must be the repo, or worktree creation fails).
- Merge with `git merge --no-ff <branch>`; if code conflicts, abort and dispatch a builder to resolve (don't hand-merge code).
- Builders sometimes switch the main checkout's branch; check `git branch --show-current` is `main` before merging.
- Usage limits hit often with 4 parallel Opus builders: resume them with SendMessage after the reset instead of re-dispatching.
- Tests: always `EDITELIER_AUDIO=null` (silent sink; the owner heard a test beep once). MF encoder tests run serially (`--test-threads=1`). Never leave windows open: app runs use `--measure` (auto-exits) or the off-screen e2e (`EDITELIER_TEST_OFFSCREEN=1`). Kill `tauri-driver`/`msedgedriver` by PID after e2e.
- Memory (16 GB) is the limit: `CARGO_BUILD_JOBS=2`, max 2 builders at once, and **each concurrent builder gets its own target dir** (`target`, `target-m4`, …): a shared one mixes worktrees' artifacts, so tests run another builder's code; worktrees lack `third_party/` and `test-media/`, so set `EDITELIER_FFMPEG_DIR` to the main checkout's `third_party/ffmpeg-lgpl/bin`.
- `cargo xtask check | layers | fetch-media | package [--dev-cert] | accept <id>|--milestone m1`.
- Security review is required whenever file input, the agent channel (`src-tauri/src/agent.rs`, debug + `agent` feature only) or network/CSP code changes.

## Current state (2026-11-30, session 6)
- **Released:** v0.1.0 (M1), v0.2.0 (M2 Looks), **v0.3.0 (M3 multi-track)**, GitHub pre-releases. Landing page live: https://editelier.pages.dev (`site/`, CF Pages project `editelier`; redeploy `cd site && npm run build && npx wrangler pages deploy dist --project-name editelier --branch main`; wrangler is logged in).
- M3 on main: core v3 model, AV1+Opus export (FFmpeg 8.1.3 + SVT-AV1 4.3.0 + libopus 1.6.1 + f32le/s16le muxers), multi-layer compose + transitions, crash journal + recovery, mixer (balance pan law, meters, Broadcast), keep-pitch speed, multi-track UI (tracks, inspector keyframes, transitions, speed dialog, mixer tab). Security reviews clean.
- `third_party/ffmpeg-lgpl.bak-8.1.3` and `ffmpeg-lgpl-src.bak-8.1.3` (pre-M3 builds) can be deleted.

## Direction check (2026-11-30): on track?
Goal: anyone can easily make really good cinematic colour on video **and photos**, free, on the Microsoft Store.
- **On track:** the colour pipeline (D20/D24: scene-linear grade, invertible DRT, ACEScct tone, OKLCh skin protect, film layer) is the right architecture, and Looks shipped in v0.2.0 with good perf (3.4 ms/frame).
- **Biggest risk to "really good":** the 12 looks were tuned only on synthetic charts and have never been judged on real footage. Fix without waiting for the owner: fetch a few CC BY clips (Blender open movies: street/interior/sunset/night shots, no Pexels per D15, credited in test-media/SOURCES.md) and do a look-tuning pass with before/after contact sheets; then re-shoot the landing-page screenshots from those frames (the test-pattern shots undersell the product).
- **Priority after M3:** finish M3 (≈80 % done; editing needs it), then a short **colour-quality pass** (real-footage tuning, graded export ~2× slower → fuse non-film looks into the input pass, HLG proxies on the SDR path), then **M4 photos** (in the goal; cheap because the pipeline is shared), then **M5 pro colour** (wheels, curves, LUT import, scopes). Captions/background removal (M6/M7) after that.
- **Ease of use:** only agent-driven walkthroughs so far; phone HEVC needs the paid Microsoft extension, so make the import error path very clear (link + plain words). A real first-time-user session by the owner (10 min) is worth more than another automated pass.
- **Distribution:** the Store needs the owner's Partner Center steps (NEEDS-VIN 4–5); until then testers face SmartScreen on unsigned builds.
- **Cost/limits:** Opus usage limits and 16 GB RAM are the bottleneck. Run at most 2 builders, give each a whole step, skip duplicate verification, and run e2e per spec file.

## Current (2026-12-01, v0.5.0)
- **Released v0.5.0** (pre-release): M4 photos (import, crop/straighten, Save photo, carousel + panorama split) + M5 pro colour (Advanced panel: wheels, curves, hue curves; .cube input + creative LUTs; scopes overlay; `.editelier-look` save/load). Test round + whole-app security pass done: `docs/ACCEPTANCE.md` "Last run (M4+M5)", `docs/SECURITY-REVIEW-2026-12.md`.
- **Owner rules:** goal = easy, simple editor with really good results, colour grading made easy, clean UI (CLAUDE.md Purpose). Safety is a hard rule (CLAUDE.md Safety). **Dev rounds compile only** (fmt, clippy, `npm run check`, naga shader test); one big test + security round per milestone (root CLAUDE.md §4).
- **Look polish found in the test round:** done 2026-12-24. Skin is masked before the tone stage as well as after it, near black keeps the source's own colour, grain stops at the look's own amount above 100 %. Not re-judged on the Tears of Steel frames (their host is blocked from the cloud), only on the Netflix ones and the reference tests.
- **Near budget:** A-COL-05 4.63/5 ms, A-PERF-01 29.5 fps, A-PERF-02 40–54 fps (was 59.7). Watch these when adding grade stages.
- Not run: 10-min cargo-fuzz (needs nightly). Accepted security items listed in the review doc.
- UI decisions to revisit with the owner: wheel puck full throw = 25 % of range; Advanced open state is session-only; curve points on the identity line still count as a curve.

## Next (in order)
1. M6 auto captions (whisper.cpp, on-device).
2. Colour follow-ups: Warm Close-up / Faded Memory / Natural sit close together on skin; A-COL-05 p95 near budget when the laptop is hot; HLG proxy SSIM headroom 0.0006.
3. Dependabot: windows-core 0.100 (major) fails CI, leave it.
4. A-CUT-09 at quarter speed lands sounds within 41 ms (goal 15): FFmpeg's `atempo` window; a smaller one spoils music.

## Known gaps
- 10-bit (P010) frames still go through the CPU on the zero-copy path.
- HLG/PQ/Apple Log go through the DRT (M2); HLG/PQ/Apple Log proxies keep the source matrix, range and transfer (MF copies code values; 8-bit, luma SSIM 0.998 vs the original). Apple Log detection is a heuristic (ProRes + BT.2020 + unnamed transfer) with a per-media override. Video flips from display matrix not handled (rotation is). HEIC untested (no local encoder).
- Shipped ffprobe can't read H.264/HEVC bitstreams; MF fills bit depth + colour for the first video stream only (D23). 4:2:2/4:4:4/12-bit profiles and DCI-P3 primaries stay unknown.
- Graded export is ~1.0–1.26× the neutral cost: grades without halation/bloom are fused into the input pass; halation/bloom still take the pyramid + a second full-res pass.
- Parallel builders sharing one `CARGO_TARGET_DIR` overwrite each other's artifacts (same cargo hashes across worktrees), so tests can run another worktree's code; give concurrent worktrees their own target/build dir.
- MF limits: no B-frames, AAC max 192 kbps, moov relocation ≤ 4 GiB, no lossless H.264.
- 150% DPI untested; live drag-resize flicker not eyeballed.
- `e2e-app` npm audit: high findings only via `extract-zip` (puppeteer download, dev-only, unused).
