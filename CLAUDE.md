# CLAUDE.md (Editelier)

Follows `../CLAUDE.md` house rules (orchestrate, house style, safety, identity). Project overrides below win where they conflict.

## Before anything
Read `docs/next-session.md` first, then `docs/PLAN.md` and `docs/DECISIONS.md`. `docs/research/` is written by research agents; don't hand-edit it.

## Purpose
Free Windows-only desktop video + photo editor by Vin's Atelier: colour is the centre (one-tap cinematic looks with depth, D20), pro depth, beginner ease, everything on-device (no account, watermark, upload, ads or telemetry). **End goal (owner, 2026-11-30): an easy, simple editor that gives really good, high-quality edits and colour grades made easy. UI/UX must be clean, simple and efficient:** fewest controls by default, good results in one click, depth one click away (never cluttering the default view), plain words. Tauri 2 shell, Rust workspace core, TS + Vite UI in `ui/`, wgpu preview in a child HWND, MSIX for the Microsoft Store.

## How to work
- **All subagents run on Opus** (owner override, D17). The orchestrator still only dispatches; builders write code, in parallel, each prompt naming allowed folders, exact checks and "no push".
- Branch per milestone step (`m1-*`); commit locally; no push or merge unless the owner says so. Tag `v0.1.0` at M1.
- Record every new decision as the next `D-n` in `docs/DECISIONS.md` with reason + research link.
- Keep `docs/next-session.md`, `docs/HANDOVER.md` and `docs/NEEDS-VIN.md` current.

## Layout (planned, created in M1; full map in `docs/PLAN.md`)
`src-tauri/` shell · `crates/{core,media,media-win,media-ffmpeg,render,audio,proxy,agent}` · `crates/vendor/` (FilmCraft MIT crates, headers + PROVENANCE kept) · `xtask/` · `ui/` · `site/` (landing, after M1).
Layering: `core` and `media` are platform-free (no Windows, UI or GPU crates); checked by `cargo xtask layers`.

