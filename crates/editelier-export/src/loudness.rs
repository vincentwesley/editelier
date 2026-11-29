//! Integrated loudness + true peak (EBU R128 / BS.1770 via the MIT `ebur128` crate) and
//! the gain needed to hit a target (D6). The caller applies the gain and, when
//! `needs_limiter` is set, a true-peak limiter.

use crate::{AUDIO_CHANNELS, AUDIO_SAMPLE_RATE, ExportError, LoudnessTarget};
use ebur128::{EbuR128, Mode};

/// Social preset: -14 LUFS / -1 dBTP (a convention, not a published platform spec).
pub const SOCIAL: LoudnessTarget = LoudnessTarget {
    target_lufs: -14.0,
    true_peak_dbtp: -1.0,
};

/// Broadcast preset: EBU R 128, -23 LUFS / -1 dBTP.
pub const BROADCAST: LoudnessTarget = LoudnessTarget {
    target_lufs: -23.0,
    true_peak_dbtp: -1.0,
};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LoudnessReport {
    pub integrated_lufs: f64,
    pub true_peak_dbtp: f64,
    /// Gain that moves integrated loudness to the target.
    pub gain_db: f64,
    /// True peak after `gain_db` would exceed the ceiling.
    pub needs_limiter: bool,
}

/// Measure 48 kHz stereo f32 interleaved audio. Silence yields 0 dB gain.
pub fn measure(samples: &[f32], target: LoudnessTarget) -> Result<LoudnessReport, ExportError> {
    let err = |e: ebur128::Error| ExportError::Media(format!("ebur128: {e:?}"));
    let mut m =
        EbuR128::new(AUDIO_CHANNELS, AUDIO_SAMPLE_RATE, Mode::I | Mode::TRUE_PEAK).map_err(err)?;
    m.add_frames_f32(samples).map_err(err)?;
    let integrated = m.loudness_global().map_err(err)?;
    let peak = (0..AUDIO_CHANNELS)
        .map(|c| m.true_peak(c))
        .collect::<Result<Vec<_>, _>>()
        .map_err(err)?
        .into_iter()
        .fold(0.0f64, f64::max);
    let tp_db = to_db(peak);
    let gain_db = if integrated.is_finite() {
        target.target_lufs - integrated
    } else {
        0.0
    };
    Ok(LoudnessReport {
        integrated_lufs: integrated,
        true_peak_dbtp: tp_db,
        gain_db,
        needs_limiter: tp_db + gain_db > target.true_peak_dbtp,
    })
}

/// Live meter for one stereo 48 kHz signal: momentary (400 ms) and short-term (3 s) loudness
/// plus the true peak of the last [`add`](Self::add). Feed it off the audio callback (R07 §5).
pub struct LiveMeter(EbuR128);

impl LiveMeter {
    pub fn new() -> Result<Self, ExportError> {
        EbuR128::new(
            AUDIO_CHANNELS,
            AUDIO_SAMPLE_RATE,
            Mode::M | Mode::S | Mode::TRUE_PEAK,
        )
        .map(Self)
        .map_err(|e| ExportError::Media(format!("ebur128: {e:?}")))
    }

    /// Adds stereo interleaved frames; returns their true peak in dBTP (-inf for silence).
    pub fn add(&mut self, samples: &[f32]) -> f64 {
        if self.0.add_frames_f32(samples).is_err() {
            return f64::NEG_INFINITY;
        }
        let peak = (0..AUDIO_CHANNELS)
            .filter_map(|c| self.0.prev_true_peak(c).ok())
            .fold(0.0f64, f64::max);
        to_db(peak)
    }

    /// Momentary and short-term loudness in LUFS (-inf until there is signal).
    pub fn loudness(&self) -> (f64, f64) {
        let v = |r: Result<f64, ebur128::Error>| r.unwrap_or(f64::NEG_INFINITY);
        (
            v(self.0.loudness_momentary()),
            v(self.0.loudness_shortterm()),
        )
    }

    /// Forget the history (after a seek).
    pub fn reset(&mut self) {
        self.0.reset();
    }
}

fn to_db(peak: f64) -> f64 {
    if peak > 0.0 {
        20.0 * peak.log10()
    } else {
        f64::NEG_INFINITY
    }
}

/// Linear factor for a gain in dB.
pub fn db_to_linear(db: f64) -> f32 {
    10f64.powf(db / 20.0) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(amp: f32, secs: usize) -> Vec<f32> {
        (0..AUDIO_SAMPLE_RATE as usize * secs)
            .flat_map(|i| {
                let s = amp * (i as f32 * 1000.0 * std::f32::consts::TAU / 48_000.0).sin();
                [s, s]
            })
            .collect()
    }

    #[test]
    fn gain_hits_target() {
        let quiet = sine(0.05, 5);
        let r = measure(&quiet, SOCIAL).unwrap();
        assert!(r.gain_db > 0.0);
        assert!(!r.needs_limiter);
        let g = db_to_linear(r.gain_db);
        let fixed: Vec<f32> = quiet.iter().map(|s| s * g).collect();
        let after = measure(&fixed, SOCIAL).unwrap();
        assert!((after.integrated_lufs + 14.0).abs() < 0.1, "{after:?}");
        assert!(after.true_peak_dbtp <= -1.0, "{after:?}");
    }

    #[test]
    fn loud_peaky_audio_flags_limiter() {
        // Full-scale sine is about -3 LUFS: gain is negative, no limiter needed.
        let r = measure(&sine(1.0, 3), SOCIAL).unwrap();
        assert!(r.gain_db < -5.0 && !r.needs_limiter);
        // Quiet sine with one full-scale spike: raising it would clip.
        let mut s = sine(0.02, 5);
        s[1000] = 1.0;
        assert!(measure(&s, SOCIAL).unwrap().needs_limiter);
    }

    #[test]
    fn live_meter_matches_integrated_on_a_steady_tone() {
        // 1 kHz sine at about -20 LUFS: momentary and short-term settle on the integrated value.
        let tone = sine(0.1, 4);
        let i = measure(&tone, BROADCAST).unwrap().integrated_lufs;
        let mut m = LiveMeter::new().unwrap();
        let mut tp = f64::NEG_INFINITY;
        for block in tone.chunks(960) {
            tp = tp.max(m.add(block));
        }
        let (mom, short) = m.loudness();
        assert!(
            (mom - i).abs() <= 0.5 && (short - i).abs() <= 0.5,
            "{mom} {short} {i}"
        );
        assert!((tp - 20.0 * 0.1f64.log10()).abs() < 0.3, "{tp}");
        m.reset();
        assert_eq!(m.loudness().0, f64::NEG_INFINITY);
    }

    #[test]
    fn silence_is_unchanged() {
        let r = measure(&vec![0.0; 96_000], SOCIAL).unwrap();
        assert_eq!(r.gain_db, 0.0);
    }
}
