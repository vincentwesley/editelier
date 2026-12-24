//! GPU tests: neutral grade round trip (A-COL-01), look golden frames (A-COL-02), strength
//! (A-COL-03), skin protect (A-COL-04), grade cost (A-COL-05) and the title golden frame
//! (A-QUAL-03). Skip with a message when no GPU adapter is present. `UPDATE_GOLDEN=1` rewrites
//! goldens.

use editelier_core::{
    Curve, CurveKind, Fix, Grade, Library, ResolvedGrade, Tick, TitleClip, TitleStyle, Wheels, Xf,
    wheel_rgb,
};
use editelier_render::*;
use std::path::{Path, PathBuf};

/// One device for the whole test binary. A device per test made the Vulkan loader crash now and then on
/// Linux: it isn't safe to name objects on one instance while another thread takes a second one down.
fn gpu() -> Option<Gpu> {
    static GPU: std::sync::OnceLock<Option<Gpu>> = std::sync::OnceLock::new();
    GPU.get_or_init(|| {
        // CI sets EDITELIER_REQUIRE_GPU so a missing driver fails instead of skipping every test.
        Gpu::headless()
            .map_err(|e| match std::env::var_os("EDITELIER_REQUIRE_GPU") {
                Some(_) => panic!("{e}"),
                None => eprintln!("SKIP: {e}"),
            })
            .ok()
    })
    .clone()
}

/// Smooth in-gamut test image: hue/value ramps that stay away from clipping.
fn ramp(w: usize, h: usize) -> Vec<u8> {
    let mut v = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        for x in 0..w {
            let (fx, fy) = (x as f32 / w as f32, y as f32 / h as f32);
            let r = 40.0 + 170.0 * fx;
            let g = 30.0 + 180.0 * fy;
            let b = 200.0 - 150.0 * (fx * 0.6 + fy * 0.4);
            v.extend([r as u8, g as u8, b as u8, 255]);
        }
    }
    v
}

#[test]
fn neutral_grade_round_trips_nv12_709_limited() {
    let Some(gpu) = gpu() else { return };
    let (w, h) = (320usize, 180usize);
    let nv12 = editelier_export::rgba_to_nv12(&ramp(w, h), w, h).unwrap();
    let mut r = Renderer::new(&gpu, Fonts::bundled());
    r.upload(&SourceFrame {
        width: w as u32,
        height: h as u32,
        pixels: Pixels::Nv12 {
            data: &nv12,
            stride: w,
        },
        color: SourceColor {
            matrix: Matrix::Bt709,
            full_range: false,
            transfer: Transfer::Sdr,
            input_lut: None,
        },
        orient: Orient::default(),
    })
    .unwrap();
    r.compose((w as u32, h as u32), &[], 1.0);
    let out = r.read_nv12().unwrap();
    let worst = nv12
        .iter()
        .zip(&out)
        .map(|(a, b)| a.abs_diff(*b))
        .max()
        .unwrap();
    assert!(worst <= 1, "max code difference {worst}");
}

#[test]
fn neutral_grade_round_trips_rgba_still() {
    let Some(gpu) = gpu() else { return };
    let (w, h) = (256usize, 64usize);
    // Every code value 0..=255 per channel, plus a smooth ramp: still images use the full range.
    let mut img = ramp(w, h);
    for x in 0..w {
        img[x * 4..x * 4 + 3].copy_from_slice(&[x as u8, (255 - x) as u8, (x * 7 % 256) as u8]);
    }
    let mut r = Renderer::new(&gpu, Fonts::bundled());
    r.upload(&SourceFrame {
        width: w as u32,
        height: h as u32,
        pixels: Pixels::Rgba8 {
            data: &img,
            stride: w * 4,
        },
        color: SourceColor {
            matrix: Matrix::Bt709,
            full_range: true,
            transfer: Transfer::Sdr,
            input_lut: None,
        },
        orient: Orient::default(),
    })
    .unwrap();
    r.compose((w as u32, h as u32), &[], 1.0);
    let out = r.read_rgba8().unwrap();
    let worst = img
        .iter()
        .zip(&out)
        .map(|(a, b)| a.abs_diff(*b))
        .max()
        .unwrap();
    assert!(worst <= 1, "max difference {worst}/255");
}

fn golden_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden")
}

fn read_png(p: &Path) -> Option<(u32, u32, Vec<u8>)> {
    let dec = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(p).ok()?));
    let mut rd = dec.read_info().ok()?;
    let mut buf = vec![0; rd.output_buffer_size()?];
    let info = rd.next_frame(&mut buf).ok()?;
    buf.truncate(info.buffer_size());
    Some((info.width, info.height, buf))
}

fn write_png(p: &Path, w: u32, h: u32, rgba: &[u8]) {
    let f = std::io::BufWriter::new(std::fs::File::create(p).unwrap());
    let mut e = png::Encoder::new(f, w, h);
    e.set_color(png::ColorType::Rgba);
    e.set_depth(png::BitDepth::Eight);
    e.write_header().unwrap().write_image_data(rgba).unwrap();
}

/// A-QUAL-03 thresholds on two RGBA8 frames: (pixels off by > 2/255, luma SSIM, pass).
fn qual03(golden: &[u8], actual: &[u8], w: u32, h: u32) -> (usize, f64, bool) {
    let px = (w * h) as usize;
    let bad = (0..px)
        .filter(|i| (0..3).any(|c| golden[i * 4 + c].abs_diff(actual[i * 4 + c]) > 2))
        .count();
    let luma = |v: &[u8]| -> Vec<u8> {
        v.chunks(4)
            .map(|p| ((p[0] as u32 * 54 + p[1] as u32 * 183 + p[2] as u32 * 19) >> 8) as u8)
            .collect()
    };
    let s = ssim(&luma(golden), &luma(actual), w as usize, h as usize);
    (bad, s, bad * 1000 <= px && s >= 0.995)
}

/// A-QUAL-03 compare: max Δ ≤ 2/255 on ≥ 99.9 % of pixels and luma SSIM ≥ 0.995. On failure
/// writes the actual frame and a ×8 diff next to the test binary.
fn check_golden(name: &str, w: u32, h: u32, actual: &[u8]) {
    let path = golden_dir().join(format!("{name}.png"));
    if std::env::var_os("UPDATE_GOLDEN").is_some() || !path.is_file() {
        write_png(&path, w, h, actual);
        eprintln!("wrote golden {}", path.display());
        return;
    }
    let (gw, gh, golden) = read_png(&path).expect("golden png");
    assert_eq!((gw, gh), (w, h), "golden size");
    let (bad, s, ok) = qual03(&golden, actual, w, h);
    if !ok {
        let out = std::env::temp_dir().join("editelier-render-golden");
        std::fs::create_dir_all(&out).unwrap();
        write_png(&out.join(format!("{name}.actual.png")), w, h, actual);
        let diff: Vec<u8> = golden
            .iter()
            .zip(actual)
            .enumerate()
            .map(|(i, (a, b))| {
                if i % 4 == 3 {
                    255
                } else {
                    a.abs_diff(*b).saturating_mul(8)
                }
            })
            .collect();
        write_png(&out.join(format!("{name}.diff.png")), w, h, &diff);
        panic!(
            "{name}: {bad} pixels off by > 2, SSIM {s:.4}; see {}",
            out.display()
        );
    }
}

#[test]
fn title_golden_frame() {
    let Some(gpu) = gpu() else { return };
    let mut r = Renderer::new(&gpu, Fonts::bundled());
    let title = TitleClip {
        id: 1,
        start: Tick::ZERO,
        duration: Tick(1),
        text: "Editelier 0123\nTitles in Space Grotesk".into(),
        style: TitleStyle {
            font: "Space Grotesk".into(),
            size: 40.0,
            color: [255, 214, 120, 255],
        },
        position: [0.5, 0.5],
    };
    let lower = TitleClip {
        id: 2,
        text: "Inter lower third".into(),
        style: TitleStyle {
            font: "Inter".into(),
            size: 24.0,
            color: [255, 255, 255, 200],
        },
        position: [0.5, 0.85],
        ..title.clone()
    };
    r.compose((640, 360), &[&title, &lower], 1.0);
    let out = r.read_rgba8().unwrap();
    // Something was drawn, in the title colour.
    assert!(out.chunks(4).any(|p| p == [255, 214, 120, 255]));
    check_golden("title", 640, 360, &out);
}

#[test]
fn letterbox_keeps_bars_black() {
    let Some(gpu) = gpu() else { return };
    let img = [200u8, 200, 200, 255].repeat(160 * 90);
    let mut r = Renderer::new(&gpu, Fonts::bundled());
    r.upload(&SourceFrame {
        width: 160,
        height: 90,
        pixels: Pixels::Rgba8 {
            data: &img,
            stride: 640,
        },
        color: SourceColor {
            matrix: Matrix::Bt709,
            full_range: true,
            transfer: Transfer::Sdr,
            input_lut: None,
        },
        orient: Orient::default(),
    })
    .unwrap();
    r.compose((90, 160), &[], 1.0);
    let out = r.read_rgba8().unwrap();
    let px = |x: usize, y: usize| &out[(y * 90 + x) * 4..(y * 90 + x) * 4 + 3];
    assert_eq!(px(45, 5), [0, 0, 0]);
    assert_eq!(px(45, 80), [200, 200, 200]);
}

