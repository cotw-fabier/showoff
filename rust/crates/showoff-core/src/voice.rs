//! Voiceover takes (ops 145 to 147, `WAVE_20261201002821.md` decisions 7 to
//! 9): the program plays from `at_us - preroll`, the microphone records from
//! `at_us`, and stopping places the take on the voice track as an
//! overwrite, one undo step.
//!
//! # Alignment
//!
//! The mic starts paused when the pre-roll starts (the device warms up) and
//! is resumed at the host time the program's `at_us` is heard: file sample 0
//! is then what the speaker said while hearing `at_us`, and the take is
//! placed at `at_us`. That host time comes from the preview's output clock
//! when it can tell ([`crate::VideoPreview::heard_at_host_ns`]), else from
//! the time play was asked plus the distance to `at_us`.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use showoff_timeline::{Media, VideoCommand, VideoDocument};
use showoff_types::{
    CoreError, ErrorCode, Event, Permission, VideoState, VoicePhase, VoiceStartRequest, VoiceState,
};

use crate::Core;
use crate::mic::{LevelSink, MicTake};
use crate::video_session::{Step, Transport};

/// How often `voice.state` goes out while a take runs.
const TICK: Duration = Duration::from_millis(250);
/// A take shorter than this is not placed.
const MIN_TAKE_US: i64 = 50_000;
/// Pre-roll at most (the contract's range for the setting).
const MAX_PREROLL_MS: u32 = 10_000;

/// The media directory of a bundle, where takes go.
pub(crate) const TAKE_PREFIX: &str = "voice-";

/// A level of "nothing yet".
const NO_LEVEL: u32 = u32::MAX;

/// The level sink and where it writes.
pub(crate) fn level_cell() -> (Arc<AtomicU32>, LevelSink) {
    let cell = Arc::new(AtomicU32::new(NO_LEVEL));
    let writer = cell.clone();
    let sink: LevelSink =
        Arc::new(move |dbfs: f32| writer.store(dbfs.to_bits(), Ordering::Relaxed));
    (cell, sink)
}

pub(crate) fn read_level(cell: &AtomicU32) -> Option<f32> {
    match cell.load(Ordering::Relaxed) {
        NO_LEVEL => None,
        bits => Some(f32::from_bits(bits)),
    }
}

/// The next free take name in `bundle` for `document`: `voice-<n>` (the
/// media id) and `media/voice-<n>.m4a` (bundle-relative).
pub(crate) fn next_take(
    bundle: &Path,
    document: &VideoDocument,
    extension: &str,
) -> (String, String) {
    for n in 1u32.. {
        let id = format!("{TAKE_PREFIX}{n}");
        let rel = format!("{}/{id}.{extension}", showoff_library::MEDIA_DIR);
        if document.media(&id).is_none()
            && !document.media.iter().any(|m| m.path == rel)
            && !bundle.join(&rel).exists()
        {
            return (id, rel);
        }
    }
    unreachable_take()
}

#[cold]
fn unreachable_take() -> (String, String) {
    ("voice-x".to_owned(), "media/voice-x.m4a".to_owned())
}

/// Delete the takes in `bundle/media/` that `document` does not use (at
/// session close: undone takes, cancelled passes).
pub(crate) fn remove_unused_takes(bundle: &Path, document: &VideoDocument) {
    let dir = bundle.join(showoff_library::MEDIA_DIR);
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with(TAKE_PREFIX) {
            continue;
        }
        let rel = format!("{}/{name}", showoff_library::MEDIA_DIR);
        if !document.media.iter().any(|m| m.path == rel) {
            match std::fs::remove_file(entry.path()) {
                Ok(()) => log::info!("voice: removed the unused take {rel}"),
                Err(e) => log::warn!("voice: {rel}: {e}"),
            }
        }
    }
}

/// One take in progress.
pub(crate) struct VoiceTake {
    session: u64,
    at_us: i64,
    out_us: Option<i64>,
    /// Where the program started playing.
    from_us: i64,
    /// When play was asked.
    played_at: Instant,
    /// When the mic starts writing (host ns).
    resume_host_ns: u64,
    media_id: String,
    media_rel: String,
    mic: Mutex<Option<Box<dyn MicTake>>>,
    level: Arc<AtomicU32>,
    stopping: Mutex<bool>,
    ticker: Mutex<Option<tokio::task::JoinHandle<()>>>,
}

impl VoiceTake {
    fn playhead_us(&self) -> i64 {
        let elapsed = i64::try_from(self.played_at.elapsed().as_micros()).unwrap_or(i64::MAX);
        self.from_us.saturating_add(elapsed)
    }

