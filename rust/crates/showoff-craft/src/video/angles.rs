//! The angle grid of a show (wave 20261201054417): every live angle at the
//! playhead, drawn side by side into one texture for the editor's angle
//! viewer.
//!
//! It is a [`VideoProject`] and a [`VideoPreview`] of its own over a scene
//! made here: one video track per angle, its whole recording placed so that
//! **timeline time is show time** (a source starts at its `show_offset_us`)
//! and fitted into its cell, over a dark background. A refresh is one seek
//! of that preview to the show time under the editor's playhead, so the
//! decoders stay open between refreshes and a refresh while playing decodes
//! forward from the last one. Refreshes are coalesced (the newest wins) and
//! held to at most `max_fps` a second.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use showoff_timeline::{TrackKind, VideoDocument};

use super::lower::{Facts, fit};
use super::preview::{AudioMode, Present, PreviewOptions, VideoPreview};
use super::project::VideoProject;
use super::scene::{MediaClip, Scene};
use crate::error::CraftError;
use crate::gpu::Gpu;
use crate::surface::Surface;

/// Default texture width, pixels (the contract's `width` default).
pub const ANGLE_GRID_WIDTH: u32 = 960;

/// How an [`AngleGrid`] is opened.
#[derive(Clone)]
pub struct AngleGridOptions {
    /// Device to composite on; the shared one when `None`.
    pub gpu: Option<Arc<Gpu>>,
    /// Most refreshes a second from [`AngleGrid::request`] (15).
    pub max_fps: f64,
    /// Pixels between cells (4).
    pub gap_px: u32,
    /// Behind and between the cells, and in a cell whose source has no
    /// frame at that time.
    pub background: [u8; 3],
}

impl Default for AngleGridOptions {
    fn default() -> Self {
        Self {
            gpu: None,
            max_fps: 15.0,
            gap_px: 4,
            background: [0x16, 0x16, 0x16],
        }
    }
}

/// One angle's cell in the texture, pixels.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AngleCell {
    /// The angle's id (`VideoDocument.angles[].id`).
    pub angle: String,
    /// Its label.
    pub label: String,
    /// Its media id.
    pub media: String,
    /// Left edge of the cell.
    pub x: u32,
    /// Top edge of the cell.
    pub y: u32,
    /// Cell width.
    pub width: u32,
    /// Cell height.
    pub height: u32,
}

/// Where every angle is drawn: the contract's `AnglesInfo`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AngleLayout {
    /// Texture width.
    pub width: u32,
    /// Texture height.
    pub height: u32,
    /// The cells, in the document's angle order, row by row.
    pub angles: Vec<AngleCell>,
}

/// Counters since the grid was opened (or since [`AngleGrid::reset_stats`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AngleGridStats {
    /// Refreshes drawn.
    pub refreshes: u64,
    /// Requests dropped because a newer one came before they were drawn.
    pub coalesced: u64,
    /// Milliseconds per refresh (decode, composite, GPU wait), most recent
    /// last, at most 4096.
    pub refresh_ms: Vec<f64>,
}

/// One angle as the grid draws it.
#[derive(Debug, Clone, PartialEq)]
struct Source {
    angle: String,
    label: String,
    media: String,
    path: PathBuf,
    offset_us: i64,
    duration_us: i64,
    size: Option<(u32, u32)>,
}

/// Show time under each stretch of the program track.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct ShowClock {
    /// `(start_us, end_us, show_us at start (None: not live), speed)` of the
    /// program clips, by start.
    clips: Vec<(i64, i64, Option<i64>, f64)>,
}

impl ShowClock {
    /// The clock of `doc`'s program (its first video track).
    pub(crate) fn of(doc: &VideoDocument) -> Self {
        Self::with_offsets(doc, &compat::show_offsets(doc))
    }