#[test]
fn orientation_turns_the_clip_upright() {
    let Some(gpu) = gpu() else { return };
    // 4x2 stored picture: red top-left, green top-right, blue bottom-left, white bottom-right.
    let (red, green, blue, white) = ([255, 0, 0], [0, 255, 0], [0, 0, 255], [255, 255, 255]);
    let px = |c: [u8; 3]| [c[0], c[1], c[2], 255];
    let img: Vec<u8> = [red, red, green, green, blue, blue, white, white]
        .into_iter()
        .flat_map(px)
        .collect();
    // Expected upright corners (TL, TR, BL, BR) per EXIF code, from the EXIF definitions.
    let cases = [
        (1, [red, green, blue, white]),
        (2, [green, red, white, blue]),
        (3, [white, blue, green, red]),
        (4, [blue, white, red, green]),
        (5, [red, blue, green, white]),
        (6, [blue, red, white, green]),
        (7, [white, green, blue, red]),
        (8, [green, white, red, blue]),
    ];
    let mut r = Renderer::new(&gpu, Fonts::bundled());
    for (code, want) in cases {
        let o = Orient(code);
        r.upload(&SourceFrame {
            width: 4,
            height: 2,
            pixels: Pixels::Rgba8 {
                data: &img,
                stride: 16,
            },
            color: SourceColor {
                matrix: Matrix::Bt709,
                full_range: true,
                transfer: Transfer::Sdr,
                input_lut: None,
            },
            orient: o,
        })
        .unwrap();
        let (w, h) = o.size((40, 20));
        r.compose((w, h), &[], 1.0);
        let out = r.read_rgba8().unwrap();
        let at = |x: u32, y: u32| {
            let i = ((y * w + x) * 4) as usize;
            [out[i], out[i + 1], out[i + 2]]
        };
        let got = [at(1, 1), at(w - 2, 1), at(1, h - 2), at(w - 2, h - 2)];
        assert_eq!(got, want, "EXIF {code}");
    }
}

// ---- Grade (D24): synthetic charts, looks, skin protect, cost.

const CW: usize = 160;
const CH: usize = 90;

/// Oklab from linear Rec.709 (Ottosson).
fn oklab(c: [f32; 3]) -> [f32; 3] {
    let m = |r: [f32; 3]| r[0] * c[0] + r[1] * c[1] + r[2] * c[2];
    let l = m([0.412_221_46, 0.536_332_55, 0.051_445_995]).cbrt();
    let mm = m([0.211_903_5, 0.680_699_5, 0.107_396_96]).cbrt();
    let s = m([0.088_302_46, 0.281_718_85, 0.629_978_7]).cbrt();
    [
        0.210_454_26 * l + 0.793_617_8 * mm - 0.004_072_047 * s,
        1.977_998_5 * l - 2.428_592_2 * mm + 0.450_593_7 * s,
        0.025_904_037 * l + 0.782_771_77 * mm - 0.808_675_77 * s,
    ]
}

fn from_oklab([l, a, b]: [f32; 3]) -> [f32; 3] {
    let l_ = (l + 0.396_337_78 * a + 0.215_803_76 * b).powi(3);
    let m_ = (l - 0.105_561_346 * a - 0.063_854_17 * b).powi(3);
    let s_ = (l - 0.089_484_18 * a - 1.291_485_5 * b).powi(3);
    [
        4.076_741_7 * l_ - 3.307_711_6 * m_ + 0.230_969_94 * s_,
        -1.268_438 * l_ + 2.609_757_4 * m_ - 0.341_319_38 * s_,
        -0.004_196_086_3 * l_ - 0.703_418_6 * m_ + 1.707_614_7 * s_,
    ]
}

/// OKLCh (L, C, hue degrees) of RGB code values, read as BT.1886 display light.
fn lch(code: [f32; 3]) -> [f32; 3] {
    let [l, a, b] = oklab(code.map(|v| (v / 255.0).powf(2.4)));
    let h = b.atan2(a).to_degrees();
    [l, a.hypot(b), if h < 0.0 { h + 360.0 } else { h }]
}

fn to_code(lin: [f32; 3]) -> [u8; 3] {
    lin.map(|v| (v.clamp(0.0, 1.0).powf(1.0 / 2.4) * 255.0).round() as u8)
}

/// Skin patches along the vectorscope I-line (123°): BT.709 Y' and Cb/Cr amount.
const SKIN: [(f32, f32); 8] = [
    (0.35, 0.06),
    (0.42, 0.08),
    (0.5, 0.1),
    (0.55, 0.07),
    (0.62, 0.11),
    (0.68, 0.09),
    (0.74, 0.08),
    (0.8, 0.06),
];

fn skin_code((y, s): (f32, f32)) -> [u8; 3] {
    let a = 123f32.to_radians();
    let (cb, cr) = (s * a.cos(), s * a.sin());
    let r = y + 1.5748 * cr;
    let b = y + 1.8556 * cb;
    let g = (y - 0.2126 * r - 0.0722 * b) / 0.7152;
    [r, g, b].map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
}

/// Chart regions: (name, x0, y0, x1, y1).
const REGIONS: [(&str, usize, usize, usize, usize); 3] = [
    ("grey", 0, 0, 160, 20),
    ("colour", 0, 30, 160, 60),
    ("skin", 0, 60, 160, 90),
];

/// Synthetic chart, RGBA8 full range. `F-chart-grey` (rows 0..30): 16-step grey ramp, then a dark
/// strip with three white squares (halation/bloom sources); colour patches (rows 30..60): the 8
/// band hues at two lightness/chroma levels; `F-chart-skin` (rows 60..90): 8 I-line skin patches.
fn chart() -> Vec<u8> {
    let mut v = vec![0u8; CW * CH * 4];
    for y in 0..CH {
        for x in 0..CW {
            let c: [u8; 3] = match y {
                0..20 => [(x / 10 * 17) as u8; 3],
                20..30 if (x % 50) >= 20 && (x % 50) < 30 => [255; 3],
                20..30 => [30; 3],
                30..60 => {
                    let hue = [30.0f32, 60.0, 100.0, 140.0, 200.0, 260.0, 300.0, 330.0][x / 20];
                    let (l, c) = if y < 45 { (0.7, 0.12) } else { (0.5, 0.08) };
                    let h = hue.to_radians();
                    to_code(from_oklab([l, c * h.cos(), c * h.sin()]))
                }
                _ => skin_code(SKIN[x / 20]),
            };
            v[(y * CW + x) * 4..][..4].copy_from_slice(&[c[0], c[1], c[2], 255]);
        }
    }
    v
}

fn chart_renderer(gpu: &Gpu) -> Renderer {
    let img = chart();
    let mut r = Renderer::new(gpu, Fonts::bundled());
    r.upload(&SourceFrame {
        width: CW as u32,
        height: CH as u32,
        pixels: Pixels::Rgba8 {
            data: &img,
            stride: CW * 4,
        },
        color: SourceColor {
            matrix: Matrix::Bt709,
            full_range: true,
            transfer: Transfer::Sdr,
            input_lut: None,
        },
        orient: Orient::default(),
    })
    .unwrap();
    r
}

fn graded(r: &mut Renderer, g: &ResolvedGrade, frame: u64) -> Vec<u8> {
    r.set_grade(g, frame);
    r.compose((CW as u32, CH as u32), &[], 1.0);
    r.read_rgba8().unwrap()
}

/// The neutral grade fused into the upload draws the same linear canvas as the separate grade
/// pass it skips.
#[test]
fn fused_neutral_upload_matches_the_grade_pass() {
    let Some(gpu) = gpu() else { return };
    let mut r = chart_renderer(&gpu);
    r.compose((CW as u32, CH as u32), &[], 1.0);
    let fused = r.read_linear().unwrap();
    let kick = ResolvedGrade {
        skin_protect: -1.0,
        ..neutral_grade()
    };
    r.set_grade(&kick, 0);
    r.compose((CW as u32, CH as u32), &[], 1.0);
    let pass = r.read_linear().unwrap();
    assert_eq!(fused, pass);
}

