//! The live preview of a still: the engine's GPU compositor drawing into a
//! pooled IOSurface, with no CPU readback.
//!
//! The engine plans a frame as a list of layers, one per clip, and its
//! compositor recognises a layer it has already uploaded by the address of
//! the layer's pixel buffer. Planning the whole sequence on every update
//! would hand it new buffers for every clip every time, so the preview plans
//! **per track** and keeps each track's layers until that track changes.
//! On top of that it does five things the engine does not:
//!
//! - **Blur is baked.** A blur clip runs a full-frame Gaussian on the GPU on
//!   every composite. Once a blur has stopped changing, its area is read
//!   back once, composited over everything under it, and kept as a small
//!   opaque layer.
//! - **A backdrop.** The compositor resolves over black, so transparent
//!   source pixels would show black. When the base image has any, a
//!   checkerboard layer goes under it ([`Backdrop`]).
//! - **Pixelate is cut to size.** The engine renders a mosaic clip on the
//!   CPU as a full-frame float image. The preview asks for it once per cell
//!   size, without its masks, and cuts the pixelated areas out itself, so
//!   moving an area costs a copy of that area.
//! - **Static layers are merged.** The compositor keeps 24 uploads; with
//!   more layers than that every one is uploaded again on every frame.
//!   Past [`LAYER_BUDGET`] layers, runs of unchanged tracks are flattened
//!   on the CPU into one layer each.
//! - **Stale memory is pushed out.** Both the compositor's upload cache and
//!   the engine's layer raster cache are bounded by entry count, not bytes;
//!   see [`flush_engine_rasters`] and [`StillPreview::frame_layers`].

use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use filmcraft_frame::{PixelData, VideoFrame};
use filmcraft_geom::{Affine, Vec2};
use filmcraft_gpu::GpuCompositor;
use filmcraft_project::Project;
use filmcraft_render::plan::{FramePlan, PlanLayer, plan_frame};
use filmcraft_render::{Blend, RenderOptions};
use filmcraft_time::Tick;
use showoff_annot::Document;

use crate::error::CraftError;
use crate::gpu::Gpu;
use crate::image::Image;
use crate::project::{PixelRect, StillProject, TrackRole};
use crate::surface::{Blit, Surface, SurfacePool};

/// How many uploads the engine's compositor keeps (its own constant; if
/// upstream changes it the preview still draws correctly, it only loses or
/// wastes some caching).
const UPLOAD_CACHE: usize = 24;
/// Above this many layers in a frame, unchanged tracks are merged.
const LAYER_BUDGET: usize = 20;
/// Tracks per merge group. Small groups keep the cost of pulling one object
/// out of its group (when a drag starts) low.
const MERGE_CHUNK: usize = 8;
/// A run of tracks is not merged when the merged image would be this many
/// times larger than its parts, unless it is small anyway.
const MERGE_SPARSE_FACTOR: u64 = 4;
const MERGE_SMALL_PIXELS: u64 = 2_000_000;
/// How many bytes of freshly rasterised layers may pile up in the engine's
/// raster cache before it is flushed.
const RASTER_BUDGET_BYTES: u64 = 256 << 20;
/// The engine's raster cache holds this many entries.
const ENGINE_RASTER_ENTRIES: usize = 96;

/// Side of one square of the checkerboard, in points of the display the
/// image came from.
const CHECKER_POINTS: f64 = 8.0;
/// The two greys of the checkerboard (sRGB).
const CHECKER_SHADES: [u8; 2] = [255, 204];

/// What the preview shows where the picture is transparent (a window
/// capture has transparent corners and a soft shadow).
///
/// This is the preview only. [`render_still`](crate::render_still) never
/// draws a backdrop: export keeps the alpha.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Backdrop {
    /// A light checkerboard, eight points to a square. Costs one more
    /// image-sized layer, and only when the base image has transparent
    /// pixels: an opaque image is drawn exactly as with [`Backdrop::None`].
    #[default]
    Checkerboard,
    /// Nothing: transparent pixels come out black, and the surface is
    /// opaque (the engine's compositor resolves over black).
    None,
}

