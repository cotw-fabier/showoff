//! [`ShowRecorderService`] over `showoff-record`'s `MultiRecorder` and
//! `showoff-capture` (`WAVE_20261201054417.md` decisions 3 and 4).

use std::path::PathBuf;
use std::sync::Arc;

use parking_lot::Mutex;
use showoff_input::InputOptions;
use showoff_record::{
    AudioOptions, EndReason, MultiRecorder, PreparedShow, ShowEvents, ShowOptions, ShowRecording,
    SourceOptions,
};
use showoff_types::{CoreError, ErrorCode};

use crate::real::{blocking, capture_error};
use crate::real_record::{capture_target, codec, mic_choice, record_error};
use crate::recorder::{MicChoice, TakeEnd};
use crate::services::BoxFuture;
use crate::show_backend::{
    PreparedShowTake, RecoveredSourceFile, ShowRecorderService, ShowSourceDone, ShowSourcePlan,
    ShowSourceState, ShowTake, ShowTakeDone, ShowTakeEvents, ShowTakeOptions, ShowTakeStatus,
    SourceFile,
};

fn us(d: std::time::Duration) -> i64 {
    i64::try_from(d.as_micros()).unwrap_or(i64::MAX)
}

/// The real show recorder.
#[derive(Debug, Default)]
pub struct RealShowRecorder;

impl ShowRecorderService for RealShowRecorder {
    fn max_sources(&self) -> usize {
        showoff_record::MAX_SOURCES
    }

    fn prepare(
        &self,
        sources: Vec<ShowSourcePlan>,
        options: ShowTakeOptions,
    ) -> BoxFuture<'_, Result<Box<dyn PreparedShowTake>, CoreError>> {
        Box::pin(async move {
            if sources.len() > showoff_record::MAX_SOURCES {
                return Err(CoreError::new(
                    ErrorCode::TooManySources,
                    format!(
                        "{} live sources (at most {})",
                        sources.len(),
                        showoff_record::MAX_SOURCES
                    ),
                ));
            }
            let mut opts = Vec::with_capacity(sources.len());
            for (index, plan) in sources.iter().enumerate() {
                let filter = showoff_capture::stream_filter(&capture_target(plan.target))
                    .await
                    .map_err(|e| {
                        let e = capture_error(e);
                        CoreError::new(
                            ErrorCode::SourceUnavailable,
                            format!("source {index}: {}", e.message),
                        )
                    })?;
                opts.push(SourceOptions {
                    filter,
                    path: plan.dir.join(showoff_record::SOURCE_VIDEO_FILE),
                    input_path: Some(plan.dir.join(showoff_record::SOURCE_INPUT_FILE)),
                });
            }
            let dirs: Vec<PathBuf> = sources.into_iter().map(|s| s.dir).collect();
            // Decision 10's fallback: 30 fps past the measured pixel budget.
            let sizes: Vec<(u32, u32)> = opts
                .iter()
                .map(|o| (o.filter.width_px, o.filter.height_px))
                .collect();
            let fps = showoff_record::show_fps_for(&sizes, options.fps);
            if fps != options.fps {
                log::info!("show: {} sources at {fps} fps (pixel budget)", sizes.len());
            }
            blocking(move || {
                for dir in &dirs {
                    std::fs::create_dir_all(dir).map_err(|e| {
                        CoreError::new(ErrorCode::Io, format!("{}: {e}", dir.display()))
                    })?;
                }
                let system_audio = options.system_audio;
                let mic = options.mic != MicChoice::Off;
                let prepared = MultiRecorder::prepare(ShowOptions {
                    sources: opts,
                    audio: AudioOptions {
                        system_audio,
                        mic: mic_choice(&options.mic),
                    },
                    codec: codec(options.codec),
                    fps,
                    countdown: options.countdown,
                    input: Some(InputOptions {
                        clicks: options.clicks,
                        keys: options.keys,
                    }),
                })
                .map_err(|e| match e {
                    showoff_record::RecordError::InvalidOptions(m) if m.contains("too many") => {
                        CoreError::new(ErrorCode::TooManySources, m)
                    }
                    other => record_error(other),
                })?;
                Ok(Box::new(RealPreparedShow {
                    prepared,
                    system_audio,
                    mic,
                }) as Box<dyn PreparedShowTake>)
            })
            .await
        })
    }

    fn recover_source(
        &self,
        dir: PathBuf,
    ) -> BoxFuture<'_, Result<RecoveredSourceFile, CoreError>> {
        Box::pin(blocking(move || {
            let recovered = showoff_record::recover_dir(&dir).map_err(record_error)?;
            let video = recovered.video;
            let file = if video.duration.is_zero() || video.frames == 0 {
                None
            } else {
                match crate::real_record::probe_video(&video.path) {
                    Ok(probed) => Some(SourceFile {
                        path: video.path.clone(),
                        duration_us: us(video.duration),
                        width_px: probed.width_px,
                        height_px: probed.height_px,
                        // The session decides the roles from the log.
                        system_audio: false,
                        mic: false,
                    }),
                    Err(err) => {
                        log::warn!("show: recovered {} unreadable: {err}", dir.display());
                        None
                    }
                }
            };
            Ok(RecoveredSourceFile {
                file,
                audio_tracks: video.audio_tracks,
                first_frame_host_ns: recovered.first_frame_host_ns,
            })
        }))
    }

    fn show_time_us(&self, origin_host_ns: u64, pauses: &[(u64, u64)], host_ns: u64) -> i64 {
        showoff_record::show_time_us(origin_host_ns, pauses, host_ns)
    }
}

