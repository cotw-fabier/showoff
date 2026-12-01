//! The video editor and the export queue as ops (110 to 124 and 130 to 137,
//! `docs/notes/WAVE_20261130221546.md`). The sessions are in
//! [`crate::video_session`], the queue in [`crate::export_queue`].

use std::path::PathBuf;

use showoff_timeline::{CursorSettings, Media, RecordingTracks, VideoCommand, VideoDocument};
use showoff_types::{
    CaptureItem, CaptureKind, CoreError, EditHitTestReply, ErrorCode, Event, ExportEnqueueRequest,
    ExportJob, ExportJobsReply, ExportPreset, ExportPresetsReply, FilmstripFrame, JobDestination,
    JobState, LibraryChange, Settings, StillFormat, VideoApplyRequest, VideoFilmstripReply,
    VideoFilmstripRequest, VideoHitTestRequest, VideoSeekRequest, VideoState, VideoStepRequest,
    VideoWaveformReply, VideoWaveformRequest,
};

use crate::Core;
use crate::video_session::{OpenArgs, Step, Transport};

/// How long an idle cursor waits before it hides, when the setting is on.
pub const HIDE_IDLE_MS: u32 = 2000;

/// The document a never-edited recording opens with: one video track and
/// one audio track per recorded stream, the camera on the whole frame, the
/// cursor from the settings, the recording's markers.
/// The cursor settings of a new edit, from the settings.
pub(crate) fn cursor_defaults(settings: &Settings) -> CursorSettings {
    CursorSettings {
        show: true,
        size: settings.editor_cursor_size,
        smoothing: settings.editor_cursor_smoothing,
        hide_idle_ms: settings.editor_hide_idle_cursor.then_some(HIDE_IDLE_MS),
        click_rings: settings.editor_click_rings,
        click_sound: false,
        keystrokes: false,
    }
}

