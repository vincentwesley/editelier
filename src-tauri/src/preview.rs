//! The viewer (D1): a native WS_CHILD HWND above the WebView2 controller, over the rect the UI
//! reserves and reports, presenting the renderer's canvas with wgpu (DX12) on the shared device.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::engine::{Composer, Engine};
use editelier_render::{Fonts, Gpu, Renderer, ScopeKind, Scopes};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, HWND_TOP, IsIconic, RegisterClassW, SWP_HIDEWINDOW,
    SWP_NOACTIVATE, SWP_SHOWWINDOW, SetWindowPos, WINDOW_EX_STYLE, WM_ERASEBKGND, WNDCLASSW,
    WS_CHILD, WS_CLIPSIBLINGS,
};
use windows::core::w;

/// Physical-pixel rect relative to the parent client area, as sent by the UI.
#[derive(Clone, Copy, Default, Debug, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
    pub dpr: f64,
}

impl Rect {
    /// Clamp untrusted UI input to sane bounds.
    pub fn sanitized(self) -> Self {
        Self {
            x: self.x.clamp(-32_768, 32_768),
            y: self.y.clamp(-32_768, 32_768),
            w: self.w.min(16_384),
            h: self.h.min(16_384),
            dpr: if self.dpr.is_finite() {
                self.dpr.clamp(0.25, 8.0)
            } else {
                1.0
            },
        }
    }
}

/// One frame-timing sample window, drained by whoever reads stats.
#[derive(Default)]
pub struct Window {
    pub intervals_ms: Vec<f64>,
    /// get_current_texture wait (where the vsync back-pressure lands on DX12).
    pub acquire_ms: Vec<f64>,
    /// Compose + encode + submit + present call.
    pub cpu_ms: Vec<f64>,
    /// Frames with new video pictures shown (content frame rate) and their upload + clip-pass
    /// cost (all layers).
    pub uploads: u32,
    pub upload_ms: Vec<f64>,
    pub reconfigures: u32,
    pub surface_errors: u32,
}

impl Window {
    pub fn merge(&mut self, o: Window) {
        self.intervals_ms.extend(o.intervals_ms);
        self.acquire_ms.extend(o.acquire_ms);
        self.cpu_ms.extend(o.cpu_ms);
        self.uploads += o.uploads;
        self.upload_ms.extend(o.upload_ms);
        self.reconfigures += o.reconfigures;
        self.surface_errors += o.surface_errors;
    }
}

pub struct Shared {
    pub rect: Mutex<Rect>,
    pub rect_updates: AtomicU64,
    pub stop: AtomicBool,
    pub frames: Mutex<Window>,
}

pub struct Preview {
    pub hwnd: isize,
    pub parent: isize,
    pub shared: Arc<Shared>,
    thread: Option<std::thread::JoinHandle<()>>,
}

unsafe extern "system" fn wndproc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if m == WM_ERASEBKGND {
        return LRESULT(1); // wgpu owns every pixel; skip GDI fill (avoids flashes on resize)
    }
    unsafe { DefWindowProcW(h, m, w, l) }
}

