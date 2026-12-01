# e2e-app: real-app UI tests (D8)

WebdriverIO + `@wdio/tauri-service` (official `tauri-driver`, matching msedgedriver auto-downloaded) driving the **debug** build with the agent channel (D7). Milestone-only: WebView2 can't run headless, so the window is placed off-screen (`EDITELIER_TEST_OFFSCREEN=1`) and never shows on the desktop.

Setup (once): `cargo install tauri-driver --version 2.1.0 --locked`, `scripts/fetch-ffmpeg.ps1`, system `ffmpeg`/`ffprobe` on PATH (GPL test oracle: makes the synthetic clips and probes the export; never shipped).

Run:

```sh
npm --prefix ui run build                                   # UI embedded via custom-protocol
cargo build -p editelier --features agent,custom-protocol   # debug only; release + agent is a compile error
cd e2e-app && npm ci --ignore-scripts && npm test
```

One spec: `npx wdio run wdio.conf.mjs --spec test/multitrack.spec.mjs`. From a git worktree (no `third_party/` of its own) with a shared `CARGO_TARGET_DIR`, set `EDITELIER_APP=<target>/debug/editelier.exe` and `EDITELIER_FFMPEG_DIR=<main checkout>/third_party/ffmpeg-lgpl/bin`, else imports fail with "The FFmpeg helper is missing".

The suite sets `EDITELIER_AGENT=1`, `EDITELIER_AUDIO=null` (no sound) and `EDITELIER_TEST_OFFSCREEN=1`. Native pickers are never opened (they would show a window): media comes in through the agent's `import_media` (the shell's drop path) and the export folder picker answers with `EDITELIER_TEST_EXPORT_DIR` (debug + agent builds only, compiled out of release), so one flow clicks the real Export button and one runs `export_start`; "Save look…"/"Load look…" use `e2e.editelier-look` in that folder (same gate, `test/advanced.spec.mjs`). Media and the export go to `%TEMP%\editelier-e2e*`; the app's data and cache (crash journals, recent list) go to `%TEMP%\editelier-e2e-data` via `EDITELIER_TEST_DATA_DIR` (debug + agent only), and leftover journals are cleared before each spec file. `test/recovery.spec.mjs` (A-UI-07) kills the app by PID `EDITELIER_E2E_KILLS` times (default 3; 10 at milestones) and checks the recovery banner and timeline. `onComplete` stops the `tauri-driver`/`msedgedriver`/app PIDs the run started (`cargo xtask accept` keeps the same cleanup as a backstop). `agent.mjs` is the pipe client (`%TEMP%\editelier-agent.json` holds the pipe name and token while the app runs).
