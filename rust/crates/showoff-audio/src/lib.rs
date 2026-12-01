//! Audio for ShowOff: input devices, their changes, microphone permission,
//! level metering, and the normaliser that turns ScreenCaptureKit's
//! microphone buffers into one gapless 48 kHz mono track, and the
//! editor's audio output ([`Output`]: default device, play-ahead ring,
//! played-frame clock), and the microphone recorder for voiceover and
//! narration ([`MicRecorder`]: AAC 48 kHz mono to a file, M4).
//!
//! Spec section 2.2; wave 20261130195709 decision 5. The microphone itself
//! is captured by ScreenCaptureKit in the recorder's `SCStream`
//! (`captureMicrophone`, `microphoneCaptureDeviceID`, switched mid-take with
//! `updateConfiguration`): see Finding 1 in `docs/notes/20261130195709-3.md`.
//! The screen recorder's mic goes through that path. Voiceover and
//! narration (wave 20261201002821) record with [`MicRecorder`], which opens
//! the device itself (CoreAudio AUHAL) because no `SCStream` runs then.

mod device;
mod file;
mod level;
mod mic;
mod normalize;
mod output;
mod pcm;
mod permission;
pub mod probe;
mod sck;
mod sys;
mod watch;

pub use device::{AudioDevice, default_input_device, default_output_device, input_devices};
pub use file::decode_mono_48k;
pub use level::{
    PeakMeter, SILENCE_DBFS, amplitude_to_dbfs, level_dbfs, level_dbfs_i16, level_dbfs_i32,
    level_dbfs_pcm, rms_dbfs,
};
pub use mic::{MicRecorder, TakeEnd, TakeInfo, TakeSegment};
pub use normalize::{MIC_RATE, MicChunk, MicNormalizer};
pub use output::{Output, OutputConfig};
pub use pcm::{PcmFormat, flags as format_flags};
pub use permission::{Permission, mic_permission, request_mic_permission};
pub use sck::{BufferInfo, buffer_info, buffer_level_dbfs, with_pcm};
pub use watch::{DevicesChanged, Watch, watch_devices};

/// Errors from this crate.
#[derive(Debug, thiserror::Error)]
pub enum AudioError {
    /// A CoreAudio / CoreMedia call returned a non-zero `OSStatus`.
    #[error("{what} failed: OSStatus {status}")]
    CoreAudio {
        /// What was being done.
        what: &'static str,
        /// The status code.
        status: i32,
    },
    /// The PCM layout is not one this crate decodes.
    #[error("unsupported audio format: {0}")]
    UnsupportedFormat(&'static str),
    /// A sample buffer had no valid presentation time.
    #[error("sample buffer has no valid time")]
    InvalidTime,
    /// There is no audio output device (play with [`Output::null`]).
    #[error("no audio output device")]
    NoOutputDevice,
    /// The output configuration cannot be used.
    #[error("invalid output configuration: {0}")]
    InvalidConfig(&'static str),
    /// There is no audio input device (the contract's `no_microphone`).
    #[error("no audio input device")]
    NoInputDevice,
    /// The input device with this UID is not connected (`no_microphone`).
    #[error("audio input device not found: {0}")]
    DeviceNotFound(String),
    /// Microphone access was refused (`permission_denied`).
    #[error("microphone permission denied")]
    PermissionDenied,
    /// A file could not be created, written or read.
    #[error("audio file: {0}")]
    File(String),
}

/// Now on the host clock, in ns (mach absolute time scaled by the timebase).
/// Video and audio pts from ScreenCaptureKit are on this clock.
pub fn host_time_ns() -> u64 {
    // SAFETY: no preconditions.
    host_ticks_to_ns(unsafe { sys::mach_absolute_time() })
}

/// Mach absolute time ticks (`mHostTime` of CoreAudio time stamps) in ns.
pub(crate) fn host_ticks_to_ns(t: u64) -> u64 {
    static TB: std::sync::OnceLock<(u32, u32)> = std::sync::OnceLock::new();
    let (numer, denom) = *TB.get_or_init(|| {
        let mut tb = sys::MachTimebaseInfo::default();
        // SAFETY: `tb` is a valid out pointer.
        unsafe { sys::mach_timebase_info(&mut tb) };
        (tb.numer.max(1), tb.denom.max(1))
    });
    (t as u128 * numer as u128 / denom as u128) as u64
}

#[cfg(test)]
mod tests {
    #[test]
    fn host_time_advances() {
        let a = super::host_time_ns();
        std::thread::sleep(std::time::Duration::from_millis(5));
        let b = super::host_time_ns();
        assert!(b > a && b - a >= 4_000_000 && b - a < 1_000_000_000);
    }
}
