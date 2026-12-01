//! Reading ScreenCaptureKit audio sample buffers (microphone or system
//! audio) as PCM on the host clock.

use screencapturekit::cm::CMSampleBuffer;

use crate::AudioError;
use crate::level::amplitude_to_dbfs;
use crate::normalize::{MicChunk, MicNormalizer};
use crate::pcm::PcmFormat;

/// Format and host time of an SCK audio buffer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BufferInfo {
    /// The buffer's PCM layout. For the mic it is the device's own format
    /// and changes when the device changes (Finding 1).
    pub format: PcmFormat,
    /// Presentation time of the first frame in host ns (mach absolute time;
    /// the same clock as video pts).
    pub host_ns: u64,
    /// Frames in the buffer.
    pub frames: u64,
}

/// Reads the format and pts of an audio sample buffer.
pub fn buffer_info(sb: &CMSampleBuffer) -> Result<BufferInfo, AudioError> {
    let fd = sb
        .format_description()
        .ok_or(AudioError::UnsupportedFormat("no format description"))?;
    if !fd.is_audio() {
        return Err(AudioError::UnsupportedFormat("not audio"));
    }
    let rate = fd
        .audio_sample_rate()
        .ok_or(AudioError::UnsupportedFormat("no sample rate"))?;
    let format = PcmFormat::from_asbd(
        rate,
        fd.audio_format_flags().unwrap_or(0),
        fd.audio_bytes_per_frame().unwrap_or(0),
        fd.audio_channel_count().unwrap_or(0),
        fd.audio_bits_per_channel().unwrap_or(0),
    )?;
    let pts = sb.presentation_timestamp();
    if pts.timescale <= 0 || pts.value < 0 {
        return Err(AudioError::InvalidTime);
    }
    let host_ns = (pts.value as i128 * 1_000_000_000 / pts.timescale as i128) as u64;
    Ok(BufferInfo {
        format,
        host_ns,
        frames: sb.num_samples().max(0) as u64,
    })
}

/// Calls `f` with the buffer's info and its PCM data (one slice per
/// `AudioBuffer`: one interleaved, or one per channel). No copy.
pub fn with_pcm<R>(
    sb: &CMSampleBuffer,
    f: impl FnOnce(&BufferInfo, &[&[u8]]) -> R,
) -> Result<R, AudioError> {
    let info = buffer_info(sb)?;
    let list = sb
        .audio_buffer_list()
        .map_err(|status| AudioError::CoreAudio {
            what: "audio buffer list",
            status,
        })?;
    let bufs: Vec<&[u8]> = (&list).into_iter().map(|b| b.data()).collect();
    Ok(f(&info, &bufs))
}

/// Peak level of an SCK audio buffer in dBFS (any channel).
pub fn buffer_level_dbfs(sb: &CMSampleBuffer) -> Result<f32, AudioError> {
    with_pcm(sb, |info, bufs| amplitude_to_dbfs(info.format.peak(bufs)))
}

impl MicNormalizer {
    /// [`MicNormalizer::push`] for a ScreenCaptureKit microphone buffer.
    pub fn push_sample_buffer(
        &mut self,
        sb: &CMSampleBuffer,
    ) -> Result<Option<MicChunk>, AudioError> {
        with_pcm(sb, |info, bufs| self.push(&info.format, bufs, info.host_ns))
    }
}
