//! Platform-free still decode (D27): JPEG, PNG, WebP and TIFF (8/16-bit, float) through `image`,
//! EXIF orientation and camera fields through `kamadak-exif`, embedded ICC profiles converted to
//! Rec.709 through `moxcms`. HEIC/AVIF/BMP/GIF go through WIC (`win::wic`).
//!
//! Files are untrusted: the size is checked from the header before any pixel is decoded, the
//! decoder runs under allocation limits, errors are plain language and a decoder panic becomes an
//! error. Bad EXIF or ICC data is ignored (upright, sRGB), never fatal.

use crate::{Error, Frame, FrameData, ImageInfo, MediaKind, PixelFormat, ProbeInfo, Result};
use image::imageops::FilterType;
use image::{ColorType, DynamicImage, ImageDecoder, ImageReader, Limits};
use std::io::Cursor;
use std::path::Path;

/// Largest still accepted, per side and in total.
pub const MAX_SIDE: u32 = 16384;
pub const MAX_PIXELS: u64 = 200_000_000;
/// Largest still handed to the renderer (wgpu's default 2D texture limit): bigger photos are
/// downscaled once on decode.
pub const UPLOAD_SIDE: u32 = 8192;
const MAX_FILE: u64 = 1 << 30;
const MAX_ALLOC: u64 = 2 << 30;

/// Extensions decoded here (the rest of the still extensions go through WIC).
pub const EXTS: &[&str] = &["jpg", "jpeg", "png", "webp", "tif", "tiff"];

/// Camera facts from EXIF, as display strings (absent when the file doesn't say).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Camera {
    pub make: Option<String>,
    pub model: Option<String>,
    pub lens: Option<String>,
    pub iso: Option<String>,
    pub exposure: Option<String>,
    pub f_number: Option<String>,
    pub focal_length: Option<String>,
    pub taken: Option<String>,
}

pub fn handles(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| EXTS.contains(&e.to_ascii_lowercase().as_str()))
}

fn too_big(w: u32, h: u32) -> Error {
    Error::Unsupported(format!(
        "photos up to {MAX_SIDE} pixels per side and 200 megapixels are supported (this one is {w}x{h})"
    ))
}

fn check_size(w: u32, h: u32) -> Result<()> {
    if w == 0 || h == 0 {
        return Err(Error::Codec("this photo has no pixels".into()));
    }
    if w > MAX_SIDE || h > MAX_SIDE || u64::from(w) * u64::from(h) > MAX_PIXELS {
        return Err(too_big(w, h));
    }
    Ok(())
}

fn bad(e: image::ImageError) -> Error {
    use image::ImageError as E;
    match e {
        E::Limits(_) => Error::Unsupported(
            "this photo is too large to open (up to 200 megapixels are supported)".into(),
        ),
        E::Unsupported(u) => Error::Unsupported(format!("this kind of photo isn't supported: {u}")),
        E::IoError(e) => Error::Io(e),
        e => Error::Codec(format!(
            "this photo is damaged or incomplete and can't be opened ({e})"
        )),
    }
}

/// Runs `f`, turning a decoder panic into an error (malformed files must never take the app
/// down).
fn guarded<T>(f: impl FnOnce() -> Result<T>) -> Result<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).unwrap_or_else(|_| {
        Err(Error::Codec(
            "this photo is damaged and can't be opened".into(),
        ))
    })
}

fn read(path: &Path) -> Result<Vec<u8>> {
    if std::fs::metadata(path)?.len() > MAX_FILE {
        return Err(Error::Unsupported(
            "photo files up to 1 GB are supported".into(),
        ));
    }
    Ok(std::fs::read(path)?)
}

/// A decoder for `bytes` whose header passed the size caps.
fn open(bytes: &[u8]) -> Result<impl ImageDecoder + '_> {
    let mut r = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    if r.format().is_none() {
        return Err(Error::Unsupported(
            "this file isn't a photo Editelier can read".into(),
        ));
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_ALLOC);
    r.limits(limits);
    let d = r.into_decoder().map_err(bad)?;
    let (w, h) = d.dimensions();
    check_size(w, h)?;
    Ok(d)
}

