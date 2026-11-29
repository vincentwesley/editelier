//! Encode-stage dispatch for [`crate::export::run`]: Media Foundation for H.264/HEVC + AAC
//! (D3), or the LGPL FFmpeg helper for royalty-free AV1 + Opus (SVT-AV1 + libopus, D26).
//! The helper gets CPU NV12 frames on stdin and the whole mix up front.

use editelier_export::ffmpeg::{ENCODER_NAME, FfmpegExporter};
use editelier_export::win::Exporter;
use editelier_export::{ExportError, VideoCodec};

pub enum Sink {
    Mf(Exporter),
    Ffmpeg(FfmpegExporter),
}

/// True when the preset's codec is encoded by the FFmpeg helper, not an MFT.
pub fn uses_helper(codec: VideoCodec) -> bool {
    codec == VideoCodec::Av1
}

impl Sink {
    pub fn push_nv12(&mut self, nv12: &[u8]) -> Result<(), ExportError> {
        match self {
            Sink::Mf(e) => e.push_video_nv12(nv12),
            Sink::Ffmpeg(e) => e.push_video_nv12(nv12),
        }
    }

    /// Frames written and the encoder's name.
    pub fn finish(self) -> Result<(u64, String), ExportError> {
        match self {
            Sink::Mf(e) => e.finish().map(|s| (s.frames, s.encoder_name)),
            Sink::Ffmpeg(e) => e.finish().map(|n| (n, ENCODER_NAME.into())),
        }
    }
}
