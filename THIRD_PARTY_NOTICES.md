# Third-party notices

Paths below are relative to `ui/src/house/`.

Bundled fonts (`fonts/`), all under the SIL Open Font License 1.1, full text in `fonts/OFL.txt`:
- Space Grotesk
- Inter
- Silkscreen
- JetBrains Mono

Pixel kit and icons (`pixel/`, `icons/`):

| Asset | Author | Source | Licence | Files |
|---|---|---|---|---|
| 1-Bit Pack (tiles cut from the monochrome sheet) | Kenney | https://kenney.nl/assets/1-bit-pack | CC0 1.0 | `pixel/icons.png`, `pixel/deco.png`, `pixel/404.png` |
| Pixel UI Pack (`9-Slice/Ancient/grey.png` reduced to an outline ring) | Kenney | https://kenney.nl/assets/pixel-ui-pack | CC0 1.0 | `pixel/frame.png` |
| Cursor Pixel Pack 1.0 (tiles 26 and 134 of `tilemap_packed.png`) | Kenney | https://kenney.nl/assets/cursor-pixel-pack | CC0 1.0 | `pixel/cursors/pointer.png`, `pixel/cursors/hand.png`, `pixel/cursors/LICENSE.txt` |
| Coins, Gems, etc. 2.0 (five sprites cut from the sheet) | GreatDocBrown | https://greatdocbrown.itch.io/coins-gems-etc | CC0 1.0 | `pixel/loot.png` |
| Pixelarticons 2.4.2 | Gerrit Halfmann | https://github.com/halfmage/pixelarticons | MIT (`icons/LICENSE`) | `icons/*.svg` (`alert.svg` is `warning-diamond`) |
| ZzFX Micro 1.4.0 (ES module, lazy AudioContext) | Frank Force | https://github.com/KilledByAPixel/ZzFX | MIT | `js/zzfx.js` |


Vendored Rust source (`crates/vendor/`), each with its licence file and a `PROVENANCE` note:

| Crate | Author | Source | Licence | Files |
|---|---|---|---|---|
| craft-time (Tick, TimeRange, FrameRate subset) | ArtCraft Team and the craft-libs contributors | https://github.com/storytold/craft-libs/tree/a4db799563c9ccd7217e1731ec34c58f6ba57248/crates/time | MIT (dual MIT OR Apache-2.0 upstream; taken under MIT, `LICENSE-MIT`) | `crates/vendor/craft-time/src/lib.rs` |
| filmcraft-scopes (waveform, parade, histogram, YUV vectorscope subset; test-only CPU reference, not in the app) | ArtCraft Team and the FilmCraft contributors | https://github.com/storytold/filmcraft/tree/2d1d1b6920cf14c166e1b2bc73ba8208def150c9/crates/scopes | MIT (dual MIT OR Apache-2.0 upstream; taken under MIT, `LICENSE-MIT`) | `crates/vendor/filmcraft-scopes/src/lib.rs` |

Commissioned artwork and the credits character are **all rights reserved, not MIT**: see `NOTICE.md`.

## Rust crates (`crates/editelier-media`)

