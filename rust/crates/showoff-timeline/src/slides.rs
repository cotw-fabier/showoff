//! Storyboards and slides: `new_storyboard`, `add_media`, `reorder`,
//! `remove_slide`, `slide_duration`.

use std::collections::HashSet;

use showoff_annot::{Color, Document as AnnotDocument, Rect};

use crate::command::{Applied, TimelineError};
use crate::document::{DOCUMENT_VERSION, DocKind, VideoDocument, even};
use crate::model::{
    AudioRole, Camera, Clip, ClipId, CursorSettings, MAX_OUTPUT_PX, MIN_CLIP_US, MIN_OUTPUT_PX,
    Media, MediaKind, Output, Track, TrackId, TrackKind,
};

type Result<T> = std::result::Result<T, TimelineError>;

/// Length of an image slide unless told otherwise, microseconds.
pub const DEFAULT_IMAGE_US: i64 = 5_000_000;

/// Largest output a new storyboard gets from its slides, pixels.
pub const MAX_STORYBOARD_OUTPUT: (u32, u32) = (3840, 2160);

/// What [`VideoDocument::new_storyboard`] needs besides the slides and the
/// output size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StoryboardDefaults {
    /// Length of each image slide (settings `slide_image_ms` x 1000).
    pub image_us: i64,
    /// Cursor settings (unused by a storyboard's media, kept for symmetry
    /// with recordings).
    pub cursor: CursorSettings,
}

impl Default for StoryboardDefaults {
    fn default() -> Self {
        Self {
            image_us: DEFAULT_IMAGE_US,
            cursor: CursorSettings::default(),
        }
    }
}

/// The output size for a new storyboard: the largest slide (by area),
/// scaled down to fit inside [`MAX_STORYBOARD_OUTPUT`] keeping its aspect,
/// rounded down to even; 1920x1080 when no slide has a size.
pub fn storyboard_output(slides: &[Media]) -> (u32, u32) {
    let best = slides
        .iter()
        .filter(|m| m.kind != MediaKind::Audio)
        .filter_map(|m| Some((m.width_px?, m.height_px?)))
        .filter(|&(w, h)| w > 0 && h > 0)
        .max_by_key(|&(w, h)| u64::from(w) * u64::from(h));
    let Some((w, h)) = best else {
        return (1920, 1080);
    };
    let (w, h) = (f64::from(w), f64::from(h));
    let k = (f64::from(MAX_STORYBOARD_OUTPUT.0) / w)
        .min(f64::from(MAX_STORYBOARD_OUTPUT.1) / h)
        .min(1.0);
    let side = |v: f64| even(v * k).clamp(MIN_OUTPUT_PX, MAX_OUTPUT_PX);
    (side(w), side(h))
}

impl VideoDocument {
    /// A fresh storyboard: the slides in order on one video track (images
    /// `defaults.image_us` each, videos at their full length with their
    /// sound linked on audio tracks), output `output` (rounded down to even,
    /// 16..8192), background black, no primary, no annotations. Audio media
    /// and videos shorter than 1 ms are left out; a repeated id becomes an
    /// instance. Pick the output with [`storyboard_output`].
    pub fn new_storyboard(
        slides: Vec<Media>,
        output: (u32, u32),
        defaults: StoryboardDefaults,
    ) -> Self {
        let side = |v: u32| even(f64::from(v.clamp(MIN_OUTPUT_PX, MAX_OUTPUT_PX)));
        let out = Output {
            width_px: side(output.0),
            height_px: side(output.1),
        };
        let frame = Rect::new(0.0, 0.0, f64::from(out.width_px), f64::from(out.height_px));
        let mut doc = VideoDocument {
            version: DOCUMENT_VERSION,
            kind: DocKind::Storyboard,
            primary: None,
            media: vec![],
            background: Color::rgb(0, 0, 0),
            tracks: vec![Track {
                id: 1,
                kind: TrackKind::Video,
                role: None,
                muted: false,
                gain_db: 0.0,
                clips: vec![],
            }],
            annotations: AnnotDocument::new(out.width_px, out.height_px, 1.0),
            camera: Camera {
                base: frame,
                keys: vec![],
            },
            output: out,
            cursor: defaults.cursor,
            markers: vec![],
            next_id: 2,
            angles: vec![],
            scenes: vec![],
        };
        let usable: Vec<Media> = slides
            .into_iter()
            .filter(|m| match m.kind {
                MediaKind::Audio => false,
                MediaKind::Video => m.duration_us >= MIN_CLIP_US,
                MediaKind::Image => true,
            })
            .collect();
        let image_us = defaults.image_us.max(MIN_CLIP_US);
        // Every slide was filtered to what insert_slides accepts.
        let _ = doc.insert_slides(&usable, None, image_us, &mut Applied::default());
        doc.annotations.next_id = doc.next_id;
        doc
    }

