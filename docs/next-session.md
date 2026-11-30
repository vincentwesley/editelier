# Next session

## Before anything
1. Read `CLAUDE.md`, then this file, then `docs/HANDOVER.md`. Use `docs/DECISIONS.md` (D1–D22), `docs/PLAN.md`, `docs/ACCEPTANCE.md` as reference. Owner steps: `docs/NEEDS-VIN.md`.
2. `git status` + `git worktree list`: leftover worktrees under `.claude/worktrees/` are stale agent copies; remove them (`git worktree remove --force --force <path>`, then `git worktree prune`) once their branch is merged.
3. Node 24 (fnm), Rust 1.100 pinned (`rust-toolchain.toml`), VS 2022 Build Tools, tauri-cli 2.12.6, tauri-driver 2.1.0, winapp 0.8.0 are installed on the laptop. Dev FFmpeg (LGPLv3 BtbN, dev only): `scripts/fetch-ffmpeg.ps1` → `third_party/ffmpeg/`. Test media: `cargo xtask fetch-media` (runs `scripts/make-test-media.ps1`; uses the local GPL ffmpeg as generator/oracle only).

## Owner's goal (don't lose this)
Easy, really good colour-graded cinematic video AND photos (vibrant, film-like, Eyes-of-Leo style): one-tap Looks with a strength slider, skin protect, film layer, then pro depth. Colour is the centre (D20, `docs/research/06-colour-grading.md`). Photos share the video pipeline; no retouch/healing/library (D21). Each project has its own logo; the Vin's Atelier logo is only in the credits sign-off (D22, root CLAUDE.md §2).