/// Where the time of the last [`StillPreview::update`] went, in
/// milliseconds.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct UpdateStats {
    /// Editing the engine project: lowering the document and the engine
    /// commands for the objects that changed.
    pub sync_ms: f64,
    /// Planning the changed tracks: the engine rasterises their graphics
    /// (or runs their CPU effects) here.
    pub plan_ms: f64,
    /// Baking blurs that stopped changing and merging static layers. Zero
    /// on most updates.
    pub prepare_ms: f64,
    /// Uploading new layers, compositing and the copy into the surface, as
    /// submitted to the GPU.
    pub composite_ms: f64,
    /// Waiting for the GPU to finish, so the surface is complete.
    pub gpu_wait_ms: f64,
    /// The whole update.
    pub total_ms: f64,
    /// Engine commands executed.
    pub commands: u32,
    /// Tracks planned again (the rest reuse their cached layers).
    pub tracks_planned: u32,
    /// Layers the GPU composited.
    pub layers: u32,
    /// Bytes uploaded to the GPU.
    pub uploaded_bytes: u64,
    /// False when the document had not changed and nothing was drawn.
    pub rendered: bool,
}

/// One video track's planned picture.
#[derive(Default)]
struct Track {
    /// The layers as the engine planned them.
    planned: Vec<PlanLayer>,
    /// What is drawn instead, when the preview made something cheaper
    /// (a baked blur, a cut-down mosaic).
    cheaper: Option<Vec<PlanLayer>>,
    /// Bumped whenever the track's picture changes.
    version: u64,
    role: Option<TrackRole>,
    /// For a pixelate track: the whole image as a mosaic, with the cell
    /// size it was made for. Moving or resizing a pixelated area only cuts
    /// a different piece out of it.
    mosaic: Option<(u64, PlanLayer)>,
}

impl Track {
    fn layers(&self) -> &[PlanLayer] {
        self.cheaper.as_deref().unwrap_or(&self.planned)
    }
}

/// A run of tracks flattened into one layer.
struct Group {
    first: usize,
    last: usize,
    /// Versions of the member tracks when the group was built.
    versions: Vec<u64>,
    layer: Option<PlanLayer>,
}

/// Polls the device when dropped. Declared as the last field of
/// [`StillPreview`], so it runs after the compositor, the surfaces and the
/// cached layers are gone: wgpu only gives destroyed textures back to the
/// system on a poll.
struct Reclaim(Arc<Gpu>);

impl Drop for Reclaim {
    fn drop(&mut self) {
        flush_engine_rasters();
        let _device = self.0.exclusive();
        self.0.wait();
    }
}

/// An open still, rendered by the engine into IOSurfaces.
///
/// Not tied to a thread, but every call blocks for its whole duration
/// (opening: tens of milliseconds; an update: a few), so drive it from a
/// worker thread, never from an FFI entry point.
///
/// Dropping the preview frees the engine session, the compositor with its
/// uploaded textures, the cached layers and the three surfaces, and empties
/// the engine's process-wide raster cache. Surfaces handed out stay valid
/// for as long as the receiver holds them. The device itself goes when the
/// last holder of [`Gpu::shared`] does.
pub struct StillPreview {
    project: StillProject,
    gpu: Arc<Gpu>,
    compositor: GpuCompositor,
    blit: Blit,
    pool: SurfacePool,
    tracks: Vec<Track>,
    groups: Vec<Group>,
    /// Tracks changed by the most recent update that changed any: the ones
    /// being dragged. They are kept out of merges and bakes.
    hot: Vec<usize>,
    /// Transparent one-pixel layers that fill the compositor's upload cache
    /// so that stale uploads fall out of it.
    fillers: Vec<PlanLayer>,
    raster_bytes: u64,
    /// How many fillers the last frame carried (they are not counted as
    /// layers in the stats).
    fillers_used: u32,
    current: Surface,
    stats: UpdateStats,
    backdrop: Backdrop,
    /// Side of a checkerboard square in pixels.
    checker_cell: u32,
    /// Whether the base image, as placed in the frame, has any pixel that
    /// is not opaque. Worked out when the base track is planned.
    base_has_alpha: bool,
    /// The checkerboard layer for the current frame size, once needed.
    checker: Option<PlanLayer>,
    _reclaim: Reclaim,
}

impl StillPreview {
    /// Open `doc` over the image at `base` on the shared device and render
    /// it once.
    pub fn open(doc: &Document, base: &Path) -> Result<Self, CraftError> {
        Self::open_on(Gpu::shared()?, doc, base)
    }

