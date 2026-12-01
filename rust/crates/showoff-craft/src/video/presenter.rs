//! The presenter of a narration pass (wave 20261201002821, decision 6): the
//! current slide (an image held, or a video playing from a source time with
//! its sound and then holding its last frame) with the live annotations
//! over it, rendered by the engine at the storyboard's output size into
//! pooled IOSurfaces.
//!
//! It is a [`VideoProject`] and a [`VideoPreview`] over a small document
//! made for the slide on screen: the storyboard's media (all imported at
//! open, so a slide change imports nothing), one clip of the slide from the
//! source time it is shown at, the storyboard's own annotations on that
//! media, and the live ones. A worker thread owns both and applies at most
//! one live change per frame (newer changes replace older ones waiting).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use showoff_annot::ObjectId;
use showoff_timeline::{Clip, DocKind, MediaKind, StreamKind, Track, TrackKind, VideoDocument};

use super::fx::FxLayers;
use super::preview::{AudioMode, Present, PreviewOptions, VideoPreview};
use super::project::VideoProject;
use crate::error::CraftError;
use crate::gpu::Gpu;
use crate::surface::Surface;

/// How long a slide's clip is in the presenter's document: longer than any
/// pass (the slide stays until the next `show`).
const SLIDE_US: i64 = 6 * 3600 * 1_000_000;
/// Live objects get ids from here up, so they never meet the storyboard's.
const LIVE_IDS: u64 = 1 << 40;
/// Least time between two live syncs: one frame at 60 Hz.
const LIVE_EVERY: Duration = Duration::from_micros(16_667);

/// How a [`Presenter`] is opened.
#[derive(Clone, Default)]
pub struct PresenterOptions {
    /// Device to composite on; the shared one when `None`.
    pub gpu: Option<Arc<Gpu>>,
    /// Where a video slide's sound goes.
    pub audio: AudioMode,
}

/// What the presenter shows.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PresenterState {
    /// The slide's media id (`None` before the first `show`).
    pub media: Option<String>,
    /// Source time of the slide on screen, microseconds. For an image it
    /// runs with the clock too (the source range of an image is free).
    pub source_us: i64,
    /// A video slide is playing (not paused, not holding).
    pub playing: bool,
    /// A video slide has reached its end and shows its last frame.
    pub held: bool,
    /// Paused (`pause`).
    pub paused: bool,
}

enum Msg {
    Attach(Option<Present>, Sender<Result<(), CraftError>>),
    Show {
        media: String,
        source_us: i64,
        live: showoff_annot::Document,
        reply: Sender<Result<PresenterState, CraftError>>,
    },
    Live(
        showoff_annot::Document,
        Option<Sender<Result<(), CraftError>>>,
    ),
    Blank(Sender<Result<PresenterState, CraftError>>),
    Pause(Sender<Result<PresenterState, CraftError>>),
    Resume(Sender<Result<PresenterState, CraftError>>),
    State(Sender<PresenterState>),
    Surface(Sender<Option<Surface>>),
    Quit,
}

/// The presenter of a narration pass. All calls are messages to its worker
/// thread; dropping it stops the threads and the sound.
pub struct Presenter {
    tx: Sender<Msg>,
    frame: (u32, u32),
    thread: Option<JoinHandle<()>>,
}

impl Presenter {
    /// Open the presenter for storyboard `doc` (media paths relative to
    /// `bundle`). Imports every media of the document and draws the
    /// background; blocks until that is on screen.
    pub fn open(
        doc: &VideoDocument,
        bundle: &Path,
        options: PresenterOptions,
    ) -> Result<Self, CraftError> {
        let base = doc.clone();
        let bundle = bundle.to_path_buf();
        let (tx, rx) = mpsc::channel();
        let (ready_tx, ready_rx) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("showoff-presenter".into())
            .spawn(move || match Worker::new(base, bundle, options) {
                Ok(mut w) => {
                    let _ = ready_tx.send(Ok(w.project.frame_size()));
                    w.run(rx);
                }
                Err(e) => {
                    let _ = ready_tx.send(Err(e));
                }
            })
            .map_err(|e| CraftError::Gpu(format!("cannot start the presenter thread: {e}")))?;
        let frame = ready_rx
            .recv()
            .map_err(|_| CraftError::Gpu("the presenter thread stopped".into()))??;
        Ok(Self {
            tx,
            frame,
            thread: Some(thread),
        })
    }

    fn ask<T>(&self, make: impl FnOnce(Sender<T>) -> Msg) -> Result<T, CraftError> {
        let (tx, rx) = mpsc::channel();
        self.tx
            .send(make(tx))
            .map_err(|_| CraftError::Gpu("the presenter thread stopped".into()))?;
        rx.recv()
            .map_err(|_| CraftError::Gpu("the presenter thread stopped".into()))
    }