/// Every look without halation/bloom, fused into the upload, draws the same linear canvas as
/// the separate grade pass (grain, vignette, matte and mono included).
#[test]
fn fused_look_upload_matches_the_grade_pass() {
    let Some(gpu) = gpu() else { return };
    let mut r = chart_renderer(&gpu);
    let img = chart();
    let kick = ResolvedGrade {
        skin_protect: -1.0,
        ..neutral_grade()
    };
    for l in Library::builtin().looks() {
        let mut g = look(&l.id, 1.0, 0.7);
        g.film.halation = 0.0;
        g.film.bloom = 0.0;
        g.film.matte = Some(2.39);
        r.set_grade(&g, 7);
        upload_still(&mut r, 0, &img, CW, CH);
        r.compose((CW as u32, CH as u32), &[], 1.0);
        let fused = r.read_linear().unwrap();
        r.set_grade(&kick, 7);
        r.set_grade(&g, 7);
        r.compose((CW as u32, CH as u32), &[], 1.0);
        // The two shader modules compile separately: allow one f16 step.
        let pass = r.read_linear().unwrap();
        let off = fused
            .iter()
            .zip(&pass)
            .filter(|(a, b)| (*a - *b).abs() > a.abs().max(b.abs()) / 1024.0)
            .count();
        assert_eq!(off, 0, "{}", l.id);
    }
}

fn look(id: &str, strength: f32, skin_protect: f32) -> ResolvedGrade {
    Grade {
        look: Some(id.into()),
        strength,
        skin_protect,
        ..Grade::default()
    }
    .resolve(Library::builtin())
}

/// Mean code value of a 6x6 block centred in the 20x10 skin patch `i` (rows 70..80).
fn skin_patch(out: &[u8], i: usize) -> [f32; 3] {
    let mut acc = [0.0f32; 3];
    for y in 72..78 {
        for x in i * 20 + 7..i * 20 + 13 {
            for (c, a) in acc.iter_mut().enumerate() {
                *a += out[(y * CW + x) * 4 + c] as f32 / 36.0;
            }
        }
    }
    acc
}

fn hue_diff(a: f32, b: f32) -> f32 {
    ((a - b + 540.0) % 360.0 - 180.0).abs()
}

#[test]
fn look_golden_frames() {
    let Some(gpu) = gpu() else { return };
    let mut r = chart_renderer(&gpu);
    for l in Library::builtin().looks() {
        let out = graded(&mut r, &look(&l.id, 1.0, 0.7), 7);
        let stats: Vec<String> = REGIONS
            .iter()
            .map(|&(name, x0, y0, x1, y1)| {
                let (mut sl, mut sc, mut n) = (0.0, 0.0, 0.0);
                for y in y0..y1 {
                    for x in x0..x1 {
                        let p = &out[(y * CW + x) * 4..][..3];
                        let [l, c, _] = lch([p[0] as f32, p[1] as f32, p[2] as f32]);
                        (sl, sc, n) = (sl + l, sc + c, n + 1.0);
                    }
                }
                format!("{name} L {:.3} C {:.3}", sl / n, sc / n)
            })
            .collect();
        eprintln!("{:<15} {}", l.id, stats.join(" | "));
        check_golden(&format!("look-{}", l.id), CW as u32, CH as u32, &out);
    }
}

#[test]
fn strength_zero_is_identity_and_150_stays_finite() {
    let Some(gpu) = gpu() else { return };
    let mut r = chart_renderer(&gpu);
    let neutral = graded(&mut r, &neutral_grade(), 0);
    let worst = neutral
        .iter()
        .zip(chart())
        .map(|(a, b)| a.abs_diff(b))
        .max();
    assert!(worst <= Some(1), "neutral chart round-trips: {worst:?}");
    for l in Library::builtin().looks() {
        assert_eq!(
            graded(&mut r, &look(&l.id, 0.0, 0.7), 0),
            neutral,
            "{} at 0 %",
            l.id
        );
        r.set_grade(&look(&l.id, 1.5, 0.7), 3);
        r.compose((CW as u32, CH as u32), &[], 1.0);
        let lin = r.read_linear().unwrap();
        assert!(
            lin.iter().all(|v| v.is_finite() && *v >= 0.0 && *v <= 1.0),
            "{} at 150 %: non-finite or out-of-range output",
            l.id
        );
    }
}

#[test]
fn skin_protect_keeps_skin_on_the_line() {
    let Some(gpu) = gpu() else { return };
    let mut r = chart_renderer(&gpu);
    let src = chart();
    // Worst skin-patch hue shift per look, protect on (default 0.7) and off.
    let worst = |r: &mut Renderer, id: &str, protect: f32| {
        let out = graded(r, &look(id, 1.0, protect), 0);
        (0..SKIN.len())
            .filter_map(|i| {
                let [_, _, h0] = lch(skin_patch(&src, i));
                let [_, c, h] = lch(skin_patch(&out, i));
                // Mono looks leave no hue to keep.
                (c >= 0.02).then(|| hue_diff(h, h0))
            })
            .fold(0.0f32, f32::max)
    };
    let (mut on_max, mut off_max, mut bad) = (0.0f32, 0.0f32, Vec::new());
    for l in Library::builtin().looks() {
        let (on, off) = (worst(&mut r, &l.id, 0.7), worst(&mut r, &l.id, 0.0));
        eprintln!(
            "skin hue shift {:<15} protect on {on:5.1} deg, off {off:5.1} deg",
            l.id
        );
        if on > 15.0 {
            bad.push(format!("{} {on:.1}", l.id));
        }
        (on_max, off_max) = (on_max.max(on), off_max.max(off));
    }
    assert!(bad.is_empty(), "skin off the line by > 15 deg: {bad:?}");
    assert!(off_max > on_max, "protect off shows the raw shift");
}

/// A lit face in a dim room, 20 steps from shade to highlight: at 150 % no look may colour part
/// of it far more than the source. Sunlit Film turned the lit side of the dinner close-up orange:
/// code (164, 109, 84), scaled here from 0.5 to 1.05, came out (215, 100, 18).
#[test]
fn dim_skin_keeps_its_colour_at_150() {
    let Some(gpu) = gpu() else { return };
    let mut r = Renderer::new(&gpu, Fonts::bundled());
    let steps: Vec<[u8; 3]> = (0..20)
        .map(|i| {
            let k = 0.5 + 0.55 * i as f32 / 19.0;
            [164.0, 109.0, 84.0].map(|v: f32| (v * k).round() as u8)
        })
        .collect();
    let img: Vec<u8> = (0..CW * CH)
        .flat_map(|i| {
            let c = steps[i % CW / 8];
            [c[0], c[1], c[2], 255]
        })
        .collect();
    upload_still(&mut r, 0, &img, CW, CH);
    let mut bad = Vec::new();
    for l in Library::builtin().looks() {
        let mut g = look(&l.id, 1.5, 0.7);
        g.film = Default::default();
        let out = graded(&mut r, &g, 0);
        // OKLCh chroma over lightness, against the source's: how much more colourful it got.
        let push = (0..20)
            .map(|i| {
                let p = &out[(40 * CW + i * 8 + 4) * 4..][..3];
                let sat = |c: [f32; 3]| {
                    let [l, c, _] = lch(c);
                    c / l.max(0.05)
                };
                sat([p[0] as f32, p[1] as f32, p[2] as f32]) / sat(steps[i].map(|v| v as f32))
            })
            .fold(0.0f32, f32::max);
        eprintln!("{:<15} skin saturation up to x{push:.2}", l.id);
        if push > 1.65 {
            bad.push(format!("{} x{push:.2}", l.id));
        }
    }
    assert!(bad.is_empty(), "skin over-coloured: {}", bad.join(", "));
}

/// Near-black greys with a trace of red, as in a dark corner: contrast must not turn them red
/// (Clean Pop and Teal & Ember did). Red may not lead the other channels by more than it did in
/// the source, for the looks that add no warmth to the shadows.
#[test]
fn near_black_gains_no_red() {
    let Some(gpu) = gpu() else { return };
    let mut r = Renderer::new(&gpu, Fonts::bundled());
    let src = |x: usize| -> [u8; 3] {
        let v = (x / 2) as u8;
        [v + 4, v, v]
    };
    let img: Vec<u8> = (0..CW * CH)
        .flat_map(|i| {
            let c = src(i % CW);
            [c[0], c[1], c[2], 255]
        })
        .collect();
    upload_still(&mut r, 0, &img, CW, CH);
    let mut bad = Vec::new();
    for id in ["clean-pop", "teal-and-ember", "print-classic", "natural"] {
        for strength in [1.0, 1.5] {
            let mut g = look(id, strength, 0.7);
            g.film = Default::default();
            let out = graded(&mut r, &g, 0);
            let lead = (0..CW)
                .map(|x| {
                    let p = &out[(40 * CW + x) * 4..][..3];
                    p[0] as i32 - p[1].max(p[2]) as i32
                })
                .max()
                .unwrap();
            eprintln!(
                "{id:<15} at {:.0} %: red leads by up to {lead}",
                strength * 100.0
            );
            if lead > 6 {
                bad.push(format!("{id} at {strength}: {lead}"));
            }
        }
    }
    assert!(bad.is_empty(), "red in near-black: {}", bad.join(", "));
}