pub(crate) fn fresh_document(item: &CaptureItem, settings: &Settings) -> VideoDocument {
    let tracks = item.tracks.unwrap_or(showoff_types::RecordedTracks {
        system_audio: false,
        mic: false,
        input: false,
    });
    let duration_us = i64::try_from(item.duration_ms.unwrap_or(0))
        .unwrap_or(i64::MAX / 1000)
        .saturating_mul(1000);
    // An imported video keeps its own extension (`recording.mov`).
    let file = std::path::Path::new(&item.source_path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(showoff_library::VIDEO_FILE);
    let media = Media::recording(
        file,
        duration_us,
        item.width_px,
        item.height_px,
        tracks.system_audio,
        tracks.mic,
    );
    let markers_us = item
        .markers
        .iter()
        .flatten()
        .map(|ms| i64::try_from(*ms).unwrap_or(0).saturating_mul(1000))
        .collect();
    let cursor = cursor_defaults(settings);
    VideoDocument::new_for_recording(
        media,
        RecordingTracks {
            scale: item.scale,
            markers_us,
        },
        cursor,
    )
}

/// The frame of the display a display recording was made of, in global
/// points, for recordings made before capture geometry was recorded
/// (decision 7). The display as it is now; `None` when it is gone or the
/// recording is not of a display.
pub(crate) async fn display_fallback(
    capture: &dyn crate::services::CaptureService,
    item: &CaptureItem,
) -> Option<showoff_fx::RectPt> {
    if item.source.kind != showoff_types::SourceKind::Display {
        return None;
    }
    let display = item.source.display?;
    let content = capture.content().await.ok()?;
    let frame = content.displays.iter().find(|d| d.id == display)?.frame;
    Some(showoff_fx::RectPt {
        x: frame.x,
        y: frame.y,
        w: frame.w,
        h: frame.h,
    })
}

fn invalid(message: impl Into<String>) -> CoreError {
    CoreError::new(ErrorCode::InvalidArgument, message)
}

impl Core {
    /// A recording, by id, that can be edited: finished or recovered.
    async fn video_item(&self, op: &str, id: String) -> Result<CaptureItem, CoreError> {
        self.library_ready().await;
        let item = self.services.library.get(id).await?;
        if item.kind == CaptureKind::Still {
            return Err(invalid(format!("{op}: {} is not a recording", item.id)));
        }
        if item.duration_ms.is_none() {
            let what = if item.kind == CaptureKind::Show {
                "has not been recorded yet"
            } else {
                "is still recording"
            };
            return Err(invalid(format!("{op}: {} {what}", item.id)));
        }
        Ok(item)
    }

    /// Open a recording in the video editor (`video.open`). Opening a
    /// recording that is open returns its session. `project.json` is
    /// restored; the undo history lasts for the session.
    pub async fn video_open(&self, id: String) -> Result<VideoState, CoreError> {
        let item = self.video_item("video.open", id).await?;
        let stored = self.services.library.project(item.id.clone()).await?;
        let fresh = if matches!(item.kind, CaptureKind::Storyboard | CaptureKind::Show) {
            // A storyboard has no "as recorded": revert goes back to the
            // document it was opened with.
            let text = stored.as_deref().unwrap_or_default();
            VideoDocument::from_json(text).map_err(|e| {
                CoreError::new(
                    ErrorCode::Io,
                    format!("video.open: the storyboard {} is unusable: {e}", item.id),
                )
            })?
        } else {
            fresh_document(&item, &self.settings.get())
        };
        let fallback = display_fallback(self.services.capture.as_ref(), &item).await;
        self.video
            .open(OpenArgs {
                video_px: (item.width_px, item.height_px),
                fallback,
                id: item.id,
                bundle: PathBuf::from(item.bundle_path),
                fresh,
                stored,
            })
            .await
    }

    /// Apply one command (`video.apply`). With a `gesture`, consecutive
    /// calls carrying the same number are one undo step and the reply
    /// leaves the document out.
    pub async fn video_apply(&self, request: VideoApplyRequest) -> Result<VideoState, CoreError> {
        let command: VideoCommand = serde_json::from_value(request.command)
            .map_err(|e| invalid(format!("video.apply: {e}")))?;
        self.video
            .apply(request.session, command, request.gesture)
            .await
    }

    /// End the current gesture (`video.end_gesture`).
    pub async fn video_end_gesture(&self, session: u64) -> Result<VideoState, CoreError> {
        self.video
            .step("video.end_gesture", session, Step::EndGesture)
            .await
    }

    /// Undo one step (`video.undo`); nothing to undo is the same state.
    pub async fn video_undo(&self, session: u64) -> Result<VideoState, CoreError> {
        self.video.step("video.undo", session, Step::Undo).await
    }

    /// Redo one step (`video.redo`).
    pub async fn video_redo(&self, session: u64) -> Result<VideoState, CoreError> {
        self.video.step("video.redo", session, Step::Redo).await
    }

    /// Back to the fresh document as one undoable step (`video.revert`).
    pub async fn video_revert(&self, session: u64) -> Result<VideoState, CoreError> {
        self.video.step("video.revert", session, Step::Revert).await
    }

    /// Show the preview in a texture (`video.attach_texture`): the current
    /// frame is presented before this returns.
    pub async fn video_attach_texture(&self, session: u64, texture: i64) -> Result<(), CoreError> {
        self.video.attach_texture(session, texture).await
    }

    /// The annotations under a point at the playhead, topmost first.
    pub async fn video_hit_test(
        &self,
        request: VideoHitTestRequest,
    ) -> Result<EditHitTestReply, CoreError> {
        if !(request.point.is_finite() && request.tolerance.is_finite()) {
            return Err(invalid(
                "video.hit_test: the point and the tolerance must be finite",
            ));
        }
        let ids = self
            .video
            .hit_test(request.session, request.point, request.tolerance.max(0.0))
            .await?;
        Ok(EditHitTestReply { ids })
    }

    /// Play (`video.play`) at `rate` (1 when absent).
    pub async fn video_play(
        &self,
        session: u64,
        rate: Option<f64>,
    ) -> Result<VideoState, CoreError> {
        self.video
            .transport("video.play", session, Transport::Play(rate.unwrap_or(1.0)))
            .await
    }

    /// Pause (`video.pause`).
    pub async fn video_pause(&self, session: u64) -> Result<VideoState, CoreError> {
        self.video
            .transport("video.pause", session, Transport::Pause)
            .await
    }

    /// Move the playhead (`video.seek`); replies once the frame is shown.
    pub async fn video_seek(&self, request: VideoSeekRequest) -> Result<VideoState, CoreError> {
        self.video
            .transport(
                "video.seek",
                request.session,
                Transport::Seek {
                    at_us: request.at_us,
                    scrub: request.scrub.unwrap_or(false),
                },
            )
            .await
    }

    /// Move the playhead by frames (`video.step`).
    pub async fn video_step(&self, request: VideoStepRequest) -> Result<VideoState, CoreError> {
        self.video
            .transport(
                "video.step",
                request.session,
                Transport::Frames(request.frames),
            )
            .await
    }

    /// An audio track's peaks (`video.waveform`).
    pub async fn video_waveform(
        &self,
        request: VideoWaveformRequest,
    ) -> Result<VideoWaveformReply, CoreError> {
        if !(1..=100_000).contains(&request.buckets) {
            return Err(invalid("video.waveform: buckets must be 1 to 100000"));
        }
        let peaks = self
            .video
            .waveform(request.session, request.track, request.buckets)
            .await?;
        Ok(VideoWaveformReply { peaks })
    }

    /// Pictures along the timeline (`video.filmstrip`).
    pub async fn video_filmstrip(
        &self,
        request: VideoFilmstripRequest,
    ) -> Result<VideoFilmstripReply, CoreError> {
        if !(1..=500).contains(&request.count) || !(8..=1080).contains(&request.height_px) {
            return Err(invalid(
                "video.filmstrip: count must be 1 to 500 and height_px 8 to 1080",
            ));
        }
        let frames = self
            .video
            .filmstrip(request.session, request.count, request.height_px)
            .await?;
        Ok(VideoFilmstripReply {
            frames: frames
                .into_iter()
                .map(|(t_us, path)| FilmstripFrame {
                    t_us,
                    path: path.to_string_lossy().into_owned(),
                })
                .collect(),
        })
    }

    /// Close a session (`video.close`): the document is saved; if the
    /// session changed it, a poster and thumbnail of the edited timeline are
    /// rendered into the bundle; then `library.changed {updated}` and
    /// `video.closed`. The session is gone whatever happens after.
    pub async fn video_close(&self, session: u64) -> Result<CaptureItem, CoreError> {
        // A take or pass still running ends with nothing placed.
        self.end_live(session).await;
        let document = self.video.document("video.close", session).await.ok();
        let closed = self.video.close(session).await?;
        let id = closed.id.clone();
        let stored = self.store_closed_video(closed).await;
        // Takes no longer in the saved document (undone, cancelled) go now.
        if let Some((_, bundle, _)) = document
            && let Ok(Some(json)) = self.services.library.project(id.clone()).await
            && let Ok(saved) = VideoDocument::from_json(&json)
        {
            let _ = crate::real::blocking(move || {
                crate::voice::remove_unused_takes(&bundle, &saved);
                // An earlier show take's sources, once nothing uses them.
                if saved.is_show() {
                    crate::show::remove_unused_sources(&bundle, &saved);
                }
                Ok(())
            })
            .await;
        }
        self.emit(Event::VideoClosed { session, id });
        stored
    }

    async fn store_closed_video(
        &self,
        closed: crate::video_session::Closed,
    ) -> Result<CaptureItem, CoreError> {
        let library = &self.services.library;
        if let Some(saved) = closed.saved {
            match saved.await {
                Ok(result) => result?,
                Err(_) => {
                    return Err(crate::edit::engine_error(
                        "video.close",
                        "the save was dropped",
                    ));
                }
            }
        }
        if closed.revision == 0 {
            return library.get(closed.id).await;
        }
        let mut item = library.get(closed.id.clone()).await?;
        match closed.poster {
            Some(Ok(image)) => {
                let (image, png) = crate::codec::encode(image, StillFormat::Png, 0).await?;
                item = library
                    .set_video_poster(closed.id.clone(), image, png)
                    .await?;
            }
            Some(Err(err)) => log::warn!("video: no poster for {}: {err}", closed.id),
            None => {}
        }
        debug_assert_eq!(item.edited, closed.edited);
        self.emit(Event::LibraryChanged {
            reason: LibraryChange::Updated,
            id: Some(closed.id),
        });
        Ok(item)
    }

    /// The export presets (`export.presets`).
    pub async fn export_presets(&self) -> Result<ExportPresetsReply, CoreError> {
        Ok(ExportPresetsReply {
            presets: self.queue.presets.all(),
        })
    }

    /// Save a user preset (`export.preset_save`).
    pub async fn export_preset_save(
        &self,
        preset: ExportPreset,
    ) -> Result<ExportPreset, CoreError> {
        self.queue.presets.save(preset)
    }

    /// Delete a user preset (`export.preset_delete`).
    pub async fn export_preset_delete(&self, id: String) -> Result<(), CoreError> {
        self.queue.presets.delete(&id)
    }

    /// Queue an export (`export.enqueue`).
    pub async fn export_enqueue(
        &self,
        request: ExportEnqueueRequest,
    ) -> Result<ExportJob, CoreError> {
        let item = self
            .video_item("export.enqueue", request.id.clone())
            .await?;
        self.queue.enqueue(&item, request)
    }

    /// This launch's export jobs (`export.jobs`).
    pub async fn export_jobs(&self) -> Result<ExportJobsReply, CoreError> {
        Ok(ExportJobsReply {
            jobs: self.queue.jobs(),
        })
    }

    /// Cancel a job (`export.cancel`).
    pub async fn export_cancel(&self, job: u64) -> Result<ExportJob, CoreError> {
        self.queue.cancel(job).await
    }

    /// Run a failed or cancelled job again as a new job (`export.retry`).
    pub async fn export_retry(&self, job: u64) -> Result<ExportJob, CoreError> {
        let Some(id) = self.queue.item_of(job) else {
            return Err(CoreError::new(
                ErrorCode::JobNotFound,
                format!("export.retry: there is no export job {job}"),
            ));
        };
        let item = self.video_item("export.retry", id).await?;
        self.queue.retry(&item, job)
    }

    /// Forget a queued or finished job (`export.remove`).
    pub async fn export_remove(&self, job: u64) -> Result<(), CoreError> {
        self.queue.remove(job)
    }

    /// The preview's render counters since the last call, as one line; not
    /// an op (`showoff video bench`).
    pub async fn video_take_stats(&self, session: u64) -> Result<Option<String>, CoreError> {
        self.video.take_stats(session).await
    }

    /// Wait for an export job to end.
    pub async fn export_wait(&self, job: u64) -> Result<ExportJob, CoreError> {
        self.queue.wait(job).await
    }

    /// Whether a recording has edits: an open session's document differs
    /// from the fresh one, or the bundle says so.
    pub(crate) async fn video_is_edited(&self, item: &CaptureItem) -> bool {
        // A storyboard or show has no file of its own to copy: always
        // rendered.
        if matches!(item.kind, CaptureKind::Storyboard | CaptureKind::Show) {
            return true;
        }
        match self.video.edited(&item.id).await {
            Some(edited) => edited,
            None => item.edited,
        }
    }

    /// `export.run` on an edited recording (decision 12): its latest export
    /// when that is newer than the last edit, else a render with the
    /// default preset through the queue (with progress), waited for.
    pub(crate) async fn export_edited_video(
        &self,
        item: CaptureItem,
        to_clipboard: bool,
        path: Option<PathBuf>,
    ) -> Result<Option<PathBuf>, CoreError> {
        // An open session's latest document counts.
        if let Some(snapshot) = self.video.snapshot(&item.id).await?
            && let Some(saved) = snapshot.saved
            && let Ok(Err(err)) = saved.await
        {
            log::warn!("export: the project could not be saved first: {err}");
        }
        let item = self.services.library.get(item.id).await?;
        let current = match (&item.exported_path, item.exported_unix_ms) {
            (Some(exported), Some(at))
                if at >= item.edited_unix_ms.unwrap_or(0)
                    && std::path::Path::new(exported).is_file() =>
            {
                Some(PathBuf::from(exported))
            }
            _ => None,
        };
        if to_clipboard && let Some(file) = current {
            self.services.export.copy_file(file).await?;
            return Ok(None);
        }
        let job = self.queue.enqueue(
            &item,
            ExportEnqueueRequest {
                id: item.id.clone(),
                preset_id: None,
                preset: None,
                destination: Some(if to_clipboard {
                    JobDestination::Clipboard
                } else {
                    JobDestination::File
                }),
                path: path.map(|p| p.to_string_lossy().into_owned()),
            },
        )?;
        let ended = self.queue.wait(job.id).await?;
        match ended.state {
            JobState::Done => Ok((!to_clipboard)
                .then(|| ended.path.map(PathBuf::from))
                .flatten()),
            JobState::Cancelled => Err(CoreError::new(
                ErrorCode::Cancelled,
                "export.run: the export was cancelled",
            )),
            _ => Err(CoreError::new(
                ErrorCode::Engine,
                format!(
                    "export.run: {}",
                    ended
                        .error
                        .unwrap_or_else(|| "the export failed".to_owned())
                ),
            )),
        }
    }
}
