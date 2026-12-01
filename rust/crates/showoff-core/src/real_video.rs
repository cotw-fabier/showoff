//! [`VideoBackend`] over `showoff-craft`: the engine project, its preview
//! with sound, and the media export.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use showoff_craft::{AudioMode, PreviewOptions, VideoProject};
use showoff_dest::Image;
use showoff_timeline::VideoDocument;
use showoff_types::{CoreError, ErrorCode, ExportFormat, ExportPreset, RecordCodec};

use crate::edit::{SurfacePresenter, engine_error};
use crate::video_backend::{
    ExportProgressFn, LivePresenter, PlayheadSink, VideoBackend, VideoPreview,
};
use crate::video_fx::FxLayers;

/// The engine side of the video editor.
#[derive(Debug, Clone, Copy, Default)]
pub struct RealVideo {
    /// Where the preview's sound goes: the default output device, or none
    /// (benchmarks and tests).
    pub silent: bool,
}

fn craft_error(what: &str) -> impl FnOnce(showoff_craft::CraftError) -> CoreError + '_ {
    move |e| engine_error(what, e)
}

/// The preset in the engine's terms.
pub(crate) fn craft_preset(preset: &ExportPreset) -> showoff_craft::ExportPreset {
    showoff_craft::ExportPreset {
        format: match preset.format {
            ExportFormat::Mp4 => showoff_craft::ExportFormat::Mp4,
            ExportFormat::Gif => showoff_craft::ExportFormat::Gif,
            ExportFormat::Webp => showoff_craft::ExportFormat::Webp,
            ExportFormat::M4a => showoff_craft::ExportFormat::M4a,
            ExportFormat::Wav => showoff_craft::ExportFormat::Wav,
        },
        codec: preset.codec.map(|codec| match codec {
            RecordCodec::Hevc => showoff_craft::VideoCodec::Hevc,
            RecordCodec::H264 => showoff_craft::VideoCodec::H264,
        }),
        max_width_px: preset.max_width_px,
        max_height_px: preset.max_height_px,
        fps: preset.fps,
        quality: preset.quality,
        audio: preset.audio,
    }
}

fn export_error(e: showoff_craft::ExportError) -> CoreError {
    use showoff_craft::ExportError as E;
    match e {
        E::Cancelled => CoreError::new(ErrorCode::Cancelled, "export: cancelled"),
        E::Unavailable(m) => CoreError::new(ErrorCode::Unsupported, format!("export: {m}")),
        E::Invalid(m) => CoreError::new(ErrorCode::InvalidArgument, format!("export: {m}")),
        E::Engine(m) => CoreError::new(ErrorCode::Engine, format!("export: {m}")),
        E::Io(m) => CoreError::new(ErrorCode::Io, format!("export: {m}")),
    }
}

/// One session's project and preview.
struct RealPreview {
    // Dropped first: the preview reads the project's snapshots.
    preview: showoff_craft::VideoPreview,
    project: VideoProject,
    /// The document the project was last synced to (waveform, filmstrip).
    document: VideoDocument,
    /// The bundle, for a show's per-source cursor effects.
    bundle: std::path::PathBuf,
}

impl VideoPreview for RealPreview {
    /// From the audio output's clock, latency included (voiceover takes
    /// are placed by it).
    fn heard_at_host_ns(&self, t_us: i64) -> Option<u64> {
        self.preview.host_ns_at(t_us)
    }

    fn sync(&mut self, document: &VideoDocument, fx: &FxLayers) -> Result<(), CoreError> {
        // A show's live sources each draw their own cursor (decision 4):
        // again when the sources or the cursor settings change.
        if document.is_show()
            && (document.cursor != self.document.cursor
                || crate::video_fx::live_media(document)
                    != crate::video_fx::live_media(&self.document))
        {
            self.project
                .set_media_fx(crate::video_fx::show_media_fx(&self.bundle, document));
        }
        let stats = self
            .project
            .sync(document, fx)
            .map_err(craft_error("syncing the project"))?;
        log::debug!("video: sync {stats:?}");
        self.document = document.clone();
        if !self.preview.state().playing {
            // Paused: the reply means the change is on screen.
            self.preview
                .refresh()
                .map_err(craft_error("drawing the edit"))?;
        }
        Ok(())
    }

