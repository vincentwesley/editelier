//! Media input for Editelier: probe, PTS/keyframe index, frame-exact decode, audio decode,
//! thumbnails, waveform peaks and proxies.
//!
//! Legal split (D3): H.264, HEVC and AAC are decoded and encoded only by Windows Media Foundation
//! (`win` module). FFmpeg (LGPL build, run as a helper process) probes, indexes and decodes only the
//! royalty-free codecs in [`ffmpeg::ROYALTY_FREE`]. Public types here are platform-free.

use std::fmt;
use std::path::{Path, PathBuf};

pub mod cache;
pub mod carousel;
pub mod ffmpeg;
pub mod still;
#[cfg(windows)]
pub mod win;

pub use cache::{Thumbnail, Waveform, cache_key};
pub use ffmpeg::Tools;
pub use still::Camera;

/// Result type for this crate.
pub type Result<T> = std::result::Result<T, Error>;

/// Errors carry a plain-language message the UI can show.
#[derive(Debug)]
pub enum Error {
    Io(std::io::Error),
    /// An external tool (ffprobe/ffmpeg) failed or is missing.
    Tool(String),
    /// The file or codec can't be handled; the message says how to fix it where possible.
    Unsupported(String),
    /// Decoding or encoding failed.
    Codec(String),
    Cancelled,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io(e) => write!(f, "file error: {e}"),
            Error::Tool(m) | Error::Unsupported(m) | Error::Codec(m) => f.write_str(m),
            Error::Cancelled => f.write_str("cancelled"),
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}

/// Exact rational number (frame rates, time bases).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Rational {
    pub num: i64,
    pub den: i64,
}

impl Rational {
    pub const fn new(num: i64, den: i64) -> Self {
        Self { num, den }
    }

    /// Parses FFmpeg's `"30000/1001"` form; `None` for `0/0` or garbage.
    pub fn parse(s: &str) -> Option<Self> {
        let (n, d) = s.split_once('/').unwrap_or((s, "1"));
        let (num, den) = (n.trim().parse().ok()?, d.trim().parse().ok()?);
        (num != 0 && den != 0).then_some(Self { num, den })
    }

    pub fn as_f64(self) -> f64 {
        self.num as f64 / self.den as f64
    }

    /// `value` in units of `self` (a time base) rescaled to units of `to`, rounding to nearest
    /// (ties away from zero).
    /// Saturating: a hostile file's time base (up to `i64::MAX/1`) can't overflow or panic.
    pub fn rescale(self, value: i64, to: Rational) -> i64 {
        let n = i128::from(value)
            .saturating_mul(self.num.into())
            .saturating_mul(to.den.into());
        let d = i128::from(self.den).saturating_mul(to.num.into());
        if d == 0 {
            return 0;
        }
        let q = n
            .saturating_mul(2)
            .saturating_add(n.signum() * d.saturating_abs())
            / d.saturating_mul(2);
        q.clamp(i64::MIN.into(), i64::MAX.into()) as i64
    }
}

impl fmt::Display for Rational {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.num, self.den)
    }
}

