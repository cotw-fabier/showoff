//! A video document as an engine project.
//!
//! The document is the truth (wave decision 1). [`VideoProject`] keeps an
//! engine sequence in line with it: every sync works out the whole
//! [`Scene`], compares it track by track with what was built last time,
//! and rewrites only the tracks that differ. Clips are written straight
//! into the sequence (one `Session::edit_sequence` per sync) by cloning
//! templates: one clip per media stream, picture, drawing or effect area,
//! made once through the command façade and kept. The engine's own undo
//! history is emptied after every sync.
//!
//! After each sync the project publishes a snapshot (an `Arc` of the
//! engine project, which the engine edits copy-on-write) for the preview's
//! render loop and its audio, so edits are seen and heard while playing.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use filmcraft_engine::Session;
use filmcraft_engine::media_pool::{MediaPool, PoolProvider};
use filmcraft_geom::Vec2;
use filmcraft_project::{
    ClipId, Interpolation, ItemId, Keyframe, Param, ParamValue, Project, Track, TrackId, TrackItem,
    TrackKind,
};
use serde_json::{Value, json};
use showoff_annot::lower::{BlendMode, Layer};
use showoff_annot::{Color, RegionShape};

use showoff_timeline::VideoDocument;

use super::audio;
use super::fx::FxLayers;
use super::lower::{Facts, scene_for};
use super::scene::{AudioTrack, EKey, Look, MediaClip, ParamKeys, ParamSet, Scene, Unit, Val};
use super::time::{Segment, tick};
use crate::error::CraftError;
use crate::project::{BLURRINESS_PER_RADIUS, layer_command, placed_clip, u64_field};

/// Shortest clip laid over a segment, microseconds (a clip shorter than a
/// frame would only flicker).
const MIN_OVERLAY_US: i64 = 1_000;

/// What the engine knows about one media file.
#[derive(Debug, Clone)]
struct MediaEntry {
    item: u64,
    size: Option<(u32, u32)>,
    fps: Option<(i64, i64)>,
    /// One template clip for the picture, if the file has one.
    video: Option<TrackItem>,
    /// One template clip per audio stream, in stream order.
    audio: Vec<TrackItem>,
}

/// Templates kept for reuse. A long laser needs one per frame of its
/// trail's movement (60 a second), so the cache holds a few minutes of it.
const TEMPLATE_CACHE: usize = 16_384;

/// What an engine video track was last built from.
#[derive(Debug, Clone, PartialEq)]
enum Built {
    /// A storyboard's background: a colour matte this long.
    Background([u8; 3], i64),
    Media(Vec<MediaClip>),
    Lane(Vec<Unit>, Vec<Segment>),
    Camera(Vec<super::scene::ParamKeys>, Vec<Segment>),
}

impl Built {
    /// Whether the track's picture is the same at every moment it shows.
    fn is_still(&self) -> bool {
        match self {
            Built::Lane(units, _) => units.iter().all(|u| {
                u.keys.is_empty()
                    && matches!(
                        u.look,
                        Look::Drawing(_) | Look::Holes { .. } | Look::Dim { .. }
                    )
            }),
            _ => false,
        }
    }
}

/// A template clip, with what it was made from.
#[derive(Debug, Clone)]
struct Template {
    look: Look,
    frame: (u32, u32),
    item: TrackItem,
}

/// The newest state of the engine project, for the render loop and the
/// audio mixer. Replaced whole after every sync.
#[derive(Clone)]
pub(crate) struct Snapshot {
    pub project: Arc<Project>,
    pub seq: ItemId,
    pub frame: (u32, u32),
    pub fps: (i64, i64),
    pub duration_us: i64,
    pub revision: u64,
    /// Per engine video track (bottom first): whether its picture never
    /// changes while the revision stays (a drawing without keys). The
    /// preview plans such tracks once and keeps their layers.
    pub still: Arc<Vec<bool>>,
}

/// Shared between the project, its preview and the audio mixer.
pub(crate) struct Shared {
    snapshot: Mutex<Snapshot>,
    revision: AtomicU64,
    pub media: Arc<MediaPool>,
    pub services: Arc<dyn filmcraft_engine::Services>,
    /// Called after every publish (the preview redraws when paused).
    notify: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
    /// Publish without calling `notify` (the caller draws itself next).
    quiet: std::sync::atomic::AtomicBool,
}

impl Shared {
    /// The newest snapshot.
    pub(crate) fn snapshot(&self) -> Snapshot {
        self.snapshot
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// The revision of the newest snapshot (cheap).
    pub(crate) fn revision(&self) -> u64 {
        self.revision.load(Ordering::Acquire)
    }

    /// A media provider over `project`.
    pub(crate) fn provider(&self, project: &Arc<Project>) -> PoolProvider {
        self.media
            .provider(Arc::clone(project), Arc::clone(&self.services))
    }

    pub(crate) fn set_notify(&self, f: Option<Arc<dyn Fn() + Send + Sync>>) {
        *self.notify.lock().unwrap_or_else(|e| e.into_inner()) = f;
    }

    /// While set, publishing does not wake the preview: the caller draws
    /// next itself (a seek), so the frame is not drawn twice.
    pub(crate) fn set_quiet(&self, quiet: bool) {
        self.quiet.store(quiet, Ordering::Release);
    }

    fn publish(&self, mut s: Snapshot) {
        let rev = self.revision.load(Ordering::Acquire) + 1;
        s.revision = rev;
        *self.snapshot.lock().unwrap_or_else(|e| e.into_inner()) = s;
        self.revision.store(rev, Ordering::Release);
        if self.quiet.load(Ordering::Acquire) {
            return;
        }
        let notify = self
            .notify
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if let Some(f) = notify {
            f();
        }
    }
}

/// What the engine knows of a media id.
pub(crate) type FactsOf<'a> = dyn Fn(&str) -> Option<Facts> + 'a;
/// Works out a scene made in this crate from what the engine knows.
pub(crate) type MakeScene<'a> = dyn Fn(&FactsOf<'_>) -> Scene + 'a;

