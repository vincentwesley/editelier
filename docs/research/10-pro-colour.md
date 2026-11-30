# 10: M5 pro colour research (2026-11-30, scout)

## Fix first
- D20 `.cube` limits clash: 3D size up to 256 vs 64 MB file cap (256³ text ≈ 300+ MB). Cap 3D at 129 (common: 17/33/65) or say the file cap governs.
- `filmcraft-scopes` (named in PLAN M5 + D2) isn't vendored yet; only `crates/vendor/craft-time`.

## Wheels
- In the Look's ACEScct stage (D20). ASC CDL per channel `clamp(in*slope+offset)^power`; skip CDL sat (OKLCh covers it). Lift = `x + lift*(1-x)`, Gamma = power, Gain = slope around pivot, Offset = add (log offset = linear multiply).
- Log wheels (shadow/mid/high) = three ACEScct offsets weighted by smooth range masks reusing pivot/toe/shoulder.
- Puck = chroma vector converted to luma-neutral RGB deltas (Rec.709 weights sum 0); ring = equal RGB. Core stores `[r,g,b]` per wheel.
- Wheels not skin-protected by default (deliberate balance); maybe 0.3× on the puck if skin drifts. Record in a D-n.

## Curves
- RGB/luma display-referred (after DRT, before lift/cap); hue-vs-hue/sat/lum + lum-vs-sat in OKLCh. Migrate `bands[8]` to 8 hue-curve points so goldens stay.
- Fritsch–Carlson monotone cubic (periodic variant for hue). Bake to 1D LUTs: 1024 entries `Rgba16Float` (filterable) or `R32Float` + manual lerp; hue 360 entries, repeat. Neutral = skip flag (A-COL-01 bit-exact).

## .cube LUTs
- Adobe Cube 1.0: TITLE, LUT_1D_SIZE, LUT_3D_SIZE, DOMAIN_MIN/MAX, `#` comments, rows R fastest. Resolve dialect: `LUT_1D/3D_INPUT_RANGE`, 1D shaper + 3D in one file. Accept both. (Verify against the spec PDF.)
- Manual tetrahedral on GPU (trilinear misses A-COL-06's 1/1023): 3D `Rgba32Float`, 4 `textureLoad`s.
- Input LUT per media (camera log → 709, then inverse DRT) vs creative LUT after DRT, strength mixed in ACEScct.
- Crates: `lut-cube` (custom licence) ✗, `lut_parser` (2019) ✗, `colorbox` (MIT/Apache) reference only → own ~200-line parser: size cap before read, UTF-8, line cap 1 KiB, header state machine, checked_mul sizes, finite |v| ≤ 1e4, exact count, error enum, cargo-fuzz.

## Scopes
- wgpu-drawn (D1), second surface/HWND region, no canvas readback. Input: graded display frame downsampled ~480×270.
- Compute with atomics: waveform/parade W×256(×3), histogram 256×4 with workgroup-shared atomics, vectorscope 256×256 Cb/Cr with skin line (~123°, verify). Log-mapped glow resolve.
- Budget ~1 ms Iris Xe; every frame paused, 15–30 Hz playing, skip hidden. Prior art: aras-p 2025 (atomics), Oscillio scope testing (±1 px tolerance). No MIT/Apache wgpu scope crate; `cuneus` CC BY-NC-SA ✗. CPU `filmcraft-scopes` = A-QUAL-10 reference.

## UX
- One growing panel: Basic → Advanced (wheels, curves, HSL, LUT) → Scopes. Double-click resets; section reset; Alt+click resets all (one undo each). Arrow nudge (Shift coarse, Ctrl fine), focusable pucks with aria labels. `set_grade` parts gain wheels/curves/lut; `.editelier-look` export. A/B: `\` + split, up to 4 grade versions per clip, reference still.

## Order (no shared files per wave)
1. C1 core model (wheels/curves/lut refs, bands → curves) ‖ C2 `.cube` parser + fuzz ‖ C3 vendor filmcraft-scopes + GPU scope compute.
2. R1 wheels/curves WGSL + baking ‖ R2 LUT upload + tetrahedral (`lut.wgsl`, one hook line owned by R1) ‖ R3 scope surface.
3. U1 Advanced panel ‖ U2 scopes UI + LUT import ‖ U3 look export/import, match to reference.

## Acceptance ideas
A-COL-07 (neutral wheels/curves bit-exact; log offset = linear multiply within 1e-4; puck changes luma ≤ 0.5 %), A-COL-08 (monotone curves, zero overshoot; bands→curves goldens hold), A-COL-06 additions (identity 33³/65³ within 1/1023; shaper+3D vs CPU; both dialects), A-QUAL-10 (GPU vs CPU scopes ±1), scopes ≤ 1 ms p95.

Sources: ASC CDL (Wikipedia), Autodesk CTF CDL docs, BMD forum cube thread, docs.rs colorbox, lib.rs lut-cube, aras-p.info 2025-08-24, datum-website Oscillio scope testing.
