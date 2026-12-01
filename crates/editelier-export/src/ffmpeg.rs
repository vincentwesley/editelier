//! AV1 + Opus export through the LGPL FFmpeg helper (`ffmpeg.exe`, D3, D26): NV12 frames go to
//! its stdin, the whole mix goes first to a temporary f32le file beside the output, and the
//! helper encodes SVT-AV1 (`libsvtav1`) + `libopus` into MP4 (faststart, no edit list) or WebM
//! (by extension). Inputs are restricted to `file,pipe`. Cancel, error or drop without
//! [`FfmpegExporter::finish`] kills the helper and deletes the partial file.

use crate::{AUDIO_CHANNELS, AUDIO_SAMPLE_RATE, CancelToken, ExportError, Preset, RateControl};
use std::ffi::OsString;
use std::io::{BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::thread::JoinHandle;

type Result<T> = std::result::Result<T, ExportError>;

/// Encoder name reported to the UI.
pub const ENCODER_NAME: &str = "SVT-AV1 + Opus (FFmpeg helper)";

pub struct FfmpegExporter {
    child: Child,
    stdin: Option<BufWriter<ChildStdin>>,
    stderr: Option<JoinHandle<String>>,
    path: PathBuf,
    audio_tmp: Option<PathBuf>,
    frame_len: usize,
    frames: u64,
    cancel: CancelToken,
    done: bool,
}

/// Helper arguments for `preset` writing `out`, with the mix in `audio` (f32le 48 kHz stereo).
pub fn args(preset: &Preset, out: &Path, audio: Option<&Path>) -> Result<Vec<OsString>> {
    let RateControl::Crf { crf } = preset.video.rate_control else {
        return Err(ExportError::InvalidInput(
            "AV1 export needs a crf preset".into(),
        ));
    };
    let webm = out
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("webm"));
    let s = |v: &str| OsString::from(v);
    let local = ["-protocol_whitelist", "file,pipe"];
    let mut a: Vec<OsString> = ["-hide_banner", "-nostats", "-v", "error", "-y"]
        .into_iter()
        .chain(local)
        .chain(["-f", "rawvideo", "-pix_fmt", "nv12"])
        .map(s)
        .collect();
    a.extend([
        s("-s"),
        s(&format!("{}x{}", preset.width, preset.height)),
        s("-framerate"),
        s(&format!("{}/{}", preset.fps_num, preset.fps_den)),
    ]);
    // Tag the raw input (BT.709 limited, like the MF path, A-QUAL-07): the encoder takes its
    // colour from the frames, so output-side flags alone leave primaries/transfer unset.
    a.extend(
        [
            "-color_primaries",
            "bt709",
            "-color_trc",
            "bt709",
            "-colorspace",
            "bt709",
            "-color_range",
            "tv",
            "-i",
            "pipe:0",
        ]
        .map(s),
    );
    if let Some(p) = audio {
        a.extend(local.map(s));
        a.extend([
            s("-f"),
            s("f32le"),
            s("-ar"),
            s(&AUDIO_SAMPLE_RATE.to_string()),
            s("-ac"),
            s(&AUDIO_CHANNELS.to_string()),
            s("-i"),
            p.into(),
        ]);
    }
    a.extend(["-map", "0:v"].map(s));
    if audio.is_some() {
        a.extend(["-map", "1:a"].map(s));
    }
    a.extend([
        s("-c:v"),
        s("libsvtav1"),
        s("-preset"),
        s(&preset.video.speed.unwrap_or(10).to_string()),
        s("-crf"),
        s(&crf.to_string()),
        s("-g"),
        s(&preset.gop_frames().to_string()),
        s("-pix_fmt"),
        s("yuv420p"),
    ]);
    if let (Some(_), Some(au)) = (audio, &preset.audio) {
        a.extend([
            s("-c:a"),
            s("libopus"),
            s("-b:a"),
            s(&format!("{}k", au.bitrate_kbps)),
        ]);
    }
    if webm {
        a.extend(["-f", "webm"].map(s));
    } else {
        // YouTube asks for moov first and no edit lists (Opus pre-skip lives in dOps).
        a.extend(["-f", "mp4", "-movflags", "+faststart", "-use_editlist", "0"].map(s));
    }
    a.push(out.into());
    Ok(a)
}

impl FfmpegExporter {
    /// Starts the helper. `audio` is the whole mix (f32 interleaved stereo 48 kHz), or `None`
    /// for a silent file; it is ignored when the preset has no audio.
    pub fn new(
        ffmpeg: &Path,
        path: &Path,
        preset: &Preset,
        audio: Option<&[f32]>,
        cancel: CancelToken,
    ) -> Result<Self> {
        preset.validate()?;
        // Never overwrite: the helper runs with -y over this, our own empty file, which goes
        // again if the helper doesn't start.
        crate::claim_output(path)?;
        Self::start(ffmpeg, path, preset, audio, cancel).inspect_err(|_| {
            let _ = std::fs::remove_file(path);
        })
    }