    /// As [`StillPreview::open`], on a device the caller chose.
    pub fn open_on(gpu: Arc<Gpu>, doc: &Document, base: &Path) -> Result<Self, CraftError> {
        let start = Instant::now();
        let project = StillProject::open(doc, base)?;
        let (w, h) = project.output_size();
        check_size(&gpu, w, h)?;
        let (compositor, blit, mut pool) = {
            let _device = gpu.exclusive();
            (
                GpuCompositor::new(&gpu.device, &gpu.queue),
                Blit::new(&gpu.device),
                SurfacePool::new(&gpu.device, w, h)?,
            )
        };
        let current = pool.next().1;
        let fillers = (0..UPLOAD_CACHE)
            .map(|_| {
                PlanLayer::new(
                    Arc::new(VideoFrame::transparent_f32(1, 1)),
                    Affine::IDENTITY,
                    1.0,
                    Blend::Normal,
                )
            })
            .collect();
        let mut preview = Self {
            project,
            compositor,
            blit,
            pool,
            tracks: Vec::new(),
            groups: Vec::new(),
            hot: Vec::new(),
            fillers,
            raster_bytes: 0,
            fillers_used: 0,
            current,
            stats: UpdateStats::default(),
            backdrop: Backdrop::default(),
            checker_cell: (doc.base.scale * CHECKER_POINTS).round().clamp(4.0, 64.0) as u32,
            base_has_alpha: false,
            checker: None,
            _reclaim: Reclaim(Arc::clone(&gpu)),
            gpu,
        };
        let sync_ms = ms(start);
        preview.render(None, start, sync_ms, 0)?;
        Ok(preview)
    }

    /// Size of the rendered frame in pixels (the crop, or the whole image).
    pub fn size_px(&self) -> (u32, u32) {
        self.pool.size()
    }

    /// Bring the preview in line with `doc` and return the surface holding
    /// the new frame, complete (the GPU has finished). Only what changed is
    /// re-rendered; an unchanged document returns the current surface.
    ///
    /// A changed crop changes the frame size: the returned surface then has
    /// the new size and the old pool is dropped.
    pub fn update(&mut self, doc: &Document) -> Result<Surface, CraftError> {
        let start = Instant::now();
        let changes = self.project.sync(doc)?;
        let sync_ms = ms(start);
        let (w, h) = self.project.output_size();
        if (w, h) != self.pool.size() {
            check_size(&self.gpu, w, h)?;
            let _device = self.gpu.exclusive();
            self.pool = SurfacePool::new(&self.gpu.device, w, h)?;
        }
        if changes.all {
            self.render(None, start, sync_ms, changes.commands)?;
        } else if changes.slots.is_empty() {
            self.stats = UpdateStats {
                sync_ms,
                total_ms: ms(start),
                ..UpdateStats::default()
            };
        } else {
            // Slot `i` lives on video track `i + 1`.
            let dirty: Vec<usize> = changes.slots.iter().map(|i| i + 1).collect();
            self.render(Some(&dirty), start, sync_ms, changes.commands)?;
        }
        Ok(self.current.clone())
    }

    /// Finish the work an update leaves for later (baking blurs that have
    /// stopped changing, merging static layers) and draw again. Call it
    /// when a drag ends or the editor goes idle, so that the cost does not
    /// land on the first frame of the next drag. Never changes the picture.
    pub fn settle(&mut self) -> Result<Surface, CraftError> {
        self.hot.clear();
        self.render(Some(&[]), Instant::now(), 0.0, 0)?;
        Ok(self.current.clone())
    }

    /// Choose what shows through transparent pixels and draw again. The
    /// default is [`Backdrop::Checkerboard`].
    pub fn set_backdrop(&mut self, backdrop: Backdrop) -> Result<Surface, CraftError> {
        if backdrop != self.backdrop {
            self.backdrop = backdrop;
            if self.base_has_alpha {
                // A baked blur holds what was under it, backdrop included.
                for t in &mut self.tracks {
                    if matches!(t.role, Some(TrackRole::Blur { .. })) && t.cheaper.is_some() {
                        t.cheaper = None;
                        t.version += 1;
                    }
                }
            }
            self.render(Some(&[]), Instant::now(), 0.0, 0)?;
        }
        Ok(self.current.clone())
    }

    /// What shows through transparent pixels.
    pub fn backdrop(&self) -> Backdrop {
        self.backdrop
    }

    /// The surface holding the most recent frame.
    pub fn surface(&self) -> Surface {
        self.current.clone()
    }

    /// Timings of the most recent [`StillPreview::update`] (or of opening).
    pub fn last_update(&self) -> UpdateStats {
        self.stats
    }

    /// The most recent frame read back to the CPU, for tests and tools.
    pub fn read_image(&self) -> Result<Image, CraftError> {
        self.current.read_rgba()
    }

