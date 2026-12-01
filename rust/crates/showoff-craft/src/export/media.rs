//! The media export: presets to engine settings, the job, progress and
//! cancel.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Once, TryLockError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use filmcraft_engine::Session;
use filmcraft_engine::export_tools::{range_param, settings_from_params};
use filmcraft_export::{ExportSettings, Progress, Report, Scaling};
use filmcraft_project::ItemId;
use serde_json::json;

use super::frames::Anim;
use super::gif::AnimatedGif;
use crate::webp::AnimatedWebp;

/// The engine command whose parameters a preset becomes (also what
/// error messages name).
const CMD: &str = "file.exportMedia";
/// How often `progress` is called.
const REPORT_EVERY: Duration = Duration::from_millis(250);
/// How often the cancel flag is looked at.
const POLL: Duration = Duration::from_millis(20);

/// What a preset writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ExportFormat {
    /// MPEG-4 video (HEVC or H.264) with AAC audio.
    Mp4,
    /// Animated GIF ([`crate::AnimatedGif`]: changed regions, exact or
    /// NeuQuant palettes per frame).
    Gif,
    /// Animated lossless WebP ([`crate::AnimatedWebp`]).
    Webp,
    /// The mix alone, AAC in an MPEG-4 audio file.
    M4a,
    /// The mix alone, PCM WAV.
    Wav,
}

impl ExportFormat {
    /// The file extension this format is written with.
    pub fn extension(self) -> &'static str {
        match self {
            Self::Mp4 => "mp4",
            Self::Gif => "gif",
            Self::Webp => "webp",
            Self::M4a => "m4a",
            Self::Wav => "wav",
        }
    }

    /// Whether the output has a picture.
    pub fn has_video(self) -> bool {
        matches!(self, Self::Mp4 | Self::Gif | Self::Webp)
    }
}

/// MP4 video codec.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VideoCodec {
    /// H.265 / HEVC Main through VideoToolbox (there is no software HEVC
    /// encoder).
    Hevc,
    /// H.264 High: VideoToolbox when it takes the settings, else the
    /// engine's software encoder.
    H264,
}

/// An export preset, as the contract's `ExportPreset` without its id and
/// name (the core maps one into the other).
#[derive(Clone, Debug, PartialEq)]
pub struct ExportPreset {
    /// What to write.
    pub format: ExportFormat,
    /// MP4 codec; `None` is HEVC. Ignored by other formats.
    pub codec: Option<VideoCodec>,
    /// Largest output width; the output keeps the sequence's aspect and is
    /// never larger than the sequence.
    pub max_width_px: Option<u32>,
    /// Largest output height, as `max_width_px`.
    pub max_height_px: Option<u32>,
    /// Output frame rate; `None` keeps the sequence's.
    pub fps: Option<f64>,
    /// 0 to 100. MP4: the bitrate (see [`ExportPreset::bitrate_kbps`]);
    /// `None` is 70. GIF and WebP: how much coding noise counts as
    /// "unchanged" (see [`animation_tolerance`]).
    pub quality: Option<u32>,
    /// Include the sound (MP4). Audio formats always do.
    pub audio: bool,
}

impl Default for ExportPreset {
    /// `MP4 – source`: HEVC at the sequence's size and rate, with sound.
    fn default() -> Self {
        Self {
            format: ExportFormat::Mp4,
            codec: Some(VideoCodec::Hevc),
            max_width_px: None,
            max_height_px: None,
            fps: None,
            quality: None,
            audio: true,
        }
    }
}

impl ExportPreset {
    /// The MP4 video bitrate for a `w` x `h` output at `fps`, in kbit/s:
    /// bits per pixel per frame from 0.02 (quality 0) to 0.18 (quality
    /// 100) on a square curve, times 0.7 for HEVC. Quality 70 at 1080p60
    /// is about 12 Mbit/s in H.264, 8.6 in HEVC. Screen content is mostly
    /// still, so this is generous where it matters (scrolling, video in a
    /// window).
    pub fn bitrate_kbps(&self, w: u32, h: u32, fps: f64) -> u32 {
        let q = f64::from(self.quality.unwrap_or(70).min(100)) / 100.0;
        let bpp = 0.02 + 0.16 * q * q;
        let codec = if self.codec == Some(VideoCodec::H264) {
            1.0
        } else {
            0.7
        };
        let kbps = f64::from(w) * f64::from(h) * fps * bpp * codec / 1000.0;
        kbps.clamp(300.0, 200_000.0) as u32
    }
}