Compiled into the app, all permissive: `windows`/`windows-core` 0.62 (MIT OR Apache-2.0), `serde_json` (MIT OR Apache-2.0), `rubato` 5.1.0 (pinned; FFT resampling to 48 kHz and `Async` sinc varispeed for speed changes) + `audioadapter*`, `rustfft`, `num-*`, `transpose`, `strength_reduce`, `primal-check` (MIT OR Apache-2.0), `realfft`, `windowfunctions`, `zmij` (MIT), `audio-codec-algorithms` (0BSD OR Apache-2.0), `memchr` (Unlicense OR MIT), `unicode-ident` (MIT OR Apache-2.0 AND Unicode-3.0). Stills (D27): `image` 0.25.10 (pinned, codecs jpeg/png/webp/tiff only; MIT OR Apache-2.0) with `zune-jpeg`/`zune-core` (MIT OR Apache-2.0 OR Zlib), `png`, `image-webp`, `weezl`, `quick-error` (MIT OR Apache-2.0), `tiff` and `fax` (MIT), `bytemuck` (Zlib OR Apache-2.0 OR MIT), `byteorder-lite` (Unlicense OR MIT); `kamadak-exif` 0.6.2 (pinned; BSD-2-Clause, Copyright (c) 2016 KAMADA Ken'ichi) with `mutate_once` (BSD-2-Clause, same author); `moxcms` 0.8.1 (pinned; BSD-3-Clause OR Apache-2.0, Radzivon Bartoshyk) with `pxfm` (BSD-3-Clause OR Apache-2.0); `half` 2.7.1 (MIT OR Apache-2.0). The BSD-2/BSD-3 notices are reproduced in the release `LICENSE.txt` bundle. Full list: `cargo tree -p editelier-media -e normal -f "{p} {l}"`.

## Title fonts (`crates/editelier-render/fonts/`)

Static TTF instances (converted from the house kit's WOFF2 variable fonts with fontTools: woff2 → ttf, `wght` pinned) of the same OFL 1.1 fonts, compiled into the app for title rendering; full licence text in `crates/editelier-render/fonts/OFL.txt`. No Reserved Font Names are declared.
- `SpaceGrotesk-Bold.ttf`: Space Grotesk, wght 700, Copyright 2020 The Space Grotesk Project Authors
- `Inter-SemiBold.ttf`: Inter, wght 600, Copyright (c) 2016 The Inter Project Authors
- `JetBrainsMono-Bold.ttf`: JetBrains Mono, wght 700, Copyright 2020 The JetBrains Mono Project Authors

## Rust crates (`crates/editelier-render`)

All permissive: `wgpu` 30 and its `wgpu-*`/`naga` crates (MIT OR Apache-2.0), `cosmic-text` 0.19, `fontdb`, `swash`, `skrifa`/`read-fonts`, `harfrust`, `unicode-*` (MIT OR Apache-2.0; `unicode-linebreak` Apache-2.0), `slotmap`, `foldhash` (Zlib), `libloading` (ISC), `codespan-reporting` (Apache-2.0), `self_cell` (Apache-2.0 OR GPL-2.0-only; taken under Apache-2.0). Full list: `cargo tree -p editelier-render -e normal -f "{p} {l}"`.

ACEScct curve constants (Academy S-2016-001), Apache-2.0, https://github.com/aces-aswf/aces — used in `crates/editelier-render/src/shaders.wgsl` (`lin_to_cct` / `cct_to_lin`).

## Rust crates (`src-tauri`, the app)

Beyond the crates above and Tauri's own (listed in `docs/spikes/preview-surface.md`): `cpal` 0.18 (Apache-2.0) with `dasp_*` (MIT OR Apache-2.0) for audio output, `tauri-plugin-dialog` 2.8 (Apache-2.0 OR MIT) with `rfd` (MIT) for file pickers, `ebur128` 0.1.11 (MIT, pinned, via `editelier-export`: export loudness and the live mixer meters), `png` 0.18 with `fdeflate`/`flate2`/`miniz_oxide`/`crc32fast` (MIT OR Apache-2.0) and `base64` 0.23 (MIT OR Apache-2.0) for look thumbnails. Full list: `cargo tree -p editelier -e normal -f "{p} {l}"`.

## MPL-2.0 Rust crates (compiled into the app, unmodified)

Pulled in by Tauri (`tauri-utils` → `dom_query`; `dirs` → `dirs-sys`). Used as published on crates.io, with no changes; their source is at the links below (MPL-2.0 §3.2). Licence text: https://mozilla.org/MPL/2.0/

| Crate | Version | Source | Licence |
|---|---|---|---|
| cssparser | 0.37.0 | https://crates.io/crates/cssparser, https://github.com/servo/rust-cssparser | MPL-2.0 |
| cssparser-macros | 0.7.1 | https://crates.io/crates/cssparser-macros, https://github.com/servo/rust-cssparser | MPL-2.0 |
| selectors | 0.38.0 | https://crates.io/crates/selectors, https://github.com/servo/stylo | MPL-2.0 |
| dtoa-short | 0.3.5 | https://crates.io/crates/dtoa-short, https://github.com/upsuper/dtoa-short | MPL-2.0 |
| option-ext | 0.2.0 | https://crates.io/crates/option-ext, https://github.com/soc/option-ext | MPL-2.0 |

## FFmpeg (not in the repo; bundled in the MSIX and the portable ZIP)

Shipped builds bundle our own FFmpeg 8.1.3 build (`packaging/build-ffmpeg.sh` → gitignored `third_party/ffmpeg-lgpl/`, D3): `ffmpeg.exe`, `ffprobe.exe` and the `av*`/`sw*` DLLs under **LGPL-2.1-or-later** (no gpl/version3/nonfree; no software H.264/HEVC/AAC). Statically linked into those DLLs: **dav1d 1.5.5** (VideoLAN, BSD-2-Clause, https://code.videolan.org/videolan/dav1d), **zlib 1.3.1** (Jean-loup Gailly and Mark Adler, Zlib licence, https://zlib.net), **SVT-AV1 4.3.0** (Alliance for Open Media, BSD-3-Clause-Clear, plus the Alliance for Open Media Patent License 1.0, https://gitlab.com/AOMediaCodec/SVT-AV1) for AV1 encode, and **libopus 1.6.1** (Xiph.Org Foundation and contributors, BSD-3-Clause, https://opus-codec.org) for Opus encode. All licence texts are in the build's `LICENSE.txt`, which `cargo xtask package` (and `package --portable`) writes to `licences/FFmpeg/LICENSE.txt` beside `licences/FFmpeg/SVT-AV1-PATENTS.txt` (the AOM patent licence on its own) and `licences/FFmpeg/BUILD-FFMPEG.txt` (configure line + versions). Source: https://ffmpeg.org; the exact source archives and build script are attached to each GitHub Release.

Dev builds may instead use a BtbN `lgpl-shared` build (`scripts/fetch-ffmpeg.ps1` → `third_party/ffmpeg/`, LGPL-3.0-or-later, contains the software H.264/HEVC/AAC codecs); it is never shipped.

## MSIX package (`packaging/`)

Visual assets in `packaging/Assets/` are generated from Editelier's own mark (`brand/`, D22), all rights reserved (see `NOTICE.md`), not MIT. The package also carries `LICENSE`, `NOTICE.md`, this file and the fonts' `OFL.txt` under `licences/`.
