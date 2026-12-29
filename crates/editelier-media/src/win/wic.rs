//! Still images through WIC: HEIC/HEIF and AVIF (Store codec extensions), BMP, GIF and any other
//! format Windows has a codec for. JPEG/PNG/WebP/TIFF normally go through [`crate::still`].

use super::{err, init};
use crate::still::{MAX_PIXELS, MAX_SIDE};
use crate::{Error, ImageInfo, MediaKind, ProbeInfo, Result};
use std::path::Path;
use windows::Win32::Foundation::GENERIC_READ;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::StructuredStorage::{PROPVARIANT, PropVariantClear};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::System::Variant::VT_UI2;
use windows_core::{HSTRING, Interface, w};

const HEIF_HELP: &str = "This HEIC/HEIF photo needs two free extensions from the Microsoft Store: \
\"HEIF Image Extensions\" (ms-windows-store://pdp/?ProductId=9PMMSR1CGPWG) and \"HEVC Video \
Extensions\" (ms-windows-store://pdp/?ProductId=9NMZLZ57R3T7)";

const AVIF_HELP: &str = "This AVIF photo needs the free \"AV1 Video Extension\" from the Microsoft \
Store: ms-windows-store://pdp/?ProductId=9MVZQVXJBQ9V";

/// The Store-extension hint for formats that need one, else `fallback`.
fn codec_help(path: &Path, fallback: impl FnOnce() -> String) -> Error {
    // A HEIC saved as `.jpg` needs the same extension: the content counts before the name.
    let ext = crate::still::heif_kind(path).map_or_else(
        || {
            path.extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_lowercase()
        },
        Into::into,
    );
    Error::Unsupported(match ext.as_str() {
        "heic" | "heif" => HEIF_HELP.into(),
        "avif" => AVIF_HELP.into(),
        _ => fallback(),
    })
}

fn check_size(w: u32, h: u32) -> Result<()> {
    if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE || u64::from(w) * u64::from(h) > MAX_PIXELS
    {
        return Err(Error::Unsupported(format!(
            "photos up to {MAX_SIDE} pixels per side and 200 megapixels are supported (this one is {w}x{h})"
        )));
    }
    Ok(())
}

/// Orientation tag (0x0112) of a TIFF/EXIF block.
fn tiff_orientation(t: &[u8]) -> Option<u16> {
    let le = t.get(..2)? == b"II";
    let u16_at = |o: usize| {
        let b = [*t.get(o)?, *t.get(o + 1)?];
        Some(if le {
            u16::from_le_bytes(b)
        } else {
            u16::from_be_bytes(b)
        })
    };
    let u32_at = |o: usize| {
        let b: [u8; 4] = t.get(o..o + 4)?.try_into().ok()?;
        Some(if le {
            u32::from_le_bytes(b)
        } else {
            u32::from_be_bytes(b)
        })
    };
    let ifd = u32_at(4)? as usize;
    (0..u16_at(ifd)? as usize)
        .map(|i| ifd + 2 + i * 12)
        .find(|&e| u16_at(e) == Some(0x0112))
        .and_then(|e| u16_at(e + 8))
        .filter(|o| (1..=8).contains(o))
}

/// Orientation from a PNG `eXIf` chunk (WIC doesn't expose it). Reads chunk headers up to IDAT.
fn png_orientation(path: &Path) -> Option<u16> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path).ok()?;
    let mut head = [0u8; 8];
    f.read_exact(&mut head).ok()?;
    (head == *b"\x89PNG\r\n\x1a\n").then_some(())?;
    loop {
        f.read_exact(&mut head).ok()?;
        let len = u32::from_be_bytes(head[..4].try_into().ok()?) as usize;
        match &head[4..] {
            b"IDAT" | b"IEND" => return None,
            b"eXIf" if len <= 1 << 20 => {
                let mut t = vec![0u8; len];
                f.read_exact(&mut t).ok()?;
                return tiff_orientation(&t);
            }
            _ => {
                f.seek(SeekFrom::Current(len as i64 + 4)).ok()?;
            }
        }
    }
}

/// EXIF orientation (1..=8) of a decoded frame (PNG: from its `eXIf` chunk); 1 when absent.
unsafe fn orientation(path: &Path, frame: &IWICBitmapFrameDecode) -> u16 {
    if let Some(o) = png_orientation(path) {
        return o;
    }
    let mut orientation = 1;
    unsafe {
        if let Ok(q) = frame.GetMetadataQueryReader() {
            let mut pv = PROPVARIANT::default();
            if q.GetMetadataByName(w!("System.Photo.Orientation"), &mut pv)
                .is_ok()
            {
                let inner = &pv.Anonymous.Anonymous;
                if inner.vt == VT_UI2 && (1..=8).contains(&inner.Anonymous.uiVal) {
                    orientation = inner.Anonymous.uiVal;
                }
                let _ = PropVariantClear(&mut pv);
            }
        }
    }
    orientation
}