/// Microseconds, FFmpeg's `AV_TIME_BASE`.
pub const MICROS: Rational = Rational::new(1, 1_000_000);
/// Media Foundation's 100 ns unit.
pub const HNS: Rational = Rational::new(1, 10_000_000);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaKind {
    Video,
    Audio,
    Image,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hdr {
    Hlg,
    Pq,
}

/// Colour tags as FFmpeg names them (`bt709`, `bt2020nc`, `arib-std-b67`, `tv`/`pc`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ColorInfo {
    pub primaries: Option<String>,
    pub transfer: Option<String>,
    pub matrix: Option<String>,
    pub range: Option<String>,
    pub hdr: Option<Hdr>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct VideoStream {
    /// Container stream index.
    pub index: u32,
    pub codec: String,
    pub pix_fmt: Option<String>,
    pub width: u32,
    pub height: u32,
    pub time_base: Rational,
    pub avg_fps: Option<Rational>,
    pub r_fps: Option<Rational>,
    /// Variable frame rate, detected from PTS deltas of the first frames.
    pub vfr: bool,
    /// Display rotation in degrees counter-clockwise (FFmpeg convention): 0, 90, 180 or 270.
    pub rotation: u16,
    pub color: ColorInfo,
    pub duration_us: Option<i64>,
}

impl VideoStream {
    /// Picture size as shown: coded size with width and height swapped for 90/270 rotation.
    pub fn display_size(&self) -> (u32, u32) {
        if self.rotation % 180 == 90 {
            (self.height, self.width)
        } else {
            (self.width, self.height)
        }
    }

    /// The rotation as an EXIF orientation code (1, 3, 6 or 8): how to turn decoded frames for
    /// display. 90 CCW = 270 CW = 8; 270 CCW = 90 CW = 6.
    pub fn orientation(&self) -> u16 {
        match self.rotation {
            90 => 8,
            180 => 3,
            270 => 6,
            _ => 1,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct AudioStream {
    pub index: u32,
    pub codec: String,
    pub sample_rate: u32,
    pub channels: u32,
    pub channel_layout: Option<String>,
    pub duration_us: Option<i64>,
    /// Presentation time of the first decoded sample (first packet PTS after edit lists, so it
    /// includes encoder priming and any start delay), in microseconds.
    pub start_us: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageInfo {
    /// Display size (EXIF orientation applied).
    pub width: u32,
    pub height: u32,
    /// EXIF orientation 1..=8 (1 = as stored).
    pub orientation: u16,
    pub format: String,
    /// EXIF camera fields (empty for WIC-only formats).
    pub camera: Camera,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ProbeInfo {
    pub path: PathBuf,
    pub kind: MediaKind,
    /// FFmpeg format name (`mov,mp4,m4a,3gp,3g2,mj2`, `matroska,webm`) or the WIC format.
    pub container: String,
    pub duration_us: Option<i64>,
    pub video: Vec<VideoStream>,
    pub audio: Vec<AudioStream>,
    pub image: Option<ImageInfo>,
}

const IMAGE_EXTS: &[&str] = &[
    "jpg", "jpeg", "jfif", "png", "heic", "heif", "avif", "bmp", "tif", "tiff", "gif", "webp",
];

/// Probes any supported file: JPEG/PNG/WebP/TIFF stills in [`still`], other stills through WIC,
/// everything else through ffprobe.
pub fn probe(tools: &Tools, path: &Path) -> Result<ProbeInfo> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if still::handles(path) {
        return still::probe(path);
    }
    if IMAGE_EXTS.contains(&ext.as_str()) {
        #[cfg(windows)]
        return win::wic::probe_image(path);
        #[cfg(not(windows))]
        return Err(Error::Unsupported("still images need Windows (WIC)".into()));
    }
    #[cfg_attr(not(windows), allow(unused_mut))]
    let mut info = ffmpeg::probe(tools, path)?;
    #[cfg(windows)]
    win::mf::fill_native(&mut info);
    Ok(info)
}

/// True when D4 says to make a proxy: larger than 1080p, keyframes further apart than 1 s, or VFR.
pub fn needs_proxy(v: &VideoStream, index: &Index) -> bool {
    let one_sec = Rational::new(1, 1).rescale(1, index.time_base);
    v.width.max(v.height) > 1920
        || v.width.min(v.height) > 1080
        || v.vfr
        || index
            .keyframes
            .windows(2)
            .any(|w| w[1] - w[0] > one_sec + one_sec / 100)
}

/// VFR if more than 2 % of PTS deltas differ from the median by more than container rounding
/// (1.5 time-base ticks) and 0.5 % of a frame. Input is presentation-sorted PTS.
pub fn detect_vfr(sorted_pts: &[i64]) -> bool {
    let mut d: Vec<i64> = sorted_pts
        .windows(2)
        .map(|w| w[1] - w[0])
        .filter(|&x| x > 0)
        .collect();
    if d.len() < 3 {
        return false;
    }
    let deltas = d.clone();
    d.sort_unstable();
    let median = d[d.len() / 2] as f64;
    let tol = (median * 0.005).max(1.5);
    let off = deltas
        .iter()
        .filter(|&&x| (x as f64 - median).abs() > tol)
        .count();
    off * 50 > deltas.len()
}

/// Per-video-stream frame index: presentation-ordered PTS and keyframe PTS, in `time_base`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Index {
    pub stream: u32,
    pub time_base: Rational,
    pub pts: Vec<i64>,
    pub keyframes: Vec<i64>,
}

impl Index {
    /// Position of the latest frame with PTS <= `pts` (sample-and-hold), clamped to frame 0.
    pub fn frame_at(&self, pts: i64) -> usize {
        self.pts.partition_point(|&p| p <= pts).saturating_sub(1)
    }

    /// Latest keyframe PTS <= `pts` (the first keyframe if none).
    pub fn keyframe_before(&self, pts: i64) -> i64 {
        let i = self.keyframes.partition_point(|&k| k <= pts);
        self.keyframes[i.saturating_sub(1)]
    }

    /// True if a keyframe lies in `(after, upto]`.
    pub fn keyframe_between(&self, after: i64, upto: i64) -> bool {
        let i = self.keyframes.partition_point(|&k| k <= after);
        self.keyframes.get(i).is_some_and(|&k| k <= upto)
    }

    /// PTS of the frame shown at `micros` from the start of the stream.
    pub fn pts_at_micros(&self, micros: i64) -> i64 {
        let first = self.pts.first().copied().unwrap_or(0);
        self.pts[self.frame_at(first.saturating_add(MICROS.rescale(micros, self.time_base)))]
    }

    /// PTS of the frame shown at `ticks` (at `ticks_per_sec`) from the first frame: latest
    /// PTS <= t, sample-and-hold (D4).
    pub fn pts_at_ticks(&self, ticks: i64, ticks_per_sec: i64) -> i64 {
        let tb = self.time_base;
        let den = tb.num as i128 * ticks_per_sec as i128;
        let off = (ticks as i128 * tb.den as i128 + den / 2)
            .checked_div_euclid(den)
            .unwrap_or(0)
            .clamp(i64::MIN.into(), i64::MAX.into()) as i64;
        self.pts[self.frame_at(self.pts[0].saturating_add(off))]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PixelFormat {
    /// 8-bit 4:2:0, Y plane then interleaved UV plane.
    Nv12,
    /// 10-bit in the high bits of 16-bit words, same layout as NV12.
    P010,
    /// 8-bit RGBA, straight alpha.
    Rgba8,
    /// RGBA half floats (little-endian), R'G'B' code values in 0..1: 16-bit stills.
    RgbaF16,
    /// RGBA half floats, scene-linear Rec.709 (may exceed 1): float stills.
    RgbaF16Linear,
}

/// Decoded frame. `Cpu` buffers have `height` Y rows then `height / 2` UV rows (NV12/P010) or
/// `height` RGBA rows, each `stride` bytes.
pub struct Frame {
    /// PTS in the stream time base.
    pub pts: i64,
    pub width: u32,
    pub height: u32,
    pub format: PixelFormat,
    pub data: FrameData,
}

pub enum FrameData {
    Cpu {
        bytes: Vec<u8>,
        stride: usize,
    },
    /// Decoder surface on the caller's D3D11 device. Kept alive (out of the decoder pool) for as
    /// long as this frame lives.
    #[cfg(windows)]
    D3D11(win::GpuFrame),
}

impl Frame {
    /// The Y (luma) plane, or `None` for GPU/RGBA frames. P010 returns the high byte per sample.
    pub fn luma(&self) -> Option<Vec<u8>> {
        let FrameData::Cpu { bytes, stride } = &self.data else {
            return None;
        };
        let (w, h) = (self.width as usize, self.height as usize);
        let mut out = Vec::with_capacity(w * h);
        for row in bytes.chunks(*stride).take(h) {
            match self.format {
                PixelFormat::Nv12 => out.extend_from_slice(&row[..w]),
                PixelFormat::P010 => out.extend((0..w).map(|x| row[2 * x + 1])),
                PixelFormat::Rgba8 | PixelFormat::RgbaF16 | PixelFormat::RgbaF16Linear => {
                    return None;
                }
            }
        }
        Some(out)
    }

    /// RGBA8 copy of a CPU frame (BT.601 for <= 576 lines, else BT.709; limited range).
    /// The GPU path does this properly in the render crate; this is for thumbnails and tests.
    pub fn to_rgba(&self) -> Option<Vec<u8>> {
        let FrameData::Cpu { bytes, stride } = &self.data else {
            return None;
        };
        let (w, h, s) = (self.width as usize, self.height as usize, *stride);
        if let PixelFormat::RgbaF16 | PixelFormat::RgbaF16Linear = self.format {
            let lin = self.format == PixelFormat::RgbaF16Linear;
            let code = |b: &[u8]| {
                let v = half::f16::from_le_bytes([b[0], b[1]]).to_f32();
                let v = if lin { v.max(0.0).powf(1.0 / 2.4) } else { v };
                (v.clamp(0.0, 1.0) * 255.0).round() as u8
            };
            return Some(
                bytes
                    .chunks(s)
                    .take(h)
                    .flat_map(|r| r[..w * 8].chunks(2).map(code))
                    .collect(),
            );
        }
        if self.format == PixelFormat::Rgba8 {
            return Some(
                bytes
                    .chunks(s)
                    .take(h)
                    .flat_map(|r| &r[..w * 4])
                    .copied()
                    .collect(),
            );
        }
        let (kr, kb) = if h <= 576 {
            (0.299, 0.114)
        } else {
            (0.2126, 0.0722)
        };
        let kg = 1.0 - kr - kb;
        let px = |row: &[u8], x: usize| -> f32 {
            match self.format {
                PixelFormat::P010 => {
                    u16::from_le_bytes([row[2 * x], row[2 * x + 1]]) as f32 / 256.0
                }
                _ => row[x] as f32,
            }
        };
        let uv_off = s * h;
        let mut out = vec![255u8; w * h * 4];
        for y in 0..h {
            let yrow = &bytes[y * s..];
            let crow = &bytes[uv_off + (y / 2) * s..];
            for x in 0..w {
                let luma = (px(yrow, x) - 16.0) * (255.0 / 219.0);
                let cb = (px(crow, x & !1) - 128.0) * (255.0 / 224.0);
                let cr = (px(crow, (x & !1) + 1) - 128.0) * (255.0 / 224.0);
                let r = luma + 2.0 * (1.0 - kr) * cr;
                let b = luma + 2.0 * (1.0 - kb) * cb;
                let g = (luma - kr * r - kb * b) / kg;
                let o = (y * w + x) * 4;
                out[o] = r.clamp(0.0, 255.0) as u8;
                out[o + 1] = g.clamp(0.0, 255.0) as u8;
                out[o + 2] = b.clamp(0.0, 255.0) as u8;
            }
        }
        Some(out)
    }
}

/// Interleaved f32 audio at 48 kHz.
#[derive(Clone, Debug, Default)]
pub struct AudioBuffer {
    pub sample_rate: u32,
    pub channels: u32,
    pub samples: Vec<f32>,
}

pub(crate) fn f32_le(bytes: &[u8]) -> Vec<f32> {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect()
}

/// How loud each channel of a surround track goes to the left and right of the stereo the app
/// mixes: `(left, right)` per channel, in the order Windows and FFmpeg both hand them over (front
/// left, front right, centre, bass, back, sides). The centre is where speech sits on surround
/// recordings, so it goes to both sides. ITU-R BS.775 proportions, 3 dB down so that front and
/// centre together don't clip; the bass channel is left out, as usual.
pub fn stereo_gains(channels: u32, layout: Option<&str>) -> Vec<(f32, f32)> {
    const FRONT: f32 = std::f32::consts::FRAC_1_SQRT_2;
    const L: (f32, f32) = (FRONT, 0.0);
    const R: (f32, f32) = (0.0, FRONT);
    const C: (f32, f32) = (0.5, 0.5);
    const BL: (f32, f32) = (0.5, 0.0);
    const BR: (f32, f32) = (0.0, 0.5);
    const BC: (f32, f32) = (0.35, 0.35);
    const LFE: (f32, f32) = (0.0, 0.0);
    match (channels, layout) {
        (0 | 1, _) => vec![(1.0, 1.0)],
        (2, _) => vec![(1.0, 0.0), (0.0, 1.0)],
        (3, Some("2.1")) => vec![L, R, LFE],
        (3, _) => vec![L, R, C],
        (4, Some("4.0")) => vec![L, R, C, BC],
        (4, Some("3.1")) => vec![L, R, C, LFE],
        (4, _) => vec![L, R, BL, BR],
        (5, Some("4.1")) => vec![L, R, C, LFE, BC],
        (5, _) => vec![L, R, C, BL, BR],
        (6, _) => vec![L, R, C, LFE, BL, BR],
        (7, _) => vec![L, R, C, LFE, BC, BL, BR],
        (8, _) => vec![L, R, C, LFE, BL, BR, BL, BR],
        // Unknown arrangements: the first two channels as they are.
        (n, _) => {
            let mut v = vec![LFE; n as usize];
            (v[0], v[1]) = ((1.0, 0.0), (0.0, 1.0));
            v
        }
    }
}

/// One frame of interleaved audio as (left, right), with [`stereo_gains`].
pub fn to_stereo(frame: &[f32], gains: &[(f32, f32)]) -> (f32, f32) {
    frame
        .iter()
        .zip(gains)
        .fold((0.0, 0.0), |(l, r), (s, g)| (l + s * g.0, r + s * g.1))
}

/// Output sample rate for all decoded audio.
pub const SAMPLE_RATE: u32 = 48_000;

/// Resamples interleaved audio to 48 kHz (no-op if already 48 kHz).
pub fn resample_to_48k(input: AudioBuffer) -> Result<AudioBuffer> {
    let mut samples = Vec::new();
    let mut r = To48k::new(input.sample_rate, input.channels)?;
    let mut sink = |s: &[f32]| {
        samples.extend_from_slice(s);
        Ok(())
    };
    r.push(&input.samples, &mut sink)?;
    r.finish(&mut sink)?;
    Ok(AudioBuffer {
        sample_rate: SAMPLE_RATE,
        channels: input.channels,
        samples,
    })
}

/// Streaming resampler to 48 kHz (rubato), delay-compensated: output frame k is at input time
/// k / 48000, and the output has `floor(input frames * ratio)` frames once finished.
pub struct To48k {
    r: Option<Box<dyn rubato::Resampler<f32>>>,
    ch: usize,
    pending: Vec<f32>,
    out: Vec<f32>,
    trim: usize,
    frames_in: u64,
    frames_out: u64,
    /// Output frames per input frame, as (out, in).
    ratio: (u64, u64),
}

impl To48k {
    /// From `rate` Hz (FFT resampler, fixed ratio).
    pub fn new(rate: u32, channels: u32) -> Result<Self> {
        use rubato::{Fft, FixedSync};
        let ch = channels.max(1) as usize;
        let r: Option<Box<dyn rubato::Resampler<f32>>> = if rate == SAMPLE_RATE || rate == 0 {
            None
        } else {
            Some(Box::new(
                Fft::<f32>::new(
                    rate as usize,
                    SAMPLE_RATE as usize,
                    1024,
                    ch,
                    FixedSync::Input,
                )
                .map_err(|e| Error::Codec(format!("resample failed: {e}")))?,
            ))
        };
        Ok(Self::with(r, ch, (SAMPLE_RATE.into(), rate.max(1).into())))
    }

    /// Varispeed (pitch follows speed): 48 kHz audio played `num/den` times as fast, so the
    /// output has `den/num` frames per input frame. rubato `Async` sinc (D26, R07 §4).
    pub fn varispeed(num: u32, den: u32, channels: u32) -> Result<Self> {
        use rubato::{Async, FixedAsync, SincInterpolationParameters};
        let ch = channels.max(1) as usize;
        let (num, den) = (num.max(1), den.max(1));
        let r: Option<Box<dyn rubato::Resampler<f32>>> = if num == den {
            None
        } else {
            Some(Box::new(
                Async::<f32>::new_sinc(
                    f64::from(den) / f64::from(num),
                    1.0,
                    &SincInterpolationParameters::default(),
                    1024,
                    ch,
                    FixedAsync::Input,
                )
                .map_err(|e| Error::Codec(format!("resample failed: {e}")))?,
            ))
        };
        Ok(Self::with(r, ch, (den.into(), num.into())))
    }

    fn with(r: Option<Box<dyn rubato::Resampler<f32>>>, ch: usize, ratio: (u64, u64)) -> Self {
        let (trim, out) = r
            .as_ref()
            .map_or((0, 0), |r| (r.output_delay(), r.output_frames_max() * ch));
        Self {
            r,
            ch,
            pending: Vec::new(),
            out: vec![0.0; out],
            trim,
            frames_in: 0,
            frames_out: 0,
            ratio,
        }
    }

    fn want(&self) -> u64 {
        (self.frames_in as u128 * self.ratio.0 as u128 / self.ratio.1 as u128) as u64
    }

    /// Runs one resampler chunk over `pending` (zero-padded when `partial`) and emits the output.
    fn step(&mut self, partial: bool, sink: &mut dyn FnMut(&[f32]) -> Result<()>) -> Result<()> {
        use rubato::audioadapter_buffers::direct::InterleavedSlice;
        let err = |e: &dyn fmt::Display| Error::Codec(format!("resample failed: {e}"));
        let r = self.r.as_mut().expect("resampling");
        let need = r.input_frames_next();
        let have = (self.pending.len() / self.ch).min(need);
        let mut chunk = self.pending[..have * self.ch].to_vec();
        chunk.resize(need * self.ch, 0.0);
        let src = InterleavedSlice::new(&chunk, self.ch, need).map_err(|e| err(&e))?;
        let frames = self.out.len() / self.ch;
        let mut dst =
            InterleavedSlice::new_mut(&mut self.out, self.ch, frames).map_err(|e| err(&e))?;
        let (_, produced) = r
            .process_into_buffer(&src, &mut dst, None)
            .map_err(|e| err(&e))?;
        self.pending.drain(..have * self.ch);
        let skip = self.trim.min(produced);
        self.trim -= skip;
        let mut n = (produced - skip) as u64;
        if partial {
            n = n.min(self.want().saturating_sub(self.frames_out));
        }
        self.frames_out += n;
        sink(&self.out[skip * self.ch..(skip + n as usize) * self.ch])
    }

    /// Feeds interleaved input at the source rate; resampled output goes to `sink`.
    pub fn push(
        &mut self,
        input: &[f32],
        sink: &mut dyn FnMut(&[f32]) -> Result<()>,
    ) -> Result<()> {
        self.frames_in += (input.len() / self.ch) as u64;
        let Some(r) = &self.r else {
            return sink(input);
        };
        let need = r.input_frames_next() * self.ch;
        self.pending.extend_from_slice(input);
        while self.pending.len() >= need {
            self.step(false, sink)?;
        }
        Ok(())
    }

    /// Flushes the resampler's tail.
    pub fn finish(mut self, sink: &mut dyn FnMut(&[f32]) -> Result<()>) -> Result<()> {
        if self.r.is_none() {
            return Ok(());
        }
        while self.frames_out < self.want() {
            self.step(true, sink)?;
        }
        Ok(())
    }
}

/// Renders a speed-changed copy of a 48 kHz stereo f32 LE cache file `src` into `dst`:
/// `num/den` times as fast, `floor(frames * den / num)` frames, frame 0 at source frame 0.
/// `keep_pitch` time-stretches with the helper's LGPL `atempo` (WSOLA); otherwise varispeed
/// (pitch follows speed) with rubato. Written to `dst.part`, then renamed.
pub fn speed_pcm(
    tools: &Tools,
    src: &Path,
    dst: &Path,
    (num, den): (u32, u32),
    keep_pitch: bool,
) -> Result<()> {
    use std::io::{Read, Write};
    let part = dst.with_extension("part");
    let frames = std::fs::metadata(src)?.len() / 8;
    let want = (u128::from(frames) * u128::from(den) / u128::from(num.max(1))) as u64;
    let res = (|| -> Result<()> {
        if keep_pitch {
            ffmpeg::atempo(tools, src, &part, f64::from(num) / f64::from(den.max(1)))?;
            // atempo's length is within a few frames of exact: pad with silence or cut.
            std::fs::OpenOptions::new()
                .write(true)
                .open(&part)?
                .set_len(want * 8)?;
            return Ok(());
        }
        let mut r = To48k::varispeed(num, den, 2)?;
        let mut w = std::io::BufWriter::new(std::fs::File::create(&part)?);
        let mut sink = |s: &[f32]| -> Result<()> {
            for x in s {
                w.write_all(&x.to_le_bytes())?;
            }
            Ok(())
        };
        let mut f = std::io::BufReader::new(std::fs::File::open(src)?);
        let mut buf = vec![0u8; 1 << 16];
        loop {
            // Whole stereo frames per push.
            let mut got = 0;
            while got < buf.len() {
                match f.read(&mut buf[got..])? {
                    0 => break,
                    k => got += k,
                }
            }
            if got < 8 {
                break;
            }
            r.push(&f32_le(&buf[..got - got % 8]), &mut sink)?;
        }
        r.finish(&mut sink)?;
        w.flush()?;
        Ok(())
    })();
    if let Err(e) = res {
        let _ = std::fs::remove_file(&part);
        return Err(e);
    }
    std::fs::rename(&part, dst)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rational_parse_and_rescale() {
        assert_eq!(
            Rational::parse("30000/1001"),
            Some(Rational::new(30000, 1001))
        );
        assert_eq!(Rational::parse("0/0"), None);
        // 1001 ticks at 1/30000 = 333_667 hns (33.3667 ms, rounded)
        assert_eq!(Rational::new(1, 30000).rescale(1001, HNS), 333_667);
        assert_eq!(Rational::new(1, 30000).rescale(-1001, HNS), -333_667);
        // A hostile time base saturates instead of overflowing (a debug-build panic).
        let huge = Rational::new(i64::MAX, 1);
        assert_eq!(huge.rescale(i64::MAX, HNS), i64::MAX);
        assert_eq!(huge.rescale(i64::MIN, HNS), i64::MIN);
        assert_eq!(
            MICROS.rescale(i64::MAX, Rational::new(1, i64::MAX)),
            i64::MAX
        );
    }

    #[test]
    fn vfr_detection() {
        let cfr: Vec<i64> = (0..300).map(|i| i * 1001).collect();
        assert!(!detect_vfr(&cfr));
        // MKV millisecond rounding of 29.97 fps (33/34 ms) is still CFR
        let mkv: Vec<i64> = (0..300)
            .map(|i| (i as f64 * 33.3667).round() as i64)
            .collect();
        assert!(!detect_vfr(&mkv));
        let mut vfr = cfr.clone();
        for (i, p) in vfr.iter_mut().enumerate() {
            *p += (i as i64 * 7919) % 400;
        }
        vfr.sort_unstable();
        assert!(detect_vfr(&vfr));
    }

    #[test]
    fn index_lookup() {
        let ix = Index {
            stream: 0,
            time_base: Rational::new(1, 30),
            pts: (0..10).collect(),
            keyframes: vec![0, 5],
        };
        assert_eq!(ix.frame_at(-3), 0);
        assert_eq!(ix.frame_at(7), 7);
        assert_eq!(ix.frame_at(99), 9);
        assert_eq!(ix.keyframe_before(4), 0);
        assert_eq!(ix.keyframe_before(5), 5);
        assert!(ix.keyframe_between(4, 5));
        assert!(!ix.keyframe_between(5, 9));
        assert_eq!(ix.pts_at_micros(100_000), 3);
    }

    /// Frequency of the left channel from rising zero crossings over the middle half.
    fn freq(stereo: &[f32]) -> f64 {
        let l: Vec<f32> = stereo.iter().step_by(2).copied().collect();
        let (a, b) = (l.len() / 4, l.len() * 3 / 4);
        let ups: Vec<usize> = (a..b).filter(|&i| l[i - 1] < 0.0 && l[i] >= 0.0).collect();
        let span = (ups[ups.len() - 1] - ups[0]) as f64 / f64::from(SAMPLE_RATE);
        (ups.len() - 1) as f64 / span
    }

    #[test]
    fn speed_pcm_sample_count_and_pitch() {
        // A-CUT-09 audio: 3 s of 1 kHz at 2x and 0.5x, varispeed (rubato) and keep-pitch (atempo).
        let dir = std::env::temp_dir().join("editelier-speed-tests");
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("sine.pcm");
        let n = 48_000 * 3;
        let bytes: Vec<u8> = (0..n)
            .flat_map(|i| {
                let x = 0.5 * (i as f32 * 1000.0 * std::f32::consts::TAU / 48_000.0).sin();
                [x, x]
            })
            .flat_map(f32::to_le_bytes)
            .collect();
        std::fs::write(&src, bytes).unwrap();
        let tools = Tools::locate().ok();
        for (num, den) in [(2u32, 1u32), (1, 2)] {
            for keep in [false, true] {
                let Some(t) = tools
                    .clone()
                    .or_else(|| (!keep).then(|| Tools::in_dir(&dir)))
                else {
                    eprintln!("SKIP keep-pitch {num}/{den}: no FFmpeg helper");
                    continue;
                };
                let dst = dir.join(format!("out-{num}-{den}-{keep}.pcm"));
                speed_pcm(&t, &src, &dst, (num, den), keep).unwrap();
                let out = f32_le(&std::fs::read(&dst).unwrap());
                let want = (n * den as usize / num as usize) as i64;
                assert!(((out.len() / 2) as i64 - want).abs() <= 1, "{}", out.len());
                let hz = if keep {
                    1000.0
                } else {
                    1000.0 * num as f64 / den as f64
                };
                let got = freq(&out);
                assert!(
                    (got / hz - 1.0).abs() <= 0.01,
                    "{num}/{den} keep={keep}: {got} Hz"
                );
            }
        }
    }

    #[test]
    fn streaming_resample_keeps_time() {
        // A click at 0.5 s of 44.1 kHz input lands at 0.5 s of the 48 kHz output.
        let mut input = vec![0.0f32; 44_100];
        input[22_050] = 1.0;
        let mut out = Vec::new();
        let mut r = To48k::new(44_100, 1).unwrap();
        let mut sink = |s: &[f32]| {
            out.extend_from_slice(s);
            Ok(())
        };
        for c in input.chunks(777) {
            r.push(c, &mut sink).unwrap();
        }
        r.finish(&mut sink).unwrap();
        assert_eq!(out.len(), 48_000);
        let peak = (0..out.len())
            .max_by(|&a, &b| out[a].abs().total_cmp(&out[b].abs()))
            .unwrap();
        assert!((peak as i64 - 24_000).abs() <= 1, "click at {peak}");
    }
}