    /// Index of the first video track, made (at the top) if there is none.
    pub(crate) fn first_video_track(&mut self) -> usize {
        if let Some(i) = self.tracks.iter().position(|t| t.kind == TrackKind::Video) {
            return i;
        }
        let id = self.alloc();
        self.tracks.insert(
            0,
            Track {
                id,
                kind: TrackKind::Video,
                role: None,
                muted: false,
                gain_db: 0.0,
                clips: vec![],
            },
        );
        0
    }

    /// The audio track for a slide's audio stream: with a role, the first
    /// audio track with that role; without, the `nth` audio track without a
    /// role. Missing tracks are added after the others.
    pub(crate) fn audio_track_for(&mut self, role: Option<AudioRole>, nth: usize) -> TrackId {
        let found = match role {
            Some(r) => self
                .tracks
                .iter()
                .find(|t| t.kind == TrackKind::Audio && t.role == Some(r))
                .map(|t| t.id),
            None => self
                .tracks
                .iter()
                .filter(|t| t.kind == TrackKind::Audio && t.role.is_none())
                .nth(nth)
                .map(|t| t.id),
        };
        if let Some(id) = found {
            return id;
        }
        let missing = match role {
            Some(_) => 1,
            None => {
                nth + 1
                    - self
                        .tracks
                        .iter()
                        .filter(|t| t.kind == TrackKind::Audio && t.role.is_none())
                        .count()
            }
        };
        let mut id = 0;
        for _ in 0..missing {
            id = self.alloc();
            self.tracks.push(Track {
                id,
                kind: TrackKind::Audio,
                role,
                muted: false,
                gain_db: 0.0,
                clips: vec![],
            });
        }
        id
    }

    /// The audio tracks a media's audio streams go to, as
    /// `(stream index, track id)`.
    pub(crate) fn audio_targets(&mut self, media: &Media) -> Vec<(u32, TrackId)> {
        let mut nth = 0;
        let streams: Vec<_> = media.audio_streams().cloned().collect();
        streams
            .into_iter()
            .map(|s| {
                let t = match s.role {
                    Some(r) => self.audio_track_for(Some(r), 0),
                    None => {
                        nth += 1;
                        self.audio_track_for(None, nth - 1)
                    }
                };
                (s.index, t)
            })
            .collect()
    }

    /// Register a media entry, as a new instance when its id is taken.
    /// Returns the id it got.
    pub(crate) fn add_media_entry(&mut self, media: &Media) -> String {
        let mut m = media.clone();
        if let Some(existing) = self.media(&m.id) {
            let root = existing.root().to_string();
            m.instance_of = Some(root.clone());
            m.id = self.instance_id(&root);
        }
        let id = m.id.clone();
        self.media.push(m);
        id
    }

    /// Track index and clip index of a clip.
    fn track_index(&self, id: TrackId) -> Result<usize> {
        self.tracks
            .iter()
            .position(|t| t.id == id)
            .ok_or(TimelineError::UnknownTrack { id })
    }