/// The WIC transform that shows an EXIF-oriented picture upright.
fn transform(orientation: u16) -> WICBitmapTransformOptions {
    let (r90, r180, r270, fh, fv) = (
        WICBitmapTransformRotate90.0,
        WICBitmapTransformRotate180.0,
        WICBitmapTransformRotate270.0,
        WICBitmapTransformFlipHorizontal.0,
        WICBitmapTransformFlipVertical.0,
    );
    WICBitmapTransformOptions(match orientation {
        2 => fh,
        3 => r180,
        4 => fv,
        5 => r270 | fh,
        6 => r90,
        7 => r90 | fh,
        8 => r270,
        _ => 0,
    })
}

/// Decodes a still to RGBA8 (straight alpha), turned upright by its EXIF orientation and
/// downscaled so neither side exceeds `max_side`. Same size caps as [`crate::still`].
pub fn decode_image(path: &Path, max_side: u32) -> Result<crate::Frame> {
    init()?;
    // HEIF/AVIF without the codec extension can open but fail on the first pixel read.
    decode_wic(path, max_side).map_err(|e| match e {
        Error::Codec(m) => codec_help(path, || m),
        e => e,
    })
}

/// The frame's embedded colour profile when it is an RGB one other than sRGB; bad ones are ignored.
unsafe fn icc_profile(
    factory: &IWICImagingFactory,
    frame: &IWICBitmapFrameDecode,
) -> Option<moxcms::ColorProfile> {
    const MAX_CONTEXTS: u32 = 8;
    const MAX_PROFILE: u32 = 16 << 20;
    unsafe {
        // Counted first, with the null pointer Windows documents for it (an empty Rust slice has a
        // pointer that isn't null). A decoder that can't count them still gets one asked for.
        let mut n = 0;
        let count = Interface::vtable(frame).GetColorContexts;
        if count(frame.as_raw(), 0, std::ptr::null_mut(), &mut n).is_err() {
            n = 1;
        }
        let mut all = (0..n.min(MAX_CONTEXTS))
            .map(|_| factory.CreateColorContext().ok().map(Some))
            .collect::<Option<Vec<_>>>()?;
        frame.GetColorContexts(&mut all, &mut n).ok()?;
        all.into_iter().flatten().find_map(|c| {
            if c.GetType().ok()? != WICColorContextProfile {
                return None;
            }
            let mut len = 0;
            let size = Interface::vtable(&c).GetProfileBytes;
            size(c.as_raw(), 0, std::ptr::null_mut(), &mut len)
                .ok()
                .ok()?;
            if len == 0 || len > MAX_PROFILE {
                return None;
            }
            let mut b = vec![0u8; len as usize];
            c.GetProfileBytes(&mut b, &mut len).ok()?;
            moxcms::ColorProfile::new_from_slice(&b)
                .ok()
                .filter(|p| p.color_space == moxcms::DataColorSpace::Rgb)
                .filter(|p| !crate::still::is_srgb(p))
        })
    }
}

fn decode_wic(path: &Path, max_side: u32) -> Result<crate::Frame> {
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)
                .map_err(err("WIC"))?;
        let decoder = factory
            .CreateDecoderFromFilename(
                &HSTRING::from(path),
                None,
                GENERIC_READ,
                WICDecodeMetadataCacheOnDemand,
            )
            .map_err(|e| {
                codec_help(path, || {
                    format!("Windows can't open this image: {}", e.message())
                })
            })?;
        let frame = decoder.GetFrame(0).map_err(err("image frame"))?;
        let (mut width, mut height) = (0, 0);
        frame
            .GetSize(&mut width, &mut height)
            .map_err(err("image size"))?;
        check_size(width, height)?;
        let source: IWICBitmapSource = match orientation(path, &frame) {
            1 => frame.cast().map_err(err("image frame"))?,
            o => {
                let rot = factory
                    .CreateBitmapFlipRotator()
                    .map_err(err("flip rotator"))?;
                rot.Initialize(&frame, transform(o))
                    .map_err(err("orient image"))?;
                rot.cast().map_err(err("orient image"))?
            }
        };
        let s = (f64::from(max_side.max(1)) / f64::from(width.max(height))).min(1.0);
        let source: IWICBitmapSource = if s < 1.0 {
            let (mut w, mut h) = (0, 0);
            source.GetSize(&mut w, &mut h).map_err(err("image size"))?;
            let px = |v: u32| ((f64::from(v) * s).round() as u32).max(1);
            let sc = factory.CreateBitmapScaler().map_err(err("scaler"))?;
            sc.Initialize(
                &source,
                px(w),
                px(h),
                WICBitmapInterpolationModeHighQualityCubic,
            )
            .map_err(err("scale image"))?;
            sc.cast().map_err(err("scale image"))?
        } else {
            source
        };
        let conv = factory
            .CreateFormatConverter()
            .map_err(err("format converter"))?;
        conv.Initialize(
            &source,
            &GUID_WICPixelFormat32bppRGBA,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeCustom,
        )
        .map_err(err("convert to RGBA"))?;
        conv.GetSize(&mut width, &mut height)
            .map_err(err("image size"))?;
        let stride = width as usize * 4;
        let mut bytes = vec![0u8; stride * height as usize];
        conv.CopyPixels(std::ptr::null(), stride as u32, &mut bytes)
            .map_err(err("image pixels"))?;
        // WIC hands out the file's own code values: iPhone HEICs are Display P3.
        if let Some(p) = icc_profile(&factory, &frame) {
            crate::still::convert_8(&p, &mut bytes);
        }
        Ok(crate::Frame {
            pts: 0,
            width,
            height,
            format: crate::PixelFormat::Rgba8,
            data: crate::FrameData::Cpu { bytes, stride },
        })
    }
}

