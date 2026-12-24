# Editelier

Editelier is a free video and photo editor for Windows by Vin's Atelier. Trim and arrange clips, touch up photos and export, in a fast native app built with Tauri 2 (Rust core, TypeScript + Vite UI) and packaged as MSIX. Everything happens on your machine: no account, no cloud, no uploads.

Status: test builds. The latest is [v0.5.0](https://github.com/vincentwesley/editelier/releases/tag/v0.5.0) (photos and pro colour), unsigned, for testers. How it gets to the Microsoft Store: `docs/RELEASE.md`. Plan and decisions: `docs/PLAN.md`, `docs/DECISIONS.md`; privacy policy: `docs/PRIVACY.md`.

Website: https://editelier.pages.dev (source in `site/`, see `site/README.md`).

## Run the UI
```
cd ui
npm ci --ignore-scripts
npm run dev        # browser preview of the UI shell
npm run check      # typecheck + lint + unit
npm run build      # ui/dist (Tauri frontendDist)
```

## Package
`cargo xtask package` builds the MSIX; `cargo xtask package --portable` builds `target/package/Editelier-<version>-portable-x64.zip` for GitHub Releases (see `packaging/PORTABLE.md`, including how to replace the LGPL FFmpeg).

## Secrets, network and data
- Secrets: none.
- Network calls: none. No telemetry, no analytics.
- Data: all media and projects stay on your device. The UI stores only small preferences (theme, logo size) in local storage.

## Credits
Designed and built by Vin, Vin's Atelier (https://vwesley.dev). Vin's Atelier logo by Portus Workstation, Instagram @portus_workstation (art) and @wason25_pz (main). The Editelier logo (`brand/`) is Editelier's own mark. Both logos are all rights reserved (see `NOTICE.md`), not covered by the MIT licence.

## Licence
MIT, see `LICENSE`; reserved artwork in `NOTICE.md`; third-party material in `THIRD_PARTY_NOTICES.md`.

Provided as is, no warranty.
