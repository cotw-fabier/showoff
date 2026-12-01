//! Linear PCM formats and decoding to f32.

use crate::AudioError;

/// The layout of a linear PCM buffer, as an `AudioStreamBasicDescription`
/// describes it (Core Audio's `kAudioFormatLinearPCM`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PcmFormat {
    /// Frames per second.
    pub sample_rate: f64,
    /// Channels per frame.
    pub channels: u32,
    /// Significant bits per sample (16, 24, 32, 64).
    pub bits: u32,
    /// Bytes each sample occupies (2, 3, 4, 8). For 24-bit audio this is 3
    /// when packed and 4 when padded.
    pub bytes_per_sample: u32,
    /// IEEE float (32 or 64 bit) rather than signed integer.
    pub float: bool,
    /// One buffer holds every channel interleaved; otherwise one buffer per
    /// channel.
    pub interleaved: bool,
    /// In a padded 24-in-32 sample, the significant bits are the high ones.
    pub aligned_high: bool,
}

/// Core Audio `kAudioFormatFlag*` bits used here.
pub mod flags {
    /// `kAudioFormatFlagIsFloat`.
    pub const IS_FLOAT: u32 = 1 << 0;
    /// `kAudioFormatFlagIsBigEndian`.
    pub const IS_BIG_ENDIAN: u32 = 1 << 1;
    /// `kAudioFormatFlagIsSignedInteger`.
    pub const IS_SIGNED_INTEGER: u32 = 1 << 2;
    /// `kAudioFormatFlagIsPacked`.
    pub const IS_PACKED: u32 = 1 << 3;
    /// `kAudioFormatFlagIsAlignedHigh`.
    pub const IS_ALIGNED_HIGH: u32 = 1 << 4;
    /// `kAudioFormatFlagIsNonInterleaved`.
    pub const IS_NON_INTERLEAVED: u32 = 1 << 5;
}

impl PcmFormat {
    /// 32-bit float, interleaved.
    pub fn f32(sample_rate: f64, channels: u32) -> Self {
        Self {
            sample_rate,
            channels,
            bits: 32,
            bytes_per_sample: 4,
            float: true,
            interleaved: true,
            aligned_high: false,
        }
    }

    /// 16-bit signed integer, interleaved.
    pub fn i16(sample_rate: f64, channels: u32) -> Self {
        Self {
            bits: 16,
            bytes_per_sample: 2,
            float: false,
            ..Self::f32(sample_rate, channels)
        }
    }

    /// Builds a format from the fields of an `AudioStreamBasicDescription`
    /// (`mFormatFlags`, `mBytesPerFrame`, `mChannelsPerFrame`,
    /// `mBitsPerChannel`). Big-endian and unsigned formats are refused.
    pub fn from_asbd(
        sample_rate: f64,
        format_flags: u32,
        bytes_per_frame: u32,
        channels: u32,
        bits: u32,
    ) -> Result<Self, AudioError> {
        if format_flags & flags::IS_BIG_ENDIAN != 0 {
            return Err(AudioError::UnsupportedFormat("big-endian PCM"));
        }
        let float = format_flags & flags::IS_FLOAT != 0;
        if !float && format_flags & flags::IS_SIGNED_INTEGER == 0 {
            return Err(AudioError::UnsupportedFormat("unsigned integer PCM"));
        }
        let interleaved = format_flags & flags::IS_NON_INTERLEAVED == 0;
        let ch = channels.max(1);
        let bytes_per_sample = if interleaved {
            bytes_per_frame / ch
        } else {
            bytes_per_frame
        };
        let f = Self {
            sample_rate,
            channels: ch,
            bits,
            bytes_per_sample,
            float,
            interleaved,
            aligned_high: format_flags & flags::IS_ALIGNED_HIGH != 0,
        };
        f.validate()?;
        Ok(f)
    }

    fn validate(&self) -> Result<(), AudioError> {
        if self.sample_rate.is_nan() || self.sample_rate <= 0.0 || self.channels == 0 {
            return Err(AudioError::UnsupportedFormat("zero rate or channels"));
        }
        let ok = matches!(
            (self.float, self.bytes_per_sample, self.bits),
            (true, 4, 32) | (true, 8, 64) | (false, 2, 16) | (false, 3 | 4, 24) | (false, 4, 32)
        );
        if ok {
            Ok(())
        } else {
            Err(AudioError::UnsupportedFormat("sample layout"))
        }
    }

