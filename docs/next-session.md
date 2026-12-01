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

## In flight (2026-11-30 night)
- **Owner rules this session:** (1) end goal = easy, simple editor with really good results and colour grading made easy; clean, simple, efficient UI (CLAUDE.md Purpose). (2) Safety is a hard rule (CLAUDE.md Safety). (3) **Testing: compile only during development** (fmt, clippy, `npm run check` typecheck/lint, the naga `shader_validates` test); builders write tests but don't run suites; one big test round per milestone.
- **On main (unpushed, 18 commits past v0.3.1), all compile-clean, tests NOT run:** M4 complete (wave 1 still import/framing/export_still; wave 2 photo UI, crop editor, Save photo, carousel + panorama split, A-QUAL-08/A-UI-08, `--milestone m4`); M5 C1 core model (wheels, curves, LUT refs by hash, bands → hue curves, format v5, framing re-validated on load); M5 C2 `.cube` parser (fuzz target in `fuzz/`); M5 R1 wheels + curves in the grade pass (baked `Rgba16Float` curve texture, LUT hook).
- **Builders running (branches in `.claude/worktrees/`; if they died, re-dispatch from the branch: "check out <branch>, read its commits/WIP, finish, compile only"):**
  - ~~`m5-lut`~~ merged (LUT store `lut_import`/`lut_list`/`lut_remove`/`dialog_open_lut`, `media.set_input_lut`, GPU tetrahedral input + creative LUTs, LUT row in UI; needs security review in the test round).
  - ~~`m5-scopes`~~ merged (GPU scopes compute + draw API, vendored filmcraft-scopes, A-QUAL-10, A-PERF-11).
- **M5 wave 3 merged 2026-12-01 (compile-clean, untested):** U1 Advanced panel (`ui/src/advanced.ts`, `curves.ts`), U2 scopes overlay in the native preview (`preview_scope`), U3 `.editelier-look` save/load (`lookfile.rs`, `look_export`/`look_import`, fuzz target). Next: the test round below.
- ~~(M5 wave 3 plan)~~ U1 Advanced grade panel (wheels with puck + ring, curves editor, HSL hue curves; Basic → Advanced → Scopes, collapsed by default, double-click reset; fix `followsProject`/`mergeParts` in `ui/src/grade.ts` for wheels/curves/lut); U2 scopes in the shell (draw next to/over the preview, toggle, 15–30 Hz while playing); U3 `.editelier-look` export/import (re-validated), match to reference later.
- **Then the big test round (M4 + M5 together):** see the checklist below. Fix failures, bump to 0.4.0 (or 0.5.0 if M5 is complete), push, tag, pre-release like v0.3.1, update site text + redeploy.
- **Milestone test round checklist:** `cargo test --workspace` once; `cargo xtask accept --milestone m4` in groups plus A-COL-06/07/08 and A-QUAL-10; A-MSIX-02..04 (owner trusted the cert); UI specs one file at a time (welcome, flows, looks, multitrack, walkthrough, recovery with `EDITELIER_E2E_KILLS=10`, photos); look contact sheets on real footage (`look_contact_sheets`, ignored test) to check nothing regressed; **whole-app security pass**: security review of the full codebase (parsers, IPC incl. lut_*/export_carousel/framing_source, export paths, LUT store, FFmpeg args, asset scope, CSP), `cargo install cargo-audit cargo-deny` + `cargo audit` + `cargo deny check advisories licenses bans`, `npm audit --omit=dev` in ui/ and site/; release exe has no agent channel (A-LEGAL-04).

## Next (in order)
1. Finish M4 (see In flight).
2. Colour follow-ups: Warm Close-up / Faded Memory / Natural sit close together on skin; A-COL-05 p95 near budget when the laptop is hot; HLG proxy SSIM headroom 0.0006.
3. M5 pro colour (wheels, curves, LUT import A-COL-06, scopes).
4. Dependabot PRs (windows-core 0.100 major fails CI: leave; wdio 10.2 + ui minor/patch: verify locally, merge).
5. M3 leftovers: track lock isn't saved (no core field); sliders commit on release; A-CUT-08 has no full multi-track framemd5; A-CUT-09 per-onset ≤ 15 ms (atempo window).

## Known gaps
- 10-bit (P010) frames still go through the CPU on the zero-copy path.
- HLG/PQ/Apple Log go through the DRT (M2); HLG/PQ/Apple Log proxies keep the source matrix, range and transfer (MF copies code values; 8-bit, luma SSIM 0.998 vs the original). Apple Log detection is a heuristic (ProRes + BT.2020 + unnamed transfer) with a per-media override. Video flips from display matrix not handled (rotation is). HEIC untested (no local encoder).
- Shipped ffprobe can't read H.264/HEVC bitstreams; MF fills bit depth + colour for the first video stream only (D23). 4:2:2/4:4:4/12-bit profiles and DCI-P3 primaries stay unknown.
- Graded export is ~1.0–1.26× the neutral cost: grades without halation/bloom are fused into the input pass; halation/bloom still take the pyramid + a second full-res pass.
- Parallel builders sharing one `CARGO_TARGET_DIR` overwrite each other's artifacts (same cargo hashes across worktrees), so tests can run another worktree's code; give concurrent worktrees their own target/build dir.
- MF limits: no B-frames, AAC max 192 kbps, moov relocation ≤ 4 GiB, no lossless H.264.
- 150% DPI untested; live drag-resize flicker not eyeballed.
- `e2e-app` npm audit: high findings only via `extract-zip` (puppeteer download, dev-only, unused).