    fn state(&self) -> VoiceState {
        let now = showoff_audio::host_time_ns();
        let recording = now >= self.resume_host_ns;
        let stopping = *self.stopping.lock();
        let elapsed_ms = if recording {
            (now - self.resume_host_ns) / 1_000_000
        } else {
            0
        };
        VoiceState {
            session: self.session,
            state: if stopping {
                VoicePhase::Stopping
            } else if recording {
                VoicePhase::Recording
            } else {
                VoicePhase::Preroll
            },
            at_us: self.at_us,
            out_us: self.out_us,
            playhead_us: self.playhead_us(),
            elapsed_ms,
            level_dbfs: recording.then(|| read_level(&self.level)).flatten(),
        }
    }
}

/// The takes and passes running now, by video session.
#[derive(Default)]
pub(crate) struct Live {
    pub voices: Mutex<HashMap<u64, Arc<VoiceTake>>>,
    pub passes: Mutex<HashMap<u64, Arc<Mutex<crate::narrate::Pass>>>>,
}

fn invalid(message: impl Into<String>) -> CoreError {
    CoreError::new(ErrorCode::InvalidArgument, message)
}

impl Core {
    /// The microphone permission: asked the first time (M2's flow), refused
    /// as `permission_denied`.
    pub(crate) async fn ensure_mic_permission(&self) -> Result<(), CoreError> {
        let recorder = self.hub.recorder();
        let status = match recorder.mic_permission().await {
            Ok(Permission::Unknown) => recorder.request_mic_permission().await?,
            Ok(status) => status,
            // A build without permissions (tests) has nothing to ask.
            Err(err) if err.code == ErrorCode::Unsupported => return Ok(()),
            Err(err) => return Err(err),
        };
        match status {
            Permission::Denied => Err(CoreError::new(ErrorCode::PermissionDenied, "microphone")),
            _ => Ok(()),
        }
    }