    fn attach(
        &mut self,
        texture: i64,
        presenter: Option<SurfacePresenter>,
    ) -> Result<(), CoreError> {
        let present: Option<showoff_craft::Present> = presenter.map(|presenter| {
            let present: showoff_craft::Present =
                Arc::new(move |surface: showoff_craft::Surface| {
                    presenter(texture, surface.as_ptr())
                });
            present
        });
        self.preview
            .attach(present)
            .map_err(craft_error("attaching the texture"))
    }

    fn play(&mut self, rate: f64) -> Result<(), CoreError> {
        self.preview
            .play(rate)
            .map(|_| ())
            .map_err(craft_error("play"))
    }

    fn pause(&mut self) -> Result<(), CoreError> {
        self.preview
            .pause()
            .map(|_| ())
            .map_err(craft_error("pause"))
    }

    fn seek(&mut self, at_us: i64, scrub: bool) -> Result<(), CoreError> {
        self.preview
            .seek(at_us, scrub)
            .map(|_| ())
            .map_err(craft_error("seek"))
    }

    fn step(&mut self, frames: i32) -> Result<(), CoreError> {
        self.preview
            .step(frames)
            .map(|_| ())
            .map_err(craft_error("step"))
    }

    fn position(&self) -> (i64, bool) {
        let state = self.preview.state();
        (state.playhead_us, state.playing)
    }

    fn take_stats(&mut self) -> Option<String> {
        let s = self.preview.reset_stats();
        let mut ms = s.frame_ms.clone();
        ms.sort_by(f64::total_cmp);
        let at = |q: f64| {
            ms.get(((ms.len().saturating_sub(1)) as f64 * q).round() as usize)
                .copied()
                .unwrap_or(0.0)
        };
        Some(format!(
            "frames {} (played {}), dropped {}, late {}, frame ms median {:.1} p95 {:.1} max {:.1}, clock: {}",
            s.frames,
            s.played,
            s.dropped,
            s.late,
            at(0.5),
            at(0.95),
            at(1.0),
            if s.audio_device {
                "audio device"
            } else {
                "host"
            }
        ))
    }

    fn waveform(&mut self, track: u64, buckets: u32) -> Result<Vec<f32>, CoreError> {
        self.project
            .waveform(&self.document, track, buckets)
            .map_err(craft_error("video.waveform"))
    }

    fn filmstrip(
        &mut self,
        count: u32,
        height_px: u32,
        dir: &Path,
    ) -> Result<Vec<(i64, PathBuf)>, CoreError> {
        Ok(self
            .project
            .filmstrip(&self.document, count, height_px, dir)
            .map_err(craft_error("video.filmstrip"))?
            .into_iter()
            .map(|f| (f.t_us, f.path))
            .collect())
    }
}

impl VideoBackend for RealVideo {
    fn open(
        &self,
        bundle: &Path,
        document: &VideoDocument,
        fx: &FxLayers,
        playhead: PlayheadSink,
    ) -> Result<Box<dyn VideoPreview>, CoreError> {
        let project = VideoProject::open_with_media_fx(
            document,
            bundle,
            fx,
            crate::video_fx::show_media_fx(bundle, document),
        )
        .map_err(craft_error("building the project"))?;
        let preview = showoff_craft::VideoPreview::open(
            &project,
            PreviewOptions {
                gpu: None,
                audio: if self.silent {
                    AudioMode::Null
                } else {
                    AudioMode::Device
                },
                ..PreviewOptions::default()
            },
        )
        .map_err(craft_error("opening the preview"))?;
        preview.on_playhead(Some(playhead));
        Ok(Box::new(RealPreview {
            preview,
            project,
            document: document.clone(),
            bundle: bundle.to_path_buf(),
        }))
    }

    fn frame(
        &self,
        bundle: &Path,
        document: &VideoDocument,
        fx: &FxLayers,
        at_us: i64,
    ) -> Result<Image, CoreError> {
        // The edited picture (annotations, cursor, camera) from the engine;
        // the recorded frame if the engine cannot render it.
        match engine_frame(bundle, document, fx, at_us) {
            Ok(image) => Ok(image),
            Err(err) => {
                log::warn!("video: engine poster failed, using the recorded frame: {err}");
                recorded_frame(bundle, document, at_us)
            }
        }
    }