#[test]
fn before_after_and_thumbnails() {
    let Some(gpu) = gpu() else { return };
    let mut r = chart_renderer(&gpu);
    let neutral = graded(&mut r, &neutral_grade(), 0);
    let g = look("silver", 1.0, 0.7);
    let silver = graded(&mut r, &g, 0);
    r.set_bypass(BeforeAfter::Full);
    assert_eq!(graded(&mut r, &g, 0), neutral, "full before = source");
    r.set_bypass(BeforeAfter::SplitAt(0.5));
    let split = graded(&mut r, &g, 0);
    let px = |v: &[u8], x: usize, y: usize| v[(y * CW + x) * 4..][..3].to_vec();
    assert_eq!(px(&split, 30, 40), px(&neutral, 30, 40));
    assert_eq!(px(&split, 130, 40), px(&silver, 130, 40));
    r.set_bypass(BeforeAfter::Off);
    let lib = Library::builtin();
    let grades: Vec<_> = lib.looks().iter().map(|l| look(&l.id, 1.0, 0.7)).collect();
    let thumbs = r.render_thumbnails(&grades, (192, 108)).unwrap();
    assert_eq!(thumbs.len(), 12);
    assert!(thumbs.iter().all(|t| t.len() == 192 * 108 * 4));
    let i = lib.looks().iter().position(|l| l.id == "silver").unwrap();
    let p = &thumbs[i][(54 * 192 + 96) * 4..][..3];
    assert!(
        p[0].abs_diff(p[1]) <= 3 && p[1].abs_diff(p[2]) <= 3,
        "silver thumb is grey: {p:?}"
    );
}

#[test]
fn grade_cost_1080p() {
    let Some(gpu) = gpu() else { return };
    let info = gpu.adapter.get_info();
    let real = info.device_type != wgpu::DeviceType::Cpu
        && matches!(info.vendor, 0x8086 | 0x1002 | 0x10de);
    let (w, h) = (1920usize, 1080usize);
    let mut img = ramp(w, h);
    for p in img.chunks_mut(4).step_by(97) {
        p[..3].copy_from_slice(&[255, 255, 255]);
    }
    let mut r = Renderer::new(&gpu, Fonts::bundled());
    r.time_grades();
    r.upload(&SourceFrame {
        width: w as u32,
        height: h as u32,
        pixels: Pixels::Rgba8 {
            data: &img,
            stride: w * 4,
        },
        color: SourceColor {
            matrix: Matrix::Bt709,
            full_range: true,
            transfer: Transfer::Sdr,
            input_lut: None,
        },
        orient: Orient::default(),
    })
    .unwrap();
    if r.grade_gpu_ms().is_none() {
        eprintln!("SKIP: no GPU timestamp queries");
        return;
    }
    // GPU time of the grade (glow pyramid + fused pass), p50 and p95 over 50 frames. Each timed
    // frame follows two untimed ones so the GPU stays busy, as in playback (an idle iGPU drops
    // its clock and the numbers then measure the power state, not the grade).
    let mut time = |g: &ResolvedGrade| {
        let mut t: Vec<f64> = (0..60u64)
            .filter_map(|i| {
                for k in 0..3 {
                    // A different grade first so every compose regrades (a grain-free grade
                    // isn't redrawn for a new frame index alone).
                    let kick = ResolvedGrade {
                        skin_protect: -1.0,
                        ..neutral_grade()
                    };
                    r.set_grade(&kick, 0);
                    r.set_grade(g, i * 3 + k);
                    r.compose((w as u32, h as u32), &[], 1.0);
                }
                r.grade_gpu_ms()
            })
            .skip(10)
            .collect();
        t.sort_by(f64::total_cmp);
        (t[t.len() / 2], t[t.len() * 95 / 100])
    };
    // Heaviest look first (every op plus halation, bloom and grain): it carries the budget, and
    // the Iris Xe steps its clock down over a few seconds of this loop, so whatever runs last
    // reads slow (150 % measured "faster" than 100 % only because it ran earlier).
    let (p50, p95) = time(&look("sunlit-film", 1.0, 0.7));
    let full150 = time(&look("sunlit-film", 1.5, 0.7));
    let mut no_film = look("sunlit-film", 1.0, 0.7);
    no_film.film = Default::default();
    let no_film = time(&no_film);
    let neutral = time(&neutral_grade());
    eprintln!(
        "A-COL-05 grade GPU time 1080p on {} ({:?}), p50/p95 ms: neutral {:.2}/{:.2}, \
         sunlit-film without film {:.2}/{:.2}, sunlit-film 100 % {p50:.2}/{p95:.2}, 150 % {:.2}/{:.2}",
        info.name,
        info.device_type,
        neutral.0,
        neutral.1,
        no_film.0,
        no_film.1,
        full150.0,
        full150.1
    );
    if cfg!(debug_assertions) {
        // Debug timings under a loaded machine are noise; the budget is a release-build check.
        eprintln!("SKIP budget: debug build");
    } else if real {
        assert!(p95 <= 8.0, "grade p95 {p95:.2} ms > 8 ms");
    } else {
        eprintln!("SKIP budget: not an Intel/AMD/NVIDIA GPU");
    }
}

/// Apple Log inverse (white paper), the test's own copy of the published constants.
fn apple_log_inv(p: f32) -> f32 {
    let (r0, rt, c, b, g, beta) = (
        -0.056_410_88f32,
        0.01,
        47.287_11,
        0.009_640_52,
        0.085_504_79,
        0.693_369_45,
    );
    if p >= c * (rt - r0) * (rt - r0) {
        2f32.powf((p - beta) / g) - b
    } else {
        (p.max(0.0) / c).sqrt() + r0
    }
}

#[test]
fn apple_log_ramp_decodes_to_scene_linear() {
    let Some(gpu) = gpu() else { return };
    // Every 8-bit limited-range luma code 16..=235 on a grey (Cb = Cr = 128) ramp.
    let (w, h) = (224usize, 4usize);
    let mut nv12 = vec![128u8; w * h * 3 / 2];
    for y in 0..h {
        for x in 0..w {
            nv12[y * w + x] = 16 + x.min(219) as u8;
        }
    }
    let mut r = Renderer::new(&gpu, Fonts::bundled());
    r.upload(&SourceFrame {
        width: w as u32,
        height: h as u32,
        pixels: Pixels::Nv12 {
            data: &nv12,
            stride: w,
        },
        color: SourceColor {
            matrix: Matrix::Bt2020,
            full_range: false,
            transfer: Transfer::AppleLog,
            input_lut: None,
        },
        orient: Orient::default(),
    })
    .unwrap();
    let lin = r.read_scene().unwrap();
    // Linear BT.2020 -> Rec.709 on a grey is the row sums.
    let rows = [
        1.6605 - 0.5876 - 0.0728,
        -0.1246 + 1.1329 - 0.0083,
        -0.0182 - 0.1006 + 1.1187,
    ];
    let mut worst = 0.0f32;
    for x in 0..w {
        let scene = apple_log_inv(x.min(219) as f32 / 219.0);
        for (c, k) in rows.iter().enumerate() {
            let want = (scene * k).max(0.0);
            // Within 1e-3, relative above 1 (the scene texture is f16).
            worst = worst.max((lin[(w + x) * 4 + c] - want).abs() / want.max(1.0));
        }
    }
    assert!(worst <= 1e-3, "worst scene-linear error {worst}");
    // Mid grey: Apple Log 18 % sits at signal ~0.488.
    assert!((apple_log_inv(0.488_2) - 0.18).abs() < 1e-3);
}

#[test]
fn skin_mask_overlay_marks_skin_not_greys_and_only_when_on() {
    let Some(gpu) = gpu() else { return };
    let mut r = chart_renderer(&gpu);
    let off = graded(&mut r, &neutral_grade(), 0);
    r.set_skin_view(true);
    let on = graded(&mut r, &neutral_grade(), 0);
    let diff = |x0: usize, y0: usize, x1: usize, y1: usize| {
        let mut worst = 0u8;
        for y in y0..y1 {
            for x in x0..x1 {
                for c in 0..3 {
                    let i = (y * CW + x) * 4 + c;
                    worst = worst.max(on[i].abs_diff(off[i]));
                }
            }
        }
        worst
    };
    assert!(diff(0, 0, CW, 20) <= 1, "grey ramp untouched");
    for i in 0..SKIN.len() {
        let d = diff(i * 20 + 7, 72, i * 20 + 13, 78);
        assert!(d >= 8, "skin patch {i} marked: {d}");
    }
    // Thumbnails never show it, and it turns off again.
    let thumbs = r
        .render_thumbnails(&[neutral_grade()], (CW as u32, CH as u32))
        .unwrap();
    assert!(thumbs[0].iter().zip(&off).all(|(a, b)| a.abs_diff(*b) <= 1));
    r.set_skin_view(false);
    assert_eq!(graded(&mut r, &neutral_grade(), 0), off);
}

