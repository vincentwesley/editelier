//! AV1 + Opus export through the LGPL FFmpeg helper (`editelier_export::ffmpeg`), checked with
//! the system ffprobe/ffmpeg oracle (test-only; never shipped). Conformance + cancel run by
//! default (skip without a helper that has libsvtav1, or without ffprobe). Quality + speed
//! (A-QUAL-01 thresholds at the High AV1 preset, 60 s 1080p speed) is milestone-only:
//! `cargo test -p editelier-export --release --test ffmpeg_export -- --ignored --nocapture`.

mod common;
use common::*;

use editelier_export::ffmpeg::FfmpegExporter;
use editelier_export::{CancelToken, ExportError, Preset};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

/// `EDITELIER_FFMPEG_DIR`, else the repo's shipped build; `None` (skip) without libsvtav1.
fn helper() -> Option<PathBuf> {
    let dir = std::env::var_os("EDITELIER_FFMPEG_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../third_party/ffmpeg-lgpl/bin")
        });
    let exe = dir.join(format!("ffmpeg{}", std::env::consts::EXE_SUFFIX));
    let out = Command::new(&exe)
        .args(["-hide_banner", "-encoders"])
        .output()
        .ok()?;
    let list = String::from_utf8_lossy(&out.stdout);
    if list.contains("libsvtav1") && list.contains("libopus") {
        Some(exe)
    } else {
        eprintln!("SKIP: {} has no libsvtav1/libopus", exe.display());
        None
    }
}

fn tone(preset: &Preset, frames: u64) -> Vec<f32> {
    (0..frames).flat_map(|n| audio_frame(preset, n)).collect()
}

/// Encodes `frames` of the pattern; returns wall seconds.
fn encode(ffmpeg: &Path, path: &Path, preset: &Preset, frames: u64) -> f64 {
    let (w, h) = (preset.width as usize, preset.height as usize);
    let audio = tone(preset, frames);
    let t = Instant::now();
    let mut ex =
        FfmpegExporter::new(ffmpeg, path, preset, Some(&audio), CancelToken::default()).unwrap();
    // Generate ahead on another thread so the wall time is the encoder's.
    let (tx, rx) = std::sync::mpsc::sync_channel(4);
    let gen_ = std::thread::spawn(move || {
        for n in 0..frames {
            if tx.send(pattern(w, h, n)).is_err() {
                break;
            }
        }
    });
    for f in rx {
        ex.push_video_nv12(&f).unwrap();
    }
    gen_.join().unwrap();
    assert_eq!(ex.finish().unwrap(), frames);
    t.elapsed().as_secs_f64()
}

/// A-QUAL-07 AV1 rows. Returns problems instead of panicking.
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
    check(
        v["codec_name"] == "av1",
        format!("codec {}", v["codec_name"]),
    );
    check(v["width"] == preset.width, format!("width {}", v["width"]));
    check(
        v["height"] == preset.height,
        format!("height {}", v["height"]),
    );
    let fps = format!("{}/{}", preset.fps_num, preset.fps_den);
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
    let want = preset.frame_time_hns(frames) as f64 / 1e7;
    let dur: f64 = v["duration"].as_str().unwrap_or("nan").parse().unwrap();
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
    match streams.iter().find(|s| s["codec_type"] == "audio") {
        Some(a) => {
            check(
                a["codec_name"] == "opus",
                format!("audio {}", a["codec_name"]),
            );
            check(
                a["sample_rate"] == "48000",
                format!("rate {}", a["sample_rate"]),
            );
            check(a["channels"] == 2, format!("channels {}", a["channels"]));
            let ad: f64 = a["duration"].as_str().unwrap_or("nan").parse().unwrap();
            check((ad - want).abs() < 0.03, format!("audio duration {ad}"));
        }
        None => check(false, "no audio stream".into()),
    }
    let (boxes, elst) = mp4_layout(path);
    let pos = |k: &str| boxes.iter().position(|b| b == k);
    check(
        pos("moov") < pos("mdat"),
        format!("moov after mdat: {boxes:?}"),
    );
    check(!elst, "edit list (elst) present".into());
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
    check(
        keys.first() == Some(&0.0),
        format!("first key {:?}", keys.first()),
    );
    let mut gaps: Vec<f64> = keys.windows(2).map(|w| w[1] - w[0]).collect();
    gaps.push(want - keys.last().copied().unwrap_or(0.0));
    let max_gap = gaps.iter().copied().fold(0.0, f64::max);
    check(max_gap <= 2.0 + 1e-6, format!("keyframe gap {max_gap:.2}s"));
    bad
}

#[test]
fn av1_opus_mp4_is_conformant() {
    let Some(ff) = helper() else { return };
    if !tool("ffprobe") {
        return eprintln!("SKIP: ffprobe not on PATH");
    }
    let preset = Preset::builtin_by_id("youtube-av1-1080p").unwrap();
    let path = out_dir("av1").join("conformance.mp4");
    let secs = encode(&ff, &path, &preset, 150);
    let bad = conformance(&path, &preset, 150);
    println!("youtube-av1-1080p 5 s in {secs:.1} s: {bad:?}");
    assert!(bad.is_empty(), "{bad:?}");
    let _ = std::fs::remove_file(&path);
}

