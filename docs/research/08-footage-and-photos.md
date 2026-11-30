# 08: Real test footage + M4 photo stack (2026-11-30)

## Footage for look tuning (fetch segments by script, never commit; credit in test-media/SOURCES.md)
| Scene | Source | Licence |
|---|---|---|
| Skin, overcast exterior, interiors | Tears of Steel graded 1080p PNG frames https://media.xiph.org/tearsofsteel/tearsofsteel-1080-png/ (or linear EXR per shot, `tearsofsteel-footage-exr/<shot>/linear_hd/`) | CC BY 3.0, "(CC) Blender Foundation \| mango.blender.org" |
| Boats, water, sky (SDR 10-bit) | Netflix ElFuente `Netflix_Boat_4096x2160_60fps_10bit_420.y4m` (8 GB, 5 s) | CC BY 4.0 (licence txt in Netflix S3 folder) |
| Crowd, skin, market | Netflix ElFuente `Netflix_FoodMarket_...y4m` (16 GB) | CC BY 4.0 |
| Tungsten bar/dinner, pier, foliage (HDR PQ) | Netflix Chimera mp4 (2.5 GB, HTTP range seek) or per-frame TIFF | CC BY 4.0 |
| Night / low light (HDR PQ) | Netflix Meridian mp4 (850 MB) | CC BY 4.0 |
| Camera log / ACES | Netflix Sparks EXR frames | CC BY 4.0 |
| HLG | EBU via DVB `DVB_7680x4320_HEVC_50fps_HLG10.ts` (60 MB) | CC BY 4.0 |

- Netflix base: `http://download.opencontent.netflix.com.s3.amazonaws.com/`. **Don't** use the xiph `derf` copies (CC BY-NC-ND notices).
- Cut segments with HTTP seek: `ffmpeg -ss 60 -t 8 -i <url> ...` (oracle ffmpeg, test-only) or fetch 120–240 PNG/TIFF frames.
- No CC BY neon-street footage found; Meridian + Chimera BarScene cover night/interior.

## M4 photo stack (licences checked 2026-11-30)
- JPEG/PNG/WebP/TIFF, 16-bit/f32: `image` 0.25 (MIT/Apache).
- HEIC/AVIF: WIC (OS; HEIC needs HEIF + HEVC extensions, same as D23). Keeps LGPL libheif out.
- RAW: WIC + Microsoft Raw Image Extension; 16-bit output needs a spike. `rawler`/`rawloader`/`imagepipe` are LGPL: avoid.
- EXIF: `kamadak-exif` (BSD-2) read; `little_exif` (MIT/Apache) write.
- ICC: `moxcms` (BSD-3/Apache, pure Rust); `lcms2` (MIT) fallback.
- Pipeline: decode to f32 linear → existing D20 grade path.
- Photo CC0 test sets: raw.pixls.us (CC0 subset), Wikimedia CC-Zero.

## Features users expect (prior art: photo modes in pro NLEs, Lightroom-class apps)
1. Albums/carousels with one look synced across photos. 2. One-tap looks, copy/paste settings, before/after. 3. Crop/straighten + 1:1, 4:5, 9:16. 4. Local masks (brush, linear, radial; later subject/sky). 5. Spot heal; export with quality/size/profile.