impl Preview {
    /// Must run on the thread that owns `parent` (Tauri main thread).
    pub fn create(parent: isize) -> windows::core::Result<Self> {
        let hwnd = unsafe {
            let inst = GetModuleHandleW(None)?;
            let wc = WNDCLASSW {
                lpfnWndProc: Some(wndproc),
                hInstance: inst.into(),
                lpszClassName: w!("EditelierPreview"),
                ..Default::default()
            };
            RegisterClassW(&wc);
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("EditelierPreview"),
                w!("Preview"),
                WS_CHILD | WS_CLIPSIBLINGS, // hidden until the UI reports a rect
                0,
                0,
                0,
                0,
                Some(HWND(parent as _)),
                None,
                Some(inst.into()),
                None,
            )?
        };
        Ok(Self {
            hwnd: hwnd.0 as isize,
            parent,
            shared: Arc::new(Shared {
                rect: Mutex::new(Rect::default()),
                rect_updates: AtomicU64::new(0),
                stop: AtomicBool::new(false),
                frames: Mutex::new(Window::default()),
            }),
            thread: None,
        })
    }

    /// Place the viewer; a zero-size rect hides it (modals, popovers, other screens).
    pub fn set_rect(&self, r: Rect) {
        let r = r.sanitized();
        *self.shared.rect.lock().unwrap() = r;
        self.shared.rect_updates.fetch_add(1, Ordering::Relaxed);
        let show = if r.w == 0 || r.h == 0 {
            SWP_HIDEWINDOW
        } else {
            SWP_SHOWWINDOW
        };
        // HWND_TOP keeps us above the WebView2 sibling; never activate (focus stays in the webview).
        let _ = unsafe {
            SetWindowPos(
                HWND(self.hwnd as _),
                Some(HWND_TOP),
                r.x,
                r.y,
                r.w as i32,
                r.h as i32,
                SWP_NOACTIVATE | show,
            )
        };
    }

    pub fn start(&mut self, gpu: Gpu, engine: Arc<Engine>) {
        let (hwnd, parent, shared) = (self.hwnd, self.parent, self.shared.clone());
        self.thread = Some(
            std::thread::Builder::new()
                .name("preview-render".into())
                .spawn(move || {
                    if let Err(e) = render_loop(hwnd, parent, &shared, &gpu, &engine) {
                        eprintln!("preview: {e}");
                    }
                })
                .expect("spawn render thread"),
        );
    }

    pub fn shutdown(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Preview canvas: the project size, at most 1920 on the long edge (4K projects preview at
/// 1080p-class resolution; export renders full size).
pub(crate) fn canvas_size(w: u32, h: u32) -> ((u32, u32), f32) {
    let s = (1920.0 / w.max(h).max(1) as f32).min(1.0);
    let even = |v: f32| ((v.round() as u32) & !1).max(2);
    ((even(w as f32 * s), even(h as f32 * s)), s)
}

/// Scope names the UI sends, in `ScopeKind::ALL` order.
pub const SCOPE_NAMES: [&str; 4] = ["waveform", "parade", "histogram", "vectorscope"];

/// `off` → 0, a scope name → 1 + its index; anything else is rejected.
pub fn scope_code(name: &str) -> Option<u8> {
    if name == "off" {
        return Some(0);
    }
    SCOPE_NAMES
        .iter()
        .position(|n| *n == name)
        .map(|i| i as u8 + 1)
}

fn scope_kind(code: u8) -> Option<ScopeKind> {
    code.checked_sub(1)
        .and_then(|i| ScopeKind::ALL.get(i as usize).copied())
}

/// Scope recompute interval while playing (~25 Hz); paused or scrubbing updates every change.
const SCOPE_PLAYING_EVERY: Duration = Duration::from_millis(40);

/// Whether a dirty scope is due: always when paused, at most every [`SCOPE_PLAYING_EVERY`]
/// while playing.
fn scope_due(dirty: bool, playing: bool, since: Option<Duration>) -> bool {
    dirty && (!playing || since.is_none_or(|d| d >= SCOPE_PLAYING_EVERY))
}

/// The scope's pixel rect in a `w × h` viewer: bottom-right with a margin; the vectorscope is
/// square, the others 16:9, sized to the smaller of 40 % of the height and 45 % of the width.
fn scope_rect(kind: ScopeKind, (w, h): (u32, u32), dpr: f64) -> [u32; 4] {
    let m = (12.0 * dpr) as u32;
    let (sw, sh) = if kind == ScopeKind::Vectorscope {
        let s = (h * 2 / 5).min(w * 9 / 20);
        (s, s)
    } else {
        let sw = (h * 2 / 5 * 16 / 9).min(w * 9 / 20);
        (sw, sw * 9 / 16)
    };
    [
        w.saturating_sub(sw + m),
        h.saturating_sub(sh + m),
        sw.min(w),
        sh.min(h),
    ]
}

fn render_loop(
    hwnd: isize,
    parent: isize,
    shared: &Shared,
    gpu: &Gpu,
    engine: &Engine,
) -> Result<(), String> {
    let surface = unsafe {
        let mut wh = raw_window_handle::Win32WindowHandle::new(
            std::num::NonZeroIsize::new(hwnd).ok_or("null hwnd")?,
        );
        wh.hinstance = None;
        gpu.instance
            .create_surface_unsafe(wgpu::SurfaceTargetUnsafe::RawHandle {
                raw_display_handle: Some(raw_window_handle::RawDisplayHandle::Windows(
                    raw_window_handle::WindowsDisplayHandle::new(),
                )),
                raw_window_handle: raw_window_handle::RawWindowHandle::Win32(wh),
            })
    }
    .map_err(|e| e.to_string())?;
    eprintln!("preview: adapter {:?}", gpu.adapter.get_info().name);
    let caps = surface.get_capabilities(&gpu.adapter);
    // A UNORM target gets the Rec.709 code values as-is (what a player shows for the export).
    let format = caps
        .formats
        .iter()
        .copied()
        .find(|f| !f.is_srgb())
        .unwrap_or(caps.formats[0]);
    let mut config = wgpu::SurfaceConfiguration {
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        format,
        width: 0,
        height: 0,
        present_mode: wgpu::PresentMode::Fifo, // vsync
        desired_maximum_frame_latency: 2,
        alpha_mode: caps.alpha_modes[0],
        view_formats: vec![],
        color_space: Default::default(),
    };
    let mut composer = Composer::new(Renderer::new(gpu, Fonts::bundled()));
    let mut last_present: Option<Instant> = None;
    // Built on first use so the overlay costs nothing until it's turned on.
    let mut scopes: Option<Scopes> = None;
    let mut scope_key = None;
    let mut scope_dirty = false;
    let mut scope_at: Option<Instant> = None;
    while !shared.stop.load(Ordering::Relaxed) {
        let r = *shared.rect.lock().unwrap();
        // Hidden/minimized: a flip-model Present to an occluded window returns at once
        // (no vsync wait) and would spin a core, so idle instead.
        if r.w == 0 || r.h == 0 || unsafe { IsIconic(HWND(parent as _)) }.as_bool() {
            last_present = None;
            std::thread::sleep(Duration::from_millis(50));
            continue;
        }
        if (r.w, r.h) != (config.width, config.height) {
            config.width = r.w;
            config.height = r.h;
            surface.configure(&gpu.device, &config);
            shared.frames.lock().unwrap().reconfigures += 1;
        }
        let t0 = Instant::now();
        let tex = match surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(t)
            | wgpu::CurrentSurfaceTexture::Suboptimal(t) => t,
            other => {
                shared.frames.lock().unwrap().surface_errors += 1;
                if !matches!(other, wgpu::CurrentSurfaceTexture::Timeout) {
                    surface.configure(&gpu.device, &config);
                }
                continue;
            }
        };
        let acquire = t0.elapsed();
        let t1 = Instant::now();

        // The ring's frame for the clock time: its pictures with that frame's layers and titles.
        let (_, hit) = engine.display();
        let p = engine.project();
        composer.renderer.set_bypass(*engine.bypass.lock().unwrap());
        composer
            .renderer
            .set_skin_view(engine.skin_view.load(Ordering::Relaxed));
        let mut upload = None;
        let frame = hit.as_ref().map(|(f, _)| *f);
        if let Some((f, pics)) = hit {
            let (size, scale) = canvas_size(p.settings.width, p.settings.height);
            match composer.draw(&p, p.settings.fps.tick_of(f), &pics, size, scale) {
                Ok(d) if d.uploads > 0 => upload = Some(d.upload),
                Ok(_) => {}
                Err(e) => eprintln!("preview: {e}"),
            }
        }
        let view = tex.texture.create_view(&Default::default());
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        composer
            .renderer
            .encode_output(&mut enc, &view, format, (r.w, r.h));
        match scope_kind(engine.scope.load(Ordering::Relaxed)) {
            None => scope_key = None,
            Some(kind) => {
                let key = (
                    Arc::as_ptr(&p) as usize,
                    frame,
                    *engine.bypass.lock().unwrap(),
                    engine.skin_view.load(Ordering::Relaxed),
                );
                scope_dirty |= upload.is_some() || scope_key != Some(key);
                scope_key = Some(key);
                let sc = scopes.get_or_insert_with(|| Scopes::new(&gpu.device));
                let playing = engine.position().1;
                if let Some(canvas) = composer.renderer.canvas_view()
                    && scope_due(scope_dirty, playing, scope_at.map(|t| t.elapsed()))
                {
                    match sc.update(&mut enc, &canvas) {
                        Ok(()) => {
                            scope_dirty = false;
                            scope_at = Some(Instant::now());
                        }
                        Err(e) => eprintln!("preview: {e}"),
                    }
                }
                if scope_at.is_some()
                    && let Err(e) =
                        sc.draw(&mut enc, &view, kind, scope_rect(kind, (r.w, r.h), r.dpr))
                {
                    eprintln!("preview: {e}");
                }
            }
        }
        gpu.queue.submit([enc.finish()]);
        gpu.queue.present(tex);
        let cpu = t1.elapsed();
        let now = Instant::now();
        let mut w = shared.frames.lock().unwrap();
        if let Some(p) = last_present {
            w.intervals_ms.push((now - p).as_secs_f64() * 1e3);
        }
        if let Some(u) = upload {
            w.uploads += 1;
            w.upload_ms.push(u.as_secs_f64() * 1e3);
        }
        w.acquire_ms.push(acquire.as_secs_f64() * 1e3);
        w.cpu_ms.push(cpu.as_secs_f64() * 1e3);
        last_present = Some(now);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scope_names_round_trip_and_reject_others() {
        assert_eq!(scope_code("off"), Some(0));
        assert_eq!(scope_kind(0), None);
        for (i, n) in SCOPE_NAMES.iter().enumerate() {
            let code = scope_code(n).unwrap();
            assert_eq!(scope_kind(code), Some(ScopeKind::ALL[i]));
        }
        for bad in ["", "Waveform", "vector", "off ", "../x"] {
            assert_eq!(scope_code(bad), None);
        }
        assert_eq!(scope_kind(5), None);
        assert_eq!(scope_kind(255), None);
    }

    #[test]
    fn scopes_throttle_only_while_playing() {
        let ms = |v| Some(Duration::from_millis(v));
        assert!(!scope_due(false, false, None));
        assert!(scope_due(true, false, ms(1)));
        assert!(scope_due(true, true, None));
        assert!(!scope_due(true, true, ms(10)));
        assert!(scope_due(true, true, ms(40)));
    }

    #[test]
    fn scope_rect_stays_inside_the_viewer() {
        for (w, h) in [(1920, 1080), (800, 1200), (40, 20), (1, 1), (0, 0)] {
            for kind in ScopeKind::ALL {
                let [x, y, sw, sh] = scope_rect(kind, (w, h), 2.0);
                assert!(x + sw <= w && y + sh <= h, "{kind:?} {w}x{h}");
                if kind == ScopeKind::Vectorscope {
                    assert_eq!(sw, sh);
                }
            }
        }
        assert_eq!(
            scope_rect(ScopeKind::Waveform, (1920, 1080), 1.0),
            [1920 - 768 - 12, 1080 - 432 - 12, 768, 432]
        );
    }
}
