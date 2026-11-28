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

## Current state (2026-11-28, end of session 4)
- **v0.1.0 released** (GitHub pre-release, tag `v0.1.0` at 147b20b): portable ZIP, test-signed MSIX + `.cer`, FFmpeg LGPL source zip, SHA256SUMS. M1 acceptance "Last run" table in `docs/ACCEPTANCE.md`; usability walkthroughs `docs/usability/2026-11-28-m1.md`; legal review ticked (2026-11-28).
- **M2 Looks is on local `main`, NOT pushed** (ahead of origin; see `git log origin/main..main`): D24 grade model + 12 looks (core), fused WGSL grade + film layer + HLG/PQ/Apple Log input + skin mask + auto Fix (render), grade commands/thumbnails/before-after (shell + agent), Looks panel (UI), D25 (Apple Log detection). A-COL-01..05 pass (A-COL-05: 3.36 ms p95 at 1080p, budget 5). Workspace tests, clippy, UI check/build/Playwright all green. Security review of the new IPC: clean.
- **M2 exit status (2026-11-28 evening):** on M2 main, group 1 (CUT/QUAL/IMPORT/LEGAL/MSIX-01) 18/18 pass; PERF-01..04 pass after the regression fix (neutral export back to v0.1.0 speed, 4K proxy 59.7 fps; a 100 % look roughly doubles export time). **Still to run: A-UI-01..06** (stopped twice by the low-memory guard; close Discord/Chrome first). If green: push main (CI skip list already covers the M2 GPU tests), update the Last run table, tag `v0.2.0` + pre-release like v0.1.0 (`cargo xtask package --dev-cert` and `--portable`).
- **Shared-target gotcha:** binaries built from a builder worktree embed that worktree's path (`CARGO_MANIFEST_DIR`). After worktrees are removed, `touch xtask/src/main.rs` (and rebuild the app) before running `cargo xtask` from main, or npm calls fail with "directory name is invalid". `test-media/` can vanish: `cargo xtask fetch-media` regenerates it.

## Next (in order)
1. M2 exit (above), then try the looks on real footage (owner clips in `test-media/owner/` when they exist) and tune look JSON in `crates/editelier-core/looks/`.
2. Landing page (`site/`, Astro, Cloudflare; D18), needs the owner's wrangler login.
3. M3 multi-track (PLAN.md).
4. Dependabot PRs open on GitHub (windows-core 0.100 major, wdio 10.2, ui minor/patch): check and merge locally if green.

## Known gaps
- 10-bit (P010) frames still go through the CPU on the zero-copy path.
- HLG/PQ/Apple Log go through the DRT (M2); HLG/PQ proxies still take the SDR path (unverified). Apple Log detection is a heuristic (ProRes + BT.2020 + unnamed transfer) with a per-media override. Video flips from display matrix not handled (rotation is). HEIC untested (no local encoder).
- Shipped ffprobe can't read H.264/HEVC bitstreams; MF fills bit depth + colour for the first video stream only (D23). 4:2:2/4:4:4/12-bit profiles and DCI-P3 primaries stay unknown.
- Graded export is ~2× the neutral cost (grade is a second full-res pass); fuse non-film looks into the input pass if export speed with looks matters.
- MF limits: no B-frames, AAC max 192 kbps, moov relocation ≤ 4 GiB, no lossless H.264.
- 150% DPI untested; live drag-resize flicker not eyeballed.
- `e2e-app` npm audit: high findings only via `extract-zip` (puppeteer download, dev-only, unused).
