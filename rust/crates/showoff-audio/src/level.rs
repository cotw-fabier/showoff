//! Level metering in dBFS.

use crate::pcm::PcmFormat;

/// The level reported for silence. A finite floor, because levels travel as
/// JSON (`record.levels`) and JSON has no infinity.
pub const SILENCE_DBFS: f32 = -120.0;

/// Converts a linear amplitude (1.0 = full scale) to dBFS, floored at
/// [`SILENCE_DBFS`].
pub fn amplitude_to_dbfs(a: f32) -> f32 {
    if a.is_nan() || a <= 0.0 {
        return SILENCE_DBFS;
    }
    (20.0 * a.log10()).max(SILENCE_DBFS)
}

/// Peak level of float samples in dBFS (0.0 = full scale), floored at
/// [`SILENCE_DBFS`]. Samples above full scale give positive values.
pub fn level_dbfs(samples: &[f32]) -> f32 {
    amplitude_to_dbfs(samples.iter().fold(0f32, |m, s| m.max(s.abs())))
}

/// Peak level of 16-bit integer samples in dBFS.
pub fn level_dbfs_i16(samples: &[i16]) -> f32 {
    let peak = samples
        .iter()
        .map(|s| (*s as i32).unsigned_abs())
        .max()
        .unwrap_or(0);
    amplitude_to_dbfs(peak as f32 / 32_768.0)
}

/// Peak level of 32-bit integer samples (full scale 2^31) in dBFS.
pub fn level_dbfs_i32(samples: &[i32]) -> f32 {
    let peak = samples.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0);
    amplitude_to_dbfs(peak as f32 / 2_147_483_648.0)
}

/// Peak level of raw PCM buffers in any [`PcmFormat`] (one interleaved
/// buffer, or one per channel), over every channel.
pub fn level_dbfs_pcm(format: &PcmFormat, buffers: &[&[u8]]) -> f32 {
    amplitude_to_dbfs(format.peak(buffers))
}

/// RMS level of float samples in dBFS (a full-scale sine reads -3.01).
pub fn rms_dbfs(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return SILENCE_DBFS;
    }
    let sum: f64 = samples.iter().map(|s| (*s as f64) * (*s as f64)).sum();
    amplitude_to_dbfs((sum / samples.len() as f64).sqrt() as f32)
}

/// Holds the peak between reads, for a meter polled at its own rate (the
/// recorder reads it about 15 times a second for `record.levels`).
#[derive(Clone, Debug, Default)]
pub struct PeakMeter {
    peak: f32,
    seen: bool,
}

impl PeakMeter {
    /// An empty meter.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a linear peak (for example [`PcmFormat::peak`]).
    pub fn push_amplitude(&mut self, a: f32) {
        if a.is_finite() {
            self.peak = self.peak.max(a.abs());
        }
        self.seen = true;
    }

    /// Adds float samples.
    pub fn push(&mut self, samples: &[f32]) {
        let a = samples.iter().fold(0f32, |m, s| m.max(s.abs()));
        self.push_amplitude(a);
    }

    /// The peak since the last read in dBFS and resets, or `None` if nothing
    /// arrived since (the source is silent in the sense of absent, which
    /// the HUD shows differently from quiet).
    pub fn take_dbfs(&mut self) -> Option<f32> {
        if !self.seen {
            return None;
        }
        let v = amplitude_to_dbfs(self.peak);
        self.peak = 0.0;
        self.seen = false;
        Some(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.01
    }

    #[test]
    fn levels() {
        assert_eq!(level_dbfs(&[]), SILENCE_DBFS);
        assert_eq!(level_dbfs(&[0.0; 64]), SILENCE_DBFS);
        assert!(close(level_dbfs(&[0.0, -1.0, 0.5]), 0.0));
        assert!(close(level_dbfs(&[0.5]), -6.02));
        assert!(close(level_dbfs(&[0.1]), -20.0));
        assert!(close(level_dbfs_i16(&[i16::MIN]), 0.0));
        assert!(close(level_dbfs_i16(&[16_384]), -6.02));
        assert!(close(level_dbfs_i32(&[i32::MIN / 2]), -6.02));
        assert_eq!(level_dbfs(&[1e-9]), SILENCE_DBFS);
        assert_eq!(level_dbfs(&[f32::NAN]), SILENCE_DBFS);
    }

    #[test]
    fn pcm_level_matches_float() {
        let f = PcmFormat::i16(48_000.0, 2);
        let b: Vec<u8> = [0i16, 16_384, -8_192, 0]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        assert!(close(level_dbfs_pcm(&f, &[&b]), -6.02));
    }

    #[test]
    fn rms_of_sine() {
        let s: Vec<f32> = (0..48_000)
            .map(|i| (i as f32 * 2.0 * std::f32::consts::PI * 1000.0 / 48_000.0).sin())
            .collect();
        assert!(close(rms_dbfs(&s), -3.01));
    }

    #[test]
    fn peak_meter_holds_and_resets() {
        let mut m = PeakMeter::new();
        assert_eq!(m.take_dbfs(), None);
        m.push(&[0.1]);
        m.push(&[0.5]);
        m.push(&[0.2]);
        assert!(m.take_dbfs().is_some_and(|v| close(v, -6.02)));
        assert_eq!(m.take_dbfs(), None);
        m.push(&[0.0]);
        assert_eq!(m.take_dbfs(), Some(SILENCE_DBFS));
    }
}