    /// Plan the given tracks (`None`: all of them), composite every track's
    /// layers and copy the result into the next surface.
    fn render(
        &mut self,
        dirty: Option<&[usize]>,
        start: Instant,
        sync_ms: f64,
        commands: u32,
    ) -> Result<(), CraftError> {
        let t_plan = Instant::now();
        let track_count = self.project.slot_count() + 1;
        self.tracks.resize_with(track_count, Track::default);
        let all: Vec<usize>;
        let dirty = match dirty {
            Some(d) => d,
            None => {
                all = (0..track_count).collect();
                self.groups.clear();
                // The output frame may have changed: nothing cached fits.
                self.tracks.iter_mut().for_each(|t| t.mosaic = None);
                &all
            }
        };
        if !dirty.is_empty() {
            let moved_from = self.blur_areas(dirty);
            self.plan_tracks(dirty)?;
            let mut moved = self.blur_areas(dirty);
            moved.extend(moved_from);
            let unbaked = self.unbake_soft_blurs_over(&moved);
            if dirty.contains(&0) {
                // The base image was planned: at opening, or for a new crop.
                self.base_has_alpha = self
                    .tracks
                    .first()
                    .is_some_and(|t| t.planned.iter().any(|l| !is_opaque(&l.frame)));
                self.checker = None;
            }
            self.hot = if dirty.len() == track_count {
                Vec::new()
            } else {
                // A soft blur over a blur that is moving is drawn live with
                // it; baking it again on every frame would cost more.
                dirty.iter().copied().chain(unbaked).collect()
            };
        }
        let plan_ms = ms(t_plan);

        let gpu = Arc::clone(&self.gpu);
        let _device = gpu.exclusive();
        let t_prepare = Instant::now();
        self.bake_settled_blurs();
        let (width, height) = self.pool.size();
        let layers = self.frame_layers();
        let prepare_ms = ms(t_prepare);

        let t_comp = Instant::now();
        let layer_count = layers.len() as u32;
        let plan = FramePlan::Layers {
            width: width as usize,
            height: height as usize,
            layers,
        };
        let uploaded_before = self.compositor.uploaded_bytes;
        // `composite`, not `composite_prepared`: preparing converts every
        // float layer for upload again, cached or not.
        let (view, _) = self.compositor.composite(&plan);
        let (target, surface) = self.pool.next();
        self.blit
            .run(&self.gpu.device, &self.gpu.queue, &view, target);
        let composite_ms = ms(t_comp);

        let t_wait = Instant::now();
        self.gpu.wait();
        self.current = surface;
        self.stats = UpdateStats {
            sync_ms,
            plan_ms,
            prepare_ms,
            composite_ms,
            gpu_wait_ms: ms(t_wait),
            total_ms: ms(start),
            commands,
            tracks_planned: dirty.len() as u32,
            layers: layer_count.saturating_sub(self.fillers_used),
            uploaded_bytes: self.compositor.uploaded_bytes - uploaded_before,
            rendered: true,
        };
        Ok(())
    }

