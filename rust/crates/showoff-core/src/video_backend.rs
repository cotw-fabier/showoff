//! The seam between the video edit sessions and the engine.
//!
//! The core owns the document, the history, autosave and the queue; the
//! engine (`showoff-craft`: the project, the preview with sound, frames,
//! export) sits behind [`VideoBackend`], implemented over the real crate in
//! [`crate::real_video`]. Tests plug in a fake; [`UnsupportedVideo`] stands
//! in where there is no engine.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use showoff_dest::Image;
use showoff_timeline::VideoDocument;
use showoff_types::{CoreError, ErrorCode, ExportPreset};

use crate::edit::SurfacePresenter;
use crate::video_fx::FxLayers;

/// Told where the playhead is: about 30 times a second while playing, and
/// once after a seek. `(at_us, playing)`, timeline time.
pub type PlayheadSink = Arc<dyn Fn(i64, bool) + Send + Sync>;

/// Progress of an export: `(fraction 0..1, seconds left)`.
pub type ExportProgressFn<'a> = &'a (dyn Fn(f64, Option<f64>) + Send + Sync);

/// One session's engine side: the project built from the document and the
/// preview that plays it. Lives on the video thread; every call blocks for
/// as long as the work takes.
pub trait VideoPreview: Send {
    /// The document or the effects changed: bring the project in line. When
    /// paused, the frame at the playhead is presented again before this
    /// returns.
    fn sync(&mut self, document: &VideoDocument, fx: &FxLayers) -> Result<(), CoreError>;
    /// Show the preview in a texture through `presenter`; presents the
    /// current frame before returning.
    fn attach(
        &mut self,
        texture: i64,
        presenter: Option<SurfacePresenter>,
    ) -> Result<(), CoreError>;
    /// Play at `rate` (1 forward; negative backward; audio only at 1).
    fn play(&mut self, rate: f64) -> Result<(), CoreError>;
    /// Pause where it is.
    fn pause(&mut self) -> Result<(), CoreError>;
    /// Move the playhead; returns once the frame is on screen (or rendered,
    /// with no texture). `scrub` allows a nearby key frame.
    fn seek(&mut self, at_us: i64, scrub: bool) -> Result<(), CoreError>;
    /// Move by whole frames.
    fn step(&mut self, frames: i32) -> Result<(), CoreError>;
    /// Where the playhead is and whether it plays.
    fn position(&self) -> (i64, bool);
    /// Peaks of one audio track over its timeline length, 0..1.
    fn waveform(&mut self, track: u64, buckets: u32) -> Result<Vec<f32>, CoreError>;
    /// `count` PNG frames along the timeline, `height_px` tall, written into
    /// `dir`. `(t_us, path)` in time order.
    fn filmstrip(
        &mut self,
        count: u32,
        height_px: u32,
        dir: &Path,
    ) -> Result<Vec<(i64, PathBuf)>, CoreError>;
    /// The render loop's counters since the last call, as one line (for
    /// `showoff video bench`), and zeroes them.
    fn take_stats(&mut self) -> Option<String> {
        None
    }
    /// The host time (mach ns) at which the sound of timeline `t_us` is
    /// heard, while playing at rate 1 through a device; `None` when not
    /// known (voiceover alignment then estimates).
    fn heard_at_host_ns(&self, _t_us: i64) -> Option<u64> {
        None
    }
}

/// The narration pass's presenter (decision 6): the current slide and the
/// live annotations, rendered at the output size into an attached texture.
pub trait LivePresenter: Send {
    /// Show it in `texture` through `presenter`.
    fn attach(
        &mut self,
        texture: i64,
        presenter: Option<SurfacePresenter>,
    ) -> Result<(), CoreError>;
    /// Switch to the slide of media `media` from source time `source_us`;
    /// returns once it is on screen.
    fn show(
        &mut self,
        media: &str,
        source_us: i64,
        live: &showoff_annot::Document,
    ) -> Result<(), CoreError>;
    /// The live annotations changed (drawn on the next frame).
    fn set_live(&mut self, live: &showoff_annot::Document);
    /// A clip slide stops (narration pause).
    fn pause(&mut self) -> Result<(), CoreError>;
    /// And goes on.
    fn resume(&mut self) -> Result<(), CoreError>;
    /// Show no slide: the background alone, silent (a show's stage while a
    /// live scene is on); returns once it is on screen.
    fn blank(&mut self) -> Result<(), CoreError> {
        Ok(())
    }
}