## Commands
- UI (in `ui/`, Node 24, `npm ci --ignore-scripts`): `npm run check` (typecheck + lint + unit), `npm run build`, `npm run test:e2e` (headless).
- Rust (planned): `cargo xtask check` (fmt --check + clippy -D warnings + test), `cargo xtask layers`, `cargo xtask accept <id>` / `--milestone mN` (see `docs/ACCEPTANCE.md`), `cargo xtask fetch-media`, `cargo xtask package` (MSIX via winapp).
- Verification tiers: root `CLAUDE.md` §4. Per change = only the checks the change touches. Perf, VMAF, E2E (WebView2 can't run headless) and MSIX ids run at milestones only.

## Safety (owner, 2026-11-30: hard rule, the app must never get the owner in trouble or get users hacked)
- Every file we open is hostile until proven otherwise (video, photo, LUT, project, journal, look files): size/dimension caps before allocation, checked maths, no panics, plain-language errors, fuzz/malformed-corpus tests for each parser.
- No network by default; the app never phones home. External links open in the browser via the allow-list. The automation channel is debug + feature-gated only and must be absent from release builds (checked each release).
- Only allow-listed IPC; every IPC input is validated in Rust. No `innerHTML`/`eval`; strict CSP. Exports never overwrite and only write to allowed folders. The FFmpeg helper runs with `-protocol_whitelist file,pipe` and argument lists (no shell).
- Dependencies: pinned, licence-checked, RustSec/npm advisories clean at each release (`cargo audit`, `cargo deny`, `npm audit`).
- Every builder brief for file input, IPC, export paths, process spawning or the webview says "treat input as hostile". The milestone test round includes a whole-app security review (not just the diff).

## Clean-room and legal (hard rules)
- Never copy proprietary assets, icons, layouts or trade dress. Never put Premiere, DaVinci, Resolve or CapCut in the name, icon, Store listing or marketing; factual comparisons in docs and descriptive keymap names only (D19).
- GPL/AGPL projects (LosslessCut, Kdenlive, Shotcut, Palmier, OpenTake, OpenChatCut) are study-only: no code, shaders or text.
- H.264/HEVC/AAC only through Media Foundation; shipped FFmpeg is our LGPL shared build with those software codecs disabled (D3). Never ship the local GPL ffmpeg (test oracle only).
- LGPL libraries only as DLLs or a helper process. No RMBG models. Every bundled third-party file goes in `THIRD_PARTY_NOTICES.md` when it lands (only what's actually in the repo).
- Test media: synthetic fixtures committed; external media fetched by manifest with SHA-256; never Pexels (D15).
- Automation channel is debug + feature-gated only (D7); run `security-review` when it or file-input code changes.
- Release checklist: `docs/LEGAL-REVIEW.md`.

## House style
House kit copied into `ui/src/house/`; `ui/public/theme-init.js` is a copy of `house/js/theme-init.js` (classic pre-paint script). Dark default. Credits card + draggable logo live in the Welcome footer and About dialog (D13). CSP is the meta tag in `ui/index.html` (mirror it in `tauri.conf.json` when the shell lands).

## Hardware
Test laptop i5-1335U / Iris Xe / 16 GB / 1920×1200 (QSV); AMD desktop from Jan 2027.

## Progress notes (every session)

Before a session ends, update `docs/next-session.md`. Both of Vin's Claude accounts start from it, and his project tracker is synced from it each day. Keep a `## Status` section at the top of that file with these five lines, current and short:

- Status: one of Next, Planning, Building, In review, Shipped, Paused
- Updated: the date (YYYY-MM-DD)
- This session: what changed
- Next step: the single next thing to do
- Waiting on Vin: anything only Vin can do, or "nothing"

At the end of every session, before reporting, update this project's row in its source tab of Vin's Projects (Focus Projects, Autopilot Projects or IRL & Robotics): status, next step, open PRs and progress toward Done when. Never edit the Now or Shipped & Upkeep tabs.

Commit it with the session's work. Skip this only when the session changed nothing.

## Done when

A signed Windows build (Microsoft Store or GitHub Release) can import clips, trim, split and join them on one track, add a title and music, and export a 1080p MP4, with a landing page and README with a demo video.

Once this is met, the project is finished: don't add features or polish, only fix real bugs.

## Safety and quality (every session)

Vin's first priority is that this project never gets him into security or legal trouble. Quality comes next. Take the time and add the free tools you need; ask before anything that costs money.

- **Secrets:** never commit keys, tokens, passwords or personal data. Use environment variables or Worker secrets, keep `.env*` and `.dev.vars` in `.gitignore`, and give `.env.example` names only. If a secret was ever committed, treat it as leaked: flag it for rotation, don't just delete the line.
- **Licences:** before adding any dependency, font, image, icon, sound, model, dataset or API, check its licence allows this use (including commercial use and redistribution in a public repo). Record what you add and its licence in `THIRD_PARTY_NOTICES.md`. Never copy code from somewhere without a compatible licence.
- **API and data terms:** read and follow each service's terms of use: rate limits, caching limits, required attribution, and whether public or commercial use is allowed. No scraping a site whose terms or robots.txt forbid it. Keep API keys server-side, and put rate limits and an origin allow-list on any proxy or Worker so it can't be abused or run up costs.
- **Personal data:** collect none unless the feature needs it, keep it on the user's device where possible, and add a short privacy note (what is collected, where it goes, how to delete it) to any app or extension that handles user data. Keep Singapore's PDPA in mind; browser extensions also need a privacy policy for store listings.
- **Trademarks and copyright:** don't use other companies' logos, names, characters, art or music unless clearly allowed. Fan projects carry a "not affiliated with or endorsed by" disclaimer and use no official assets.
- **Dependencies and CI:** prefer small, well-maintained, widely used packages; keep them patched (`npm audit`, `cargo audit`, Dependabot). Pin GitHub Actions to commit SHAs with least-privilege `permissions:` and never use `pull_request_target`. Extensions request the narrowest permissions that work.
- **Git identity:** commit and push only as `vincentwesley <221810966+vincentwesley@users.noreply.github.com>`, never as Claude or any other name. In a fresh environment, pass it on each commit (`git -c user.name=vincentwesley -c user.email=221810966+vincentwesley@users.noreply.github.com commit ...`) or set it in the repo before the first commit, and check `git log -1 --format="%an <%ae>"` before pushing. CI rejects any other identity.
- **When unsure:** don't guess on anything risky. Add it to `docs/next-session.md` under "Waiting on Vin" with what could go wrong and what you recommend, and carry on with the safe parts.
- **Design:** the shared palette, fonts and starter styles (`vincentwesley/house`) are a reference, not a rule. Adapt or drop fonts, colours and layout when another choice serves this project better; keep accessibility (contrast, reduced motion, keyboard use) either way.