    /// Ask the engine to plan each of `tracks` on its own and keep the
    /// layers.
    fn plan_tracks(&mut self, tracks: &[usize]) -> Result<(), CraftError> {
        // Planning works on a private copy of the project in which only the
        // track being planned is enabled, so that each track's layers can be
        // kept apart. The engine session itself is not touched.
        let mut scratch: Project = (*self.project.session().project).clone();
        let provider = self.project.provider();
        let seq = self.project.sequence();
        for &track in tracks {
            let role = self.project.track_role(track);
            if let TrackRole::Pixelate { cell_bits, areas } = &role {
                // The mosaic of the whole image is already there: cut again.
                let cached = self
                    .tracks
                    .get(track)
                    .and_then(|t| t.mosaic.as_ref())
                    .filter(|m| m.0 == *cell_bits)
                    .map(|m| m.1.clone());
                if let (Some(whole), Some(slot)) = (cached, self.tracks.get_mut(track)) {
                    slot.cheaper =
                        Some(cut_out(std::slice::from_ref(&whole), areas).ok_or_else(|| {
                            CraftError::Plan("a pixelated area lies outside the frame".into())
                        })?);
                    slot.version += 1;
                    slot.role = Some(role);
                    continue;
                }
            }
            let Some(sequence) = scratch.sequence_mut(seq) else {
                return Err(CraftError::Plan("the sequence is gone".into()));
            };
            for (i, t) in sequence.video_tracks.iter_mut().enumerate() {
                t.enabled = i == track;
                if i == track && matches!(role, TrackRole::Pixelate { .. }) {
                    // Plan the mosaic without its masks: the engine then
                    // hands back the whole image pixelated, and the preview
                    // cuts the areas out itself (their edges are whole
                    // pixels, so the result is the same).
                    for item in &mut t.items {
                        for effect in &mut item.effects {
                            effect.masks.clear();
                        }
                    }
                }
            }
            let plan = plan_frame(
                &scratch,
                seq,
                self.project.time(),
                RenderOptions::default(),
                self.compositor.caps(),
                &provider,
            );
            let planned = match plan {
                FramePlan::Layers { layers, .. } => layers,
                FramePlan::Composite { .. } => {
                    return Err(CraftError::Plan(format!(
                        "track {track} planned as a multi-step composite"
                    )));
                }
                FramePlan::Image(_) => {
                    return Err(CraftError::Plan(format!(
                        "track {track} planned as a CPU image"
                    )));
                }
            };
            let Some(slot) = self.tracks.get_mut(track) else {
                continue;
            };
            slot.mosaic = None;
            slot.cheaper = None;
            if let TrackRole::Pixelate { cell_bits, areas } = &role {
                // Never fall back to drawing `planned` here: without its
                // masks it is the whole image pixelated.
                let cut = cut_out(&planned, areas).ok_or_else(|| {
                    CraftError::Plan(
                        "the engine planned a mosaic clip in an unexpected form".into(),
                    )
                })?;
                slot.mosaic = planned.first().map(|whole| (*cell_bits, whole.clone()));
                slot.cheaper = Some(cut);
            } else {
                // What the engine's raster cache just took in, roughly: a
                // float image the size of each new graphic layer.
                self.raster_bytes += planned
                    .iter()
                    .filter(|l| matches!(l.frame.data, PixelData::RgbaF32(_)))
                    .map(|l| u64::from(l.frame.width) * u64::from(l.frame.height) * 16)
                    .sum::<u64>();
            }
            if role == TrackRole::Hidden {
                // Out of the frame: do not make the GPU blur an image
                // nobody sees.
                slot.cheaper = Some(Vec::new());
            }
            slot.planned = if slot.cheaper.is_some() {
                Vec::new()
            } else {
                planned
            };
            slot.version += 1;
            slot.role = Some(role);
        }
        if self.raster_bytes > RASTER_BUDGET_BYTES {
            flush_engine_rasters();
            self.raster_bytes = 0;
        }
        Ok(())
    }

    /// The areas of the blur tracks among `tracks`, as they are now.
    fn blur_areas(&self, tracks: &[usize]) -> Vec<(usize, PixelRect)> {
        tracks
            .iter()
            .filter_map(|&i| match self.tracks.get(i)?.role.as_ref()? {
                TrackRole::Blur { area, .. } => Some((i, *area)),
                _ => None,
            })
            .collect()
    }

    /// Throw away the bake of every soft-edged blur that lies over one of
    /// `changed` (a track and the area a blur on it had or has): what shows
    /// through its edge is no longer what was baked. Returns their tracks.
    fn unbake_soft_blurs_over(&mut self, changed: &[(usize, PixelRect)]) -> Vec<usize> {
        let mut out = Vec::new();
        for (i, track) in self.tracks.iter_mut().enumerate() {
            let Some(TrackRole::Blur { area, soft: true }) = &track.role else {
                continue;
            };
            if track.cheaper.is_some()
                && changed
                    .iter()
                    .any(|(under, a)| *under < i && a.intersects(area))
            {
                track.cheaper = None;
                track.version += 1;
                out.push(i);
            }
        }
        out
    }