/// Where the time of the last [`VideoProject::sync`] went.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SyncStats {
    /// Working out the scene from the document (lowering, keyframes).
    pub scene_ms: f64,
    /// Making new templates through the command façade.
    pub templates_ms: f64,
    /// Writing the changed tracks into the sequence.
    pub write_ms: f64,
    /// The whole sync.
    pub total_ms: f64,
    /// Engine commands executed.
    pub commands: u32,
    /// Video and audio tracks rewritten.
    pub tracks_written: u32,
    /// Clips on the rewritten tracks.
    pub clips_written: u32,
}

/// An engine session holding one video document.
///
/// Not tied to a thread; every call blocks. Drive it from the engine
/// worker (the one thread that edits), and give the preview a handle with
/// [`VideoPreview::open`](crate::VideoPreview::open).
pub struct VideoProject {
    session: Session,
    seq: ItemId,
    bundle: PathBuf,
    /// Where pictures handed over in memory (cursor images) are written for
    /// the engine to import. Removed on drop.
    scratch: PathBuf,
    media: Vec<(String, MediaEntry)>,
    templates: Vec<Template>,
    /// Imported pictures, by hash of their bytes.
    images: Vec<(u64, u64)>,
    /// Colour mattes for the current frame, by colour.
    mattes: Vec<([u8; 3], u64)>,
    /// The adjustment layer clip template for the current frame.
    adjustment: Option<TrackItem>,
    scene: Option<Scene>,
    /// The sequence's frame size and rate as last set.
    settings: ((u32, u32), (i64, i64)),
    built_video: Vec<Option<Built>>,
    built_audio: Vec<Option<AudioTrack>>,
    shared: Arc<Shared>,
    commands: u32,
    stats: SyncStats,
    /// Sound peaks per media stream, for waveforms.
    pub(crate) envelopes: Vec<super::strip::Envelope>,
    /// Time spent decoding envelopes so far.
    pub(crate) envelope_ms: f64,
    /// The fx of media other than the primary (a show's live angles).
    media_fx: Vec<(String, FxLayers)>,
}

impl Drop for VideoProject {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.scratch);
    }
}

fn engine_err(command: &'static str) -> impl FnOnce(filmcraft_engine::EngineError) -> CraftError {
    move |e| CraftError::Engine {
        command,
        message: e.to_string(),
    }
}

impl VideoProject {
    /// Open `doc` in a fresh engine session: import its media (paths
    /// relative to `bundle`), build the sequence and publish it for a
    /// preview. `fx` is what the input track gives (cursor, click rings,
    /// keystrokes); [`FxLayers::default`] for none.
    ///
    /// Blocks for the import and the build: tens of milliseconds, plus the
    /// first open of each media file.
    pub fn open(doc: &VideoDocument, bundle: &Path, fx: &FxLayers) -> Result<Self, CraftError> {
        Self::open_with_media_fx(doc, bundle, fx, Vec::new())
    }

    /// [`VideoProject::open`] with the fx of other media than the primary
    /// as well (see [`VideoProject::set_media_fx`]).
    pub fn open_with_media_fx(
        doc: &VideoDocument,
        bundle: &Path,
        fx: &FxLayers,
        media_fx: Vec<(String, FxLayers)>,
    ) -> Result<Self, CraftError> {
        let first = doc
            .primary_media()
            .and_then(|m| Some((m.width_px?, m.height_px?)))
            .unwrap_or((1920, 1080));
        let mut p = Self::open_empty(bundle, first)?;
        p.media_fx = media_fx;
        p.sync(doc, fx)?;
        Ok(p)
    }

    /// The fx (cursor, click rings, keystrokes) of media other than the
    /// primary, by media id: a show's live angles, each from its own input
    /// track, in that media's pixels and source time. Kept for every later
    /// [`VideoProject::sync`] (which draws them) until set again; an empty
    /// list draws none. Media that are not in the document are ignored.
    pub fn set_media_fx(&mut self, media_fx: Vec<(String, FxLayers)>) {
        self.media_fx = media_fx;
    }

    /// A project with an empty sequence of `frame`, for scenes made here.
    fn open_empty(bundle: &Path, first: (u32, u32)) -> Result<Self, CraftError> {
        crate::platform::register();
        let session = Session::default();
        let shared = Arc::new(Shared {
            snapshot: Mutex::new(Snapshot {
                project: Arc::clone(&session.project),
                seq: ItemId(0),
                frame: first,
                fps: (60, 1),
                duration_us: 0,
                revision: 0,
                still: Arc::new(Vec::new()),
            }),
            revision: AtomicU64::new(0),
            media: Arc::clone(&session.media),
            services: Arc::clone(&session.services),
            notify: Mutex::new(None),
            quiet: std::sync::atomic::AtomicBool::new(false),
        });
        let scratch = scratch_dir()?;
        let mut p = Self {
            session,
            seq: ItemId(0),
            bundle: bundle.to_path_buf(),
            scratch,
            media: Vec::new(),
            templates: Vec::new(),
            images: Vec::new(),
            mattes: Vec::new(),
            adjustment: None,
            scene: None,
            settings: (first, (60, 1)),
            built_video: Vec::new(),
            built_audio: Vec::new(),
            shared,
            commands: 0,
            stats: SyncStats::default(),
            envelopes: Vec::new(),
            envelope_ms: 0.0,
            media_fx: Vec::new(),
        };
        let r = p.exec(
            "file.newSequence",
            json!({"name": "video", "width": first.0, "height": first.1, "fps": 60.0, "sampleRate": audio::SAMPLE_RATE, "video": 1, "audio": 1}),
        )?;
        p.seq = ItemId(u64_field(&r, "file.newSequence", "sequence")?);
        Ok(p)
    }