/// EXIF orientation (1..=8; 1 when absent or unreadable) and camera fields.
pub fn exif(bytes: &[u8]) -> (u16, Camera) {
    use exif::{In, Tag, Value};
    let Ok(ex) = exif::Reader::new().read_from_container(&mut Cursor::new(bytes)) else {
        return (1, Camera::default());
    };
    let orientation = ex
        .get_field(Tag::Orientation, In::PRIMARY)
        .and_then(|f| f.value.get_uint(0))
        .filter(|o| (1..=8).contains(o))
        .map_or(1, |o| o as u16);
    let s = |t: Tag| {
        let f = ex.get_field(t, In::PRIMARY)?;
        let v = match &f.value {
            Value::Ascii(v) => String::from_utf8_lossy(v.first()?).into_owned(),
            _ => f.display_value().with_unit(&ex).to_string(),
        };
        let v: String = v.chars().filter(|c| !c.is_control()).take(100).collect();
        let v = v.trim().trim_matches('"').trim();
        (!v.is_empty()).then(|| v.to_string())
    };
    let camera = Camera {
        make: s(Tag::Make),
        model: s(Tag::Model),
        lens: s(Tag::LensModel),
        iso: s(Tag::PhotographicSensitivity),
        exposure: s(Tag::ExposureTime),
        f_number: s(Tag::FNumber),
        focal_length: s(Tag::FocalLength),
        taken: s(Tag::DateTimeOriginal),
    };
    (orientation, camera)
}

/// Display size (orientation applied), format, orientation and camera fields, from the header
/// only.
pub fn probe(path: &Path) -> Result<ProbeInfo> {
    let bytes = read(path)?;
    guarded(|| {
        let format = ImageReader::new(Cursor::new(&bytes[..]))
            .with_guessed_format()?
            .format()
            .map_or("image".into(), |f| format!("{f:?}").to_ascii_lowercase());
        let (mut width, mut height) = open(&bytes)?.dimensions();
        let (orientation, camera) = exif(&bytes);
        if orientation >= 5 {
            (width, height) = (height, width);
        }
        Ok(ProbeInfo {
            path: path.into(),
            kind: MediaKind::Image,
            container: format.clone(),
            duration_us: None,
            video: Vec::new(),
            audio: Vec::new(),
            image: Some(ImageInfo {
                width,
                height,
                orientation,
                format,
                camera,
            }),
        })
    })
}

/// A decoded still in stored orientation with its EXIF orientation code (the renderer turns it
/// upright).
pub struct Still {
    pub frame: Frame,
    pub orientation: u16,
}

/// Decodes the file at `path`; see [`decode_bytes`].
pub fn decode(path: &Path, max_side: u32) -> Result<Still> {
    decode_bytes(&read(path)?, max_side)
}