/// Why an export did not produce a file.
#[derive(Debug, thiserror::Error)]
pub enum ExportError {
    /// `cancel` was set. Any partial file was removed.
    #[error("cancelled")]
    Cancelled,
    /// This machine cannot write the format (HEVC without a hardware
    /// encoder).
    #[error("not available: {0}")]
    Unavailable(String),
    /// The preset or the project cannot be exported as asked.
    #[error("invalid export: {0}")]
    Invalid(String),
    /// The engine failed while exporting.
    #[error("engine export failed: {0}")]
    Engine(String),
    /// The file could not be written.
    #[error("cannot write the export: {0}")]
    Io(String),
}

struct GpuFrameRenderer(filmcraft_gpu::ExportRenderer);

impl filmcraft_export::FrameRenderer for GpuFrameRenderer {
    fn render(
        &mut self,
        project: &filmcraft_project::Project,
        seq: ItemId,
        t: filmcraft_time::Tick,
        opts: filmcraft_render::RenderOptions,
        sources: &dyn filmcraft_render::SourceProvider,
    ) -> Option<filmcraft_render::Image> {
        self.0.render(project, seq, t, opts, sources)
    }

    fn caps(&self) -> filmcraft_render::plan::DeviceCaps {
        self.0.caps()
    }

    fn render_rgba8(
        &mut self,
        project: &filmcraft_project::Project,
        seq: ItemId,
        t: filmcraft_time::Tick,
        opts: filmcraft_render::RenderOptions,
        sources: &dyn filmcraft_render::SourceProvider,
    ) -> Option<(usize, usize, Vec<u8>)> {
        self.0.render_rgba8(project, seq, t, opts, sources)
    }
}

fn gpu_frame_renderer() -> Option<Box<dyn filmcraft_export::FrameRenderer>> {
    filmcraft_gpu::ExportRenderer::new()
        .map(|r| Box::new(GpuFrameRenderer(r)) as Box<dyn filmcraft_export::FrameRenderer>)
}

/// Registers what exports need, once per process: the GPU export frame
/// renderer (upstream's CLI does the same) and the platform's VideoToolbox
/// encoders and decoders (`filmcraft_platform::register`). [`export`]
/// calls it; calling it again is harmless.
///
/// [`export`]: crate::export
pub fn register_export() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        filmcraft_export::register_frame_renderer(gpu_frame_renderer);
        let _ = crate::platform::register();
    });
}

/// The output size for a `source` picture under the preset's maxima: the
/// same aspect, never larger than the source, each side at least 2.
/// `even` rounds both sides down to even numbers (4:2:0 video needs it).
pub fn output_size(
    source: (u32, u32),
    max_w: Option<u32>,
    max_h: Option<u32>,
    even: bool,
) -> (u32, u32) {
    let (sw, sh) = (source.0.max(1), source.1.max(1));
    let mut s = 1.0f64;
    if let Some(m) = max_w.filter(|m| *m > 0) {
        s = s.min(f64::from(m) / f64::from(sw));
    }
    if let Some(m) = max_h.filter(|m| *m > 0) {
        s = s.min(f64::from(m) / f64::from(sh));
    }
    let mut w = ((f64::from(sw) * s).round() as u32).clamp(1, sw);
    let mut h = ((f64::from(sh) * s).round() as u32).clamp(1, sh);
    // Rounding may step one pixel past a maximum.
    if let Some(m) = max_w.filter(|m| *m > 0) {
        w = w.min(m.max(1));
    }
    if let Some(m) = max_h.filter(|m| *m > 0) {
        h = h.min(m.max(1));
    }
    if even {
        w = (w & !1).max(2);
        h = (h & !1).max(2);
    }
    (w, h)
}

/// The GIF and WebP writers' tolerance for a preset quality: the largest
/// channel difference treated as "unchanged"
/// ([`crate::AnimatedWebp::set_tolerance`], [`crate::AnimatedGif::set_tolerance`]).
/// 100 is exact; `None` is 2, which removes a decoded recording's coding
/// noise in still areas (invisible, and it decides whether a still frame
/// costs nothing or a whole new picture).
pub fn animation_tolerance(quality: Option<u32>) -> u8 {
    match quality {
        None => 2,
        Some(q) => ((100 - q.min(100)) / 25) as u8,
    }
}

/// The engine sequence an export reads.
pub(crate) struct Target<'a> {
    pub(crate) session: &'a Session,
    pub(crate) seq: ItemId,
}

