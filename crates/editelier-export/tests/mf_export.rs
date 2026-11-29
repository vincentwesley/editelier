//! Media Foundation export against the system ffprobe/ffmpeg oracle (test-only; never shipped).
//! Conformance runs by default (skips without ffprobe). Quality + speed (VMAF/SSIM,
//! realtime factor, A-QUAL-01/02, A-PERF-03/04) is milestone-only:
//! `cargo test -p editelier-export --release -- --ignored --nocapture`.
#![cfg(windows)]

mod common;
use common::*;

use editelier_export::win::{ExportOptions, Exporter, enumerate_encoders, manager_device};
use editelier_export::{CancelToken, EncoderInfo, ExportError, Preset, VideoCodec};
use std::path::Path;
use std::time::{Duration, Instant};

/// Tests that open Media Foundation encoder sessions run one at a time: parallel hardware
/// sessions (QSV) fail intermittently.
fn mf_lock() -> std::sync::MutexGuard<'static, ()> {
    static MF: std::sync::Mutex<()> = std::sync::Mutex::new(());
    MF.lock().unwrap_or_else(|e| e.into_inner())
}

/// Encode `frames` of the pattern; returns wall time spent inside the exporter.
fn encode(path: &Path, preset: &Preset, enc: &EncoderInfo, frames: u64) -> (Duration, String) {
    let mut ex = Exporter::new(
        path,
        preset,
        ExportOptions {
            encoder: Some(enc.clone()),
            total_frames: Some(frames),
            ..Default::default()
        },
    )
    .unwrap();
    let mut spent = Duration::ZERO;
    for n in 0..frames {
        let frame = pattern(preset.width as usize, preset.height as usize, n);
        let audio = preset.audio.as_ref().map(|_| audio_frame(preset, n));
        let t = Instant::now();
        ex.push_video_nv12(&frame).unwrap();
        if let Some(a) = audio {
            ex.push_audio(&a).unwrap();
        }
        spent += t.elapsed();
    }
    let t = Instant::now();
    let stats = ex.finish().unwrap();
    spent += t.elapsed();
    assert_eq!(stats.frames, frames);
    (
        spent,
        format!("{} ({:?})", stats.encoder_name, stats.encoder_vendor),
    )
}

/// A-QUAL-07 checks. Returns problems instead of panicking so every encoder reports.
fn conformance(path: &Path, preset: &Preset, frames: u64) -> Vec<String> {
    let mut bad = Vec::new();
    let mut check = |ok: bool, what: String| {
        if !ok {
            bad.push(what);
        }
    };
    let probe = ffprobe(path, &["-count_frames", "-show_streams", "-show_format"]);
    let streams = probe["streams"].as_array().unwrap();
    let v = streams.iter().find(|s| s["codec_type"] == "video").unwrap();
    let fps = format!("{}/{}", preset.fps_num, preset.fps_den);
    check(
        v["codec_name"] == "h264",
        format!("codec {}", v["codec_name"]),
    );
    check(v["profile"] == "High", format!("profile {}", v["profile"]));
    check(v["width"] == preset.width, format!("width {}", v["width"]));
    check(
        v["height"] == preset.height,
        format!("height {}", v["height"]),
    );
    check(
        v["r_frame_rate"] == fps.as_str(),
        format!("fps {}", v["r_frame_rate"]),
    );
    check(
        v["nb_read_frames"] == frames.to_string().as_str(),
        format!("frames {}", v["nb_read_frames"]),
    );
    let start: f64 = v["start_time"].as_str().unwrap_or("nan").parse().unwrap();
    check(start.abs() < 1e-3, format!("start_time {start}"));
    let dur: f64 = v["duration"].as_str().unwrap_or("nan").parse().unwrap();
    let want = preset.frame_time_hns(frames) as f64 / 1e7;
    check(
        (dur - want).abs() < 0.02,
        format!("duration {dur} want {want}"),
    );
    for (k, want) in [
        ("color_primaries", "bt709"),
        ("color_transfer", "bt709"),
        ("color_space", "bt709"),
        ("color_range", "tv"),
    ] {
        check(v[k] == want, format!("{k} {}", v[k]));
    }
    if preset.audio.is_some() {
        match streams.iter().find(|s| s["codec_type"] == "audio") {
            Some(a) => {
                check(
                    a["codec_name"] == "aac",
                    format!("audio {}", a["codec_name"]),
                );
                check(
                    a["profile"] == "LC",
                    format!("aac profile {}", a["profile"]),
                );
                check(
                    a["sample_rate"] == "48000",
                    format!("rate {}", a["sample_rate"]),
                );
                check(a["channels"] == 2, format!("channels {}", a["channels"]));
            }
            None => check(false, "no audio stream".into()),
        }
    }
    let (boxes, elst) = mp4_layout(path);
    let pos = |k: &str| boxes.iter().position(|b| b == k);
    check(
        pos("moov") < pos("mdat"),
        format!("moov after mdat: {boxes:?}"),
    );
    check(!elst, "edit list (elst) present".into());
    // Keyframes (sync samples = IDR in MF output, so GOPs are closed) at most 2 s apart.
    let pk = ffprobe(
        path,
        &[
            "-select_streams",
            "v:0",
            "-show_entries",
            "packet=pts_time,flags",
        ],
    );
    let keys: Vec<f64> = pk["packets"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|p| p["flags"].as_str().unwrap_or("").starts_with('K'))
        .map(|p| p["pts_time"].as_str().unwrap().parse().unwrap())
        .collect();
    let mut gaps: Vec<f64> = keys.windows(2).map(|w| w[1] - w[0]).collect();
    gaps.push(want - keys.last().copied().unwrap_or(0.0));
    let max_gap = gaps.iter().copied().fold(0.0, f64::max);
    check(max_gap <= 2.0 + 1e-6, format!("keyframe gap {max_gap:.2}s"));
    bad
}

