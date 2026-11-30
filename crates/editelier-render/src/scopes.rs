//! GPU video scopes (D28, M5): waveform (luma), RGB parade, histogram and the Rec.709
//! vectorscope of a graded display-linear frame (the renderer's canvas), computed with atomics on
//! a nearest-sample grid of at most 480 × 270 and drawn into any render target with a log-mapped
//! glow in house colours. Nothing is read back for display.
//!
//! [`Scopes::update`] records a clear, accumulate and histogram-max dispatch (one compute pass);
//! [`Scopes::draw`] records one render pass per scope into a pixel rect of the target. The
//! vendored `filmcraft-scopes` crate is the CPU reference (A-QUAL-10); counts match it cell for
//! cell for code values on the 8-bit grid.

use crate::{RenderError, Result};

/// Largest decimated frame (as `filmcraft_scopes::MAX_W` / `MAX_H`).
pub const W_MAX: u32 = 480;
pub const H_MAX: u32 = 270;
/// Waveform / parade levels and histogram bins.
pub const ROWS: u32 = 256;
/// Vectorscope grid (square; odd like the reference's default, so neutral is exactly one cell)
/// and its half-width in Cb/Cr units.
pub const VECTOR_SIZE: u32 = 255;
pub const VECTOR_EXTENT: f32 = 0.6;
/// Half-size of the 100 % colour target boxes in Cb/Cr units (75 % boxes are half this).
pub const TARGET_BOX: f32 = 0.025;
/// Skin-tone line: the NTSC I axis, 33° past +V (= +Cr) counter-clockwise from +Cb. ITU-R
/// BT.470-6 Table 2 item 2.9: `E_M = E'_Y + E'_Q sin(ωt + 33°) + E'_I cos(ωt + 33°)` with U on
/// the sine and V on the cosine axis, so I sits at 90° + 33° = 123°. Scopes draw it at the same
/// angle on the Cb/Cr plane.
pub const SKIN_TONE_DEG: f32 = 123.0;

// Layout of the counts buffer (u32 words). Waveform and parade planes are `w × ROWS`, row-major
// with row 0 = level 0; the vectorscope is `VECTOR_SIZE²` with row 0 = +Cr (top).
const PLANE_MAX: u32 = W_MAX * ROWS;
const WAVE: u32 = 0;
const PARADE: u32 = WAVE + PLANE_MAX;
const HIST: u32 = PARADE + 3 * PLANE_MAX;
const VEC: u32 = HIST + 4 * ROWS;
/// Histogram max per channel (4), then the decimated width and height.
const META: u32 = VEC + VECTOR_SIZE * VECTOR_SIZE;
const TOTAL: u32 = META + 8;

const SOURCE: &str = include_str!("scopes.wgsl");

/// Which scope [`Scopes::draw`] draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ScopeKind {
    Waveform,
    Parade,
    Histogram,
    Vectorscope,
}

impl ScopeKind {
    pub const ALL: [ScopeKind; 4] = [
        ScopeKind::Waveform,
        ScopeKind::Parade,
        ScopeKind::Histogram,
        ScopeKind::Vectorscope,
    ];
}

/// The raw counts of the last update (tests; the display never reads back).
#[derive(Clone, Debug, PartialEq)]
pub struct ScopeCounts {
    /// Decimated frame size.
    pub w: usize,
    pub h: usize,
    /// Luma waveform, `row * w + x`.
    pub luma: Vec<u32>,
    /// R, G, B parade planes, `row * w + x`.
    pub parade: [Vec<u32>; 3],
    /// R, G, B, Y histograms, 256 bins each.
    pub hist: [Vec<u32>; 4],
    /// Vectorscope, `y * VECTOR_SIZE + x`, y = 0 at +Cr.
    pub vector: Vec<u32>,
}

/// GPU timestamps around the scope compute pass.
struct Timer {
    queries: wgpu::QuerySet,
    resolve: wgpu::Buffer,
    read: wgpu::Buffer,
    pending: bool,
}

