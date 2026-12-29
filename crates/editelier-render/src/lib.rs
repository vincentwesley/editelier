//! Editelier's wgpu renderer (D5, D20): imports decoded frames, converts tagged Y'CbCr to RGB,
//! runs the per-clip stage (input transform → scene-linear, then the fused grade pass: Fix → Look
//! → Film → DRT, D24) into a display-linear f16 clip texture, composites the canvas (fit/fill, titles) and writes outputs: Rec.709 code
//! values for the preview surface or an RGBA8 readback, and NV12 BT.709 limited for export.
//!
//! The device is the caller's: the preview creates one for its surface and shares it, export and
//! tests use [`Gpu::headless`].
//!
//! Decoded D3D11 frames and export output cross between Media Foundation and wgpu without a CPU
//! copy through [`Interop`] (shared NT-handle NV12 textures + two shared fences, same adapter);
//! CPU frames ([`Pixels::Nv12`] etc.) remain the fallback when interop isn't available.

mod auto;
mod crop;
mod curves;
mod grade;
#[cfg(windows)]
mod interop;
mod lut;
mod orient;
mod quality;
pub mod scopes;
mod text;

pub use auto::auto_fix;
pub use grade::BeforeAfter;
#[cfg(windows)]
pub use interop::{GpuImage, Interop, Nv12Frame};
pub use lut::{LutId, register_lut, registered_lut, unregister_lut};
pub use orient::Orient;
pub use quality::ssim;
pub use scopes::{ScopeKind, Scopes};
pub use text::Fonts;

use editelier_core::{
    Film, Fix, Framing, LookParams, ResolvedGrade, TitleClip, TransitionKind, Xf,
};
use std::fmt;
use text::TitleCache;

#[derive(Debug)]
pub struct RenderError(pub String);

impl fmt::Display for RenderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for RenderError {}

pub type Result<T> = std::result::Result<T, RenderError>;

const BACKENDS: wgpu::Backends = if cfg!(windows) {
    wgpu::Backends::DX12
} else {
    wgpu::Backends::VULKAN
};

/// A wgpu instance, adapter, device and queue. Clones share the device; the preview makes its
/// surface from `instance` so it can present with the same device.
#[derive(Clone)]
pub struct Gpu {
    pub instance: wgpu::Instance,
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
}

impl Gpu {
    /// Features the renderer uses when the adapter has them (P010 needs 16-bit norm textures,
    /// zero-copy decode NV12 textures, grade timing timestamp queries).
    pub fn wanted_features(adapter: &wgpu::Adapter) -> wgpu::Features {
        adapter.features()
            & (wgpu::Features::TEXTURE_FORMAT_16BIT_NORM
                | wgpu::Features::TEXTURE_FORMAT_NV12
                | wgpu::Features::TIMESTAMP_QUERY)
    }

    /// DX12 device on the high-performance adapter (any DX12 adapter can present to an HWND);
    /// Vulkan off Windows, where only the tests run.
    pub fn headless() -> Result<Gpu> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: BACKENDS,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        }))
        .map_err(|e| RenderError(format!("no GPU adapter: {e}")))?;
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("render"),
            required_features: Self::wanted_features(&adapter),
            ..Default::default()
        }))
        .map_err(|e| RenderError(format!("no GPU device: {e}")))?;
        Ok(Gpu {
            instance,
            adapter,
            device,
            queue,
        })
    }
}

/// Y'CbCr matrix of a source.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Matrix {
    Bt601,
    Bt709,
    Bt2020,
}

impl Matrix {
    fn kr_kb(self) -> (f32, f32) {
        match self {
            Matrix::Bt601 => (0.299, 0.114),
            Matrix::Bt709 => (0.2126, 0.0722),
            Matrix::Bt2020 => (0.2627, 0.0593),
        }
    }
}

/// Transfer function of a source (D20): SDR goes through the inverse DRT; HLG and PQ (BT.2020
/// primaries) go to scene-linear through their inverse OETF / EOTF, Apple Log (BT.2020 primaries)
/// through its published inverse curve.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Transfer {
    #[default]
    Sdr,
    Hlg,
    Pq,
    AppleLog,
}

/// How to read a source's Y'CbCr: matrix, range and transfer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SourceColor {
    pub matrix: Matrix,
    pub full_range: bool,
    pub transfer: Transfer,
    /// The media's input LUT (D28): applied to the code values first, its output read as SDR.
    /// Not registered (missing from the store) = none.
    pub input_lut: Option<LutId>,
}

impl SourceColor {
    /// From FFmpeg tag names; untagged falls back to 601 for ≤ 576 lines, else 709, limited (D5).
    pub fn from_tags(matrix: Option<&str>, range: Option<&str>, height: u32) -> Self {
        let matrix = match matrix {
            Some("bt709") => Matrix::Bt709,
            Some("bt470bg" | "smpte170m" | "bt601") => Matrix::Bt601,
            Some(m) if m.starts_with("bt2020") => Matrix::Bt2020,
            _ if height <= 576 => Matrix::Bt601,
            _ => Matrix::Bt709,
        };
        SourceColor {
            matrix,
            full_range: matches!(range, Some("pc" | "full" | "jpeg")),
            transfer: Transfer::Sdr,
            input_lut: None,
        }
    }

    /// With the transfer from an FFmpeg `color_transfer` tag (`arib-std-b67` HLG, `smpte2084`
    /// PQ; anything else is SDR).
    pub fn with_transfer(self, tag: Option<&str>) -> Self {
        let transfer = match tag {
            Some("arib-std-b67") => Transfer::Hlg,
            Some("smpte2084") => Transfer::Pq,
            _ => Transfer::Sdr,
        };
        SourceColor { transfer, ..self }
    }
}

/// Decoded pixels. NV12/P010: `data` holds `height` Y rows then `height / 2` CbCr rows, each
/// `stride` bytes (the media crate's CPU frame layout). RGBA: straight alpha, R'G'B' code values.
#[derive(Clone, Copy, Debug)]
pub enum Pixels<'a> {
    Nv12 {
        data: &'a [u8],
        stride: usize,
    },
    P010 {
        data: &'a [u8],
        stride: usize,
    },
    Rgba8 {
        data: &'a [u8],
        stride: usize,
    },
    /// RGBA half floats (little-endian), straight alpha: 16-bit stills as R'G'B' code values,
    /// float stills (`linear`) as scene-linear Rec.709 that skips the inverse DRT (D27).
    RgbaF16 {
        data: &'a [u8],
        stride: usize,
        linear: bool,
    },
    /// NV12 already on this renderer's GPU (zero-copy decode).
    #[cfg(windows)]
    Gpu(&'a GpuImage),
}

#[derive(Clone, Copy, Debug)]
pub struct SourceFrame<'a> {
    pub width: u32,
    pub height: u32,
    pub pixels: Pixels<'a>,
    pub color: SourceColor,
    /// How to turn the stored picture upright (EXIF code; rotation metadata for video).
    pub orient: Orient,
}

/// How a clip sits in a canvas of another aspect.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Fit {
    /// Whole frame visible, letterbox or pillarbox bars.
    #[default]
    Contain,
    /// Canvas filled, edges cropped.
    Cover,
}

const SHADERS: &str = include_str!("shaders.wgsl");
/// Tetrahedral LUT sampling, appended to the common part (functions only, no bindings).
const LUT_WGSL: &str = include_str!("lut.wgsl");
const CANVAS_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

fn section(name: &str) -> &'static str {
    SHADERS
        .split("\n//#")
        .find(|s| s.starts_with(name))
        .unwrap_or_default()
}

fn shader(device: &wgpu::Device, name: &str) -> wgpu::ShaderModule {
    module(device, name, &format!("//{}", section(name)))
}

fn module(device: &wgpu::Device, label: &str, body: &str) -> wgpu::ShaderModule {
    device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source: wgpu::ShaderSource::Wgsl(wgsl(body).into()),
    })
}

/// The common part of shaders.wgsl, lut.wgsl, then `body`.
fn wgsl(body: &str) -> String {
    let common = SHADERS.split("\n//#").next().unwrap_or_default();
    format!("{common}\n{LUT_WGSL}\n{body}")
}

/// The input pass with the grade fused in: clip + grade (bindings moved to group 1) + clipgrade.
fn clip_grade_body() -> String {
    format!(
        "//{}\n//{}\n//{}",
        section("clip"),
        section("grade").replace("@group(0)", "@group(1)"),
        section("clipgrade")
    )
}

fn texture(
    device: &wgpu::Device,
    label: &str,
    (w, h): (u32, u32),
    format: wgpu::TextureFormat,
    usage: wgpu::TextureUsages,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: w.max(1),
            height: h.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage,
        view_formats: &[],
    })
}

/// An `n`³ `Rgba32Float` 3D texture for a LUT cube (lut.wgsl).
fn lut_cube(device: &wgpu::Device, n: u32) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("lut-cube"),
        size: wgpu::Extent3d {
            width: n,
            height: n,
            depth_or_array_layers: n,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D3,
        format: wgpu::TextureFormat::Rgba32Float,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

/// The creative LUT a grade draws with: none at 0 % or without a valid hash.
fn creative_lut_id(g: &ResolvedGrade) -> Option<LutId> {
    g.lut
        .as_ref()
        .filter(|l| l.strength > 0.0)
        .and_then(|l| LutId::from_hex(&l.file.hash))
}

fn uniform(device: &wgpu::Device, bytes: &[u8]) -> wgpu::Buffer {
    use wgpu::util::DeviceExt;
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("uniform"),
        contents: bytes,
        usage: wgpu::BufferUsages::UNIFORM,
    })
}