/// Export sequence `seq` of `session` with `preset` to `path`. See
/// [`crate::export`].
pub(crate) fn export_sequence(
    session: &Session,
    seq: ItemId,
    preset: &ExportPreset,
    path: &Path,
    progress: impl Fn(f64, Option<f64>),
    cancel: &AtomicBool,
) -> Result<PathBuf, ExportError> {
    register_export();
    // One export at a time per process: the GPU export renderers share one
    // wgpu device, and two exports building compositors on it at once trip
    // wgpu's error-scope check (seen in this crate's tests). The core's
    // queue runs one job at a time anyway; a second caller waits here and
    // still sees its cancel flag.
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let _turn = loop {
        match ONE_AT_A_TIME.try_lock() {
            Ok(g) => break g,
            Err(TryLockError::Poisoned(p)) => break p.into_inner(),
            Err(TryLockError::WouldBlock) => {
                if cancel.load(Ordering::Relaxed) {
                    return Err(ExportError::Cancelled);
                }
                std::thread::sleep(POLL);
            }
        }
    };
    let target = Target { session, seq };
    let (settings, size) = settings_for(&target, preset, path)?;
    if !filmcraft_export::available(settings.format) {
        return Err(ExportError::Unavailable(format!(
            "{} export needs a hardware encoder this machine does not offer",
            settings.format.label()
        )));
    }
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).map_err(|e| ExportError::Io(e.to_string()))?;
    }
    let result = match preset.format {
        ExportFormat::Webp | ExportFormat::Gif => {
            let tolerance = animation_tolerance(preset.quality);
            let invalid = |e: &dyn std::fmt::Display| ExportError::Invalid(e.to_string());
            let anim = if preset.format == ExportFormat::Gif {
                let mut a = AnimatedGif::new(size.0, size.1).map_err(|e| invalid(&e))?;
                a.set_tolerance(tolerance);
                Anim::Gif(a)
            } else {
                let mut a = AnimatedWebp::new(size.0, size.1).map_err(|e| invalid(&e))?;
                a.set_tolerance(tolerance);
                Anim::Webp(a)
            };
            super::frames::export_frames(&target, settings, size, anim, path, &progress, cancel)
        }
        _ => run(&target, settings, &progress, cancel).map(|_| ()),
    };
    match result {
        Ok(()) => {
            progress(1.0, None);
            Ok(path.to_path_buf())
        }
        Err(e) => {
            let _ = std::fs::remove_file(path);
            Err(e)
        }
    }
}

/// The engine settings for `preset`, through `file.exportMedia`'s own
/// parameter parser, and the output frame size.
pub(crate) fn settings_for(
    target: &Target<'_>,
    preset: &ExportPreset,
    path: &Path,
) -> Result<(ExportSettings, (u32, u32)), ExportError> {
    let project = &target.session.project;
    let q = project
        .sequence(target.seq)
        .ok_or_else(|| ExportError::Invalid("the project has no such sequence".into()))?;
    let source = (q.settings.width, q.settings.height);
    let rate = q.settings.frame_rate;
    let source_fps = if rate.den > 0 {
        rate.num as f64 / rate.den as f64
    } else {
        60.0
    };
    let path_str = path
        .to_str()
        .ok_or_else(|| ExportError::Invalid("the path is not UTF-8".into()))?;
    if let Some(fps) = preset.fps
        && !(fps.is_finite() && (1.0..=240.0).contains(&fps))
    {
        return Err(ExportError::Invalid(format!(
            "frame rate {fps} outside 1 to 240"
        )));
    }
    let even = preset.format == ExportFormat::Mp4;
    let size = output_size(source, preset.max_width_px, preset.max_height_px, even);
    let mut fps = preset
        .fps
        .map_or(source_fps, |f| f.min(source_fps.max(1.0)));
    // GIF delays are whole centiseconds and browsers show under 2 cs as
    // 10 cs: at most 50 frames a second.
    let gif_cap = preset.format == ExportFormat::Gif && fps > 50.0;
    if gif_cap {
        fps = 50.0;
    }
    let mut p = json!({ "path": path_str, "range": "entire" });
    match preset.format {
        ExportFormat::Mp4 => {
            let codec = preset.codec.unwrap_or(VideoCodec::Hevc);
            p["format"] = json!(if codec == VideoCodec::H264 {
                "h264"
            } else {
                "hevc"
            });
            p["hardwareEncoding"] = json!("auto");
            p["gpuRendering"] = json!("auto");
            p["audio"] = json!(preset.audio);
            p["audioCodec"] = json!("aac");
            p["bitrateMode"] = json!("vbr1Pass");
            p["bitrateKbps"] = json!(preset.bitrate_kbps(size.0, size.1, fps));
            p["keyframeDistance"] = json!((fps * 2.0).round().max(1.0) as u32);
        }
        ExportFormat::Gif | ExportFormat::Webp => {
            p["format"] = json!("gif");
            p["gpuRendering"] = json!("auto");
            p["audio"] = json!(false);
        }
        ExportFormat::M4a => {
            p["format"] = json!("aac");
        }
        ExportFormat::Wav => {
            p["format"] = json!("wav");
        }
    }
    if preset.format.has_video() {
        if size != source {
            p["width"] = json!(size.0);
            p["height"] = json!(size.1);
        }
        if preset.fps.is_some() || gif_cap {
            p["fps"] = json!(fps);
        }
    }
    let (_, mut settings) = settings_from_params(target.session, &p, CMD)
        .map_err(|e| ExportError::Invalid(e.to_string()))?;
    let (range, _) = range_param(target.session, project, target.seq, p.get("range"), &p, CMD)
        .map_err(|e| ExportError::Invalid(e.to_string()))?;
    settings.range = range;
    settings.path = path_str.to_string();
    if preset.format.has_video() && size != source {
        // The size keeps the aspect to within rounding: stretch that last
        // pixel rather than letterbox it, and scale with an area filter.
        settings.scaling = Scaling::StretchToFill;
        settings.max_render_quality = true;
    }
    Ok((settings, size))
}