#[test]
fn av1_cancel_and_error_remove_partial_files() {
    let Some(ff) = helper() else { return };
    let mut preset = Preset::builtin_by_id("youtube-av1-1080p").unwrap();
    (preset.width, preset.height) = (320, 180);
    let dir = out_dir("av1-cancel");
    let path = dir.join("cancelled.mp4");
    let audio = tone(&preset, 30);
    let cancel = CancelToken::default();
    let mut ex = FfmpegExporter::new(&ff, &path, &preset, Some(&audio), cancel.clone()).unwrap();
    let tmp = dir.join("cancelled.mp4.audio.f32");
    assert!(tmp.is_file(), "mix written beside the output");
    for n in 0..10 {
        ex.push_video_nv12(&pattern(320, 180, n)).unwrap();
    }
    cancel.cancel();
    assert!(matches!(
        ex.push_video_nv12(&pattern(320, 180, 10)),
        Err(ExportError::Cancelled)
    ));
    drop(ex);
    assert!(!path.exists() && !tmp.exists(), "cancel left files");

    let path = dir.join("errored.mp4");
    let mut ex = FfmpegExporter::new(&ff, &path, &preset, None, CancelToken::default()).unwrap();
    assert!(matches!(
        ex.push_video_nv12(&[0; 10]),
        Err(ExportError::InvalidInput(_))
    ));
    drop(ex);
    assert!(!path.exists(), "failed export left a file");

    // The output is claimed up front: a missing folder fails before the helper starts, and an
    // existing file is never touched.
    let path = dir.join("missing").join("helper-failed.mp4");
    let res = FfmpegExporter::new(&ff, &path, &preset, None, CancelToken::default());
    assert!(matches!(res, Err(ExportError::Io(_))) && !path.exists());
    let path = dir.join("taken.mp4");
    std::fs::write(&path, b"keep").unwrap();
    let res = FfmpegExporter::new(&ff, &path, &preset, None, CancelToken::default());
    assert!(matches!(res, Err(ExportError::Io(_))));
    assert_eq!(std::fs::read(&path).unwrap(), b"keep");

    // A helper failure surfaces its error line (ffprobe stands in: it refuses ffmpeg's options).
    let path = dir.join("helper-failed.mp4");
    let _ = std::fs::remove_file(&path);
    let probe = ff.with_file_name(format!("ffprobe{}", std::env::consts::EXE_SUFFIX));
    let mut ex = FfmpegExporter::new(&probe, &path, &preset, None, CancelToken::default()).unwrap();
    let frame = pattern(320, 180, 0);
    let res = (0..30)
        .try_for_each(|_| ex.push_video_nv12(&frame))
        .and_then(|_| ex.finish().map(drop));
    let Err(ExportError::Helper(msg)) = res else {
        panic!("{res:?}")
    };
    println!("helper error: {msg}");
    assert!(!msg.is_empty() && !path.exists());
}

/// A-QUAL-01 thresholds at the High AV1 preset (5 s pattern vs the lossless pattern) and the
/// 1080p 60 s export speed of both AV1 presets (reported, no budget yet).
#[test]
#[ignore]
fn av1_quality_and_speed_1080p() {
    let Some(ff) = helper() else { return };
    if !tool("ffmpeg") || !tool("ffprobe") {
        return eprintln!("SKIP: ffmpeg/ffprobe not on PATH");
    }
    let dir = out_dir("av1-quality");
    let preset = Preset::builtin_by_id("master-av1").unwrap();
    let path = dir.join("master-av1.mp4");
    encode(&ff, &path, &preset, 150);
    let mut bad = conformance(&path, &preset, 150);
    if let Some(q) = vmaf(&path, &preset, 150) {
        println!(
            "master-av1: VMAF mean {:.2} p1 {:.2}, SSIM {:.4}, {} KiB",
            q.mean,
            q.p1,
            q.ssim,
            std::fs::metadata(&path).unwrap().len() / 1024
        );
        if q.mean < 93.0 || q.p1 < 85.0 || q.ssim < 0.97 {
            bad.push("quality below A-QUAL-01".into());
        }
    }
    let _ = std::fs::remove_file(&path);
    for id in ["master-av1", "youtube-av1-1080p"] {
        let preset = Preset::builtin_by_id(id).unwrap();
        let path = dir.join(format!("{id}-60s.mp4"));
        let frames = 1800;
        let secs = encode(&ff, &path, &preset, frames);
        println!(
            "SPEED {id} 1080p30 60 s: {secs:.1} s = {:.2}x realtime, {} KiB",
            60.0 / secs,
            std::fs::metadata(&path).unwrap().len() / 1024
        );
        let _ = std::fs::remove_file(&path);
    }
    assert!(bad.is_empty(), "{bad:?}");
}
