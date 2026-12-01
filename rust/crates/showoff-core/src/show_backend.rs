//! The seam between the show session (`show_session.rs`) and the crates
//! that record several live sources at once (`showoff-record`'s
//! `MultiRecorder`, `WAVE_20261201054417.md` decisions 3 and 4).
//!
//! [`crate::real_show`] implements it; [`UnsupportedShow`] stands in where
//! there is nothing; tests plug in a fake. Calls marked "blocks" are made
//! from `spawn_blocking`. Host times are mach absolute time in ns.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use showoff_types::{CoreError, ErrorCode, RecordCodec};

use crate::recorder::{MicChoice, TakeEnd};
use crate::services::{BoxFuture, StillTarget};

/// The most live sources a show records (decision 10).
pub const MAX_SHOW_SOURCES: usize = showoff_record::MAX_SOURCES;

/// One live source to record into `dir` (`sources/<n>/`: `recording.mp4`
/// and `input.soit`).
#[derive(Debug, Clone, PartialEq)]
pub struct ShowSourcePlan {
    /// What to capture.
    pub target: StillTarget,
    /// The source's directory.
    pub dir: PathBuf,
}

/// How a show records, with the settings applied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShowTakeOptions {
    /// Video codec of every source.
    pub codec: RecordCodec,
    /// Frames a second of every source.
    pub fps: u32,
    /// The streams run from the start and keep samples from the end of it.
    pub countdown: Duration,
    /// System audio, on the first source.
    pub system_audio: bool,
    /// The microphone, on the first source.
    pub mic: MicChoice,
    /// Clicks in the input tracks.
    pub clicks: bool,
    /// Keys in the input tracks.
    pub keys: bool,
}

/// One source in [`ShowTakeStatus`].
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ShowSourceState {
    /// Frames a second over the last second.
    pub fps: f32,
    /// Frames dropped so far.
    pub dropped: u64,
    /// Still recording.
    pub ok: bool,
}

/// A running show's recording, as `show.state` needs it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ShowTakeStatus {
    /// Countdown left.
    pub countdown_left: Duration,
    /// Every source, in order.
    pub sources: Vec<ShowSourceState>,
}

/// A recorded source's file.
#[derive(Debug, Clone, PartialEq)]
pub struct SourceFile {
    /// `recording.mp4`.
    pub path: PathBuf,
    /// Its length, µs.
    pub duration_us: i64,
    /// Video width in pixels.
    pub width_px: u32,
    /// Video height in pixels.
    pub height_px: u32,
    /// System audio is in the file (track 2).
    pub system_audio: bool,
    /// A microphone track is in the file (after system audio).
    pub mic: bool,
}

/// One finished source.
#[derive(Debug, Clone, PartialEq)]
pub struct ShowSourceDone {
    /// The file; `None` when no frame ever came.
    pub file: Option<SourceFile>,
    /// Show time of its file time 0.
    pub offset_us: Option<i64>,
}

/// A finished show recording.
#[derive(Debug, Clone, PartialEq)]
pub struct ShowTakeDone {
    /// The show's length, pauses excluded, µs.
    pub duration_us: i64,
    /// Every source, in order.
    pub sources: Vec<ShowSourceDone>,
}

/// A source of a crashed show, recovered.
#[derive(Debug, Clone, PartialEq)]
pub struct RecoveredSourceFile {
    /// The file as recovered; `None` when nothing was readable. Its audio
    /// roles are not set (the log says what was recorded).
    pub file: Option<SourceFile>,
    /// Audio tracks with something in them.
    pub audio_tracks: u32,
    /// Host time of its file time 0, when its input track says.
    pub first_frame_host_ns: Option<u64>,
}

/// What a running show reports. Called from capture threads: keep it
/// short.
pub trait ShowTakeEvents: Send + Sync + 'static {
    /// The mic's and system audio's peak levels in dBFS.
    fn levels(&self, mic_dbfs: Option<f32>, system_dbfs: Option<f32>);
    /// Source `index` ended on its own; the others go on.
    fn source_ended(&self, index: usize, end: TakeEnd);
}