/// A running engine export on its own thread.
pub(crate) struct Job {
    pub(crate) progress: Arc<Progress>,
    handle: Option<JoinHandle<filmcraft_export::Result<Report>>>,
}

impl Job {
    /// Starts exporting with `settings` on a new thread, from a snapshot of
    /// the project (later edits do not reach it). Media is read through
    /// the export's own decoders, as the engine's background exports do,
    /// so a preview keeps its own.
    pub(crate) fn start(
        target: &Target<'_>,
        settings: ExportSettings,
    ) -> Result<Self, ExportError> {
        let s = target.session;
        let project = s.project.clone();
        let provider = s
            .media
            .full_res_provider(project.clone(), s.services.clone())
            .own_sources();
        let progress = Arc::new(Progress::default());
        let prog = progress.clone();
        let seq = target.seq;
        let handle = std::thread::Builder::new()
            .name("showoff-export".into())
            .spawn(move || {
                filmcraft_export::on_own_threads(settings.max_threads, || {
                    filmcraft_export::export(&project, seq, &settings, &provider, &prog)
                })
            })
            .map_err(|e| ExportError::Engine(format!("cannot start the export thread: {e}")))?;
        Ok(Self {
            progress,
            handle: Some(handle),
        })
    }

    pub(crate) fn is_finished(&self) -> bool {
        self.handle.as_ref().is_none_or(JoinHandle::is_finished)
    }

    pub(crate) fn cancel(&self) {
        self.progress.cancel.store(true, Ordering::Relaxed);
    }

    /// Waits for the thread and maps its result.
    pub(crate) fn join(mut self, cancelled: bool) -> Result<Report, ExportError> {
        let r = match self.handle.take().map(JoinHandle::join) {
            Some(Ok(r)) => r,
            Some(Err(_)) => Err(filmcraft_export::ExportError::Encode(
                "the export thread panicked".into(),
            )),
            None => Err(filmcraft_export::ExportError::Cancelled),
        };
        // Free the GPU export renderer and its device now that the job is
        // over (upstream's job guard does the same).
        filmcraft_export::release_idle_renderers();
        match r {
            Ok(rep) => Ok(rep),
            Err(_) if cancelled => Err(ExportError::Cancelled),
            Err(filmcraft_export::ExportError::Cancelled) => Err(ExportError::Cancelled),
            Err(filmcraft_export::ExportError::Io(e)) => Err(ExportError::Io(e)),
            Err(e) => Err(ExportError::Engine(e.to_string())),
        }
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        if let Some(h) = self.handle.take() {
            self.progress.cancel.store(true, Ordering::Relaxed);
            let _ = h.join();
            filmcraft_export::release_idle_renderers();
        }
    }
}

/// Calls `progress` at most every [`REPORT_EVERY`].
pub(crate) struct Reporter<'a> {
    f: &'a dyn Fn(f64, Option<f64>),
    last: Option<Instant>,
}

impl<'a> Reporter<'a> {
    pub(crate) fn new(f: &'a dyn Fn(f64, Option<f64>)) -> Self {
        Self { f, last: None }
    }

    pub(crate) fn report(&mut self, fraction: f64, eta: Option<f64>) {
        let now = Instant::now();
        if self
            .last
            .is_none_or(|t| now.duration_since(t) >= REPORT_EVERY)
        {
            self.last = Some(now);
            (self.f)(fraction.clamp(0.0, 1.0), eta);
        }
    }
}

/// Runs an engine export to its end, reporting and watching `cancel`.
pub(crate) fn run(
    target: &Target<'_>,
    settings: ExportSettings,
    progress: &dyn Fn(f64, Option<f64>),
    cancel: &AtomicBool,
) -> Result<Report, ExportError> {
    let job = Job::start(target, settings)?;
    let mut rep = Reporter::new(progress);
    let mut cancelled = false;
    while !job.is_finished() {
        if !cancelled && cancel.load(Ordering::Relaxed) {
            cancelled = true;
            job.cancel();
        }
        let p = &job.progress;
        rep.report(f64::from(p.fraction()), p.eta().map(|d| d.as_secs_f64()));
        std::thread::sleep(POLL);
    }
    job.join(cancelled || cancel.load(Ordering::Relaxed))
}