    /// Move clips (and their linked partners) by `delta`.
    pub(crate) fn shift_groups(&mut self, ids: &[ClipId], delta: i64, out: &mut Applied) {
        if delta == 0 || ids.is_empty() {
            return;
        }
        let mut set: HashSet<ClipId> = HashSet::new();
        for &id in ids {
            set.extend(self.linked(id));
        }
        for t in &mut self.tracks {
            for c in t.clips.iter_mut().filter(|c| set.contains(&c.id)) {
                c.start_us += delta;
                out.touch(c.id);
            }
        }
        self.sort_clips();
    }

    /// Clips of track `ti` starting at or after `from_us`, except `skip`.
    fn clips_from(&self, ti: usize, from_us: i64, skip: &HashSet<ClipId>) -> Vec<ClipId> {
        self.tracks[ti]
            .clips
            .iter()
            .filter(|c| c.start_us >= from_us && !skip.contains(&c.id))
            .map(|c| c.id)
            .collect()
    }

    /// `add_media` and the storyboard constructor.
    pub(crate) fn insert_slides(
        &mut self,
        media: &[Media],
        at_index: Option<u32>,
        image_us: i64,
        out: &mut Applied,
    ) -> Result<()> {
        if image_us < MIN_CLIP_US {
            return Err(TimelineError::invalid(format!(
                "an image slide lasts at least {MIN_CLIP_US} us"
            )));
        }
        for m in media {
            match m.kind {
                MediaKind::Audio => {
                    return Err(TimelineError::invalid(format!(
                        "audio media {} cannot be a slide",
                        m.id
                    )));
                }
                MediaKind::Video if m.duration_us < MIN_CLIP_US => {
                    return Err(TimelineError::invalid(format!("video {} is empty", m.id)));
                }
                _ => {}
            }
        }
        if media.is_empty() {
            return Ok(());
        }
        let vi = self.first_video_track();
        let video_track = self.tracks[vi].id;
        // Register the media and find the tracks for their sound.
        let mut specs = Vec::with_capacity(media.len());
        for m in media {
            let id = self.add_media_entry(m);
            let (len, targets) = match m.kind {
                MediaKind::Image => (image_us, vec![]),
                _ => (m.duration_us, self.audio_targets(m)),
            };
            specs.push((id, m.kind, len, targets));
        }
        let vi = self.track_index(video_track)?;
        let total: i64 = specs.iter().map(|s| s.2).sum();
        let insert_at = at_index
            .map(|i| i as usize)
            .filter(|&i| i < self.tracks[vi].clips.len());
        let at = match insert_at {
            Some(i) => {
                let at = self.tracks[vi].clips[i].start_us;
                let later = self.clips_from(vi, at, &HashSet::new());
                self.shift_groups(&later, total, out);
                at
            }
            None => {
                let mut end = self.tracks[vi].end_us();
                for (_, _, _, targets) in &specs {
                    for (_, t) in targets {
                        if let Some(track) = self.track(*t) {
                            end = end.max(track.end_us());
                        }
                    }
                }
                end
            }
        };
        let mut t = at;
        for (id, kind, len, targets) in specs {
            let vid = self.alloc();
            let link = (!targets.is_empty()).then_some(vid);
            let clip = Clip {
                link,
                ..Clip::new(vid, &id, None, t, 0, len)
            };
            let vi = self.track_index(video_track)?;
            self.tracks[vi].clips.push(clip);
            out.touch(vid);
            if kind == MediaKind::Video {
                for (stream, track) in targets {
                    let aid = self.alloc();
                    let ti = self.track_index(track)?;
                    self.tracks[ti].clips.push(Clip {
                        link,
                        ..Clip::new(aid, &id, Some(stream), t, 0, len)
                    });
                    out.touch(aid);
                }
            }
            t += len;
        }
        self.sort_clips();
        Ok(())
    }

    pub(crate) fn add_media(
        &mut self,
        media: &[Media],
        at_index: Option<u32>,
        image_us: Option<i64>,
        out: &mut Applied,
    ) -> Result<()> {
        self.insert_slides(media, at_index, image_us.unwrap_or(DEFAULT_IMAGE_US), out)
    }