    /// Decodes one sample at the start of `b` (at least `bytes_per_sample`
    /// long) to a float in about -1.0..=1.0.
    #[inline]
    fn sample(&self, b: &[u8]) -> f32 {
        match (self.float, self.bytes_per_sample) {
            (true, 4) => f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
            (true, _) => {
                f64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]) as f32
            }
            (false, 2) => i16::from_le_bytes([b[0], b[1]]) as f32 / 32_768.0,
            (false, 3) => (i32::from_le_bytes([0, b[0], b[1], b[2]]) >> 8) as f32 / 8_388_608.0,
            (false, _) => {
                let v = i32::from_le_bytes([b[0], b[1], b[2], b[3]]);
                if self.bits == 24 && !self.aligned_high {
                    // Low-aligned 24-in-32: sign-extend the low 24 bits.
                    ((v << 8) >> 8) as f32 / 8_388_608.0
                } else {
                    v as f32 / 2_147_483_648.0
                }
            }
        }
    }

    /// Downmixes `buffers` (one interleaved buffer, or one per channel) to
    /// mono f32, appending to `out`. Returns the number of frames.
    pub fn decode_mono(&self, buffers: &[&[u8]], out: &mut Vec<f32>) -> usize {
        let bps = self.bytes_per_sample as usize;
        let ch = self.channels as usize;
        let scale = 1.0 / ch as f32;
        if self.interleaved {
            let Some(buf) = buffers.first() else {
                return 0;
            };
            let frame = bps * ch;
            let frames = buf.len() / frame;
            out.reserve(frames);
            for f in buf.chunks_exact(frame) {
                let s: f32 = f.chunks_exact(bps).map(|b| self.sample(b)).sum();
                out.push(s * scale);
            }
            frames
        } else {
            let planes: Vec<&[u8]> = buffers.iter().take(ch).copied().collect();
            if planes.is_empty() {
                return 0;
            }
            let frames = planes.iter().map(|p| p.len() / bps).min().unwrap_or(0);
            let scale = 1.0 / planes.len() as f32;
            out.reserve(frames);
            for i in 0..frames {
                let s: f32 = planes
                    .iter()
                    .map(|p| self.sample(&p[i * bps..(i + 1) * bps]))
                    .sum();
                out.push(s * scale);
            }
            frames
        }
    }

    /// Peak absolute sample over every channel (no downmix), for metering.
    pub fn peak(&self, buffers: &[&[u8]]) -> f32 {
        let bps = self.bytes_per_sample as usize;
        let mut peak = 0f32;
        for buf in buffers {
            for b in buf.chunks_exact(bps) {
                let v = self.sample(b).abs();
                if v > peak {
                    peak = v;
                }
            }
        }
        peak
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_each_layout() -> Result<(), AudioError> {
        let mut out = Vec::new();
        // f32 stereo: (0.5, -0.5) -> 0, (1, 1) -> 1
        let f = PcmFormat::f32(48_000.0, 2);
        let bytes: Vec<u8> = [0.5f32, -0.5, 1.0, 1.0]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        assert_eq!(f.decode_mono(&[&bytes], &mut out), 2);
        assert_eq!(out, vec![0.0, 1.0]);

        // i16 mono
        out.clear();
        let f = PcmFormat::i16(16_000.0, 1);
        let bytes: Vec<u8> = [16_384i16, -32_768]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        f.decode_mono(&[&bytes], &mut out);
        assert_eq!(out, vec![0.5, -1.0]);

        // packed 24-bit: 0x400000 = 0.5, 0xC00000 = -0.5
        out.clear();
        let f = PcmFormat::from_asbd(
            48_000.0,
            flags::IS_SIGNED_INTEGER | flags::IS_PACKED,
            3,
            1,
            24,
        )?;
        f.decode_mono(&[&[0x00, 0x00, 0x40, 0x00, 0x00, 0xC0]], &mut out);
        assert_eq!(out, vec![0.5, -0.5]);

        // 24 in 32, high aligned
        out.clear();
        let f = PcmFormat::from_asbd(
            48_000.0,
            flags::IS_SIGNED_INTEGER | flags::IS_ALIGNED_HIGH,
            4,
            1,
            24,
        )?;
        f.decode_mono(&[&0x4000_0000i32.to_le_bytes()], &mut out);
        assert_eq!(out, vec![0.5]);

        // 24 in 32, low aligned, negative
        out.clear();
        let f = PcmFormat::from_asbd(48_000.0, flags::IS_SIGNED_INTEGER, 4, 1, 24)?;
        f.decode_mono(&[&[0x00, 0x00, 0xC0, 0x00]], &mut out);
        assert_eq!(out, vec![-0.5]);

        // non-interleaved float stereo
        out.clear();
        let f = PcmFormat::from_asbd(
            48_000.0,
            flags::IS_FLOAT | flags::IS_PACKED | flags::IS_NON_INTERLEAVED,
            4,
            2,
            32,
        )?;
        let l: Vec<u8> = [1.0f32, 0.0].iter().flat_map(|v| v.to_le_bytes()).collect();
        let r: Vec<u8> = [0.0f32, 0.5].iter().flat_map(|v| v.to_le_bytes()).collect();
        f.decode_mono(&[&l, &r], &mut out);
        assert_eq!(out, vec![0.5, 0.25]);
        Ok(())
    }

    #[test]
    fn refuses_odd_formats() {
        assert!(
            PcmFormat::from_asbd(48_000.0, flags::IS_BIG_ENDIAN | flags::IS_FLOAT, 4, 1, 32)
                .is_err()
        );
        assert!(PcmFormat::from_asbd(48_000.0, 0, 2, 1, 16).is_err());
        assert!(PcmFormat::from_asbd(0.0, flags::IS_FLOAT, 4, 1, 32).is_err());
        assert!(PcmFormat::from_asbd(48_000.0, flags::IS_FLOAT, 2, 1, 16).is_err());
    }
}