/// A show's angle viewer (`video.angles_attach`): every angle at the
/// playhead, drawn into one texture. Every method may be called from any
/// thread.
pub trait AngleView: Send + Sync {
    /// Where each angle is drawn.
    fn layout(&self) -> showoff_types::AnglesInfo;
    /// Show it in `texture` through `presenter`.
    fn attach(&self, texture: i64, presenter: Option<SurfacePresenter>) -> Result<(), CoreError>;
    /// Draw timeline time `t_us` soon (throttled, the newest wins);
    /// returns at once.
    fn request(&self, t_us: i64);
    /// Draw timeline time `t_us` now; returns once it is on screen.
    fn render(&self, t_us: i64) -> Result<(), CoreError>;
    /// The document changed; true when the layout changed.
    fn sync(&self, document: &VideoDocument) -> Result<bool, CoreError>;
}

/// What the sessions and the export queue need from the engine.
pub trait VideoBackend: Send + Sync + 'static {
    /// Build the project of `document` (media under `bundle`) and open its
    /// preview, with no texture yet. `playhead` hears the preview's clock.
    fn open(
        &self,
        bundle: &Path,
        document: &VideoDocument,
        fx: &FxLayers,
        playhead: PlayheadSink,
    ) -> Result<Box<dyn VideoPreview>, CoreError>;

    /// The edited timeline's picture at `at_us` (timeline time), full output
    /// size, for the poster and thumbnail at close.
    fn frame(
        &self,
        bundle: &Path,
        document: &VideoDocument,
        fx: &FxLayers,
        at_us: i64,
    ) -> Result<Image, CoreError>;

    /// Render `document` with `preset` to `path`. Blocks; reports progress
    /// about four times a second; returns `cancelled` soon after `cancel`
    /// is set (leaving no partial file).
    #[allow(clippy::too_many_arguments)]
    fn export(
        &self,
        bundle: &Path,
        document: &VideoDocument,
        fx: &FxLayers,
        preset: &ExportPreset,
        path: &Path,
        progress: ExportProgressFn<'_>,
        cancel: &AtomicBool,
    ) -> Result<PathBuf, CoreError>;

    /// Open the presenter of a narration pass over storyboard `document`.
    fn presenter(
        &self,
        _bundle: &Path,
        _document: &VideoDocument,
    ) -> Result<Box<dyn LivePresenter>, CoreError> {
        unsupported("the presenter")
    }

    /// Open the angle viewer of show `document`, `width` pixels wide.
    fn angle_grid(
        &self,
        _bundle: &Path,
        _document: &VideoDocument,
        _width: u32,
    ) -> Result<Arc<dyn AngleView>, CoreError> {
        unsupported("the angle viewer")
    }
}

/// Stands in where there is no engine: every call is `unsupported`.
#[derive(Debug, Clone, Copy, Default)]
pub struct UnsupportedVideo;

fn unsupported<T>(what: &str) -> Result<T, CoreError> {
    Err(CoreError::new(
        ErrorCode::Unsupported,
        format!("{what}: the video engine is not available in this build"),
    ))
}

impl VideoBackend for UnsupportedVideo {
    fn open(
        &self,
        _bundle: &Path,
        _document: &VideoDocument,
        _fx: &FxLayers,
        _playhead: PlayheadSink,
    ) -> Result<Box<dyn VideoPreview>, CoreError> {
        unsupported("the preview")
    }

    fn frame(
        &self,
        _bundle: &Path,
        _document: &VideoDocument,
        _fx: &FxLayers,
        _at_us: i64,
    ) -> Result<Image, CoreError> {
        unsupported("the poster")
    }

    fn export(
        &self,
        _bundle: &Path,
        _document: &VideoDocument,
        _fx: &FxLayers,
        _preset: &ExportPreset,
        _path: &Path,
        _progress: ExportProgressFn<'_>,
        _cancel: &AtomicBool,
    ) -> Result<PathBuf, CoreError> {
        unsupported("export")
    }
}