fn words(v: &[u32]) -> Vec<u8> {
    v.iter().flat_map(|w| w.to_le_bytes()).collect()
}

fn floats(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|w| w.to_le_bytes()).collect()
}

/// QuadU: rect, tint, mode, then an identity placement (see [`place`]) and no crop
/// ([`crop::write`]).
fn quad_uniform(rect: [f32; 4], tint: [f32; 4], mode: u32) -> Vec<u8> {
    let mut b = floats(&rect);
    b.extend(floats(&tint));
    b.extend(words(&[mode, 0, 0, 0]));
    b.extend(floats(&[1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0]));
    b.extend(floats(&[0.0; 8]));
    b
}

/// Writes layer transform `xf` into a QuadU (scale and rotation about the rect centre in canvas
/// pixels, then the offset; positive rotation is clockwise on screen). Identity leaves the quad
/// on the untransformed path, bit for bit.
fn place(u: &mut [u8], rect: [f32; 4], canvas: (u32, u32), xf: Xf) {
    if xf == Xf::IDENTITY {
        return;
    }
    let (sin, cos) = xf.rotation.to_radians().sin_cos();
    let m = [xf.scale * cos, -xf.scale * sin, 2.0 * xf.x, -2.0 * xf.y];
    let aspect = canvas.0.max(1) as f32 / canvas.1.max(1) as f32;
    let pivot = [
        (rect[0] + rect[2]) / 2.0,
        (rect[1] + rect[3]) / 2.0,
        aspect,
        1.0,
    ];
    u[48..64].copy_from_slice(&floats(&m));
    u[64..80].copy_from_slice(&floats(&pivot));
}

/// Opacity of a quad: titles scale their premultiplied tint, clips switch to mode 2 (sample
/// times `tint.a`). Opacity 1 changes nothing.
fn fade(u: &mut [u8], opacity: f32) {
    if opacity == 1.0 {
        return;
    }
    if u[32..36] == 1u32.to_le_bytes() {
        let tint: Vec<f32> = u[16..32]
            .chunks(4)
            .map(|b| f32::from_le_bytes(b.try_into().unwrap()) * opacity)
            .collect();
        u[16..32].copy_from_slice(&floats(&tint));
    } else {
        u[28..32].copy_from_slice(&opacity.to_le_bytes());
        u[32..36].copy_from_slice(&2u32.to_le_bytes());
    }
}

/// Soft edge half-width of a wipe, in canvas widths.
pub const WIPE_SOFT: f32 = 0.02;

/// CPU reference of the transition pass (A-CUT-08 parity tests): one premultiplied
/// display-linear pixel of outgoing `a` and incoming `b` at horizontal position `u` (pixel
/// centre / canvas width).
pub fn transition_pixel(
    kind: TransitionKind,
    progress: f32,
    a: [f32; 4],
    b: [f32; 4],
    u: f32,
) -> [f32; 4] {
    let mix =
        |x: [f32; 4], y: [f32; 4], t: f32| std::array::from_fn(|i| x[i] * (1.0 - t) + y[i] * t);
    let p = progress;
    match kind {
        TransitionKind::Dissolve => mix(a, b, p),
        TransitionKind::DipBlack | TransitionKind::DipWhite => {
            let c = if kind == TransitionKind::DipWhite {
                1.0
            } else {
                0.0
            };
            let c = [c, c, c, 1.0];
            if p < 0.5 {
                mix(a, c, 2.0 * p)
            } else {
                mix(c, b, 2.0 * p - 1.0)
            }
        }
        TransitionKind::WipeLeft | TransitionKind::WipeRight => {
            let x = if kind == TransitionKind::WipeRight {
                1.0 - u
            } else {
                u
            };
            let s = WIPE_SOFT;
            let e = p * (1.0 + 2.0 * s) - s;
            let t = ((x - (e - s)) / (2.0 * s)).clamp(0.0, 1.0);
            mix(a, b, 1.0 - t * t * (3.0 - 2.0 * t))
        }
    }
}

fn transition_code(kind: TransitionKind) -> u32 {
    match kind {
        TransitionKind::Dissolve => 0,
        TransitionKind::DipBlack => 1,
        TransitionKind::DipWhite => 2,
        TransitionKind::WipeLeft => 3,
        TransitionKind::WipeRight => 4,
    }
}

/// One layer for [`Renderer::compose_layers`], listed bottom to top.
#[derive(Clone, Copy, Debug)]
pub enum Draw<'a> {
    /// The graded picture in clip slot `slot`, fitted, then placed by `xf`, times `opacity`.
    Clip { slot: usize, xf: Xf, opacity: f32 },
    /// Outgoing `a` and incoming `b` (slot, xf, opacity; `None` = nothing) blended by `kind`
    /// at `progress` in display-linear light.
    Transition {
        a: Option<(usize, Xf, f32)>,
        b: Option<(usize, Xf, f32)>,
        kind: TransitionKind,
        progress: f32,
    },
    /// Never graded (D20).
    Title {
        title: &'a TitleClip,
        xf: Xf,
        opacity: f32,
    },
}

/// NDC rect (x0, y0 bottom, x1, y1 top) of a `src`-sized image placed in `dst` with `fit`.
pub fn fit_rect(src: (u32, u32), dst: (u32, u32), fit: Fit) -> [f32; 4] {
    let (sw, sh) = (src.0.max(1) as f32, src.1.max(1) as f32);
    let (dw, dh) = (dst.0.max(1) as f32, dst.1.max(1) as f32);
    let s = match fit {
        Fit::Contain => (dw / sw).min(dh / sh),
        Fit::Cover => (dw / sw).max(dh / sh),
    };
    let (hx, hy) = (sw * s / dw, sh * s / dh);
    [-hx, -hy, hx, hy]
}

/// One clip slot (a video layer of the frame): its textures and the grade they were drawn with.
struct Slot {
    clip: Option<Clip>,
    orient: Orient,
    grade: ResolvedGrade,
    /// Seeds the grain.
    frame: u64,
    /// The grade, bypass, overlay or frame index changed since the clip was last graded.
    regrade: bool,
    show: bool,
    /// Crop/straighten/pan-zoom and its progress (D27); `None` shows the whole picture.
    framing: Option<(Framing, f64)>,
}

impl Default for Slot {
    fn default() -> Self {
        Slot {
            clip: None,
            orient: Orient::default(),
            grade: neutral_grade(),
            frame: 0,
            regrade: false,
            show: false,
            framing: None,
        }
    }
}

struct Clip {
    size: (u32, u32),
    kind: u8,
    a: wgpu::Texture,
    b: wgpu::Texture,
    /// Scene-linear, straight alpha: the input pass output, what the grade reads.
    scene: wgpu::Texture,
    /// Display-linear, premultiplied: the graded clip the compositor draws.
    out: wgpu::Texture,
    hdr: bool,
}

/// The fused grade pass and its glow pyramid passes.
struct GradePipes {
    grade: wgpu::RenderPipeline,
    prefilter: wgpu::RenderPipeline,
    down: wgpu::RenderPipeline,
    up: wgpu::RenderPipeline,
    grain: wgpu::RenderPipeline,
}

/// GPU timestamps around the clip grade (A-COL-05, preview stats).
struct GradeTimer {
    queries: wgpu::QuerySet,
    resolve: wgpu::Buffer,
    read: wgpu::Buffer,
    pending: bool,
}

/// Glow pyramid levels 1/2 .. 1/32 of a grade target size (as bit shifts).
const GLOW_LEVELS: std::ops::RangeInclusive<u32> = 1..=5;

/// Grain cells, one texel each (noise in 8 bits is plenty under the grain amplitude).
const GRAIN_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// A neutral resolved grade (identity look, no film).
pub fn neutral_grade() -> ResolvedGrade {
    ResolvedGrade {
        fix: Fix::default(),
        look: LookParams::default(),
        film: Film::default(),
        skin_protect: 0.7,
        wheels: Default::default(),
        curves: Default::default(),
        lut: None,
    }
}

/// One renderer per output (preview or an export job). Holds the clip slots (one per video
/// layer; the single-clip calls use slot 0), the canvas and cached title masks.
pub struct Renderer {
    gpu: Gpu,
    clip_pipe: wgpu::RenderPipeline,
    /// The input pass with a neutral grade fused in: writes the scene and the out texture.
    clip_neutral_pipe: wgpu::RenderPipeline,
    /// The input pass with a glow-free grade fused in (grade bindings in group 1).
    clip_graded_pipe: wgpu::RenderPipeline,
    grade_pipes: GradePipes,
    trans_pipe: wgpu::RenderPipeline,
    /// Canvas-size scratch pairs (outgoing, incoming), one pair per transition in a frame.
    trans_tex: Vec<wgpu::Texture>,
    bypass: BeforeAfter,
    /// Preview-only skin-protect overlay ("show protected area"); never set by export.
    skin_view: bool,
    /// Glow pyramids and grain cell textures, by size and format.
    targets: Vec<((u32, u32), wgpu::TextureFormat, Vec<wgpu::Texture>)>,
    timer: Option<GradeTimer>,
    /// Baked curve textures by [`curves::key`], most recent last (clip slots + look thumbnails).
    curve_cache: Vec<(u64, wgpu::Texture)>,
    /// Uploaded LUTs (cube, info) by id, most recent last (D28).
    lut_cache: Vec<(LutId, wgpu::Texture, wgpu::Texture)>,
    /// Bound in place of a LUT when there is none (`Rgba32Float`, 3D and 2D; never read).
    dummy_lut: (wgpu::Texture, wgpu::Texture),
    quad_pipe: wgpu::RenderPipeline,
    out_pipes: Vec<(wgpu::TextureFormat, wgpu::RenderPipeline)>,
    nv12_pipe: wgpu::ComputePipeline,
    quad_module: wgpu::ShaderModule,
    linear: wgpu::Sampler,
    dummy: wgpu::Texture,
    slots: Vec<Slot>,
    canvas: Option<wgpu::Texture>,
    nv12_buf: Option<wgpu::Buffer>,
    titles: TitleCache,
    pub fit: Fit,
}