struct RealPreparedShow {
    prepared: PreparedShow,
    system_audio: bool,
    mic: bool,
}

struct Forward(Arc<dyn ShowTakeEvents>);

impl ShowEvents for Forward {
    fn levels(&self, mic_dbfs: Option<f32>, system_dbfs: Option<f32>) {
        self.0.levels(mic_dbfs, system_dbfs);
    }
    fn source_ended(&self, source: usize, reason: EndReason) {
        let end = match reason {
            EndReason::WindowClosed => TakeEnd::WindowClosed,
            EndReason::DisplayRemoved => TakeEnd::DisplayRemoved,
            EndReason::StreamFailed(m) | EndReason::WriterFailed(m) => TakeEnd::StreamFailed(m),
        };
        self.0.source_ended(source, end);
    }
}

impl PreparedShowTake for RealPreparedShow {
    fn sizes(&self) -> Vec<(u32, u32)> {
        (0..self.prepared.len())
            .map(|i| self.prepared.size_px(i).unwrap_or((0, 0)))
            .collect()
    }

    fn start(
        self: Box<Self>,
        events: Arc<dyn ShowTakeEvents>,
    ) -> Result<Arc<dyn ShowTake>, (usize, CoreError)> {
        let RealPreparedShow {
            prepared,
            system_audio,
            mic,
        } = *self;
        match prepared.start(Forward(events)) {
            Ok(recording) => Ok(Arc::new(RealShowTake {
                origin: recording.origin_host_ns(),
                recording: Mutex::new(Some(recording)),
                pauses: Mutex::new(Vec::new()),
                system_audio,
                mic,
            })),
            Err(e) => Err((e.source, record_error(e.error))),
        }
    }
}

struct RealShowTake {
    recording: Mutex<Option<ShowRecording>>,
    origin: u64,
    /// Host `[from, to)`; an open pause has `to == u64::MAX`.
    pauses: Mutex<Vec<(u64, u64)>>,
    system_audio: bool,
    mic: bool,
}

fn gone() -> CoreError {
    CoreError::new(ErrorCode::NotFound, "the show has stopped")
}

impl ShowTake for RealShowTake {
    fn origin_host_ns(&self) -> u64 {
        self.origin
    }

    fn show_time_us(&self, host_ns: u64) -> i64 {
        match &*self.recording.lock() {
            Some(r) => r.show_time_us(host_ns),
            None => 0,
        }
    }

    fn pause_at(&self, host_ns: u64) -> Result<u64, CoreError> {
        let guard = self.recording.lock();
        let recording = guard.as_ref().ok_or_else(gone)?;
        let at = recording.pause_at(host_ns).map_err(record_error)?;
        self.pauses.lock().push((at, u64::MAX));
        Ok(at)
    }

    fn resume_at(&self, host_ns: u64) -> Result<u64, CoreError> {
        let guard = self.recording.lock();
        let recording = guard.as_ref().ok_or_else(gone)?;
        let at = recording.resume_at(host_ns).map_err(record_error)?;
        if let Some(open) = self.pauses.lock().last_mut()
            && open.1 == u64::MAX
        {
            open.1 = at;
        }
        Ok(at)
    }

    fn marker(&self, label: Option<String>) -> i64 {
        match &*self.recording.lock() {
            Some(r) => us(r.marker(label)),
            None => 0,
        }
    }

    fn pauses(&self) -> Vec<(u64, u64)> {
        self.pauses.lock().clone()
    }

    fn status(&self) -> ShowTakeStatus {
        let guard = self.recording.lock();
        let Some(recording) = guard.as_ref() else {
            return ShowTakeStatus::default();
        };
        let status = recording.status();
        ShowTakeStatus {
            countdown_left: status.countdown_left,
            sources: status
                .sources
                .iter()
                .map(|s| ShowSourceState {
                    fps: s.fps,
                    dropped: s.dropped,
                    ok: s.ok,
                })
                .collect(),
        }
    }

    fn offsets_us(&self) -> Vec<Option<i64>> {
        match &*self.recording.lock() {
            Some(r) => r.source_offsets_us(),
            None => Vec::new(),
        }
    }

    fn stop(&self) -> Result<ShowTakeDone, CoreError> {
        let recording = self.recording.lock().take().ok_or_else(gone)?;
        let finished = recording.stop().map_err(record_error)?;
        let sources = finished
            .sources
            .into_iter()
            .map(|s| {
                let audio = s.index == 0;
                ShowSourceDone {
                    file: s.result.ok().map(|f| SourceFile {
                        path: f.path,
                        duration_us: us(f.duration),
                        width_px: f.width_px,
                        height_px: f.height_px,
                        system_audio: audio && self.system_audio,
                        mic: audio && self.mic && f.tracks.mic,
                    }),
                    offset_us: s.offset_us,
                }
            })
            .collect();
        Ok(ShowTakeDone {
            duration_us: us(finished.duration),
            sources,
        })
    }

    fn discard(&self) {
        if let Some(recording) = self.recording.lock().take() {
            recording.discard();
        }
    }
}