    /// Start a voiceover take (`voice.start`).
    pub async fn voice_start(&self, request: VoiceStartRequest) -> Result<VoiceState, CoreError> {
        let op = "voice.start";
        let session = request.session;
        if self.live.voices.lock().contains_key(&session) {
            return Err(CoreError::new(
                ErrorCode::Busy,
                format!("{op}: a take is running"),
            ));
        }
        if self.narration_running(session) {
            return Err(CoreError::new(
                ErrorCode::Busy,
                format!("{op}: a narration pass is running"),
            ));
        }
        let state = self.video.step(op, session, Step::EndGesture).await?;
        let (_, bundle, document) = self.video.document(op, session).await?;
        let duration = document.duration_us();
        let at_us = request.at_us.unwrap_or(state.playhead_us);
        if !(0..=duration).contains(&at_us) {
            return Err(invalid(format!("{op}: at_us must be 0 to {duration}")));
        }
        if let Some(out) = request.out_us
            && out <= at_us + MIN_TAKE_US
        {
            return Err(invalid(format!("{op}: out_us must be after at_us")));
        }
        let settings = self.settings.get();
        let preroll_ms = request
            .preroll_ms
            .unwrap_or(settings.voice_preroll_ms)
            .min(MAX_PREROLL_MS);
        let from_us = (at_us - i64::from(preroll_ms) * 1000).max(0);
        self.ensure_mic_permission().await?;

        let (media_id, media_rel) = next_take(&bundle, &document, self.services.mic.extension());
        let path = bundle.join(&media_rel);
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)
                .map_err(|e| CoreError::new(ErrorCode::Io, format!("{}: {e}", dir.display())))?;
        }
        let (level, sink) = level_cell();
        let mic_service = self.services.mic.clone();
        let device = settings.record_mic_device.clone();
        let mic_path = path.clone();
        // The mic warms up while the program seeks and starts.
        let mic = crate::real::blocking(move || {
            mic_service.start(device.as_deref(), &mic_path, true, sink)
        });
        let mute = settings
            .voice_mute_track
            .then(|| muted_voice(&document))
            .flatten();
        let program = async {
            if let Some(muted) = mute {
                self.video
                    .preview_override(op, session, Some(muted))
                    .await?;
            }
            self.video
                .transport(
                    op,
                    session,
                    Transport::Seek {
                        at_us: from_us,
                        scrub: false,
                    },
                )
                .await?;
            let state = self
                .video
                .transport(op, session, Transport::Play(1.0))
                .await?;
            Ok::<(Instant, VideoState), CoreError>((Instant::now(), state))
        };
        let (mic, program) = tokio::join!(mic, program);
        let (mic, played_at) = match (mic, program) {
            (Ok(mic), Ok((played_at, _))) => (mic, played_at),
            (mic, program) => {
                if let Ok(mic) = mic {
                    let _ = crate::real::blocking(move || {
                        mic.cancel();
                        Ok(())
                    })
                    .await;
                }
                let _ = self.video.transport(op, session, Transport::Pause).await;
                let _ = self.video.preview_override(op, session, None).await;
                return Err(match program {
                    Err(err) => err,
                    Ok(_) => CoreError::new(
                        ErrorCode::NoMicrophone,
                        format!("{op}: the microphone did not start"),
                    ),
                });
            }
        };
        // When `at_us` is heard: the output's clock if it can tell, else
        // play time plus the distance to it.
        let lead_ns = u64::try_from((at_us - from_us).max(0)).unwrap_or(0) * 1000;
        let estimate = showoff_audio::host_time_ns()
            .saturating_sub(u64::try_from(played_at.elapsed().as_nanos()).unwrap_or(0))
            .saturating_add(lead_ns);
        let resume_host_ns = self
            .video
            .heard_at(session, at_us)
            .await
            .unwrap_or(estimate);
        mic.resume_at(resume_host_ns);
        let take = Arc::new(VoiceTake {
            session,
            at_us,
            out_us: request
                .out_us
                .map(|o| o.min(duration.max(at_us + MIN_TAKE_US))),
            from_us,
            played_at,
            resume_host_ns,
            media_id,
            media_rel,
            mic: Mutex::new(Some(mic)),
            level,
            stopping: Mutex::new(false),
            ticker: Mutex::new(None),
        });
        self.live.voices.lock().insert(session, take.clone());
        let state = take.state();
        self.emit(Event::VoiceState {
            state: Some(state.clone()),
        });
        self.start_voice_ticker(take);
        Ok(state)
    }

    /// `voice.state` 4 times a second; the take ends by itself at `out_us`
    /// or when the device goes away.
    fn start_voice_ticker(&self, take: Arc<VoiceTake>) {
        let ctx = self.voice_ctx();
        let ticking = take.clone();
        let handle = tokio::spawn(async move {
            loop {
                tokio::time::sleep(TICK).await;
                let state = ticking.state();
                let ended = ticking.mic.lock().as_ref().is_some_and(|m| m.ended());
                let past_out = ticking.out_us.is_some_and(|out| state.playhead_us >= out);
                if ended || past_out {
                    if let Err(err) = ctx.end(ticking.session, true).await {
                        log::warn!("voice: the take did not end cleanly: {err}");
                    }
                    break;
                }
                let _ = ctx.events.send(Event::VoiceState { state: Some(state) });
            }
        });
        *take.ticker.lock() = Some(handle);
    }

    /// End whatever runs on `session` (closing it), placing nothing.
    pub(crate) async fn end_live(&self, session: u64) {
        if self.live.voices.lock().contains_key(&session)
            && let Err(err) = self.voice_end(session, false).await
        {
            log::warn!("voice: {err}");
        }
        self.end_narration(session).await;
    }

    /// Stop and place the take (`voice.stop`).
    pub async fn voice_stop(&self, session: u64) -> Result<VideoState, CoreError> {
        self.voice_end(session, true).await
    }

    /// Stop and place nothing (`voice.cancel`).
    pub async fn voice_cancel(&self, session: u64) -> Result<VideoState, CoreError> {
        self.voice_end(session, false).await
    }

    async fn voice_end(&self, session: u64, place: bool) -> Result<VideoState, CoreError> {
        self.voice_ctx().end(session, place).await
    }

    fn voice_ctx(&self) -> VoiceCtx {
        VoiceCtx {
            live: self.live.clone(),
            video: self.video.clone(),
            events: self.events.clone(),
        }
    }
}

/// What ending a take needs, without the core (the ticker ends takes too).
struct VoiceCtx {
    live: Arc<Live>,
    video: Arc<crate::video_session::VideoHub>,
    events: tokio::sync::broadcast::Sender<Event>,
}

impl VoiceCtx {
    fn emit(&self, event: Event) {
        let _ = self.events.send(event);
    }

