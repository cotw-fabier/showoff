//! Microphone takes for voiceover and narration (M4), behind a seam so the
//! sessions are tested without a microphone. The real one is
//! `showoff_audio::MicRecorder` (AAC 48 kHz mono `.m4a`).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use showoff_types::{CoreError, ErrorCode};

/// Told the mic's peak level in dBFS, about 15 times a second.
pub type LevelSink = Arc<dyn Fn(f32) + Send + Sync>;

/// A finished take.
#[derive(Debug, Clone, PartialEq)]
pub struct MicDone {
    /// The file.
    pub path: PathBuf,
    /// Its length, µs.
    pub duration_us: i64,
}

/// A microphone take in progress. Host times are mach absolute time in ns,
/// as [`showoff_audio::host_time_ns`].
pub trait MicTake: Send {
    /// Start writing with the sound that reaches the mic at `host_ns`.
    fn resume_at(&self, host_ns: u64);
    /// Stop writing at the sound that reaches the mic at `host_ns`.
    fn pause_at(&self, host_ns: u64);
    /// How much is written, µs.
    fn recorded_us(&self) -> i64;
    /// Whether the device went away (the file is already finished).
    fn ended(&self) -> bool;
    /// Stop and finish the file. Blocks.
    fn stop(self: Box<Self>) -> Result<MicDone, CoreError>;
    /// Stop and delete the file. Blocks.
    fn cancel(self: Box<Self>);
}

/// Opens microphone takes.
pub trait MicService: Send + Sync + 'static {
    /// The extension of the files it writes.
    fn extension(&self) -> &'static str {
        "m4a"
    }
    /// Start a take into `path` from `device` (a UID; `None` the default),
    /// paused (the device runs, nothing is written until a resume) when
    /// `paused`. Blocks while the device starts.
    fn start(
        &self,
        device: Option<&str>,
        path: &Path,
        paused: bool,
        levels: LevelSink,
    ) -> Result<Box<dyn MicTake>, CoreError>;
}

/// The contract's code for a microphone failure.
pub(crate) fn audio_error(error: showoff_audio::AudioError) -> CoreError {
    use showoff_audio::AudioError as E;
    let code = match &error {
        E::NoInputDevice | E::DeviceNotFound(_) => ErrorCode::NoMicrophone,
        E::PermissionDenied => ErrorCode::PermissionDenied,
        _ => ErrorCode::Platform,
    };
    let message = match &error {
        E::PermissionDenied => "microphone".to_owned(),
        other => other.to_string(),
    };
    CoreError::new(code, message)
}

/// The real microphone.
#[derive(Debug, Clone, Copy, Default)]
pub struct RealMic;

struct RealTake(showoff_audio::MicRecorder);

impl MicTake for RealTake {
    fn resume_at(&self, host_ns: u64) {
        self.0.resume_at(host_ns);
    }
    fn pause_at(&self, host_ns: u64) {
        self.0.pause_at(host_ns);
    }
    fn recorded_us(&self) -> i64 {
        self.0.recorded_us()
    }
    fn ended(&self) -> bool {
        self.0.ended().is_some()
    }
    fn stop(self: Box<Self>) -> Result<MicDone, CoreError> {
        let info = self.0.stop().map_err(audio_error)?;
        Ok(MicDone {
            path: info.path,
            duration_us: info.duration_us,
        })
    }
    fn cancel(self: Box<Self>) {
        self.0.cancel();
    }
}

impl MicService for RealMic {
    fn start(
        &self,
        device: Option<&str>,
        path: &Path,
        paused: bool,
        levels: LevelSink,
    ) -> Result<Box<dyn MicTake>, CoreError> {
        let sink = move |dbfs: f32| levels(dbfs);
        let recorder = if paused {
            showoff_audio::MicRecorder::start_paused(device, path, sink)
        } else {
            showoff_audio::MicRecorder::start(device, path, sink)
        }
        .map_err(audio_error)?;
        Ok(Box::new(RealTake(recorder)))
    }
}

/// No microphone: every start is `no_microphone`.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoMic;