pub struct Scopes {
    device: wgpu::Device,
    counts: wgpu::Buffer,
    compute_layout: wgpu::BindGroupLayout,
    clear: wgpu::ComputePipeline,
    accumulate: wgpu::ComputePipeline,
    hist_max: wgpu::ComputePipeline,
    draw_layout: wgpu::PipelineLayout,
    draw_module: wgpu::ShaderModule,
    /// Per kind: bind groups for a non-sRGB and an sRGB target.
    draw_binds: Vec<[wgpu::BindGroup; 2]>,
    /// Draw pipelines per target format.
    pipes: Vec<(wgpu::TextureFormat, wgpu::RenderPipeline)>,
    timer: Option<Timer>,
}

/// WGSL constants shared with `scopes.wgsl`, then the common part and one `//#` section.
fn source(section: &str) -> String {
    let consts = format!(
        "const W_MAX: u32 = {W_MAX}u;\nconst H_MAX: u32 = {H_MAX}u;\nconst ROWS: u32 = {ROWS}u;\n\
         const VSIZE: u32 = {VECTOR_SIZE}u;\nconst EXTENT: f32 = {VECTOR_EXTENT:?};\n\
         const WAVE: u32 = {WAVE}u;\nconst PARADE: u32 = {PARADE}u;\nconst HIST: u32 = {HIST}u;\n\
         const VEC: u32 = {VEC}u;\nconst META: u32 = {META}u;\nconst TOTAL: u32 = {TOTAL}u;\n\
         const KR: f32 = 0.2126;\nconst KB: f32 = 0.0722;\nconst TARGET_BOX: f32 = {TARGET_BOX:?};\n\
         const SKIN_RAD: f32 = {:?};\n",
        SKIN_TONE_DEG.to_radians()
    );
    let mut parts = SOURCE.split("\n//#");
    let common = parts.next().unwrap_or_default();
    let body = parts.find(|s| s.starts_with(section)).unwrap_or_default();
    format!("{consts}{common}\n//{body}")
}

