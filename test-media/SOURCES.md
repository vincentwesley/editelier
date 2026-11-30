# Test media

Everything here except this file is gitignored and **self-generated**: run `scripts/make-test-media.ps1` (needs the local system `ffmpeg` on PATH, the GPL test oracle; it never ships). Add `-Force` to regenerate. No third-party footage, no people (except `real/`, below).

| File | What it tests |
|---|---|
| `cfr30_1080p_h264_aac.mp4` | 1080p30 H.264 (GOP 60, 2 B-frames) + AAC 48 kHz, burned frame numbers, BT.709 tags |
| `ntsc2997_720p_h264.mp4` / `ntsc5994_720p_h264.mp4` | 30000/1001 and 60000/1001 rates |
| `uhd60_h264.mp4` | 4K60 H.264 (proxy speed) |
| `vfr_jitter_720p_h264.mp4` | VFR: PTS jitter < half a frame + every 7th frame dropped, 90 kHz timescale |
| `hlg10_720p_hevc.mp4` | HEVC Main10, BT.2020 + HLG tags (MF decode needs the HEVC Video Extensions) |
| `rot90_h264.mov` | MOV with a 90° display matrix |
| `vp9_opus_360p.mkv` | VP9 + Opus (royalty-free path) |
| `still_alpha.png`, `still.jpg` | stills (PNG with alpha) |
| `still16.png`, `still16.tif`, `still.webp`, `still_9000x3000.jpg` | M4 stills (A-IMPORT-04): `testsrc2` as 16-bit PNG and TIFF, lossless WebP, and a 27 MP JPEG wider than the 8192 px upload limit; all self-made, CC0 |
| `tone_48k.wav`, `tone_44k.mp3` | PCM 48 kHz stereo, MP3 44.1 kHz (resample path) |
| `marker_360p_h264_aac.mp4` | 640x360 H.264 with an asymmetric corner marker (red top-left, lime top-right, blue bottom-left) |
| `phone_rot90cw_h264.mp4` | the marker clip remuxed with a phone-style display matrix: rotate 90° clockwise (ffprobe rotation −90) |
| `av_offset_h264_aac.mp4` | audio starts 250 ms after video (empty edit) + AAC priming edit + B-frame composition edit; 1 kHz burst at exactly 1.000 s |
| `loud_peaky_44k.wav` | quiet 220 Hz bed + near-full-scale transients at 44.1 kHz: reaching −14 LUFS needs the true-peak limiter |
| `orient_base.jpg`, `orient_1.jpg` … `orient_8.jpg` | the corner marker as a JPEG; `orient_N` adds an Exif APP1 with Orientation = N (same stored pixels) |
| `orient_base.png`, `orient_6.png` | the marker as PNG; `orient_6` adds an `eXIf` chunk with Orientation = 6 |
| `bench20_1080p30.mp4`, `bench20_2160p30.mp4` | 20 s 1080p30 / 4K30 H.264 (GOP 60) + AAC for the ignored `export_bench` / `preview_bench` |

Sources: FFmpeg `testsrc2`, `sine` and `drawtext` (Windows Consolas font, only to render digits into local files). Tests in `crates/editelier-media/tests/media.rs` skip with a message when a file is missing. Oracle frames come from the system ffmpeg (`EDITELIER_ORACLE_FFMPEG` overrides the path).

Not yet covered: HEIC (no local encoder; it goes through the same WIC orientation path), real phone VFR/HDR clips (owner-shot, see `docs/ACCEPTANCE.md`).

## `real/`: third-party CC BY stills for look tuning (dev only)

Fetched by `cargo xtask fetch-media --real` (`scripts/fetch-real-footage.ps1`, sequential, SHA-256 pinned), about 430 MB. Used by the ignored `look_contact_sheets` test (contact sheets in `qa-output/looks/`). The frames themselves are never committed or shipped. Frames with actors are never published (the actors keep their portrait rights); only the four people-free `nf-chimera-*` frames marked below appear, graded, in the landing-page screenshots (`site/public/shots/`, made with `e2e-app/shots/site-shots.spec.mjs`), credited on the site.

| File | Source | Licence | Credit |
|---|---|---|---|
| `tos-01200-neon-console.png`, `tos-02800-night-city.png`, `tos-04400-lamp-interior.png`, `tos-06000-tungsten-faces.png`, `tos-07600-skin-closeup.png`, `tos-08400-canal-daylight.png`, `tos-09200-skin-exterior.png`, `tos-11600-bright-sky.png`, `tos-13200-vfx-warm.png` | Tears of Steel graded 1920x800 8-bit PNG frames (number = frame), https://media.xiph.org/tearsofsteel/tearsofsteel-1080-png/ (hashes from its `SHA256SUMS.txt`) | CC BY 3.0 | (CC) Blender Foundation \| mango.blender.org |
| `nf-chimera-00719-daylight-trail.tif` | Netflix Open Content, Chimera 23.98p 16-bit P3-D65 PQ TIFF frame 719, http://download.opencontent.netflix.com.s3.amazonaws.com/Chimera/tif_DCI4k2398p/ | CC BY 4.0 | Netflix, Inc., Chimera (Netflix Open Content) |
| `nf-chimera-01798-bar-tungsten.tif`, `nf-chimera-07792-dinner-closeup.tif` | Chimera 59.94p TIFF frames 1798 and 7792, `.../Chimera/tif_DCI4k5994p/` | CC BY 4.0 | Netflix, Inc., Chimera (Netflix Open Content) |
| `nf-meridian-15584-night-car.tif` | Meridian 59.94p TIFF frame 15584, `.../Meridian/tiffs/` | CC BY 4.0 | Netflix, Inc., Meridian (Netflix Open Content) |
| `nf-chimera-01319-wind-sculpture.tif` (site) | Chimera 23.98p TIFF frame 1319 (wind sculpture), `.../Chimera/tif_DCI4k2398p/`; no people | CC BY 4.0 | Netflix, Inc., Chimera (Netflix Open Content) |
| `nf-chimera-71329-hills-city.tif`, `nf-chimera-89310-planets.tif`, `nf-chimera-96496-canyon.tif` (site) | Chimera 59.94p TIFF frames 71329 (hills over the city), 89310 (hanging planet models), 96496 (canyon), `.../Chimera/tif_DCI4k5994p/`; no people | CC BY 4.0 | Netflix, Inc., Chimera (Netflix Open Content) |

Netflix files come from Netflix's own S3 bucket only (not the xiph `derf` copies, which carry different notices); the licence text sits next to each title as `creative-commons-attribution-4-intl-public-license.txt`. The test feeds the TIFFs to the renderer as BT.2020 PQ P010 and the first one also as HLG (converted with the dev ffmpeg's `zscale`, reference white 203 nits).

Not fetched: the EBU/DVB 8K HLG clip (`DVB_7680x4320_HEVC_50fps_HLG10.ts`, CC BY 4.0, 60 MB) sits behind a name/e-mail + reCAPTCHA form on https://dvb.org/?p=24755, so it can't be scripted. Drop it into `real/` by hand if wanted (the test only reads `.png`/`.tif` today).
