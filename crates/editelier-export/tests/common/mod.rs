//! Shared by the export integration tests: synthetic NV12 pattern + tone, ffprobe/libvmaf
//! oracle (system ffmpeg on PATH, test-only, never shipped), MP4 box layout.
#![allow(dead_code)]

use editelier_export::Preset;
use serde_json::Value;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub fn tool(name: &str) -> bool {
    Command::new(name)
        .arg("-version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

pub fn out_dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir()
        .join("editelier-export-tests")
        .join(name);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Moving diagonal gradient + chroma ramps + a 16-bit binary frame counter (top-left).
pub fn pattern(w: usize, h: usize, frame: u64) -> Vec<u8> {
    let mut f = vec![0u8; w * h * 3 / 2];
    let (y, uv) = f.split_at_mut(w * h);
    let shift = frame as usize * 6;
    for row in 0..h {
        for (x, px) in y[row * w..(row + 1) * w].iter_mut().enumerate() {
            *px = (16 + ((x + row / 2 + shift) % 440).abs_diff(220) * 219 / 220) as u8;
        }
    }
    let block = (w / 40).max(8);
    for bit in 0..16 {
        let on = (frame >> bit) & 1 == 1;
        for row in block..2 * block {
            let x0 = block + bit * block * 3 / 2;
            y[row * w + x0..row * w + x0 + block].fill(if on { 235 } else { 16 });
        }
    }
    for row in 0..h / 2 {
        for cx in 0..w / 2 {
            let o = row * w + cx * 2;
            uv[o] = 128 + ((cx + shift / 2) % 96) as u8 - 48;
            uv[o + 1] = 128 + (row % 96) as u8 - 48;
        }
    }
    f
}

pub fn audio_frame(preset: &Preset, n: u64) -> Vec<f32> {
    let s0 = (preset.frame_time_hns(n) as u128 * 48_000 / 10_000_000) as u64;
    let s1 = (preset.frame_time_hns(n + 1) as u128 * 48_000 / 10_000_000) as u64;
    (s0..s1)
        .flat_map(|i| {
            let v = 0.1 * (i as f32 * 440.0 * std::f32::consts::TAU / 48_000.0).sin();
            [v, v]
        })
        .collect()
}

pub fn ffprobe(path: &Path, args: &[&str]) -> Value {
    let out = Command::new("ffprobe")
        .args(["-v", "error", "-of", "json"])
        .args(args)
        .arg(path)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

/// Top-level box order + edit-list presence, read straight from the file.
pub fn mp4_layout(path: &Path) -> (Vec<String>, bool) {
    let data = std::fs::read(path).unwrap();
    let (mut boxes, mut elst, mut i) = (Vec::new(), false, 0usize);
    while i + 8 <= data.len() {
        let mut size = u32::from_be_bytes(data[i..i + 4].try_into().unwrap()) as usize;
        let kind = String::from_utf8_lossy(&data[i + 4..i + 8]).to_string();
        if size == 1 {
            size = u64::from_be_bytes(data[i + 8..i + 16].try_into().unwrap()) as usize;
        } else if size == 0 {
            size = data.len() - i;
        }
        if kind == "moov" {
            elst = data[i..i + size].windows(4).any(|w| w == b"elst");
        }
        boxes.push(kind);
        i += size.max(8);
    }
    (boxes, elst)
}

pub struct Vmaf {
    pub mean: f64,
    pub p1: f64,
    pub ssim: f64,
}

/// VMAF (vmaf_v0.6.1) + float_ssim of `path` vs the regenerated lossless pattern.
pub fn vmaf(path: &Path, preset: &Preset, frames: u64) -> Option<Vmaf> {
    let filters = Command::new("ffmpeg")
        .args(["-hide_banner", "-filters"])
        .output()
        .ok()?;
    if !String::from_utf8_lossy(&filters.stdout).contains("libvmaf") {
        eprintln!("SKIP VMAF: this ffmpeg has no libvmaf");
        return None;
    }
    let dir = path.parent().unwrap();
    let log = format!("{}.vmaf.json", path.file_stem().unwrap().to_string_lossy());
    let (w, h) = (preset.width as usize, preset.height as usize);
    let mut child = Command::new("ffmpeg")
        .current_dir(dir)
        .args(["-hide_banner", "-v", "error", "-y", "-i"])
        .arg(path.file_name().unwrap())
        .args(["-f", "rawvideo", "-pix_fmt", "nv12", "-s", &format!("{w}x{h}")])
        .args(["-r", &format!("{}/{}", preset.fps_num, preset.fps_den), "-i", "-"])
        .arg("-lavfi")
        .arg(format!(
            // Tag the raw reference like the export (else ffmpeg range-converts it) and
            // pair frames by index (the inputs have different timebases).
            "[0:v]format=yuv420p,settb=1,setpts=N[d];\
             [1:v]setparams=range=tv:colorspace=bt709:color_primaries=bt709:color_trc=bt709,\
             format=yuv420p,settb=1,setpts=N[r];\
             [d][r]libvmaf=model=version=vmaf_v0.6.1:feature=name=float_ssim:log_fmt=json:log_path={log}:n_threads=8"
        ))
        .args(["-f", "null", "-"])
        .stdin(Stdio::piped())
        .spawn()
        .ok()?;
    let mut stdin = child.stdin.take().unwrap();
    let writer = std::thread::spawn(move || {
        for n in 0..frames {
            if stdin.write_all(&pattern(w, h, n)).is_err() {
                break;
            }
        }
    });
    let status = child.wait().unwrap();
    writer.join().unwrap();
    assert!(status.success(), "ffmpeg libvmaf failed");
    let json: Value = serde_json::from_slice(&std::fs::read(dir.join(&log)).unwrap()).unwrap();
    let _ = std::fs::remove_file(dir.join(&log));
    let mut per_frame: Vec<f64> = json["frames"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["metrics"]["vmaf"].as_f64().unwrap())
        .collect();
    assert_eq!(per_frame.len() as u64, frames, "VMAF frame count");
    per_frame.sort_by(f64::total_cmp);
    Some(Vmaf {
        mean: json["pooled_metrics"]["vmaf"]["mean"].as_f64().unwrap(),
        p1: per_frame[per_frame.len() / 100],
        ssim: json["pooled_metrics"]["float_ssim"]["mean"]
            .as_f64()
            .unwrap(),
    })
}