impl Renderer {
    pub fn new(gpu: &Gpu, fonts: Fonts) -> Self {
        let device = &gpu.device;
        let clip_mod = shader(device, "clip");
        let clip_grade_mod = module(device, "clipgrade", &clip_grade_body());
        let grade_mod = shader(device, "grade");
        let quad_module = shader(device, "quad");
        let nv_mod = shader(device, "nv12");
        let trans_mod = shader(device, "transition");
        let target = |format, blend| {
            [Some(wgpu::ColorTargetState {
                format,
                blend,
                write_mask: wgpu::ColorWrites::ALL,
            })]
        };
        let render = |m: &wgpu::ShaderModule, vs: &str, fs: &str, targets: &[Option<_>]| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(fs),
                layout: None,
                vertex: wgpu::VertexState {
                    module: m,
                    entry_point: Some(vs),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: m,
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets,
                }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        let clip_pipe = render(
            &clip_mod,
            "vs_full",
            "fs_clip",
            &target(CANVAS_FORMAT, None),
        );
        let [one] = target(CANVAS_FORMAT, None);
        let clip_neutral_pipe = render(
            &clip_mod,
            "vs_full",
            "fs_clip_neutral",
            &[one.clone(), one.clone()],
        );
        let clip_graded_pipe = render(
            &clip_grade_mod,
            "vs_full",
            "fs_clip_graded",
            &[one.clone(), one],
        );
        let glow_blend = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::Constant,
            dst_factor: wgpu::BlendFactor::OneMinusConstant,
            operation: wgpu::BlendOperation::Add,
        };
        let grade_pipes = GradePipes {
            grade: render(
                &grade_mod,
                "vs_full",
                "fs_grade",
                &target(CANVAS_FORMAT, None),
            ),
            prefilter: render(
                &grade_mod,
                "vs_full",
                "fs_prefilter",
                &target(CANVAS_FORMAT, None),
            ),
            down: render(
                &grade_mod,
                "vs_full",
                "fs_down",
                &target(CANVAS_FORMAT, None),
            ),
            up: render(
                &grade_mod,
                "vs_full",
                "fs_up",
                &target(
                    CANVAS_FORMAT,
                    Some(wgpu::BlendState {
                        color: glow_blend,
                        alpha: glow_blend,
                    }),
                ),
            ),
            grain: render(
                &grade_mod,
                "vs_full",
                "fs_grain",
                &target(GRAIN_FORMAT, None),
            ),
        };
        let trans_pipe = render(
            &trans_mod,
            "vs_full",
            "fs_transition",
            &target(
                CANVAS_FORMAT,
                Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
            ),
        );
        let quad_pipe = render(
            &quad_module,
            "vs_quad",
            "fs_quad",
            &target(
                CANVAS_FORMAT,
                Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
            ),
        );
        let nv12_pipe = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("nv12"),
            layout: None,
            module: &nv_mod,
            entry_point: Some("cs_nv12"),
            compilation_options: Default::default(),
            cache: None,
        });
        let linear = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("linear"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let dummy = texture(
            device,
            "dummy",
            (1, 1),
            wgpu::TextureFormat::Rgba8Unorm,
            wgpu::TextureUsages::TEXTURE_BINDING,
        );
        let dummy_lut = (
            lut_cube(device, 1),
            texture(
                device,
                "dummy-lut-info",
                (1, 1),
                wgpu::TextureFormat::Rgba32Float,
                wgpu::TextureUsages::TEXTURE_BINDING,
            ),
        );
        Renderer {
            gpu: gpu.clone(),
            clip_pipe,
            clip_neutral_pipe,
            clip_graded_pipe,
            grade_pipes,
            trans_pipe,
            trans_tex: Vec::new(),
            bypass: BeforeAfter::Off,
            skin_view: false,
            targets: Vec::new(),
            timer: None,
            curve_cache: Vec::new(),
            lut_cache: Vec::new(),
            dummy_lut,
            quad_pipe,
            out_pipes: Vec::new(),
            nv12_pipe,
            quad_module,
            linear,
            dummy,
            slots: Vec::new(),
            canvas: None,
            nv12_buf: None,
            titles: TitleCache::new(fonts),
            fit: Fit::Contain,
        }
    }

    /// Turns on GPU timestamps around the clip grade, read with
    /// [`grade_gpu_ms`](Self::grade_gpu_ms). Off by default (timing every frame costs the hot
    /// path); false when the device has no timestamp queries.
    pub fn time_grades(&mut self) -> bool {
        let device = &self.gpu.device;
        if self.timer.is_none() {
            self.timer = device
                .features()
                .contains(wgpu::Features::TIMESTAMP_QUERY)
                .then(|| {
                    let buf = |label, usage| {
                        device.create_buffer(&wgpu::BufferDescriptor {
                            label: Some(label),
                            size: 16,
                            usage,
                            mapped_at_creation: false,
                        })
                    };
                    GradeTimer {
                        queries: device.create_query_set(&wgpu::QuerySetDescriptor {
                            label: Some("grade-time"),
                            ty: wgpu::QueryType::Timestamp,
                            count: 2,
                        }),
                        resolve: buf(
                            "grade-time",
                            wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
                        ),
                        read: buf(
                            "grade-time-read",
                            wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                        ),
                        pending: false,
                    }
                });
        }
        self.timer.is_some()
    }

    /// The composed canvas (display-linear f16), e.g. the input of [`Scopes::update`].
    pub fn canvas_view(&self) -> Option<wgpu::TextureView> {
        self.canvas.as_ref().map(Self::view)
    }

    pub fn gpu(&self) -> &Gpu {
        &self.gpu
    }

    fn view(t: &wgpu::Texture) -> wgpu::TextureView {
        t.create_view(&Default::default())
    }

    /// Upload a decoded frame into slot 0 and run the per-clip stage (single-clip callers).
    pub fn upload(&mut self, f: &SourceFrame) -> Result<()> {
        self.upload_to(0, f)
    }

    fn slot_mut(&mut self, i: usize) -> &mut Slot {
        if self.slots.len() <= i {
            self.slots.resize_with(i + 1, Slot::default);
        }
        &mut self.slots[i]
    }

    /// Upload a decoded frame into clip slot `slot` and run its per-clip stage (input transform
    /// and grade). Replaces that slot's frame.
    pub fn upload_to(&mut self, slot: usize, f: &SourceFrame) -> Result<()> {
        let (w, h) = (f.width, f.height);
        if w == 0 || h == 0 {
            return Err(RenderError("empty frame".into()));
        }
        let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
        let (kind, fa, fb, code_scale, cpu) = match f.pixels {
            Pixels::Nv12 { data, stride } => (
                0u8,
                wgpu::TextureFormat::R8Unorm,
                wgpu::TextureFormat::Rg8Unorm,
                255.0,
                Some((data, stride)),
            ),
            Pixels::P010 { data, stride } => {
                if !self
                    .gpu
                    .device
                    .features()
                    .contains(wgpu::Features::TEXTURE_FORMAT_16BIT_NORM)
                {
                    return Err(RenderError(
                        "this GPU can't sample 10-bit video textures".into(),
                    ));
                }
                (
                    1,
                    wgpu::TextureFormat::R16Unorm,
                    wgpu::TextureFormat::Rg16Unorm,
                    65535.0 / 256.0,
                    Some((data, stride)),
                )
            }
            Pixels::Rgba8 { data, stride } => (
                2,
                wgpu::TextureFormat::Rgba8Unorm,
                wgpu::TextureFormat::Rgba8Unorm,
                255.0,
                Some((data, stride)),
            ),
            Pixels::RgbaF16 { data, stride, .. } => (
                4,
                wgpu::TextureFormat::Rgba16Float,
                wgpu::TextureFormat::Rgba8Unorm,
                255.0,
                Some((data, stride)),
            ),
            #[cfg(windows)]
            Pixels::Gpu(_) => (
                3,
                wgpu::TextureFormat::R8Unorm,
                wgpu::TextureFormat::Rg8Unorm,
                255.0,
                None,
            ),
        };
        let bpp = fa.block_copy_size(None).unwrap_or(1) as usize;
        // RGBA kinds: one plane, no chroma texture.
        let rgba = matches!(kind, 2 | 4);
        let rows = if rgba { h as usize } else { (h + ch) as usize };
        if let Some((data, stride)) = cpu
            && (stride < w as usize * bpp || data.len() < stride * (rows - 1) + w as usize * bpp)
        {
            return Err(RenderError("frame buffer is smaller than its size".into()));
        }
        // LUTs that aren't registered (missing from the store) render without.
        let input = self.lut_views(f.color.input_lut);
        let creative_id = creative_lut_id(&self.slot_mut(slot).grade);
        let creative = self.lut_views(creative_id);
        let device = &self.gpu.device;
        let s = &mut self.slots[slot];
        if !s
            .clip
            .as_ref()
            .is_some_and(|c| c.size == (w, h) && c.kind == kind)
        {
            let usage = wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST;
            // GPU frames bring their own planes.
            let a_size = if kind == 3 { (1, 1) } else { (w, h) };
            let b_size = if rgba || kind == 3 { (1, 1) } else { (cw, ch) };
            s.clip = Some(Clip {
                size: (w, h),
                kind,
                a: texture(device, "clip-a", a_size, fa, usage),
                b: texture(device, "clip-b", b_size, fb, usage),
                scene: texture(
                    device,
                    "clip-scene",
                    (w, h),
                    CANVAS_FORMAT,
                    wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING
                        | wgpu::TextureUsages::COPY_SRC,
                ),
                hdr: false,
                out: texture(
                    device,
                    "clip-out",
                    (w, h),
                    CANVAS_FORMAT,
                    wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                ),
            });
        }
        let clip = s.clip.as_mut().expect("clip set above");
        let linear = matches!(f.pixels, Pixels::RgbaF16 { linear: true, .. });
        // An input LUT's output is SDR display, whatever the source was.
        clip.hdr = input.is_none() && (linear || (f.color.transfer != Transfer::Sdr && !rgba));
        s.orient = f.orient;
        let s = &self.slots[slot];
        let clip = s.clip.as_ref().expect("clip set above");
        if let Some((data, stride)) = cpu {
            let write = |t: &wgpu::Texture, offset: usize, size: (u32, u32)| {
                self.gpu.queue.write_texture(
                    wgpu::TexelCopyTextureInfo {
                        texture: t,
                        mip_level: 0,
                        origin: wgpu::Origin3d::ZERO,
                        aspect: wgpu::TextureAspect::All,
                    },
                    &data[offset..],
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(stride as u32),
                        rows_per_image: None,
                    },
                    wgpu::Extent3d {
                        width: size.0,
                        height: size.1,
                        depth_or_array_layers: 1,
                    },
                );
            };
            write(&clip.a, 0, (w, h));
            if !rgba {
                write(&clip.b, stride * h as usize, (cw, ch));
            }
        }
        let (kr, kb) = f.color.matrix.kr_kb();
        let mut u = floats(&[kr, kb, code_scale, f.color.full_range as u32 as f32]);
        let transfer = match f.color.transfer {
            _ if input.is_some() => 0,
            _ if linear => 4,
            _ if rgba => 0,
            Transfer::Sdr => 0,
            Transfer::Hlg => 1,
            Transfer::Pq => 2,
            Transfer::AppleLog => 3,
        };
        u.extend(words(&[rgba as u32, transfer, input.is_some() as u32, 0]));
        let ubuf = uniform(device, &u);
        let (a_view, b_view) = match f.pixels {
            #[cfg(windows)]
            Pixels::Gpu(img) => img.views(),
            _ if rgba => (Self::view(&clip.a), Self::view(&self.dummy)),
            _ => (Self::view(&clip.a), Self::view(&clip.b)),
        };
        // Grades without halation/bloom (the glow pyramid needs the whole scene first) are fused
        // into the input pass, the neutral one without a grade uniform; timing wants the real pass.
        let (gbytes, gflags) = grade::uniform(
            &s.grade,
            &grade::Target {
                lut: creative.is_some(),
                ..Self::grade_target(s, clip, self.bypass, self.skin_view)
            },
        );
        let (in_cube, in_info) = self.lut_or_dummy(input);
        let (g_cube, g_info) = self.lut_or_dummy(creative);
        let fused = self.timer.is_none() && gflags & grade::F_GLOW == 0;
        let neutral = fused && gflags == 0;
        let views = [Self::view(&clip.scene), Self::view(&clip.out)];
        let (size, g) = (clip.size, s.grade.clone());
        let device = self.gpu.device.clone();
        let mut enc = device.create_command_encoder(&Default::default());
        let graded = (fused && !neutral).then(|| {
            let gbuf = uniform(&device, &gbytes);
            let grain = if gflags & grade::F_GRAIN != 0 {
                self.encode_grain(&mut enc, &g, &gbuf, size, None)
            } else {
                Self::view(&self.dummy)
            };
            (gbuf, grain, self.curve_view(&g))
        });
        let pipe = if neutral {
            &self.clip_neutral_pipe
        } else if fused {
            &self.clip_graded_pipe
        } else {
            &self.clip_pipe
        };
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("clip"),
            layout: &pipe.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&a_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&b_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.linear),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: ubuf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(&in_cube),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::TextureView(&in_info),
                },
            ],
        });
        let gbind = graded.as_ref().map(|(gbuf, grain, curves)| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("clip-grade"),
                layout: &pipe.get_bind_group_layout(1),
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&self.linear),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: gbuf.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: wgpu::BindingResource::TextureView(grain),
                    },
                    wgpu::BindGroupEntry {
                        binding: 5,
                        resource: wgpu::BindingResource::TextureView(curves),
                    },
                    wgpu::BindGroupEntry {
                        binding: 6,
                        resource: wgpu::BindingResource::TextureView(&g_cube),
                    },
                    wgpu::BindGroupEntry {
                        binding: 7,
                        resource: wgpu::BindingResource::TextureView(&g_info),
                    },
                ],
            })
        });
        {
            let attach = |v| {
                Some(wgpu::RenderPassColorAttachment {
                    view: v,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })
            };
            let n = if fused { 2 } else { 1 };
            let color: Vec<_> = views[..n].iter().map(attach).collect();
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &color,
                ..Default::default()
            });
            pass.set_pipeline(pipe);
            pass.set_bind_group(0, &bind, &[]);
            if let Some(gb) = &gbind {
                pass.set_bind_group(1, gb, &[]);
            }
            pass.draw(0..3, 0..1);
        }
        if fused {
            self.slots[slot].regrade = false;
        } else {
            // Input pass alone: the decode slot goes back to D3D11 as soon as it is read, not
            // after the grade.
            #[cfg(windows)]
            if let Pixels::Gpu(img) = f.pixels {
                img.submit(enc.finish())?;
                enc = device.create_command_encoder(&Default::default());
            }
            self.encode_clip_grade(slot, &mut enc);
        }
        match f.pixels {
            #[cfg(windows)]
            Pixels::Gpu(img) if fused => img.submit(enc.finish())?,
            _ => {
                self.gpu.queue.submit([enc.finish()]);
            }
        }
        self.slots[slot].show = true;
        Ok(())
    }

    /// The grade of slot 0 (single-clip callers); see [`set_slot_grade`](Self::set_slot_grade).
    pub fn set_grade(&mut self, grade: &ResolvedGrade, frame_index: u64) {
        self.set_slot_grade(0, grade, frame_index);
    }

    /// The grade slot `slot`'s next frames are drawn with (D24) and the frame index that seeds
    /// the grain (deterministic exports). Takes effect on the next
    /// [`upload_to`](Self::upload_to), or on the next compose for the frame already in the slot
    /// (no new upload needed).
    pub fn set_slot_grade(&mut self, slot: usize, grade: &ResolvedGrade, frame_index: u64) {
        let s = self.slot_mut(slot);
        // The frame index only seeds the grain: without grain a new index is no regrade.
        if *grade != s.grade || (frame_index != s.frame && grade.film.grain > 0.0) {
            s.grade = grade.clone();
            s.regrade = true;
        }
        s.frame = frame_index;
    }

    /// Crop, straighten and pan/zoom of slot `slot` (D27) with its progress, from core
    /// [`editelier_core::Project::framing_at`]; `None` shows the whole picture. Compositor-only:
    /// no regrade or upload.
    pub fn set_slot_framing(&mut self, slot: usize, framing: Option<(Framing, f64)>) {
        self.slot_mut(slot).framing = framing;
    }

    /// Before/after view (hold `\` = [`BeforeAfter::Full`], the split line = `SplitAt`).
    pub fn set_bypass(&mut self, bypass: BeforeAfter) {
        if bypass != self.bypass {
            self.bypass = bypass;
            self.slots.iter_mut().for_each(|s| s.regrade = true);
        }
    }

    /// Zebra over the pixels skin protect would attenuate (preview only: exports and
    /// thumbnails never draw it).
    pub fn set_skin_view(&mut self, on: bool) {
        if on != self.skin_view {
            self.skin_view = on;
            self.slots.iter_mut().for_each(|s| s.regrade = true);
        }
    }

    fn grade_target(s: &Slot, clip: &Clip, split: BeforeAfter, skin_view: bool) -> grade::Target {
        let (w, h) = s.orient.size(clip.size);
        grade::Target {
            frame: s.frame,
            hdr: clip.hdr,
            orient_inv: s.orient.inverse_code(),
            aspect: w as f32 / h as f32,
            split,
            skin_view,
            lut: false,
        }
    }

    /// Records the grade of slot `i`'s scene texture into its out texture.
    fn encode_clip_grade(&mut self, i: usize, enc: &mut wgpu::CommandEncoder) {
        let s = &self.slots[i];
        let Some(clip) = &s.clip else { return };
        let t = Self::grade_target(s, clip, self.bypass, self.skin_view);
        let (scene, out) = (Self::view(&clip.scene), clip.out.clone());
        let g = s.grade.clone();
        let timer = self.timer.as_ref().map(|t| t.queries.clone());
        self.encode_grade(enc, &g, &t, &scene, &out, timer.as_ref());
        if let Some(t) = &mut self.timer {
            enc.resolve_query_set(&t.queries, 0..2, &t.resolve, 0);
            enc.copy_buffer_to_buffer(&t.resolve, 0, &t.read, 0, 16);
            t.pending = true;
        }
        self.slots[i].regrade = false;
    }

    /// Slot 0's clip frame (thumbnails, auto fix, scopes).
    fn first(&self) -> Option<(&Slot, &Clip)> {
        let s = self.slots.first()?;
        Some((s, s.clip.as_ref()?))
    }

    /// GPU time of the last clip grade (glow pyramid + fused pass) in ms, when the device has
    /// timestamp queries. Waits for that work to finish.
    pub fn grade_gpu_ms(&mut self) -> Option<f64> {
        let t = self.timer.as_mut().filter(|t| t.pending)?;
        t.pending = false;
        let read = t.read.clone();
        let b = self.map(&read).ok()?;
        let tick = |i: usize| u64::from_le_bytes(b[i * 8..i * 8 + 8].try_into().unwrap());
        let ns =
            tick(1).saturating_sub(tick(0)) as f64 * self.gpu.queue.get_timestamp_period() as f64;
        Some(ns / 1e6)
    }

    /// Cached render targets: `levels` as bit shifts of `size`.
    fn targets(
        &mut self,
        size: (u32, u32),
        levels: std::ops::RangeInclusive<u32>,
        format: wgpu::TextureFormat,
    ) -> Vec<wgpu::Texture> {
        if let Some((.., t)) = self
            .targets
            .iter()
            .find(|(s, f, _)| *s == size && *f == format)
        {
            return t.clone();
        }
        let t: Vec<_> = levels
            .map(|i| {
                texture(
                    &self.gpu.device,
                    "film",
                    (size.0 >> i, size.1 >> i),
                    format,
                    wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                )
            })
            .collect();
        // The clip's pyramid and grain plus a few for thumbnails (grain size varies per look).
        if self.targets.len() >= 6 {
            self.targets.remove(0);
        }
        self.targets.push((size, format, t.clone()));
        t
    }

    fn bind(&self, pipe: &wgpu::RenderPipeline, res: &[wgpu::BindingResource]) -> wgpu::BindGroup {
        let entries: Vec<_> = res
            .iter()
            .enumerate()
            .map(|(i, r)| wgpu::BindGroupEntry {
                binding: i as u32,
                resource: r.clone(),
            })
            .collect();
        self.gpu
            .device
            .create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &pipe.get_bind_group_layout(0),
                entries: &entries,
            })
    }

    /// Records the fused grade of `src` (scene-linear) into `dst`, after the glow
    /// pyramid when halation or bloom is on (skipped entirely otherwise).
    fn encode_grade(
        &mut self,
        enc: &mut wgpu::CommandEncoder,
        g: &ResolvedGrade,
        t: &grade::Target,
        src: &wgpu::TextureView,
        dst: &wgpu::Texture,
        timer: Option<&wgpu::QuerySet>,
    ) {
        let stamp = |begin: bool, end: bool| {
            timer
                .filter(|_| begin || end)
                .map(|q| wgpu::RenderPassTimestampWrites {
                    query_set: q,
                    beginning_of_pass_write_index: begin.then_some(0),
                    end_of_pass_write_index: end.then_some(1),
                })
        };
        let size = (dst.width(), dst.height());
        let dst = &Self::view(dst);
        let lut = self.lut_views(creative_lut_id(g));
        let t = &grade::Target {
            lut: lut.is_some(),
            ..*t
        };
        let (lut_cube, lut_info) = self.lut_or_dummy(lut);
        let (bytes, flags) = grade::uniform(g, t);
        let ubuf = uniform(&self.gpu.device, &bytes);
        let levels =
            (flags & grade::F_GLOW != 0).then(|| self.targets(size, GLOW_LEVELS, CANVAS_FORMAT));
        let mut glow = Self::view(&self.dummy);
        let mut grain = glow.clone();
        let mut first = true;
        if flags & grade::F_GRAIN != 0 {
            grain = self.encode_grain(enc, g, &ubuf, size, stamp(true, false));
            first = false;
        }
        let curves = self.curve_view(g);
        let samp = wgpu::BindingResource::Sampler(&self.linear);
        if let Some(levels) = levels {
            let views: Vec<_> = levels.iter().map(Self::view).collect();
            let p = &self.grade_pipes;
            let run = |enc: &mut wgpu::CommandEncoder,
                       pipe: &wgpu::RenderPipeline,
                       bind: &wgpu::BindGroup,
                       dst: &wgpu::TextureView,
                       blend: Option<f64>,
                       ts| {
                let mut pass = begin_timed(enc, dst, None, ts);
                pass.set_pipeline(pipe);
                if let Some(b) = blend {
                    pass.set_blend_constant(wgpu::Color {
                        r: b,
                        g: b,
                        b,
                        a: b,
                    });
                }
                pass.set_bind_group(0, bind, &[]);
                pass.draw(0..3, 0..1);
            };
            let pre = self.bind(
                &p.prefilter,
                &[
                    wgpu::BindingResource::TextureView(src),
                    samp.clone(),
                    ubuf.as_entire_binding(),
                ],
            );
            run(
                enc,
                &p.prefilter,
                &pre,
                &views[0],
                None,
                stamp(first, false),
            );
            first = false;
            for i in 1..views.len() {
                let b = self.bind(
                    &p.down,
                    &[
                        wgpu::BindingResource::TextureView(&views[i - 1]),
                        samp.clone(),
                    ],
                );
                run(enc, &p.down, &b, &views[i], None, None);
            }
            let spread = grade::glow_spread(g) as f64;
            for i in (0..views.len() - 1).rev() {
                let b = self.bind(
                    &p.up,
                    &[
                        wgpu::BindingResource::TextureView(&views[i + 1]),
                        samp.clone(),
                    ],
                );
                run(enc, &p.up, &b, &views[i], Some(spread), None);
            }
            glow = views[0].clone();
        }
        let bind = self.bind(
            &self.grade_pipes.grade,
            &[
                wgpu::BindingResource::TextureView(src),
                samp,
                ubuf.as_entire_binding(),
                wgpu::BindingResource::TextureView(&glow),
                wgpu::BindingResource::TextureView(&grain),
                wgpu::BindingResource::TextureView(&curves),
                wgpu::BindingResource::TextureView(&lut_cube),
                wgpu::BindingResource::TextureView(&lut_info),
            ],
        );
        let ts = stamp(first, true);
        let mut pass = begin_timed(enc, dst, None, ts);
        pass.set_pipeline(&self.grade_pipes.grade);
        pass.set_bind_group(0, &bind, &[]);
        pass.draw(0..3, 0..1);
    }

    /// The baked curves of `g` (D28), uploaded once per distinct curve set and cached; the dummy
    /// texture when `g` has none (the shader then never reads it).
    fn curve_view(&mut self, g: &ResolvedGrade) -> wgpu::TextureView {
        if curves::active(g) == (false, false) {
            return Self::view(&self.dummy);
        }
        let key = curves::key(g);
        if let Some((_, t)) = self.curve_cache.iter().find(|(k, _)| *k == key) {
            return Self::view(t);
        }
        let size = (curves::WIDTH, curves::ROWS);
        let t = texture(
            &self.gpu.device,
            "curves",
            size,
            wgpu::TextureFormat::Rgba16Float,
            wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        );
        self.gpu.queue.write_texture(
            t.as_image_copy(),
            &curves::bake(g),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(size.0 * 8),
                rows_per_image: None,
            },
            wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
        );
        // Four clip slots plus the twelve look thumbnails.
        if self.curve_cache.len() >= 16 {
            self.curve_cache.remove(0);
        }
        self.curve_cache.push((key, t.clone()));
        Self::view(&t)
    }

    /// The cube and info views of registered LUT `id`, uploaded once per renderer and cached;
    /// `None` without an id or when it isn't registered (removed or missing from the store).
    fn lut_views(&mut self, id: Option<LutId>) -> Option<(wgpu::TextureView, wgpu::TextureView)> {
        let id = id?;
        let Some(lut) = registered_lut(id) else {
            self.lut_cache.retain(|(k, ..)| *k != id);
            return None;
        };
        if let Some((_, c, i)) = self.lut_cache.iter().find(|(k, ..)| *k == id) {
            return Some((Self::view(c), Self::view(i)));
        }
        let t = lut::texels(&lut);
        let (device, queue) = (&self.gpu.device, &self.gpu.queue);
        let cube = lut_cube(device, t.n);
        queue.write_texture(
            cube.as_image_copy(),
            &floats(&t.cube),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(t.n * 16),
                rows_per_image: Some(t.n),
            },
            cube.size(),
        );
        let info = texture(
            device,
            "lut-info",
            (lut::INFO_W, t.info_rows),
            wgpu::TextureFormat::Rgba32Float,
            wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        );
        queue.write_texture(
            info.as_image_copy(),
            &floats(&t.info),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(lut::INFO_W * 16),
                rows_per_image: None,
            },
            info.size(),
        );
        // Input + creative LUTs of a few clips; a 129³ cube is 34 MB.
        if self.lut_cache.len() >= 4 {
            self.lut_cache.remove(0);
        }
        self.lut_cache.push((id, cube.clone(), info.clone()));
        Some((Self::view(&cube), Self::view(&info)))
    }

    /// `lut`'s views, or the dummies the shaders never read without one.
    fn lut_or_dummy(
        &self,
        lut: Option<(wgpu::TextureView, wgpu::TextureView)>,
    ) -> (wgpu::TextureView, wgpu::TextureView) {
        lut.unwrap_or_else(|| (Self::view(&self.dummy_lut.0), Self::view(&self.dummy_lut.1)))
    }

    /// lut.wgsl's `lut_apply` of registered LUT `id` on each of `inputs`, nothing else
    /// (A-COL-06 GPU tests against the CPU reference).
    #[doc(hidden)]
    pub fn lut_probe(&mut self, id: LutId, inputs: &[[f32; 3]]) -> Result<Vec<[f32; 3]>> {
        let (cube, info) = self
            .lut_views(Some(id))
            .ok_or_else(|| RenderError("that LUT isn't registered".into()))?;
        const W: u32 = 256;
        let h = inputs.len().max(1).div_ceil(W as usize) as u32;
        let mut px = vec![0.0f32; (W * h * 4) as usize];
        for (o, v) in px.as_chunks_mut::<4>().0.iter_mut().zip(inputs) {
            o[..3].copy_from_slice(v);
        }
        let device = self.gpu.device.clone();
        let f32x4 = wgpu::TextureFormat::Rgba32Float;
        let input = texture(
            &device,
            "lut-probe-in",
            (W, h),
            f32x4,
            wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        );
        self.gpu.queue.write_texture(
            input.as_image_copy(),
            &floats(&px),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(W * 16),
                rows_per_image: None,
            },
            input.size(),
        );
        let out = texture(
            &device,
            "lut-probe-out",
            (W, h),
            f32x4,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        );
        let m = shader(&device, "lutprobe");
        let pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("lut-probe"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &m,
                entry_point: Some("vs_full"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &m,
                entry_point: Some("fs_lut_probe"),
                compilation_options: Default::default(),
                targets: &[Some(f32x4.into())],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        let in_view = Self::view(&input);
        let bind = self.bind(
            &pipe,
            &[
                wgpu::BindingResource::TextureView(&in_view),
                wgpu::BindingResource::TextureView(&cube),
                wgpu::BindingResource::TextureView(&info),
            ],
        );
        let buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("lut-probe"),
            size: (W * 16 * h) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = device.create_command_encoder(&Default::default());
        {
            let mut pass = begin(&mut enc, &Self::view(&out), None);
            pass.set_pipeline(&pipe);
            pass.set_bind_group(0, &bind, &[]);
            pass.draw(0..3, 0..1);
        }
        enc.copy_texture_to_buffer(
            out.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buf,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(W * 16),
                    rows_per_image: None,
                },
            },
            out.size(),
        );
        self.gpu.queue.submit([enc.finish()]);
        let bytes = self.map(&buf)?;
        let f = |b: &[u8]| f32::from_le_bytes([b[0], b[1], b[2], b[3]]);
        Ok(bytes
            .as_chunks::<16>()
            .0
            .iter()
            .take(inputs.len())
            .map(|p| [f(&p[0..4]), f(&p[4..8]), f(&p[8..12])])
            .collect())
    }

    /// Hashes the grain cells of `g` for a `size` target into a cached texture, one texel per
    /// cell (+1 for the far neighbour), once per frame.
    fn encode_grain(
        &mut self,
        enc: &mut wgpu::CommandEncoder,
        g: &ResolvedGrade,
        ubuf: &wgpu::Buffer,
        size: (u32, u32),
        ts: Option<wgpu::RenderPassTimestampWrites<'_>>,
    ) -> wgpu::TextureView {
        let cells = |n: u32| (n as f32 / g.film.grain_size) as u32 + 2;
        let t = self.targets((cells(size.0), cells(size.1)), 0..=0, GRAIN_FORMAT);
        let grain = Self::view(&t[0]);
        let bind = self
            .gpu
            .device
            .create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &self.grade_pipes.grain.get_bind_group_layout(0),
                entries: &[wgpu::BindGroupEntry {
                    binding: 2,
                    resource: ubuf.as_entire_binding(),
                }],
            });
        let mut pass = begin_timed(enc, &grain, None, ts);
        pass.set_pipeline(&self.grade_pipes.grain);
        pass.set_bind_group(0, &bind, &[]);
        pass.draw(0..3, 0..1);
        drop(pass);
        grain
    }

    /// Look thumbnails (D24 strip, e.g. 192x108): the current clip frame graded with each of
    /// `grades`, upright and fitted into `size` (black bars), as tightly packed RGBA8 Rec.709 code
    /// values. One submission and one readback for all; grain uses the current frame index.
    pub fn render_thumbnails(
        &mut self,
        grades: &[ResolvedGrade],
        size: (u32, u32),
    ) -> Result<Vec<Vec<u8>>> {
        let (slot, clip) = self
            .first()
            .ok_or_else(|| RenderError("no clip frame to thumbnail".into()))?;
        let orient = slot.orient;
        let (w, h) = (size.0.max(1), size.1.max(1));
        let shown = orient.size(clip.size);
        let s = (w as f32 / shown.0 as f32).min(h as f32 / shown.1 as f32);
        let small = |v: u32| ((v as f32 * s).round() as u32).max(1);
        let gsize = (small(clip.size.0), small(clip.size.1));
        let t = Self::grade_target(slot, clip, BeforeAfter::Off, false);
        let scene = Self::view(&clip.scene);
        let device = self.gpu.device.clone();
        let graded = texture(
            &device,
            "thumb-grade",
            gsize,
            CANVAS_FORMAT,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        );
        let graded_view = Self::view(&graded);
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let out = texture(
            &device,
            "thumb",
            (w, h),
            format,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        );
        let out_view = Self::view(&out);
        let row = (w * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let one = row as u64 * h as u64;
        let buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("thumbs"),
            size: one * grades.len().max(1) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let pipe = self.out_pipe(format);
        let rect = fit_rect(orient.size(gsize), (w, h), Fit::Contain);
        let bind = self.quad_bind(&pipe, &graded_view, &orient::clip_quad(rect, orient));
        let mut enc = device.create_command_encoder(&Default::default());
        for (i, g) in grades.iter().enumerate() {
            self.encode_grade(&mut enc, g, &t, &scene, &graded, None);
            {
                let mut pass = begin(&mut enc, &out_view, Some(wgpu::Color::BLACK));
                pass.set_pipeline(&pipe);
                pass.set_bind_group(0, &bind, &[]);
                pass.draw(0..6, 0..1);
            }
            enc.copy_texture_to_buffer(
                out.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &buf,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: one * i as u64,
                        bytes_per_row: Some(row),
                        rows_per_image: None,
                    },
                },
                out.size(),
            );
        }
        self.gpu.queue.submit([enc.finish()]);
        let bytes = self.map(&buf)?;
        Ok(bytes
            .chunks(one as usize)
            .take(grades.len())
            .map(|t| {
                t.chunks(row as usize)
                    .flat_map(|r| &r[..w as usize * 4])
                    .copied()
                    .collect()
            })
            .collect())
    }

    /// Auto Fix (R06 §4.2) of the current clip frame: its scene-linear picture box-downsampled to
    /// 256x144 on the GPU, read back and run through [`auto_fix`].
    pub fn auto_fix(&mut self) -> Result<Fix> {
        let (_, clip) = self
            .first()
            .ok_or_else(|| RenderError("no clip frame to fix".into()))?;
        let small = texture(
            &self.gpu.device,
            "auto-fix",
            (256, 144),
            CANVAS_FORMAT,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        );
        let scene = Self::view(&clip.scene);
        let pipe = &self.grade_pipes.down;
        let bind = self.bind(
            pipe,
            &[
                wgpu::BindingResource::TextureView(&scene),
                wgpu::BindingResource::Sampler(&self.linear),
            ],
        );
        let mut enc = self.gpu.device.create_command_encoder(&Default::default());
        {
            let mut pass = begin(
                &mut enc,
                &Self::view(&small),
                Some(wgpu::Color::TRANSPARENT),
            );
            pass.set_pipeline(pipe);
            pass.set_bind_group(0, &bind, &[]);
            pass.draw(0..3, 0..1);
        }
        self.gpu.queue.submit([enc.finish()]);
        Ok(auto_fix(&self.read_f16(&small)?))
    }

    /// Show no clip in slot 0 (black canvas under the titles) until the next upload.
    pub fn clear_clip(&mut self) {
        self.clear_slot(0);
    }

    /// Slot `slot` draws nothing until its next [`upload_to`](Self::upload_to).
    pub fn clear_slot(&mut self, slot: usize) {
        if let Some(s) = self.slots.get_mut(slot) {
            s.show = false;
        }
    }

    /// Composite the canvas: black, slot 0's clip fitted, then `titles` (positions in canvas
    /// units, sizes in project pixels times `title_scale`).
    pub fn compose(&mut self, size: (u32, u32), titles: &[&TitleClip], title_scale: f32) {
        let mut layers = vec![Draw::Clip {
            slot: 0,
            xf: Xf::IDENTITY,
            opacity: 1.0,
        }];
        layers.extend(titles.iter().map(|title| Draw::Title {
            title,
            xf: Xf::IDENTITY,
            opacity: 1.0,
        }));
        self.compose_layers(size, &layers, title_scale);
    }

    /// The quad uniform of slot `slot`'s graded picture: fitted, placed, faded. `None` when the
    /// slot shows nothing.
    fn clip_quad(
        &self,
        slot: usize,
        size: (u32, u32),
        xf: Xf,
        opacity: f32,
    ) -> Option<(wgpu::TextureView, Vec<u8>)> {
        let s = self.slots.get(slot).filter(|s| s.show && opacity > 0.0)?;
        let c = s.clip.as_ref()?;
        let upright = s.orient.size(c.size);
        let win = s.framing.as_ref().map(|f| crop::window(f, upright));
        let rect = fit_rect(
            win.as_ref().map_or(upright, editelier_core::Window::pixels),
            size,
            self.fit,
        );
        let mut u = orient::clip_quad(rect, s.orient);
        if let Some(w) = &win {
            crop::write(&mut u, w, upright);
        }
        place(&mut u, rect, size, xf);
        fade(&mut u, opacity);
        Some((Self::view(&c.out), u))
    }

    /// Composite the canvas: black, then `layers` bottom to top in linear light (clips and
    /// transitions from their graded slots, titles ungraded; title sizes in project pixels times
    /// `title_scale`).
    pub fn compose_layers(&mut self, size: (u32, u32), layers: &[Draw], title_scale: f32) {
        let device = self.gpu.device.clone();
        let stale: Vec<usize> = (0..self.slots.len())
            .filter(|&i| self.slots[i].regrade && self.slots[i].clip.is_some())
            .collect();
        if !stale.is_empty() {
            let mut enc = device.create_command_encoder(&Default::default());
            for i in stale {
                self.encode_clip_grade(i, &mut enc);
            }
            self.gpu.queue.submit([enc.finish()]);
        }
        if !self.canvas.as_ref().is_some_and(|c| {
            let s = c.size();
            (s.width, s.height) == size
        }) {
            self.canvas = Some(texture(
                &device,
                "canvas",
                size,
                CANVAS_FORMAT,
                wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::COPY_SRC,
            ));
        }
        let transitions = layers
            .iter()
            .filter(|l| matches!(l, Draw::Transition { .. }))
            .count();
        if self.trans_tex.len() < transitions * 2
            || self
                .trans_tex
                .first()
                .is_some_and(|t| (t.width(), t.height()) != size)
        {
            self.trans_tex = (0..transitions * 2)
                .map(|_| {
                    texture(
                        &device,
                        "transition",
                        size,
                        CANVAS_FORMAT,
                        wgpu::TextureUsages::RENDER_ATTACHMENT
                            | wgpu::TextureUsages::TEXTURE_BINDING,
                    )
                })
                .collect();
        }
        // (is a transition, bind group) per canvas draw, bottom to top.
        let mut draws: Vec<(bool, wgpu::BindGroup)> = Vec::new();
        let mut enc = device.create_command_encoder(&Default::default());
        let mut scratch = self.trans_tex.chunks(2);
        for l in layers {
            match *l {
                Draw::Clip { slot, xf, opacity } => {
                    if let Some((view, u)) = self.clip_quad(slot, size, xf, opacity) {
                        draws.push((false, self.quad_bind(&self.quad_pipe, &view, &u)));
                    }
                }
                Draw::Transition {
                    a,
                    b,
                    kind,
                    progress,
                } => {
                    let pair = scratch.next().expect("scratch sized above");
                    let views: Vec<_> = pair.iter().map(Self::view).collect();
                    for (side, view) in [a, b].iter().zip(&views) {
                        let quad =
                            side.and_then(|(slot, xf, op)| self.clip_quad(slot, size, xf, op));
                        let bind = quad.map(|(v, u)| self.quad_bind(&self.quad_pipe, &v, &u));
                        let mut pass = begin(&mut enc, view, Some(wgpu::Color::TRANSPARENT));
                        if let Some(bind) = &bind {
                            pass.set_pipeline(&self.quad_pipe);
                            pass.set_bind_group(0, bind, &[]);
                            pass.draw(0..6, 0..1);
                        }
                    }
                    let mut u = words(&[transition_code(kind)]);
                    u.extend(floats(&[progress.clamp(0.0, 1.0), WIPE_SOFT, 0.0]));
                    let ubuf = uniform(&device, &u);
                    let bind = self.bind(
                        &self.trans_pipe,
                        &[
                            wgpu::BindingResource::TextureView(&views[0]),
                            wgpu::BindingResource::TextureView(&views[1]),
                            ubuf.as_entire_binding(),
                        ],
                    );
                    draws.push((true, bind));
                }
                Draw::Title { title, xf, opacity } => {
                    if let Some((tex, rect)) =
                        self.titles
                            .get(&device, &self.gpu.queue, title, size, title_scale)
                    {
                        let [r, g, b, a] = title.style.color.map(|c| c as f32 / 255.0);
                        let lin = |c: f32| c.powf(2.4) * a;
                        let mut u = quad_uniform(rect, [lin(r), lin(g), lin(b), a], 1);
                        place(&mut u, rect, size, xf);
                        fade(&mut u, opacity);
                        draws.push((false, self.quad_bind(&self.quad_pipe, &tex, &u)));
                    }
                }
            }
        }
        let canvas = Self::view(self.canvas.as_ref().expect("canvas set above"));
        {
            let mut pass = begin(&mut enc, &canvas, Some(wgpu::Color::BLACK));
            for (trans, b) in &draws {
                if *trans {
                    pass.set_pipeline(&self.trans_pipe);
                    pass.set_bind_group(0, b, &[]);
                    pass.draw(0..3, 0..1);
                } else {
                    pass.set_pipeline(&self.quad_pipe);
                    pass.set_bind_group(0, b, &[]);
                    pass.draw(0..6, 0..1);
                }
            }
        }
        self.gpu.queue.submit([enc.finish()]);
    }

    fn quad_bind(
        &self,
        pipe: &wgpu::RenderPipeline,
        view: &wgpu::TextureView,
        u: &[u8],
    ) -> wgpu::BindGroup {
        let ubuf = uniform(&self.gpu.device, u);
        self.gpu
            .device
            .create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("quad"),
                layout: &pipe.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&self.linear),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: ubuf.as_entire_binding(),
                    },
                ],
            })
    }

    fn out_pipe(&mut self, format: wgpu::TextureFormat) -> wgpu::RenderPipeline {
        if let Some((_, p)) = self.out_pipes.iter().find(|(f, _)| *f == format) {
            return p.clone();
        }
        let p = self
            .gpu
            .device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("out"),
                layout: None,
                vertex: wgpu::VertexState {
                    module: &self.quad_module,
                    entry_point: Some("vs_quad"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &self.quad_module,
                    entry_point: Some("fs_out"),
                    compilation_options: Default::default(),
                    targets: &[Some(format.into())],
                }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            });
        self.out_pipes.push((format, p.clone()));
        p
    }

    /// Record the output transform of the canvas into `target` (fitted, black bars) on `enc`.
    pub fn encode_output(
        &mut self,
        enc: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        format: wgpu::TextureFormat,
        size: (u32, u32),
    ) {
        let Some(canvas) = &self.canvas else {
            drop(begin(enc, target, Some(wgpu::Color::BLACK)));
            return;
        };
        let s = canvas.size();
        let rect = fit_rect((s.width, s.height), size, Fit::Contain);
        let view = Self::view(canvas);
        let pipe = self.out_pipe(format);
        let bind = self.quad_bind(
            &pipe,
            &view,
            &quad_uniform(rect, [0.0; 4], format.is_srgb() as u32),
        );
        let mut pass = begin(enc, target, Some(wgpu::Color::BLACK));
        pass.set_pipeline(&pipe);
        pass.set_bind_group(0, &bind, &[]);
        pass.draw(0..6, 0..1);
    }

    fn canvas_size(&self) -> Result<(u32, u32)> {
        let c = self
            .canvas
            .as_ref()
            .ok_or_else(|| RenderError("nothing composed yet".into()))?;
        Ok((c.size().width, c.size().height))
    }

    /// The canvas as tightly packed RGBA8 Rec.709 code values (tests, thumbnails).
    pub fn read_rgba8(&mut self) -> Result<Vec<u8>> {
        let (w, h) = self.canvas_size()?;
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let t = texture(
            &self.gpu.device,
            "readback",
            (w, h),
            format,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        );
        let row = (w * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buf = self.gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback"),
            size: row as u64 * h as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = self.gpu.device.create_command_encoder(&Default::default());
        self.encode_output(&mut enc, &Self::view(&t), format, (w, h));
        enc.copy_texture_to_buffer(
            t.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buf,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: None,
                },
            },
            t.size(),
        );
        self.gpu.queue.submit([enc.finish()]);
        let bytes = self.map(&buf)?;
        Ok(bytes
            .chunks(row as usize)
            .flat_map(|r| &r[..w as usize * 4])
            .copied()
            .collect())
    }

    /// The canvas as display-linear RGBA f32 (f16 on the GPU): scopes and tests (A-COL-03).
    pub fn read_linear(&mut self) -> Result<Vec<f32>> {
        self.canvas_size()?;
        let canvas = self.canvas.clone().expect("checked by canvas_size");
        self.read_f16(&canvas)
    }

    /// The current clip frame after the input transform: scene-linear Rec.709 RGBA f32, straight
    /// alpha, at source size (tests, scopes).
    pub fn read_scene(&mut self) -> Result<Vec<f32>> {
        let (_, clip) = self
            .first()
            .ok_or_else(|| RenderError("no clip frame".into()))?;
        self.read_f16(&clip.scene)
    }

    /// An `Rgba16Float` texture (with `COPY_SRC`) as RGBA f32.
    fn read_f16(&self, canvas: &wgpu::Texture) -> Result<Vec<f32>> {
        let (w, h) = (canvas.width(), canvas.height());
        let row = (w * 8).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buf = self.gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback-f16"),
            size: row as u64 * h as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = self.gpu.device.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(
            canvas.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buf,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: None,
                },
            },
            canvas.size(),
        );
        self.gpu.queue.submit([enc.finish()]);
        let bytes = self.map(&buf)?;
        Ok(bytes
            .chunks(row as usize)
            .flat_map(|r| r[..w as usize * 8].chunks(2))
            .map(|b| f16_to_f32(u16::from_le_bytes([b[0], b[1]])))
            .collect())
    }

    /// The canvas as tightly packed NV12 (Y then interleaved CbCr), BT.709 limited range.
    /// The canvas width must be a multiple of 4 and the height even.
    pub fn read_nv12(&mut self) -> Result<Vec<u8>> {
        let (w, h) = self.nv12_size()?;
        let len = (w * h * 3 / 2) as u64;
        let read = self.gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("nv12-read"),
            size: len,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let (mut enc, out) = self.encode_nv12(w)?;
        enc.copy_buffer_to_buffer(&out, 0, &read, 0, len);
        self.gpu.queue.submit([enc.finish()]);
        self.map(&read)
    }

    /// The canvas as NV12 BT.709 limited range in a shared texture, GPU only (zero-copy export):
    /// hand it to the encoder side with [`Interop::copy_out`]. Same size rules as
    /// [`read_nv12`](Self::read_nv12).
    #[cfg(windows)]
    pub fn render_nv12(&mut self, interop: &Interop) -> Result<Nv12Frame> {
        let (w, h) = self.nv12_size()?;
        let pitch = w.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let slot = interop.out_slot((w, h))?;
        let (mut enc, out) = self.encode_nv12(pitch)?;
        let (y, uv) = slot.planes();
        for (t, offset, rows) in [(y, 0, h), (uv, pitch as u64 * h as u64, h / 2)] {
            enc.copy_buffer_to_texture(
                wgpu::TexelCopyBufferInfo {
                    buffer: &out,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset,
                        bytes_per_row: Some(pitch),
                        rows_per_image: Some(rows),
                    },
                },
                t.as_image_copy(),
                t.size(),
            );
        }
        slot.submit(interop, enc.finish())
    }

    fn nv12_size(&self) -> Result<(u32, u32)> {
        let (w, h) = self.canvas_size()?;
        if !w.is_multiple_of(4) || !h.is_multiple_of(2) {
            return Err(RenderError(format!(
                "export size {w}x{h}: width must be a multiple of 4 and height even"
            )));
        }
        Ok((w, h))
    }

    /// Records canvas -> NV12 (Y rows then CbCr rows, `pitch` bytes each) into the cached
    /// storage buffer.
    fn encode_nv12(&mut self, pitch: u32) -> Result<(wgpu::CommandEncoder, wgpu::Buffer)> {
        let (w, h) = self.nv12_size()?;
        let len = pitch as u64 * h as u64 * 3 / 2;
        let device = &self.gpu.device;
        let out = match &self.nv12_buf {
            Some(b) if b.size() == len => b.clone(),
            _ => {
                let b = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("nv12"),
                    size: len,
                    usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
                    mapped_at_creation: false,
                });
                self.nv12_buf = Some(b.clone());
                b
            }
        };
        let ubuf = uniform(device, &words(&[w, h, pitch, 0]));
        let canvas = Self::view(self.canvas.as_ref().expect("checked by nv12_size"));
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("nv12"),
            layout: &self.nv12_pipe.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&canvas),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: out.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: ubuf.as_entire_binding(),
                },
            ],
        });
        let mut enc = device.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_compute_pass(&Default::default());
            pass.set_pipeline(&self.nv12_pipe);
            pass.set_bind_group(0, &bind, &[]);
            pass.dispatch_workgroups((w / 4).div_ceil(8), (h / 2).div_ceil(8), 1);
        }
        Ok((enc, out))
    }

    fn map(&self, buf: &wgpu::Buffer) -> Result<Vec<u8>> {
        buf.map_async(wgpu::MapMode::Read, .., |_| {});
        self.gpu
            .device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| RenderError(format!("GPU readback failed: {e}")))?;
        let bytes = buf
            .get_mapped_range(..)
            .map_err(|e| RenderError(format!("GPU readback failed: {e}")))?
            .to_vec();
        buf.unmap();
        Ok(bytes)
    }
}