#[test]
fn auto_fix_brightens_a_dark_frame_on_the_gpu() {
    let Some(gpu) = gpu() else { return };
    let (w, h) = (320usize, 180usize);
    let img: Vec<u8> = (0..w * h).flat_map(|_| [40u8, 40, 40, 255]).collect();
    let mut r = Renderer::new(&gpu, Fonts::bundled());
    r.upload(&SourceFrame {
        width: w as u32,
        height: h as u32,
        pixels: Pixels::Rgba8 {
            data: &img,
            stride: w * 4,
        },
        color: SourceColor {
            matrix: Matrix::Bt709,
            full_range: true,
            transfer: Transfer::Sdr,
            input_lut: None,
        },
        orient: Orient::default(),
    })
    .unwrap();
    let f = r.auto_fix().unwrap();
    assert!(
        f.exposure > 1.0 && f.temp.abs() <= 0.02 && f.tint.abs() <= 0.02,
        "{f:?}"
    );
}

/// Full-range upright RGBA still into clip slot `slot`.
fn upload_still(r: &mut Renderer, slot: usize, img: &[u8], w: usize, h: usize) {
    r.upload_to(
        slot,
        &SourceFrame {
            width: w as u32,
            height: h as u32,
            pixels: Pixels::Rgba8 {
                data: img,
                stride: w * 4,
            },
            color: SourceColor {
                matrix: Matrix::Bt709,
                full_range: true,
                transfer: Transfer::Sdr,
                input_lut: None,
            },
            orient: Orient::default(),
        },
    )
    .unwrap();
}

/// Second test image: diagonal stripes in two colours.
fn stripes(w: usize, h: usize) -> Vec<u8> {
    (0..w * h)
        .flat_map(|i| {
            if ((i % w + i / w) / 12).is_multiple_of(2) {
                [230, 90, 40, 255]
            } else {
                [30, 60, 180, 255]
            }
        })
        .collect()
}

fn layers_linear(r: &mut Renderer, size: (u32, u32), layers: &[Draw]) -> Vec<f32> {
    r.compose_layers(size, layers, 1.0);
    r.read_linear().unwrap()
}

/// Two layers (D26): a neutral background and a picture-in-picture graded Silver on its own
/// slot (per-clip grade), scaled 40 %, moved to the top right, 70 % opacity; composited in
/// linear light, golden frame at A-QUAL-03 thresholds.
#[test]
fn pip_golden_frame() {
    let Some(gpu) = gpu() else { return };
    let (w, h) = (320usize, 180usize);
    let size = (w as u32, h as u32);
    let mut r = Renderer::new(&gpu, Fonts::bundled());
    upload_still(&mut r, 0, &ramp(w, h), w, h);
    r.set_slot_grade(1, &look("silver", 1.0, 0.0), 0);
    upload_still(&mut r, 1, &stripes(w, h), w, h);
    let xf = Xf {
        x: 0.25,
        y: -0.25,
        scale: 0.4,
        rotation: 0.0,
    };
    let bg = Draw::Clip {
        slot: 0,
        xf: Xf::IDENTITY,
        opacity: 1.0,
    };
    let pip = |opacity| Draw::Clip {
        slot: 1,
        xf,
        opacity,
    };
    let base = layers_linear(&mut r, size, &[bg]);
    let full = layers_linear(&mut r, size, &[pip(1.0)]);
    let mixed = layers_linear(&mut r, size, &[bg, pip(0.7)]);
    let at = |v: &[f32], x: usize, y: usize| {
        let i = (y * w + x) * 4;
        [v[i], v[i + 1], v[i + 2]]
    };
    // PiP rect: x 0.55..0.95, y 0.05..0.45 of the canvas.
    for (x, y) in [(10, 170), (100, 90), (160, 10), (310, 170)] {
        assert_eq!(
            at(&mixed, x, y),
            at(&base, x, y),
            "outside the PiP at {x},{y}"
        );
    }
    for (x, y) in [(200, 30), (240, 45), (290, 70)] {
        let (m, b, f) = (at(&mixed, x, y), at(&base, x, y), at(&full, x, y));
        for c in 0..3 {
            let want = 0.7 * f[c] + 0.3 * b[c];
            assert!((m[c] - want).abs() <= 2e-3, "{x},{y}: {m:?} vs {want}");
        }
        assert!((f[0] - f[2]).abs() < 0.02, "PiP graded mono: {f:?}");
    }
    r.compose_layers(size, &[bg, pip(0.7)], 1.0);
    check_golden("pip", size.0, size.1, &r.read_rgba8().unwrap());
}

/// Every transition at progress 0, 0.5 and 1 against `transition_pixel` on the two graded
/// layers, compared in code values at A-QUAL-03 thresholds.
#[test]
fn transitions_match_cpu_reference() {
    use editelier_core::TransitionKind as K;
    let Some(gpu) = gpu() else { return };
    let (w, h) = (320usize, 180usize);
    let size = (w as u32, h as u32);
    let mut r = Renderer::new(&gpu, Fonts::bundled());
    upload_still(&mut r, 0, &ramp(w, h), w, h);
    upload_still(&mut r, 1, &stripes(w, h), w, h);
    let one = |slot| Draw::Clip {
        slot,
        xf: Xf::IDENTITY,
        opacity: 1.0,
    };
    let a = layers_linear(&mut r, size, &[one(0)]);
    let b = layers_linear(&mut r, size, &[one(1)]);
    let code = |v: &[f32]| -> Vec<u8> {
        v.chunks(4)
            .flat_map(|p| {
                let [r, g, b] = to_code([p[0], p[1], p[2]]);
                [r, g, b, 255]
            })
            .collect()
    };
    for kind in [
        K::Dissolve,
        K::DipBlack,
        K::DipWhite,
        K::WipeLeft,
        K::WipeRight,
    ] {
        for progress in [0.0, 0.5, 1.0] {
            let got = layers_linear(
                &mut r,
                size,
                &[Draw::Transition {
                    a: Some((0, Xf::IDENTITY, 1.0)),
                    b: Some((1, Xf::IDENTITY, 1.0)),
                    kind,
                    progress,
                }],
            );
            let want: Vec<f32> = (0..w * h)
                .flat_map(|i| {
                    let px = |v: &[f32]| [v[i * 4], v[i * 4 + 1], v[i * 4 + 2], 1.0];
                    let u = ((i % w) as f32 + 0.5) / w as f32;
                    transition_pixel(kind, progress, px(&a), px(&b), u)
                })
                .collect();
            let (bad, s, ok) = qual03(&code(&want), &code(&got), size.0, size.1);
            assert!(ok, "{kind:?} at {progress}: {bad} pixels off, SSIM {s:.4}");
        }
    }
}

// ---- Look tuning (dev only): contact sheets on real footage.

/// Decodes the first frame of `input` with the dev ffmpeg (test oracle, never shipped) to raw `pix`.
fn ffmpeg_raw(input: &Path, vf: &str, pix: &str) -> Vec<u8> {
    let ff = std::env::var_os("EDITELIER_ORACLE_FFMPEG").unwrap_or("ffmpeg".into());
    let out = std::process::Command::new(ff)
        .args(["-v", "error", "-i"])
        .arg(input)
        .args([
            "-frames:v",
            "1",
            "-vf",
            vf,
            "-pix_fmt",
            pix,
            "-f",
            "rawvideo",
            "-",
        ])
        .output()
        .expect("ffmpeg on PATH (or EDITELIER_ORACLE_FFMPEG)");
    assert!(out.status.success(), "ffmpeg {}", input.display());
    out.stdout
}