    /// The size of every frame: the storyboard's output size.
    pub fn frame_size(&self) -> (u32, u32) {
        self.frame
    }

    /// Hand every frame from now on to `present` (`None`: stop), starting
    /// with the frame on screen.
    pub fn attach(&self, present: Option<Present>) -> Result<(), CraftError> {
        self.ask(|tx| Msg::Attach(present, tx))?
    }

    /// Show the slide of media `media` from source time `source_us` with
    /// `live` over it, and answer once it is on screen. An image is held; a
    /// video plays from there with its sound (unless paused) and holds its
    /// last frame at the end. `live` is in the slide's pixels; every object
    /// in it is drawn (its timing is ignored).
    pub fn show(
        &self,
        media: &str,
        source_us: i64,
        live: &showoff_annot::Document,
    ) -> Result<PresenterState, CraftError> {
        self.ask(|reply| Msg::Show {
            media: media.to_owned(),
            source_us,
            live: live.clone(),
            reply,
        })?
    }

    /// Show no slide: the background colour alone, silent (a show's stage
    /// while a live scene is on, wave 20261201054417 decision 8). Live
    /// annotations are dropped; the next [`Presenter::show`] brings a
    /// slide back. Answers once the blank frame is on screen.
    pub fn blank(&self) -> Result<PresenterState, CraftError> {
        self.ask(Msg::Blank)?
    }

    /// The live annotations changed. Returns at once; the change is drawn
    /// on the next frame (changes closer together than a frame are
    /// coalesced, the newest wins).
    pub fn set_live(&self, live: &showoff_annot::Document) {
        let _ = self.tx.send(Msg::Live(live.clone(), None));
    }

    /// [`Presenter::set_live`], answering once the change is on screen.
    pub fn set_live_wait(&self, live: &showoff_annot::Document) -> Result<(), CraftError> {
        self.ask(|tx| Msg::Live(live.clone(), Some(tx)))?
    }

    /// Stop the clock: a video slide stops where it is.
    pub fn pause(&self) -> Result<PresenterState, CraftError> {
        self.ask(Msg::Pause)?
    }

    /// Start the clock again where it stopped.
    pub fn resume(&self) -> Result<PresenterState, CraftError> {
        self.ask(Msg::Resume)?
    }

    /// What is on screen now.
    pub fn state(&self) -> PresenterState {
        self.ask(Msg::State).unwrap_or_default()
    }

    /// The surface holding the frame on screen.
    pub fn surface(&self) -> Option<Surface> {
        self.ask(Msg::Surface).ok().flatten()
    }
}