## How to work here
- Orchestrate only; all subagents on Opus (D17). Dispatch builders with `isolation: worktree`, each told to `git reset --hard main` first, a branch name, allowed folders, exact checks, "no push". Run the Agent tool from inside the repo (cwd must be the repo, or worktree creation fails).
- Merge with `git merge --no-ff <branch>`; if code conflicts, abort and dispatch a builder to resolve (don't hand-merge code).
- Builders sometimes switch the main checkout's branch; check `git branch --show-current` is `main` before merging.
- Usage limits hit often with 4 parallel Opus builders: resume them with SendMessage after the reset instead of re-dispatching.
- Tests: always `EDITELIER_AUDIO=null` (silent sink; the owner heard a test beep once). MF encoder tests run serially (`--test-threads=1`). Never leave windows open: app runs use `--measure` (auto-exits) or the off-screen e2e (`EDITELIER_TEST_OFFSCREEN=1`). Kill `tauri-driver`/`msedgedriver` by PID after e2e.
- Memory (16 GB) is the limit: builders share `CARGO_TARGET_DIR="C:/Coding Projects/editelier/target"` with `CARGO_BUILD_JOBS=2` (cargo's lock serialises them); max 2 builders at once; worktrees lack `third_party/` and `test-media/`, so set `EDITELIER_FFMPEG_DIR` to the main checkout's `third_party/ffmpeg-lgpl/bin`.
- `cargo xtask check | layers | fetch-media | package [--dev-cert] | accept <id>|--milestone m1`.
- Security review is required whenever file input, the agent channel (`src-tauri/src/agent.rs`, debug + `agent` feature only) or network/CSP code changes.

## Current state (2026-11-30, end of session 5)
- **Released:** v0.1.0 (M1) and **v0.2.0 (M2 Looks)**, GitHub pre-releases. Landing page live: https://editelier.pages.dev (`site/`, CF Pages project `editelier`; redeploy `cd site && npm run build && npx wrangler pages deploy dist --project-name editelier --branch main`; wrangler is logged in).
- **M3 multi-track on local `main` (NOT pushed), merged so far:** S1 core v3 model (tracks, anchors, keyframes, transitions, speed, mixer state, format v3), S5 AV1+Opus export (our LGPL FFmpeg 8.1.3 + SVT-AV1 4.3.0 + libopus 1.6.1; security-reviewed), S3 multi-layer compose + transitions (2 layers 1080p 29.9 fps), S2 journal/autosave/crash recovery (security review found a junction→deletion bug; fixed + tested), S4 mixer (rubato, ebur128 meters, Broadcast −23 preset; A-QUAL-06 passes).
- **Two unfinished branches (WIP commits, unverified; resume them first):**
  - `m3-audio-fixes` (worktree `.claude/worktrees/agent-ac1411d4725c74c08`): f32le/s16le muxers added to the FFmpeg build (new build ALREADY installed in `third_party/ffmpeg-lgpl`, verify with `ffmpeg -muxers`), drop the WAV-header workaround, atempo keep-pitch A/V sync (was 8–15 ms early; target ≤ 1 ms). Was about to update docs and run checks.
  - `m3-ui` (worktree `.claude/worktrees/agent-a46c35eff711a6917`): S6 shell wiring committed (mix_live, prepare_speeds, meters invoke, new edit commands); multi-track timeline/inspector/mixer UI half done (api, mock, state, timeline, keymap edited). Also owes the stereo balance-law fix (centre = 0 dB) in mix.rs. Needs a security review (new IPC: meters + multitrack edits) before merge.
- `third_party/ffmpeg-lgpl.bak-8.1.3` and `ffmpeg-lgpl-src.bak-8.1.3` are the pre-M3 builds (keep until v0.3.0 ships).

## Direction check (2026-11-30): on track?
Goal: anyone can easily make really good cinematic colour on video **and photos**, free, on the Microsoft Store.
- **On track:** the colour pipeline (D20/D24: scene-linear grade, invertible DRT, ACEScct tone, OKLCh skin protect, film layer) is the right architecture, and Looks shipped in v0.2.0 with good perf (3.4 ms/frame).
- **Biggest risk to "really good":** the 12 looks were tuned only on synthetic charts and have never been judged on real footage. Fix without waiting for the owner: fetch a few CC BY clips (Blender open movies: street/interior/sunset/night shots, no Pexels per D15, credited in test-media/SOURCES.md) and do a look-tuning pass with before/after contact sheets; then re-shoot the landing-page screenshots from those frames (the test-pattern shots undersell the product).
- **Priority after M3:** finish M3 (≈80 % done; editing needs it), then a short **colour-quality pass** (real-footage tuning, graded export ~2× slower → fuse non-film looks into the input pass, HLG proxies on the SDR path), then **M4 photos** (in the goal; cheap because the pipeline is shared), then **M5 pro colour** (wheels, curves, LUT import, scopes). Captions/background removal (M6/M7) after that.
- **Ease of use:** only agent-driven walkthroughs so far; phone HEVC needs the paid Microsoft extension, so make the import error path very clear (link + plain words). A real first-time-user session by the owner (10 min) is worth more than another automated pass.
- **Distribution:** the Store needs the owner's Partner Center steps (NEEDS-VIN 4–5); until then testers face SmartScreen on unsigned builds.
- **Cost/limits:** Opus usage limits and 16 GB RAM are the bottleneck. Run at most 2 builders, give each a whole step, skip duplicate verification, and run e2e per spec file.

## Next (in order)
1. Resume `m3-audio-fixes` and `m3-ui` (SendMessage won't work after a compact: dispatch a builder per branch with "checkout <branch>, read the WIP commit, finish, run the checks"). Security review m3-ui. Merge both.
2. M3 exit: accept groups (CUT incl. 08/09, QUAL-06, PERF-01..04 + 2-layer phase, COL, UI per spec file incl. multitrack + recovery with `EDITELIER_E2E_KILLS=10`); update the Last run table; push main; tag v0.3.0; pre-release like v0.2.0 (bump version in src-tauri/Cargo.toml, tauri.conf.json, ui/package.json + lock); update the site's feature text and redeploy.
3. Colour-quality pass (see Direction check), then M4 photos, then M5 pro colour.
4. Dependabot PRs (windows-core 0.100 major fails CI: leave; wdio 10.2 + ui minor/patch: verify locally, merge).

## Known gaps
- 10-bit (P010) frames still go through the CPU on the zero-copy path.
- HLG/PQ/Apple Log go through the DRT (M2); HLG/PQ proxies still take the SDR path (unverified). Apple Log detection is a heuristic (ProRes + BT.2020 + unnamed transfer) with a per-media override. Video flips from display matrix not handled (rotation is). HEIC untested (no local encoder).
- Shipped ffprobe can't read H.264/HEVC bitstreams; MF fills bit depth + colour for the first video stream only (D23). 4:2:2/4:4:4/12-bit profiles and DCI-P3 primaries stay unknown.
- Graded export is ~2× the neutral cost (colour-quality pass) (grade is a second full-res pass); fuse non-film looks into the input pass if export speed with looks matters.
- MF limits: no B-frames, AAC max 192 kbps, moov relocation ≤ 4 GiB, no lossless H.264.
- 150% DPI untested; live drag-resize flicker not eyeballed.
- `e2e-app` npm audit: high findings only via `extract-zip` (puppeteer download, dev-only, unused).