fn f16_to_f32(h: u16) -> f32 {
    let (s, e, m) = (
        (h >> 15) as u32,
        ((h >> 10) & 0x1f) as u32,
        (h & 0x3ff) as u32,
    );
    let bits = match (e, m) {
        (0, 0) => s << 31,
        // Subnormal: m * 2^-24.
        (0, _) => return if s == 1 { -1.0 } else { 1.0 } * m as f32 / 16_777_216.0,
        (31, _) => (s << 31) | 0x7f80_0000 | (m << 13),
        _ => (s << 31) | ((e + 112) << 23) | (m << 13),
    };
    f32::from_bits(bits)
}

fn begin<'e>(
    enc: &'e mut wgpu::CommandEncoder,
    view: &wgpu::TextureView,
    clear: Option<wgpu::Color>,
) -> wgpu::RenderPass<'e> {
    begin_timed(enc, view, clear, None)
}

fn begin_timed<'e>(
    enc: &'e mut wgpu::CommandEncoder,
    view: &wgpu::TextureView,
    clear: Option<wgpu::Color>,
    timestamp_writes: Option<wgpu::RenderPassTimestampWrites>,
) -> wgpu::RenderPass<'e> {
    enc.begin_render_pass(&wgpu::RenderPassDescriptor {
        timestamp_writes,
        label: None,
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: clear.map_or(wgpu::LoadOp::Load, wgpu::LoadOp::Clear),
                store: wgpu::StoreOp::Store,
            },
        })],
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every shader module the renderer builds parses and validates (naga, no GPU): WGSL errors
    /// otherwise only show at runtime.
    #[test]
    fn shader_validates() {
        let bodies = ["clip", "quad", "nv12", "grade", "transition", "lutprobe"]
            .map(|n| (n.to_string(), format!("//{}", section(n))));
        for (name, body) in bodies
            .into_iter()
            .chain([("clipgrade".into(), clip_grade_body())])
        {
            let m = naga::front::wgsl::parse_str(&wgsl(&body))
                .unwrap_or_else(|e| panic!("{name}: {}", e.emit_to_string(&wgsl(&body))));
            naga::valid::Validator::new(
                naga::valid::ValidationFlags::all(),
                // pack2x16float/unpack2x16float (f16_round); wgpu grants it on DX12.
                naga::valid::Capabilities::default()
                    | naga::valid::Capabilities::SHADER_FLOAT16_IN_FLOAT32,
            )
            .validate(&m)
            .unwrap_or_else(|e| panic!("{name}: {e:?}"));
        }
    }

    #[test]
    fn fit_letterbox_and_pillarbox() {
        assert_eq!(
            fit_rect((1920, 1080), (1920, 1080), Fit::Contain),
            [-1.0, -1.0, 1.0, 1.0]
        );
        // 16:9 into 9:16: full width, a third... of the height.
        let r = fit_rect((1920, 1080), (1080, 1920), Fit::Contain);
        assert!((r[2] - 1.0).abs() < 1e-6 && (r[3] - 0.31640625).abs() < 1e-6);
        // 9:16 into 16:9: pillarbox.
        let r = fit_rect((1080, 1920), (1920, 1080), Fit::Contain);
        assert!((r[3] - 1.0).abs() < 1e-6 && r[2] < 0.33);
        let r = fit_rect((1080, 1920), (1920, 1080), Fit::Cover);
        assert!((r[2] - 1.0).abs() < 1e-6 && r[3] > 3.0);
    }

    #[test]
    fn transition_reference_ends_and_wipe_direction() {
        use TransitionKind as K;
        let (a, b) = ([0.2, 0.4, 0.6, 1.0], [0.9, 0.1, 0.3, 1.0]);
        for k in [
            K::Dissolve,
            K::DipBlack,
            K::DipWhite,
            K::WipeLeft,
            K::WipeRight,
        ] {
            for u in [0.0, 0.5, 1.0] {
                assert_eq!(transition_pixel(k, 0.0, a, b, u), a, "{k:?}");
                assert_eq!(transition_pixel(k, 1.0, a, b, u), b, "{k:?}");
            }
        }
        assert_eq!(transition_pixel(K::DipWhite, 0.5, a, b, 0.5), [1.0; 4]);
        // From the left: the left edge is already incoming at half way, the right is not.
        assert_eq!(transition_pixel(K::WipeLeft, 0.5, a, b, 0.1), b);
        assert_eq!(transition_pixel(K::WipeLeft, 0.5, a, b, 0.9), a);
        assert_eq!(transition_pixel(K::WipeRight, 0.5, a, b, 0.9), b);
    }

    #[test]
    fn half_floats_decode() {
        for (h, f) in [
            (0x3c00, 1.0),
            (0xc000, -2.0),
            (0x3800, 0.5),
            (0x0001, 5.960_464_5e-8),
            (0x7bff, 65504.0),
        ] {
            assert_eq!(f16_to_f32(h), f, "{h:#x}");
        }
        assert!(f16_to_f32(0x7e00).is_nan() && f16_to_f32(0x7c00).is_infinite());
    }

    #[test]
    fn colour_tags() {
        let c = SourceColor::from_tags(None, None, 480);
        assert_eq!((c.matrix, c.full_range), (Matrix::Bt601, false));
        let c = SourceColor::from_tags(Some("bt709"), Some("pc"), 480);
        assert_eq!((c.matrix, c.full_range), (Matrix::Bt709, true));
        assert_eq!(
            SourceColor::from_tags(Some("bt2020nc"), None, 2160).matrix,
            Matrix::Bt2020
        );
        let c = SourceColor::from_tags(Some("bt2020nc"), None, 2160);
        assert_eq!(c.transfer, Transfer::Sdr);
        assert_eq!(
            c.with_transfer(Some("arib-std-b67")).transfer,
            Transfer::Hlg
        );
        assert_eq!(c.with_transfer(Some("smpte2084")).transfer, Transfer::Pq);
    }
}