impl Drop for Presenter {
    fn drop(&mut self) {
        let _ = self.tx.send(Msg::Quit);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Someone waiting for a live change to be on screen.
type Waiter = Sender<Result<(), CraftError>>;

/// The slide on screen.
struct Slide {
    media: String,
    source_us: i64,
    video: bool,
    /// Source time of the media's last frame (video).
    end_us: i64,
}

struct Worker {
    base: VideoDocument,
    /// The base document with no clips and no annotations, the frame of
    /// every slide document.
    frame_doc: VideoDocument,
    project: VideoProject,
    preview: VideoPreview,
    slide: Option<Slide>,
    live: showoff_annot::Document,
    paused: bool,
    last_live: Option<Instant>,
}

impl Worker {
    fn new(
        base: VideoDocument,
        bundle: PathBuf,
        options: PresenterOptions,
    ) -> Result<Self, CraftError> {
        let mut frame_doc = base.clone();
        frame_doc.kind = DocKind::Storyboard;
        frame_doc.primary = None;
        frame_doc.annotations.objects.clear();
        // A show's live sources are not imported (they are being recorded,
        // or do not exist yet); only slides and clips are shown here.
        frame_doc.media.retain(|m| m.angle.is_none());
        frame_doc.angles.clear();
        frame_doc.scenes.clear();
        frame_doc.markers.clear();
        frame_doc.camera.keys.clear();
        frame_doc.camera.base = showoff_annot::Rect::new(
            0.0,
            0.0,
            f64::from(base.output.width_px),
            f64::from(base.output.height_px),
        );
        for t in &mut frame_doc.tracks {
            t.clips.clear();
        }
        let live = showoff_annot::Document {
            objects: Vec::new(),
            ..base.annotations.clone()
        };
        let first = slide_doc(&frame_doc, &base, None, &live);
        let project = VideoProject::open(&first, &bundle, &FxLayers::default())?;
        let preview = VideoPreview::open(
            &project,
            PreviewOptions {
                gpu: options.gpu,
                audio: options.audio,
                plan_whole: false,
            },
        )?;
        Ok(Self {
            base,
            frame_doc,
            project,
            preview,
            slide: None,
            live,
            paused: false,
            last_live: None,
        })
    }

    fn run(&mut self, rx: Receiver<Msg>) {
        // A live change waiting for its frame, with whoever waits for it.
        let mut pending: Option<(showoff_annot::Document, Vec<Waiter>)> = None;
        loop {
            let msg = match &pending {
                Some(_) => {
                    let wait = self
                        .last_live
                        .map_or(Duration::ZERO, |t| LIVE_EVERY.saturating_sub(t.elapsed()));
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
                    if let Some((live, waiters)) = pending.take() {
                        let r = self.apply_live(live, !waiters.is_empty());
                        for w in waiters {
                            let _ = w.send(again(&r));
                        }
                    }
                }
                Some(Msg::Quit) => return,
                Some(Msg::Live(live, waiter)) => {
                    let mut waiters = pending.take().map(|p| p.1).unwrap_or_default();
                    waiters.extend(waiter);
                    pending = Some((live, waiters));
                    let due = self.last_live.is_none_or(|t| t.elapsed() >= LIVE_EVERY);
                    if due && let Some((live, waiters)) = pending.take() {
                        let r = self.apply_live(live, !waiters.is_empty());
                        for w in waiters {
                            let _ = w.send(again(&r));
                        }
                    }
                }
                Some(Msg::Show {
                    media,
                    source_us,
                    live,
                    reply,
                }) => {
                    // The slide's own live document replaces any waiting.
                    if let Some((_, waiters)) = pending.take() {
                        for w in waiters {
                            let _ = w.send(Ok(()));
                        }
                    }
                    let _ = reply.send(self.show(media, source_us, live));
                }
                Some(Msg::Blank(reply)) => {
                    if let Some((_, waiters)) = pending.take() {
                        for w in waiters {
                            let _ = w.send(Ok(()));
                        }
                    }
                    let _ = reply.send(self.blank());
                }
                Some(Msg::Attach(present, reply)) => {
                    let _ = reply.send(self.preview.attach(present));
                }
                Some(Msg::Pause(reply)) => {
                    self.paused = true;
                    let r = self.preview.pause().map(|_| self.state());
                    let _ = reply.send(r);
                }
                Some(Msg::Resume(reply)) => {
                    self.paused = false;
                    let r = self.play_if_video().map(|_| self.state());
                    let _ = reply.send(r);
                }
                Some(Msg::State(reply)) => {
                    let _ = reply.send(self.state());
                }
                Some(Msg::Surface(reply)) => {
                    let _ = reply.send(self.preview.surface());
                }
            }
        }
    }

    fn sync(&mut self) -> Result<(), CraftError> {
        let media = self.slide.as_ref().map(|s| (s.media.clone(), s.source_us));
        let doc = slide_doc(
            &self.frame_doc,
            &self.base,
            media.as_ref().map(|(m, s)| (m.as_str(), *s)),
            &self.live,
        );
        self.project.sync(&doc, &FxLayers::default())?;
        Ok(())
    }

    fn show(
        &mut self,
        media: String,
        source_us: i64,
        live: showoff_annot::Document,
    ) -> Result<PresenterState, CraftError> {
        let m = self
            .base
            .media(&media)
            .ok_or_else(|| CraftError::Media(format!("unknown media `{media}`")))?;
        let video = m.kind == MediaKind::Video;
        let end_us = m.duration_us;
        self.slide = Some(Slide {
            media,
            source_us: source_us.max(0),
            video,
            end_us,
        });
        self.live = live;
        self.preview.pause()?;
        // The seek below draws the new slide; the sync must not wake the
        // preview to draw it once more at the old playhead first.
        let shared = self.project.shared();
        shared.set_quiet(true);
        let synced = self.sync();
        if synced.is_err() {
            shared.set_quiet(false);
        }
        synced?;
        self.last_live = Some(Instant::now());
        // The new slide from its first frame: the reply means on screen.
        let shown = self.preview.seek(0, false);
        shared.set_quiet(false);
        shown?;
        self.play_if_video()?;
        Ok(self.state())
    }

    fn blank(&mut self) -> Result<PresenterState, CraftError> {
        self.slide = None;
        self.live.objects.clear();
        self.preview.pause()?;
        let shared = self.project.shared();
        shared.set_quiet(true);
        let synced = self.sync();
        if synced.is_err() {
            shared.set_quiet(false);
        }
        synced?;
        self.last_live = Some(Instant::now());
        let shown = self.preview.seek(0, false);
        shared.set_quiet(false);
        shown?;
        Ok(self.state())
    }

    fn play_if_video(&mut self) -> Result<(), CraftError> {
        if !self.paused && self.slide.as_ref().is_some_and(|s| s.video) {
            self.preview.play(1.0)?;
        }
        Ok(())
    }

    fn apply_live(&mut self, live: showoff_annot::Document, wait: bool) -> Result<(), CraftError> {
        self.live = live;
        self.sync()?;
        self.last_live = Some(Instant::now());
        if wait && !self.preview.state().playing {
            self.preview.refresh()?;
        }
        Ok(())
    }

    fn state(&self) -> PresenterState {
        let p = self.preview.state();
        match &self.slide {
            None => PresenterState {
                paused: self.paused,
                ..PresenterState::default()
            },
            Some(s) => {
                let source_us = s.source_us + p.playhead_us;
                let held = s.video && source_us >= s.end_us;
                PresenterState {
                    media: Some(s.media.clone()),
                    source_us,
                    playing: p.playing && !held,
                    held,
                    paused: self.paused,
                }
            }
        }
    }
}

/// The document the presenter shows: `frame` (the storyboard without clips
/// or annotations) with one slide of `media` from source time `at` over the
/// whole of its timeline, the storyboard's annotations on that media and
/// every live object.
fn slide_doc(
    frame: &VideoDocument,
    base: &VideoDocument,
    slide: Option<(&str, i64)>,
    live: &showoff_annot::Document,
) -> VideoDocument {
    let mut doc = frame.clone();
    let Some((media, at)) = slide else {
        return doc;
    };
    let Some(m) = base.media(media) else {
        return doc;
    };
    // The slide's look (fill, gain) from its clip in the storyboard.
    let template = base
        .tracks
        .iter()
        .filter(|t| t.kind == TrackKind::Video)
        .flat_map(|t| &t.clips)
        .find(|c| c.media == media);
    let fill = template.is_some_and(|c| c.fill);
    let gain = template.map_or(0.0, |c| c.gain_db);
    let mut next = 1u64;
    let mut id = || {
        next += 1;
        next
    };
    let video_track = id();
    let mut video = Track {
        id: video_track,
        kind: TrackKind::Video,
        role: None,
        muted: false,
        gain_db: 0.0,
        clips: Vec::new(),
    };
    let mut audio_tracks: Vec<Track> = Vec::new();
    let slide_clip = |start: i64, source_in: i64, len: i64, hold: bool, id: u64| {
        let mut c = Clip::new(id, media, None, start, source_in, source_in + len);
        c.fill = fill;
        c.hold = hold;
        c.gain_db = gain;
        c
    };
    if m.kind == MediaKind::Video && m.duration_us > 0 {
        let plays = (m.duration_us - at).max(0);
        if plays > 0 {
            let link = id();
            let mut c = slide_clip(0, at, plays, false, link);
            c.link = Some(link);
            video.clips.push(c);
            for s in m.streams.iter().filter(|s| s.kind == StreamKind::Audio) {
                let mut a = Clip::new(id(), media, Some(s.index), 0, at, at + plays);
                a.link = Some(link);
                a.gain_db = gain;
                audio_tracks.push(Track {
                    id: id(),
                    kind: TrackKind::Audio,
                    role: None,
                    muted: false,
                    gain_db: 0.0,
                    clips: vec![a],
                });
            }
        }
        video
            .clips
            .push(slide_clip(plays, at + plays, SLIDE_US, true, id()));
    } else {
        video.clips.push(slide_clip(0, at, SLIDE_US, false, id()));
    }
    doc.tracks = std::iter::once(video).chain(audio_tracks).collect();
    let mut objects: Vec<showoff_annot::Object> = base
        .annotations
        .objects
        .iter()
        .filter(|o| o.media.as_deref() == Some(media))
        .cloned()
        .collect();
    objects.extend(live.objects.iter().map(|o| {
        let mut o = o.clone();
        o.id = ObjectId(LIVE_IDS + o.id.0);
        o.media = Some(media.to_owned());
        o.in_us = None;
        o.out_us = None;
        o.keys.clear();
        o
    }));
    doc.annotations.objects = objects;
    doc.next_id = doc.next_id.max(next + 1);
    doc
}

/// The same outcome for another waiter (errors are not `Clone`).
fn again(r: &Result<(), CraftError>) -> Result<(), CraftError> {
    match r {
        Ok(()) => Ok(()),
        Err(e) => Err(CraftError::Media(e.to_string())),
    }
}