    /// Replace every blur track that is not being changed by a small opaque
    /// layer holding its picture, read back from the GPU once.
    ///
    /// The picture is the blur over everything under it (the backdrop, the
    /// base image, the blurs below), which is what an opaque patch has to
    /// hold when the blur has a soft edge or the image is transparent
    /// there. Tracks above a blur are never image effects it could show
    /// through, so nothing else is needed.
    fn bake_settled_blurs(&mut self) {
        let (width, height) = self.pool.size();
        let backdrop = self.backdrop_layer();
        for i in 0..self.tracks.len() {
            let Some(TrackRole::Blur { area, .. }) = self.tracks[i].role.clone() else {
                continue;
            };
            if self.tracks[i].cheaper.is_some()
                || self.hot.contains(&i)
                || self.tracks[i].planned.is_empty()
            {
                continue;
            }
            let layers: Vec<PlanLayer> = backdrop
                .iter()
                .chain(self.tracks[..i].iter().flat_map(|t| t.layers()))
                .chain(&self.tracks[i].planned)
                .cloned()
                .collect();
            let plan = FramePlan::Layers {
                width: width as usize,
                height: height as usize,
                layers,
            };
            let _ = self.compositor.composite(&plan);
            let Some((w, h, pixels)) = self.compositor.read_output() else {
                continue;
            };
            if (w, h) != (width, height)
                || area.x + area.w > w
                || area.y + area.h > h
                || area.w == 0
                || area.h == 0
            {
                continue;
            }
            let mut out = Vec::with_capacity(area.w as usize * area.h as usize * 4);
            for y in area.y..area.y + area.h {
                let from = (y as usize * w as usize + area.x as usize) * 4;
                out.extend_from_slice(&pixels[from..from + area.w as usize * 4]);
            }
            let frame = VideoFrame::rgba8(area.w, area.h, out);
            self.tracks[i].cheaper = Some(vec![PlanLayer::new(
                Arc::new(frame),
                Affine::translate(f64::from(area.x), f64::from(area.y)),
                1.0,
                Blend::Normal,
            )]);
            self.tracks[i].version += 1;
        }
    }

    /// The layers of the frame, back to front: every track's layers, with
    /// runs of unchanged tracks merged when there are too many, and filler
    /// layers on top.
    ///
    /// The fillers are one transparent pixel each. The compositor keeps the
    /// 24 uploads used most recently, with their CPU copies; a layer that
    /// changes every frame (the object being dragged) would leave 23 stale
    /// copies of itself behind, 100 MB each for a large object. Touching
    /// enough fillers every frame makes the 24 most recent uploads exactly
    /// this frame's, so the stale ones are released at once.
    fn frame_layers(&mut self) -> Vec<PlanLayer> {
        let backdrop = self.backdrop_layer();
        let total: usize =
            self.tracks.iter().map(|t| t.layers().len()).sum::<usize>() + backdrop.iter().count();
        let mut layers: Vec<PlanLayer> = Vec::with_capacity(total.min(UPLOAD_CACHE) + UPLOAD_CACHE);
        layers.extend(backdrop);
        if total <= LAYER_BUDGET {
            self.groups.clear();
            layers.extend(self.tracks.iter().flat_map(|t| t.layers().iter().cloned()));
        } else {
            let mut kept: Vec<Group> = Vec::new();
            let mut i = 0;
            while i < self.tracks.len() {
                let Some(run_end) = self.merge_run(i) else {
                    layers.extend(self.tracks[i].layers().iter().cloned());
                    i += 1;
                    continue;
                };
                let versions: Vec<u64> =
                    self.tracks[i..=run_end].iter().map(|t| t.version).collect();
                let cached = self
                    .groups
                    .iter()
                    .position(|g| g.first == i && g.last == run_end && g.versions == versions);
                let group = match cached {
                    Some(at) => self.groups.swap_remove(at),
                    None => Group {
                        first: i,
                        last: run_end,
                        versions,
                        layer: merge(self.tracks[i..=run_end].iter().flat_map(|t| t.layers())),
                    },
                };
                layers.extend(group.layer.iter().cloned());
                kept.push(group);
                i = run_end + 1;
            }
            self.groups = kept;
        }
        let fill = UPLOAD_CACHE.saturating_sub(layers.len());
        self.fillers_used = fill.min(self.fillers.len()) as u32;
        layers.extend(self.fillers.iter().take(fill).cloned());
        layers
    }

    /// The checkerboard under everything, when one is wanted and the base
    /// image lets it show. Made once per frame size and kept, so the
    /// compositor uploads it once.
    fn backdrop_layer(&mut self) -> Option<PlanLayer> {
        if self.backdrop != Backdrop::Checkerboard || !self.base_has_alpha {
            return None;
        }
        let (w, h) = self.pool.size();
        let fits = self
            .checker
            .as_ref()
            .is_some_and(|c| (c.frame.width, c.frame.height) == (w, h));
        if !fits {
            self.checker = Some(PlanLayer::new(
                Arc::new(checkerboard(w, h, self.checker_cell)),
                Affine::IDENTITY,
                1.0,
                Blend::Normal,
            ));
        }
        self.checker.clone()
    }