/// `cargo test -p editelier-render --test render -- --ignored look_contact_sheets`: for each frame
/// in `test-media/real/` (`cargo xtask fetch-media --real`), writes `qa-output/looks/<frame>-100.png`
/// and `-150.png`: the source, then every built-in look at that strength, labelled. SDR PNGs go in
/// as stills; P3 PQ TIFFs as BT.2020 PQ P010, and the first TIFF also as HLG.
#[test]
#[ignore]
fn look_contact_sheets() {
    let Some(gpu) = gpu() else { return };
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out_dir = root.join("qa-output/looks");
    std::fs::create_dir_all(&out_dir).unwrap();
    let mut frames: Vec<PathBuf> = std::fs::read_dir(root.join("test-media/real"))
        .expect("test-media/real: run cargo xtask fetch-media --real")
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "png" || e == "tif"))
        .collect();
    frames.sort();
    let mut jobs = Vec::new();
    for f in &frames {
        let stem = f.file_stem().unwrap().to_string_lossy().into_owned();
        if f.extension().is_some_and(|e| e == "png") {
            jobs.push((stem, f, Transfer::Sdr));
        } else {
            if !jobs.iter().any(|j| j.2 == Transfer::Hlg) {
                jobs.push((format!("{stem}-hlg"), f, Transfer::Hlg));
            }
            jobs.push((stem, f, Transfer::Pq));
        }
    }
    let lib = Library::builtin();
    let (w, tw, cols) = (960usize, 480u32, 4u32);
    for (stem, f, transfer) in jobs {
        let sdr = transfer == Transfer::Sdr;
        let (data, h) = if sdr {
            let d = ffmpeg_raw(f, "scale=960:-2:flags=lanczos", "rgba");
            let h = d.len() / (w * 4);
            (d, h)
        } else {
            let t = if transfer == Transfer::Pq {
                "smpte2084"
            } else {
                "arib-std-b67"
            };
            let vf = format!(
                "scale=960:-2:flags=lanczos,zscale=pin=smpte432:tin=smpte2084:min=gbr:rin=full:\
                 p=2020:t={t}:m=2020_ncl:r=limited:npl=203"
            );
            let d = ffmpeg_raw(f, &vf, "p010le");
            let h = d.len() / (w * 3);
            (d, h)
        };
        let mut r = Renderer::new(&gpu, Fonts::bundled());
        r.upload(&SourceFrame {
            width: w as u32,
            height: h as u32,
            pixels: if sdr {
                Pixels::Rgba8 {
                    data: &data,
                    stride: w * 4,
                }
            } else {
                Pixels::P010 {
                    data: &data,
                    stride: w * 2,
                }
            },
            color: SourceColor {
                matrix: if sdr { Matrix::Bt709 } else { Matrix::Bt2020 },
                full_range: sdr,
                transfer,
                input_lut: None,
            },
            orient: Orient::default(),
        })
        .unwrap();
        let th = (tw as usize * h / w) as u32 & !1;
        for strength in [1.0f32, 1.5] {
            let mut tiles = vec![("Source".to_string(), neutral_grade())];
            tiles.extend(
                lib.looks()
                    .iter()
                    .map(|l| (l.name.clone(), look(&l.id, strength, 0.7))),
            );
            let (sw, sh) = (tw * cols, th * (tiles.len() as u32).div_ceil(cols));
            let mut sheet = vec![0u8; (sw * sh * 4) as usize];
            for (k, (name, g)) in tiles.iter().enumerate() {
                let label = TitleClip {
                    id: 1,
                    start: Tick::ZERO,
                    duration: Tick(1),
                    text: name.clone(),
                    style: TitleStyle {
                        font: "Inter".into(),
                        size: 16.0,
                        color: [255, 255, 255, 230],
                    },
                    position: [0.5, 0.92],
                };
                r.set_grade(g, 7);
                r.compose((tw, th), &[&label], 1.0);
                let px = r.read_rgba8().unwrap();
                let (x0, y0) = ((k as u32 % cols) * tw, (k as u32 / cols) * th);
                for y in 0..th {
                    let row = &px[(y * tw * 4) as usize..][..(tw * 4) as usize];
                    let at = (((y0 + y) * sw + x0) * 4) as usize;
                    sheet[at..at + row.len()].copy_from_slice(row);
                }
            }
            let p = out_dir.join(format!("{stem}-{}.png", (strength * 100.0) as u32));
            write_png(&p, sw, sh, &sheet);
            eprintln!("wrote {}", p.display());
        }
    }
}

/// Little-endian half-float RGBA bytes.
fn f16_bytes(px: &[f32]) -> Vec<u8> {
    px.iter()
        .flat_map(|v| {
            // Exact for the values used here (multiples of 2^-10 well inside the f16 range).
            let bits = if *v == 0.0 {
                0u16
            } else {
                let (e, m) = (
                    v.log2().floor() as i32,
                    *v / 2f32.powi(v.log2().floor() as i32),
                );
                (((e + 15) as u16) << 10) | (((m - 1.0) * 1024.0).round() as u16)
            };
            bits.to_le_bytes()
        })
        .collect()
}

/// D27: 16-bit stills (half-float code values) take the SDR path like 8-bit ones; float stills
/// are scene-linear and keep their headroom (no inverse DRT, no clip at 1).
#[test]
fn half_float_stills_enter_the_grade_path() {
    let Some(gpu) = gpu() else { return };
    let (w, h) = (4usize, 2usize);
    let code = [0.25f32, 0.5, 0.75, 1.0];
    let still = |linear: bool, px: &[f32]| {
        let data = f16_bytes(px);
        let mut r = Renderer::new(&gpu, Fonts::bundled());
        r.upload(&SourceFrame {
            width: w as u32,
            height: h as u32,
            pixels: Pixels::RgbaF16 {
                data: &data,
                stride: w * 8,
                linear,
            },
            color: SourceColor::from_tags(Some("bt709"), Some("pc"), 1080),
            orient: Orient::default(),
        })
        .unwrap();
        r
    };
    let px: Vec<f32> = (0..w * h).flat_map(|_| code).collect();
    let mut r = still(false, &px);
    r.compose((w as u32, h as u32), &[], 1.0);
    let out = r.read_rgba8().unwrap();
    for c in 0..3 {
        let want = (code[c] * 255.0).round() as u8;
        assert!(
            out[c].abs_diff(want) <= 1,
            "16-bit code {c}: {} vs {want}",
            out[c]
        );
    }
    let lin = [4.0f32, 0.1875, 0.0, 1.0];
    let px: Vec<f32> = (0..w * h).flat_map(|_| lin).collect();
    let mut r = still(true, &px);
    let scene = r.read_scene().unwrap();
    assert_eq!(
        &scene[..3],
        &lin[..3],
        "scene-linear kept, headroom above 1"
    );
}

/// Upright test photo whose code values encode the position: R = x / w, G = y / h (+ half a
/// pixel), B constant.
fn position_photo(w: usize, h: usize) -> Vec<u8> {
    let mut v = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        for x in 0..w {
            let r = ((x as f32 + 0.5) / w as f32 * 255.0).round() as u8;
            let g = ((y as f32 + 0.5) / h as f32 * 255.0).round() as u8;
            v.extend([r, g, 128, 255]);
        }
    }
    v
}

/// D27 crop + straighten + aspect: every canvas pixel shows the source point the core window
/// maps it to (checked on a position-coded photo through a neutral grade, so the code values
/// are the source position), then the same framing with a look is the golden frame.
#[test]
fn photo_crop_straighten_golden() {
    use editelier_core::{Aspect, Framing};
    let Some(gpu) = gpu() else { return };
    let (w, h) = (256usize, 192usize);
    let framing = Framing {
        crop: [0.15, 0.1, 0.7, 0.8],
        aspect: Aspect::Portrait,
        angle: 7.0,
        pan: None,
    };
    let win = framing.window(0.0, (w as u32, h as u32));
    let size = win.pixels();
    assert!(size.0 < size.1, "4:5 window {size:?}");
    let mut r = Renderer::new(&gpu, Fonts::bundled());
    upload_still(&mut r, 0, &position_photo(w, h), w, h);
    r.set_slot_framing(0, Some((framing, 0.0)));
    let layer = [Draw::Clip {
        slot: 0,
        xf: Xf::IDENTITY,
        opacity: 1.0,
    }];
    r.compose_layers(size, &layer, 1.0);
    let out = r.read_rgba8().unwrap();
    let (sin, cos) = (-win.angle).to_radians().sin_cos();
    let mut worst = 0.0f64;
    for j in (2..size.1 as usize - 2).step_by(7) {
        for i in (2..size.0 as usize - 2).step_by(7) {
            let dx = (i as f64 + 0.5) / size.0 as f64 - 0.5;
            let dy = (j as f64 + 0.5) / size.1 as f64 - 0.5;
            let (px, py) = (dx * win.size[0], dy * win.size[1]);
            let sx = win.center[0] + cos * px - sin * py;
            let sy = win.center[1] + sin * px + cos * py;
            let p = &out[(j * size.0 as usize + i) * 4..];
            let ex = (p[0] as f64 / 255.0 - sx / w as f64).abs() * w as f64;
            let ey = (p[1] as f64 / 255.0 - sy / h as f64).abs() * h as f64;
            worst = worst.max(ex.max(ey));
        }
    }
    // Within a source pixel and a code value of quantisation.
    assert!(worst <= 1.6, "worst position error {worst:.2} px");
    // No framing = the whole picture again (and the slot draws as before, bit for bit).
    r.set_slot_framing(0, None);
    r.compose((w as u32, h as u32), &[], 1.0);
    let plain = r.read_rgba8().unwrap();
    let mut r2 = Renderer::new(&gpu, Fonts::bundled());
    upload_still(&mut r2, 0, &position_photo(w, h), w, h);
    r2.compose((w as u32, h as u32), &[], 1.0);
    assert_eq!(plain, r2.read_rgba8().unwrap());

    // Golden: the colour chart, cropped 4:5, straightened 7 degrees, with a look.
    let mut r = chart_renderer(&gpu);
    r.set_grade(&look("golden-hour", 1.0, 0.7), 0);
    r.set_slot_framing(0, Some((framing, 0.0)));
    let size = framing.window(0.0, (CW as u32, CH as u32)).pixels();
    r.compose_layers(size, &layer, 1.0);
    check_golden(
        "photo-crop-straighten",
        size.0,
        size.1,
        &r.read_rgba8().unwrap(),
    );
}

