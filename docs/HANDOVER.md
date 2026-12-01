# Handover

Updated at each stopping point. Current: **v0.5.0 (M4 photos + M5 pro colour) released; site updated; next: look polish + M6 captions** (see docs/next-session.md).

## Done + verified
- M0: research `docs/research/01–06`, decisions D1–D24, plan, acceptance, legal review, privacy, needs-Vin. Public repo `vincentwesley/editelier`.
- **M1 (tagged `v0.1.0`)**: editing core, media (probe incl. MF colour fill D23, index, MF decode, proxies, EXIF, A/V offset), renderer (grade stage, titles, NV12, orientation), playback, export (MF QSV/AMF/NVENC/software, presets, loudness), UI (welcome, editor, timeline, keymaps, export dialog, About + credits card), own LGPLv2.1 FFmpeg 8.1.3, MSIX (dev-signed) + portable ZIP (`cargo xtask package [--dev-cert|--portable]`), Windows CI.
- Acceptance (M1, 2026-11-28): see `docs/ACCEPTANCE.md` "Last run": CUT/QUAL/PERF/UI/COL-01/IMPORT/LEGAL pass (some partial); MSIX-02..04 blocked on the dev cert. Perf: export 1080p 4.0×, 4K 1.85× realtime; 4K proxy preview 60 fps.
- Usability walkthroughs (first-timer, pro switcher) + design review: `docs/usability/2026-11-28-m1.md`; fixes merged.
- Legal review 2026-11-28: portable ZIP + FFmpeg swap steps, not-affiliated note, MPL notices, external links open in the browser (allow-listed, only app schemes navigate the window), privacy wording.
- **Release:** https://github.com/vincentwesley/editelier/releases/tag/v0.1.0 (portable ZIP, test-signed MSIX + .cer, FFmpeg source zip, SHA256SUMS).
- **M2 Looks (on main, not tagged):** D24 grade model (core), 12 built-in looks (MIT JSON), strength 0–150 %, skin protect, fused WGSL grade (Fix → ACEScct Look → DRT → film: halation/bloom/grain/vignette/matte), HLG/PQ input, before/after, look thumbnails, grade commands (Tauri + agent), Looks panel UI. Auto Fix, Apple Log input, skin mask overlay. Grade cost 3.36 ms p95 at 1080p on Iris Xe (A-COL-01..05 pass). Security review clean.
- **M3 multi-track (tagged `v0.3.0`)**: free tracks + anchors, keyframes, transitions, rational speed (keep-pitch), mixer (balance pan, meters, Broadcast −23), AV1/Opus export via our LGPL FFmpeg, crash journal + recovery, multi-track UI. M3 accept: `docs/ACCEPTANCE.md` Last run (M3).

## Not done + why
- MSIX install checks A-MSIX-02..04: cert now trusted (2026-11-30); run them in the next milestone test round.
- M2 remainder done (auto Fix, Apple Log, skin mask, A-COL-02..05 pass). M1 accept on M2 code: groups 1 + PERF pass (perf regression fixed); A-UI-01..06 still to run (low-memory guard stopped it twice); main not pushed until it passes.
- Owner footage for C-colour / C-phone-* fixtures (NEEDS-VIN).

## Needs Vin
See `docs/NEEDS-VIN.md`.