    /// A project of a scene made in this crate (the angle grid): `media`
    /// (id, absolute path) are imported, then `make` works out the scene
    /// from what the engine knows of them.
    pub(crate) fn open_scene(
        media: &[(String, PathBuf)],
        frame: (u32, u32),
        make: &MakeScene<'_>,
    ) -> Result<Self, CraftError> {
        let dir = std::env::temp_dir();
        let mut p = Self::open_empty(&dir, frame)?;
        p.sync_made_scene(media, make)?;
        Ok(p)
    }

    /// Bring the project in line with a scene made in this crate (see
    /// [`VideoProject::open_scene`]); new media are imported first.
    pub(crate) fn sync_made_scene(
        &mut self,
        media: &[(String, PathBuf)],
        make: &MakeScene<'_>,
    ) -> Result<SyncStats, CraftError> {
        let start = Instant::now();
        for (id, path) in media {
            if !self.media.iter().any(|(m, _)| m == id) {
                let entry = self.import_media(path)?;
                self.media.push((id.clone(), entry));
            }
        }
        let scene = {
            let facts = |id: &str| -> Option<Facts> {
                self.media
                    .iter()
                    .find(|(m, _)| m == id)
                    .map(|(_, e)| Facts {
                        size: e.size,
                        fps: e.fps,
                    })
            };
            make(&facts)
        };
        let mut stats = self.sync_scene(scene)?;
        stats.total_ms = ms(start);
        Ok(stats)
    }

    /// Bring the engine project in line with `doc` and `fx`. Only tracks
    /// whose content changed are rewritten; a preview sees the result on
    /// its next frame (at once when paused).
    pub fn sync(&mut self, doc: &VideoDocument, fx: &FxLayers) -> Result<SyncStats, CraftError> {
        let start = Instant::now();
        // Media first: the scene needs their sizes and rates.
        for m in &doc.media {
            if !self.media.iter().any(|(id, _)| *id == m.id) {
                let path = if Path::new(&m.path).is_absolute() {
                    PathBuf::from(&m.path)
                } else {
                    self.bundle.join(&m.path)
                };
                let entry = self.import_media(&path)?;
                self.media.push((m.id.clone(), entry));
            }
        }
        let facts = |id: &str| -> Option<Facts> {
            self.media
                .iter()
                .find(|(m, _)| m == id)
                .map(|(_, e)| Facts {
                    size: e.size,
                    fps: e.fps,
                })
        };
        let scene = scene_for(doc, &self.bundle, fx, &self.media_fx, &facts);
        let scene_ms = ms(start);
        let mut stats = self.sync_scene(scene)?;
        stats.scene_ms = scene_ms;
        stats.total_ms = ms(start);
        self.stats = stats;
        Ok(stats)
    }

    fn exec(&mut self, command: &'static str, params: Value) -> Result<Value, CraftError> {
        self.commands += 1;
        self.session
            .execute(command, params)
            .map_err(engine_err(command))
    }

    /// The engine session (read only), for the export.
    pub(crate) fn session(&self) -> &Session {
        &self.session
    }

    /// The sequence that is the video, for the export.
    pub(crate) fn sequence(&self) -> ItemId {
        self.seq
    }

    /// Size of the sequence frame in pixels: the primary recording's pixels
    /// covering the camera's whole range (usually the crop).
    pub fn frame_size(&self) -> (u32, u32) {
        self.scene.as_ref().map_or((1, 1), |s| s.frame)
    }

    /// Timeline length, microseconds.
    pub fn duration_us(&self) -> i64 {
        self.scene.as_ref().map_or(0, scene_duration)
    }

    /// Frame rate of the sequence as a fraction.
    pub fn fps(&self) -> (i64, i64) {
        self.scene.as_ref().map_or((60, 1), |s| s.fps)
    }

    /// The finished picture at timeline time `t_us` (camera, cursor and
    /// annotations included) on the engine's CPU renderer, at `scale` of
    /// the frame size (0.05 to 1). For the poster and thumbnail when the
    /// editor closes; no GPU needed. About 20 ms a megapixel.
    pub fn render_frame(&self, t_us: i64, scale: f32) -> Result<crate::Image, CraftError> {
        let scale = if scale.is_finite() {
            scale.clamp(0.05, 1.0)
        } else {
            1.0
        };
        let image = self
            .session
            .try_render_program_at(scale, tick(t_us.max(0)))
            .map_err(engine_err("render"))?;
        Ok(crate::Image {
            width_px: image.w as u32,
            height_px: image.h as u32,
            rgba: image.to_rgba8(),
        })
    }

    /// The program's sound from timeline time `start_us`: `frames` frames
    /// of interleaved stereo at 48 kHz, as the preview plays it.
    pub fn mix(&self, start_us: i64, frames: usize) -> Vec<f32> {
        let mut out = vec![0.0; frames * 2];
        let Some(seq) = self.session.project.sequence(self.seq) else {
            return out;
        };
        let provider = self.shared.provider(&self.session.project);
        let mix = filmcraft_render::mixer::mix_graph(
            &self.session.project,
            seq,
            audio::samples_at(start_us),
            frames,
            &provider,
            None,
        );
        audio::interleave(&mix.channels, &mut out, 2);
        out
    }

    /// Timings of the last sync.
    pub fn last_sync(&self) -> SyncStats {
        self.stats
    }

    /// The engine item of media `id`.
    pub(crate) fn media_item(&self, id: &str) -> Result<u64, CraftError> {
        self.media_entry(id).map(|e| e.item)
    }

    /// Counts syncs (the published snapshot's revision).
    pub fn revision(&self) -> u64 {
        self.shared.revision()
    }

    pub(crate) fn shared(&self) -> Arc<Shared> {
        Arc::clone(&self.shared)
    }