/// Decodes a still, downscaled so neither side exceeds `max_side`. 8-bit sources give
/// [`PixelFormat::Rgba8`] code values, 16-bit ones [`PixelFormat::RgbaF16`] code values (the SDR
/// path without 8-bit banding), float ones [`PixelFormat::RgbaF16Linear`] scene-linear Rec.709
/// (headroom above 1 kept, D20). An embedded ICC profile is converted to sRGB / linear Rec.709.
pub fn decode_bytes(bytes: &[u8], max_side: u32) -> Result<Still> {
    guarded(|| {
        let mut d = open(bytes)?;
        let icc = d
            .icc_profile()
            .ok()
            .flatten()
            .and_then(|b| moxcms::ColorProfile::new_from_slice(&b).ok())
            .filter(|p| !is_srgb(p));
        let (orientation, _) = exif(bytes);
        let color = d.color_type();
        let img = DynamicImage::from_decoder(d).map_err(bad)?;
        let (w, h) = (img.width(), img.height());
        let s = (max_side.max(1) as f64 / w.max(h) as f64).min(1.0);
        let size = (
            ((w as f64 * s).round() as u32).max(1),
            ((h as f64 * s).round() as u32).max(1),
        );
        let float = matches!(color, ColorType::Rgb32F | ColorType::Rgba32F);
        let deep = color.bytes_per_pixel() / color.channel_count() > 1;
        let (format, bytes) = if float {
            let mut px = fit(img.into_rgba32f(), size).into_raw();
            if let Some(p) = &icc {
                convert_f32(p, &mut px);
            }
            (PixelFormat::RgbaF16Linear, f16_bytes(&px, |v| v))
        } else if deep {
            let mut px = fit(img.into_rgba16(), size).into_raw();
            if let Some(p) = &icc {
                convert_16(p, &mut px);
            }
            (PixelFormat::RgbaF16, f16_bytes(&px, |v| v as f32 / 65535.0))
        } else {
            let mut px = fit(img.into_rgba8(), size).into_raw();
            if let Some(p) = &icc {
                convert_8(p, &mut px);
            }
            (PixelFormat::Rgba8, px)
        };
        let stride = bytes.len() / size.1 as usize;
        Ok(Still {
            frame: Frame {
                pts: 0,
                width: size.0,
                height: size.1,
                format,
                data: FrameData::Cpu { bytes, stride },
            },
            orientation,
        })
    })
}

fn fit<P: image::Pixel + 'static>(
    img: image::ImageBuffer<P, Vec<P::Subpixel>>,
    (w, h): (u32, u32),
) -> image::ImageBuffer<P, Vec<P::Subpixel>> {
    if img.dimensions() == (w, h) {
        img
    } else {
        image::imageops::resize(&img, w, h, FilterType::Triangle)
    }
}

/// Little-endian f16 bytes; non-finite values become 0 and the rest clamp to the f16 range.
fn f16_bytes<T: Copy>(px: &[T], f: impl Fn(T) -> f32) -> Vec<u8> {
    px.iter()
        .flat_map(|&v| {
            let v = f(v);
            let v = if v.is_finite() {
                v.clamp(-65504.0, 65504.0)
            } else {
                0.0
            };
            half::f16::from_f32(v).to_bits().to_le_bytes()
        })
        .collect()
}

/// Still export format (D27).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encode {
    /// Quality 1..=100.
    Jpeg(u8),
    Png,
}

/// Encodes an upright RGBA8 picture of sRGB/Rec.709 code values as an opaque 8-bit JPEG or PNG
/// with an embedded sRGB ICC profile and no EXIF (so no orientation tag to misread).
pub fn encode(rgba: &[u8], (w, h): (u32, u32), format: Encode) -> Result<Vec<u8>> {
    use image::ImageEncoder;
    check_size(w, h)?;
    if rgba.len() != w as usize * h as usize * 4 {
        return Err(Error::Codec("picture buffer has the wrong size".into()));
    }
    let rgb: Vec<u8> = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| [p[0], p[1], p[2]])
        .collect();
    let icc = moxcms::ColorProfile::new_srgb()
        .encode()
        .map_err(|e| Error::Codec(format!("sRGB profile: {e}")))?;
    let fail = |e: image::ImageError| Error::Codec(format!("couldn't encode the picture: {e}"));
    let mut out = Vec::new();
    let t = image::ExtendedColorType::Rgb8;
    match format {
        Encode::Jpeg(q) => {
            let mut e =
                image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, q.clamp(1, 100));
            e.set_icc_profile(icc)
                .map_err(|e| Error::Codec(e.to_string()))?;
            e.write_image(&rgb, w, h, t).map_err(fail)?;
        }
        Encode::Png => {
            let mut e = image::codecs::png::PngEncoder::new(&mut out);
            e.set_icc_profile(icc)
                .map_err(|e| Error::Codec(e.to_string()))?;
            e.write_image(&rgb, w, h, t).map_err(fail)?;
        }
    }
    Ok(out)
}