    fn export(
        &self,
        bundle: &Path,
        document: &VideoDocument,
        fx: &FxLayers,
        preset: &ExportPreset,
        path: &Path,
        progress: ExportProgressFn<'_>,
        cancel: &AtomicBool,
    ) -> Result<PathBuf, CoreError> {
        let project = VideoProject::open_with_media_fx(
            document,
            bundle,
            fx,
            crate::video_fx::show_media_fx(bundle, document),
        )
        .map_err(craft_error("building the project for export"))?;
        showoff_craft::export(&project, &craft_preset(preset), path, progress, cancel)
            .map_err(export_error)
    }

    fn presenter(
        &self,
        bundle: &Path,
        document: &VideoDocument,
    ) -> Result<Box<dyn LivePresenter>, CoreError> {
        let presenter = showoff_craft::Presenter::open(
            document,
            bundle,
            showoff_craft::PresenterOptions {
                gpu: None,
                audio: if self.silent {
                    AudioMode::Null
                } else {
                    AudioMode::Device
                },
            },
        )
        .map_err(craft_error("opening the presenter"))?;
        Ok(Box::new(RealPresenter(presenter)))
    }

    fn angle_grid(
        &self,
        bundle: &Path,
        document: &VideoDocument,
        width: u32,
    ) -> Result<Arc<dyn crate::video_backend::AngleView>, CoreError> {
        let grid = showoff_craft::AngleGrid::open(
            document,
            bundle,
            width,
            showoff_craft::AngleGridOptions::default(),
        )
        .map_err(craft_error("opening the angle viewer"))?;
        Ok(Arc::new(RealAngles(parking_lot::Mutex::new(grid))))
    }
}

struct RealAngles(parking_lot::Mutex<showoff_craft::AngleGrid>);

fn layout_info(layout: showoff_craft::AngleLayout) -> showoff_types::AnglesInfo {
    showoff_types::AnglesInfo {
        width: layout.width,
        height: layout.height,
        angles: layout
            .angles
            .into_iter()
            .map(|cell| showoff_types::AngleTile {
                angle: cell.angle,
                label: cell.label,
                rect: showoff_types::TextureRect {
                    x: cell.x,
                    y: cell.y,
                    width: cell.width,
                    height: cell.height,
                },
            })
            .collect(),
    }
}

impl crate::video_backend::AngleView for RealAngles {
    fn layout(&self) -> showoff_types::AnglesInfo {
        layout_info(self.0.lock().layout())
    }

    fn attach(&self, texture: i64, presenter: Option<SurfacePresenter>) -> Result<(), CoreError> {
        let present: Option<showoff_craft::Present> = presenter.map(|presenter| {
            let present: showoff_craft::Present =
                Arc::new(move |surface: showoff_craft::Surface| {
                    presenter(texture, surface.as_ptr())
                });
            present
        });
        self.0
            .lock()
            .attach(present)
            .map_err(craft_error("attaching the angle viewer"))
    }

    fn request(&self, t_us: i64) {
        self.0.lock().request(t_us);
    }

    fn render(&self, t_us: i64) -> Result<(), CoreError> {
        self.0
            .lock()
            .render(t_us)
            .map_err(craft_error("drawing the angles"))
    }

    fn sync(&self, document: &VideoDocument) -> Result<bool, CoreError> {
        self.0
            .lock()
            .sync(document)
            .map_err(craft_error("syncing the angle viewer"))
    }
}

struct RealPresenter(showoff_craft::Presenter);

impl LivePresenter for RealPresenter {
    fn attach(
        &mut self,
        texture: i64,
        presenter: Option<SurfacePresenter>,
    ) -> Result<(), CoreError> {
        let present: Option<showoff_craft::Present> = presenter.map(|presenter| {
            let present: showoff_craft::Present =
                Arc::new(move |surface: showoff_craft::Surface| {
                    presenter(texture, surface.as_ptr())
                });
            present
        });
        self.0
            .attach(present)
            .map_err(craft_error("attaching the presenter"))
    }