    /// Bring the engine project in line with `scene`.
    fn sync_scene(&mut self, scene: Scene) -> Result<SyncStats, CraftError> {
        let start = Instant::now();
        let before = self.commands;
        if self.settings != (scene.frame, scene.fps) {
            let fps = scene.fps.0 as f64 / scene.fps.1.max(1) as f64;
            self.exec(
                "sequence.settings",
                json!({"width": scene.frame.0, "height": scene.frame.1, "fps": fps}),
            )?;
            self.settings = (scene.frame, scene.fps);
            // Graphic canvases, mattes and the adjustment layer are made at
            // the frame size.
            self.templates.retain(|t| t.frame == scene.frame);
            self.mattes.clear();
            self.adjustment = None;
            self.built_video.clear();
        }
        let t_templates = Instant::now();
        // Every look the scene needs, made now so the write below only
        // clones.
        // Only lanes that changed are rewritten, so only their looks are
        // needed (a long laser has a look per frame; remaking them all on
        // every edit would cost seconds).
        let want = Self::wanted(&scene);
        let looks: Vec<Look> = want
            .iter()
            .enumerate()
            .filter(|(i, w)| self.built_video.get(*i).and_then(Option::as_ref) != Some(*w))
            .filter_map(|(_, w)| match w {
                Built::Lane(units, _) => Some(units.iter().map(|u| u.look.clone())),
                _ => None,
            })
            .flatten()
            .collect();
        for look in &looks {
            self.template(look, scene.frame)?;
        }
        if scene.camera.is_some() && self.adjustment.is_none() {
            self.adjustment = Some(self.make_adjustment()?);
        }
        let templates_ms = ms(t_templates);
        let t_write = Instant::now();
        let (tracks_written, clips_written) = self.write(&scene, want)?;
        let write_ms = ms(t_write);
        self.session.history.undo.clear();
        self.session.history.redo.clear();
        self.shared.publish(Snapshot {
            project: Arc::clone(&self.session.project),
            seq: self.seq,
            frame: scene.frame,
            fps: scene.fps,
            duration_us: scene_duration(&scene),
            revision: 0,
            still: Arc::new(
                self.built_video
                    .iter()
                    .map(|b| b.as_ref().is_some_and(Built::is_still))
                    .collect(),
            ),
        });
        self.scene = Some(scene);
        self.stats = SyncStats {
            scene_ms: 0.0,
            templates_ms,
            write_ms,
            total_ms: ms(start),
            commands: self.commands - before,
            tracks_written,
            clips_written,
        };
        Ok(self.stats)
    }

    /// Import a media file and take template clips of its picture and of
    /// each of its audio streams.
    fn import_media(&mut self, path: &Path) -> Result<MediaEntry, CraftError> {
        let p = path
            .to_str()
            .ok_or_else(|| CraftError::Media(format!("{} is not UTF-8", path.display())))?;
        let r = self
            .session
            .execute("file.import", json!({"paths": [p]}))
            .map_err(|e| CraftError::Media(format!("{}: {e}", path.display())))?;
        self.commands += 1;
        let item = r
            .get("items")
            .and_then(Value::as_array)
            .and_then(|a| a.first())
            .and_then(Value::as_u64)
            .ok_or_else(|| CraftError::Media(format!("{}: nothing imported", path.display())))?;
        let size = self.session.project.source_size(ItemId(item));
        let fps = self
            .session
            .project
            .item(ItemId(item))
            .and_then(|i| i.as_media())
            .and_then(|m| m.info.video.as_ref())
            .map(|v| (v.frame_rate.num, v.frame_rate.den))
            .filter(|f| f.0 > 0 && f.1 > 0);
        // Place it once on the first tracks and keep what the engine made:
        // the picture on V1 and one clip per audio stream on A1, A2, ...
        self.clear_all()?;
        self.exec(
            "timeline.place",
            json!({"item": item, "track": "V1", "audioTrack": "A1", "frame": 0}),
        )?;
        let seq = self
            .session
            .active_sequence()
            .ok_or_else(|| CraftError::Plan("the sequence is gone".into()))?;
        let video = seq
            .video_tracks
            .first()
            .and_then(|t| t.items.first())
            .cloned();
        let mut audio: Vec<TrackItem> = seq
            .audio_tracks
            .iter()
            .filter_map(|t| t.items.first().cloned())
            .collect();
        audio.sort_by_key(|a| a.audio_stream);
        self.clear_all()?;
        Ok(MediaEntry {
            item,
            size,
            fps,
            video,
            audio,
        })
    }

    /// Empty every track (and forget what was built on them).
    fn clear_all(&mut self) -> Result<(), CraftError> {
        self.session
            .edit_sequence("showoff: clear", |seq, _, _| {
                for t in seq
                    .video_tracks
                    .iter_mut()
                    .chain(seq.audio_tracks.iter_mut())
                {
                    t.items.clear();
                }
                Ok(())
            })
            .map_err(engine_err("edit_sequence"))?;
        self.built_video.clear();
        self.built_audio.clear();
        Ok(())
    }

    /// The index of the scratch track (the top video track), adding tracks
    /// so that there is one above everything built.
    fn scratch_track(&mut self) -> Result<usize, CraftError> {
        let have = self
            .session
            .active_sequence()
            .map_or(0, |q| q.video_tracks.len());
        let need = self.built_video.len() + 1;
        if have < need {
            self.session
                .edit_sequence("showoff: tracks", |seq, ctx, _| {
                    while seq.video_tracks.len() < need {
                        let n = seq.video_tracks.len() + 1;
                        seq.video_tracks.push(Track::new(
                            TrackId(ctx.alloc()),
                            TrackKind::Video,
                            format!("Video {n}"),
                        ));
                    }
                    Ok(())
                })
                .map_err(engine_err("edit_sequence"))?;
        }
        Ok(need - 1)
    }