/// sRGB primaries (the TRC is almost always sRGB's too): no conversion, so 8-bit sRGB photos
/// keep their exact code values (A-COL-01).
// ponytail: colorants only; an sRGB-primaries profile with another curve passes unconverted.
fn is_srgb(p: &moxcms::ColorProfile) -> bool {
    let s = moxcms::ColorProfile::new_srgb();
    let near = |a: &moxcms::Xyzd, b: &moxcms::Xyzd| {
        (a.x - b.x).abs() < 2e-3 && (a.y - b.y).abs() < 2e-3 && (a.z - b.z).abs() < 2e-3
    };
    near(&p.red_colorant, &s.red_colorant)
        && near(&p.green_colorant, &s.green_colorant)
        && near(&p.blue_colorant, &s.blue_colorant)
}

fn opts() -> moxcms::TransformOptions {
    moxcms::TransformOptions::default()
}

fn convert_8(p: &moxcms::ColorProfile, px: &mut [u8]) {
    use moxcms::Layout;
    let dst = moxcms::ColorProfile::new_srgb();
    if let Ok(t) = p.create_transform_8bit(Layout::Rgba, &dst, Layout::Rgba, opts()) {
        let src = px.to_vec();
        let _ = t.transform(&src, px);
    }
}

fn convert_16(p: &moxcms::ColorProfile, px: &mut [u16]) {
    use moxcms::Layout;
    let dst = moxcms::ColorProfile::new_srgb();
    if let Ok(t) = p.create_transform_16bit(Layout::Rgba, &dst, Layout::Rgba, opts()) {
        let src = px.to_vec();
        let _ = t.transform(&src, px);
    }
}