// ---- Wheels and curves (D28): A-COL-07, A-COL-08.

/// Inverse of the shader's DRT (max-norm, ratio preserving): display-linear -> scene-linear.
/// Exact below path to white (display max < 1).
fn scene_of(d: &[f32]) -> [f32; 3] {
    let n = d[0].max(d[1]).max(d[2]);
    if n <= 0.0 {
        return [0.0; 3];
    }
    let a = 1.0 - n;
    let s = 2.0 * n / (a + (a * a + 4.0 * n / 64.0).sqrt());
    [d[0] * s / n, d[1] * s / n, d[2] * s / n]
}

fn luma709(c: [f32; 3]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

fn linear_of(r: &mut Renderer, g: &ResolvedGrade) -> Vec<f32> {
    r.set_grade(g, 0);
    r.compose((CW as u32, CH as u32), &[], 1.0);
    r.read_linear().unwrap()
}

fn with_wheels(w: Wheels) -> ResolvedGrade {
    ResolvedGrade {
        wheels: w,
        ..neutral_grade()
    }
}

/// A-COL-07: neutral wheels and curves skip their stages, so the neutral grade is bit-identical
/// before and after a wheels + curves grade has been drawn (and cached).
#[test]
fn neutral_wheels_and_curves_are_bit_identical() {
    let Some(gpu) = gpu() else { return };
    let mut r = chart_renderer(&gpu);
    let neutral = graded(&mut r, &neutral_grade(), 0);
    let worst = neutral
        .iter()
        .zip(chart())
        .map(|(a, b)| a.abs_diff(b))
        .max();
    assert!(worst <= Some(1), "A-COL-01 still holds: {worst:?}");
    let mut busy = with_wheels(Wheels {
        lift: [0.05, 0.0, -0.05],
        mid: [0.0, 0.02, 0.0],
        ..Wheels::default()
    });
    busy.curves.luma.points = vec![[0.0, 0.05], [1.0, 0.95]];
    busy.curves.hue_sat.points = vec![[30.0, 1.3]];
    assert_ne!(graded(&mut r, &busy, 0), neutral);
    assert_eq!(graded(&mut r, &neutral_grade(), 0), neutral);
    // A look with explicitly empty wheels/curves draws exactly the look.
    let l = look("teal-and-ember", 1.0, 0.7);
    let plain = graded(&mut r, &l, 7);
    let explicit = ResolvedGrade {
        wheels: Wheels::default(),
        curves: Default::default(),
        ..l.clone()
    };
    assert_eq!(graded(&mut r, &explicit, 7), plain);
}

/// A-COL-07: the offset wheel adds in ACEScct, which is a linear multiply: +0.1 equals an
/// exposure of 0.1 x 17.52 EV wherever every channel is in ACEScct's log segment.
#[test]
fn log_offset_equals_a_linear_multiply() {
    let Some(gpu) = gpu() else { return };
    let mut r = chart_renderer(&gpu);
    let neutral = linear_of(&mut r, &neutral_grade());
    let offset = linear_of(
        &mut r,
        &with_wheels(Wheels {
            offset: [0.1; 3],
            ..Wheels::default()
        }),
    );
    let exposure = linear_of(
        &mut r,
        &ResolvedGrade {
            fix: Fix {
                exposure: 0.1 * 17.52,
                ..Fix::default()
            },
            ..neutral_grade()
        },
    );
    let (mut n, mut beyond_1e4) = (0, 0);
    for i in 0..CW * CH {
        let p = |v: &[f32]| v[i * 4..i * 4 + 3].to_vec();
        let (src, a, b) = (scene_of(&p(&neutral)), p(&offset), p(&exposure));
        if src.iter().any(|&v| v < 0.01) || a.iter().chain(&b).any(|&v| v >= 0.99) {
            continue;
        }
        n += 1;
        for (x, y) in a.iter().zip(&b) {
            let rel = (x - y).abs() / x.abs().max(*y);
            // The canvas is f16: a value may land one f16 step away.
            assert!(rel <= 1.0 / 1024.0, "pixel {i}: {a:?} vs {b:?}");
            if rel > 1e-4 {
                beyond_1e4 += 1;
            }
        }
    }
    assert!(n > 1000, "too few log-segment pixels: {n}");
    assert!(
        beyond_1e4 * 100 <= n * 3,
        "{beyond_1e4} of {n} pixels beyond 1e-4"
    );
}

/// A-COL-07: a puck (luma-neutral RGB delta, core `wheel_rgb`) at the full valid throw of every
/// wheel changes no pixel's Rec.709 luma by more than 0.5 % (scene-linear, inverse DRT).
#[test]
fn wheel_puck_keeps_rec709_luma() {
    let Some(gpu) = gpu() else { return };
    let mut r = chart_renderer(&gpu);
    let neutral = linear_of(&mut r, &neutral_grade());
    type Set = fn(&mut Wheels, [f32; 3]);
    let wheels: [(&str, f32, Set); 7] = [
        ("lift", 1.0, |w, v| w.lift = v),
        ("gamma", 1.0, |w, v| w.gamma = v),
        ("gain", 2.0, |w, v| w.gain = v),
        ("offset", 1.0, |w, v| w.offset = v),
        ("shadow", 1.0, |w, v| w.shadow = v),
        ("mid", 1.0, |w, v| w.mid = v),
        ("high", 1.0, |w, v| w.high = v),
    ];
    for (name, limit, set) in wheels {
        for k in 0..8 {
            let a = (k as f32 * 45.0).to_radians();
            let v = wheel_rgb(a.cos(), a.sin(), 0.0);
            let s = limit / v.iter().fold(0.0f32, |m, x| m.max(x.abs()));
            let mut w = Wheels::default();
            set(&mut w, v.map(|x| x * s));
            let out = linear_of(&mut r, &with_wheels(w));
            let mut n = 0;
            for i in 0..CW * CH {
                let (d0, d1) = (&neutral[i * 4..i * 4 + 3], &out[i * 4..i * 4 + 3]);
                let y0 = luma709(scene_of(d0));
                if y0 < 0.01 || d0.iter().chain(d1).any(|&v| v >= 0.99) {
                    continue;
                }
                n += 1;
                let y1 = luma709(scene_of(d1));
                assert!(
                    (y1 / y0 - 1.0).abs() <= 0.005,
                    "{name} puck {k}: pixel {i} luma {y0} -> {y1}"
                );
            }
            assert!(n > 100, "{name} puck {k}: only {n} pixels measured");
        }
    }
}

/// A-COL-08: a luma S-curve on the grey ramp matches the CPU curve (display code values) within
/// 2 codes and keeps the ramp monotone.
#[test]
fn tone_curve_matches_cpu_and_stays_monotone() {
    let Some(gpu) = gpu() else { return };
    let mut r = chart_renderer(&gpu);
    let neutral = graded(&mut r, &neutral_grade(), 0);
    let mut g = neutral_grade();
    g.curves.luma = Curve {
        points: vec![[0.0, 0.0], [0.25, 0.18], [0.75, 0.85], [1.0, 1.0]],
        flat: false,
    };
    let out = graded(&mut r, &g, 0);
    let mut last = 0u8;
    for step in 0..16 {
        let i = (10 * CW + step * 10 + 5) * 4;
        let want = g
            .curves
            .luma
            .eval(CurveKind::Tone, neutral[i] as f32 / 255.0)
            * 255.0;
        for c in 0..3 {
            assert!(
                (out[i + c] as f32 - want).abs() <= 2.0,
                "step {step}: {} vs {want}",
                out[i + c]
            );
        }
        assert!(out[i] >= last, "monotone at step {step}");
        last = out[i];
    }
}

/// A-COL-07/08: a graded look with wheels and curves, fused into the upload, draws the same
/// linear canvas as the separate grade pass.
#[test]
fn fused_wheels_and_curves_match_the_grade_pass() {
    let Some(gpu) = gpu() else { return };
    let mut r = chart_renderer(&gpu);
    let img = chart();
    let mut g = look("teal-and-ember", 1.0, 0.7);
    g.film.halation = 0.0;
    g.film.bloom = 0.0;
    g.wheels = Wheels {
        lift: [0.02, 0.0, -0.02],
        gamma: [0.0, 0.05, 0.1],
        gain: [0.1, 0.0, 0.0],
        offset: [0.01; 3],
        shadow: [0.0, 0.0, 0.03],
        high: [0.02, 0.01, 0.0],
        ..Wheels::default()
    };
    g.curves.r.points = vec![[0.0, 0.02], [0.5, 0.55], [1.0, 1.0]];
    g.curves.luma.points = vec![[0.0, 0.03], [0.6, 0.65], [1.0, 0.97]];
    g.curves.hue_hue.points = vec![[200.0, 10.0]];
    g.curves.lum_sat.points = vec![[0.1, 0.6], [0.8, 1.2]];
    let kick = ResolvedGrade {
        skin_protect: -1.0,
        ..neutral_grade()
    };
    r.set_grade(&g, 7);
    upload_still(&mut r, 0, &img, CW, CH);
    r.compose((CW as u32, CH as u32), &[], 1.0);
    let fused = r.read_linear().unwrap();
    r.set_grade(&kick, 7);
    r.set_grade(&g, 7);
    r.compose((CW as u32, CH as u32), &[], 1.0);
    let pass = r.read_linear().unwrap();
    let off = fused
        .iter()
        .zip(&pass)
        .filter(|(a, b)| (*a - *b).abs() > a.abs().max(b.abs()) / 1024.0)
        .count();
    assert_eq!(off, 0);
    assert_ne!(fused, linear_of(&mut r, &look("teal-and-ember", 1.0, 0.7)));
}

// ---- .cube LUTs on the GPU (A-COL-06): lut.wgsl against the CPU tetrahedral reference.

const LUT_TOL: f32 = 1.0 / 1023.0;

/// `.cube` text: `head` lines, then an `n`³ table of `f(r, g, b)` over inputs 0..1, red fastest.
fn cube_text(n: usize, head: &str, f: impl Fn([f32; 3]) -> [f32; 3]) -> String {
    let mut s = format!("{head}LUT_3D_SIZE {n}\n");
    let x = |i: usize| i as f32 / (n - 1) as f32;
    for b in 0..n {
        for g in 0..n {
            for r in 0..n {
                let v = f([x(r), x(g), x(b)]);
                s.push_str(&format!("{} {} {}\n", v[0], v[1], v[2]));
            }
        }
    }
    s
}

/// Parses `text` and registers it under a test-only id.
fn register(tag: u8, text: &str) -> (LutId, editelier_core::CubeLut) {
    let lut = editelier_core::parse_cube(text.as_bytes()).unwrap();
    let id = LutId([tag; 32]);
    register_lut(id, std::sync::Arc::new(lut.clone()));
    (id, lut)
}

/// Deterministic pseudo-random RGB triples in `lo..hi` (LCG).
fn random_rgb(count: usize, lo: f32, hi: f32) -> Vec<[f32; 3]> {
    let mut x = 0x2545_f491u32;
    let mut next = || {
        x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        lo + (hi - lo) * (x >> 8) as f32 / 16_777_216.0
    };
    (0..count).map(|_| [next(), next(), next()]).collect()
}

fn worst(a: &[[f32; 3]], b: &[[f32; 3]]) -> f32 {
    assert_eq!(a.len(), b.len());
    a.iter()
        .zip(b)
        .flat_map(|(p, q)| (0..3).map(move |c| (p[c] - q[c]).abs()))
        .fold(0.0, f32::max)
}

/// A creative-looking table: per-channel curves plus some cross-talk (not linear, so the
/// tetrahedron choice matters).
fn filmic(c: [f32; 3]) -> [f32; 3] {
    let [r, g, b] = c;
    [
        (r * r * 0.6 + g * 0.3 + 0.05).min(1.0),
        (g.sqrt() * 0.8 + b * 0.15).min(1.0),
        (b * 0.7 + r * g * 0.2 + 0.08).min(1.0),
    ]
}

#[test]
fn lut_identity_33_and_65_within_1_over_1023() {
    let Some(gpu) = gpu() else { return };
    let mut r = Renderer::new(&gpu, Fonts::bundled());
    let inputs = random_rgb(4096, 0.0, 1.0);
    for n in [33u8, 65] {
        let (id, _) = register(n, &cube_text(n as usize, "", |c| c));
        let w = worst(&r.lut_probe(id, &inputs).unwrap(), &inputs);
        assert!(w <= LUT_TOL, "{n}³ identity off by {w}");
    }
}

#[test]
fn lut_gpu_matches_cpu_tetrahedral() {
    let Some(gpu) = gpu() else { return };
    let mut r = Renderer::new(&gpu, Fonts::bundled());
    let (id, lut) = register(17, &cube_text(17, "TITLE \"filmic\"\n", filmic));
    // Beyond the domain on both sides too (both paths clamp).
    let inputs = random_rgb(8192, -0.2, 1.2);
    let cpu: Vec<_> = inputs.iter().map(|&c| lut.apply(c)).collect();
    let w = worst(&r.lut_probe(id, &inputs).unwrap(), &cpu);
    assert!(w <= LUT_TOL, "GPU vs CPU tetrahedral off by {w}");
}

#[test]
fn lut_shaper_and_3d_match_cpu() {
    let Some(gpu) = gpu() else { return };
    let mut r = Renderer::new(&gpu, Fonts::bundled());
    // Resolve dialect: a log-like shaper over 0..4 into a 9³ cube.
    let mut text = String::from(
        "LUT_1D_SIZE 16\nLUT_1D_INPUT_RANGE 0 4\nLUT_3D_SIZE 9\nLUT_3D_INPUT_RANGE 0 1\n",
    );
    for i in 0..16 {
        let v = (i as f32 / 15.0).sqrt();
        text.push_str(&format!("{v} {} {}\n", v * 0.95, v.powf(0.6)));
    }
    let cube = cube_text(9, "", filmic);
    text.push_str(cube.strip_prefix("LUT_3D_SIZE 9\n").unwrap());
    let (id, lut) = register(19, &text);
    assert!(lut.shaper.is_some() && lut.lut3d.is_some());
    let inputs = random_rgb(4096, -0.5, 4.5);
    let cpu: Vec<_> = inputs.iter().map(|&c| lut.apply(c)).collect();
    let w = worst(&r.lut_probe(id, &inputs).unwrap(), &cpu);
    assert!(w <= LUT_TOL, "shaper + 3D off by {w}");
    // A 1D-only file runs as its shaper plus an identity cube over its outputs.
    let (id, lut) = register(23, "LUT_1D_SIZE 3\n0 0.1 0\n0.7 0.5 0.4\n1 0.9 1.2\n");
    let inputs = random_rgb(1024, -0.1, 1.1);
    let cpu: Vec<_> = inputs.iter().map(|&c| lut.apply(c)).collect();
    let w = worst(&r.lut_probe(id, &inputs).unwrap(), &cpu);
    assert!(w <= LUT_TOL, "1D-only off by {w}");
}

fn with_lut(id: LutId, strength: f32) -> ResolvedGrade {
    ResolvedGrade {
        lut: Some(editelier_core::GradeLut {
            file: editelier_core::LutRef {
                hash: id.to_hex(),
                name: "Test".into(),
            },
            strength,
        }),
        ..neutral_grade()
    }
}

/// D28: the creative LUT at 0 % draws exactly the grade without it; an identity LUT at 100 % is
/// within one code value of it; a real LUT changes the picture; a missing one is skipped.
#[test]
fn creative_lut_strength_zero_is_no_change() {
    let Some(gpu) = gpu() else { return };
    let mut r = chart_renderer(&gpu);
    let neutral = graded(&mut r, &neutral_grade(), 0);
    let (film, _) = register(29, &cube_text(17, "", filmic));
    let (ident, _) = register(31, &cube_text(33, "", |c| c));
    assert_eq!(graded(&mut r, &with_lut(film, 0.0), 0), neutral);
    let same = graded(&mut r, &with_lut(ident, 1.0), 0);
    let off = same.iter().zip(&neutral).map(|(a, b)| a.abs_diff(*b)).max();
    assert!(off <= Some(1), "identity LUT moved a code value by {off:?}");
    let full = graded(&mut r, &with_lut(film, 1.0), 0);
    assert_ne!(full, neutral);
    let half = graded(&mut r, &with_lut(film, 0.5), 0);
    assert!(half != full && half != neutral);
    assert_eq!(graded(&mut r, &with_lut(LutId([37; 32]), 1.0), 0), neutral);
}

/// D28: an identity input LUT keeps an SDR still where it was (its output is read as SDR).
#[test]
fn input_lut_identity_keeps_sdr() {
    let Some(gpu) = gpu() else { return };
    let mut r = chart_renderer(&gpu);
    let neutral = graded(&mut r, &neutral_grade(), 0);
    let (ident, _) = register(41, &cube_text(33, "", |c| c));
    let img = chart();
    r.upload(&SourceFrame {
        width: CW as u32,
        height: CH as u32,
        pixels: Pixels::Rgba8 {
            data: &img,
            stride: CW * 4,
        },
        color: SourceColor {
            matrix: Matrix::Bt709,
            full_range: true,
            transfer: Transfer::Sdr,
            input_lut: Some(ident),
        },
        orient: Orient::default(),
    })
    .unwrap();
    let with = graded(&mut r, &neutral_grade(), 0);
    let off = with.iter().zip(&neutral).map(|(a, b)| a.abs_diff(*b)).max();
    assert!(
        off <= Some(1),
        "identity input LUT moved a code value by {off:?}"
    );
}