    /// Take the clip `clip` off the scratch track `track` and return it.
    fn take(&mut self, track: usize, clip: u64) -> Result<TrackItem, CraftError> {
        self.session
            .edit_sequence("showoff: template", |seq, _, _| {
                let t = seq.video_tracks.get_mut(track).ok_or_else(|| {
                    filmcraft_engine::EngineError::Other("no scratch track".into())
                })?;
                let at = t
                    .items
                    .iter()
                    .position(|i| i.id == ClipId(clip))
                    .ok_or_else(|| {
                        filmcraft_engine::EngineError::Other("template clip missing".into())
                    })?;
                let item = t.items.remove(at);
                t.items.clear();
                Ok(item)
            })
            .map_err(engine_err("edit_sequence"))
    }

    /// Place `item` on the scratch track for one frame and return the clip.
    fn place_scratch(&mut self, item: u64) -> Result<(usize, u64), CraftError> {
        let track = self.scratch_track()?;
        let r = self.exec(
            "timeline.place",
            json!({"item": item, "track": format!("V{}", track + 1), "frame": 0, "duration": {"frame": 1}, "audio": false}),
        )?;
        Ok((track, placed_clip(&r)?))
    }

    fn media_entry(&self, id: &str) -> Result<&MediaEntry, CraftError> {
        self.media
            .iter()
            .find(|(m, _)| m == id)
            .map(|(_, e)| e)
            .ok_or_else(|| CraftError::Media(format!("unknown media `{id}`")))
    }

    /// The template for `look` at `frame`, made if missing.
    fn template(&mut self, look: &Look, frame: (u32, u32)) -> Result<TrackItem, CraftError> {
        if let Some(t) = self
            .templates
            .iter()
            .find(|t| t.frame == frame && t.look == *look)
        {
            return Ok(t.item.clone());
        }
        let item = self.make_template(look, frame)?;
        // Drawings change on every drag step; keep the cache from growing
        // without bound (templates are cheap to remake).
        if self.templates.len() > TEMPLATE_CACHE {
            self.templates.drain(..TEMPLATE_CACHE / 2);
        }
        self.templates.push(Template {
            look: look.clone(),
            frame,
            item: item.clone(),
        });
        Ok(item)
    }

    fn make_template(&mut self, look: &Look, frame: (u32, u32)) -> Result<TrackItem, CraftError> {
        match look {
            Look::Drawing(d) => {
                let layers: Vec<&Layer> = d.layers.iter().collect();
                let mut item = self.graphic_template(&layers)?;
                if d.opacity < 1.0 {
                    set_static(
                        &mut item,
                        "opacity",
                        "opacity",
                        Val::F(d.opacity.clamp(0.0, 1.0) * 100.0),
                    );
                }
                if d.blend == BlendMode::Multiply {
                    set_choice(&mut item, "opacity", "blend", "Multiply");
                }
                Ok(item)
            }
            Look::Holes { grey, holes } => {
                let fill = Some(Color::rgb(*grey, *grey, *grey));
                let layers: Vec<Layer> = holes
                    .iter()
                    .map(|h| match h.shape {
                        RegionShape::Rectangle => Layer::Rect {
                            rect: h.rect,
                            corner_radius: h.corner_radius,
                            fill,
                            stroke: None,
                        },
                        RegionShape::Ellipse => Layer::Ellipse {
                            rect: h.rect,
                            fill,
                            stroke: None,
                        },
                    })
                    .collect();
                let refs: Vec<&Layer> = layers.iter().collect();
                let mut item = self.graphic_template(&refs)?;
                set_choice(&mut item, "opacity", "blend", "Divide");
                Ok(item)
            }
            Look::Dim { grey } => {
                let mut item = self.matte_template([*grey; 3], frame)?;
                set_choice(&mut item, "opacity", "blend", "Multiply");
                Ok(item)
            }
            Look::Image { png, hash } => {
                let item = match self.images.iter().find(|i| i.0 == *hash) {
                    Some(i) => i.1,
                    None => {
                        let path = self.scratch.join(format!("{hash:016x}.png"));
                        std::fs::write(&path, png.as_slice()).map_err(|e| {
                            CraftError::Media(format!("cannot write a picture: {e}"))
                        })?;
                        let p = path.to_string_lossy().into_owned();
                        let r = self.exec("file.import", json!({"paths": [p]}))?;
                        let item = r
                            .get("items")
                            .and_then(Value::as_array)
                            .and_then(|a| a.first())
                            .and_then(Value::as_u64)
                            .ok_or(CraftError::EngineReply {
                                command: "file.import",
                                field: "items",
                            })?;
                        self.images.push((*hash, item));
                        item
                    }
                };
                let (track, clip) = self.place_scratch(item)?;
                let mut t = self.take(track, clip)?;
                t.scale_to_frame = false;
                Ok(t)
            }
            Look::Blur {
                media,
                rect,
                radius,
                feather,
                size,
            } => {
                let mut item = self.media_video_template(media)?;
                let blur = add_effect(&mut item, "gaussian_blur")?;
                set_param(blur, "blurriness", Val::F(radius * BLURRINESS_PER_RADIUS));
                set_bool(blur, "repeat_edge", true);
                let crop = add_effect(&mut item, "crop")?;
                let (w, h) = (f64::from(size.0.max(1)), f64::from(size.1.max(1)));
                for (param, value) in [
                    ("left", rect.x / w),
                    ("top", rect.y / h),
                    ("right", 1.0 - rect.right() / w),
                    ("bottom", 1.0 - rect.bottom() / h),
                ] {
                    set_param(crop, param, Val::F(value.clamp(0.0, 1.0) * 100.0));
                }
                if *feather > 0.0 {
                    set_param(crop, "feather", Val::F(*feather));
                }
                Ok(item)
            }
            Look::Pixelate {
                media,
                cell,
                rect,
                size,
            } => {
                // Masks are easiest made through the façade, on a placed clip.
                let item_id = self.media_entry(media)?.item;
                let (track, clip) = self.place_scratch(item_id)?;
                let cell = cell.max(1.0);
                for (effect, params) in [
                    (
                        "gaussian_blur",
                        vec![
                            ("blurriness", json!(cell * 0.5 * BLURRINESS_PER_RADIUS)),
                            ("repeat_edge", json!(true)),
                        ],
                    ),
                    (
                        "mosaic",
                        vec![
                            (
                                "horizontal",
                                json!((f64::from(size.0) / cell).round().max(1.0)),
                            ),
                            (
                                "vertical",
                                json!((f64::from(size.1) / cell).round().max(1.0)),
                            ),
                        ],
                    ),
                ] {
                    let r =
                        self.exec("effects.apply", json!({"clips": [clip], "effect": effect}))?;
                    let index = r
                        .get("applied")
                        .and_then(|a| a.get(0))
                        .and_then(|a| a.get("index"))
                        .and_then(Value::as_u64)
                        .ok_or(CraftError::EngineReply {
                            command: "effects.apply",
                            field: "applied",
                        })?;
                    for (param, value) in params {
                        self.exec(
                            "effects.setParam",
                            json!({"clip": clip, "effect": index, "param": param, "value": value}),
                        )?;
                    }
                }
                // The mask is in the clip's own pixels (the media's).
                let c = rect.center();
                let m = self.exec("masks.add", json!({"clip": clip, "effect": "opacity", "shape": "rectangle", "center": [c.x, c.y], "size": [rect.w, rect.h]}))?;
                let mask = u64_field(&m, "masks.add", "mask")?;
                self.exec(
                    "masks.set",
                    json!({"clip": clip, "effect": "opacity", "mask": mask, "feather": 0.0}),
                )?;
                let mut item = self.take(track, clip)?;
                item.scale_to_frame = false;
                Ok(item)
            }
        }
    }