impl Scopes {
    pub fn new(device: &wgpu::Device) -> Self {
        use wgpu::util::DeviceExt;
        let counts = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("scopes"),
            size: TOTAL as u64 * 4,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let entry = |binding, visibility, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility,
            ty,
            count: None,
        };
        let storage = |read_only| wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only },
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let compute_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("scopes-compute"),
            entries: &[
                entry(
                    0,
                    wgpu::ShaderStages::COMPUTE,
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                ),
                entry(1, wgpu::ShaderStages::COMPUTE, storage(false)),
            ],
        });
        let draw_group = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("scopes-draw"),
            entries: &[
                entry(0, wgpu::ShaderStages::FRAGMENT, storage(true)),
                entry(
                    1,
                    wgpu::ShaderStages::FRAGMENT,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                ),
            ],
        });
        let layout = |label, group: &wgpu::BindGroupLayout| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: &[Some(group)],
                immediate_size: 0,
            })
        };
        let compute_pipes = layout("scopes-compute", &compute_layout);
        let module = |section: &str| {
            device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("scopes"),
                source: wgpu::ShaderSource::Wgsl(source(section).into()),
            })
        };
        let cs = module("compute");
        let pipe = |entry| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry),
                layout: Some(&compute_pipes),
                module: &cs,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        let draw_binds = (0..ScopeKind::ALL.len() as u32)
            .map(|kind| {
                [0u32, 1].map(|srgb| {
                    let u = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some("scopes-draw"),
                        contents: &crate::words(&[kind, srgb, 0, 0]),
                        usage: wgpu::BufferUsages::UNIFORM,
                    });
                    device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("scopes-draw"),
                        layout: &draw_group,
                        entries: &[
                            wgpu::BindGroupEntry {
                                binding: 0,
                                resource: counts.as_entire_binding(),
                            },
                            wgpu::BindGroupEntry {
                                binding: 1,
                                resource: u.as_entire_binding(),
                            },
                        ],
                    })
                })
            })
            .collect();
        Scopes {
            device: device.clone(),
            clear: pipe("cs_clear"),
            accumulate: pipe("cs_accumulate"),
            hist_max: pipe("cs_hist_max"),
            draw_layout: layout("scopes-draw", &draw_group),
            draw_module: module("draw"),
            counts,
            compute_layout,
            draw_binds,
            pipes: Vec::new(),
            timer: None,
        }
    }

    /// Turns on GPU timestamps around the compute pass, read with [`gpu_ms`](Self::gpu_ms).
    /// False when the device has no timestamp queries.
    pub fn time(&mut self) -> bool {
        let device = &self.device;
        if self.timer.is_none() && device.features().contains(wgpu::Features::TIMESTAMP_QUERY) {
            let buf = |label, usage| {
                device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some(label),
                    size: 16,
                    usage,
                    mapped_at_creation: false,
                })
            };
            self.timer = Some(Timer {
                queries: device.create_query_set(&wgpu::QuerySetDescriptor {
                    label: Some("scopes-time"),
                    ty: wgpu::QueryType::Timestamp,
                    count: 2,
                }),
                resolve: buf(
                    "scopes-time",
                    wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
                ),
                read: buf(
                    "scopes-time-read",
                    wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                ),
                pending: false,
            });
        }
        self.timer.is_some()
    }

    /// Records the scopes of `frame_view` (display-linear RGB, a float-sampleable 2D texture with
    /// `TEXTURE_BINDING`, e.g. the renderer's canvas). One update per submit.
    pub fn update(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        frame_view: &wgpu::TextureView,
    ) -> Result<()> {
        let t = frame_view.texture();
        let float = matches!(
            t.format().sample_type(None, Some(self.device.features())),
            Some(wgpu::TextureSampleType::Float { .. })
        );
        if !float
            || t.dimension() != wgpu::TextureDimension::D2
            || t.sample_count() != 1
            || !t.usage().contains(wgpu::TextureUsages::TEXTURE_BINDING)
        {
            return Err(RenderError(format!(
                "scopes need a float 2D texture with TEXTURE_BINDING, not {:?}",
                t.format()
            )));
        }
        let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("scopes-compute"),
            layout: &self.compute_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(frame_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: self.counts.as_entire_binding(),
                },
            ],
        });
        let timestamp_writes = self
            .timer
            .as_ref()
            .map(|t| wgpu::ComputePassTimestampWrites {
                query_set: &t.queries,
                beginning_of_pass_write_index: Some(0),
                end_of_pass_write_index: Some(1),
            });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("scopes"),
                timestamp_writes,
            });
            pass.set_bind_group(0, &bind, &[]);
            pass.set_pipeline(&self.clear);
            pass.dispatch_workgroups(TOTAL.div_ceil(256), 1, 1);
            pass.set_pipeline(&self.accumulate);
            pass.dispatch_workgroups(W_MAX.div_ceil(16), H_MAX.div_ceil(16), 1);
            pass.set_pipeline(&self.hist_max);
            pass.dispatch_workgroups(1, 1, 1);
        }
        if let Some(t) = &mut self.timer {
            encoder.resolve_query_set(&t.queries, 0..2, &t.resolve, 0);
            encoder.copy_buffer_to_buffer(&t.resolve, 0, &t.read, 0, 16);
            t.pending = true;
        }
        Ok(())
    }

    fn pipe(&mut self, format: wgpu::TextureFormat) -> wgpu::RenderPipeline {
        if let Some((_, p)) = self.pipes.iter().find(|(f, _)| *f == format) {
            return p.clone();
        }
        let p = self
            .device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("scopes-draw"),
                layout: Some(&self.draw_layout),
                vertex: wgpu::VertexState {
                    module: &self.draw_module,
                    entry_point: Some("vs_scope"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &self.draw_module,
                    entry_point: Some("fs_scope"),
                    compilation_options: Default::default(),
                    targets: &[Some(format.into())],
                }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            });
        self.pipes.push((format, p.clone()));
        p
    }

    /// Draws `kind` from the last update into `rect` = `[x, y, w, h]` pixels of `target_view`
    /// (clipped to the target; the rest of the target is kept). The view must use its texture's
    /// own format, single-sampled with `RENDER_ATTACHMENT`.
    pub fn draw(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        target_view: &wgpu::TextureView,
        kind: ScopeKind,
        rect: [u32; 4],
    ) -> Result<()> {
        let t = target_view.texture();
        let format = t.format();
        let renderable = format
            .guaranteed_format_features(self.device.features())
            .allowed_usages
            .contains(wgpu::TextureUsages::RENDER_ATTACHMENT);
        if !renderable
            || t.sample_count() != 1
            || t.dimension() != wgpu::TextureDimension::D2
            || !t.usage().contains(wgpu::TextureUsages::RENDER_ATTACHMENT)
        {
            return Err(RenderError(format!(
                "scopes can't draw into a {format:?} target"
            )));
        }
        let (tw, th) = (t.width(), t.height());
        let x = rect[0].min(tw);
        let y = rect[1].min(th);
        let (w, h) = (rect[2].min(tw - x), rect[3].min(th - y));
        if w == 0 || h == 0 {
            return Ok(());
        }
        let pipe = self.pipe(format);
        let bind = &self.draw_binds[kind as usize][format.is_srgb() as usize];
        let mut pass = crate::begin(encoder, target_view, None);
        pass.set_viewport(x as f32, y as f32, w as f32, h as f32, 0.0, 1.0);
        pass.set_scissor_rect(x, y, w, h);
        pass.set_pipeline(&pipe);
        pass.set_bind_group(0, bind, &[]);
        pass.draw(0..3, 0..1);
        Ok(())
    }

    /// GPU time of the last update's compute pass in ms (after [`time`](Self::time)). Waits.
    pub fn gpu_ms(&mut self, queue: &wgpu::Queue) -> Option<f64> {
        let t = self.timer.as_mut().filter(|t| t.pending)?;
        t.pending = false;
        let read = t.read.clone();
        let b = map(&self.device, &read).ok()?;
        let tick = |i: usize| {
            b.get(i * 8..i * 8 + 8)
                .and_then(|s| s.try_into().ok())
                .map_or(0, u64::from_le_bytes)
        };
        let ns = tick(1).saturating_sub(tick(0)) as f64 * queue.get_timestamp_period() as f64;
        Some(ns / 1e6)
    }

    /// Reads the counts back (tests and the CPU-parity check; never used for display).
    pub fn read(&self, queue: &wgpu::Queue) -> Result<ScopeCounts> {
        let size = TOTAL as u64 * 4;
        let buf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("scopes-read"),
            size,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut enc = self.device.create_command_encoder(&Default::default());
        enc.copy_buffer_to_buffer(&self.counts, 0, &buf, 0, size);
        queue.submit([enc.finish()]);
        let bytes = map(&self.device, &buf)?;
        let c: Vec<u32> = bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| u32::from_le_bytes(*b))
            .collect();
        let at = |i: u32| c.get(i as usize).copied().unwrap_or(0) as usize;
        let (w, h) = (at(META + 4).min(W_MAX as usize), at(META + 5));
        let plane = w * ROWS as usize;
        let span = |start: u32, len: usize| {
            let s = start as usize;
            c.get(s..s + len).map(<[u32]>::to_vec).unwrap_or_default()
        };
        Ok(ScopeCounts {
            w,
            h,
            luma: span(WAVE, plane),
            parade: [0, 1, 2].map(|t| span(PARADE + t * w as u32 * ROWS, plane)),
            hist: [0, 1, 2, 3].map(|t| span(HIST + t * ROWS, ROWS as usize)),
            vector: span(VEC, (VECTOR_SIZE * VECTOR_SIZE) as usize),
        })
    }
}

fn map(device: &wgpu::Device, buf: &wgpu::Buffer) -> Result<Vec<u8>> {
    buf.map_async(wgpu::MapMode::Read, .., |_| {});
    device
        .poll(wgpu::PollType::wait_indefinitely())
        .map_err(|e| RenderError(format!("GPU readback failed: {e}")))?;
    let bytes = buf
        .get_mapped_range(..)
        .map_err(|e| RenderError(format!("GPU readback failed: {e}")))?
        .to_vec();
    buf.unmap();
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Both modules parse and validate with naga (no GPU needed).
    #[test]
    fn scopes_wgsl_validates() {
        for section in ["compute", "draw"] {
            let src = source(section);
            let module = naga::front::wgsl::parse_str(&src)
                .unwrap_or_else(|e| panic!("{section}: {}", e.emit_to_string(&src)));
            naga::valid::Validator::new(
                naga::valid::ValidationFlags::all(),
                naga::valid::Capabilities::empty(),
            )
            .validate(&module)
            .unwrap_or_else(|e| panic!("{section}: {e:?}"));
        }
    }
}