impl MicService for NoMic {
    fn start(
        &self,
        _device: Option<&str>,
        _path: &Path,
        _paused: bool,
        _levels: LevelSink,
    ) -> Result<Box<dyn MicTake>, CoreError> {
        Err(CoreError::new(
            ErrorCode::NoMicrophone,
            "no microphone in this build",
        ))
    }
}

/// A stand-in microphone for scripted tests (`showoff --tone-mic`): no
/// device is opened and nothing is heard; it writes a quiet 440 Hz tone as
/// 48 kHz mono 16-bit WAV, as long as the take was resumed.
#[derive(Debug, Clone, Copy, Default)]
pub struct ToneMic;

/// The tone's level, dBFS.
const TONE_DBFS: f32 = -30.0;

struct ToneTake {
    path: PathBuf,
    /// Host ns of each resume and pause, in order.
    gates: parking_lot::Mutex<Vec<(bool, u64)>>,
    levels: LevelSink,
}

impl ToneTake {
    fn written_ns(&self, until: u64) -> u64 {
        let mut total = 0u64;
        let mut open: Option<u64> = None;
        for &(resume, at) in self.gates.lock().iter() {
            match (resume, open) {
                (true, None) => open = Some(at),
                (false, Some(from)) => {
                    total += at.saturating_sub(from);
                    open = None;
                }
                _ => {}
            }
        }
        if let Some(from) = open {
            total += until.saturating_sub(from);
        }
        total
    }
}

/// A 48 kHz mono 16-bit WAV of `frames` frames of a quiet tone.
pub(crate) fn tone_wav(frames: u64) -> Vec<u8> {
    let frames = usize::try_from(frames).unwrap_or(0);
    let data_len = frames * 2;
    let mut out = Vec::with_capacity(44 + data_len);
    let u32le = |v: usize| u32::try_from(v).unwrap_or(u32::MAX).to_le_bytes();
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&u32le(36 + data_len));
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&48_000u32.to_le_bytes());
    out.extend_from_slice(&96_000u32.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&u32le(data_len));
    let amplitude = 10f32.powf(TONE_DBFS / 20.0) * f32::from(i16::MAX);
    for n in 0..frames {
        let t = n as f32 / 48_000.0;
        let v = (amplitude * (std::f32::consts::TAU * 440.0 * t).sin()) as i16;
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

impl MicTake for ToneTake {
    fn resume_at(&self, host_ns: u64) {
        (self.levels)(TONE_DBFS);
        self.gates.lock().push((true, host_ns));
    }
    fn pause_at(&self, host_ns: u64) {
        self.gates.lock().push((false, host_ns));
    }
    fn recorded_us(&self) -> i64 {
        i64::try_from(self.written_ns(showoff_audio::host_time_ns()) / 1000).unwrap_or(0)
    }
    fn ended(&self) -> bool {
        false
    }
    fn stop(self: Box<Self>) -> Result<MicDone, CoreError> {
        let ns = self.written_ns(showoff_audio::host_time_ns());
        let frames = ns * 48 / 1_000_000;
        std::fs::write(&self.path, tone_wav(frames))
            .map_err(|e| CoreError::new(ErrorCode::Io, format!("{}: {e}", self.path.display())))?;
        Ok(MicDone {
            path: self.path.clone(),
            duration_us: i64::try_from(frames * 1_000_000 / 48_000).unwrap_or(0),
        })
    }
    fn cancel(self: Box<Self>) {
        let _ = std::fs::remove_file(&self.path);
    }
}

impl MicService for ToneMic {
    fn extension(&self) -> &'static str {
        "wav"
    }
    fn start(
        &self,
        _device: Option<&str>,
        path: &Path,
        paused: bool,
        levels: LevelSink,
    ) -> Result<Box<dyn MicTake>, CoreError> {
        let take = ToneTake {
            path: path.to_path_buf(),
            gates: parking_lot::Mutex::new(Vec::new()),
            levels,
        };
        if !paused {
            take.resume_at(showoff_audio::host_time_ns());
        }
        Ok(Box::new(take))
    }
}