    /// A clip of a colour matte the size of `frame`.
    fn matte_template(&mut self, rgb: [u8; 3], frame: (u32, u32)) -> Result<TrackItem, CraftError> {
        let matte = match self.mattes.iter().find(|m| m.0 == rgb) {
            Some(m) => m.1,
            None => {
                let [r, g, b] = rgb;
                let reply = self.exec("file.newColorMatte", json!({"width": frame.0, "height": frame.1, "color": format!("#{r:02x}{g:02x}{b:02x}"), "seconds": 1.0}))?;
                let item = u64_field(&reply, "file.newColorMatte", "item")?;
                self.mattes.push((rgb, item));
                item
            }
        };
        let (track, clip) = self.place_scratch(matte)?;
        self.take(track, clip)
    }

    /// A clean clip of a media file's picture.
    fn media_video_template(&self, media: &str) -> Result<TrackItem, CraftError> {
        let mut item = self
            .media_entry(media)?
            .video
            .clone()
            .ok_or_else(|| CraftError::Media(format!("`{media}` has no picture")))?;
        item.scale_to_frame = false;
        Ok(item)
    }

    /// One graphic clip holding `layers` (in frame pixels), as a template.
    fn graphic_template(&mut self, layers: &[&Layer]) -> Result<TrackItem, CraftError> {
        let track = self.scratch_track()?;
        let mut clip: Option<u64> = None;
        for layer in layers {
            let (command, mut params, mut props) = layer_command(layer, (0.0, 0.0));
            match clip {
                Some(c) => params["clip"] = json!(c),
                None => {
                    params["track"] = json!(track);
                    params["time"] = json!(0);
                    params["seconds"] = json!(1.0);
                    if command == "graphics.newText" {
                        params["newClip"] = json!(true);
                    }
                }
            }
            let r = self.exec(command, params)?;
            let c = u64_field(&r, command, "clip")?;
            let l = u64_field(&r, command, "layer")?;
            clip = Some(c);
            self.exec(
                "graphics.set",
                json!({"clip": c, "layer": l, "props": std::mem::take(&mut props)}),
            )?;
        }
        match clip {
            Some(c) => self.take(track, c),
            // An object that draws nothing: an empty graphic clip.
            None => {
                let r = self.exec(
                    "graphics.newShape",
                    json!({"shape": "rectangle", "position": [0.0, 0.0], "size": [1.0, 1.0], "track": track, "time": 0, "seconds": 1.0}),
                )?;
                let c = u64_field(&r, "graphics.newShape", "clip")?;
                let l = u64_field(&r, "graphics.newShape", "layer")?;
                self.exec(
                    "graphics.set",
                    json!({"clip": c, "layer": l, "props": {"fill": false, "stroke": false}}),
                )?;
                self.take(track, c)
            }
        }
    }

    fn make_adjustment(&mut self) -> Result<TrackItem, CraftError> {
        let r = self.exec("file.newAdjustmentLayer", json!({"seconds": 1.0}))?;
        let item = u64_field(&r, "file.newAdjustmentLayer", "item")?;
        let (track, clip) = self.place_scratch(item)?;
        let mut t = self.take(track, clip)?;
        add_effect(&mut t, "transform")?;
        Ok(t)
    }

    /// Rewrite every track whose content differs from what the scene asks
    /// for. Returns (tracks written, clips written).
    fn write(&mut self, scene: &Scene, want: Vec<Built>) -> Result<(u32, u32), CraftError> {
        // Build the items of every changed track (templates are all made).
        let mut video_items: Vec<Option<Vec<TrackItem>>> = Vec::with_capacity(want.len());
        let mut clips_written = 0u32;
        for (i, w) in want.iter().enumerate() {
            if self.built_video.get(i).and_then(Option::as_ref) == Some(w) {
                video_items.push(None);
                continue;
            }
            let items = self.items_for(w, scene)?;
            clips_written += items.len() as u32;
            video_items.push(Some(items));
        }
        self.write_items(scene, want, video_items, clips_written)
    }