/// What the show session needs from the recording crates.
pub trait ShowRecorderService: Send + Sync + 'static {
    /// The most sources [`ShowRecorderService::prepare`] takes.
    fn max_sources(&self) -> usize {
        MAX_SHOW_SOURCES
    }
    /// Create every source's writer.
    fn prepare(
        &self,
        sources: Vec<ShowSourcePlan>,
        options: ShowTakeOptions,
    ) -> BoxFuture<'_, Result<Box<dyn PreparedShowTake>, CoreError>>;
    /// Finish one source of a crashed show (`sources/<n>/`).
    fn recover_source(&self, dir: PathBuf)
    -> BoxFuture<'_, Result<RecoveredSourceFile, CoreError>>;
    /// Show time of `host_ns` on a clock with time 0 at `origin_host_ns` and
    /// these pauses (host `[from, to)`).
    fn show_time_us(&self, origin_host_ns: u64, pauses: &[(u64, u64)], host_ns: u64) -> i64 {
        show_time_us(origin_host_ns, pauses, host_ns)
    }
}

/// Show time of a host time, pauses taken out, frozen inside a pause, 0
/// before the origin.
pub fn show_time_us(origin_host_ns: u64, pauses: &[(u64, u64)], host_ns: u64) -> i64 {
    if host_ns <= origin_host_ns {
        return 0;
    }
    let mut paused = 0u64;
    for &(from, to) in pauses {
        let from = from.max(origin_host_ns);
        if host_ns <= from {
            break;
        }
        paused += host_ns.min(to).saturating_sub(from);
    }
    i64::try_from((host_ns - origin_host_ns).saturating_sub(paused) / 1000).unwrap_or(i64::MAX)
}

/// Writers ready to record. Dropping it deletes their files.
pub trait PreparedShowTake: Send {
    /// Every source's video size in pixels, in order.
    fn sizes(&self) -> Vec<(u32, u32)>;
    /// Start every stream, the countdown and the input tracks. Blocks.
    /// The error names the source that failed (`source_unavailable`).
    fn start(
        self: Box<Self>,
        events: Arc<dyn ShowTakeEvents>,
    ) -> Result<Arc<dyn ShowTake>, (usize, CoreError)>;
}

/// A running show recording. Every method may be called from any thread.
pub trait ShowTake: Send + Sync {
    /// Host time of show time 0 (the end of the countdown).
    fn origin_host_ns(&self) -> u64;
    /// Show time of a host time, pauses taken out.
    fn show_time_us(&self, host_ns: u64) -> i64;
    /// Pause every source and the clock at `host_ns`; returns the host
    /// time used.
    fn pause_at(&self, host_ns: u64) -> Result<u64, CoreError>;
    /// Resume at `host_ns`; returns the host time used.
    fn resume_at(&self, host_ns: u64) -> Result<u64, CoreError>;
    /// Drop a marker in every input track; returns its show time, µs.
    fn marker(&self, label: Option<String>) -> i64;
    /// The pauses so far (host `[from, to)`), for the log.
    fn pauses(&self) -> Vec<(u64, u64)>;
    /// The state now.
    fn status(&self) -> ShowTakeStatus;
    /// Show time of each source's file time 0 (`None` before its first
    /// frame).
    fn offsets_us(&self) -> Vec<Option<i64>>;
    /// Stop every source and finish the files. Blocks.
    fn stop(&self) -> Result<ShowTakeDone, CoreError>;
    /// Stop and delete every file. Blocks.
    fn discard(&self);
}

/// Every call fails with `unsupported`.
#[derive(Debug, Clone, Copy, Default)]
pub struct UnsupportedShow;

impl ShowRecorderService for UnsupportedShow {
    fn prepare(
        &self,
        _sources: Vec<ShowSourcePlan>,
        _options: ShowTakeOptions,
    ) -> BoxFuture<'_, Result<Box<dyn PreparedShowTake>, CoreError>> {
        Box::pin(async {
            Err(CoreError::new(
                ErrorCode::Unsupported,
                "recording a show is not available in this build",
            ))
        })
    }
    fn recover_source(
        &self,
        _dir: PathBuf,
    ) -> BoxFuture<'_, Result<RecoveredSourceFile, CoreError>> {
        Box::pin(async {
            Err(CoreError::new(
                ErrorCode::Unsupported,
                "show recovery is not available in this build",
            ))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn show_time_takes_pauses_out() {
        const MS: u64 = 1_000_000;
        let pauses = [(2000 * MS, 3000 * MS), (5000 * MS, 5500 * MS)];
        assert_eq!(show_time_us(1000 * MS, &pauses, 500 * MS), 0);
        assert_eq!(show_time_us(1000 * MS, &pauses, 1500 * MS), 500_000);
        assert_eq!(show_time_us(1000 * MS, &pauses, 2500 * MS), 1_000_000);
        assert_eq!(show_time_us(1000 * MS, &pauses, 4000 * MS), 2_000_000);
        assert_eq!(show_time_us(1000 * MS, &pauses, 6000 * MS), 3_500_000);
    }
}