    async fn end(&self, session: u64, place: bool) -> Result<VideoState, CoreError> {
        let op = if place { "voice.stop" } else { "voice.cancel" };
        let Some(take) = self.live.voices.lock().remove(&session) else {
            return Err(CoreError::new(
                ErrorCode::NotFound,
                format!("{op}: no take is running in session {session}"),
            ));
        };
        *take.stopping.lock() = true;
        if let Some(ticker) = take.ticker.lock().take() {
            // From inside the ticker this is its own handle: it ends after
            // this call anyway, so it is only dropped.
            if tokio::task::try_id() != Some(ticker.id()) {
                ticker.abort();
            }
        }
        self.emit(Event::VoiceState {
            state: Some(take.state()),
        });
        if let Err(err) = self.video.transport(op, session, Transport::Pause).await {
            log::warn!("voice: pause: {err}");
        }
        let mic = take.mic.lock().take();
        let done = match mic {
            Some(mic) if place => Some(crate::real::blocking(move || mic.stop()).await),
            Some(mic) => {
                let _ = crate::real::blocking(move || {
                    mic.cancel();
                    Ok(())
                })
                .await;
                None
            }
            None => None,
        };
        let _ = self.video.preview_override(op, session, None).await;
        self.emit(Event::VoiceState { state: None });
        match done {
            Some(Ok(done)) => {
                let keep = take.out_us.map_or(done.duration_us, |out| {
                    done.duration_us.min(out - take.at_us)
                });
                if keep < MIN_TAKE_US {
                    let _ = std::fs::remove_file(&done.path);
                    self.video.step(op, session, Step::EndGesture).await
                } else {
                    let media = Media::voice(&take.media_id, &take.media_rel, keep);
                    let command = VideoCommand::PlaceVoice {
                        media,
                        at_us: take.at_us,
                        overwrite: true,
                        track: None,
                    };
                    self.video.apply(session, command, None).await
                }
            }
            Some(Err(err)) => Err(err),
            None => self.video.step(op, session, Step::EndGesture).await,
        }
    }
}

/// `document` with every voice track muted, if it has one.
fn muted_voice(document: &VideoDocument) -> Option<VideoDocument> {
    let mut muted = document.clone();
    let mut any = false;
    for track in &mut muted.tracks {
        if track.role == Some(showoff_timeline::AudioRole::Voice) && !track.muted {
            track.muted = true;
            any = true;
        }
    }
    any.then_some(muted)
}

#[cfg(test)]
mod tests {
    use super::*;
    use showoff_timeline::{CursorSettings, RecordingTracks};

    fn recording() -> VideoDocument {
        VideoDocument::new_for_recording(
            Media::recording("recording.mp4", 2_000_000, 640, 360, true, false),
            RecordingTracks {
                scale: 1.0,
                markers_us: Vec::new(),
            },
            CursorSettings::default(),
        )
    }

    #[test]
    fn takes_get_free_names_and_unused_ones_are_removed() {
        let dir = tempfile::tempdir().unwrap();
        let bundle = dir.path();
        let mut document = recording();
        assert_eq!(
            next_take(bundle, &document, "m4a"),
            ("voice-1".to_owned(), "media/voice-1.m4a".to_owned())
        );
        std::fs::create_dir_all(bundle.join("media")).unwrap();
        std::fs::write(bundle.join("media/voice-1.m4a"), b"x").unwrap();
        assert_eq!(next_take(bundle, &document, "m4a").0, "voice-2");
        std::fs::write(bundle.join("media/voice-2.m4a"), b"y").unwrap();
        std::fs::write(bundle.join("media/0123.png"), b"z").unwrap();
        document
            .apply(&VideoCommand::PlaceVoice {
                media: Media::voice("voice-2", "media/voice-2.m4a", 500_000),
                at_us: 0,
                overwrite: true,
                track: None,
            })
            .unwrap();
        remove_unused_takes(bundle, &document);
        assert!(
            !bundle.join("media/voice-1.m4a").exists(),
            "undone take removed"
        );
        assert!(bundle.join("media/voice-2.m4a").exists(), "used take kept");
        assert!(bundle.join("media/0123.png").exists(), "slides untouched");
    }

    #[test]
    fn the_level_cell_starts_empty() {
        let (cell, sink) = level_cell();
        assert_eq!(read_level(&cell), None);
        sink(-12.5);
        assert_eq!(read_level(&cell), Some(-12.5));
    }

    #[test]
    fn the_tone_is_a_wav_of_the_asked_length() {
        let wav = crate::mic::tone_wav(48_000);
        assert_eq!(&wav[..4], b"RIFF");
        assert_eq!(wav.len(), 44 + 96_000);
        let peak = wav[44..]
            .chunks(2)
            .map(|b| i16::from_le_bytes([b[0], b[1]]).unsigned_abs())
            .max()
            .unwrap();
        // -30 dBFS: quiet.
        assert!((1000..1100).contains(&peak), "{peak}");
    }
}
