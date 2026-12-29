# Built-in looks (MIT, clean-room)

The 12 looks of R06 §6.2 (`docs/research/06-colour-grading.md`), embedded by `src/grade.rs` with
`include_str!` and validated by `Library::builtin()`. Our own names only: no film-stock, brand or
third-party LUT names. Each file is `{ id, name, blurb, version, params: LookParams, film: Film }`;
a missing field is identity, so files list only what the look changes.

## How R06 table values map to fields

| Field | Unit / range | Identity |
|---|---|---|
| `exposure` | EV, −3..3 | 0 |
| `temp`, `tint` | −1..1 (positive = warmer / more magenta) | 0 |
| `contrast` | multiplier around `pivot` in ACEScct log, 0.25..2.5 | 1 |
| `pivot` | ACEScct code value, 0..1 | 0.413588 (18 % grey) |
| `toe`, `shoulder` | −1..1; positive = harder (deeper toe, shoulder that allows clip), negative = softer | 0 |
| `black_lift` | output code values after the DRT, 0..64 per channel `[r, g, b]` | `[0, 0, 0]` |
| `white_cap` | output code value after the DRT, 128..255 | 255 |
| `sat` | OKLCh chroma multiplier, 0..2 | 1 |
| `vibrance` | −1..1 | 0 |
| `split.sh_hue`, `split.hi_hue` | OKLCh hue degrees, 0..360 | 0 |
| `split.sh_amt`, `split.hi_amt` | 0..1 | 0 |
| `split.balance` | −1..1; positive = shadow tint reaches higher | 0 |
| `bands[8]` | hue centres 30, 60, 100, 140, 200, 260, 300, 330° (red, orange, yellow, green, cyan, blue, purple, magenta); loaded as flat `curves.hue_hue` / `hue_sat` / `hue_lum` points (D28), which blend exactly like the M2 bands | |
| `bands[i].hue_shift` | OKLCh degrees, −45..45 | 0 |
| `bands[i].sat` | multiplier, 0..2 | 1 |
| `bands[i].lum` | −1..1, weighted by chroma | 0 |
| `mix` | mono luminance weights `[r, g, b]`, each 0..1; used when `sat` pulls toward 0 | none |
| `film.halation`, `bloom`, `grain`, `vignette` | 0..1 | 0 |
| `film.halation_radius` | relative, 0.25..4 (1 = "mid") | 1 |
| `film.grain_size` | output pixels, 0.5..4 | 1 |
| `film.matte` | bar aspect ratio, 1..3 | none |

Strength (0–150 %) lerps every value from identity and clamps to these ranges; hues, `mix` and
`matte` are kept as-is for any strength above 0. Film amounts scale with strength too, except that
grain stays at the look's own amount above 100 %.

## Approximations (R06 values the D24 model has no field for)

- **Mid split tones** (Quiet Street, Warm Close-up): folded into the nearest shadow/highlight tint
  plus `balance`.
- **Warm Close-up skin rotate +10° / skin sat 0.9**: the orange band (60°, where skin sits).
- **Print Classic "density"** (lum −0.15 × chroma): `lum −0.15` on all 8 bands (bands are chroma
  weighted).
- **Teal & Ember skin protect min 0.8**: the optional look field `skin_protect_min` (0..1);
  `Grade::resolve` uses max(grade `skin_protect`, look minimum).
- **Natural "auto Fix"**: auto exposure/WB is a separate feature; the look is contrast 1.05 only.
- **Sunlit Film "yellow-green" band**: the yellow band (100°).
