# 09: Look tuning on real footage (2026-11-30)

First pass of the 12 built-in looks on real frames instead of synthetic charts: 9 Tears of Steel SDR PNGs (skin close-ups, tungsten interior, canal daylight, bright sky, night city, neon console, VFX) and 4 Netflix PQ TIFFs (Chimera daylight trail, bar, dinner close-up; Meridian night car), the first TIFF also as HLG. Sources and licences: `test-media/SOURCES.md`.

Reproduce: `cargo xtask fetch-media --real`, then `cargo test -p editelier-render --test render -- --ignored look_contact_sheets` writes `qa-output/looks/<frame>-100.png` / `-150.png` (source + every look, labelled). Three render/review rounds.

## Pipeline fixes (`crates/editelier-render/src/shaders.wgsl`)
- **Chroma boosts fade out near black** (`look()`): vibrance and band/global sat > 1 lifted 8-bit chroma noise in near-black vignettes into purple/olive blotches (Clean Pop, Teal & Ember on the night city). Boosts now fade in over Oklab L 0.05..0.16; cuts are untouched.
- **Skin mask reads chroma relative to L above 1.2, L gate 2.2..3.0** (`skin_mask()`): Oklab chroma grows with intensity, so sunlit HDR skin and bright SDR skin highlights fell outside the 0.13..0.18 chroma / 1.4..1.8 L gates and lost protection (Sunlit Film turned HDR faces red).
- **Halation mask saturates** (`fs_grade`): `glow.a / (1 + glow.a)`; an HDR sky has many times an SDR white's energy and the unbounded mask painted nearby faces red.

## Per look (before → after)
| Look | Before on real footage | Change |
|---|---|---|
| Sunlit Film | HDR: neon red faces and hills; highlights yellow-green; purple shadows on night skin at 150 % | hi split hue 105→80, amt 0.3→0.25; sh 260/0.35→240/0.25; exposure 0.4→0.3, contrast 1.35→1.3, sat 0.95→0.9, red band 1.6→1.35, halation 0.5→0.25 |
| Quiet Street | grey, slightly green skin | sat 0.55→0.65; lift [9,13,13]→[8,11,13] (less green) |
| Blue Hour Room | cyan-shifted whites, mint skies | hi split 185/0.45→205/0.3, sh 215/0.15→225/0.2; exposure −0.7→−0.5; lift [6,15,15]→[5,11,15]; cap 215→225 |
| Warm Close-up | flat, muddy olive (cap 200, green lift, yellow-green highlights, warm shadows) | rebuilt to its blurb: temp +0.18, warm highlights (65°, 0.25) over a cool fill (225°, 0.15); cap 238, lift [6,8,12], exposure −0.15, skin rotate +10→+4 |
| Clean Pop | olive cast on foliage at 150 %, shadow blotches | vibrance 0.35→0.3, green band 1.15→1.1 (+ near-black fix) |
| Golden Hour | pale salmon skies | hi split hue 70→65, amt 0.3→0.22 |
| Teal & Ember | teal on dark skin, cream skies at 150 % | sh amt 0.3→0.22, hi amt 0.25→0.18 |
| Faded Memory | olive-tinted highlights | hi split 85/0.2→75/0.15; lift [22,22,22]→[21,20,22] |
| Print Classic | night faces crushed to black at 150 % | contrast 1.25→1.2, toe 0.4→0.3 |
| Neon Night | barely distinct from Natural on neon scenes | purple band sat 1.2 (with cyan/magenta 1.35) |
| Silver | good | unchanged |
| Natural | good ("just fixed") | unchanged |

## Known limit (not fixed: renderer structure)
- **HDR highlights keep full chroma.** `drt()` (shaders.wgsl, the max(R,G,B) ratio-preserving curve) has no path to white, and PQ/HLG sources reach scene values far above SDR's ~8 with their saturation intact. Warm looks at 150 % on sunlit HDR (Sunlit Film, Golden Hour on the Chimera trail) still go neon orange. SDR is fine because graded SDR sources arrive already desaturated near white. Fix: a highlight chroma roll-off (path to white) for HDR inputs, applied before or inside the DRT without touching the SDR inverse (A-COL-01).
- HDR scenes render darker than their SDR grades (203-nit white maps to scene 1.0, about code 0.75 after the DRT); looks were judged mainly on the SDR frames.