    /// If a merge group starts at track `first`, the last track of it.
    /// Groups never cross a multiple of [`MERGE_CHUNK`], never include the
    /// base image or a hot track, and hold at least two tracks.
    fn merge_run(&self, first: usize) -> Option<usize> {
        let mergeable = |i: usize| {
            i > 0
                && !self.hot.contains(&i)
                && self
                    .tracks
                    .get(i)
                    .is_some_and(|t| t.layers().iter().all(can_merge))
        };
        if !mergeable(first) {
            return None;
        }
        let chunk_end = (first - 1) / MERGE_CHUNK * MERGE_CHUNK + MERGE_CHUNK;
        let mut last = first;
        while last < chunk_end && mergeable(last + 1) {
            last += 1;
        }
        if last == first {
            return None;
        }
        // Do not turn a few small, far-apart layers into one huge image.
        let parts: u64 = self.tracks[first..=last]
            .iter()
            .flat_map(|t| t.layers())
            .map(|l| u64::from(l.frame.width) * u64::from(l.frame.height))
            .sum();
        let whole = bounds(self.tracks[first..=last].iter().flat_map(|t| t.layers()))
            .map_or(0, |b| u64::from(b.w) * u64::from(b.h));
        (whole <= MERGE_SMALL_PIXELS || whole <= parts * MERGE_SPARSE_FACTOR).then_some(last)
    }
}

/// Whether every pixel of `frame` is opaque. Only 8-bit RGBA (what a still
/// decodes to) is looked at; anything else counts as opaque.
fn is_opaque(frame: &VideoFrame) -> bool {
    match &frame.data {
        PixelData::Rgba8(px) => px.as_chunks::<4>().0.iter().all(|p| p[3] == 255),
        _ => true,
    }
}

/// An opaque checkerboard of `w` x `h` pixels with squares of `cell`.
fn checkerboard(w: u32, h: u32, cell: u32) -> VideoFrame {
    let cell = cell.max(1) as usize;
    let (w, h) = (w as usize, h as usize);
    // Two rows, one for each phase, copied down the image.
    let row = |phase: usize| -> Vec<u8> {
        (0..w)
            .flat_map(|x| {
                let v = CHECKER_SHADES[(x / cell + phase) % 2];
                [v, v, v, 255]
            })
            .collect()
    };
    let rows = [row(0), row(1)];
    let mut px = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        px.extend_from_slice(&rows[(y / cell) % 2]);
    }
    VideoFrame::rgba8(w as u32, h as u32, px)
}

/// Whether a layer can be flattened with its neighbours on the CPU: a
/// premultiplied float image, placed at a whole-pixel offset, painted over.
fn can_merge(l: &PlanLayer) -> bool {
    let m = &l.matrix;
    let whole_offset = m.a == 1.0
        && m.d == 1.0
        && m.b == 0.0
        && m.c == 0.0
        && m.e.fract() == 0.0
        && m.f.fract() == 0.0;
    whole_offset
        && l.blend == Blend::Normal
        && l.fx.is_none()
        && l.input.is_none()
        && matches!(l.frame.data, PixelData::RgbaF32(_))
}

/// The smallest pixel rectangle holding every layer (mergeable layers only:
/// their matrices are whole-pixel offsets). Negative offsets are cut at 0.
fn bounds<'a>(layers: impl Iterator<Item = &'a PlanLayer>) -> Option<PixelRect> {
    let mut b: Option<(i64, i64, i64, i64)> = None;
    for l in layers {
        let (x0, y0) = (l.matrix.e as i64, l.matrix.f as i64);
        let (x1, y1) = (
            x0 + i64::from(l.frame.width),
            y0 + i64::from(l.frame.height),
        );
        b = Some(match b {
            Some(o) => (o.0.min(x0), o.1.min(y0), o.2.max(x1), o.3.max(y1)),
            None => (x0, y0, x1, y1),
        });
    }
    let (x0, y0, x1, y1) = b?;
    let (x0, y0) = (x0.max(0), y0.max(0));
    (x1 > x0 && y1 > y0).then(|| PixelRect {
        x: x0 as u32,
        y: y0 as u32,
        w: (x1 - x0) as u32,
        h: (y1 - y0) as u32,
    })
}