    fn start(
        ffmpeg: &Path,
        path: &Path,
        preset: &Preset,
        audio: Option<&[f32]>,
        cancel: CancelToken,
    ) -> Result<Self> {
        let audio = audio.filter(|_| preset.audio.is_some());
        let audio_tmp = match audio {
            Some(samples) => {
                if !samples.len().is_multiple_of(AUDIO_CHANNELS as usize) {
                    return Err(ExportError::InvalidInput("audio must be stereo".into()));
                }
                let mut name = path.as_os_str().to_owned();
                name.push(".audio.f32");
                let tmp = PathBuf::from(name);
                let mut w = BufWriter::new(std::fs::File::create(&tmp)?);
                let res = samples
                    .iter()
                    .try_for_each(|v| w.write_all(&v.to_le_bytes()))
                    .and_then(|_| w.flush());
                if let Err(e) = res {
                    drop(w);
                    let _ = std::fs::remove_file(&tmp);
                    return Err(e.into());
                }
                Some(tmp)
            }
            None => None,
        };
        let mut cmd = Command::new(ffmpeg);
        // SVT-AV1 prints its banner to stderr whatever -v says: errors only.
        cmd.env("SVT_LOG", "1")
            .args(args(preset, path, audio_tmp.as_deref())?)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                if let Some(t) = &audio_tmp {
                    let _ = std::fs::remove_file(t);
                }
                return Err(ExportError::Helper(format!(
                    "could not run {}: {e}",
                    ffmpeg.display()
                )));
            }
        };
        let mut err = child.stderr.take().expect("piped");
        let stderr = std::thread::spawn(move || {
            let mut s = String::new();
            let _ = err.read_to_string(&mut s);
            s
        });
        Ok(Self {
            stdin: child
                .stdin
                .take()
                .map(|s| BufWriter::with_capacity(1 << 20, s)),
            child,
            stderr: Some(stderr),
            path: path.to_owned(),
            audio_tmp,
            frame_len: preset.width as usize * preset.height as usize * 3 / 2,
            frames: 0,
            cancel,
            done: false,
        })
    }

    /// One tightly packed NV12 frame (BT.709 limited).
    pub fn push_video_nv12(&mut self, nv12: &[u8]) -> Result<()> {
        if self.cancel.is_cancelled() {
            return Err(ExportError::Cancelled);
        }
        if nv12.len() != self.frame_len {
            return Err(ExportError::InvalidInput(format!(
                "nv12 frame is {} bytes, expected {}",
                nv12.len(),
                self.frame_len
            )));
        }
        let stdin = self.stdin.as_mut().expect("open until finish");
        if stdin.write_all(nv12).is_err() {
            return Err(self.helper_error());
        }
        self.frames += 1;
        Ok(())
    }

    /// Closes the input, waits for the helper and returns the frame count. On error the
    /// partial file is removed.
    pub fn finish(mut self) -> Result<u64> {
        let flushed = self.stdin.take().map(|mut s| s.flush().is_ok());
        let status = self.child.wait()?;
        if flushed == Some(false) || !status.success() {
            return Err(self.helper_error());
        }
        self.done = true;
        Ok(self.frames)
    }

    fn helper_error(&mut self) -> ExportError {
        self.stdin = None;
        let _ = self.child.wait();
        let log = self
            .stderr
            .take()
            .and_then(|h| h.join().ok())
            .unwrap_or_default();
        let last = log.lines().rev().find(|l| !l.trim().is_empty());
        ExportError::Helper(
            last.unwrap_or("the encoder stopped")
                .chars()
                .take(300)
                .collect(),
        )
    }
}

impl Drop for FfmpegExporter {
    fn drop(&mut self) {
        self.stdin = None;
        if !self.done {
            let _ = self.child.kill();
        }
        let _ = self.child.wait();
        if let Some(h) = self.stderr.take() {
            let _ = h.join();
        }
        if let Some(t) = &self.audio_tmp {
            let _ = std::fs::remove_file(t);
        }
        if !self.done {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn args_are_local_only_av1_opus_mp4() {
        let p = Preset::builtin_by_id("master-av1").unwrap();
        let a: Vec<String> = args(&p, Path::new("out.mp4"), Some(Path::new("a.f32")))
            .unwrap()
            .into_iter()
            .map(|s| s.into_string().unwrap())
            .collect();
        let j = a.join(" ");
        assert_eq!(
            j.matches("-protocol_whitelist file,pipe -f").count(),
            2,
            "{j}"
        );
        for want in [
            "-c:v libsvtav1 -preset 8 -crf 24 -g 30",
            "-c:a libopus -b:a 192k",
            "-color_range tv",
            "-f mp4 -movflags +faststart -use_editlist 0 out.mp4",
        ] {
            assert!(j.contains(want), "{want} missing: {j}");
        }
        let w = args(&p, Path::new("x.WebM"), None).unwrap();
        let w: Vec<_> = w.iter().map(|s| s.to_str().unwrap()).collect();
        assert!(w.join(" ").ends_with("-f webm x.WebM"));
        assert!(!w.contains(&"libopus"));
        let h264 = Preset::builtin_by_id("master-1080p").unwrap();
        assert!(args(&h264, Path::new("o.mp4"), None).is_err());
    }
}