/// To linear Rec.709 (sRGB primaries, gamma 1).
fn convert_f32(p: &moxcms::ColorProfile, px: &mut [f32]) {
    use moxcms::{Layout, ToneReprCurve};
    let mut dst = moxcms::ColorProfile::new_srgb();
    let lin = ToneReprCurve::Parametric(vec![1.0]);
    dst.red_trc = Some(lin.clone());
    dst.green_trc = Some(lin.clone());
    dst.blue_trc = Some(lin);
    dst.cicp = None;
    if let Ok(t) = p.create_transform_f32(Layout::Rgba, &dst, Layout::Rgba, opts()) {
        let src = px.to_vec();
        let _ = t.transform(&src, px);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageEncoder, Rgb, Rgba};

    fn png(img: &DynamicImage) -> Vec<u8> {
        let mut out = Vec::new();
        img.write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
            .unwrap();
        out
    }

    fn jpeg_with(exif_tiff: Option<&[u8]>, icc: Option<Vec<u8>>) -> Vec<u8> {
        let img = image::RgbImage::from_fn(40, 20, |x, _| Rgb([(x * 6) as u8, 128, 30]));
        let mut out = Vec::new();
        let mut e = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 95);
        if let Some(icc) = icc {
            e.set_icc_profile(icc).unwrap();
        }
        e.write_image(img.as_raw(), 40, 20, image::ExtendedColorType::Rgb8)
            .unwrap();
        let Some(t) = exif_tiff else { return out };
        // APP1 "Exif\0\0" + TIFF right after SOI.
        let mut app1 = b"Exif\0\0".to_vec();
        app1.extend_from_slice(t);
        let mut j = out[..2].to_vec();
        j.extend_from_slice(&[0xFF, 0xE1]);
        j.extend_from_slice(&((app1.len() + 2) as u16).to_be_bytes());
        j.extend_from_slice(&app1);
        j.extend_from_slice(&out[2..]);
        j
    }

    /// Little-endian TIFF with one IFD: Orientation and Make.
    fn tiff_exif(orientation: u16) -> Vec<u8> {
        let mut t = b"II*\0\x08\0\0\0".to_vec();
        t.extend_from_slice(&2u16.to_le_bytes());
        // Make (0x010F) ASCII, 6 bytes at offset 38.
        t.extend_from_slice(&[0x0F, 0x01, 2, 0, 6, 0, 0, 0, 38, 0, 0, 0]);
        // Orientation (0x0112) SHORT 1.
        t.extend_from_slice(&[0x12, 0x01, 3, 0, 1, 0, 0, 0]);
        t.extend_from_slice(&orientation.to_le_bytes());
        t.extend_from_slice(&[0, 0]);
        t.extend_from_slice(&0u32.to_le_bytes());
        t.extend_from_slice(b"Canon\0");
        t
    }

    #[test]
    fn decodes_8_16_bit_and_float() {
        let rgb8 = DynamicImage::ImageRgb8(image::RgbImage::from_pixel(8, 4, Rgb([255, 128, 0])));
        let s = decode_bytes(&png(&rgb8), 8192).unwrap();
        assert_eq!(s.frame.format, PixelFormat::Rgba8);
        let FrameData::Cpu { bytes, stride } = &s.frame.data else {
            panic!()
        };
        assert_eq!((*stride, &bytes[..4]), (32, &[255, 128, 0, 255][..]));

        let rgb16 = DynamicImage::ImageRgba16(image::ImageBuffer::from_pixel(
            4,
            2,
            Rgba([65535u16, 32768, 0, 65535]),
        ));
        let s = decode_bytes(&png(&rgb16), 8192).unwrap();
        assert_eq!(s.frame.format, PixelFormat::RgbaF16);
        let FrameData::Cpu { bytes, .. } = &s.frame.data else {
            panic!()
        };
        let h = |i: usize| half::f16::from_le_bytes([bytes[i * 2], bytes[i * 2 + 1]]).to_f32();
        assert_eq!(h(0), 1.0);
        assert!((h(1) - 0.5).abs() < 1e-3);

        // Float TIFF: scene-linear, headroom above 1 kept.
        let f = DynamicImage::ImageRgb32F(image::ImageBuffer::from_pixel(
            4,
            2,
            Rgb([4.0f32, 0.18, 0.0]),
        ));
        let mut tif = Vec::new();
        f.write_to(&mut Cursor::new(&mut tif), image::ImageFormat::Tiff)
            .unwrap();
        let s = decode_bytes(&tif, 8192).unwrap();
        assert_eq!(s.frame.format, PixelFormat::RgbaF16Linear);
        let FrameData::Cpu { bytes, .. } = &s.frame.data else {
            panic!()
        };
        let h = |i: usize| half::f16::from_le_bytes([bytes[i * 2], bytes[i * 2 + 1]]).to_f32();
        assert_eq!((h(0), h(3)), (4.0, 1.0));
        assert!((h(1) - 0.18).abs() < 1e-3);
    }

    #[test]
    fn downscales_to_the_upload_limit() {
        let img = DynamicImage::ImageRgb8(image::RgbImage::new(300, 100));
        let s = decode_bytes(&png(&img), 120).unwrap();
        assert_eq!((s.frame.width, s.frame.height), (120, 40));
    }

    #[test]
    fn exif_orientation_and_camera() {
        for o in 1..=8 {
            let j = jpeg_with(Some(&tiff_exif(o)), None);
            let (got, cam) = exif(&j);
            assert_eq!(got, o);
            assert_eq!(cam.make.as_deref(), Some("Canon"));
            assert_eq!(decode_bytes(&j, 8192).unwrap().orientation, o);
        }
        assert_eq!(exif(&tiff_exif(9)).0, 1, "out of range = upright");
        assert_eq!(exif(b"not a photo"), (1, Camera::default()));
    }

    #[test]
    fn icc_profile_converts_to_srgb() {
        // A Display P3 JPEG: its saturated red is more saturated than sRGB can hold, so the
        // converted red stays at 255 but green/blue go (clipped) down; an sRGB tag changes nothing.
        let p3 = moxcms::ColorProfile::new_display_p3().encode().unwrap();
        let srgb = moxcms::ColorProfile::new_srgb().encode().unwrap();
        let px = |j: &[u8]| {
            let s = decode_bytes(j, 8192).unwrap();
            let FrameData::Cpu { bytes, .. } = s.frame.data else {
                panic!()
            };
            bytes[39 * 4..39 * 4 + 3].to_vec()
        };
        let plain = px(&jpeg_with(None, None));
        assert_eq!(px(&jpeg_with(None, Some(srgb))), plain);
        let conv = px(&jpeg_with(None, Some(p3)));
        assert_ne!(conv, plain);
        assert!(conv[0] >= plain[0], "{conv:?} vs {plain:?}");
    }

    /// Malformed corpus (A-IMPORT-04): plain errors, never a panic.
    #[test]
    fn malformed_files_fail_cleanly() {
        let good = jpeg_with(Some(&tiff_exif(6)), None);
        // Truncated JPEG: an error (or a partial picture), not a panic.
        let _ = decode_bytes(&good[..good.len() / 2], 8192);
        assert!(decode_bytes(&good[..20], 8192).is_err());
        // PNG whose header declares 100000 x 100000: refused before any pixel is decoded.
        let mut huge = png(&DynamicImage::ImageRgb8(image::RgbImage::new(1, 1)));
        huge[16..24].copy_from_slice(&[0, 1, 0x86, 0xA0, 0, 1, 0x86, 0xA0]);
        let crc = crc32(&huge[12..29]);
        huge[29..33].copy_from_slice(&crc.to_be_bytes());
        let e = decode_bytes(&huge, 8192)
            .err()
            .expect("refused")
            .to_string();
        assert!(e.contains("16384") || e.contains("too large"), "{e}");
        // Bad EXIF (IFD offset past the end) and bad ICC: ignored, the photo still opens.
        let mut bad_exif = tiff_exif(6);
        bad_exif[4..8].copy_from_slice(&0xFFFF_FF00u32.to_le_bytes());
        let s = decode_bytes(&jpeg_with(Some(&bad_exif), None), 8192).unwrap();
        assert_eq!(s.orientation, 1);
        let s = decode_bytes(&jpeg_with(None, Some(vec![0xAB; 300])), 8192).unwrap();
        assert_eq!(s.frame.width, 40);
        // Not an image at all.
        assert!(decode_bytes(b"hello", 8192).is_err());
        assert!(decode_bytes(&[], 8192).is_err());
    }

    #[test]
    fn export_encodes_srgb_tagged_upright_files() {
        let (w, h) = (6u32, 4u32);
        let rgba: Vec<u8> = (0..w * h)
            .flat_map(|i| [(i * 10) as u8, 200, 40, 255])
            .collect();
        for f in [Encode::Png, Encode::Jpeg(95)] {
            let bytes = encode(&rgba, (w, h), f).unwrap();
            let mut d = open(&bytes).unwrap();
            assert_eq!(d.dimensions(), (w, h));
            let icc = d.icc_profile().unwrap().expect("embedded profile");
            assert!(is_srgb(
                &moxcms::ColorProfile::new_from_slice(&icc).unwrap()
            ));
            assert_eq!(exif(&bytes).0, 1, "no orientation tag");
            let s = decode_bytes(&bytes, 8192).unwrap();
            let FrameData::Cpu { bytes: px, .. } = s.frame.data else {
                panic!()
            };
            let tol = if f == Encode::Png { 0 } else { 12 };
            assert!(px[9 * 4].abs_diff(90) <= tol && px[9 * 4 + 1].abs_diff(200) <= tol);
        }
        assert!(encode(&rgba[4..], (w, h), Encode::Png).is_err());
    }

    fn crc32(b: &[u8]) -> u32 {
        let mut c = !0u32;
        for &x in b {
            c ^= x as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 {
                    (c >> 1) ^ 0xEDB8_8320
                } else {
                    c >> 1
                };
            }
        }
        !c
    }
}