/// Display dimensions (orientation applied), format and EXIF orientation of a still.
pub fn probe_image(path: &Path) -> Result<ProbeInfo> {
    init()?;
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)
                .map_err(err("WIC"))?;
        let decoder = factory
            .CreateDecoderFromFilename(
                &HSTRING::from(path),
                None,
                GENERIC_READ,
                WICDecodeMetadataCacheOnDemand,
            )
            .map_err(|e| {
                codec_help(path, || {
                    format!("Windows can't open this image: {}", e.message())
                })
            })?;
        let frame = decoder.GetFrame(0).map_err(err("image frame"))?;
        let (mut width, mut height) = (0, 0);
        frame
            .GetSize(&mut width, &mut height)
            .map_err(err("image size"))?;
        check_size(width, height)?;
        let fmt = decoder.GetContainerFormat().map_err(err("image format"))?;
        let format = [
            (GUID_ContainerFormatJpeg, "jpeg"),
            (GUID_ContainerFormatPng, "png"),
            (GUID_ContainerFormatHeif, "heif"),
            (GUID_ContainerFormatBmp, "bmp"),
            (GUID_ContainerFormatTiff, "tiff"),
            (GUID_ContainerFormatGif, "gif"),
            (GUID_ContainerFormatWebp, "webp"),
        ]
        .iter()
        .find(|(g, _)| *g == fmt)
        .map_or("image", |(_, n)| n)
        .to_string();
        let orientation = orientation(path, &frame);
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
                camera: Default::default(),
            }),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::ImageEncoder;

    /// Windows hands out a photo's own colours; the profile (iPhone photos are Display P3) is
    /// applied here.
    #[test]
    fn windows_decoded_photos_use_their_profile() {
        let dir = std::env::temp_dir().join("editelier-wic-profile");
        std::fs::create_dir_all(&dir).unwrap();
        let first = |icc: Option<moxcms::ColorProfile>| {
            // TIFF: the kind whose profiles Wine reads as they are (see docs/next-session.md).
            let f = dir.join("a.tif");
            let img = image::RgbImage::from_fn(400, 50, |x, _| {
                image::Rgb([(x * 6).min(234) as u8, 128, 30])
            });
            let mut out = Vec::new();
            let mut e = image::codecs::tiff::TiffEncoder::new(std::io::Cursor::new(&mut out));
            if let Some(p) = icc {
                e.set_icc_profile(p.encode().unwrap()).unwrap();
            }
            e.write_image(img.as_raw(), 400, 50, image::ExtendedColorType::Rgb8)
                .unwrap();
            // The encoder calls the profile's bytes BYTE (1); the standard, and Windows, want UNDEFINED (7).
            if let Some(i) = out.windows(4).position(|w| w == [0x73, 0x87, 1, 0]) {
                out[i + 2] = 7;
            }
            std::fs::write(&f, out).unwrap();
            let px = |f: crate::Frame| {
                let crate::FrameData::Cpu { bytes, .. } = f.data else {
                    panic!()
                };
                <[u8; 4]>::try_from(&bytes[39 * 4..40 * 4]).unwrap()
            };
            let windows = px(decode_image(&f, 8192).unwrap());
            // The Rust decoder reads the same file: both must agree.
            assert_eq!(windows, px(crate::still::decode(&f, 8192).unwrap().frame));
            windows
        };
        let plain = first(None);
        assert_eq!(plain, [234, 128, 30, 255]);
        let p3 = moxcms::ColorProfile::new_display_p3();
        let mut want = plain;
        crate::still::convert_8(&p3, &mut want);
        assert_ne!(want, plain);
        assert_eq!(first(Some(p3)), want);
        assert_eq!(first(Some(moxcms::ColorProfile::new_srgb())), plain);
    }
}