    /// The clip's position, refused unless it is on a video track.
    fn locate_on_video(&self, clip: ClipId) -> Result<(usize, usize)> {
        let (ti, ci) = self.locate_clip(clip)?;
        if self.tracks[ti].kind != TrackKind::Video {
            return Err(TimelineError::invalid(format!(
                "clip {clip} is not on a video track"
            )));
        }
        Ok((ti, ci))
    }

    pub(crate) fn reorder(&mut self, clip: ClipId, index: u32, out: &mut Applied) -> Result<()> {
        let (ti, ci) = self.locate_on_video(clip)?;
        let n = self.tracks[ti].clips.len();
        let new = (index as usize).min(n - 1);
        if new == ci {
            return Ok(());
        }
        let mut order = self.tracks[ti].clips.clone();
        let moved = order.remove(ci);
        order.insert(new, moved);
        let (lo, hi) = (ci.min(new), ci.max(new));
        let mut t = self.tracks[ti].clips[lo].start_us;
        let mut deltas: Vec<(ClipId, i64)> = Vec::new();
        for c in &order[lo..=hi] {
            deltas.push((c.id, t - c.start_us));
            t += c.len_us();
        }
        // Each group moves by its own clip's delta, computed from the old
        // positions; apply them all on the old layout, then sort.
        let mut done: HashSet<ClipId> = HashSet::new();
        for (id, d) in deltas {
            let group = self.linked(id);
            for g in group {
                if !done.insert(g) {
                    continue;
                }
                let (gt, gc) = self.locate_clip(g)?;
                self.tracks[gt].clips[gc].start_us += d;
                if d != 0 {
                    out.touch(g);
                }
            }
        }
        out.touch(clip);
        self.sort_clips();
        Ok(())
    }

    pub(crate) fn remove_slide(&mut self, clip: ClipId, out: &mut Applied) -> Result<()> {
        let (ti, ci) = self.locate_on_video(clip)?;
        let c = &self.tracks[ti].clips[ci];
        let (old_end, len) = (c.end_us(), c.len_us());
        let gone: HashSet<ClipId> = self.linked(clip).into_iter().collect();
        let later = self.clips_from(ti, old_end, &gone);
        for t in &mut self.tracks {
            t.clips.retain(|c| !gone.contains(&c.id));
        }
        let mut gone: Vec<ClipId> = gone.into_iter().collect();
        gone.sort_unstable();
        for id in gone {
            out.touch(id);
        }
        self.shift_groups(&later, -len, out);
        Ok(())
    }

    pub(crate) fn slide_duration(
        &mut self,
        clip: ClipId,
        duration_us: i64,
        out: &mut Applied,
    ) -> Result<()> {
        if duration_us < MIN_CLIP_US {
            return Err(TimelineError::invalid(format!(
                "a slide lasts at least {MIN_CLIP_US} us"
            )));
        }
        let (ti, ci) = self.locate_clip(clip)?;
        let c = &self.tracks[ti].clips[ci];
        let is_image = self
            .media(&c.media)
            .is_some_and(|m| m.kind == MediaKind::Image);
        if !(is_image || c.hold) {
            return Err(TimelineError::invalid(
                "only an image or hold clip has a free length; trim a video clip",
            ));
        }
        let (old_end, old_len) = (c.end_us(), c.len_us());
        if old_len == duration_us {
            return Ok(());
        }
        let skip: HashSet<ClipId> = self.linked(clip).into_iter().collect();
        let later = self.clips_from(ti, old_end, &skip);
        let c = &mut self.tracks[ti].clips[ci];
        c.source_out_us = c.source_in_us + (duration_us as f64 * c.speed).round() as i64;
        while c.len_us() < duration_us {
            c.source_out_us += 1;
        }
        while c.len_us() > duration_us && c.source_out_us > c.source_in_us + 1 {
            c.source_out_us -= 1;
        }
        let delta = c.len_us() - old_len;
        out.touch(clip);
        self.shift_groups(&later, delta, out);
        Ok(())
    }
}