fn h264_encoders() -> Vec<EncoderInfo> {
    let list = enumerate_encoders(VideoCodec::H264).unwrap();
    println!("H.264 encoders: {list:#?}");
    assert!(
        list.iter().any(|e| !e.hardware),
        "Microsoft software H.264 MFT missing"
    );
    list
}

#[test]
fn enumerates_and_reports_hevc() {
    let _mf = mf_lock();
    let h264 = h264_encoders();
    assert!(h264.windows(2).all(|w| w[0].vendor <= w[1].vendor));
    let hevc = enumerate_encoders(VideoCodec::Hevc).unwrap();
    println!("HEVC encoders: {hevc:#?}");
}

#[test]
fn every_encoder_writes_conformant_mp4() {
    let _mf = mf_lock();
    if !tool("ffprobe") {
        eprintln!("SKIP: ffprobe not on PATH");
        return;
    }
    let preset = Preset::builtin_by_id("youtube-1080p30").unwrap();
    let dir = out_dir("conformance");
    let mut failures = Vec::new();
    for (i, enc) in h264_encoders().iter().enumerate() {
        let path = dir.join(format!("enc{i}.mp4"));
        let (_, used) = encode(&path, &preset, enc, 30);
        let bad = conformance(&path, &preset, 30);
        println!("{} -> {used}: {bad:?}", enc.name);
        if !bad.is_empty() {
            failures.push(format!("{}: {bad:?}", enc.name));
        }
        let _ = std::fs::remove_file(&path);
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn hevc_encodes_when_present() {
    let _mf = mf_lock();
    let Some(enc) = enumerate_encoders(VideoCodec::Hevc)
        .unwrap()
        .into_iter()
        .next()
    else {
        eprintln!("SKIP: no HEVC encoder (Store HEVC Video Extensions not installed?)");
        return;
    };
    let mut preset = Preset::builtin_by_id("youtube-1080p30").unwrap();
    preset.video.codec = VideoCodec::Hevc;
    let path = out_dir("hevc").join("hevc.mp4");
    encode(&path, &preset, &enc, 15);
    if tool("ffprobe") {
        let p = ffprobe(&path, &["-show_streams"]);
        assert_eq!(p["streams"][0]["codec_name"], "hevc");
    }
    let _ = std::fs::remove_file(&path);
}

#[test]
fn zero_copy_texture_input() {
    let _mf = mf_lock();
    use windows::Win32::Graphics::Direct3D11::*;
    use windows::Win32::Graphics::Dxgi::Common::*;
    let Some(enc) = enumerate_encoders(VideoCodec::H264)
        .unwrap()
        .into_iter()
        .find(|e| e.hardware)
    else {
        eprintln!("SKIP: no hardware H.264 encoder");
        return;
    };
    let mut preset = Preset::builtin_by_id("youtube-1080p30").unwrap();
    preset.audio = None;
    let path = out_dir("texture").join("texture.mp4");
    let mut ex = Exporter::new(
        &path,
        &preset,
        ExportOptions {
            encoder: Some(enc),
            ..Default::default()
        },
    )
    .unwrap();
    let device = manager_device(ex.device_manager().unwrap()).unwrap();
    let (w, h) = (preset.width, preset.height);
    let desc = D3D11_TEXTURE2D_DESC {
        Width: w,
        Height: h,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_NV12,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        ..Default::default()
    };
    for n in 0..30 {
        let frame = pattern(w as usize, h as usize, n);
        let init = D3D11_SUBRESOURCE_DATA {
            pSysMem: frame.as_ptr() as _,
            SysMemPitch: w,
            SysMemSlicePitch: 0,
        };
        let mut tex = None;
        unsafe { device.CreateTexture2D(&desc, Some(&init), Some(&mut tex)) }.unwrap();
        ex.push_video_texture(&tex.unwrap(), 0).unwrap();
    }
    ex.finish().unwrap();
    if tool("ffprobe") {
        let bad = conformance(&path, &preset, 30);
        assert!(bad.is_empty(), "{bad:?}");
    }
    let _ = std::fs::remove_file(&path);
}

#[test]
fn cancel_and_error_remove_partial_file() {
    let _mf = mf_lock();
    let preset = Preset::builtin_by_id("tiktok-1080x1920").unwrap();
    let dir = out_dir("cancel");
    let cancel = CancelToken::default();
    let path = dir.join("cancelled.mp4");
    let mut ex = Exporter::new(
        &path,
        &preset,
        ExportOptions {
            cancel: cancel.clone(),
            ..Default::default()
        },
    )
    .unwrap();
    let frame = pattern(preset.width as usize, preset.height as usize, 0);
    for _ in 0..5 {
        ex.push_video_nv12(&frame).unwrap();
        ex.push_audio(&audio_frame(&preset, 0)).unwrap();
    }
    assert!(path.exists());
    cancel.cancel();
    assert!(matches!(
        ex.push_video_nv12(&frame),
        Err(ExportError::Cancelled)
    ));
    drop(ex);
    assert!(!path.exists(), "cancelled export left a file");

    let path = dir.join("errored.mp4");
    let mut ex = Exporter::new(&path, &preset, ExportOptions::default()).unwrap();
    assert!(matches!(
        ex.push_video_nv12(&[0; 10]),
        Err(ExportError::InvalidInput(_))
    ));
    drop(ex);
    assert!(!path.exists(), "failed export left a file");
}

/// A-QUAL-01/02 + A-PERF-03/04 on a 5 s synthetic pattern (milestone only, slow).
#[test]
#[ignore]
fn quality_and_speed_1080p_4k() {
    let _mf = mf_lock();
    if !tool("ffmpeg") || !tool("ffprobe") {
        eprintln!("SKIP: ffmpeg/ffprobe not on PATH");
        return;
    }
    let mut failures = Vec::new();
    for id in ["master-1080p", "master-4k"] {
        let preset = Preset::builtin_by_id(id).unwrap();
        let frames = 150;
        let secs = preset.frame_time_hns(frames) as f64 / 1e7;
        let dir = out_dir("quality");
        for (i, enc) in h264_encoders().iter().enumerate() {
            let path = dir.join(format!("{id}-enc{i}.mp4"));
            let (spent, used) = encode(&path, &preset, enc, frames);
            let rt = secs / spent.as_secs_f64();
            let mut bad = conformance(&path, &preset, frames);
            let q = vmaf(&path, &preset, frames);
            if let Some(q) = &q {
                if q.mean < 93.0 || q.p1 < 85.0 || q.ssim < 0.97 {
                    bad.push("quality below A-QUAL-01/02".into());
                }
                println!(
                    "{id} {used}: {rt:.2}x realtime, VMAF mean {:.2} p1 {:.2}, SSIM {:.4}, {} KiB",
                    q.mean,
                    q.p1,
                    q.ssim,
                    std::fs::metadata(&path).unwrap().len() / 1024
                );
            }
            // A-PERF-03 (1080p >= 2x) / A-PERF-04 (4K on QSV >= 0.75x): hardware only.
            let min_rt = if preset.width > 1920 { 0.75 } else { 2.0 };
            if enc.hardware && rt < min_rt {
                bad.push(format!("{rt:.2}x realtime < {min_rt}x"));
            }
            if !bad.is_empty() {
                failures.push(format!("{id} {}: {bad:?}", enc.name));
            }
            let _ = std::fs::remove_file(&path);
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}