    /// What each video track should hold, bottom first.
    fn wanted(scene: &Scene) -> Vec<Built> {
        let mut want: Vec<Built> = Vec::new();
        if let Some((rgb, len)) = scene.background {
            want.push(Built::Background(rgb, len));
        }
        want.extend(scene.video.iter().map(|clips| Built::Media(clips.clone())));
        want.extend(
            scene
                .under
                .iter()
                .map(|lane| Built::Lane(lane.units.clone(), lane.segments.clone())),
        );
        if let Some((keys, segments)) = &scene.camera {
            want.push(Built::Camera(keys.clone(), segments.clone()));
        }
        want.extend(
            scene
                .over
                .iter()
                .map(|lane| Built::Lane(lane.units.clone(), lane.segments.clone())),
        );
        want
    }

    fn write_items(
        &mut self,
        scene: &Scene,
        want: Vec<Built>,
        video_items: Vec<Option<Vec<TrackItem>>>,
        mut clips_written: u32,
    ) -> Result<(u32, u32), CraftError> {
        let mut audio_items: Vec<Option<(bool, f64, Vec<TrackItem>)>> = Vec::new();
        for (i, a) in scene.audio.iter().enumerate() {
            if self.built_audio.get(i).and_then(Option::as_ref) == Some(a) {
                audio_items.push(None);
                continue;
            }
            let mut items = Vec::with_capacity(a.clips.len());
            for c in &a.clips {
                let entry = self.media_entry(&c.media)?;
                let Some(t) = c
                    .audio_stream
                    .and_then(|s| entry.audio.iter().find(|i| i.audio_stream == s))
                    .or(entry.audio.first())
                else {
                    continue;
                };
                items.push(media_item(t, c, false));
            }
            clips_written += items.len() as u32;
            audio_items.push(Some((a.muted, a.gain_db, items)));
        }
        let video_count = want.len();
        let audio_count = scene.audio.len().max(1);
        let tracks_written = video_items.iter().flatten().count() as u32
            + audio_items.iter().flatten().count() as u32
            + u32::from(self.built_video.len() != video_count);
        self.session
            .edit_sequence("showoff: sync", move |seq, ctx, _| {
                // Video: the built tracks, then one empty scratch track.
                while seq.video_tracks.len() < video_count + 1 {
                    let n = seq.video_tracks.len() + 1;
                    seq.video_tracks.push(Track::new(
                        TrackId(ctx.alloc()),
                        TrackKind::Video,
                        format!("Video {n}"),
                    ));
                }
                seq.video_tracks.truncate(video_count + 1);
                for (track, items) in seq.video_tracks.iter_mut().zip(video_items) {
                    if let Some(mut items) = items {
                        for it in &mut items {
                            it.id = ClipId(ctx.alloc());
                        }
                        items.sort_by_key(|i| i.start);
                        drop_overlaps(&mut items);
                        track.items = items;
                    }
                }
                if let Some(scratch) = seq.video_tracks.last_mut() {
                    scratch.items.clear();
                }
                while seq.audio_tracks.len() < audio_count {
                    let n = seq.audio_tracks.len() + 1;
                    seq.audio_tracks.push(Track::new(
                        TrackId(ctx.alloc()),
                        TrackKind::Audio,
                        format!("Audio {n}"),
                    ));
                }
                seq.audio_tracks.truncate(audio_count);
                for (track, a) in seq.audio_tracks.iter_mut().zip(audio_items) {
                    if let Some((muted, gain_db, mut items)) = a {
                        for it in &mut items {
                            it.id = ClipId(ctx.alloc());
                        }
                        items.sort_by_key(|i| i.start);
                        drop_overlaps(&mut items);
                        track.items = items;
                        track.muted = muted;
                        track.volume_db = gain_db;
                    }
                }
                Ok(())
            })
            .map_err(engine_err("edit_sequence"))?;
        self.built_video = want.into_iter().map(Some).collect();
        self.built_audio = scene.audio.iter().cloned().map(Some).collect();
        Ok((tracks_written, clips_written))
    }

    /// The clips of one video track.
    fn items_for(&mut self, w: &Built, scene: &Scene) -> Result<Vec<TrackItem>, CraftError> {
        match w {
            Built::Background(rgb, len) => {
                if *len <= 0 {
                    return Ok(Vec::new());
                }
                let mut it = self.matte_template(*rgb, scene.frame)?;
                it.start = tick(0);
                it.duration = tick(*len);
                it.source_in = tick(0);
                it.link = None;
                it.enabled = true;
                Ok(vec![it])
            }
            Built::Media(clips) => {
                let mut out = Vec::with_capacity(clips.len());
                for c in clips {
                    let t = self.media_video_template(&c.media)?;
                    out.push(media_item(&t, c, true));
                }
                Ok(out)
            }
            Built::Lane(units, segments) => {
                let mut out = Vec::new();
                for unit in units {
                    let template = self.template(&unit.look, scene.frame)?;
                    out.extend(lay_over(
                        &template,
                        unit.span,
                        &unit.statics,
                        &unit.keys,
                        segments,
                    ));
                }
                Ok(out)
            }
            Built::Camera(keys, segments) => {
                let template = match &self.adjustment {
                    Some(t) => t.clone(),
                    None => {
                        let t = self.make_adjustment()?;
                        self.adjustment = Some(t.clone());
                        t
                    }
                };
                Ok(lay_over(&template, (None, None), &[], keys, segments))
            }
        }
    }
}

fn scene_duration(s: &Scene) -> i64 {
    s.video
        .iter()
        .flatten()
        .chain(s.audio.iter().flat_map(|a| &a.clips))
        .map(|c| c.start_us + c.len_us)
        .max()
        .unwrap_or(0)
}

