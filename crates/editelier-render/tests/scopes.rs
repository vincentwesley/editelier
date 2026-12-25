//! GPU scopes (D28): parity with the vendored `filmcraft-scopes` CPU reference (A-QUAL-10), a
//! grey ramp's straight waveform, pure red in its vectorscope target box, and the compute cost
//! (A-PERF-11). Skip with a message when no GPU adapter is present.

use editelier_render::scopes::{self, ScopeCounts};
use editelier_render::*;
use filmcraft_scopes as cpu;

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

/// A display-linear Rgba32Float frame holding exactly the code values `px` (RGBA8).
fn frame(gpu: &Gpu, w: u32, h: u32, px: &[u8]) -> wgpu::Texture {
    use wgpu::util::DeviceExt;
    let lin: Vec<u8> = px
        .iter()
        .enumerate()
        .flat_map(|(i, &c)| {
            let v = if i % 4 == 3 {
                1.0
            } else {
                (c as f32 / 255.0).powf(2.4)
            };
            v.to_le_bytes()
        })
        .collect();
    gpu.device.create_texture_with_data(
        &gpu.queue,
        &wgpu::TextureDescriptor {
            label: Some("scope-frame"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        },
        wgpu::util::TextureDataOrder::LayerMajor,
        &lin,
    )
}

/// Update the scopes from `px`, draw all four into an offscreen target (exercises the draw
/// path) and read the counts back.
fn run(gpu: &Gpu, s: &mut Scopes, w: u32, h: u32, px: &[u8]) -> ScopeCounts {
    let t = frame(gpu, w, h, px);
    let target = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("scope-target"),
        size: wgpu::Extent3d {
            width: 640,
            height: 360,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let tv = target.create_view(&Default::default());
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    s.update(&mut enc, &t.create_view(&Default::default()))
        .unwrap();
    for (i, k) in ScopeKind::ALL.into_iter().enumerate() {
        let i = i as u32;
        s.draw(&mut enc, &tv, k, [(i % 2) * 320, (i / 2) * 180, 320, 180])
            .unwrap();
    }
    gpu.queue.submit([enc.finish()]);
    s.read(&gpu.queue).unwrap()
}

/// Deterministic noisy 8-bit RGBA (xorshift), plus some flat patches so cells get big counts.
fn noise(w: usize, h: usize) -> Vec<u8> {
    let mut st = 0x9e37_79b9u32;
    let mut v = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        for x in 0..w {
            st ^= st << 13;
            st ^= st >> 17;
            st ^= st << 5;
            let b = st.to_le_bytes();
            if (x / 64 + y / 64) % 3 == 0 {
                v.extend([200, 150, 120, 255]);
            } else {
                v.extend([b[0], b[1], b[2], 255]);
            }
        }
    }
    v
}

/// Every cell within ±1 count, raw or after normalising both grids to 0..255 by the CPU grid's
/// max (a value right on a level boundary may round the other way on the GPU, and a big
/// histogram bin can collect a few of those); the total count must match exactly.
fn close(name: &str, gpu: &[u32], cpu: &[u32]) {
    assert_eq!(gpu.len(), cpu.len(), "{name}: size");
    let total = |v: &[u32]| v.iter().map(|&c| c as u64).sum::<u64>();
    assert_eq!(total(gpu), total(cpu), "{name}: total count");
    let max = cpu.iter().copied().max().unwrap_or(0).max(1) as f64;
    let worst = gpu
        .iter()
        .zip(cpu)
        .map(|(&g, &c)| {
            let raw = (g as f64 - c as f64).abs();
            raw.min(raw / max * 255.0)
        })
        .fold(0.0, f64::max);
    assert!(worst <= 1.0, "{name}: worst difference {worst:.2}");
}

#[test]
fn scopes_match_cpu_reference() {
    let Some(gpu) = gpu() else { return };
    let mut s = Scopes::new(&gpu.device);
    // 1080p decimates by 4 to 480 × 270; 1000 × 700 by 3 to 334 × 234 (uneven edges).
    for (w, h) in [(1920usize, 1080usize), (1000, 700)] {
        let px = noise(w, h);
        let got = run(&gpu, &mut s, w as u32, h as u32, &px);
        let sig = cpu::Signal::from_rgba8(w, h, &px);
        assert_eq!((got.w, got.h), (sig.w, sig.h), "decimated size");
        let p = cpu::Params {
            vector_size: scopes::VECTOR_SIZE as usize,
            ..Default::default()
        };
        let wave = cpu::waveform(&sig, cpu::WaveformType::Luma, &p);
        close("luma waveform", &got.luma, &wave.traces[0].data);
        let par = cpu::parade(&sig, cpu::ParadeType::Rgb, &p);
        for (t, g) in par.traces.iter().zip(&got.parade) {
            close(&format!("parade {}", t.name), g, &t.data);
        }
        let hist = cpu::histogram(&sig, &p);
        for (name, g, c) in [
            ("R", &got.hist[0], &hist.r),
            ("G", &got.hist[1], &hist.g),
            ("B", &got.hist[2], &hist.b),
            ("Y", &got.hist[3], &hist.y),
        ] {
            close(&format!("histogram {name}"), g, c);
        }
        // Vectorscope: every GPU point within ±1 cell of a CPU point (and the same total).
        let vs = cpu::vectorscope_yuv(&sig, &p);
        let n = vs.size;
        assert_eq!(
            got.vector.iter().map(|&c| c as u64).sum::<u64>(),
            vs.samples as u64
        );
        for y in 0..n {
            for x in 0..n {
                if got.vector[y * n + x] == 0 {
                    continue;
                }
                let near = (y.saturating_sub(1)..=(y + 1).min(n - 1)).any(|yy| {
                    (x.saturating_sub(1)..=(x + 1).min(n - 1)).any(|xx| vs.at(xx, yy) > 0)
                });
                assert!(
                    near,
                    "GPU vectorscope point ({x}, {y}) has no CPU point within 1 px"
                );
            }
        }
    }
}

#[test]
fn scopes_grey_ramp_waveform_is_a_diagonal() {
    let Some(gpu) = gpu() else { return };
    let (w, h) = (480usize, 64usize);
    let code = |x: usize| ((x * 255) as f32 / (w - 1) as f32).round() as u8;
    let px: Vec<u8> = (0..h)
        .flat_map(|_| (0..w).flat_map(|x| [code(x), code(x), code(x), 255]))
        .collect();
    let mut s = Scopes::new(&gpu.device);
    let got = run(&gpu, &mut s, w as u32, h as u32, &px);
    assert_eq!((got.w, got.h), (w, h));
    for x in 0..w {
        let rows: Vec<usize> = (0..256).filter(|&r| got.luma[r * w + x] > 0).collect();
        assert_eq!(rows, [code(x) as usize], "column {x}");
        assert_eq!(got.luma[code(x) as usize * w + x], h as u32, "column {x}");
    }
    // Grey has no chroma: everything at the vectorscope centre.
    let c = (scopes::VECTOR_SIZE as usize - 1).div_ceil(2);
    let centre = got.vector[c * scopes::VECTOR_SIZE as usize + c];
    assert_eq!(centre as usize, w * h);
}

#[test]
fn scopes_pure_red_lands_in_the_red_target_box() {
    let Some(gpu) = gpu() else { return };
    let (w, h) = (64usize, 36usize);
    let px: Vec<u8> = (0..w * h).flat_map(|_| [255, 0, 0, 255]).collect();
    let mut s = Scopes::new(&gpu.device);
    let got = run(&gpu, &mut s, w as u32, h as u32, &px);
    let n = scopes::VECTOR_SIZE as usize;
    let red = cpu::targets(cpu::Matrix::Bt709, 1.0)[0];
    assert_eq!(red.name, "R");
    let px_per_unit = (n - 1) as f32 / (2.0 * scopes::VECTOR_EXTENT);
    let (bx, by) = cpu::cell_of(red.cb, red.cr, n, scopes::VECTOR_EXTENT).unwrap();
    let half = scopes::TARGET_BOX * px_per_unit;
    let mut hits = 0u64;
    for y in 0..n {
        for x in 0..n {
            let c = got.vector[y * n + x];
            if c > 0 {
                let (dx, dy) = (x as f32 - bx as f32, y as f32 - by as f32);
                assert!(
                    dx.abs() <= half && dy.abs() <= half,
                    "red sample at ({x}, {y}) outside the box at ({bx}, {by}) ± {half:.1}"
                );
                hits += c as u64;
            }
        }
    }
    assert_eq!(hits, (w * h) as u64);
    // BT.709 red sits at about 103°, 20° short of the skin line.
    let a = cpu::angle_deg(red.cb, red.cr);
    assert!((a - 102.9).abs() < 0.2, "red at {a}°");
    assert_eq!(scopes::SKIN_TONE_DEG, cpu::SKIN_TONE_DEG);
}

#[test]
fn scopes_cost_480x270() {
    let Some(gpu) = gpu() else { return };
    let info = gpu.adapter.get_info();
    let real = info.device_type != wgpu::DeviceType::Cpu
        && matches!(info.vendor, 0x8086 | 0x1002 | 0x10de);
    let mut s = Scopes::new(&gpu.device);
    if !s.time() {
        eprintln!("SKIP: no GPU timestamp queries");
        return;
    }
    // A 1080p f16-sized frame decimated to 480 × 270, all four scopes, 60 updates (10 warm-up).
    let (w, h) = (1920u32, 1080u32);
    let t = frame(&gpu, w, h, &noise(w as usize, h as usize));
    let view = t.create_view(&Default::default());
    let mut ms: Vec<f64> = (0..60)
        .filter_map(|_| {
            let mut enc = gpu.device.create_command_encoder(&Default::default());
            s.update(&mut enc, &view).ok()?;
            gpu.queue.submit([enc.finish()]);
            s.gpu_ms(&gpu.queue)
        })
        .skip(10)
        .collect();
    assert!(!ms.is_empty(), "no timings");
    ms.sort_by(f64::total_cmp);
    let (p50, p95) = (ms[ms.len() / 2], ms[ms.len() * 95 / 100]);
    eprintln!(
        "A-PERF-11 scopes GPU time 480x270 on {} ({:?}), p50/p95 ms: {p50:.3}/{p95:.3}",
        info.name, info.device_type
    );
    if cfg!(debug_assertions) {
        eprintln!("SKIP budget: debug build");
    } else if real {
        assert!(p95 <= 1.0, "scopes p95 {p95:.3} ms > 1 ms");
    } else {
        eprintln!("SKIP budget: not an Intel/AMD/NVIDIA GPU");
    }
}