/// Flatten layers (all [`can_merge`]) into one: premultiplied "over", in
/// order, with each layer's opacity. This is the compositor's Normal blend,
/// done once on the CPU instead of on every frame on the GPU.
fn merge<'a>(layers: impl Iterator<Item = &'a PlanLayer> + Clone) -> Option<PlanLayer> {
    let area = bounds(layers.clone())?;
    let (bw, bh) = (area.w as usize, area.h as usize);
    let mut out = vec![0f32; bw * bh * 4];
    for l in layers {
        let PixelData::RgbaF32(src) = &l.frame.data else {
            continue;
        };
        let (lw, lh) = (l.frame.width as i64, l.frame.height as i64);
        let (ox, oy) = (
            l.matrix.e as i64 - i64::from(area.x),
            l.matrix.f as i64 - i64::from(area.y),
        );
        let opacity = l.opacity;
        // The part of the layer that lies inside the merged image.
        let (x0, x1) = (ox.max(0), (ox + lw).min(bw as i64));
        let (y0, y1) = (oy.max(0), (oy + lh).min(bh as i64));
        if x1 <= x0 || y1 <= y0 {
            continue;
        }
        for y in y0..y1 {
            let s0 = (((y - oy) * lw + (x0 - ox)) * 4) as usize;
            let d0 = ((y * bw as i64 + x0) * 4) as usize;
            let n = ((x1 - x0) * 4) as usize;
            let (Some(srow), Some(drow)) = (src.get(s0..s0 + n), out.get_mut(d0..d0 + n)) else {
                continue;
            };
            for (d, s) in drow
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(srow.as_chunks::<4>().0)
            {
                let a = s[3] * opacity;
                if a <= 0.0 {
                    continue;
                }
                let keep = 1.0 - a;
                d[0] = s[0] * opacity + d[0] * keep;
                d[1] = s[1] * opacity + d[1] * keep;
                d[2] = s[2] * opacity + d[2] * keep;
                d[3] = a + d[3] * keep;
            }
        }
    }
    Some(PlanLayer::new(
        Arc::new(VideoFrame::rgba_f32(area.w, area.h, out)),
        Affine::translate(f64::from(area.x), f64::from(area.y)),
        1.0,
        Blend::Normal,
    ))
}

/// Cut `areas` out of a track that the engine planned as one full-frame
/// float image (a mosaic clip): one small layer per area. `None` when the
/// track is not in that form.
fn cut_out(planned: &[PlanLayer], areas: &[PixelRect]) -> Option<Vec<PlanLayer>> {
    let [layer] = planned else { return None };
    let PixelData::RgbaF32(src) = &layer.frame.data else {
        return None;
    };
    if layer.matrix != Affine::IDENTITY || layer.fx.is_some() || layer.input.is_some() {
        return None;
    }
    let (fw, fh) = (layer.frame.width, layer.frame.height);
    let mut out = Vec::with_capacity(areas.len());
    for a in areas {
        if a.w == 0 || a.h == 0 || a.x + a.w > fw || a.y + a.h > fh {
            return None;
        }
        let mut px = Vec::with_capacity(a.w as usize * a.h as usize * 4);
        for y in a.y..a.y + a.h {
            let from = (y as usize * fw as usize + a.x as usize) * 4;
            px.extend_from_slice(src.get(from..from + a.w as usize * 4)?);
        }
        out.push(PlanLayer::new(
            Arc::new(VideoFrame::rgba_f32(a.w, a.h, px)),
            Affine::translate(f64::from(a.x), f64::from(a.y)),
            layer.opacity,
            layer.blend,
        ));
    }
    Some(out)
}

/// Empty the engine's layer raster cache.
///
/// The engine keeps the last 96 rasterised graphic layers in a process-wide
/// cache, each a float image the size of the layer's bounding box, and never
/// frees them: dragging an arrow that spans a 3440x1440 image leaves up to
/// 96 images of 79 MB behind. There is no call to clear it, so this asks it
/// for 96 one-pixel rasters, which pushes everything else out.
pub(crate) fn flush_engine_rasters() {
    let layer = filmcraft_project::graphic::new_shape_layer(
        0,
        Vec2::new(0.0, 0.0),
        Vec2::new(1.0, 1.0),
        Vec::new(),
    );
    let Some(spec) = filmcraft_project::graphic::eval_layer(&layer, Tick(0), (1, 1)) else {
        return;
    };
    for i in 0..ENGINE_RASTER_ENTRIES {
        // A different transform is a different cache key.
        let _ = filmcraft_render::graphic_clip::raster_layer_cached(
            &spec,
            &[1.0, 0.0, 0.0, 1.0, i as f32 * 0.001, 0.0],
            1,
            1,
        );
    }
}

fn check_size(gpu: &Gpu, w: u32, h: u32) -> Result<(), CraftError> {
    let max = gpu.max_texture_side();
    if w > max || h > max {
        return Err(CraftError::Gpu(format!(
            "a {w}x{h} still is larger than the device's {max} pixel texture limit"
        )));
    }
    Ok(())
}

fn ms(since: Instant) -> f64 {
    since.elapsed().as_secs_f64() * 1000.0
}