/// Remove clips that start before the previous one ends (sorted input). The
/// document never overlaps clips on a track; this only keeps a damaged
/// document from failing the engine's own check.
fn drop_overlaps(items: &mut Vec<TrackItem>) {
    let mut end = filmcraft_time::Tick(i64::MIN);
    items.retain(|i| {
        let keep = i.start >= end;
        if keep {
            end = i.end();
        }
        keep
    });
}

/// A clip of a media template placed as `c` says.
fn media_item(template: &TrackItem, c: &MediaClip, picture: bool) -> TrackItem {
    let mut it = template.clone();
    it.start = tick(c.start_us);
    it.duration = tick(c.len_us.max(1));
    it.source_in = tick(c.source_in_us);
    it.speed = c.speed;
    it.reverse = false;
    it.link = None;
    it.gain_db = c.gain_db;
    it.enabled = true;
    it.frame_hold = c.hold_us.map(tick);
    if picture {
        it.scale_to_frame = false;
        set_static(
            &mut it,
            "motion",
            "position",
            Val::V(c.centre.0, c.centre.1),
        );
        set_static(&mut it, "motion", "scale", Val::F(100.0 * c.scale));
    }
    it
}

/// Copies of `template`, one per segment that the span reaches, timed to
/// show the segment's source with its speed, with the statics and keys set.
fn lay_over(
    template: &TrackItem,
    span: (Option<i64>, Option<i64>),
    statics: &[ParamSet],
    keys: &[ParamKeys],
    segments: &[Segment],
) -> Vec<TrackItem> {
    let mut base = template.clone();
    base.link = None;
    base.enabled = true;
    base.reverse = false;
    for s in statics {
        set_static(&mut base, s.effect, s.param, s.value);
    }
    for k in keys {
        set_keys(&mut base, k.effect, k.param, &k.keys);
    }
    segments
        .iter()
        .filter_map(|seg| seg.clip_to(span.0, span.1, MIN_OVERLAY_US))
        .map(|c| {
            let mut it = base.clone();
            it.start = tick(c.start_us);
            it.duration = tick(c.len_us);
            it.source_in = tick(c.source_in_us);
            it.speed = c.speed;
            it
        })
        .collect()
}

fn value(v: Val) -> ParamValue {
    match v {
        Val::F(f) => ParamValue::Float(f),
        Val::V(x, y) => ParamValue::Vec2(Vec2::new(x, y)),
    }
}

fn effect_mut<'a>(
    item: &'a mut TrackItem,
    effect: &str,
) -> Option<&'a mut filmcraft_project::EffectInstance> {
    item.effects.iter_mut().find(|e| e.effect == effect)
}

fn set_param(e: &mut filmcraft_project::EffectInstance, param: &str, v: Val) {
    match e.params.get_mut(param) {
        Some(p) => {
            p.value = value(v);
            p.keyframes.clear();
        }
        None => {
            e.params.insert(
                param.to_string(),
                Param {
                    value: value(v),
                    keyframes: Vec::new(),
                },
            );
        }
    }
}

fn set_bool(e: &mut filmcraft_project::EffectInstance, param: &str, v: bool) {
    e.params.insert(
        param.to_string(),
        Param {
            value: ParamValue::Bool(v),
            keyframes: Vec::new(),
        },
    );
}

fn set_static(item: &mut TrackItem, effect: &str, param: &str, v: Val) {
    if let Some(e) = effect_mut(item, effect) {
        set_param(e, param, v);
    }
}

fn set_choice(item: &mut TrackItem, effect: &str, param: &str, choice: &str) {
    let Some(e) = effect_mut(item, effect) else {
        return;
    };
    // A choice is stored as its index among the definition's options.
    let index = e
        .def()
        .and_then(|d| d.param(param))
        .and_then(|p| match &p.kind {
            filmcraft_project::ParamKind::Choice(options) => {
                options.iter().position(|o| o.eq_ignore_ascii_case(choice))
            }
            _ => None,
        });
    if let Some(i) = index {
        e.params.insert(
            param.to_string(),
            Param {
                value: ParamValue::Choice(i as u32),
                keyframes: Vec::new(),
            },
        );
    }
}

fn set_keys(item: &mut TrackItem, effect: &str, param: &str, keys: &[EKey]) {
    let Some(e) = effect_mut(item, effect) else {
        return;
    };
    let Some(first) = keys.first() else {
        return;
    };
    let frames: Vec<Keyframe> = keys
        .iter()
        .map(|k| {
            let mut f = Keyframe::new(tick(k.t_us), value(k.value));
            f.interp = if k.hold {
                Interpolation::Hold
            } else {
                Interpolation::Linear
            };
            f
        })
        .collect();
    e.params.insert(
        param.to_string(),
        Param {
            value: value(first.value),
            keyframes: frames,
        },
    );
}

/// Add a standard effect at the end of the clip's chain and return it.
fn add_effect<'a>(
    item: &'a mut TrackItem,
    id: &str,
) -> Result<&'a mut filmcraft_project::EffectInstance, CraftError> {
    let def = filmcraft_project::find_effect(id)
        .ok_or_else(|| CraftError::Plan(format!("the engine has no `{id}` effect")))?;
    item.effects.push(def.instance());
    item.effects
        .last_mut()
        .ok_or_else(|| CraftError::Plan("effect not added".into()))
}

/// A fresh directory for pictures the engine has to read from disk.
fn scratch_dir() -> Result<PathBuf, CraftError> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!(
        "showoff-craft-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir)
        .map_err(|e| CraftError::Media(format!("cannot make a scratch directory: {e}")))?;
    Ok(dir)
}

fn ms(since: Instant) -> f64 {
    since.elapsed().as_secs_f64() * 1000.0
}