    /// The clock of `doc`'s program with these media offsets.
    fn with_offsets(doc: &VideoDocument, offsets: &[(String, Option<i64>)]) -> Self {
        let offset_of = |media: &str| {
            offsets
                .iter()
                .find(|(m, _)| m == media)
                .and_then(|(_, o)| *o)
        };
        let mut clips: Vec<(i64, i64, Option<i64>, f64)> = doc
            .tracks
            .iter()
            .find(|t| t.kind == TrackKind::Video)
            .map(|t| {
                t.clips
                    .iter()
                    .map(|c| {
                        (
                            c.start_us,
                            c.end_us(),
                            // As `VideoDocument::clip_show_time`: every
                            // program clip (a slide visit's source time is
                            // its show time) is in show time.
                            Some(offset_of(&c.media).unwrap_or(0) + c.source_in_us),
                            c.speed,
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        clips.sort_by_key(|c| c.0);
        Self { clips }
    }

    /// The show time at timeline time `t_us`: on a program clip, its
    /// source time plus its media's `show_offset_us` (as
    /// `VideoDocument::show_time_at`); in a gap, the show time runs on from
    /// the clip before it (else back from the one after it, else it is the
    /// timeline time).
    pub(crate) fn show_us(&self, t_us: i64) -> i64 {
        let at = |c: &(i64, i64, Option<i64>, f64), t: i64| {
            c.2.map(|s| s + ((t - c.0) as f64 * c.3).round() as i64)
        };
        if let Some(c) = self.clips.iter().find(|c| c.0 <= t_us && t_us < c.1)
            && let Some(s) = at(c, t_us)
        {
            return s;
        }
        if let Some(c) = self
            .clips
            .iter()
            .rev()
            .find(|c| c.1 <= t_us && c.2.is_some())
            && let Some(s) = at(c, c.1)
        {
            return s + (t_us - c.1);
        }
        if let Some(c) = self.clips.iter().find(|c| c.0 > t_us && c.2.is_some())
            && let Some(s) = c.2
        {
            return s - (c.0 - t_us);
        }
        t_us
    }
}

/// The show time at timeline time `t_us` of a show document: what the
/// angle grid draws for the editor's playhead (see [`AngleGrid`]).
pub fn show_time_at(doc: &VideoDocument, t_us: i64) -> i64 {
    ShowClock::of(doc).show_us(t_us)
}

enum Msg {
    Request(i64),
    Render(i64, Sender<Result<(), CraftError>>),
    Stats(bool, Sender<AngleGridStats>),
    Quit,
}

/// Every live angle of a show at the playhead, in one texture.
///
/// Open it with the show document; [`AngleGrid::attach`] the texture's
/// present function; call [`AngleGrid::request`] with the editor's
/// playhead on every playhead event (it draws at most `max_fps` a second,
/// the newest time wins) or [`AngleGrid::render`] where the reply must mean
/// "on screen"; [`AngleGrid::sync`] after every edit of the document.
/// `layout` gives the cells.
pub struct AngleGrid {
    project: VideoProject,
    preview: Arc<VideoPreview>,
    clock: Arc<Mutex<ShowClock>>,
    sources: Vec<Source>,
    layout: AngleLayout,
    width: u32,
    options: AngleGridOptions,
    bundle: PathBuf,
    tx: Sender<Msg>,
    thread: Option<JoinHandle<()>>,
}

impl AngleGrid {
    /// Open the grid for show `doc` (media paths relative to `bundle`) at
    /// `width` pixels wide (64 to 4096; the height follows from the
    /// angles and the output's aspect). Imports every angle's media and
    /// draws show time 0; blocks until that is on screen.
    pub fn open(
        doc: &VideoDocument,
        bundle: &Path,
        width: u32,
        options: AngleGridOptions,
    ) -> Result<Self, CraftError> {
        let width = width.clamp(64, 4096) & !1;
        let sources = sources_of(doc, bundle);
        let aspect = aspect_of(doc);
        let layout = layout_for(&sources, width, aspect, options.gap_px);
        let media: Vec<(String, PathBuf)> = sources
            .iter()
            .map(|s| (s.media.clone(), s.path.clone()))
            .collect();
        let project = VideoProject::open_scene(&media, (layout.width, layout.height), &|facts| {
            grid_scene(&sources, &layout, options.background, facts)
        })?;
        let preview = Arc::new(VideoPreview::open_with(
            &project,
            PreviewOptions {
                gpu: options.gpu.clone(),
                audio: AudioMode::Off,
                plan_whole: false,
            },
            true,
        )?);
        let clock = Arc::new(Mutex::new(ShowClock::of(doc)));
        let (tx, rx) = mpsc::channel();
        let thread = {
            let preview = Arc::clone(&preview);
            let every = Duration::from_secs_f64(1.0 / options.max_fps.clamp(1.0, 120.0));
            std::thread::Builder::new()
                .name("showoff-angle-grid".into())
                .spawn(move || run(&preview, &rx, every))
                .map_err(|e| CraftError::Gpu(format!("cannot start the angle grid thread: {e}")))?
        };
        Ok(Self {
            project,
            preview,
            clock,
            sources,
            layout,
            width,
            options,
            bundle: bundle.to_path_buf(),
            tx,
            thread: Some(thread),
        })
    }

    /// The texture size and every angle's cell.
    pub fn layout(&self) -> AngleLayout {
        self.layout.clone()
    }

    /// Hand every refresh from now on to `present` (`None`: stop), starting
    /// with the one on screen. Surfaces are the texture's size (`layout`).
    pub fn attach(&self, present: Option<Present>) -> Result<(), CraftError> {
        self.preview.attach(present)
    }

    /// Draw the angles at timeline time `t_us` of the document last synced
    /// and answer once it is on screen (not held to `max_fps`).
    pub fn render(&self, t_us: i64) -> Result<(), CraftError> {
        let show = self.show_us(t_us);
        let (tx, rx) = mpsc::channel();
        self.tx
            .send(Msg::Render(show, tx))
            .map_err(|_| CraftError::Gpu("the angle grid thread stopped".into()))?;
        rx.recv()
            .map_err(|_| CraftError::Gpu("the angle grid thread stopped".into()))?
    }

    /// Draw the angles at timeline time `t_us` soon: at once when the last
    /// refresh is older than `1 / max_fps`, else when it is; a newer request
    /// before then replaces this one. Returns at once.
    pub fn request(&self, t_us: i64) {
        let show = self.show_us(t_us);
        let _ = self.tx.send(Msg::Request(show));
    }

    /// The show time drawn for timeline time `t_us`.
    pub fn show_us(&self, t_us: i64) -> i64 {
        self.clock
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .show_us(t_us)
    }

    /// Follow an edit of the document: the show time under the program
    /// changes at once; a change of angles (added, removed, relabelled, a
    /// new take) rebuilds the grid. Returns whether the layout changed (the
    /// texture may have a new size; read `layout` again). Does not draw:
    /// request a refresh after it.
    pub fn sync(&mut self, doc: &VideoDocument) -> Result<bool, CraftError> {
        *self.clock.lock().unwrap_or_else(|e| e.into_inner()) = ShowClock::of(doc);
        let sources = sources_of(doc, &self.bundle);
        let layout = layout_for(&sources, self.width, aspect_of(doc), self.options.gap_px);
        if sources == self.sources && layout == self.layout {
            return Ok(false);
        }
        let media: Vec<(String, PathBuf)> = sources
            .iter()
            .map(|s| (s.media.clone(), s.path.clone()))
            .collect();
        let background = self.options.background;
        self.project.sync_made_scene(&media, &|facts| {
            grid_scene(&sources, &layout, background, facts)
        })?;
        let changed = layout != self.layout;
        self.sources = sources;
        self.layout = layout;
        Ok(changed)
    }

    /// The surface holding the refresh on screen.
    pub fn surface(&self) -> Option<Surface> {
        self.preview.surface()
    }

    /// Refresh counters.
    pub fn stats(&self) -> AngleGridStats {
        self.ask_stats(false)
    }

    /// Refresh counters, then zero them.
    pub fn reset_stats(&self) -> AngleGridStats {
        self.ask_stats(true)
    }

    fn ask_stats(&self, reset: bool) -> AngleGridStats {
        let (tx, rx) = mpsc::channel();
        if self.tx.send(Msg::Stats(reset, tx)).is_err() {
            return AngleGridStats::default();
        }
        rx.recv().unwrap_or_default()
    }
}

impl Drop for AngleGrid {
    fn drop(&mut self) {
        let _ = self.tx.send(Msg::Quit);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// The grid's thread: draws requests no closer together than `every`.
fn run(preview: &VideoPreview, rx: &Receiver<Msg>, every: Duration) {
    let mut stats = AngleGridStats::default();
    let mut pending: Option<i64> = None;
    let mut last: Option<Instant> = None;
    let draw = |show: i64, stats: &mut AngleGridStats, last: &mut Option<Instant>| {
        let t0 = Instant::now();
        let r = preview.seek(show.max(0), false).map(|_| ());
        *last = Some(t0);
        stats.refreshes += 1;
        stats.refresh_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
        if stats.refresh_ms.len() > 4096 {
            stats.refresh_ms.remove(0);
        }
        r
    };
    loop {
        let msg = match pending {
            Some(_) => {
                let wait = last.map_or(Duration::ZERO, |t| every.saturating_sub(t.elapsed()));
                match rx.recv_timeout(wait) {
                    Ok(m) => Some(m),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
            None => match rx.recv() {
                Ok(m) => Some(m),
                Err(_) => return,
            },
        };
        match msg {
            None => {
                if let Some(show) = pending.take() {
                    let _ = draw(show, &mut stats, &mut last);
                }
            }
            Some(Msg::Quit) => return,
            Some(Msg::Request(show)) => {
                if pending.replace(show).is_some() {
                    stats.coalesced += 1;
                }
                let due = last.is_none_or(|t| t.elapsed() >= every);
                if due && let Some(show) = pending.take() {
                    let _ = draw(show, &mut stats, &mut last);
                }
            }
            Some(Msg::Render(show, reply)) => {
                if pending.take().is_some() {
                    stats.coalesced += 1;
                }
                let _ = reply.send(draw(show, &mut stats, &mut last));
            }
            Some(Msg::Stats(reset, reply)) => {
                let _ = reply.send(stats.clone());
                if reset {
                    stats = AngleGridStats::default();
                }
            }
        }
    }
}

/// The output's aspect (width over height).
fn aspect_of(doc: &VideoDocument) -> f64 {
    let w = f64::from(doc.output.width_px.max(1));
    let h = f64::from(doc.output.height_px.max(1));
    (w / h).clamp(0.1, 10.0)
}

/// The angles of `doc` with their media.
fn sources_of(doc: &VideoDocument, bundle: &Path) -> Vec<Source> {
    let offsets = compat::show_offsets(doc);
    let angles = compat::angles(doc);
    angles
        .into_iter()
        .filter_map(|(angle, media, label)| {
            let m = doc.media(&media)?;
            let p = Path::new(&m.path);
            let path = if p.is_absolute() {
                p.to_path_buf()
            } else {
                bundle.join(p)
            };
            let offset_us = offsets
                .iter()
                .find(|(id, _)| *id == media)
                .and_then(|(_, o)| *o)
                .unwrap_or(0);
            Some(Source {
                angle,
                label,
                media,
                path,
                offset_us,
                duration_us: m.duration_us,
                size: m.width_px.zip(m.height_px).filter(|s| s.0 > 0 && s.1 > 0),
            })
        })
        .collect()
}

/// Columns and rows for `n` cells: as square as possible, wider than tall.
pub(crate) fn grid_shape(n: usize) -> (u32, u32) {
    if n == 0 {
        return (1, 1);
    }
    let cols = (n as f64).sqrt().ceil() as usize;
    let rows = n.div_ceil(cols);
    (cols as u32, rows as u32)
}

/// The cells of `sources` in a texture `width` wide, each of `aspect`.
fn layout_for(sources: &[Source], width: u32, aspect: f64, gap: u32) -> AngleLayout {
    let (cols, rows) = grid_shape(sources.len());
    let gap = gap.min(width / 8);
    let cell_w = ((width - gap * (cols - 1)) / cols).max(2);
    let cell_h = ((f64::from(cell_w) / aspect).round() as u32).max(2);
    let height = (cell_h * rows + gap * (rows - 1)).max(2);
    let height = height + (height & 1);
    let angles = sources
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let (c, r) = (i as u32 % cols, i as u32 / cols);
            AngleCell {
                angle: s.angle.clone(),
                label: s.label.clone(),
                media: s.media.clone(),
                x: c * (cell_w + gap),
                y: r * (cell_h + gap),
                width: cell_w,
                height: cell_h,
            }
        })
        .collect();
    AngleLayout {
        width,
        height,
        angles,
    }
}

/// The grid as a scene: a background matte, then one track per angle with
/// its whole recording from its show offset, fitted into its cell.
fn grid_scene(
    sources: &[Source],
    layout: &AngleLayout,
    background: [u8; 3],
    facts: &dyn Fn(&str) -> Option<Facts>,
) -> Scene {
    let mut video = Vec::with_capacity(sources.len());
    let mut end = 1_000_000i64;
    let mut fps = (30i64, 1i64);
    for (s, cell) in sources.iter().zip(&layout.angles) {
        let f = facts(&s.media);
        if let Some(r) = f.and_then(|f| f.fps)
            && r.0 > 0
            && r.1 > 0
            && r.0 <= 60 * r.1
            && r.0 * fps.1 > fps.0 * r.1
        {
            fps = r;
        }
        let size = f.and_then(|f| f.size).or(s.size).unwrap_or((1920, 1080));
        let place = fit(size, (cell.width, cell.height), false);
        let source_in = (-s.offset_us).max(0);
        let start = s.offset_us.max(0);
        let len = s.duration_us - source_in;
        if len <= 0 {
            video.push(Vec::new());
            continue;
        }
        end = end.max(start + len);
        video.push(vec![MediaClip {
            media: s.media.clone(),
            audio_stream: None,
            start_us: start,
            len_us: len,
            source_in_us: source_in,
            speed: 1.0,
            gain_db: 0.0,
            centre: (
                f64::from(cell.x) + place.offset.0 + f64::from(size.0) * place.scale / 2.0,
                f64::from(cell.y) + place.offset.1 + f64::from(size.1) * place.scale / 2.0,
            ),
            scale: place.scale,
            hold_us: None,
        }]);
    }
    Scene {
        frame: (layout.width, layout.height),
        fps,
        background: Some((background, end)),
        media: sources
            .iter()
            .map(|s| (s.media.clone(), s.path.clone()))
            .collect(),
        video,
        audio: Vec::new(),
        under: Vec::new(),
        camera: None,
        over: Vec::new(),
    }
}

/// What this module reads of the M5 document fields (`angles`, a media's
/// `show_offset_us`), in one place.
mod compat {
    use showoff_timeline::VideoDocument;

    /// `(angle id, media id, label)` of every angle, in order.
    pub(super) fn angles(doc: &VideoDocument) -> Vec<(String, String, String)> {
        doc.angles
            .iter()
            .map(|a| (a.id.clone(), a.media.clone(), a.label.clone()))
            .collect()
    }

    /// Every media id with its show offset (`None`: not placed in show
    /// time, a slide).
    pub(super) fn show_offsets(doc: &VideoDocument) -> Vec<(String, Option<i64>)> {
        doc.media
            .iter()
            .map(|m| (m.id.clone(), m.show_offset_us))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_shapes() {
        assert_eq!(grid_shape(1), (1, 1));
        assert_eq!(grid_shape(2), (2, 1));
        assert_eq!(grid_shape(3), (2, 2));
        assert_eq!(grid_shape(4), (2, 2));
        assert_eq!(grid_shape(5), (3, 2));
        assert_eq!(grid_shape(6), (3, 2));
    }

    #[test]
    fn show_time_runs_through_slides() {
        // live 0..2 s at offset 0.1 s from source 0; a gap 2..3 s; live
        // 3..5 s of another source (offset 0.2 s) from source 2.8 s.
        let clock = ShowClock {
            clips: vec![
                (0, 2_000_000, Some(100_000), 1.0),
                (3_000_000, 5_000_000, Some(3_000_000), 1.0),
            ],
        };
        assert_eq!(clock.show_us(500_000), 600_000);
        assert_eq!(clock.show_us(2_500_000), 2_600_000);
        assert_eq!(clock.show_us(4_000_000), 4_000_000);
        assert_eq!(clock.show_us(6_000_000), 6_000_000);
        let gap_first = ShowClock {
            clips: vec![(1_000_000, 2_000_000, Some(1_000_000), 1.0)],
        };
        assert_eq!(gap_first.show_us(400_000), 400_000);
        assert_eq!(ShowClock::default().show_us(7), 7);
    }
}
