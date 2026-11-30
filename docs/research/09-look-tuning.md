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

## Known limits
- **HDR highlights keep full chroma: fixed (drt-white, 2026-11-30).** `drt()` now has a path to white: past a start norm n0, Oklab chroma is scaled toward the achromatic axis at constant L and hue (then max(R,G,B) restored), kept chroma 1 / (1 + 0.15 s^2), s = stops above n0. HDR/log sources start at n0 = 2 (one stop over reference white); SDR starts at n0 = W = 8, which the inverse DRT never produces, so the neutral SDR round trip stays exact (A-COL-01) and only grades pushed past W bleach. An exactly invertible in-range version was tried and dropped: undoing the compression puts saturated near-white SDR pixels on large negative scene values, and the f16 scene texture then costs up to 9/255 on the round trip. Sunlit Film and Golden Hour at 150 % on the Chimera trail no longer go neon; SDR sheets are unchanged; goldens regenerated for Sunlit Film and Golden Hour only.
- **A-COL-05 "regression" after the retune (4.4-7.2 ms): not the retune.** Look and film values don't change GPU work (no data-dependent branches; flags only test > 0). Per-pass timestamps at a good clock: grade pass ~2.2-3, prefilter 0.33, 4 down 0.15, 4 up 0.2-0.4, grain 0.1 ms. The Iris Xe steps its clock down within seconds of the timing loop (even neutral reads 0.5-1.7 ms), and the test timed 100 % last, after three other variants, hence "150 % faster than 100 %". Fix: time the budgeted look first; luminance tone curve folded into the rgb call as a 4th lane (bit-identical, fewer transcendentals). On a warm-but-idle laptop 3.31-3.71 ms p95; back-to-back after heavy builds it still reaches ~5-6 ms, so run A-COL-05 on a cooled machine.
- HDR scenes render darker than their SDR grades (203-nit white maps to scene 1.0, about code 0.75 after the DRT); looks were judged mainly on the SDR frames.