    fn show(
        &mut self,
        media: &str,
        source_us: i64,
        live: &showoff_annot::Document,
    ) -> Result<(), CoreError> {
        self.0
            .show(media, source_us, live)
            .map(|_| ())
            .map_err(craft_error("showing the slide"))
    }

    fn set_live(&mut self, live: &showoff_annot::Document) {
        self.0.set_live(live);
    }

    fn pause(&mut self) -> Result<(), CoreError> {
        self.0
            .pause()
            .map(|_| ())
            .map_err(craft_error("pausing the presenter"))
    }

    fn resume(&mut self) -> Result<(), CoreError> {
        self.0
            .resume()
            .map(|_| ())
            .map_err(craft_error("resuming the presenter"))
    }

    fn blank(&mut self) -> Result<(), CoreError> {
        self.0
            .blank()
            .map(|_| ())
            .map_err(craft_error("blanking the stage"))
    }
}

/// The edited timeline's picture at `at_us`, rendered by the engine.
fn engine_frame(
    bundle: &Path,
    document: &VideoDocument,
    fx: &FxLayers,
    at_us: i64,
) -> Result<Image, CoreError> {
    use showoff_dest::{AlphaMode, ColorProfile, PixelFormat};
    let project = VideoProject::open_with_media_fx(
        document,
        bundle,
        fx,
        crate::video_fx::show_media_fx(bundle, document),
    )
    .map_err(craft_error("building the project for the poster"))?;
    let frame = project
        .render_frame(at_us, 1.0)
        .map_err(craft_error("rendering the poster"))?;
    Image::new(
        frame.width_px,
        frame.height_px,
        PixelFormat::Rgba8,
        AlphaMode::Opaque,
        frame.rgba,
    )
    .map(|image| image.with_color(ColorProfile::Srgb))
    .map_err(crate::real::dest_error)
}

/// The fallback poster: the recorded frame the timeline shows at `at_us`,
/// cut to the camera there. Annotations and the cursor are not drawn.
fn recorded_frame(bundle: &Path, document: &VideoDocument, at_us: i64) -> Result<Image, CoreError> {
    use showoff_dest::{AlphaMode, ColorProfile, PixelFormat};
    let (_, clip) = document
        .clip_at(at_us)
        .ok_or_else(|| CoreError::new(ErrorCode::NotFound, "the poster: no picture there"))?;
    let media = document
        .media(&clip.media)
        .ok_or_else(|| CoreError::new(ErrorCode::NotFound, "the poster: unknown media"))?;
    let path = if Path::new(&media.path).is_absolute() {
        PathBuf::from(&media.path)
    } else {
        bundle.join(&media.path)
    };
    let source_us = clip.source_at(at_us).max(0);
    let at = std::time::Duration::from_micros(u64::try_from(source_us).unwrap_or(0));
    let rgba = showoff_record::poster(&path, at)
        .map_err(|e| CoreError::new(ErrorCode::Io, format!("the poster: {e}")))?;
    if rgba.width == 0 || rgba.height == 0 {
        return Err(CoreError::new(ErrorCode::Io, "the poster: an empty frame"));
    }
    // The camera's view there, clipped to the frame.
    let view = document.camera_at_timeline(at_us);
    let (fw, fh) = (f64::from(rgba.width), f64::from(rgba.height));
    let x0 = view.x.clamp(0.0, fw).floor() as u32;
    let y0 = view.y.clamp(0.0, fh).floor() as u32;
    let x1 = (view.x + view.w).clamp(0.0, fw).ceil() as u32;
    let y1 = (view.y + view.h).clamp(0.0, fh).ceil() as u32;
    let (w, h) = (x1.saturating_sub(x0).max(1), y1.saturating_sub(y0).max(1));
    let mut data = Vec::with_capacity((w * h * 4) as usize);
    for y in y0..y0 + h {
        let start = ((y.min(rgba.height - 1) * rgba.width + x0) * 4) as usize;
        let end = (start + (w * 4) as usize).min(rgba.data.len());
        data.extend_from_slice(rgba.data.get(start..end).unwrap_or_default());
    }
    data.resize((w * h * 4) as usize, 0);
    Image::new(w, h, PixelFormat::Rgba8, AlphaMode::Opaque, data)
        .map(|image| image.with_color(ColorProfile::Srgb))
        .map_err(crate::real::dest_error)
}
