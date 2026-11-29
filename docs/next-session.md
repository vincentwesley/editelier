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

## Current state (2026-11-29, session 5)
- **Released:** v0.1.0 (M1) and **v0.2.0 (M2 Looks)** as GitHub pre-releases (portable ZIP, test-signed MSIX + .cer, FFmpeg source zip, SHA256SUMS). Acceptance tables in `docs/ACCEPTANCE.md` (M2 + M1 "Last run").
- **Landing page live:** https://editelier.pages.dev (Astro in `site/`, Cloudflare Pages direct upload, project `editelier`; redeploy: `cd site && npm run build && npx wrangler pages deploy dist --project-name editelier --branch main`). Screenshots are real app captures of the synthetic test pattern; replace with owner footage shots when available.
- **M3 multi-track in progress** (D26, R07 `docs/research/07-multitrack.md`): wave 1 = S1 core v3 (`m3-core`) ‖ S5 AV1/Opus (`m3-av1`, rebuilds our LGPL FFmpeg with SVT-AV1 + libopus; old build backed up to `third_party/ffmpeg-lgpl.bak-8.1.3`). Then wave 2 S2 journal ‖ S3 compose, wave 3 S4 mixer ‖ S6 UI.
- Owner steps rewritten as click-by-click in `docs/NEEDS-VIN.md`.

## Next (in order)
1. Finish M3 waves 1–3, security review (journal = file writes; FFmpeg helper pipe), M3 accept ids in groups (A-UI suite per spec file; whole suite > 10 min), tag v0.3.0 + release + redeploy site text.
2. When owner footage exists: tune looks in `crates/editelier-core/looks/`, re-shoot site screenshots.
3. Dependabot PRs on GitHub (windows-core 0.100 major fails CI — leave until a deliberate upgrade; wdio 10.2 + ui minor/patch: verify locally and merge).

## Known gaps
- 10-bit (P010) frames still go through the CPU on the zero-copy path.
- HLG/PQ/Apple Log go through the DRT (M2); HLG/PQ proxies still take the SDR path (unverified). Apple Log detection is a heuristic (ProRes + BT.2020 + unnamed transfer) with a per-media override. Video flips from display matrix not handled (rotation is). HEIC untested (no local encoder).
- Shipped ffprobe can't read H.264/HEVC bitstreams; MF fills bit depth + colour for the first video stream only (D23). 4:2:2/4:4:4/12-bit profiles and DCI-P3 primaries stay unknown.
- Graded export is ~2× the neutral cost (grade is a second full-res pass); fuse non-film looks into the input pass if export speed with looks matters.
- MF limits: no B-frames, AAC max 192 kbps, moov relocation ≤ 4 GiB, no lossless H.264.
- 150% DPI untested; live drag-resize flicker not eyeballed.
- `e2e-app` npm audit: high findings only via `extract-zip` (puppeteer download, dev-only, unused).
